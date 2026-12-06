//! Analyses that need the whole crawl: redirect chains, depth, inlinks,
//! broken links, duplicates, sitemap and orphan page candidates.

use super::rules::Finding;
use crate::model::{CrawlSettings, Mode};
use crate::storage::write::insert_finding;
use anyhow::Result;
use rusqlite::{Connection, params};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Clone, Debug)]
pub struct Hop {
    pub status: u16,
    pub from: String,
    pub location: String,
    pub target_norm: String,
    pub in_scope: bool,
}

#[derive(Debug, PartialEq)]
pub enum ChainEnd {
    /// The chain ended at a URL that does not redirect.
    Final,
    Loop,
}

/// Follows the recorded redirect steps starting at `start`.
pub fn walk_chain(hops: &HashMap<String, Hop>, start: &str) -> (Vec<Hop>, ChainEnd) {
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    let mut current = start.to_owned();
    while let Some(hop) = hops.get(&current) {
        if !seen.insert(current.clone()) {
            return (chain, ChainEnd::Loop);
        }
        chain.push(hop.clone());
        current = hop.target_norm.clone();
    }
    (chain, ChainEnd::Final)
}

struct Node {
    id: i64,
    status: u16,
    state: String,
}

/// Single transaction, safe to run again. `partial` means an incomplete crawl.
pub fn analyze(
    conn: &mut Connection,
    crawl_id: i64,
    settings: &CrawlSettings,
    partial: bool,
) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "DELETE FROM findings WHERE crawl_id = ?1 AND site_wide = 1",
        [crawl_id],
    )?;
    tx.execute(
        "DELETE FROM redirects WHERE step > 1 AND url_id IN
             (SELECT id FROM crawl_urls WHERE crawl_id = ?1)",
        [crawl_id],
    )?;
    redirects(&tx, crawl_id, settings)?;
    inlinks(&tx, crawl_id)?;
    depths(&tx, crawl_id, settings)?;
    broken_links(&tx, crawl_id)?;
    duplicates(&tx, crawl_id)?;
    sitemap_report(&tx, crawl_id)?;
    orphans(&tx, crawl_id, settings, partial)?;
    hreflang(&tx, crawl_id)?;
    crate::storage::ignore::refresh_issue_counts(&tx, crawl_id)?;
    tx.commit()?;
    Ok(())
}

fn redirects(conn: &Connection, crawl_id: i64, settings: &CrawlSettings) -> Result<()> {
    let mut nodes: HashMap<String, Node> = HashMap::new();
    let mut stmt =
        conn.prepare("SELECT url_id, normalized, status, state FROM url_grid WHERE crawl_id = ?1")?;
    let mut rows = stmt.query([crawl_id])?;
    while let Some(r) = rows.next()? {
        nodes.insert(
            r.get(1)?,
            Node {
                id: r.get(0)?,
                status: r.get(2)?,
                state: r.get(3)?,
            },
        );
    }
    let mut hops = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT r.status, r.from_url, r.location, r.target_norm, r.in_scope FROM redirects r
         JOIN crawl_urls u ON u.id = r.url_id WHERE u.crawl_id = ?1 AND r.step = 1",
    )?;
    let mut rows = stmt.query([crawl_id])?;
    while let Some(r) = rows.next()? {
        let hop = Hop {
            status: r.get(0)?,
            from: r.get(1)?,
            location: r.get(2)?,
            target_norm: r.get(3)?,
            in_scope: r.get(4)?,
        };
        hops.insert(hop.from.clone(), hop);
    }

    let mut insert = conn.prepare("INSERT INTO redirects VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?;
    let mut update = conn
        .prepare("UPDATE url_grid SET redirect_target = ?2, final_status = ?3 WHERE url_id = ?1")?;
    for start in hops.keys() {
        let Some(node) = nodes.get(start) else {
            continue;
        };
        let (chain, end) = walk_chain(&hops, start);
        for (i, h) in chain.iter().enumerate().skip(1) {
            insert.execute(params![
                node.id,
                i as i64 + 1,
                h.status,
                h.from,
                h.location,
                h.target_norm,
                h.in_scope
            ])?;
        }
        let Some(last) = chain.last() else { continue };
        let describe = || {
            let mut text = chain
                .iter()
                .map(|h| format!("{} [{}]", h.from, h.status))
                .collect::<Vec<_>>()
                .join(" → ");
            text.push_str(&format!(" → {}", last.location));
            text
        };
        // -1: target could not be fetched; 0: unknown (out of scope / not crawled / loop).
        let final_status = match (&end, nodes.get(&last.target_norm)) {
            (ChainEnd::Final, Some(n)) if n.state == "error" => -1,
            (ChainEnd::Final, Some(n)) => i64::from(n.status),
            _ => 0,
        };
        update.execute(params![node.id, last.location, final_status])?;
        let finding = |rule: &'static str| {
            let mut f = Finding::new(rule, describe());
            f.target = last.target_norm.clone();
            insert_finding(conn, crawl_id, node.id, &f, true)
        };
        if end == ChainEnd::Loop {
            finding("redirect_loop")?;
        } else if chain.len() > settings.max_redirects {
            finding("redirect_too_long")?;
        } else if chain.len() >= 2 {
            finding("redirect_chain")?;
        }
    }
    Ok(())
}

/// Inlinks: number of distinct pages linking to the target.
fn inlinks(conn: &Connection, crawl_id: i64) -> Result<()> {
    conn.execute_batch(
        "DROP TABLE IF EXISTS temp.inl;
         CREATE TEMP TABLE inl (norm TEXT, kind TEXT, n INTEGER, PRIMARY KEY (norm, kind));",
    )?;
    conn.execute(
        "INSERT INTO temp.inl
         SELECT l.target_norm, l.kind, COUNT(DISTINCT l.source_id) FROM links l
         JOIN crawl_urls s ON s.id = l.source_id
         WHERE l.crawl_id = ?1 AND s.norm <> l.target_norm
         GROUP BY l.target_norm, l.kind",
        [crawl_id],
    )?;
    conn.execute(
        "UPDATE url_grid SET inlinks = COALESCE((SELECT n FROM temp.inl i
             WHERE i.norm = url_grid.normalized
               AND i.kind = CASE url_grid.kind WHEN 'image' THEN 'img' ELSE 'a' END), 0)
         WHERE crawl_id = ?1",
        [crawl_id],
    )?;
    conn.execute_batch("DROP TABLE temp.inl")?;
    Ok(())
}

/// Click depth: 0-1 BFS from the start (link 1, redirect 0).
fn depths(conn: &Connection, crawl_id: i64, settings: &CrawlSettings) -> Result<()> {
    if settings.mode == Mode::List || !settings.follows_links() {
        return Ok(());
    }
    let mut ids = HashMap::new();
    let mut starts = Vec::new();
    let mut stmt = conn.prepare("SELECT id, norm, source FROM crawl_urls WHERE crawl_id = ?1")?;
    let mut rows = stmt.query([crawl_id])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        ids.insert(r.get::<_, String>(1)?, id);
        if r.get::<_, String>(2)? == "start" {
            starts.push(id);
        }
    }
    let mut edges: HashMap<i64, Vec<(i64, i64)>> = HashMap::new();
    for (sql, cost) in [
        (
            "SELECT source_id, target_norm FROM links WHERE crawl_id = ?1",
            1,
        ),
        (
            "SELECT r.url_id, r.target_norm FROM redirects r JOIN crawl_urls u ON u.id = r.url_id
             WHERE u.crawl_id = ?1 AND r.step = 1",
            0,
        ),
    ] {
        let mut stmt = conn.prepare(sql)?;
        let mut rows = stmt.query([crawl_id])?;
        while let Some(r) = rows.next()? {
            if let Some(target) = ids.get(&r.get::<_, String>(1)?) {
                edges.entry(r.get(0)?).or_default().push((*target, cost));
            }
        }
    }
    let mut depth: HashMap<i64, i64> = starts.iter().map(|id| (*id, 0)).collect();
    let mut queue: VecDeque<i64> = starts.into();
    while let Some(id) = queue.pop_front() {
        let d = depth[&id];
        for &(target, cost) in edges.get(&id).map_or(&[][..], Vec::as_slice) {
            let next = d + cost;
            if depth.get(&target).is_none_or(|&old| next < old) {
                depth.insert(target, next);
                if cost == 0 {
                    queue.push_front(target);
                } else {
                    queue.push_back(target);
                }
            }
        }
    }
    let mut a = conn.prepare("UPDATE crawl_urls SET depth = ?2 WHERE id = ?1")?;
    let mut b = conn.prepare("UPDATE url_grid SET depth = ?2 WHERE url_id = ?1")?;
    for id in ids.values() {
        let d = depth.get(id).copied().unwrap_or(-1);
        a.execute(params![id, d])?;
        b.execute(params![id, d])?;
    }
    Ok(())
}

/// Links whose target returns 4xx/5xx or cannot be fetched (also after redirects).
pub const BROKEN_LINKS_SQL: &str = "
    SELECT l.source_id, s.normalized, l.target_url, l.target_norm, l.kind,
           CASE WHEN t.final_status <> 0 THEN t.final_status ELSE t.status END,
           t.error, l.anchor, l.position, l.rel
    FROM links l
    JOIN url_grid t ON t.crawl_id = l.crawl_id AND t.normalized = l.target_norm
    JOIN url_grid s ON s.url_id = l.source_id
    WHERE l.crawl_id = ?1
      AND (t.state = 'error' OR t.status >= 400 OR t.final_status >= 400 OR t.final_status = -1)
    ORDER BY l.source_id, l.id";

pub fn status_label(status: i64, error: &str) -> String {
    match status {
        s if s > 0 => s.to_string(),
        _ if !error.is_empty() => error.to_owned(),
        _ => "redirect target could not be fetched".to_owned(),
    }
}

fn broken_links(conn: &Connection, crawl_id: i64) -> Result<()> {
    let mut stmt = conn.prepare(BROKEN_LINKS_SQL)?;
    let mut rows = stmt.query([crawl_id])?;
    while let Some(r) = rows.next()? {
        let kind: String = r.get(4)?;
        let status = status_label(r.get(5)?, &r.get::<_, String>(6)?);
        let rule = if kind == "img" {
            "broken_image"
        } else {
            "broken_internal_link"
        };
        let mut finding = Finding::new(
            rule,
            format!(
                "Target: {}\nStatus: {status}\nAnchor: {}\nPosition: {}",
                r.get::<_, String>(2)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?
            ),
        );
        finding.target = r.get(3)?;
        insert_finding(conn, crawl_id, r.get(0)?, &finding, true)?;
    }
    Ok(())
}

const HTML_OK: &str = "crawl_id = ?1 AND state = 'done' AND status BETWEEN 200 AND 299
                       AND content_hash <> ''";

fn duplicates(conn: &Connection, crawl_id: i64) -> Result<()> {
    for (column, rule) in [
        ("title", "title_duplicate"),
        ("description", "description_duplicate"),
        ("h1", "h1_duplicate"),
        ("h2", "h2_duplicate"),
        ("content_hash", "content_duplicate"),
    ] {
        let mut stmt = conn.prepare(&format!(
            "SELECT url_id, {column}, n, other FROM (
                 SELECT url_id, {column}, COUNT(*) OVER w AS n,
                        CASE WHEN url_id = MIN(url_id) OVER w THEN MAX(url_id) OVER w
                             ELSE MIN(url_id) OVER w END AS other
                 FROM url_grid WHERE {HTML_OK} AND {column} <> ''
                 WINDOW w AS (PARTITION BY {column}))
             WHERE n > 1"
        ))?;
        let mut other_url = conn.prepare("SELECT normalized FROM url_grid WHERE url_id = ?1")?;
        let mut rows = stmt.query([crawl_id])?;
        while let Some(r) = rows.next()? {
            let value: String = r.get(1)?;
            let n: i64 = r.get(2)?;
            let other: String = other_url.query_row([r.get::<_, i64>(3)?], |o| o.get(0))?;
            let label = if column == "content_hash" {
                format!("Visible text hash {}", &value[..value.len().min(16)])
            } else {
                format!("\"{value}\"")
            };
            let mut finding = Finding::new(
                rule,
                format!("{label} · same on {n} URLs · example: {other}"),
            );
            finding.target = other;
            insert_finding(conn, crawl_id, r.get(0)?, &finding, true)?;
        }
    }
    Ok(())
}

/// hreflang clusters: every alternate must be an indexable 200 page that links back.
/// Targets that were not crawled (other domains) cannot be judged and are skipped.
fn hreflang(conn: &Connection, crawl_id: i64) -> Result<()> {
    let add = |url_id: i64, rule, evidence: String, target: String| -> Result<()> {
        let mut finding = Finding::new(rule, evidence);
        finding.target = target;
        insert_finding(conn, crawl_id, url_id, &finding, true)
    };
    let mut stmt = conn.prepare(
        "SELECT DISTINCT a.url_id, a.target_norm, t.status, t.indexable, t.index_reason
         FROM alternates a
         JOIN url_grid s ON s.url_id = a.url_id
         JOIN url_grid t ON t.crawl_id = s.crawl_id AND t.normalized = a.target_norm
         WHERE s.crawl_id = ?1 AND a.target_norm <> s.normalized
           AND t.state IN ('done', 'error')
           AND NOT (t.status BETWEEN 200 AND 299 AND t.indexable = 'Yes')",
    )?;
    let mut rows = stmt.query([crawl_id])?;
    while let Some(r) = rows.next()? {
        let status: i64 = r.get(2)?;
        let reason: String = r.get(4)?;
        let why = if status == 0 {
            reason
        } else {
            format!("HTTP {status}, {reason}")
        };
        add(
            r.get(0)?,
            "hreflang_target_not_ok",
            format!("Alternate is not an indexable 200 page ({why})"),
            r.get(1)?,
        )?;
    }
    let mut stmt = conn.prepare(
        "SELECT DISTINCT a.url_id, a.target_norm
         FROM alternates a
         JOIN url_grid s ON s.url_id = a.url_id
         JOIN url_grid t ON t.crawl_id = s.crawl_id AND t.normalized = a.target_norm
         WHERE s.crawl_id = ?1 AND a.target_norm <> s.normalized
           AND t.state = 'done' AND t.status BETWEEN 200 AND 299 AND t.indexable = 'Yes'
           AND NOT EXISTS (SELECT 1 FROM alternates b
                           WHERE b.url_id = t.url_id AND b.target_norm = s.normalized)",
    )?;
    let mut rows = stmt.query([crawl_id])?;
    while let Some(r) = rows.next()? {
        let target: String = r.get(1)?;
        add(
            r.get(0)?,
            "hreflang_return_missing",
            format!("{target} does not list this page as an alternate"),
            target,
        )?;
    }
    Ok(())
}

fn sitemap_report(conn: &Connection, crawl_id: i64) -> Result<()> {
    let mut stmt = conn.prepare(
        "SELECT g.url_id, g.status, g.redirect_target, s.detail,
                EXISTS (SELECT 1 FROM findings f WHERE f.url_id = g.url_id AND f.rule = 'noindex'),
                g.index_reason, g.canonical,
                EXISTS (SELECT 1 FROM findings f WHERE f.url_id = g.url_id
                        AND f.rule = 'canonical_other')
         FROM seeds s JOIN url_grid g ON g.crawl_id = s.crawl_id AND g.normalized = s.norm
         WHERE s.crawl_id = ?1 AND s.origin = 'sitemap'",
    )?;
    let mut rows = stmt.query([crawl_id])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let status: i64 = r.get(1)?;
        let sitemap: String = r.get(3)?;
        let add = |rule, detail: String| {
            let finding = Finding::new(rule, format!("{detail}\nSitemap: {sitemap}"));
            insert_finding(conn, crawl_id, id, &finding, true)
        };
        match status {
            300..400 => add(
                "sitemap_3xx",
                format!("HTTP {status} → {}", r.get::<_, String>(2)?),
            )?,
            400..500 => add("sitemap_4xx", format!("HTTP {status}"))?,
            500..600 => add("sitemap_5xx", format!("HTTP {status}"))?,
            _ => {}
        }
        if r.get::<_, bool>(4)? {
            add("sitemap_noindex", r.get(5)?)?;
        }
        if r.get::<_, bool>(7)? {
            add(
                "sitemap_canonical_other",
                format!("canonical: {}", r.get::<_, String>(6)?),
            )?;
        }
    }
    Ok(())
}

/// HTML pages known only from extra sources (sitemap/list) and not reachable
/// from the start through internal links.
fn orphans(
    conn: &Connection,
    crawl_id: i64,
    settings: &CrawlSettings,
    partial: bool,
) -> Result<()> {
    if settings.mode == Mode::List || !settings.follows_links() {
        return Ok(());
    }
    let mut stmt = conn.prepare(
        "SELECT g.url_id, group_concat(DISTINCT s.origin) FROM url_grid g
         JOIN seeds s ON s.crawl_id = g.crawl_id AND s.norm = g.normalized
         WHERE g.crawl_id = ?1 AND g.depth < 0 AND g.status BETWEEN 200 AND 299
               AND g.kind = 'page' AND g.content_hash <> ''
         GROUP BY g.url_id",
    )?;
    let mut rows = stmt.query([crawl_id])?;
    while let Some(r) = rows.next()? {
        let mut evidence = format!(
            "Source: {}. Not reachable from the start URL through internal links.",
            r.get::<_, String>(1)?
        );
        if partial {
            evidence.push_str(" Crawl incomplete (limit/cancel): not conclusive.");
        }
        insert_finding(
            conn,
            crawl_id,
            r.get(0)?,
            &Finding::new("orphan_candidate", evidence),
            true,
        )?;
    }
    Ok(())
}
