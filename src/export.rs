//! CSV and markdown output. The table export uses the same query builder as the screen.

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

/// What the markdown report contains.
#[derive(Clone, Debug, PartialEq)]
pub struct ReportOptions {
    /// Lowest severity listed: 3 errors only, 2 errors and warnings, 1 everything.
    pub min_severity: i64,
    /// At most this many affected URLs are listed per finding type.
    pub urls_per_rule: usize,
    /// Adds a "Changes since previous crawl" section compared with this crawl.
    pub compare_with: Option<i64>,
}

impl Default for ReportOptions {
    fn default() -> Self {
        Self {
            min_severity: 1,
            urls_per_rule: 25,
            compare_with: None,
        }
    }
}

/// One line of text: markdown tables and lists must not break on crawled text.
fn inline(value: &str) -> String {
    value
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
        .replace('|', "\\|")
}

/// A markdown report of the crawl for people and AI assistants. Returns the number of findings.
pub fn markdown_report(
    conn: &Connection,
    crawl_id: i64,
    options: &ReportOptions,
    path: &Path,
) -> Result<usize> {
    use crate::audit::rules::{ERROR, WARNING, rule_title};
    use crate::storage::ignore::VISIBLE;
    use crate::storage::queries::{health, issues, summary};
    use crate::ui::findings::hint;

    let (project, start_url, created, status): (String, String, String, String) = conn.query_row(
        "SELECT p.name, p.start_url,
                strftime('%Y-%m-%d %H:%M', c.created_at, 'unixepoch', 'localtime'), c.status
         FROM crawls c JOIN projects p ON p.id = c.project_id WHERE c.id = ?1",
        [crawl_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let crawl = summary(conn, crawl_id)?;
    let health = health(conn, crawl_id)?;
    let issues: Vec<_> = issues(conn, crawl_id)?
        .into_iter()
        .filter(|i| i.severity >= options.min_severity)
        .collect();

    let mut md = String::new();
    md.push_str(&format!("# SEO crawl report: {project}\n\n"));
    md.push_str(&format!(
        "- Site: {start_url}\n- Crawl started: {created} (status: {status})\n\
         - URLs: {} total, {} crawled, {} blocked, {} errors\n",
        crawl.total(),
        crawl.done,
        crawl.blocked,
        crawl.errors
    ));
    if let Some(score) = health.score() {
        md.push_str(&format!(
            "- URLs without errors: {score}% ({} with errors, {} with warnings, {} with notices)\n",
            health.errors, health.warnings, health.notices
        ));
    }
    if crawl.url_limit_hit || crawl.depth_limit_hit || status != "completed" {
        md.push_str("- Note: the crawl is incomplete, so the findings may be partial.\n");
    }
    let which = match options.min_severity {
        3 => "errors only",
        2 => "errors and warnings",
        _ => "all findings",
    };
    md.push_str(&format!(
        "- Filters: {which}; up to {} {} per finding\n",
        options.urls_per_rule,
        if options.urls_per_rule == 1 {
            "URL"
        } else {
            "URLs"
        }
    ));
    md.push_str(
        "\nThis report was produced by Analixy Crawler. Findings are ordered by priority. \
         Each one has a suggested fix and the affected URLs with evidence. \
         Use it to plan and apply SEO fixes, starting with the errors.\n\n",
    );

    if let Some(baseline) = options.compare_with {
        changes_section(&mut md, conn, baseline, crawl_id, options)?;
    }

    md.push_str("## Summary\n\n| Priority | Finding | Affected URLs |\n|---|---|---|\n");
    for i in &issues {
        let level = match i.severity {
            ERROR => "Error",
            WARNING => "Warning",
            _ => "Notice",
        };
        md.push_str(&format!(
            "| {level} | {} | {} |\n",
            rule_title(&i.rule),
            i.urls
        ));
    }
    if issues.is_empty() {
        md.push_str("| - | No findings | 0 |\n");
    }

    let mut stmt = conn.prepare(&format!(
        "SELECT u.url, f.evidence, f.target FROM findings f
         JOIN crawl_urls u ON u.id = f.url_id
         WHERE f.crawl_id = ?1 AND f.rule = ?2 AND {VISIBLE} ORDER BY u.url, f.id"
    ))?;
    let mut total = 0;
    for issue in &issues {
        let level = match issue.severity {
            ERROR => "Error",
            WARNING => "Warning",
            _ => "Notice",
        };
        md.push_str(&format!(
            "\n## {} ({level}, {} URLs)\n\n",
            rule_title(&issue.rule),
            issue.urls
        ));
        let fix = hint(&issue.rule);
        if !fix.is_empty() {
            md.push_str(&format!("Suggested fix: {fix}\n\n"));
        }
        let mut rows = stmt.query(rusqlite::params![crawl_id, issue.rule])?;
        let mut shown = 0;
        let mut count = 0;
        while let Some(r) = rows.next()? {
            count += 1;
            if shown < options.urls_per_rule {
                shown += 1;
                let evidence = inline(&r.get::<_, String>(1)?);
                md.push_str(&format!("- {}", r.get::<_, String>(0)?));
                if !evidence.is_empty() {
                    md.push_str(&format!("\n  - {evidence}"));
                }
                md.push('\n');
            }
        }
        total += count;
        if count > shown {
            md.push_str(&format!(
                "- … and {} more (see the CSV export for the full list)\n",
                count - shown
            ));
        }
    }
    std::fs::write(path, md)
        .with_context(|| format!("Could not write file: {}", path.display()))?;
    Ok(total)
}

/// "Changes since previous crawl": counts, then the new and resolved findings.
fn changes_section(
    md: &mut String,
    conn: &Connection,
    baseline: i64,
    current: i64,
    options: &ReportOptions,
) -> Result<()> {
    use crate::audit::rules::{INFO, rule_title, severity};
    use crate::storage::compare::{FindingKey, compare};

    let c = compare(conn, baseline, current)?;
    let created: String = conn.query_row(
        "SELECT strftime('%Y-%m-%d %H:%M', created_at, 'unixepoch', 'localtime')
         FROM crawls WHERE id = ?1",
        [baseline],
        |r| r.get(0),
    )?;
    let keep = |k: &&FindingKey| severity(&k.rule) >= options.min_severity;
    let new: Vec<&FindingKey> = c.new.iter().filter(keep).collect();
    let resolved: Vec<&FindingKey> = c.resolved.iter().filter(keep).collect();
    // The exact totals cover every severity; with a filter, count what is listed.
    let unfiltered = options.min_severity <= INFO;
    let new_n = if unfiltered { c.new_total } else { new.len() };
    let resolved_n = if unfiltered {
        c.resolved_total
    } else {
        resolved.len()
    };
    md.push_str(&format!(
        "## Changes since previous crawl\n\nCompared with the crawl from {created}.\n\n\
         - New: {new_n}\n- Resolved: {resolved_n}\n"
    ));
    if unfiltered {
        md.push_str(&format!("- Ongoing: {}\n", c.ongoing));
    }
    for (title, items, total) in [
        ("New findings", &new, new_n),
        ("Resolved findings", &resolved, resolved_n),
    ] {
        if items.is_empty() {
            continue;
        }
        md.push_str(&format!("\n### {title}\n\n"));
        for key in items.iter().take(options.urls_per_rule) {
            md.push_str(&format!("- {}: {}", rule_title(&key.rule), key.url));
            if !key.target.is_empty() {
                md.push_str(&format!(" (target: {})", inline(&key.target)));
            }
            md.push('\n');
        }
        if total > options.urls_per_rule.min(items.len()) {
            md.push_str(&format!(
                "- … and {} more\n",
                total - options.urls_per_rule.min(items.len())
            ));
        }
    }
    md.push('\n');
    Ok(())
}
