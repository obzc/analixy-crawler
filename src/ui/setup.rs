//! New crawl form.

use super::theme;
use crate::crawler::urls;
use crate::model::{CrawlSettings, Mode, Scope};

#[derive(Default)]
pub struct Form {
    /// Id of the existing project to add to, if any.
    pub project: Option<(i64, String)>,
    pub name: String,
    pub settings: CrawlSettings,
    pub list_text: String,
    pub error: String,
}

impl Form {
    /// Returns the crawl settings if the input is valid.
    fn build(&self) -> Result<CrawlSettings, String> {
        let mut s = self.settings.clone();
        s.url_list = self
            .list_text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect();
        let valid = |u: &str| urls::parse_user_input(u);
        match s.mode {
            Mode::List => {
                let first = s
                    .url_list
                    .iter()
                    .find_map(|u| valid(u))
                    .ok_or("The list needs at least one valid URL")?;
                s.start_url = first.to_string();
            }
            Mode::Site | Mode::Sitemap => {
                s.start_url = valid(&s.start_url)
                    .ok_or("Enter a valid http(s) URL")?
                    .to_string();
                if s.mode == Mode::Sitemap {
                    s.url_list.clear();
                }
            }
        }
        Ok(s)
    }

    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<(Option<i64>, String, CrawlSettings)> {
        let mut start = None;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let width = ui.available_width().min(560.0);
                let side = (ui.available_width() - width) / 2.0;
                ui.horizontal(|ui| {
                    ui.add_space(side);
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        ui.add_space(32.0);
                        theme::card().inner_margin(24).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            start = self.fields(ui);
                        });
                    });
                });
            });
        start
    }

    fn fields(&mut self, ui: &mut egui::Ui) -> Option<(Option<i64>, String, CrawlSettings)> {
        let mut start = None;
        match &self.project {
            Some((_, name)) => {
                ui.heading("New crawl");
                ui.label(format!("Project: {name}"));
            }
            None => {
                ui.heading("Create project");
                ui.add_space(12.0);
                let label = ui.label("Project name");
                ui.add(
                    egui::TextEdit::singleline(&mut self.name)
                        .hint_text("domain name is used if empty")
                        .margin(egui::vec2(8.0, 6.0))
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(label.id);
            }
        }
        ui.add_space(10.0);
        let mode = self.settings.mode;
        if mode != Mode::List {
            let (title, hint) = if mode == Mode::Site {
                ("Site URL", "https://example.com/")
            } else {
                (
                    "Sitemap URL (.xml, .xml.gz or index)",
                    "https://example.com/sitemap.xml",
                )
            };
            let label = ui.label(title);
            ui.add(
                egui::TextEdit::singleline(&mut self.settings.start_url)
                    .hint_text(hint)
                    .margin(egui::vec2(8.0, 6.0))
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(label.id);
        }
        ui.add_space(10.0);
        egui::CollapsingHeader::new("Advanced")
            // The URL list is required in list mode, so keep this section open.
            .open((mode == Mode::List).then_some(true))
            .show(ui, |ui| self.advanced(ui));
        ui.add_space(14.0);
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        let button = theme::primary_button("Start crawl").min_size(egui::vec2(0.0, 36.0));
        if ui
            .vertical_centered_justified(|ui| ui.add(button))
            .inner
            .clicked()
        {
            match self.build() {
                Ok(settings) => {
                    self.error.clear();
                    let name = match self.name.trim() {
                        "" => urls::parse(&settings.start_url)
                            .and_then(|u| u.host_str().map(str::to_owned))
                            .unwrap_or_else(|| "Project".into()),
                        n => n.to_owned(),
                    };
                    start = Some((self.project.as_ref().map(|p| p.0), name, settings));
                }
                Err(e) => self.error = e,
            }
        }
        start
    }

    fn advanced(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.settings;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut s.mode, Mode::Site, "Website");
            ui.selectable_value(&mut s.mode, Mode::List, "URL list");
            ui.selectable_value(&mut s.mode, Mode::Sitemap, "Sitemap");
        });
        ui.add_space(4.0);
        if s.mode != Mode::Sitemap {
            ui.add_space(4.0);
            let label = ui.label(if s.mode == Mode::List {
                "URLs to check (one per line)"
            } else {
                "Extra URL list (optional; for orphan page candidates)"
            });
            egui::ScrollArea::vertical()
                .id_salt("url_list")
                .max_height(160.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.list_text)
                            .desired_rows(if s.mode == Mode::List { 8 } else { 2 })
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(label.id);
                });
            if ui.button("Load from file…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Text / CSV", &["txt", "csv"])
                    .pick_file()
            {
                match std::fs::read_to_string(&path) {
                    Ok(text) => {
                        let csv = path
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("csv"));
                        self.list_text = urls_from_file(&text, csv);
                        self.error.clear();
                    }
                    Err(e) => self.error = format!("Could not read file: {e}"),
                }
            }
        }
        ui.add_space(8.0);
        match s.mode {
            Mode::Site => {
                ui.checkbox(
                    &mut s.use_sitemaps,
                    "Also read sitemaps (robots.txt / sitemap.xml)",
                );
            }
            Mode::List => {
                ui.checkbox(&mut s.follow_links, "Follow internal links on pages");
            }
            Mode::Sitemap => {
                ui.checkbox(&mut s.follow_links, "Follow links outside the sitemap");
            }
        }
        ui.checkbox(
            &mut s.check_external_images,
            "Also check images on external domains",
        );
        egui::CollapsingHeader::new("Scope and limits").show(ui, |ui| {
            egui::Grid::new("limits").num_columns(2).show(ui, |ui| {
                let label = ui.label("Crawl scope");
                egui::ComboBox::from_id_salt("scope")
                    .selected_text(scope_label(s.scope))
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        for scope in [Scope::Host, Scope::Subdomains, Scope::Path] {
                            ui.selectable_value(&mut s.scope, scope, scope_label(scope));
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();
                number(ui, "Max URLs", &mut s.max_urls, 1..=1_000_000);
                number(ui, "Max depth", &mut s.max_depth, 0..=1000);
                number(ui, "Concurrent requests", &mut s.concurrency, 1..=64);
                number(
                    ui,
                    "Requests/second (0 = unlimited)",
                    &mut s.requests_per_second,
                    0.0..=1000.0,
                );
                number(ui, "Timeout (s)", &mut s.timeout_secs, 1..=300);
                number(ui, "Retries", &mut s.max_retries, 0..=5);
                number(ui, "Max redirects", &mut s.max_redirects, 1..=30);
            });
        });
        egui::CollapsingHeader::new("Length thresholds (characters)").show(ui, |ui| {
            let t = &mut s.thresholds;
            egui::Grid::new("thresholds").num_columns(2).show(ui, |ui| {
                number(ui, "Title min", &mut t.title_min, 0..=500);
                number(ui, "Title max", &mut t.title_max, 1..=500);
                number(ui, "Description min", &mut t.description_min, 0..=1000);
                number(ui, "Description max", &mut t.description_max, 1..=1000);
                number(ui, "H1 max", &mut t.h1_max, 1..=500);
                number(ui, "H2 max", &mut t.h2_max, 1..=500);
            });
        });
    }
}

/// One URL per line. For CSV the first column is used; in plain text, URLs with
/// commas are not split. Non-URL lines such as headers are skipped.
fn urls_from_file(text: &str, csv: bool) -> String {
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|line| {
            let value = if csv {
                line.split([',', ';', '\t']).next()?
            } else {
                line
            };
            let value = value.trim().trim_matches('"');
            (value.contains('.') || value.contains("://")).then(|| value.to_owned())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn scope_label(scope: Scope) -> &'static str {
    match scope {
        Scope::Host => "This host only",
        Scope::Subdomains => "Include subdomains",
        Scope::Path => "Start folder only",
    }
}

fn number<T: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
) {
    let label = ui.label(label);
    ui.add(egui::DragValue::new(value).range(range))
        .labelled_by(label.id);
    ui.end_row();
}

#[cfg(test)]
mod tests {
    use super::urls_from_file;

    #[test]
    fn reads_text_and_csv_lists() {
        let text = "https://e.com/a,b\n\nhttp://localhost:1/x\n";
        assert_eq!(
            urls_from_file(text, false),
            "https://e.com/a,b\nhttp://localhost:1/x"
        );
        let csv = "\u{feff}URL,Not\n\"https://e.com/a\",1\ne.com/b;2\n";
        assert_eq!(urls_from_file(csv, true), "https://e.com/a\ne.com/b");
    }
}
