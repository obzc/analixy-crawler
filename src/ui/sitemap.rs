//! robots.txt and sitemap status of the crawl.

use super::theme::{ERROR_COLOR, MUTED, OK_COLOR, TEXT, WARN_COLOR};
use crate::storage::queries::SitemapView;
use egui::RichText;
use egui_extras::{Column, TableBuilder};

fn state_label(state: &str) -> (&'static str, egui::Color32) {
    match state {
        "crawled" => ("Crawled", OK_COLOR),
        "redirect" => ("Redirect", WARN_COLOR),
        "client_error" => ("Client error (4xx)", ERROR_COLOR),
        "server_error" => ("Server error (5xx)", ERROR_COLOR),
        "not_indexable" => ("Not indexable", WARN_COLOR),
        "blocked" => ("Blocked by robots.txt", WARN_COLOR),
        "error" => ("Connection error", ERROR_COLOR),
        _ => ("Not crawled", MUTED),
    }
}

/// Problems come first: everything that is not a plain crawled page.
fn rank(state: &str) -> usize {
    usize::from(state == "crawled")
}

pub fn show(ui: &mut egui::Ui, view: &SitemapView) {
    ui.label(RichText::new("robots.txt").size(16.0).strong().color(TEXT));
    match view.robots_state.as_str() {
        "found" => {
            egui::ScrollArea::vertical()
                .id_salt("robots")
                .max_height(160.0)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(&view.robots_txt).monospace()).wrap());
                });
        }
        "missing" => {
            ui.label(
                RichText::new("No robots.txt (the server answered 4xx); nothing is restricted.")
                    .color(MUTED),
            );
        }
        "unreachable" => {
            ui.colored_label(
                WARN_COLOR,
                "robots.txt could not be fetched; every URL was treated as blocked.",
            );
        }
        _ => {
            ui.label(RichText::new("robots.txt was not fetched in this crawl.").color(MUTED));
        }
    }
    ui.add_space(10.0);
    ui.label(
        RichText::new("Sitemap URLs")
            .size(16.0)
            .strong()
            .color(TEXT),
    );
    if view.rows.is_empty() {
        ui.label(RichText::new("No sitemap URLs were read in this crawl.").color(MUTED));
    }
    ui.label(
        RichText::new(format!(
            "{} indexable pages are not in the sitemap.",
            view.missing_from_sitemap
        ))
        .color(MUTED),
    );
    ui.separator();
    let mut rows: Vec<_> = view.rows.iter().collect();
    rows.sort_by_key(|r| rank(&r.state));
    TableBuilder::new(ui)
        .striped(true)
        .column(Column::remainder().clip(true))
        .column(Column::exact(180.0))
        .header(22.0, |mut header| {
            header.col(|ui| {
                ui.strong("URL");
            });
            header.col(|ui| {
                ui.strong("Status");
            });
        })
        .body(|body| {
            body.rows(22.0, rows.len(), |mut row| {
                let item = rows[row.index()];
                row.col(|ui| {
                    ui.add(egui::Label::new(&item.url).truncate().selectable(false))
                        .on_hover_text(&item.url);
                });
                row.col(|ui| {
                    let (text, color) = state_label(&item.state);
                    ui.colored_label(color, text);
                });
            });
        });
}
