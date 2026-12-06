//! Read queries for the interface and export. The table and CSV share the same
//! filter/sort builder.

use super::ignore::VISIBLE;
use crate::audit::site::{Hop, walk_chain};
use anyhow::Result;
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use std::collections::HashMap;

pub struct Column {
    pub title: &'static str,
    pub sql: &'static str,
    pub width: f32,
}

const fn col(title: &'static str, sql: &'static str, width: f32) -> Column {
    Column { title, sql, width }
}

pub const COLUMNS: &[Column] = &[
    col("URL", "url", 380.0),
    col("Status", "status", 60.0),
    col("Crawl state", "state", 90.0),
    col("Issues", "issue_count", 55.0),
    col("Indexable", "indexable", 95.0),
    col("Title", "title", 240.0),
    col("Title len.", "title_len", 65.0),
    col("Meta description", "description", 260.0),
    col("Desc. len.", "description_len", 65.0),
    col("H1", "h1", 200.0),
    col("H1 count", "h1_count", 65.0),
    col("H2", "h2", 200.0),
    col("H2 count", "h2_count", 65.0),
    col("Depth", "depth", 65.0),
    col("Inlinks", "inlinks", 70.0),
    col("Internal out", "outlinks", 60.0),
    col("External out", "external_outlinks", 65.0),
    col("Words", "word_count", 60.0),
    col("Size (B)", "size", 80.0),
    col("Time (ms)", "response_ms", 70.0),
    col("Content type", "content_type", 160.0),
    col("Type", "kind", 55.0),
    col("Source", "source", 70.0),
    col("Indexability reason", "index_reason", 280.0),
    col("Canonical", "canonical", 280.0),
    col("Meta robots", "meta_robots", 120.0),
    col("X-Robots-Tag", "x_robots", 120.0),
    col("Redirect target", "redirect_target", 280.0),
    col("Final status", "final_status", 70.0),
    col("Normalize URL", "normalized", 320.0),
    col("Content hash", "content_hash", 130.0),
    col("Error / block", "error", 280.0),
];

/// Cell text; single source for the screen and CSV.
pub fn cell_text(column: &Column, value: Value) -> String {
    let text = match value {
        Value::Null => String::new(),
        Value::Integer(i) => i.to_string(),
        Value::Real(f) => f.to_string(),
        Value::Text(s) => s,
        Value::Blob(_) => String::new(),
    };
    match (column.sql, text.as_str()) {
        ("status" | "final_status", "0") => String::new(),
        ("final_status", "-1") => "unreachable".into(),
        ("depth", "-1") => "—".into(),
        ("state", s) => state_label(s).into(),
        ("kind", "page") => "page".into(),
        ("kind", "image") => "image".into(),
        _ => text,
    }
}

pub fn state_label(state: &str) -> &str {
    match state {
        "pending" => "Pending",
        "in_progress" => "Fetching",
        "done" => "Completed",
        "blocked" => "Blocked",
        "error" => "Error",
        other => other,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Pages,
    Images,
    Ok,
    Redirect,
    ClientError,
    ServerError,
    Failed,
    Blocked,
    NotIndexable,
    WithIssues,
}

impl Filter {
    pub const ALL: [(Filter, &'static str); 11] = [
        (Filter::All, "All"),
        (Filter::Pages, "Pages"),
        (Filter::Images, "Images"),
        (Filter::Ok, "2xx"),
        (Filter::Redirect, "3xx"),
        (Filter::ClientError, "4xx"),
        (Filter::ServerError, "5xx"),
        (Filter::Failed, "Connection error"),
        (Filter::Blocked, "Blocked"),
        (Filter::NotIndexable, "Non-indexable"),
        (Filter::WithIssues, "With issues"),
    ];

    fn sql(self) -> Option<&'static str> {
        Some(match self {
            Filter::All => return None,
            Filter::Pages => "kind = 'page'",
            Filter::Images => "kind = 'image'",
            Filter::Ok => "status BETWEEN 200 AND 299",
            Filter::Redirect => "status BETWEEN 300 AND 399",
            Filter::ClientError => "status BETWEEN 400 AND 499",
            Filter::ServerError => "status BETWEEN 500 AND 599",
            Filter::Failed => "state = 'error'",
            Filter::Blocked => "state = 'blocked'",
            Filter::NotIndexable => "indexable = 'No'",
            Filter::WithIssues => "issue_count > 0",
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GridQuery {
    pub crawl_id: i64,
    pub search: String,
    pub filter: Filter,
    /// Only URLs that have a finding for this rule.
    pub rule: Option<String>,
    /// Index into `COLUMNS`; None = discovery order.
    pub sort: Option<usize>,
    pub descending: bool,
}

impl GridQuery {
    fn sort_column(&self) -> &'static str {
        self.sort
            .and_then(|i| COLUMNS.get(i))
            .map_or("url_id", |c| c.sql)
    }

    fn where_clause(&self) -> (String, Vec<Value>) {
        let mut sql = "crawl_id = ?".to_owned();
        let mut args = vec![Value::Integer(self.crawl_id)];
        if let Some(f) = self.filter.sql() {
            sql.push_str(" AND ");
            sql.push_str(f);
        }
        let search = self.search.trim();
        if !search.is_empty() {
            let escaped = search
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            sql.push_str(" AND (url LIKE ? ESCAPE '\\' OR title LIKE ? ESCAPE '\\')");
            let pattern = Value::Text(format!("%{escaped}%"));
            args.push(pattern.clone());
            args.push(pattern);
        }
        if let Some(rule) = &self.rule {
            sql.push_str(&format!(
                " AND url_id IN (SELECT f.url_id FROM findings f
                   WHERE f.crawl_id = ? AND f.rule = ? AND {VISIBLE})"
            ));
            args.push(Value::Integer(self.crawl_id));
            args.push(Value::Text(rule.clone()));
        }
        (sql, args)
    }

    fn order(&self) -> String {
        let direction = if self.descending { "DESC" } else { "ASC" };
        match self.sort_column() {
            "url_id" => format!("url_id {direction}"),
            c => format!("{c} {direction}, url_id {direction}"),
        }
    }
}

/// Key for requesting the rows after a page's last row.
#[derive(Clone, Debug, PartialEq)]
pub struct Cursor {
    pub value: Value,
    pub id: i64,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub id: i64,
    pub cells: Vec<String>,
    pub cursor: Cursor,
}

fn select_list(sort: &str) -> String {
    let columns: Vec<&str> = COLUMNS.iter().map(|c| c.sql).collect();
    format!("url_id, {sort}, {}", columns.join(", "))
}

fn read_row(row: &rusqlite::Row) -> rusqlite::Result<Row> {
    let id = row.get(0)?;
    let cells = COLUMNS
        .iter()
        .enumerate()
        .map(|(i, c)| Ok(cell_text(c, row.get(i + 2)?)))
        .collect::<rusqlite::Result<_>>()?;
    Ok(Row {
        id,
        cells,
        cursor: Cursor {
            value: row.get(1)?,
            id,
        },
    })
}

pub fn count(conn: &Connection, query: &GridQuery) -> Result<usize> {
    let (filter, args) = query.where_clause();
    Ok(conn.query_row(
        &format!("SELECT COUNT(*) FROM url_grid WHERE {filter}"),
        params_from_iter(args),
        |r| r.get(0),
    )?)
}

/// Keyset based when `after` is given, otherwise by `offset` (only ids are
/// skipped; the wide rows are read afterwards).
pub fn page(
    conn: &Connection,
    query: &GridQuery,
    after: Option<&Cursor>,
    offset: usize,
    limit: usize,
) -> Result<Vec<Row>> {
    let (mut filter, mut args) = query.where_clause();
    let sort = query.sort_column();
    let select = select_list(sort);
    let order = query.order();
    let sql = if let Some(cursor) = after {
        let op = if query.descending { "<" } else { ">" };
        if sort == "url_id" {
            filter.push_str(&format!(" AND url_id {op} ?"));
        } else {
            filter.push_str(&format!(" AND ({sort}, url_id) {op} (?, ?)"));
            args.push(cursor.value.clone());
        }
        args.push(Value::Integer(cursor.id));
        args.push(Value::Integer(limit as i64));
        format!("SELECT {select} FROM url_grid WHERE {filter} ORDER BY {order} LIMIT ?")
    } else {
        args.push(Value::Integer(limit as i64));
        args.push(Value::Integer(offset as i64));
        format!(
            "SELECT {select} FROM url_grid WHERE url_id IN
                 (SELECT url_id FROM url_grid WHERE {filter} ORDER BY {order} LIMIT ? OFFSET ?)
             ORDER BY {order}"
        )
    };
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt
        .query_map(params_from_iter(args), read_row)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// All filtered rows in on-screen order (for export, streamed).
pub fn for_each_row(
    conn: &Connection,
    query: &GridQuery,
    mut f: impl FnMut(Row) -> Result<()>,
) -> Result<usize> {
    let (filter, args) = query.where_clause();
    let sql = format!(
        "SELECT {} FROM url_grid WHERE {filter} ORDER BY {}",
        select_list(query.sort_column()),
        query.order()
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(args))?;
    let mut n = 0;
    while let Some(row) = rows.next()? {
        f(read_row(row)?)?;
        n += 1;
    }
    Ok(n)
}

#[derive(Clone, Debug)]
pub struct ProjectRow {
    pub id: i64,
    pub name: String,
    pub start_url: String,
    pub crawls: Vec<CrawlRow>,
}

#[derive(Clone, Debug)]
pub struct CrawlRow {
    pub id: i64,
    pub project_id: i64,
    /// Formatted in local time.
    pub created: String,
    pub status: String,
}

pub fn projects(conn: &Connection) -> Result<Vec<ProjectRow>> {
    let mut projects: Vec<ProjectRow> = conn
        .prepare("SELECT id, name, start_url FROM projects ORDER BY id DESC")?
        .query_map([], |r| {
            Ok(ProjectRow {
                id: r.get(0)?,
                name: r.get(1)?,
                start_url: r.get(2)?,
                crawls: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut stmt = conn.prepare(
        "SELECT id, project_id, strftime('%Y-%m-%d %H:%M', created_at, 'unixepoch', 'localtime'),
                status FROM crawls WHERE project_id = ?1 ORDER BY id DESC",
    )?;
    for project in &mut projects {
        project.crawls = stmt
            .query_map([project.id], |r| {
                Ok(CrawlRow {
                    id: r.get(0)?,
                    project_id: r.get(1)?,
                    created: r.get(2)?,
                    status: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
    }
    Ok(projects)
}

#[derive(Clone, Debug, Default)]
pub struct CrawlSummary {
    pub status: String,
    pub url_limit_hit: bool,
    pub depth_limit_hit: bool,
    pub note: String,
    pub pending: usize,
    pub done: usize,
    pub blocked: usize,
    pub errors: usize,
}

impl CrawlSummary {
    pub fn total(&self) -> usize {
        self.pending + self.done + self.blocked + self.errors
    }
}

pub fn summary(conn: &Connection, crawl_id: i64) -> Result<CrawlSummary> {
    let mut s = conn.query_row(
        "SELECT status, url_limit_hit, depth_limit_hit, note FROM crawls WHERE id = ?1",
        [crawl_id],
        |r| {
            Ok(CrawlSummary {
                status: r.get(0)?,
                url_limit_hit: r.get(1)?,
                depth_limit_hit: r.get(2)?,
                note: r.get(3)?,
                ..Default::default()
            })
        },
    )?;
    let mut stmt = conn.prepare_cached(
        "SELECT state, COUNT(*) FROM crawl_urls WHERE crawl_id = ?1 GROUP BY state",
    )?;
    let mut rows = stmt.query([crawl_id])?;
    while let Some(r) = rows.next()? {
        let n: usize = r.get(1)?;
        match r.get::<_, String>(0)?.as_str() {
            "done" => s.done += n,
            "blocked" => s.blocked += n,
            "error" => s.errors += n,
            _ => s.pending += n,
        }
    }
    Ok(s)
}

#[derive(Clone, Debug)]
pub struct IssueRow {
    pub rule: String,
    pub severity: i64,
    pub urls: usize,
}

pub fn issues(conn: &Connection, crawl_id: i64) -> Result<Vec<IssueRow>> {
    let rows = conn
        .prepare_cached(
            &format!(
                "SELECT f.rule, MAX(f.severity), COUNT(DISTINCT f.url_id) FROM findings f
                 WHERE f.crawl_id = ?1 AND {VISIBLE} GROUP BY f.rule ORDER BY 2 DESC, 3 DESC, f.rule"
            ),
        )?
        .query_map([crawl_id], |r| {
            Ok(IssueRow {
                rule: r.get(0)?,
                severity: r.get(1)?,
                urls: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

#[derive(Clone, Debug, PartialEq)]
pub struct TopPage {
    pub url_id: i64,
    pub url: String,
    pub findings: usize,
    pub errors: usize,
}

/// Pages with the most visible findings: error count first, then total, then URL.
pub fn top_pages(conn: &Connection, crawl_id: i64, limit: usize) -> Result<Vec<TopPage>> {
    let pages = conn
        .prepare(&format!(
            "SELECT f.url_id, u.url, COUNT(*), SUM(f.severity = 3) FROM findings f
             JOIN crawl_urls u ON u.id = f.url_id
             WHERE f.crawl_id = ?1 AND {VISIBLE}
             GROUP BY f.url_id ORDER BY 4 DESC, 3 DESC, u.url LIMIT ?2"
        ))?
        .query_map(params![crawl_id, limit as i64], |r| {
            Ok(TopPage {
                url_id: r.get(0)?,
                url: r.get(1)?,
                findings: r.get::<_, i64>(2)? as usize,
                errors: r.get::<_, i64>(3)? as usize,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(pages)
}

/// The finding types to fix first: highest severity, then most affected URLs.
pub fn fix_first(conn: &Connection, crawl_id: i64, limit: usize) -> Result<Vec<IssueRow>> {
    let mut all = issues(conn, crawl_id)?;
    all.truncate(limit);
    Ok(all)
}

/// Health summary shown on the dashboard.
#[derive(Clone, Copy, Debug, Default)]
pub struct Health {
    /// Number of URLs that returned a response or a connection error.
    pub checked: usize,
    /// Number of affected URLs per severity.
    pub errors: usize,
    pub warnings: usize,
    pub notices: usize,
}

impl Health {
    /// Percentage of URLs without error-level findings (rounded down,
    /// so a single error never shows as 100).
    pub fn score(&self) -> Option<u32> {
        (self.checked > 0).then(|| {
            let healthy = self.checked.saturating_sub(self.errors);
            (healthy * 100 / self.checked) as u32
        })
    }
}

pub fn health(conn: &Connection, crawl_id: i64) -> Result<Health> {
    let checked = conn.query_row(
        "SELECT COUNT(*) FROM url_grid WHERE crawl_id = ?1 AND state IN ('done', 'error')",
        [crawl_id],
        |r| r.get(0),
    )?;
    let health = conn.query_row(
        &format!(
            "SELECT COUNT(DISTINCT CASE WHEN f.severity = 3 THEN f.url_id END),
                    COUNT(DISTINCT CASE WHEN f.severity = 2 THEN f.url_id END),
                    COUNT(DISTINCT CASE WHEN f.severity = 1 THEN f.url_id END)
             FROM findings f WHERE f.crawl_id = ?1 AND {VISIBLE}"
        ),
        [crawl_id],
        |r| {
            Ok(Health {
                checked,
                errors: r.get(0)?,
                warnings: r.get(1)?,
                notices: r.get(2)?,
            })
        },
    )?;
    Ok(health)
}

#[derive(Clone, Debug, PartialEq)]
pub struct SitemapRow {
    pub url: String,
    /// `crawled`, `redirect`, `client_error`, `server_error`, `not_indexable`, `blocked`,
    /// `error` (connection problem) or `not_crawled`.
    pub state: String,
}

#[derive(Clone, Debug, Default)]
pub struct SitemapView {
    /// `found`, `missing`, `unreachable`, or empty when robots.txt was not fetched.
    pub robots_state: String,
    pub robots_txt: String,
    pub rows: Vec<SitemapRow>,
    /// Indexable pages that returned 200 but are not listed in any sitemap.
    pub missing_from_sitemap: usize,
}

pub fn sitemap_view(conn: &Connection, crawl_id: i64) -> Result<SitemapView> {
    let (robots_state, robots_txt) = conn.query_row(
        "SELECT robots_state, robots_txt FROM crawls WHERE id = ?1",
        [crawl_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let rows = conn
        .prepare(
            "SELECT s.url, g.state, g.status, g.indexable FROM seeds s
             LEFT JOIN url_grid g ON g.crawl_id = s.crawl_id AND g.normalized = s.norm
             WHERE s.crawl_id = ?1 AND s.origin = 'sitemap' ORDER BY s.rowid",
        )?
        .query_map([crawl_id], |r| {
            let state: Option<String> = r.get(1)?;
            let status: Option<i64> = r.get(2)?;
            let indexable: Option<String> = r.get(3)?;
            Ok(SitemapRow {
                url: r.get(0)?,
                state: sitemap_state(state.as_deref(), status.unwrap_or(0), indexable.as_deref()),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let missing: i64 = conn.query_row(
        "SELECT COUNT(*) FROM url_grid WHERE crawl_id = ?1 AND kind = 'page'
         AND indexable = 'Yes' AND status BETWEEN 200 AND 299
         AND normalized NOT IN (SELECT norm FROM seeds WHERE crawl_id = ?1 AND origin = 'sitemap')",
        [crawl_id],
        |r| r.get(0),
    )?;
    Ok(SitemapView {
        robots_state,
        robots_txt,
        rows,
        missing_from_sitemap: missing as usize,
    })
}

fn sitemap_state(state: Option<&str>, status: i64, indexable: Option<&str>) -> String {
    match (state, status) {
        (None, _) | (Some("pending" | "in_progress"), _) => "not_crawled",
        (Some("blocked"), _) => "blocked",
        (_, 300..=399) => "redirect",
        (_, 400..=499) => "client_error",
        (_, 500..) => "server_error",
        (Some("error"), _) => "error",
        _ if indexable == Some("No") => "not_indexable",
        _ => "crawled",
    }
    .to_owned()
}

pub const EXTERNAL_LIMIT: usize = 5000;

#[derive(Clone, Debug)]
pub struct ExternalRow {
    pub url: String,
    pub kind: String,
    pub links: usize,
    pub pages: usize,
    pub anchor: String,
    /// Example source page.
    pub source_id: i64,
    pub source: String,
}

/// Targets on other domains, most linked-to first.
pub fn external_links(conn: &Connection, crawl_id: i64) -> Result<Vec<ExternalRow>> {
    let rows = conn
        .prepare_cached(
            "SELECT e.target_url, e.kind, e.links, e.pages, e.anchor, e.source_id, s.url
             FROM (SELECT target_url, kind, COUNT(*) AS links,
                          COUNT(DISTINCT source_id) AS pages, MAX(anchor) AS anchor,
                          MIN(source_id) AS source_id
                   FROM links WHERE crawl_id = ?1 AND internal = 0
                   GROUP BY target_url, kind
                   ) e
             JOIN url_grid s ON s.url_id = e.source_id
             ORDER BY e.pages DESC, e.target_url",
        )?
        .query_map([crawl_id], |r| {
            Ok(ExternalRow {
                url: r.get(0)?,
                kind: r.get(1)?,
                links: r.get(2)?,
                pages: r.get(3)?,
                anchor: r.get(4)?,
                source_id: r.get(5)?,
                source: r.get(6)?,
            })
        })?
        // The limit is applied after same-domain targets are removed.
        .filter(|row| {
            row.as_ref().map_or(true, |r| {
                !crate::crawler::urls::same_site(&r.source, &r.url)
            })
        })
        .take(EXTERNAL_LIMIT)
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

#[derive(Clone, Debug)]
pub struct LinkRow {
    /// The crawled URL at the other end, if any.
    pub url_id: Option<i64>,
    pub url: String,
    pub kind: String,
    pub anchor: String,
    pub rel: String,
    pub position: String,
    pub status: i64,
    pub internal: bool,
    /// Same domain even though out of scope (e.g. a subdomain).
    pub same_site: bool,
}

#[derive(Clone, Debug)]
pub struct FindingRow {
    pub rule: String,
    pub severity: i64,
    pub evidence: String,
    pub target: String,
    pub target_id: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct Detail {
    pub id: i64,
    pub url: String,
    /// (field, value)
    pub fields: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub inlinks: Vec<LinkRow>,
    pub outlinks: Vec<LinkRow>,
    pub redirects: Vec<(u16, String, String)>,
    pub redirect_loop: bool,
    pub findings: Vec<FindingRow>,
}

const LINK_LIMIT: usize = 2000;

pub fn detail(conn: &Connection, url_id: i64) -> Result<Option<Detail>> {
    let found: Option<(i64, String, Row)> = conn
        .query_row(
            &format!(
                "SELECT {}, crawl_id, normalized FROM url_grid WHERE url_id = ?1",
                select_list("url_id")
            ),
            [url_id],
            |r| {
                Ok((
                    r.get(COLUMNS.len() + 2)?,
                    r.get(COLUMNS.len() + 3)?,
                    read_row(r)?,
                ))
            },
        )
        .optional()?;
    let Some((crawl_id, norm, row)) = found else {
        return Ok(None);
    };
    let mut detail = Detail {
        id: url_id,
        url: norm.clone(),
        fields: COLUMNS
            .iter()
            .zip(row.cells)
            .map(|(c, v)| (c.title.to_owned(), v))
            .collect(),
        ..Default::default()
    };
    if let Some(from) = conn
        .query_row(
            "SELECT discovered_from FROM crawl_urls WHERE id = ?1",
            [url_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        detail.fields.push(("Discovered from".into(), from));
    }
    // All values of multi-valued fields.
    let facts: Option<[String; 5]> = conn
        .query_row(
            "SELECT titles, descriptions, h1, h2, canonicals FROM page_facts WHERE url_id = ?1",
            [url_id],
            |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?]),
        )
        .optional()?;
    if let Some(facts) = facts {
        for (name, json) in ["title", "description", "H1", "H2", "canonical"]
            .iter()
            .zip(facts)
        {
            let values: Vec<String> = serde_json::from_str(&json)?;
            if values.len() > 1 {
                detail
                    .fields
                    .push((format!("All {name} values"), values.join("\n")));
            }
        }
    }
    if let Some(json) = conn
        .query_row(
            "SELECT headers FROM responses WHERE url_id = ?1",
            [url_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        detail.headers = serde_json::from_str(&json)?;
    }

    let link = |r: &rusqlite::Row| {
        Ok(LinkRow {
            url_id: r.get(0)?,
            url: r.get(1)?,
            kind: r.get(2)?,
            anchor: r.get(3)?,
            rel: r.get(4)?,
            position: r.get(5)?,
            status: r.get::<_, Option<i64>>(6)?.unwrap_or(0),
            internal: r.get(7)?,
            same_site: false,
        })
    };
    detail.inlinks = conn
        .prepare(
            "SELECT s.url_id, s.url, l.kind, l.anchor, l.rel, l.position, s.status, l.internal
             FROM links l JOIN url_grid s ON s.url_id = l.source_id
             WHERE l.crawl_id = ?1 AND l.target_norm = ?2 ORDER BY l.id LIMIT ?3",
        )?
        .query_map(params![crawl_id, norm, LINK_LIMIT], link)?
        .collect::<rusqlite::Result<_>>()?;
    detail.outlinks = conn
        .prepare(
            "SELECT t.url_id, l.target_url, l.kind, l.anchor, l.rel, l.position, t.status,
                    l.internal
             FROM links l LEFT JOIN url_grid t
                  ON t.crawl_id = l.crawl_id AND t.normalized = l.target_norm
             WHERE l.source_id = ?1 ORDER BY l.id LIMIT ?2",
        )?
        .query_map(params![url_id, LINK_LIMIT], link)?
        .collect::<rusqlite::Result<_>>()?;

    for l in &mut detail.outlinks {
        l.same_site = l.internal || crate::crawler::urls::same_site(&detail.url, &l.url);
    }

    // Walk from step 1 so the chain can also be shown during a live crawl.
    let mut hops = HashMap::new();
    let mut next = norm.clone();
    let mut stmt = conn.prepare(
        "SELECT r.status, r.from_url, r.location, r.target_norm, r.in_scope
         FROM crawl_urls u JOIN redirects r ON r.url_id = u.id AND r.step = 1
         WHERE u.crawl_id = ?1 AND u.norm = ?2",
    )?;
    while !hops.contains_key(&next) && hops.len() < 100 {
        let hop = stmt
            .query_row(params![crawl_id, next], |r| {
                Ok(Hop {
                    status: r.get(0)?,
                    from: r.get(1)?,
                    location: r.get(2)?,
                    target_norm: r.get(3)?,
                    in_scope: r.get(4)?,
                })
            })
            .optional()?;
        let Some(hop) = hop else { break };
        let from = std::mem::replace(&mut next, hop.target_norm.clone());
        hops.insert(from, hop);
    }
    let (chain, end) = walk_chain(&hops, &norm);
    detail.redirect_loop = end == crate::audit::site::ChainEnd::Loop;
    detail.redirects = chain
        .into_iter()
        .map(|h| (h.status, h.from, h.location))
        .collect();

    detail.findings = conn
        .prepare(&format!(
            "SELECT f.rule, f.severity, f.evidence, f.target, t.url_id FROM findings f
             LEFT JOIN url_grid t ON t.crawl_id = f.crawl_id AND t.normalized = f.target
             WHERE f.url_id = ?1 AND {VISIBLE} ORDER BY f.severity DESC, f.id LIMIT 500"
        ))?
        .query_map([url_id], |r| {
            Ok(FindingRow {
                rule: r.get(0)?,
                severity: r.get(1)?,
                evidence: r.get(2)?,
                target: r.get(3)?,
                target_id: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some(detail))
}
