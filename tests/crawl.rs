mod common;

use analixy_crawler::crawler::{self, Control};
use analixy_crawler::model::{CrawlSettings, Mode};
use analixy_crawler::storage::queries::{self, COLUMNS, Filter, GridQuery};
use analixy_crawler::storage::{self, status};
use analixy_crawler::{export, model::Scope};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct Db {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

fn db() -> Db {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.sqlite3");
    storage::open(&path).unwrap();
    Db { _dir: dir, path }
}

fn settings(mode: Mode, start: &str) -> CrawlSettings {
    CrawlSettings {
        mode,
        start_url: start.into(),
        requests_per_second: 0.0,
        timeout_secs: 5,
        ..Default::default()
    }
}

fn create(db: &Path, settings: &CrawlSettings) -> i64 {
    let conn = storage::open(db).unwrap();
    let project = storage::create_project(&conn, "t", &settings.start_url).unwrap();
    storage::create_crawl(&conn, project, settings).unwrap()
}

fn crawl(db: &Path, settings: &CrawlSettings) -> (Connection, i64) {
    let id = create(db, settings);
    crawler::run(db, id, &Control::default()).unwrap();
    (storage::open(db).unwrap(), id)
}

/// Paths that have the rule (sorted).
fn paths(conn: &Connection, id: i64, rule: &str, base: &str) -> Vec<String> {
    conn.prepare(
        "SELECT DISTINCT u.norm FROM findings f JOIN crawl_urls u ON u.id = f.url_id
         WHERE f.crawl_id = ?1 AND f.rule = ?2 ORDER BY 1",
    )
    .unwrap()
    .query_map(rusqlite::params![id, rule], |r| r.get::<_, String>(0))
    .unwrap()
    .map(|u| u.unwrap().replace(base, ""))
    .collect()
}

fn crawled(conn: &Connection, id: i64, base: &str) -> Vec<String> {
    conn.prepare("SELECT norm FROM crawl_urls WHERE crawl_id = ?1 ORDER BY 1")
        .unwrap()
        .query_map([id], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|u| u.unwrap().replace(base, ""))
        .collect()
}

fn url_id(conn: &Connection, id: i64, url: &str) -> i64 {
    conn.query_row(
        "SELECT id FROM crawl_urls WHERE crawl_id = ?1 AND norm = ?2",
        rusqlite::params![id, url],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn site_mode_end_to_end() {
    let site = common::start(0, Duration::ZERO);
    let db = db();
    let mut config = settings(Mode::Site, &site.base);
    config.max_depth = 100;
    config.max_retries = 1;
    let (conn, id) = crawl(&db.path, &config);
    let found = |rule| paths(&conn, id, rule, &site.base);
    let summary = queries::summary(&conn, id).unwrap();
    assert_eq!(summary.status, status::COMPLETED, "{}", summary.note);
    assert_eq!(summary.pending, 0);
    assert!(!summary.url_limit_hit && !summary.depth_limit_hit);

    assert_eq!(found("http_4xx"), ["/missing", "/missing.png"]);
    assert_eq!(found("http_5xx"), ["/error"]);
    assert_eq!(found("redirect_chain"), ["/r1"]);
    assert_eq!(found("redirect_loop"), ["/loop1", "/loop2"]);
    assert_eq!(found("redirect_out_of_scope"), ["/outside"]);
    assert_eq!(found("title_duplicate"), ["/a", "/b"]);
    assert_eq!(found("noindex"), ["/noindex", "/xrobots"]);
    assert_eq!(found("canonical_other"), ["/canonical"]);
    assert_eq!(found("broken_internal_link"), ["/", "/b"]);
    assert_eq!(found("broken_image"), ["/"]);
    assert_eq!(found("image_alt_missing"), ["/"]);
    assert_eq!(found("image_alt_empty"), ["/"]);
    assert_eq!(found("robots_blocked"), ["/private/x"]);
    assert_eq!(found("sitemap_4xx"), ["/missing"]);
    assert_eq!(found("sitemap_5xx"), ["/error"]);
    assert_eq!(found("sitemap_3xx"), ["/r1"]);
    assert_eq!(found("sitemap_noindex"), ["/noindex"]);
    assert_eq!(found("sitemap_canonical_other"), ["/canonical"]);
    assert_eq!(found("orphan_candidate"), ["/orphan"]);

    // Blocked and out-of-scope URLs are not requested; each URL is requested once.
    assert_eq!(site.hits("/private/x"), 0);
    for (path, n) in site.all_hits() {
        let retried = ["/error"].contains(&path.as_str());
        assert!(n == 1 || retried, "{path} was requested {n} times");
    }

    // Depth, inlinks and navigation from a broken link to its source.
    let grid = |path: &str, column: &str| -> i64 {
        conn.query_row(
            &format!("SELECT {column} FROM url_grid WHERE crawl_id = ?1 AND normalized = ?2"),
            rusqlite::params![id, site.url(path)],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(grid("/", "depth"), 0);
    assert_eq!(grid("/deep", "depth"), 2);
    assert_eq!(grid("/final", "depth"), 1);
    assert_eq!(grid("/orphan", "depth"), -1);
    assert_eq!(grid("/missing", "inlinks"), 2);
    assert_eq!(grid("/r1", "final_status"), 200);

    let home = queries::detail(&conn, url_id(&conn, id, &site.url("/")))
        .unwrap()
        .unwrap();
    let broken = home
        .findings
        .iter()
        .find(|f| f.rule == "broken_internal_link")
        .unwrap();
    assert!(broken.evidence.contains("Missing page") && broken.evidence.contains("404"));
    let target = queries::detail(&conn, broken.target_id.unwrap())
        .unwrap()
        .unwrap();
    assert!(target.url.ends_with("/missing"));
    let source = target
        .inlinks
        .iter()
        .find(|l| l.anchor == "Missing page")
        .unwrap();
    assert_eq!(source.url_id, Some(home.id));
    assert_eq!(source.rel, "nofollow");
    assert!(
        home.outlinks
            .iter()
            .any(|l| l.url.ends_with("/a#section") && l.anchor == "Section A")
    );

    let csv = db.path.with_extension("broken.csv");
    // /→/missing, /b→/missing, /→/error (500), /→/missing.png
    assert_eq!(export::broken_links_csv(&conn, id, &csv).unwrap(), 4);
    let text = std::fs::read_to_string(csv).unwrap();
    assert!(text.contains(&format!(
        "{},{},404,Missing page",
        site.url("/"),
        site.url("/missing")
    )));

    let md = db.path.with_extension("report.md");
    let findings =
        export::markdown_report(&conn, id, &export::ReportOptions::default(), &md).unwrap();
    assert!(findings > 0);
    let report = std::fs::read_to_string(md).unwrap();
    assert!(report.starts_with("# SEO crawl report:"));
    assert!(report.contains("## Summary"));
    assert!(report.contains("## Broken internal link (Error"));
    assert!(report.contains("Suggested fix: Update the link on this page"));
    assert!(report.contains(&site.url("/missing")));
}

#[test]
fn list_mode_checks_only_given_urls() {
    let site = common::start(0, Duration::ZERO);
    let db = db();
    let mut s = settings(Mode::List, &site.base);
    s.url_list = vec![
        site.url("/"),
        site.url("/r1"),
        site.url("/missing"),
        site.url("/"),
    ];
    let (conn, id) = crawl(&db.path, &s);
    // Redirect steps are followed, page links are not.
    assert_eq!(
        crawled(&conn, id, &site.base),
        ["/", "/final", "/missing", "/r1", "/r2"]
    );
    assert_eq!(site.hits("/a"), 0);
    assert_eq!(site.hits("/"), 1);
    assert_eq!(paths(&conn, id, "redirect_chain", &site.base), ["/r1"]);
    assert!(paths(&conn, id, "orphan_candidate", &site.base).is_empty());
}

#[test]
fn sitemap_mode_with_and_without_following() {
    let site = common::start(0, Duration::ZERO);
    let db = db();
    let mut s = settings(Mode::Sitemap, &site.url("/sitemap.xml"));
    let (conn, id) = crawl(&db.path, &s);
    assert_eq!(
        crawled(&conn, id, &site.base),
        [
            "/a",
            "/canonical",
            "/error",
            "/final",
            "/missing",
            "/noindex",
            "/orphan",
            "/r1",
            "/r2"
        ]
    );
    assert_eq!(site.hits("/deep"), 0);
    assert_eq!(paths(&conn, id, "sitemap_4xx", &site.base), ["/missing"]);

    s.follow_links = true;
    let (conn, id) = crawl(&db.path, &s);
    let all = crawled(&conn, id, &site.base);
    assert!(all.contains(&"/deep".to_owned()) && all.contains(&"/orphan-child".to_owned()));
    assert_eq!(
        paths(&conn, id, "orphan_candidate", &site.base),
        ["/orphan"]
    );
}

#[test]
fn bad_sitemap_fails_with_reason() {
    let site = common::start(0, Duration::ZERO);
    let db = db();
    let id = create(
        &db.path,
        &settings(Mode::Sitemap, &site.url("/missing.xml")),
    );
    let handle = crawler::spawn(db.path.clone(), id);
    handle.wait();
    let s = queries::summary(&storage::open(&db.path).unwrap(), id).unwrap();
    assert_eq!(s.status, status::FAILED);
    assert!(s.note.contains("404"), "{}", s.note);
}

#[test]
fn limits_are_reported() {
    let site = common::start(0, Duration::ZERO);
    let db = db();
    let mut s = settings(Mode::Site, &site.url("/p/0"));
    s.use_sitemaps = false;
    s.max_urls = 5;
    let (conn, id) = crawl(&db.path, &s);
    let summary = queries::summary(&conn, id).unwrap();
    assert!(summary.url_limit_hit);
    assert_eq!(summary.total(), 5);

    s.max_urls = 100;
    s.max_depth = 3;
    let (conn, id) = crawl(&db.path, &s);
    let summary = queries::summary(&conn, id).unwrap();
    assert!(summary.depth_limit_hit);
    assert_eq!(summary.total(), 4);
}

#[test]
fn retry_after_is_honoured_without_duplicate_results() {
    let site = common::start(0, Duration::ZERO);
    let db = db();
    let mut s = settings(Mode::List, &site.base);
    s.url_list = vec![site.url("/wait429")];
    let started = Instant::now();
    let (conn, id) = crawl(&db.path, &s);
    assert!(started.elapsed() >= Duration::from_secs(1));
    assert_eq!(site.hits("/wait429"), 2);
    let rows = queries::page(
        &conn,
        &GridQuery {
            crawl_id: id,
            ..Default::default()
        },
        None,
        0,
        10,
    )
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].cells[1], "200");
}

#[test]
fn path_scope_does_not_widen() {
    let site = common::start(0, Duration::ZERO);
    let db = db();
    let mut s = settings(Mode::Site, &site.url("/p/0"));
    s.scope = Scope::Path;
    s.use_sitemaps = false;
    s.max_urls = 3;
    let (conn, id) = crawl(&db.path, &s);
    assert!(
        crawled(&conn, id, &site.base)
            .iter()
            .all(|p| p.starts_with("/p/"))
    );
}

fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let started = Instant::now();
    while !condition() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn chain_settings(base: &str) -> CrawlSettings {
    let mut s = settings(Mode::Site, &format!("{base}/p/0"));
    s.use_sitemaps = false;
    s.max_depth = 100;
    s.concurrency = 1;
    s
}

#[test]
fn pause_resume_and_cancel() {
    let site = common::start(0, Duration::from_millis(30));
    let db = db();
    let id = create(&db.path, &chain_settings(&site.base));
    let handle = crawler::spawn(db.path.clone(), id);
    let conn = storage::open(&db.path).unwrap();
    let done = || queries::summary(&conn, id).unwrap().done;
    wait_until("first results", || done() >= 5);
    handle.pause();
    wait_until("paused", || {
        queries::summary(&conn, id).unwrap().status == status::PAUSED
    });
    std::thread::sleep(Duration::from_millis(600));
    let paused_hits: usize = site.all_hits().values().sum();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(site.all_hits().values().sum::<usize>(), paused_hits);
    handle.resume();
    handle.wait();
    let summary = queries::summary(&conn, id).unwrap();
    assert_eq!(summary.status, status::COMPLETED);
    // /p/0..59
    assert_eq!(summary.done, 60);
    assert!(site.all_hits().values().all(|&n| n == 1));

    let id = create(&db.path, &chain_settings(&site.base));
    let handle = crawler::spawn(db.path.clone(), id);
    wait_until("partial result", || {
        queries::summary(&conn, id).unwrap().done >= 3
    });
    handle.cancel();
    handle.wait();
    let summary = queries::summary(&conn, id).unwrap();
    assert_eq!(summary.status, status::CANCELLED);
    assert!(summary.done >= 3 && summary.done < 60);
}

/// Run as a child process by `killed_process_resumes`.
#[test]
#[ignore]
fn child_crawl() {
    let Ok(path) = std::env::var("ANALIXY_TEST_DB") else {
        return;
    };
    let id = std::env::var("ANALIXY_TEST_CRAWL")
        .unwrap()
        .parse()
        .unwrap();
    crawler::run(Path::new(&path), id, &Control::default()).unwrap();
}

#[test]
fn killed_process_resumes() {
    let site = common::start(0, Duration::from_millis(40));
    let db = db();
    let id = create(&db.path, &chain_settings(&site.base));
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["child_crawl", "--exact", "--ignored"])
        .env("ANALIXY_TEST_DB", &db.path)
        .env("ANALIXY_TEST_CRAWL", id.to_string())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let conn = storage::open(&db.path).unwrap();
    wait_until("child process results", || {
        queries::summary(&conn, id).unwrap().done >= 8
    });
    child.kill().unwrap();
    child.wait().unwrap();

    storage::recover_interrupted(&conn).unwrap();
    let before = queries::summary(&conn, id).unwrap();
    assert_eq!(before.status, status::INTERRUPTED);
    assert!(before.done >= 8 && before.done < 60);
    let finished: Vec<String> = conn
        .prepare(
            "SELECT replace(norm, ?2, '') FROM crawl_urls WHERE crawl_id = ?1 AND state = 'done'",
        )
        .unwrap()
        .query_map(rusqlite::params![id, site.base], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let hits_before = site.all_hits();

    crawler::run(&db.path, id, &Control::default()).unwrap();
    let after = queries::summary(&conn, id).unwrap();
    assert_eq!(
        (after.status.as_str(), after.done, after.pending),
        (status::COMPLETED, 60, 0)
    );
    for path in finished {
        assert_eq!(
            site.hits(&path),
            hits_before[&path],
            "{path} was crawled again"
        );
    }
    let (facts, links): (i64, i64) = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM page_facts), (SELECT COUNT(*) FROM links)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((facts, links), (60, 59));
}

#[test]
fn paging_sorting_and_csv_agree() {
    let site = common::start(0, Duration::ZERO);
    let db = db();
    let (conn, id) = crawl(&db.path, &settings(Mode::Site, &site.base));
    for sort in [None, Some(0), Some(1), Some(5), Some(13)] {
        for descending in [false, true] {
            let query = GridQuery {
                crawl_id: id,
                sort,
                descending,
                ..Default::default()
            };
            let all: Vec<i64> = queries::page(&conn, &query, None, 0, 1000)
                .unwrap()
                .iter()
                .map(|r| r.id)
                .collect();
            assert_eq!(all.len(), queries::count(&conn, &query).unwrap());
            let mut keyset = Vec::new();
            let mut cursor = None;
            let mut offset = Vec::new();
            loop {
                let rows = queries::page(&conn, &query, cursor.as_ref(), 0, 7).unwrap();
                let Some(last) = rows.last() else { break };
                cursor = Some(last.cursor.clone());
                keyset.extend(rows.iter().map(|r| r.id));
                offset.extend(
                    queries::page(&conn, &query, None, offset.len(), 7)
                        .unwrap()
                        .iter()
                        .map(|r| r.id),
                );
            }
            assert_eq!(keyset, all, "keyset {sort:?} {descending}");
            assert_eq!(offset, all, "offset {sort:?} {descending}");
        }
    }

    let query = GridQuery {
        crawl_id: id,
        filter: Filter::Pages,
        search: "a".into(),
        sort: Some(0),
        descending: true,
        ..Default::default()
    };
    let screen = queries::page(&conn, &query, None, 0, 1000).unwrap();
    assert!(
        !screen.is_empty()
            && screen.len()
                < queries::count(
                    &conn,
                    &GridQuery {
                        crawl_id: id,
                        ..Default::default()
                    }
                )
                .unwrap()
    );
    let path = db.path.with_extension("csv");
    assert_eq!(
        export::table_csv(&conn, &query, &path).unwrap(),
        screen.len()
    );
    let mut reader = csv::Reader::from_path(path).unwrap();
    for (record, row) in reader.records().zip(&screen) {
        let record = record.unwrap();
        assert_eq!(record.len(), COLUMNS.len());
        assert_eq!(&record[0], row.cells[0]);
        assert_eq!(&record[1], row.cells[1]);
    }
    // LIKE wildcards are treated as plain text.
    let query = GridQuery {
        crawl_id: id,
        search: "%".into(),
        ..Default::default()
    };
    assert_eq!(queries::count(&conn, &query).unwrap(), 0);
}

/// A finished crawl of the test site plus its project id, for ignore-rule tests.
fn ignore_fixture() -> (common::Site, Db, Connection, i64, i64) {
    let site = common::start(0, Duration::ZERO);
    let db = db();
    let mut config = settings(Mode::Site, &site.base);
    config.max_depth = 100;
    config.max_retries = 1;
    let (conn, id) = crawl(&db.path, &config);
    let project = conn
        .query_row("SELECT project_id FROM crawls WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .unwrap();
    (site, db, conn, id, project)
}

fn broken_link_count(conn: &Connection, id: i64, url: &str) -> usize {
    queries::detail(conn, url_id(conn, id, url))
        .unwrap()
        .unwrap()
        .findings
        .iter()
        .filter(|f| f.rule == "broken_internal_link")
        .count()
}

fn issue_count(conn: &Connection, id: i64, url: &str) -> i64 {
    conn.query_row(
        "SELECT issue_count FROM url_grid WHERE crawl_id = ?1 AND normalized = ?2",
        rusqlite::params![id, url],
        |r| r.get(0),
    )
    .unwrap()
}

fn issue_urls(conn: &Connection, id: i64, rule: &str) -> usize {
    queries::issues(conn, id)
        .unwrap()
        .iter()
        .find(|i| i.rule == rule)
        .map_or(0, |i| i.urls)
}

#[test]
fn ignore_rule_hides_findings_everywhere() {
    use analixy_crawler::storage::ignore;
    let (site, _db, conn, id, project) = ignore_fixture();
    let home = site.url("/");
    let before_urls = issue_urls(&conn, id, "broken_internal_link");
    let before_errors = queries::health(&conn, id).unwrap().errors;
    let before_count = issue_count(&conn, id, &home);
    let before_links = broken_link_count(&conn, id, &home);
    assert!(before_urls >= 2 && before_links >= 1);

    let rule = ignore::add(&conn, project, "broken_internal_link", "", "").unwrap();
    assert_eq!(issue_urls(&conn, id, "broken_internal_link"), 0);
    assert_eq!(broken_link_count(&conn, id, &home), 0);
    assert_eq!(
        issue_count(&conn, id, &home),
        before_count - before_links as i64
    );
    assert!(queries::health(&conn, id).unwrap().errors <= before_errors);
    let filtered = GridQuery {
        crawl_id: id,
        rule: Some("broken_internal_link".into()),
        ..Default::default()
    };
    assert_eq!(queries::count(&conn, &filtered).unwrap(), 0);
    assert_eq!(ignore::list(&conn, project).unwrap().len(), 1);

    ignore::delete(&conn, project, rule).unwrap();
    assert_eq!(issue_urls(&conn, id, "broken_internal_link"), before_urls);
    assert_eq!(broken_link_count(&conn, id, &home), before_links);
    assert_eq!(issue_count(&conn, id, &home), before_count);
    assert_eq!(queries::health(&conn, id).unwrap().errors, before_errors);
    assert!(ignore::list(&conn, project).unwrap().is_empty());
}

#[test]
fn ignore_rule_matches_patterns() {
    use analixy_crawler::storage::ignore;
    let (site, _db, conn, id, project) = ignore_fixture();
    let (home, b) = (site.url("/"), site.url("/b"));
    // Target pattern: "/b" only links to /missing, "/" also links to other broken targets.
    ignore::add(&conn, project, "broken_internal_link", "", "*/missing").unwrap();
    assert_eq!(broken_link_count(&conn, id, &b), 0);
    assert!(broken_link_count(&conn, id, &home) >= 1);
    // A literal page URL hides that page only.
    ignore::add(&conn, project, "broken_internal_link", &home, "").unwrap();
    assert_eq!(broken_link_count(&conn, id, &home), 0);
    // An empty rule name means "any rule" for the matching page.
    ignore::add(&conn, project, "", &site.url("/a"), "").unwrap();
    assert!(
        queries::detail(&conn, url_id(&conn, id, &site.url("/a")))
            .unwrap()
            .unwrap()
            .findings
            .is_empty()
    );
}

#[test]
fn ignore_pattern_special_characters() {
    use analixy_crawler::storage::ignore;
    let (site, _db, conn, id, project) = ignore_fixture();
    let (home, b) = (site.url("/"), site.url("/b"));
    let before = broken_link_count(&conn, id, &home);
    // An unterminated bracket is valid text: it must not fail and matches nothing.
    ignore::add(&conn, project, "broken_internal_link", "[abc", "").unwrap();
    assert_eq!(broken_link_count(&conn, id, &home), before);
    // "?" is a single-character wildcard (SQLite GLOB): "<base>/?" is /b, not "/".
    ignore::add(
        &conn,
        project,
        "broken_internal_link",
        &format!("{}/?", site.base),
        "",
    )
    .unwrap();
    assert_eq!(broken_link_count(&conn, id, &b), 0);
    assert_eq!(broken_link_count(&conn, id, &home), before);
}

/// Two finished crawls of the same project: (site, db, conn, project, baseline, current).
fn two_crawls() -> (common::Site, Db, Connection, i64, i64, i64) {
    let site = common::start(0, Duration::ZERO);
    let db = db();
    let mut config = settings(Mode::Site, &site.base);
    config.max_depth = 100;
    config.max_retries = 1;
    let conn = storage::open(&db.path).unwrap();
    let project = storage::create_project(&conn, "t", &config.start_url).unwrap();
    let mut ids = Vec::new();
    for _ in 0..2 {
        let id = storage::create_crawl(&conn, project, &config).unwrap();
        crawler::run(&db.path, id, &Control::default()).unwrap();
        ids.push(id);
    }
    (site, db, conn, project, ids[0], ids[1])
}

fn finding_keys(conn: &Connection, crawl: i64) -> usize {
    conn.query_row(
        "SELECT COUNT(*) FROM (SELECT DISTINCT f.rule, u.norm, f.target FROM findings f
         JOIN crawl_urls u ON u.id = f.url_id WHERE f.crawl_id = ?1)",
        [crawl],
        |r| r.get::<_, i64>(0),
    )
    .unwrap() as usize
}

#[test]
fn compare_classifies_new_resolved_ongoing() {
    use analixy_crawler::audit::rules::Finding;
    use analixy_crawler::storage::{compare, write};
    let (site, _db, conn, _p, base, cur) = two_crawls();
    let total = finding_keys(&conn, base);
    assert_eq!(total, finding_keys(&conn, cur));
    let same = compare::compare(&conn, base, cur).unwrap();
    assert!(same.new.is_empty() && same.resolved.is_empty());
    assert_eq!(same.ongoing, total);
    assert!(same.rule_deltas.is_empty());

    // Resolve every broken image, and add one finding that did not exist before.
    let resolved: usize = conn
        .query_row(
            "SELECT COUNT(*) FROM (SELECT DISTINCT u.norm, f.target FROM findings f
             JOIN crawl_urls u ON u.id = f.url_id
             WHERE f.crawl_id = ?1 AND f.rule = 'broken_image')",
            [cur],
            |r| r.get::<_, i64>(0),
        )
        .unwrap() as usize;
    assert!(resolved >= 1);
    conn.execute(
        "DELETE FROM findings WHERE crawl_id = ?1 AND rule = 'broken_image'",
        [cur],
    )
    .unwrap();
    let mut extra = Finding::new("redirect", "added");
    extra.target = "https://elsewhere.test/x".into();
    write::insert_finding(
        &conn,
        cur,
        url_id(&conn, cur, &site.url("/a")),
        &extra,
        false,
    )
    .unwrap();

    let diff = compare::compare(&conn, base, cur).unwrap();
    assert_eq!((diff.baseline, diff.current), (base, cur));
    assert_eq!(diff.resolved_total, resolved);
    assert!(diff.resolved.iter().all(|k| k.rule == "broken_image"));
    assert_eq!(diff.new_total, 1);
    assert_eq!(
        (
            diff.new[0].rule.as_str(),
            diff.new[0].url.as_str(),
            diff.new[0].target.as_str()
        ),
        (
            "redirect",
            site.url("/a").as_str(),
            "https://elsewhere.test/x"
        )
    );
    assert_eq!(diff.ongoing, total - resolved);
    let delta = |rule: &str| diff.rule_deltas.iter().find(|d| d.0 == rule).cloned();
    assert_eq!(delta("broken_image").map(|d| d.2), Some(0));
    let redirect = delta("redirect").unwrap();
    assert_eq!(redirect.2, redirect.1 + 1);
}

#[test]
fn compare_lists_new_and_removed_urls() {
    use analixy_crawler::storage::compare;
    let (site, _db, conn, _p, base, cur) = two_crawls();
    conn.execute(
        "DELETE FROM crawl_urls WHERE crawl_id = ?1 AND norm = ?2",
        rusqlite::params![base, site.url("/deep")],
    )
    .unwrap();
    conn.execute(
        "DELETE FROM crawl_urls WHERE crawl_id = ?1 AND norm = ?2",
        rusqlite::params![cur, site.url("/orphan")],
    )
    .unwrap();
    let diff = compare::compare(&conn, base, cur).unwrap();
    assert_eq!(diff.new_urls, [site.url("/deep")]);
    assert_eq!(diff.removed_urls, [site.url("/orphan")]);
}

#[test]
fn compare_with_itself_is_empty() {
    use analixy_crawler::storage::compare;
    let (_site, _db, conn, _p, _base, cur) = two_crawls();
    let diff = compare::compare(&conn, cur, cur).unwrap();
    assert!(diff.new.is_empty() && diff.resolved.is_empty());
    assert!(diff.new_urls.is_empty() && diff.removed_urls.is_empty());
    assert!(diff.rule_deltas.is_empty());
    assert_eq!(diff.ongoing, finding_keys(&conn, cur));
}

#[test]
fn compare_zero_findings() {
    use analixy_crawler::storage::compare;
    let (_site, _db, conn, _p, base, cur) = two_crawls();
    conn.execute("DELETE FROM findings", []).unwrap();
    let diff = compare::compare(&conn, base, cur).unwrap();
    assert!(diff.new.is_empty() && diff.resolved.is_empty() && diff.rule_deltas.is_empty());
    assert_eq!(
        (diff.new_total, diff.resolved_total, diff.ongoing),
        (0, 0, 0)
    );
}

#[test]
fn compare_honours_ignore_rules() {
    use analixy_crawler::storage::{compare, ignore};
    let (_site, _db, conn, project, base, cur) = two_crawls();
    conn.execute(
        "DELETE FROM findings WHERE crawl_id = ?1 AND rule = 'broken_image'",
        [cur],
    )
    .unwrap();
    assert!(compare::compare(&conn, base, cur).unwrap().resolved_total >= 1);
    ignore::add(&conn, project, "broken_image", "", "").unwrap();
    let diff = compare::compare(&conn, base, cur).unwrap();
    assert_eq!(diff.resolved_total, 0);
    assert!(diff.rule_deltas.iter().all(|d| d.0 != "broken_image"));
}

#[test]
fn previous_crawl_finds_the_earlier_completed_one() {
    use analixy_crawler::storage::compare;
    let (_site, _db, conn, _p, base, cur) = two_crawls();
    assert_eq!(compare::previous_crawl(&conn, base).unwrap(), None);
    assert_eq!(compare::previous_crawl(&conn, cur).unwrap(), Some(base));
    conn.execute(
        "UPDATE crawls SET status = 'cancelled' WHERE id = ?1",
        [base],
    )
    .unwrap();
    assert_eq!(compare::previous_crawl(&conn, cur).unwrap(), None);
}

fn report(conn: &Connection, crawl: i64, options: &export::ReportOptions) -> String {
    let path = tempfile::tempdir().unwrap().keep().join("r.md");
    export::markdown_report(conn, crawl, options, &path).unwrap();
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn report_min_severity_filters() {
    let (_site, _db, conn, _p, _base, cur) = two_crawls();
    let all = report(&conn, cur, &export::ReportOptions::default());
    assert!(all.contains("| Notice |") || all.contains("| Warning |"));
    let errors = report(
        &conn,
        cur,
        &export::ReportOptions {
            min_severity: 3,
            ..Default::default()
        },
    );
    assert!(errors.contains("(Error,"));
    assert!(!errors.contains("(Notice,") && !errors.contains("(Warning,"));
    assert!(!errors.contains("| Notice |") && !errors.contains("| Warning |"));
    assert!(errors.contains("Filters: errors only"));
}

#[test]
fn report_urls_per_rule_caps() {
    let (_site, _db, conn, _p, _base, cur) = two_crawls();
    let capped = report(
        &conn,
        cur,
        &export::ReportOptions {
            urls_per_rule: 1,
            ..Default::default()
        },
    );
    // title_duplicate lists /a and /b: only one fits.
    let section = capped
        .split("## Duplicate title")
        .nth(1)
        .unwrap()
        .split("\n## ")
        .next()
        .unwrap();
    assert_eq!(section.matches("\n- http").count(), 1, "{section}");
    assert!(section.contains("… and 1 more"));
    assert!(capped.contains("up to 1 URL per finding"));
}

#[test]
fn report_includes_changes_section() {
    let (_site, _db, conn, _p, base, cur) = two_crawls();
    conn.execute(
        "DELETE FROM findings WHERE crawl_id = ?1 AND rule = 'broken_image'",
        [cur],
    )
    .unwrap();
    let with = report(
        &conn,
        cur,
        &export::ReportOptions {
            compare_with: Some(base),
            ..Default::default()
        },
    );
    let changes = with
        .split("## Changes since previous crawl")
        .nth(1)
        .expect("changes section")
        .split("\n## ")
        .next()
        .unwrap();
    assert!(changes.contains("Resolved: 1"));
    assert!(changes.contains("New: 0"));
    assert!(changes.contains("Broken image"));
    let without = report(&conn, cur, &export::ReportOptions::default());
    assert!(!without.contains("Changes since previous crawl"));
}

#[test]
fn top_pages_orders_by_errors_then_count() {
    use analixy_crawler::storage::ignore;
    let (_site, _db, conn, id, project) = ignore_fixture();
    let top = queries::top_pages(&conn, id, 5).unwrap();
    assert!(top.len() >= 2 && top.len() <= 5);
    for pair in top.windows(2) {
        let key =
            |p: &queries::TopPage| (std::cmp::Reverse(p.errors), std::cmp::Reverse(p.findings));
        assert!(key(&pair[0]) <= key(&pair[1]), "{pair:?}");
    }
    // Counts agree with what the page's own findings tab shows.
    for page in &top {
        let detail = queries::detail(&conn, page.url_id).unwrap().unwrap();
        assert_eq!(detail.findings.len(), page.findings);
        assert_eq!(
            detail.findings.iter().filter(|f| f.severity == 3).count(),
            page.errors
        );
        assert_eq!(detail.url, page.url);
    }
    assert!(top[0].errors >= 1);
    assert_eq!(queries::top_pages(&conn, id, 2).unwrap().len(), 2);
    // Ignored findings do not count: hiding every finding of the first page drops it.
    let first = top[0].clone();
    ignore::add(&conn, project, "", &first.url, "").unwrap();
    assert!(
        queries::top_pages(&conn, id, 50)
            .unwrap()
            .iter()
            .all(|p| p.url_id != first.url_id)
    );
}

#[test]
fn fix_first_orders_by_severity_then_urls() {
    let (_site, _db, conn, id, _project) = ignore_fixture();
    let first = queries::fix_first(&conn, id, 3).unwrap();
    assert_eq!(first.len(), 3);
    for pair in first.windows(2) {
        let key =
            |i: &queries::IssueRow| (std::cmp::Reverse(i.severity), std::cmp::Reverse(i.urls));
        assert!(key(&pair[0]) <= key(&pair[1]), "{pair:?}");
    }
    // Nothing outranks the entries that were returned.
    let worst = queries::issues(&conn, id).unwrap();
    assert!(worst.iter().all(|i| i.severity <= first[0].severity));
}

#[test]
fn dashboard_queries_empty_crawl() {
    let (_site, _db, conn, id, _project) = ignore_fixture();
    conn.execute("DELETE FROM findings", []).unwrap();
    assert!(queries::top_pages(&conn, id, 5).unwrap().is_empty());
    assert!(queries::fix_first(&conn, id, 3).unwrap().is_empty());
}

fn sitemap_states(view: &queries::SitemapView, site: &common::Site) -> Vec<(String, String)> {
    view.rows
        .iter()
        .map(|r| (r.url.replace(&site.base, ""), r.state.clone()))
        .collect()
}

#[test]
fn robots_text_is_stored() {
    let (_site, _db, conn, id, _project) = ignore_fixture();
    let view = queries::sitemap_view(&conn, id).unwrap();
    assert_eq!(view.robots_state, "found");
    assert!(view.robots_txt.contains("Disallow: /private"));
}

#[test]
fn robots_missing_and_unreachable_states() {
    for (code, state) in [(404, "missing"), (503, "unreachable")] {
        let site = common::start_with(0, Duration::ZERO, Some(code));
        let db = db();
        let (conn, id) = crawl(&db.path, &settings(Mode::Site, &site.base));
        let view = queries::sitemap_view(&conn, id).unwrap();
        assert_eq!(view.robots_state, state, "HTTP {code}");
        assert!(view.robots_txt.is_empty());
    }
}

#[test]
fn sitemap_view_classifies_rows() {
    let (site, _db, conn, id, _project) = ignore_fixture();
    let view = queries::sitemap_view(&conn, id).unwrap();
    let states = sitemap_states(&view, &site);
    let state = |path: &str| {
        states
            .iter()
            .find(|(p, _)| p == path)
            .unwrap_or_else(|| panic!("{path} missing from {states:?}"))
            .1
            .as_str()
    };
    assert_eq!(state("/a"), "crawled");
    assert_eq!(state("/missing"), "client_error");
    assert_eq!(state("/error"), "server_error");
    assert_eq!(state("/r1"), "redirect");
    assert_eq!(state("/noindex"), "not_indexable");
    assert_eq!(state("/canonical"), "not_indexable");
    assert_eq!(states.len(), 7);
    // Indexable pages that the sitemap does not list (for example /b).
    let expected: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM url_grid WHERE crawl_id = ?1 AND kind = 'page'
             AND indexable = 'Yes' AND status BETWEEN 200 AND 299
             AND normalized NOT IN (SELECT norm FROM seeds WHERE crawl_id = ?1 AND origin = 'sitemap')",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert!(expected >= 2);
    assert_eq!(view.missing_from_sitemap as i64, expected);
}

#[test]
fn hreflang_site_rules() {
    let site = common::start(0, Duration::ZERO);
    let db = db();
    let mut config = settings(Mode::List, &site.base);
    config.url_list = ["/i18n/a", "/i18n/b", "/i18n/c"]
        .iter()
        .map(|p| site.url(p))
        .collect();
    let (conn, id) = crawl(&db.path, &config);
    let found = |rule| paths(&conn, id, rule, &site.base);
    // B does not link back to A; C answers 404.
    assert_eq!(found("hreflang_return_missing"), ["/i18n/a"]);
    assert_eq!(found("hreflang_target_not_ok"), ["/i18n/a"]);
    assert!(found("hreflang_self_missing").is_empty());
    assert!(found("hreflang_invalid_code").is_empty());
    let detail = queries::detail(&conn, url_id(&conn, id, &site.url("/i18n/a")))
        .unwrap()
        .unwrap();
    let targets = |rule: &str| -> Vec<String> {
        detail
            .findings
            .iter()
            .filter(|f| f.rule == rule)
            .map(|f| f.target.replace(&site.base, ""))
            .collect()
    };
    assert_eq!(targets("hreflang_return_missing"), ["/i18n/b"]);
    assert_eq!(targets("hreflang_target_not_ok"), ["/i18n/c"]);
}

#[test]
fn report_with_no_findings_is_valid() {
    let (_site, _db, conn, id, _project) = ignore_fixture();
    conn.execute("DELETE FROM findings", []).unwrap();
    let text = report(&conn, id, &export::ReportOptions::default());
    assert!(text.starts_with("# SEO crawl report:"));
    assert!(text.contains("| - | No findings | 0 |"));
}

#[test]
fn compare_url_totals_are_exact_beyond_the_list_limit() {
    let (_site, _db, conn, _project, baseline, current) = two_crawls();
    let extra = analixy_crawler::storage::compare::LIST_LIMIT + 100;
    for i in 0..extra {
        conn.execute(
            "INSERT INTO crawl_urls (crawl_id, url, norm, source, kind, depth, priority)
             VALUES (?1, ?2, ?2, 'link', 'html', 1, 1)",
            rusqlite::params![current, format!("https://added.example/{i}")],
        )
        .unwrap();
    }
    let c = analixy_crawler::storage::compare::compare(&conn, baseline, current).unwrap();
    assert_eq!(
        c.new_urls.len(),
        analixy_crawler::storage::compare::LIST_LIMIT
    );
    assert_eq!(c.new_urls_total, extra);
    assert_eq!(c.removed_urls_total, c.removed_urls.len());
}

#[test]
fn ignore_exact_pattern_matches_urls_with_brackets() {
    use analixy_crawler::storage::ignore::escape_glob;
    let conn = Connection::open_in_memory().unwrap();
    for url in [
        "https://e.com/l?f[c]=1",
        "https://e.com/[abc",
        "https://e.com/plain",
    ] {
        let hit: bool = conn
            .query_row("SELECT ?1 GLOB ?2", [url, &escape_glob(url)], |r| r.get(0))
            .unwrap();
        assert!(hit, "{url} must match its own escaped pattern");
    }
    let other: bool = conn
        .query_row(
            "SELECT 'https://e.com/lc' GLOB ?1",
            [escape_glob("https://e.com/l[c]")],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        !other,
        "an escaped bracket is literal, not a character class"
    );
}

#[test]
fn ignore_lookup_uses_the_rule_index() {
    use analixy_crawler::storage::ignore::VISIBLE;
    let (_site, _db, conn, id, _project) = ignore_fixture();
    let plan: Vec<String> = conn
        .prepare(&format!(
            "EXPLAIN QUERY PLAN SELECT COUNT(*) FROM findings f WHERE f.crawl_id = {id} AND {VISIBLE}"
        ))
        .unwrap()
        .query_map([], |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        plan.iter().any(|l| l.contains("ignore_rules_project_rule")),
        "plan: {plan:?}"
    );
}
