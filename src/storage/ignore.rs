//! Project-level ignore rules. Findings stay stored; reads hide the ones a rule matches.

use crate::model::now;
use anyhow::Result;
use rusqlite::{Connection, params};

#[derive(Clone, Debug, PartialEq)]
pub struct IgnoreRule {
    pub id: i64,
    /// Rule id such as `broken_internal_link`; empty matches every rule.
    pub rule: String,
    /// SQLite GLOB pattern for the page's normalized URL; empty matches every page.
    pub url_pattern: String,
    /// SQLite GLOB pattern for the finding's target; empty matches every target.
    pub target_pattern: String,
}

/// SQL condition for a `findings` row aliased `f`: true when no ignore rule of the
/// finding's project matches it.
pub const VISIBLE: &str = "NOT EXISTS (
    SELECT 1 FROM ignore_rules r
    JOIN crawls c ON c.id = f.crawl_id
    JOIN crawl_urls u ON u.id = f.url_id
    WHERE r.project_id = c.project_id
      AND r.rule IN ('', f.rule)
      AND (r.url_pattern = '' OR u.norm GLOB r.url_pattern)
      AND (r.target_pattern = '' OR f.target GLOB r.target_pattern))";

/// Makes `text` a GLOB pattern that matches exactly itself: `[` would open a character class.
pub fn escape_glob(text: &str) -> String {
    text.replace('[', "[[]")
}

pub fn add(
    conn: &Connection,
    project_id: i64,
    rule: &str,
    url_pattern: &str,
    target_pattern: &str,
) -> Result<i64> {
    conn.execute(
        "INSERT INTO ignore_rules (project_id, rule, url_pattern, target_pattern, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![project_id, rule, url_pattern, target_pattern, now()],
    )?;
    let id = conn.last_insert_rowid();
    refresh_project(conn, project_id)?;
    Ok(id)
}

pub fn list(conn: &Connection, project_id: i64) -> Result<Vec<IgnoreRule>> {
    let rules = conn
        .prepare(
            "SELECT id, rule, url_pattern, target_pattern FROM ignore_rules
             WHERE project_id = ?1 ORDER BY id",
        )?
        .query_map([project_id], |r| {
            Ok(IgnoreRule {
                id: r.get(0)?,
                rule: r.get(1)?,
                url_pattern: r.get(2)?,
                target_pattern: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rules)
}

pub fn delete(conn: &Connection, project_id: i64, rule_id: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM ignore_rules WHERE id = ?1 AND project_id = ?2",
        params![rule_id, project_id],
    )?;
    refresh_project(conn, project_id)
}

/// Recomputes `url_grid.issue_count` as the number of visible findings.
pub fn refresh_issue_counts(conn: &Connection, crawl_id: i64) -> Result<()> {
    conn.execute(
        &format!(
            "UPDATE url_grid SET issue_count =
                 (SELECT COUNT(*) FROM findings f WHERE f.url_id = url_grid.url_id AND {VISIBLE})
             WHERE crawl_id = ?1"
        ),
        [crawl_id],
    )?;
    Ok(())
}

fn refresh_project(conn: &Connection, project_id: i64) -> Result<()> {
    let crawls: Vec<i64> = conn
        .prepare("SELECT id FROM crawls WHERE project_id = ?1")?
        .query_map([project_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for crawl in crawls {
        refresh_issue_counts(conn, crawl)?;
    }
    Ok(())
}
