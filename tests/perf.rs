//! Measurement with synthetic data, 100,000 URLs / 30+ columns (acceptance input, not a guarantee):
//! `cargo test --release --test perf -- --ignored --nocapture`

use analixy_crawler::model::CrawlSettings;
use analixy_crawler::storage::queries::{self, COLUMNS, Filter, GridQuery};
use analixy_crawler::storage::{self, status};
use analixy_crawler::ui::App;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::time::{Duration, Instant};

const ROWS: usize = 100_000;

fn rss_mb() -> f64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output();
    out.ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim()
                .parse::<f64>()
                .ok()
        })
        .map_or(f64::NAN, |kb| kb / 1024.0)
}

fn generate(conn: &mut rusqlite::Connection) -> i64 {
    let project = storage::create_project(conn, "synthetic", "https://example.test/").unwrap();
    let crawl = storage::create_crawl(conn, project, &CrawlSettings::default()).unwrap();
    storage::set_status(conn, crawl, status::COMPLETED).unwrap();
    let tx = conn.transaction().unwrap();
    {
        let mut url = tx
            .prepare(
                "INSERT INTO crawl_urls (crawl_id, url, norm, source, kind, depth, priority, state)
                 VALUES (?1, ?2, ?2, 'link', 'page', ?3, ?3, 'done')",
            )
            .unwrap();
        let mut grid = tx
            .prepare(
                "INSERT INTO url_grid VALUES (?1, ?2, ?3, ?3, 'page', 'done', ?4, 'text/html', ?5,
                 ?6, ?7, 'link', 'Yes', 'HTTP 200, no noindex', ?8, 40, ?9, 90, ?8, 1, 'Subheading',
                 2, ?3, 'index,follow', '', ?10, ?11, 12, 3, '', 0, ?12, ?13, '')",
            )
            .unwrap();
        for i in 0..ROWS {
            let address = format!("https://example.test/category-{}/product-{i:06}", i % 50);
            let depth = (i % 9) as i64;
            url.execute(rusqlite::params![crawl, address, depth])
                .unwrap();
            grid.execute(rusqlite::params![
                tx.last_insert_rowid(),
                crawl,
                address,
                if i % 37 == 0 { 404 } else { 200 },
                (i * 7919 % 2000) as i64,
                (i * 31 % 400_000) as i64,
                depth,
                format!("Product page {} - Example Store", i * 7919 % ROWS),
                "Synthetic meta description text; a sentence long enough for measuring.",
                (i % 3000) as i64,
                (i % 120) as i64,
                (i % 5) as i64,
                format!("{:064x}", i),
            ])
            .unwrap();
        }
    }
    tx.commit().unwrap();
    crawl
}

fn timed<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let value = f();
    println!(
        "{label:<48} {:>9.2} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    value
}

#[test]
#[ignore]
fn hundred_thousand_urls() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("perf.sqlite3");
    let mut conn = storage::open(&db).unwrap();
    let crawl = timed("data generation", || generate(&mut conn));
    println!("rows: {ROWS}, columns: {}", COLUMNS.len());
    println!(
        "database: {:.0} MB",
        std::fs::metadata(&db).unwrap().len() as f64 / 1e6
    );

    let base = GridQuery {
        crawl_id: crawl,
        ..Default::default()
    };
    let sorted = |title: &str| GridQuery {
        sort: COLUMNS.iter().position(|c| c.title == title),
        ..base.clone()
    };
    let cases = [
        ("discovery order", base.clone()),
        ("sorted by title (indexed)", sorted("Title")),
        ("sorted by time (indexed)", sorted("Time (ms)")),
        ("sorted by size (not indexed)", sorted("Size (B)")),
        (
            "4xx filter",
            GridQuery {
                filter: Filter::ClientError,
                ..base.clone()
            },
        ),
        (
            "text search",
            GridQuery {
                search: "product-0999".into(),
                ..base.clone()
            },
        ),
    ];
    for (name, query) in cases {
        timed(&format!("{name}: count"), || {
            queries::count(&conn, &query).unwrap()
        });
        let first = timed(&format!("{name}: first page"), || {
            queries::page(&conn, &query, None, 0, 200).unwrap()
        });
        let cursor = first.last().map(|r| r.cursor.clone());
        timed(&format!("{name}: next (keyset)"), || {
            queries::page(&conn, &query, cursor.as_ref(), 0, 200).unwrap()
        });
        timed(&format!("{name}: deep jump (offset)"), || {
            let offset = queries::count(&conn, &query).unwrap() / 2;
            queries::page(&conn, &query, None, offset, 200).unwrap()
        });
    }
    drop(conn);

    println!("\ninterface (headless; excluding GPU drawing)");
    println!("RSS before opening: {:.0} MB", rss_mb());
    let mut h: Harness<'static, App> = Harness::builder()
        .with_size(egui::vec2(1320.0, 840.0))
        .build_eframe(|cc| App::new(&cc.egui_ctx, db.clone()));
    let wait = |h: &mut Harness<'static, App>, text: &str| {
        let started = Instant::now();
        while h.query_all_by_label_contains(text).next().is_none() {
            h.step();
            std::thread::sleep(Duration::from_millis(1));
            assert!(started.elapsed() < Duration::from_secs(20), "{text}");
        }
    };
    // There is only one project, so it is expanded in the sidebar.
    wait(&mut h, "Completed");
    h.query_all_by_label_contains("Completed")
        .next()
        .unwrap()
        .click();
    timed("open crawl → first rows", || {
        wait(&mut h, "product-000000")
    });

    let pointer = egui::pos2(700.0, 400.0);
    h.event(egui::Event::PointerMoved(pointer));
    let mut frames = Vec::new();
    for _ in 0..600 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -400.0),
            modifiers: Default::default(),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        let started = Instant::now();
        h.step();
        frames.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    assert!(
        h.query_all_by_label_contains("product-000000")
            .next()
            .is_none(),
        "table did not scroll"
    );
    frames.sort_by(f64::total_cmp);
    println!(
        "scroll frame (600): median {:.2} ms, p95 {:.2} ms, worst {:.2} ms",
        frames[300], frames[570], frames[599]
    );
    timed("4xx filter → result on screen", || {
        h.get_by_label("4xx").click();
        wait(&mut h, "2703 URL");
    });
    println!("RSS after browsing: {:.0} MB", rss_mb());
}
