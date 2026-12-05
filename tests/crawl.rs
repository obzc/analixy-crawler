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
