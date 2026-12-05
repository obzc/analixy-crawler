#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use analixy_crawler::{
    storage,
    ui::{App, LOGO_PNG},
};
use anyhow::{Context, Result};
use std::fs::File;

fn main() -> Result<()> {
    let dir = storage::data_dir()?;
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("Could not create data directory: {}", dir.display()))?;
    // Single instance: recovering unfinished crawls must not break another instance.
    let lock = File::create(dir.join("app.lock"))?;
    lock.try_lock()
        .context("Analixy Crawler is already running")?;
    let db = dir.join("analixy.sqlite3");
    storage::recover_interrupted(&storage::open(&db)?)?;

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Analixy Crawler")
            .with_inner_size([1320.0, 840.0])
            .with_min_inner_size([900.0, 560.0])
            .with_icon(eframe::icon_data::from_png_bytes(LOGO_PNG)?),
        ..Default::default()
    };
    eframe::run_native(
        "Analixy Crawler",
        options,
        Box::new(|cc| {
            let mut app = App::new(&cc.egui_ctx, db);
            app.check_updates(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("Could not start the interface: {e}"))?;
    drop(lock);
    Ok(())
}
