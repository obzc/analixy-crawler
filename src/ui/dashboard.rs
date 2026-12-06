//! Site health dashboard: score, counters per severity and category cards.

use super::findings::hint;
use super::theme::{self, ERROR_COLOR, MUTED, OK_COLOR, PRIMARY, TEXT, WARN_COLOR};
use crate::audit::rules::{ERROR, RULES, WARNING, rule_title, severity};
use crate::storage::ignore::IgnoreRule;
use crate::storage::queries::{Health, IssueRow, TopPage};
use egui::{Color32, RichText, Stroke};

const CATEGORIES: &[(&str, &[&str])] = &[
    (
        "Status & links",
        &[
            "http_4xx",
            "http_5xx",
            "connection_error",
            "broken_internal_link",
        ],
    ),
    (
        "Redirects",
        &[
            "redirect_loop",
            "redirect_too_long",
            "redirect_chain",
            "redirect",
            "redirect_out_of_scope",
        ],
    ),
    (
        "Titles",
        &[
            "title_missing",
            "title_multiple",
            "title_duplicate",
            "title_short",
            "title_long",
        ],
    ),
    (
        "Meta descriptions",
        &[
            "description_missing",
            "description_multiple",
            "description_duplicate",
            "description_short",
            "description_long",
        ],
    ),
    (
        "Headings",
        &[
            "h1_missing",
            "h1_multiple",
            "h1_duplicate",
            "h1_long",
            "h2_missing",
            "h2_multiple",
            "h2_duplicate",
            "h2_long",
        ],
    ),
    (
        "Indexability",
        &[
            "robots_blocked",
            "noindex",
            "canonical_other",
            "canonical_multiple",
            "canonical_missing",
        ],
    ),
    (
        "Images",
        &["broken_image", "image_alt_missing", "image_alt_empty"],
    ),
    ("Content", &["content_duplicate", "truncated"]),
    (
        "Sitemap",
        &[
            "sitemap_3xx",
            "sitemap_4xx",
            "sitemap_5xx",
            "sitemap_noindex",
            "sitemap_canonical_other",
            "orphan_candidate",
        ],
    ),
    (
        "International & social",
        &[
            "hreflang_invalid_code",
            "hreflang_self_missing",
            "hreflang_return_missing",
            "hreflang_target_not_ok",
            "og_title_missing",
            "og_description_missing",
            "og_image_missing",
            "json_ld_invalid",
            "json_ld_no_type",
        ],
    ),
];

pub enum Action {
    Rule(String),
    OpenPage(i64),
    Issues,
    DeleteIgnore(i64),
}

fn severity_color(level: i64) -> Color32 {
    match level {
        ERROR => ERROR_COLOR,
        WARNING => WARN_COLOR,
        _ => PRIMARY,
    }
}

pub fn show(
    ui: &mut egui::Ui,
    health: &Health,
    issues: &[IssueRow],
    fix_first: &[IssueRow],
    top_pages: &[TopPage],
    ignored: &[IgnoreRule],
    finished: bool,
) -> Option<Action> {
    let mut action = None;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            let width = ui.available_width();
            let columns = ((width / 240.0) as usize).clamp(1, 4);

            let stats = [
                ("Errors", health.errors, ERROR_COLOR),
                ("Warnings", health.warnings, WARN_COLOR),
                ("Notices", health.notices, PRIMARY),
            ];
            let top = columns.max(2);
            for (row, chunk) in [None, Some(0), Some(1), Some(2)].chunks(top).enumerate() {
                ui.push_id(("top", row), |ui| {
                    ui.columns(top, |cells| {
                        for (cell, item) in cells.iter_mut().zip(chunk) {
                            theme::card().show(cell, |ui| {
                                ui.set_width(ui.available_width());
                                ui.set_height(84.0);
                                match item {
                                    None => score(ui, health, finished),
                                    Some(i) => {
                                        let (title, count, color) = stats[*i];
                                        ui.label(RichText::new(title).color(MUTED));
                                        ui.label(
                                            RichText::new(count.to_string())
                                                .size(30.0)
                                                .strong()
                                                .color(color),
                                        );
                                        ui.label(RichText::new("affected URLs").color(MUTED));
                                    }
                                }
                            });
                        }
                    });
                });
            }
            ui.add_space(6.0);

            if !fix_first.is_empty() || !top_pages.is_empty() {
                ui.columns(2, |cells| {
                    theme::card().show(&mut cells[0], |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("Fix first").strong().color(TEXT));
                        if fix_first.is_empty() {
                            ui.colored_label(OK_COLOR, "Nothing to fix");
                        }
                        for issue in fix_first {
                            if issue_line(ui, issue) {
                                action = Some(Action::Rule(issue.rule.clone()));
                            }
                            let tip = hint(&issue.rule);
                            if !tip.is_empty() {
                                ui.label(RichText::new(tip).small().color(MUTED));
                            }
                        }
                    });
                    theme::card().show(&mut cells[1], |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("Most affected pages").strong().color(TEXT));
                        for page in top_pages {
                            ui.horizontal(|ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "{} findings, {} errors",
                                                page.findings, page.errors
                                            ))
                                            .color(MUTED),
                                        );
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                let link = egui::Button::new(
                                                    RichText::new(&page.url).color(PRIMARY),
                                                )
                                                .frame(false)
                                                .truncate();
                                                if ui.add(link).clicked() {
                                                    action = Some(Action::OpenPage(page.url_id));
                                                }
                                            },
                                        );
                                    },
                                );
                            });
                        }
                    });
                });
                ui.add_space(6.0);
            }

            for (row, chunk) in CATEGORIES.chunks(columns).enumerate() {
                let found: Vec<Vec<&IssueRow>> = chunk
                    .iter()
                    .map(|(_, rules)| {
                        issues
                            .iter()
                            .filter(|i| rules.contains(&i.rule.as_str()))
                            .collect()
                    })
                    .collect();
                let lines = found.iter().map(Vec::len).max().unwrap_or(0).max(1);
                ui.push_id(("category", row), |ui| {
                    ui.columns(columns, |cells| {
                        for ((cell, (title, _)), rows) in cells.iter_mut().zip(chunk).zip(&found) {
                            theme::card().show(cell, |ui| {
                                ui.set_width(ui.available_width());
                                ui.set_min_height(28.0 + lines as f32 * 24.0);
                                ui.label(RichText::new(*title).strong().color(TEXT));
                                if rows.is_empty() {
                                    // Site-wide findings are computed when the crawl finishes.
                                    if finished {
                                        ui.colored_label(OK_COLOR, "No issues");
                                    } else {
                                        ui.label(RichText::new("No issues yet").color(MUTED));
                                    }
                                }
                                for issue in rows {
                                    if issue_line(ui, issue) {
                                        action = Some(Action::Rule(issue.rule.clone()));
                                    }
                                }
                            });
                        }
                    });
                });
            }

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} active of {} checks", issues.len(), RULES.len()))
                        .color(MUTED),
                );
                if ui.link("View all issues").clicked() {
                    action = Some(Action::Issues);
                }
            });
            if !ignored.is_empty() {
                ui.add_space(12.0);
                ui.label(RichText::new("Ignore rules").strong().color(TEXT));
                for rule in ignored {
                    ui.horizontal(|ui| {
                        if ui.small_button("Remove").clicked() {
                            action = Some(Action::DeleteIgnore(rule.id));
                        }
                        ui.label(RichText::new(describe_rule(rule)).color(MUTED));
                    });
                }
            }
        });
    action
}

/// One line for an ignore rule, e.g. `Broken internal link · page any · target */missing`.
fn describe_rule(rule: &IgnoreRule) -> String {
    let any = |value: &str| if value.is_empty() { "any" } else { value }.to_owned();
    let name = if rule.rule.is_empty() {
        "Any finding".to_owned()
    } else {
        rule_title(&rule.rule).to_owned()
    };
    format!(
        "{name} · page {} · target {}",
        any(&rule.url_pattern),
        any(&rule.target_pattern)
    )
}

fn issue_line(ui: &mut egui::Ui, issue: &IssueRow) -> bool {
    let color = severity_color(severity(&issue.rule));
    ui.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
        ui.painter().circle_filled(dot.center(), 3.5, color);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(issue.urls.to_string()).color(TEXT));
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let title = RichText::new(rule_title(&issue.rule)).color(color);
                ui.add(egui::Button::new(title).frame(false).truncate())
                    .clicked()
            })
            .inner
        })
        .inner
    })
    .inner
}

fn score(ui: &mut egui::Ui, health: &Health, finished: bool) {
    let value = health.score();
    ui.horizontal_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(76.0, 76.0), egui::Sense::hover());
        let color = match value {
            Some(90..) => OK_COLOR,
            Some(50..) => WARN_COLOR,
            Some(_) => ERROR_COLOR,
            None => MUTED,
        };
        let painter = ui.painter();
        painter.circle_stroke(rect.center(), 32.0, Stroke::new(7.0, theme::BORDER));
        if let Some(v) = value.filter(|v| *v > 0) {
            let sweep = std::f32::consts::TAU * v as f32 / 100.0;
            let points = (0..=64)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 + sweep * i as f32 / 64.0;
                    rect.center() + 32.0 * egui::vec2(a.cos(), a.sin())
                })
                .collect();
            painter.add(egui::Shape::line(points, Stroke::new(7.0, color)));
        }
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            value.map_or("—".to_owned(), |v| v.to_string()),
            egui::FontId::proportional(24.0),
            color,
        );
        ui.vertical(|ui| {
            ui.add_space(18.0);
            ui.label(RichText::new("Health score").strong().color(TEXT));
            ui.label(RichText::new(format!("{} URLs checked", health.checked)).color(MUTED));
            if !finished {
                ui.label(RichText::new("provisional").small().color(WARN_COLOR));
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_is_in_exactly_one_category() {
        for (id, _, _) in RULES {
            let n = CATEGORIES.iter().filter(|c| c.1.contains(id)).count();
            assert_eq!(n, 1, "{id}");
        }
        let listed: usize = CATEGORIES.iter().map(|c| c.1.len()).sum();
        assert_eq!(listed, RULES.len());
    }

    #[test]
    fn score_never_rounds_up_to_perfect() {
        let health = |checked, errors| Health {
            checked,
            errors,
            ..Default::default()
        };
        assert_eq!(health(0, 0).score(), None);
        assert_eq!(health(1000, 1).score(), Some(99));
        assert_eq!(health(4, 1).score(), Some(75));
    }
}
