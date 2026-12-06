//! SQLite connection, migrations, project/crawl records.

pub mod compare;
pub mod ignore;
pub mod queries;
pub mod write;

use crate::model::{CrawlSettings, now};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, params};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MIGRATIONS: &[&str] = &[
    include_str!("001_init.sql"),
    include_str!("002_english_values.sql"),
    include_str!("003_ignore_rules.sql"),
    include_str!("004_sitemap_robots_hreflang.sql"),
    include_str!("005_ignore_rule_index.sql"),
];

pub mod status {
    pub const RUNNING: &str = "running";
    pub const PAUSED: &str = "paused";
    pub const INTERRUPTED: &str = "interrupted";
    pub const COMPLETED: &str = "completed";
    pub const CANCELLED: &str = "cancelled";
    pub const FAILED: &str = "failed";
}

/// Application data directory; can be overridden with `ANALIXY_DATA_DIR`.
pub fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("ANALIXY_DATA_DIR") {
        return Ok(dir.into());
    }
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let dir = if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support/AnalixyCrawler"))
    } else if cfg!(windows) {
        var("APPDATA").map(|d| d.join("AnalixyCrawler"))
    } else {
        var("XDG_DATA_HOME")
            .or_else(|| var("HOME").map(|h| h.join(".local/share")))
            .map(|d| d.join("analixy-crawler"))
    };
    dir.context("Could not determine the data directory")
}

pub fn open(path: &Path) -> Result<Connection> {
    let mut conn = Connection::open(path)
        .with_context(|| format!("Could not open database: {}", path.display()))?;
    conn.busy_timeout(Duration::from_secs(10))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    migrate(&mut conn)?;
    Ok(conn)
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let version: usize = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > MIGRATIONS.len() {
        bail!("Database is newer than this version (schema {version})");
    }
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(version) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", index + 1)?;
        tx.commit()?;
    }
    Ok(())
}

/// At startup: safely returns unfinished crawls and their requests to the queue.
/// Must only be called while no other instance is running.
pub fn recover_interrupted(conn: &Connection) -> Result<()> {
    conn.execute(
        "UPDATE crawl_urls SET state = 'pending' WHERE state = 'in_progress'",
        [],
    )?;
    conn.execute(
        "UPDATE url_grid SET state = 'pending' WHERE state = 'in_progress'",
        [],
    )?;
    conn.execute(
        "UPDATE crawls SET status = ?1 WHERE status = ?2",
        params![status::INTERRUPTED, status::RUNNING],
    )?;
    Ok(())
}

pub fn create_project(conn: &Connection, name: &str, start_url: &str) -> Result<i64> {
    conn.execute(
        "INSERT INTO projects (name, start_url, created_at) VALUES (?1, ?2, ?3)",
        params![name, start_url, now()],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn delete_project(conn: &Connection, id: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM url_grid WHERE crawl_id IN (SELECT id FROM crawls WHERE project_id = ?1)",
        [id],
    )?;
    conn.execute("DELETE FROM projects WHERE id = ?1", [id])?;
    Ok(())
}

pub fn create_crawl(conn: &Connection, project_id: i64, settings: &CrawlSettings) -> Result<i64> {
    conn.execute(
        "INSERT INTO crawls (project_id, created_at, status, settings) VALUES (?1, ?2, ?3, ?4)",
        params![
            project_id,
            now(),
            status::INTERRUPTED,
            serde_json::to_string(settings)?
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn crawl_settings(conn: &Connection, crawl_id: i64) -> Result<CrawlSettings> {
    let json: String = conn.query_row(
        "SELECT settings FROM crawls WHERE id = ?1",
        [crawl_id],
        |r| r.get(0),
    )?;
    Ok(serde_json::from_str(&json)?)
}

pub fn set_status(conn: &Connection, crawl_id: i64, value: &str) -> Result<()> {
    let finished = matches!(
        value,
        status::COMPLETED | status::CANCELLED | status::FAILED
    )
    .then(now);
    conn.execute(
        "UPDATE crawls SET status = ?2, finished_at = ?3 WHERE id = ?1",
        params![crawl_id, value, finished],
    )?;
    Ok(())
}

pub fn add_note(conn: &Connection, crawl_id: i64, note: &str) -> Result<()> {
    conn.execute(
        "UPDATE crawls SET note = substr(note || ?2 || char(10), 1, 4000) WHERE id = ?1",
        params![crawl_id, note],
    )?;
    Ok(())
}
