//! CSV output. The table export uses the same query builder as the screen.

use crate::audit::site::{BROKEN_LINKS_SQL, status_label};
use crate::storage::queries::{COLUMNS, GridQuery, for_each_row};
use anyhow::{Context, Result};
use rusqlite::Connection;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

/// A BOM is written so that Excel detects UTF-8.
fn writer(path: &Path) -> Result<csv::Writer<BufWriter<File>>> {
    let file =
        File::create(path).with_context(|| format!("Could not write file: {}", path.display()))?;
    let mut buffer = BufWriter::new(file);
    buffer.write_all("\u{feff}".as_bytes())?;
    Ok(csv::Writer::from_writer(buffer))
}

/// Text from crawled pages must not run as a formula in a spreadsheet.
fn safe(value: &str) -> std::borrow::Cow<'_, str> {
    if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{value}").into()
    } else {
        value.into()
    }
}

pub fn table_csv(conn: &Connection, query: &GridQuery, path: &Path) -> Result<usize> {
    let mut out = writer(path)?;
    out.write_record(COLUMNS.iter().map(|c| c.title))?;
    let n = for_each_row(conn, query, |row| {
        out.write_record(row.cells.iter().map(|c| safe(c).into_owned()))?;
        Ok(())
    })?;
    out.flush()?;
    Ok(n)
}

pub fn broken_links_csv(conn: &Connection, crawl_id: i64, path: &Path) -> Result<usize> {
    let mut out = writer(path)?;
    out.write_record([
        "Source URL",
        "Target URL",
        "Status code",
        "Anchor text",
        "Type",
        "rel",
        "Position",
    ])?;
    let mut stmt = conn.prepare(BROKEN_LINKS_SQL)?;
    let mut rows = stmt.query([crawl_id])?;
    let mut n = 0;
    while let Some(r) = rows.next()? {
        let kind: String = r.get(4)?;
        let record = [
            r.get::<_, String>(1)?,
            r.get(2)?,
            status_label(r.get(5)?, &r.get::<_, String>(6)?),
            r.get(7)?,
            if kind == "img" { "image" } else { "link" }.to_owned(),
            r.get(9)?,
            r.get(8)?,
        ];
        out.write_record(record.iter().map(|c| safe(c).into_owned()))?;
        n += 1;
    }
    out.flush()?;
    Ok(n)
}
