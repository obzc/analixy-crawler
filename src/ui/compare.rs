//! Comparison of the open crawl with an earlier one of the same project.

use super::theme::{ERROR_COLOR, MUTED, OK_COLOR, PRIMARY, TEXT};
use crate::audit::rules::rule_title;
use crate::storage::compare::{Comparison, FindingKey, LIST_LIMIT};
use egui::RichText;

/// `choices` are `(crawl id, created)` of the other completed crawls. Returns the
/// baseline the user picked when it changes.
pub fn show(ui: &mut egui::Ui, comparison: &Comparison, choices: &[(i64, String)]) -> Option<i64> {
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Compared with crawl from").color(MUTED));
        let current = choices
            .iter()
            .find(|c| c.0 == comparison.baseline)
            .map_or("?", |c| c.1.as_str());
        egui::ComboBox::from_id_salt("baseline")
            .selected_text(current)
            .show_ui(ui, |ui| {
                for (id, created) in choices {
                    if ui
                        .selectable_label(*id == comparison.baseline, created)
                        .clicked()
                        && *id != comparison.baseline
                    {
                        picked = Some(*id);
                    }
                }
            });
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        count(ui, "New", comparison.new_total, ERROR_COLOR);
        count(ui, "Resolved", comparison.resolved_total, OK_COLOR);
        count(ui, "Ongoing", comparison.ongoing, PRIMARY);
        count(ui, "New URLs", comparison.new_urls_total, PRIMARY);
        count(ui, "Removed URLs", comparison.removed_urls_total, PRIMARY);
    });
    ui.separator();
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            if !comparison.rule_deltas.is_empty() {
                ui.label(
                    RichText::new("Affected URLs per finding type")
                        .strong()
                        .color(TEXT),
                );
                egui::Grid::new("deltas").striped(true).show(ui, |ui| {
                    ui.strong("Finding");
                    ui.strong("Before");
                    ui.strong("Now");
                    ui.end_row();
                    for (rule, before, now) in &comparison.rule_deltas {
                        ui.label(rule_title(rule));
                        ui.label(before.to_string());
                        ui.label(now.to_string());
                        ui.end_row();
                    }
                });
                ui.add_space(8.0);
            }
            findings(ui, "New findings", &comparison.new, comparison.new_total);
            findings(
                ui,
                "Resolved findings",
                &comparison.resolved,
                comparison.resolved_total,
            );
            urls(
                ui,
                "New URLs",
                &comparison.new_urls,
                comparison.new_urls_total,
            );
            urls(
                ui,
                "Removed URLs",
                &comparison.removed_urls,
                comparison.removed_urls_total,
            );
        });
    picked
}

fn count(ui: &mut egui::Ui, title: &str, n: usize, color: egui::Color32) {
    ui.label(RichText::new(title).color(MUTED));
    ui.label(
        RichText::new(n.to_string())
            .size(18.0)
            .strong()
            .color(color),
    );
    ui.add_space(14.0);
}

fn findings(ui: &mut egui::Ui, title: &str, items: &[FindingKey], total: usize) {
    egui::CollapsingHeader::new(format!("{title} ({total})"))
        .default_open(true)
        .show(ui, |ui| {
            if items.is_empty() {
                ui.weak("None.");
            }
            for key in items {
                let target = if key.target.is_empty() {
                    String::new()
                } else {
                    format!(" (target: {})", key.target)
                };
                ui.label(format!("{}: {}{target}", rule_title(&key.rule), key.url));
            }
            if total > items.len() {
                ui.weak(format!("Only the first {LIST_LIMIT} are listed."));
            }
        });
}

fn urls(ui: &mut egui::Ui, title: &str, items: &[String], total: usize) {
    egui::CollapsingHeader::new(format!("{title} ({total})"))
        .default_open(false)
        .show(ui, |ui| {
            for url in items {
                ui.label(url);
            }
            if total > items.len() {
                ui.weak(format!("Only the first {LIST_LIMIT} are listed."));
            }
        });
}
