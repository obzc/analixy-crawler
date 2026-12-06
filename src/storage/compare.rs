//! Comparison of two crawls of the same project.

use super::ignore::VISIBLE;
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};

/// At most this many entries are returned per list; the totals stay exact.
pub const LIST_LIMIT: usize = 500;

/// A finding is identified across crawls by its rule, the page and its target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindingKey {
    pub rule: String,
    pub url: String,
    pub target: String,
}

#[derive(Clone, Debug, Default)]
pub struct Comparison {
    pub baseline: i64,
    pub current: i64,
    /// Findings only in the current crawl (capped at [`LIST_LIMIT`]).
    pub new: Vec<FindingKey>,
    pub new_total: usize,
    /// Findings only in the baseline (capped at [`LIST_LIMIT`]).
    pub resolved: Vec<FindingKey>,
    pub resolved_total: usize,
    /// Findings present in both.
    pub ongoing: usize,
    /// `(rule, affected URLs in the baseline, affected URLs now)`, only where they differ.
    pub rule_deltas: Vec<(String, i64, i64)>,
    pub new_urls: Vec<String>,
    pub new_urls_total: usize,
    pub removed_urls: Vec<String>,
    pub removed_urls_total: usize,
}

/// Distinct visible finding keys of the crawl bound to the given parameter.
fn keys(param: &str) -> String {
    format!(
        "SELECT f.rule, u.norm, f.target FROM findings f
         JOIN crawl_urls u ON u.id = f.url_id
         WHERE f.crawl_id = {param} AND {VISIBLE}"
    )
}

fn affected(param: &str, baseline: bool) -> String {
    let (b, c) = if baseline {
        ("COUNT(DISTINCT u.norm)", "0")
    } else {
        ("0", "COUNT(DISTINCT u.norm)")
    };
    format!(
        "SELECT f.rule AS rule, {b} AS b, {c} AS c FROM findings f
         JOIN crawl_urls u ON u.id = f.url_id
         WHERE f.crawl_id = {param} AND {VISIBLE} GROUP BY f.rule"
    )
}

pub fn compare(conn: &Connection, baseline: i64, current: i64) -> Result<Comparison> {
    let (base, cur) = (keys("?1"), keys("?2"));
    let list = |only: &str, minus: &str| -> Result<(Vec<FindingKey>, usize)> {
        let items = conn
            .prepare(&format!(
                "{only} EXCEPT {minus} ORDER BY 1, 2, 3 LIMIT {LIST_LIMIT}"
            ))?
            .query_map([baseline, current], |r| {
                Ok(FindingKey {
                    rule: r.get(0)?,
                    url: r.get(1)?,
                    target: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let total: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM ({only} EXCEPT {minus})"),
            [baseline, current],
            |r| r.get(0),
        )?;
        Ok((items, total as usize))
    };
    let (new, new_total) = list(&cur, &base)?;
    let (resolved, resolved_total) = list(&base, &cur)?;
    let ongoing: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM ({cur} INTERSECT {base})"),
        [baseline, current],
        |r| r.get(0),
    )?;
    let rule_deltas = conn
        .prepare(&format!(
            "SELECT rule, MAX(b), MAX(c) FROM ({} UNION ALL {})
             GROUP BY rule HAVING MAX(b) <> MAX(c) ORDER BY rule",
            affected("?1", true),
            affected("?2", false)
        ))?
        .query_map([baseline, current], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let urls = |only: &str, minus: &str| -> Result<(Vec<String>, usize)> {
        let diff = format!(
            "SELECT norm FROM crawl_urls WHERE crawl_id = {only}
             EXCEPT SELECT norm FROM crawl_urls WHERE crawl_id = {minus}"
        );
        let items = conn
            .prepare(&format!("{diff} ORDER BY 1 LIMIT {LIST_LIMIT}"))?
            .query_map([baseline, current], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let total: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM ({diff})"),
            [baseline, current],
            |r| r.get(0),
        )?;
        Ok((items, total as usize))
    };
    let (new_urls, new_urls_total) = urls("?2", "?1")?;
    let (removed_urls, removed_urls_total) = urls("?1", "?2")?;
    Ok(Comparison {
        baseline,
        current,
        new,
        new_total,
        resolved,
        resolved_total,
        ongoing: ongoing as usize,
        rule_deltas,
        new_urls,
        new_urls_total,
        removed_urls,
        removed_urls_total,
    })
}

/// The latest completed crawl of the same project that is older than this one.
pub fn previous_crawl(conn: &Connection, crawl_id: i64) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM crawls
             WHERE project_id = (SELECT project_id FROM crawls WHERE id = ?1)
               AND id < ?1 AND status = 'completed'
             ORDER BY id DESC LIMIT 1",
            [crawl_id],
            |r| r.get(0),
        )
        .optional()?)
}
