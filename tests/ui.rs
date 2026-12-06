//! Drives the real interface headlessly. Writes screenshots if `ANALIXY_SHOTS=<dir>` is set.

mod common;

use analixy_crawler::ui::App;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::time::{Duration, Instant};

type Ui = Harness<'static, App>;

fn step_until(h: &mut Ui, what: &str, mut ready: impl FnMut(&Ui) -> bool) {
    let started = Instant::now();
    loop {
        h.step();
        if ready(h) {
            h.step();
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn has(h: &Ui, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn click(h: &mut Ui, text: &str) {
    step_until(h, text, |h| has(h, text));
    let node = h.query_all_by_label_contains(text).next().unwrap();
    node.click();
    h.step();
    h.step();
}

/// First exact match (the same URL appears in several columns).
fn click_first(h: &mut Ui, label: &str) {
    h.query_all_by_label(label).next().expect(label).click();
    h.step();
    h.step();
}

fn shot(h: &mut Ui, name: &str) {
    if let Ok(dir) = std::env::var("ANALIXY_SHOTS") {
        h.step();
        h.render()
            .expect("render")
            .save(format!("{dir}/{name}.png"))
            .unwrap();
    }
}

#[test]
fn crawl_from_form_then_navigate_broken_link() {
    let site = common::start(0, Duration::from_millis(40));
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ui.sqlite3");
    analixy_crawler::storage::open(&db).unwrap();
    let mut h: Ui = Harness::builder()
        .with_size(egui::vec2(1320.0, 840.0))
        .wgpu()
        .build_eframe(|cc| App::new(&cc.egui_ctx, db.clone()));
    h.step();
    shot(&mut h, "00-welcome");
    click(&mut h, "Create project");
    step_until(&mut h, "form", |h| has(h, "Site URL"));
    assert!(
        !has(&h, "Crawl scope"),
        "advanced settings should be closed"
    );
    shot(&mut h, "01-new-crawl");
    click(&mut h, "Advanced");
    step_until(&mut h, "advanced", |h| has(h, "Scope and limits"));
    shot(&mut h, "01b-advanced");
    click(&mut h, "Advanced");

    let field = h.get_by_label("Site URL");
    field.focus();
    field.type_text(&site.base);
    h.step();
    click(&mut h, "Start crawl");

    // While crawling: pause, filter, open a row, resume.
    step_until(&mut h, "dashboard", |h| has(h, "Health score"));
    click(&mut h, "URL explorer");
    step_until(&mut h, "rows", |h| {
        has(h, "Pause") && has(h, &site.url("/a"))
    });
    // Criterion 7: filtering, scrolling and details while a crawl is running.
    click(&mut h, "Pages");
    step_until(&mut h, "filter while running", |h| has(h, &site.url("/a")));
    h.event(egui::Event::PointerMoved(egui::pos2(700.0, 300.0)));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -60.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Default::default(),
    });
    h.step();
    click_first(&mut h, &site.url("/b"));
    step_until(&mut h, "detail while running", |h| {
        has(h, "HTTP response headers")
    });
    assert!(has(&h, "Pause"), "the crawl should still be running");
    click(&mut h, "× Close");
    click(&mut h, "All");
    click(&mut h, "Pause");
    step_until(&mut h, "paused", |h| has(h, "Paused"));
    click(&mut h, "Pages");
    step_until(&mut h, "filtered row", |h| has(h, &site.url("/a")));
    click_first(&mut h, &site.url("/a"));
    step_until(&mut h, "detail", |h| has(h, "HTTP response headers"));
    shot(&mut h, "02-paused-detail");
    click(&mut h, "× Close");
    click(&mut h, "Resume");
    step_until(&mut h, "completed", |h| {
        h.query_all_by_label("Completed").next().is_some() && !has(h, "Pause")
    });

    // When the crawl ends with no details open, the dashboard is shown.
    step_until(&mut h, "final dashboard", |h| {
        has(h, "active of") && !has(h, "provisional")
    });
    assert!(has(&h, "Fix first") && has(&h, "Most affected pages"));
    shot(&mut h, "02b-dashboard");
    click(&mut h, "URL explorer");
    click(&mut h, "All");
    step_until(&mut h, "all rows", |h| has(h, &site.url("/ok.png")));
    shot(&mut h, "03-results");
    h.query_all_by_label(&site.url("/a"))
        .next()
        .unwrap()
        .click_secondary();
    step_until(&mut h, "context menu", |h| has(h, "Copy row"));
    shot(&mut h, "03b-context-menu");
    h.key_press(egui::Key::Escape);
    h.step();
    click(&mut h, "Issues (");
    step_until(&mut h, "issues", |h| has(h, "Broken internal link"));
    shot(&mut h, "04-issues");

    click(&mut h, "External links");
    step_until(&mut h, "external links", |h| has(h, "targets"));
    shot(&mut h, "04b-external-links");
    click(&mut h, "Sitemap & robots");
    step_until(&mut h, "sitemap view", |h| has(h, "Disallow: /private"));
    assert!(has(&h, "Not indexable") && has(&h, "indexable pages are not in the sitemap"));
    shot(&mut h, "04c-sitemap");
    click(&mut h, "Issues (");

    // Finding → affected URL → broken target → source page.
    // The first match is the sidebar menu item.
    h.query_all_by_label_contains("Broken internal link")
        .next()
        .unwrap()
        .click();
    step_until(&mut h, "affected", |h| {
        has(h, "2 URL") && h.query_all_by_label(&site.url("/b")).next().is_some()
    });
    click_first(&mut h, &site.url("/b"));
    step_until(&mut h, "finding evidence", |h| has(h, "Missing again"));
    shot(&mut h, "05-finding");
    click(&mut h, "Inspect");
    step_until(&mut h, "target", |h| has(h, "Inlinks (2)"));
    click(&mut h, "Inlinks (2)");
    step_until(&mut h, "sources", |h| has(h, "Missing page"));
    assert!(has(&h, "Missing again"));
    shot(&mut h, "06-inlinks");
    // Internal targets of the sample site must not end up in Outlinks.
    assert!(has(&h, "Internal links ("));
    click(&mut h, "‹ Back");
    // The tab is kept; confirm the return to /b through the findings tab.
    click(&mut h, "Findings (");
    step_until(&mut h, "back", |h| has(h, "Missing again"));

    // Ignore the finding from its card: it disappears, and the rule can be removed again.
    click(&mut h, "Ignore…");
    step_until(&mut h, "ignore dialog", |h| has(h, "Add ignore rule"));
    click(&mut h, "Add ignore rule");
    step_until(&mut h, "finding ignored", |h| !has(h, "Missing again"));
    click(&mut h, "Dashboard");
    step_until(&mut h, "rule list", |h| has(h, "Ignore rules"));
    // The list sits below the category cards; bring it into view before clicking.
    h.query_all_by_label_contains("Remove")
        .next()
        .unwrap()
        .scroll_to_me();
    h.step();
    h.step();
    click(&mut h, "Remove");
    step_until(&mut h, "rule removed", |h| !has(h, "Ignore rules"));
}

#[test]
fn compare_screen_lists_changes() {
    use analixy_crawler::crawler::{self, Control};
    use analixy_crawler::model::{CrawlSettings, Mode};
    use analixy_crawler::storage;
    let site = common::start(0, Duration::ZERO);
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("compare.sqlite3");
    let conn = storage::open(&db).unwrap();
    let settings = CrawlSettings {
        mode: Mode::Site,
        start_url: site.base.clone(),
        requests_per_second: 0.0,
        timeout_secs: 5,
        max_depth: 100,
        max_retries: 1,
        ..Default::default()
    };
    let project = storage::create_project(&conn, "cmp", &site.base).unwrap();
    let mut ids = Vec::new();
    for _ in 0..2 {
        let id = storage::create_crawl(&conn, project, &settings).unwrap();
        crawler::run(&db, id, &Control::default()).unwrap();
        ids.push(id);
    }
    // The second crawl "fixed" the broken image.
    conn.execute(
        "DELETE FROM findings WHERE crawl_id = ?1 AND rule = 'broken_image'",
        [ids[1]],
    )
    .unwrap();
    drop(conn);

    let mut h: Ui = Harness::builder()
        .with_size(egui::vec2(1320.0, 840.0))
        .wgpu()
        .build_eframe(|cc| App::new(&cc.egui_ctx, db.clone()));
    // The newest crawl is listed first in the sidebar.
    step_until(&mut h, "projects", |h| has(h, "Completed"));
    click(&mut h, "Completed");
    step_until(&mut h, "dashboard", |h| has(h, "Health score"));
    click(&mut h, "Compare with previous crawl");
    step_until(&mut h, "comparison", |h| has(h, "Compared with crawl from"));
    assert!(has(&h, "Resolved"));
    assert!(has(&h, "Broken image"));
}
