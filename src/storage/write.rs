//! Queue and result writes. A URL's result and its discoveries share one transaction.

use crate::audit::PageFacts;
use crate::audit::rules::{Finding, severity};
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

/// Queue priority of URLs not known to be reachable by links from the start.
const UNREACHED_PRIORITY: i64 = 1_000_000;

#[derive(Clone, Debug)]
pub struct Job {
    pub id: i64,
    pub url: String,
    pub norm: String,
    pub kind: String,
    pub depth: i64,
    pub redirect_hops: usize,
}

#[derive(Clone, Debug)]
pub struct NewUrl {
    pub url: String,
    pub norm: String,
    pub source: &'static str,
    pub from: String,
    pub kind: &'static str,
    pub depth: i64,
    pub redirect_hops: usize,
}

#[derive(Debug, Default)]
pub struct ResponseRow {
    pub status: u16,
    pub content_type: String,
    pub duration_ms: u64,
    pub size: usize,
    pub result_url: String,
    pub headers: Vec<(String, String)>,
    pub truncated: bool,
}

#[derive(Debug)]
pub struct RedirectRow {
    pub status: u16,
    pub location: String,
    pub target_norm: String,
    pub in_scope: bool,
}

#[derive(Debug, Default)]
pub struct Outcome {
    /// "done", "blocked" or "error".
    pub state: &'static str,
    pub error: String,
    pub response: Option<ResponseRow>,
    pub facts: Option<PageFacts>,
    pub x_robots: Vec<String>,
    pub indexable: Option<(bool, String)>,
    pub redirect: Option<RedirectRow>,
    pub findings: Vec<Finding>,
    pub discovered: Vec<NewUrl>,
    /// Same order as `facts.links`: is the target in scope?
    pub internal_links: Vec<bool>,
}

pub struct Limits {
    pub max_urls: usize,
    pub max_depth: usize,
    pub url_count: usize,
}

pub fn url_count(conn: &Connection, crawl_id: i64) -> Result<usize> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM crawl_urls WHERE crawl_id = ?1",
        [crawl_id],
        |r| r.get(0),
    )?)
}

fn priority(depth: i64) -> i64 {
    if depth < 0 { UNREACHED_PRIORITY } else { depth }
}

/// One record per normalized URL. Depth is updated if a shorter path is found.
pub fn add_url(conn: &Connection, crawl_id: i64, new: &NewUrl, limits: &mut Limits) -> Result<()> {
    let existing: Option<(i64, i64)> = conn
        .prepare_cached("SELECT id, depth FROM crawl_urls WHERE crawl_id = ?1 AND norm = ?2")?
        .query_row(params![crawl_id, new.norm], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    if let Some((id, depth)) = existing {
        if new.depth >= 0 && (depth < 0 || new.depth < depth) {
            conn.prepare_cached("UPDATE crawl_urls SET depth = ?2, priority = ?2 WHERE id = ?1")?
                .execute(params![id, new.depth])?;
            conn.prepare_cached("UPDATE url_grid SET depth = ?2 WHERE url_id = ?1")?
                .execute(params![id, new.depth])?;
        }
        return Ok(());
    }
    if new.depth > limits.max_depth as i64 {
        conn.execute(
            "UPDATE crawls SET depth_limit_hit = 1 WHERE id = ?1",
            [crawl_id],
        )?;
        return Ok(());
    }
    if limits.url_count >= limits.max_urls {
        conn.execute(
            "UPDATE crawls SET url_limit_hit = 1 WHERE id = ?1",
            [crawl_id],
        )?;
        return Ok(());
    }
    conn.prepare_cached(
        "INSERT INTO crawl_urls (crawl_id, url, norm, source, discovered_from, kind, depth,
             priority, redirect_hops)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?
    .execute(params![
        crawl_id,
        new.url,
        new.norm,
        new.source,
        new.from,
        new.kind,
        new.depth,
        priority(new.depth),
        new.redirect_hops as i64
    ])?;
    let id = conn.last_insert_rowid();
    conn.prepare_cached(
        "INSERT INTO url_grid (url_id, crawl_id, url, normalized, kind, depth, source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?
    .execute(params![
        id, crawl_id, new.url, new.norm, new.kind, new.depth, new.source
    ])?;
    limits.url_count += 1;
    Ok(())
}

/// Marks the next pending URL as `in_progress`.
pub fn claim(conn: &Connection, crawl_id: i64) -> Result<Option<Job>> {
    let job = conn
        .prepare_cached(
            "SELECT id, url, norm, kind, depth, redirect_hops FROM crawl_urls
             WHERE crawl_id = ?1 AND state = 'pending' ORDER BY priority, id LIMIT 1",
        )?
        .query_row([crawl_id], |r| {
            Ok(Job {
                id: r.get(0)?,
                url: r.get(1)?,
                norm: r.get(2)?,
                kind: r.get(3)?,
                depth: r.get(4)?,
                redirect_hops: r.get::<_, i64>(5)? as usize,
            })
        })
        .optional()?;
    if let Some(job) = &job {
        set_state(conn, job.id, "in_progress")?;
    }
    Ok(job)
}

fn set_state(conn: &Connection, id: i64, state: &str) -> Result<()> {
    conn.prepare_cached("UPDATE crawl_urls SET state = ?2 WHERE id = ?1")?
        .execute(params![id, state])?;
    conn.prepare_cached("UPDATE url_grid SET state = ?2 WHERE url_id = ?1")?
        .execute(params![id, state])?;
    Ok(())
}

pub fn requeue_in_progress(conn: &Connection, crawl_id: i64) -> Result<()> {
    for sql in [
        "UPDATE url_grid SET state = 'pending' WHERE crawl_id = ?1 AND state = 'in_progress'",
        "UPDATE crawl_urls SET state = 'pending' WHERE crawl_id = ?1 AND state = 'in_progress'",
    ] {
        conn.execute(sql, [crawl_id])?;
    }
    Ok(())
}

/// Repeated calls do not duplicate results: the URL's old records are replaced.
pub fn save_outcome(
    conn: &Connection,
    crawl_id: i64,
    job: &Job,
    outcome: &Outcome,
    limits: &mut Limits,
) -> Result<()> {
    for sql in [
        "DELETE FROM responses WHERE url_id = ?1",
        "DELETE FROM page_facts WHERE url_id = ?1",
        "DELETE FROM alternates WHERE url_id = ?1",
        "DELETE FROM links WHERE source_id = ?1",
        "DELETE FROM redirects WHERE url_id = ?1",
        "DELETE FROM findings WHERE url_id = ?1 AND site_wide = 0",
    ] {
        conn.prepare_cached(sql)?.execute([job.id])?;
    }
    set_state(conn, job.id, outcome.state)?;
    conn.prepare_cached("UPDATE crawl_urls SET last_error = ?2 WHERE id = ?1")?
        .execute(params![job.id, outcome.error])?;
    conn.prepare_cached("UPDATE url_grid SET error = ?2 WHERE url_id = ?1")?
        .execute(params![job.id, outcome.error])?;

    if let Some(r) = &outcome.response {
        conn.prepare_cached("INSERT INTO responses VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")?
            .execute(params![
                job.id,
                r.status,
                r.content_type,
                r.duration_ms as i64,
                r.size as i64,
                r.result_url,
                serde_json::to_string(&r.headers)?,
                r.truncated
            ])?;
        conn.prepare_cached(
            "UPDATE url_grid SET status = ?2, content_type = ?3, response_ms = ?4, size = ?5,
                 x_robots = ?6 WHERE url_id = ?1",
        )?
        .execute(params![
            job.id,
            r.status,
            r.content_type,
            r.duration_ms as i64,
            r.size as i64,
            outcome.x_robots.join(", ")
        ])?;
    }
    if let Some((indexable, reason)) = &outcome.indexable {
        conn.prepare_cached(
            "UPDATE url_grid SET indexable = ?2, index_reason = ?3 WHERE url_id = ?1",
        )?
        .execute(params![
            job.id,
            if *indexable { "Yes" } else { "No" },
            reason
        ])?;
    }
    if let Some(f) = &outcome.facts {
        let json = |v: &[String]| serde_json::to_string(v);
        conn.prepare_cached(
            "INSERT INTO page_facts VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?
        .execute(params![
            job.id,
            json(&f.titles)?,
            json(&f.descriptions)?,
            json(&f.h1)?,
            json(&f.h2)?,
            json(&f.canonicals)?,
            f.meta_robots,
            outcome.x_robots.join(", "),
            f.word_count as i64,
            f.content_hash
        ])?;
        let mut alternate = conn.prepare_cached(
            "INSERT INTO alternates (url_id, lang, target_norm) VALUES (?1, ?2, ?3)",
        )?;
        let mut seen = std::collections::HashSet::new();
        for (lang, href) in &f.alternates {
            let Some(target) = crate::crawler::urls::parse(href) else {
                continue;
            };
            let target = crate::crawler::urls::normalize(&target);
            if seen.insert((lang.to_ascii_lowercase(), target.clone())) {
                alternate.execute(params![job.id, lang.to_ascii_lowercase(), target])?;
            }
        }
        let mut insert = conn.prepare_cached(
            "INSERT INTO links (crawl_id, source_id, target_url, target_norm, kind, anchor, rel,
                 alt, position, internal)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?;
        let (mut out_internal, mut out_external) = (0i64, 0i64);
        for (link, internal) in f.links.iter().zip(&outcome.internal_links) {
            if link.kind == "a" {
                if *internal {
                    out_internal += 1;
                } else {
                    out_external += 1;
                }
            }
            insert.execute(params![
                crawl_id,
                job.id,
                link.url,
                link.norm,
                link.kind,
                link.anchor,
                link.rel,
                link.alt,
                link.position,
                internal
            ])?;
        }
        let first = |v: &[String]| {
            v.iter()
                .find(|s| !s.is_empty())
                .cloned()
                .unwrap_or_default()
        };
        let title = first(&f.titles);
        let description = first(&f.descriptions);
        conn.prepare_cached(
            "UPDATE url_grid SET title = ?2, title_len = ?3, description = ?4,
                 description_len = ?5, h1 = ?6, h1_count = ?7, h2 = ?8, h2_count = ?9,
                 canonical = ?10, meta_robots = ?11, word_count = ?12, content_hash = ?13,
                 outlinks = ?14, external_outlinks = ?15 WHERE url_id = ?1",
        )?
        .execute(params![
            job.id,
            title,
            title.chars().count() as i64,
            description,
            description.chars().count() as i64,
            first(&f.h1),
            f.h1.len() as i64,
            first(&f.h2),
            f.h2.len() as i64,
            first(&f.canonicals),
            f.meta_robots,
            f.word_count as i64,
            f.content_hash,
            out_internal,
            out_external
        ])?;
    }
    if let Some(r) = &outcome.redirect {
        conn.prepare_cached("INSERT INTO redirects VALUES (?1, 1, ?2, ?3, ?4, ?5, ?6)")?
            .execute(params![
                job.id,
                r.status,
                job.norm,
                r.location,
                r.target_norm,
                r.in_scope
            ])?;
        conn.prepare_cached("UPDATE url_grid SET redirect_target = ?2 WHERE url_id = ?1")?
            .execute(params![job.id, r.location])?;
    }
    for finding in &outcome.findings {
        insert_finding(conn, crawl_id, job.id, finding, false)?;
    }
    conn.prepare_cached("UPDATE url_grid SET issue_count = ?2 WHERE url_id = ?1")?
        .execute(params![job.id, outcome.findings.len() as i64])?;
    for new in &outcome.discovered {
        add_url(conn, crawl_id, new, limits)?;
    }
    Ok(())
}

pub fn insert_finding(
    conn: &Connection,
    crawl_id: i64,
    url_id: i64,
    finding: &Finding,
    site_wide: bool,
) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO findings (crawl_id, url_id, rule, severity, evidence, target, site_wide)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?
    .execute(params![
        crawl_id,
        url_id,
        finding.rule,
        severity(finding.rule),
        finding.evidence,
        finding.target,
        site_wide
    ])?;
    Ok(())
}

pub fn add_seed(
    conn: &Connection,
    crawl_id: i64,
    url: &str,
    norm: &str,
    origin: &str,
    detail: &str,
) -> Result<()> {
    conn.prepare_cached("INSERT OR IGNORE INTO seeds VALUES (?1, ?2, ?3, ?4, ?5)")?
        .execute(params![crawl_id, url, norm, origin, detail])?;
    Ok(())
}

/// Keeps the robots.txt of the start origin for the sitemap and robots view.
pub fn set_robots(conn: &Connection, crawl_id: i64, state: &str, text: &str) -> Result<()> {
    conn.execute(
        "UPDATE crawls SET robots_state = ?2, robots_txt = ?3 WHERE id = ?1",
        params![crawl_id, state, text],
    )?;
    Ok(())
}
