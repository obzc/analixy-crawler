//! Gerçek arayüzü başsız sürer. `ANALIXY_SHOTS=<dizin>` verilirse ekran görüntüsü yazar.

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
            "zaman aşımı: {what}"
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

/// Tam eşleşen ilk öğe (aynı URL birden çok sütunda görünür).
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
    shot(&mut h, "00-karsilama");
    click(&mut h, "Create project");
    step_until(&mut h, "form", |h| has(h, "Site URL"));
    assert!(!has(&h, "Crawl scope"), "gelişmiş ayarlar kapalı olmalı");
    shot(&mut h, "01-yeni-tarama");
    click(&mut h, "Advanced");
    step_until(&mut h, "gelişmiş", |h| has(h, "Scope and limits"));
    shot(&mut h, "01b-gelismis");
    click(&mut h, "Advanced");

    let field = h.get_by_label("Site URL");
    field.focus();
    field.type_text(&site.base);
    h.step();
    click(&mut h, "Start crawl");

    // Tarama sürerken: duraklat, filtrele, satır aç, devam et.
    step_until(&mut h, "pano", |h| has(h, "Health score"));
    click(&mut h, "URL explorer");
    step_until(&mut h, "satırlar", |h| {
        has(h, "Pause") && has(h, &site.url("/a"))
    });
    // Ölçüt 7: tarama çalışırken filtre, kaydırma ve ayrıntı.
    click(&mut h, "Pages");
    step_until(&mut h, "çalışırken filtre", |h| has(h, &site.url("/a")));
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
    step_until(&mut h, "çalışırken ayrıntı", |h| {
        has(h, "HTTP response headers")
    });
    assert!(has(&h, "Pause"), "tarama hâlâ çalışıyor olmalı");
    click(&mut h, "× Close");
    click(&mut h, "All");
    click(&mut h, "Pause");
    step_until(&mut h, "paused", |h| has(h, "Paused"));
    click(&mut h, "Pages");
    step_until(&mut h, "filtreli satır", |h| has(h, &site.url("/a")));
    click_first(&mut h, &site.url("/a"));
    step_until(&mut h, "ayrıntı", |h| has(h, "HTTP response headers"));
    shot(&mut h, "02-duraklatilmis-ayrinti");
    click(&mut h, "× Close");
    click(&mut h, "Resume");
    step_until(&mut h, "tamamlandı", |h| {
        h.query_all_by_label("Completed").next().is_some() && !has(h, "Pause")
    });

    // Tarama bitince, açık ayrıntı yoksa pano gösterilir.
    step_until(&mut h, "bitiş panosu", |h| {
        has(h, "active of") && !has(h, "provisional")
    });
    shot(&mut h, "02b-pano");
    click(&mut h, "URL explorer");
    click(&mut h, "All");
    step_until(&mut h, "tüm satırlar", |h| has(h, &site.url("/ok.png")));
    shot(&mut h, "03-sonuclar");
    h.query_all_by_label(&site.url("/a"))
        .next()
        .unwrap()
        .click_secondary();
    step_until(&mut h, "sağ tık menüsü", |h| has(h, "Copy row"));
    shot(&mut h, "03b-sag-tik");
    h.key_press(egui::Key::Escape);
    h.step();
    click(&mut h, "Issues (");
    step_until(&mut h, "sorunlar", |h| has(h, "Broken internal link"));
    shot(&mut h, "04-sorunlar");

    click(&mut h, "External links");
    step_until(&mut h, "dış linkler", |h| has(h, "targets"));
    shot(&mut h, "04b-dis-linkler");
    click(&mut h, "Issues (");

    // Bulgu → etkilenen URL → kırık hedef → kaynak sayfa.
    // İlk eşleşme kenar çubuğundaki menü öğesidir.
    h.query_all_by_label_contains("Broken internal link")
        .next()
        .unwrap()
        .click();
    step_until(&mut h, "etkilenenler", |h| {
        has(h, "2 URL") && h.query_all_by_label(&site.url("/b")).next().is_some()
    });
    click_first(&mut h, &site.url("/b"));
    step_until(&mut h, "bulgu kanıtı", |h| has(h, "Yine kayıp"));
    shot(&mut h, "05-bulgu");
    click(&mut h, "Open target URL");
    step_until(&mut h, "hedef", |h| has(h, "Inlinks (2)"));
    click(&mut h, "Inlinks (2)");
    step_until(&mut h, "kaynaklar", |h| has(h, "Kayıp sayfa"));
    assert!(has(&h, "Yine kayıp"));
    shot(&mut h, "06-gelen-linkler");
    // Örnek sitede site içi hedefler Outlinks'e düşmemeli.
    assert!(has(&h, "Internal links ("));
    click(&mut h, "‹ Back");
    // Sekme korunur; /b'ye dönüldüğünü bulgu sekmesinden doğrula.
    click(&mut h, "Findings (");
    step_until(&mut h, "geri", |h| has(h, "Yine kayıp"));
}
