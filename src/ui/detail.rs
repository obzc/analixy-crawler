//! Details of the selected URL, including finding → target → source navigation.

use super::{findings, theme};
use crate::storage::queries::{Detail, LinkRow};
use egui_extras::{Column, TableBuilder};

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Tab {
    #[default]
    Info,
    Findings,
    Inlinks,
    Internal,
    Outlinks,
    Redirects,
}

pub enum Action {
    Open(i64),
    Ignore {
        rule: String,
        url: String,
        target: String,
    },
    Back,
    Close,
}

pub fn show(
    ui: &mut egui::Ui,
    detail: &Detail,
    tab: &mut Tab,
    can_go_back: bool,
    focus: Option<&str>,
) -> Option<Action> {
    let mut action = None;
    // Outlinks are other domains only; subdomains count as internal.
    let (internal, external): (Vec<&LinkRow>, Vec<&LinkRow>) =
        detail.outlinks.iter().partition(|l| l.same_site);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(can_go_back, egui::Button::new("‹ Back"))
            .clicked()
        {
            action = Some(Action::Back);
        }
        if ui.button("× Close").clicked() {
            action = Some(Action::Close);
        }
        if ui.button("Copy URL").clicked() {
            ui.ctx().copy_text(detail.url.clone());
        }
        if ui
            .button("Open in browser")
            .on_hover_text(&detail.url)
            .clicked()
        {
            ui.ctx()
                .open_url(egui::OpenUrl::new_tab(detail.url.clone()));
        }
        ui.add(egui::Label::new(egui::RichText::new(&detail.url).strong()).truncate());
    });
    ui.horizontal(|ui| {
        for (value, label) in [
            (Tab::Info, "Details".to_owned()),
            (
                Tab::Findings,
                format!("Findings ({})", detail.findings.len()),
            ),
            (Tab::Inlinks, format!("Inlinks ({})", detail.inlinks.len())),
            (
                Tab::Internal,
                format!("Internal links ({})", internal.len()),
            ),
            (Tab::Outlinks, format!("Outlinks ({})", external.len())),
            (
                Tab::Redirects,
                format!("Redirects ({})", detail.redirects.len()),
            ),
        ] {
            ui.selectable_value(tab, value, label);
        }
    });
    ui.separator();
    match tab {
        Tab::Info => {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    egui::Grid::new("fields")
                        .num_columns(2)
                        .striped(true)
                        .show(ui, |ui| {
                            for (name, value) in detail.fields.iter().filter(|f| !f.1.is_empty()) {
                                ui.label(name);
                                theme::copyable(ui, value, value.into());
                                ui.end_row();
                            }
                        });
                    if !detail.headers.is_empty() {
                        ui.add_space(8.0);
                        ui.strong("HTTP response headers");
                        for (k, v) in &detail.headers {
                            let line = format!("{k}: {v}");
                            theme::copyable(ui, &line, (&line).into());
                        }
                    }
                });
        }
        Tab::Findings => {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    if detail.findings.is_empty() {
                        ui.weak("No findings for this URL.");
                    }
                    // The finding selected in the list is shown first, with a frame.
                    let mut findings: Vec<_> = detail.findings.iter().enumerate().collect();
                    findings.sort_by_key(|(_, f)| focus != Some(f.rule.as_str()));
                    for (i, f) in findings {
                        let focused = focus == Some(f.rule.as_str());
                        let clicked = ui
                            .push_id(i, |ui| {
                                findings::card(ui, f, detail.id, &detail.url, focused)
                            })
                            .inner;
                        match clicked {
                            Some(findings::CardAction::Inspect(id)) => {
                                action = Some(Action::Open(id));
                            }
                            Some(findings::CardAction::Ignore { rule, url, target }) => {
                                action = Some(Action::Ignore { rule, url, target });
                            }
                            None => {}
                        }
                        ui.add_space(4.0);
                    }
                });
        }
        Tab::Inlinks => {
            let rows: Vec<&LinkRow> = detail.inlinks.iter().collect();
            links(ui, "inlinks", "Source page", &rows, &mut action);
        }
        Tab::Internal => links(ui, "internal", "Target", &internal, &mut action),
        Tab::Outlinks => links(ui, "outlinks", "External target", &external, &mut action),
        Tab::Redirects => {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    if detail.redirects.is_empty() {
                        ui.weak("No redirects.");
                    }
                    for (i, (status, from, to)) in detail.redirects.iter().enumerate() {
                        let line = format!("{}. [{status}] {from} → {to}", i + 1);
                        theme::copyable(ui, &line, (&line).into());
                    }
                    if detail.redirect_loop {
                        ui.colored_label(
                            ui.visuals().error_fg_color,
                            "Loop: the chain returns to itself.",
                        );
                    } else if let Some(last) = detail.redirects.last() {
                        ui.strong(format!("Final target: {}", last.2));
                    }
                });
        }
    }
    action
}

fn links(
    ui: &mut egui::Ui,
    id: &str,
    url_title: &str,
    rows: &[&LinkRow],
    action: &mut Option<Action>,
) {
    let height = ui.available_height();
    egui::ScrollArea::horizontal()
        .id_salt(id)
        .auto_shrink(false)
        .show(ui, |ui| {
            let mut table = TableBuilder::new(ui)
                .id_salt(id)
                .striped(true)
                .sense(egui::Sense::click())
                .auto_shrink(false)
                .min_scrolled_height(0.0)
                .max_scroll_height(height);
            for width in [360.0, 200.0, 55.0, 60.0, 60.0, 100.0, 320.0] {
                table = table.column(
                    Column::initial(width)
                        .at_least(40.0)
                        .clip(true)
                        .resizable(true),
                );
            }
            table
                .header(20.0, |mut header| {
                    for title in [
                        url_title,
                        "Anchor / alt",
                        "Status",
                        "Type",
                        "Scope",
                        "rel",
                        "HTML path",
                    ] {
                        header.col(|ui| {
                            ui.strong(title);
                        });
                    }
                })
                .body(|body| {
                    body.rows(20.0, rows.len(), |mut row| {
                        let link = rows[row.index()];
                        let menu = |response: &egui::Response, cell: &str| {
                            theme::copy_menu(
                                response,
                                &[
                                    ("Copy cell", cell),
                                    ("Copy URL", &link.url),
                                    ("Copy anchor", &link.anchor),
                                ],
                            );
                        };
                        let (_, response) = row.col(|ui| match link.url_id {
                            Some(target) => {
                                let response = ui.link(&link.url);
                                menu(&response, "");
                                if response.clicked() {
                                    *action = Some(Action::Open(target));
                                }
                            }
                            None => {
                                ui.add(egui::Label::new(&link.url).selectable(false));
                            }
                        });
                        menu(&response, "");
                        let status = if link.status > 0 {
                            link.status.to_string()
                        } else {
                            String::new()
                        };
                        for text in [
                            link.anchor.as_str(),
                            &status,
                            if link.kind == "img" { "image" } else { "link" },
                            if link.internal {
                                "internal"
                            } else if link.same_site {
                                "subdomain"
                            } else {
                                "external"
                            },
                            &link.rel,
                            &link.position,
                        ] {
                            let (_, response) = row.col(|ui| {
                                ui.add(egui::Label::new(text).truncate().selectable(false))
                                    .on_hover_text(text);
                            });
                            menu(&response, text);
                        }
                    });
                });
        });
}
