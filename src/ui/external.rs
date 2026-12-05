//! All external links of the crawl, grouped by target.

use super::theme::{self, MUTED, TEXT};
use crate::storage::queries::{EXTERNAL_LIMIT, ExternalRow};
use egui_extras::{Column, TableBuilder};

/// Returns the id of the example source page when it is clicked.
pub fn show(ui: &mut egui::Ui, rows: &[ExternalRow], search: &mut String) -> Option<i64> {
    let mut clicked = None;
    let needle = search.trim().to_lowercase();
    let shown: Vec<&ExternalRow> = rows
        .iter()
        .filter(|r| needle.is_empty() || r.url.to_lowercase().contains(&needle))
        .collect();
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("External links")
                .size(16.0)
                .strong()
                .color(TEXT),
        );
        ui.add(
            egui::TextEdit::singleline(search)
                .hint_text("Filter by URL or domain")
                .desired_width(260.0),
        );
        ui.label(egui::RichText::new(format!("{} targets", shown.len())).color(MUTED));
    });
    if rows.len() == EXTERNAL_LIMIT {
        ui.label(
            egui::RichText::new(format!(
                "Only the first {EXTERNAL_LIMIT} targets are listed."
            ))
            .color(MUTED),
        );
    }
    ui.separator();
    if shown.is_empty() {
        ui.label(egui::RichText::new("No external links.").color(MUTED));
        return None;
    }
    let height = ui.available_height();
    egui::ScrollArea::horizontal()
        .id_salt("external")
        .auto_shrink(false)
        .show(ui, |ui| {
            let mut table = TableBuilder::new(ui)
                .id_salt("external")
                .striped(true)
                .sense(egui::Sense::click())
                .auto_shrink(false)
                .min_scrolled_height(0.0)
                .max_scroll_height(height);
            for width in [420.0, 60.0, 60.0, 60.0, 180.0, 320.0] {
                table = table.column(
                    Column::initial(width)
                        .at_least(40.0)
                        .clip(true)
                        .resizable(true),
                );
            }
            table
                .header(22.0, |mut header| {
                    for title in [
                        "External URL",
                        "Type",
                        "Links",
                        "Pages",
                        "Anchor / alt",
                        "Example source page",
                    ] {
                        header.col(|ui| {
                            ui.strong(title);
                        });
                    }
                })
                .body(|body| {
                    body.rows(22.0, shown.len(), |mut row| {
                        let link = shown[row.index()];
                        let menu = |response: &egui::Response, cell: &str| {
                            theme::copy_menu(
                                response,
                                &[
                                    ("Copy cell", cell),
                                    ("Copy URL", &link.url),
                                    ("Copy source page", &link.source),
                                ],
                            );
                        };
                        for text in [
                            link.url.as_str(),
                            if link.kind == "img" { "image" } else { "link" },
                            &link.links.to_string(),
                            &link.pages.to_string(),
                            &link.anchor,
                        ] {
                            let (_, response) = row.col(|ui| {
                                ui.add(egui::Label::new(text).truncate().selectable(false))
                                    .on_hover_text(text);
                            });
                            menu(&response, text);
                        }
                        row.col(|ui| {
                            let response = ui.link(&link.source);
                            menu(&response, "");
                            if response.clicked() {
                                clicked = Some(link.source_id);
                            }
                        });
                    });
                });
        });
    clicked
}
