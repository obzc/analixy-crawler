//! Finding cards: evidence text is split into readable parts and drawn.

use super::theme::{self, ERROR_COLOR, MUTED, PRIMARY, TEXT, WARN_COLOR};
use crate::audit::rules::{ERROR, WARNING, rule_title};
use crate::storage::queries::FindingRow;
use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke};

/// Structure of the evidence text. Unrecognized formats are shown as is.
#[derive(Debug, PartialEq)]
enum Evidence<'a> {
    Length {
        count: &'a str,
        limit: &'a str,
        text: &'a str,
    },
    List {
        summary: Option<String>,
        items: Vec<&'a str>,
    },
    Images {
        summary: &'a str,
        /// (URL, HTML position)
        items: Vec<(&'a str, &'a str)>,
    },
    Shared {
        value: &'a str,
        count: &'a str,
        example: &'a str,
    },
    /// (key, value); a line without a key has an empty key.
    Fields(Vec<(&'a str, &'a str)>),
}

const KEYS: &[&str] = &[
    "Target",
    "Status",
    "Anchor",
    "Position",
    "Sitemap",
    "Source",
    "canonical",
    "meta robots",
    "X-Robots-Tag",
];

fn parse(text: &str) -> Evidence<'_> {
    if let Some((count, rest)) = text.split_once(" characters (")
        && count.parse::<usize>().is_ok()
        && let Some((limit, value)) = rest.split_once("): ")
    {
        return Evidence::Length {
            count,
            limit,
            text: value,
        };
    }
    if let Some((first, rest)) = text.split_once('\n')
        && first.ends_with(" images:")
    {
        let items = rest
            .lines()
            .map(|line| {
                line.strip_suffix(')')
                    .and_then(|l| l.split_once(" ("))
                    .unwrap_or((line, ""))
            })
            .collect();
        return Evidence::Images {
            summary: first.trim_end_matches(':'),
            items,
        };
    }
    if let Some((count, values)) = text.split_once(" found: ")
        && count.parse::<usize>().is_ok()
    {
        return Evidence::List {
            summary: Some(format!("{count} found on this page")),
            items: values.split(" | ").collect(),
        };
    }
    if let Some((value, rest)) = text.split_once(" · same on ")
        && let Some((count, example)) = rest.split_once(" URLs · example: ")
    {
        return Evidence::Shared {
            value,
            count,
            example,
        };
    }
    let fields: Vec<(&str, &str)> = text
        .lines()
        .map(|line| match line.split_once(':') {
            Some((key, value)) if KEYS.contains(&key) => (key, value.trim()),
            _ => ("", line),
        })
        .collect();
    if let [("", line)] = fields[..] {
        // Redirect chains and side-by-side canonical values.
        for separator in [" → ", " | "] {
            if line.contains(separator) {
                return Evidence::List {
                    summary: None,
                    items: line.split(separator).collect(),
                };
            }
        }
    }
    Evidence::Fields(fields)
}

/// Short suggestion for a fix.
pub(crate) fn hint(rule: &str) -> &'static str {
    match rule {
        "http_4xx" => "Restore the page, or remove or redirect the links that point to it.",
        "http_5xx" => "Check the server logs; the page fails on the server side.",
        "connection_error" => "Check that the server is reachable and responds in time.",
        "broken_internal_link" => "Update the link on this page to a working URL.",
        "broken_image" => "Fix the image path or upload the missing file.",
        "redirect_loop" => "Break the loop so the chain ends on a real page.",
        "redirect_too_long" | "redirect_chain" => "Redirect straight to the final URL.",
        "redirect" => "Link directly to the target where you can.",
        "redirect_out_of_scope" => "Confirm that leaving the crawled site is intended.",
        "robots_blocked" => "Allow the URL in robots.txt if it should be crawled.",
        "title_missing" => "Add a unique, descriptive title.",
        "title_multiple" => "Keep a single title element.",
        "title_duplicate" => "Give each page its own title.",
        "title_short" => "Make the title more descriptive.",
        "title_long" => "Shorten the title so it is not cut off in search results.",
        "description_missing" => "Add a meta description that summarises the page.",
        "description_multiple" => "Keep a single meta description.",
        "description_duplicate" => "Write a different description for each page.",
        "description_short" => "Expand the description.",
        "description_long" => "Shorten the description.",
        "h1_missing" => "Add one H1 that states the page topic.",
        "h1_multiple" => "Keep one main H1; demote the others.",
        "h1_duplicate" => "Give each page its own H1.",
        "h1_long" => "Shorten the H1.",
        "h2_missing" => "Consider splitting the content with H2 subheadings.",
        "h2_multiple" => "Usually fine; check that the structure is intended.",
        "h2_duplicate" => "Make repeated subheadings more specific where possible.",
        "h2_long" => "Shorten the H2.",
        "noindex" => "Remove noindex if the page should appear in search.",
        "canonical_other" => "Confirm the canonical target is the preferred version.",
        "canonical_multiple" => "Keep a single canonical link.",
        "canonical_missing" => "Add a self-referencing canonical link.",
        "image_alt_missing" => "Add alt text that describes each image.",
        "image_alt_empty" => "Fine for decorative images; otherwise add a description.",
        "content_duplicate" => "Merge the pages or point a canonical to the main one.",
        "truncated" => "The page is very large; results for it are partial.",
        "sitemap_3xx" | "sitemap_4xx" | "sitemap_5xx" => {
            "List only URLs that return 200 in the sitemap."
        }
        "sitemap_noindex" => "Remove the URL from the sitemap or drop noindex.",
        "sitemap_canonical_other" => "List the canonical URL in the sitemap.",
        "orphan_candidate" => "Link to this page from somewhere on the site.",
        "hreflang_invalid_code" => {
            "Use a language code such as en or en-US (ISO 639-1, optional ISO 3166-1 region), or x-default."
        }
        "hreflang_self_missing" => "List the page itself among its hreflang alternates.",
        "hreflang_return_missing" => {
            "Make the alternate page link back to this page with its own hreflang tag."
        }
        "hreflang_target_not_ok" => "Point hreflang at the final, indexable URL that returns 200.",
        "og_title_missing" => "Add an og:title meta tag for social sharing.",
        "og_description_missing" => "Add an og:description meta tag for social sharing.",
        "og_image_missing" => "Add an og:image meta tag so shared links show a picture.",
        "json_ld_invalid" => "Fix the JSON syntax of the structured data block.",
        "json_ld_no_type" => "Add an @type to the structured data so it can be understood.",
        _ => "",
    }
}

/// What a click on a finding card asks for. "Open in browser" is handled in the card.
pub enum CardAction {
    Inspect(i64),
    Ignore {
        rule: String,
        url: String,
        target: String,
    },
}

pub fn card(
    ui: &mut egui::Ui,
    finding: &FindingRow,
    url_id: i64,
    page_url: &str,
    focused: bool,
) -> Option<CardAction> {
    let (level, color) = match finding.severity {
        ERROR => ("Error", ERROR_COLOR),
        WARNING => ("Warning", WARN_COLOR),
        _ => ("Notice", PRIMARY),
    };
    let mut open = None;
    let mut frame = theme::card();
    if focused {
        frame = frame.stroke(Stroke::new(1.5, color));
    }
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            theme::badge(ui, level, color);
            ui.label(
                RichText::new(rule_title(&finding.rule))
                    .size(15.0)
                    .strong()
                    .color(TEXT),
            );
            let inspect = finding.target_id.filter(|id| *id != url_id);
            let browse =
                finding.target.starts_with("http://") || finding.target.starts_with("https://");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Right-to-left: the first button added ends up rightmost.
                if let Some(id) = inspect
                    && ui
                        .button("Inspect")
                        .on_hover_text("Open the target in this app")
                        .clicked()
                {
                    open = Some(CardAction::Inspect(id));
                }
                if browse
                    && ui
                        .button("Open in browser")
                        .on_hover_text(&finding.target)
                        .clicked()
                {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab(finding.target.clone()));
                }
                if ui
                    .button("Ignore…")
                    .on_hover_text("Hide findings like this one")
                    .clicked()
                {
                    open = Some(CardAction::Ignore {
                        rule: finding.rule.clone(),
                        url: page_url.to_owned(),
                        target: finding.target.clone(),
                    });
                }
            });
        });
        let hint = hint(&finding.rule);
        if !hint.is_empty() {
            ui.label(RichText::new(hint).color(MUTED));
        }
        ui.add_space(4.0);
        body(ui, &parse(&finding.evidence), color);
        if !finding.target.is_empty() && finding.target_id.is_none() {
            ui.label(RichText::new(format!("{} was not crawled", finding.target)).color(MUTED));
        }
    });
    open
}

fn quote(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    Frame::new()
        .fill(Color32::from_rgb(0xF9, 0xFA, 0xFB))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn value(ui: &mut egui::Ui, text: &str) {
    let mut rich = RichText::new(text).color(TEXT);
    if text.starts_with("http://") || text.starts_with("https://") {
        rich = rich.monospace();
    }
    theme::copyable(ui, text, rich);
}

fn body(ui: &mut egui::Ui, evidence: &Evidence, color: Color32) {
    match evidence {
        Evidence::Length { count, limit, text } => {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{count} characters"))
                        .strong()
                        .color(color),
                );
                ui.label(RichText::new(*limit).color(MUTED));
            });
            quote(ui, |ui| value(ui, text));
        }
        Evidence::List { summary, items } => {
            if let Some(summary) = summary {
                ui.label(RichText::new(summary).strong().color(color));
            }
            quote(ui, |ui| {
                for (i, item) in items.iter().enumerate() {
                    ui.horizontal_top(|ui| {
                        ui.label(RichText::new(format!("{}.", i + 1)).color(MUTED));
                        value(ui, item);
                    });
                }
            });
        }
        Evidence::Images { summary, items } => {
            ui.label(RichText::new(*summary).strong().color(color));
            for (url, position) in items {
                quote(ui, |ui| {
                    value(ui, url);
                    if !position.is_empty() {
                        ui.add(
                            egui::Label::new(RichText::new(*position).small().color(MUTED)).wrap(),
                        );
                    }
                });
            }
        }
        Evidence::Shared {
            value: shared,
            count,
            example,
        } => {
            ui.label(
                RichText::new(format!("Same on {count} URLs"))
                    .strong()
                    .color(color),
            );
            quote(ui, |ui| value(ui, shared));
            ui.horizontal_top(|ui| {
                ui.label(RichText::new("Example").color(MUTED));
                value(ui, example);
            });
        }
        Evidence::Fields(fields) => quote(ui, |ui| {
            for (key, text) in fields {
                if key.is_empty() {
                    value(ui, text);
                    continue;
                }
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(96.0, 18.0),
                        egui::Layout::left_to_right(egui::Align::Min),
                        |ui| {
                            ui.set_min_width(96.0);
                            ui.label(RichText::new(*key).color(MUTED));
                        },
                    );
                    if text.is_empty() {
                        ui.label(RichText::new("(empty)").color(MUTED));
                    } else {
                        value(ui, text);
                    }
                });
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::rules::RULES;

    #[test]
    fn evidence_shapes() {
        assert_eq!(
            parse("61 characters (maximum 60): A | B"),
            Evidence::Length {
                count: "61",
                limit: "maximum 60",
                text: "A | B"
            }
        );
        assert_eq!(
            parse("2 found: A | B"),
            Evidence::List {
                summary: Some("2 found on this page".into()),
                items: vec!["A", "B"]
            }
        );
        assert_eq!(
            parse("1 images:\nhttps://e.com/a.png (html > img)"),
            Evidence::Images {
                summary: "1 images",
                items: vec![("https://e.com/a.png", "html > img")]
            }
        );
        assert_eq!(
            parse("\"T\" · same on 2 URLs · example: https://e.com/a"),
            Evidence::Shared {
                value: "\"T\"",
                count: "2",
                example: "https://e.com/a"
            }
        );
        assert_eq!(
            parse("Target: https://e.com/x\nStatus: 404"),
            Evidence::Fields(vec![("Target", "https://e.com/x"), ("Status", "404")])
        );
        assert_eq!(parse("HTTP 404"), Evidence::Fields(vec![("", "HTTP 404")]));
    }

    #[test]
    fn every_rule_has_a_hint() {
        for (id, _, _) in RULES {
            assert!(!hint(id).is_empty(), "{id}");
        }
    }
}
