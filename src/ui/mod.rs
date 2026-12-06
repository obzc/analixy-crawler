//! egui interface. Business rules live in the core modules; only state and
//! commands are here.

mod compare;
mod dashboard;
mod detail;
mod external;
pub(crate) mod findings;
mod results;
mod setup;
mod sitemap;
mod theme;
mod worker;

use crate::audit::rules::{ERROR, WARNING, rule_title};
use crate::crawler::{self, CrawlHandle};
use crate::storage::ignore::{IgnoreRule, escape_glob};
use crate::storage::{queries, status};
use crate::update;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use worker::{Request, Response, Worker};

use theme::{OK_COLOR, PRIMARY};

/// Window icon and sidebar logo.
pub const LOGO_PNG: &[u8] = include_bytes!("../../packaging/logo-256.png");
const REFRESH: Duration = Duration::from_millis(1000);

#[derive(Clone, Copy, PartialEq)]
enum View {
    Home,
    Setup,
    Dashboard,
    Results,
    Issues,
    External,
    Compare,
    Sitemap,
}

/// The ignore dialog's editable patterns; `rule` is fixed by the finding it was opened from.
struct IgnoreDraft {
    rule: String,
    url_pattern: String,
    target_pattern: String,
}

pub struct App {
    logo: Option<egui::TextureHandle>,
    db: PathBuf,
    worker: Worker,
    view: View,
    form: setup::Form,
    projects: Vec<queries::ProjectRow>,
    project_id: Option<i64>,
    crawl_id: Option<i64>,
    engine: Option<CrawlHandle>,
    results: results::Results,
    summary: queries::CrawlSummary,
    issues: Vec<queries::IssueRow>,
    health: queries::Health,
    top_pages: Vec<queries::TopPage>,
    fix_first: Vec<queries::IssueRow>,
    ignore_rules: Vec<IgnoreRule>,
    ignore_draft: Option<IgnoreDraft>,
    comparison: Option<Box<crate::storage::compare::Comparison>>,
    sitemap: Option<Box<queries::SitemapView>>,
    /// Report dialog: open flag, the choices (kept for the session) and the changes checkbox.
    report_open: bool,
    report_options: crate::export::ReportOptions,
    report_changes: bool,
    /// Whether the findings are expanded in the sidebar.
    issues_open: bool,
    external: Vec<queries::ExternalRow>,
    external_search: String,
    selected: Option<i64>,
    detail: Option<Box<queries::Detail>>,
    detail_tab: detail::Tab,
    history: Vec<i64>,
    message: String,
    last_refresh: Instant,
    /// Project awaiting delete confirmation.
    confirm_delete: Option<i64>,
    starting: bool,
    /// This file exists when the update check is turned off.
    update_off: PathBuf,
    update_check: Option<std::sync::mpsc::Receiver<String>>,
    new_version: Option<String>,
}

impl App {
    pub fn new(ctx: &egui::Context, db: PathBuf) -> Self {
        theme::apply(ctx);
        let worker = Worker::new(db.clone(), ctx.clone());
        worker.send(Request::Projects);
        let logo = eframe::icon_data::from_png_bytes(LOGO_PNG)
            .ok()
            .map(|icon| {
                let size = [icon.width as usize, icon.height as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, &icon.rgba);
                ctx.load_texture("logo", image, egui::TextureOptions::LINEAR)
            });
        let update_off = db.with_file_name("no-update-check");
        Self {
            update_off,
            update_check: None,
            new_version: None,
            logo,
            db,
            worker,
            view: View::Home,
            form: Default::default(),
            projects: Vec::new(),
            project_id: None,
            crawl_id: None,
            engine: None,
            results: Default::default(),
            summary: Default::default(),
            issues: Vec::new(),
            health: Default::default(),
            top_pages: Vec::new(),
            fix_first: Vec::new(),
            ignore_rules: Vec::new(),
            ignore_draft: None,
            comparison: None,
            sitemap: None,
            report_open: false,
            report_options: Default::default(),
            report_changes: false,
            issues_open: true,
            external: Vec::new(),
            external_search: String::new(),
            selected: None,
            detail: None,
            detail_tab: Default::default(),
            history: Vec::new(),
            message: String::new(),
            last_refresh: Instant::now(),
            confirm_delete: None,
            starting: false,
        }
    }

    /// Checks for a new version in the background unless the user turned it off.
    pub fn check_updates(&mut self, ctx: &egui::Context) {
        if !self.update_off.exists() {
            self.update_check = Some(update::check(ctx.clone()));
        }
    }

    /// Bottom of the sidebar: version, update setting and new version notice.
    fn version_info(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        if let Some(version) = &self.new_version {
            ui.colored_label(PRIMARY, format!("Version {version} is available"));
            if ui.add(theme::primary_button("Download update")).clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(update::SITE));
            }
        }
        let mut enabled = !self.update_off.exists();
        if ui.checkbox(&mut enabled, "Check for updates").changed() {
            let saved = if enabled {
                std::fs::remove_file(&self.update_off)
            } else {
                std::fs::write(&self.update_off, "")
            };
            if let Err(e) = saved {
                self.message = format!("Error: {e}");
            } else if enabled {
                self.check_updates(ui.ctx());
            } else {
                self.update_check = None;
                self.new_version = None;
            }
        }
        ui.label(
            egui::RichText::new(format!("Version {}", update::CURRENT))
                .small()
                .color(theme::MUTED),
        );
    }

    fn open_crawl(&mut self, project_id: i64, crawl_id: i64) {
        self.project_id = Some(project_id);
        self.crawl_id = Some(crawl_id);
        self.view = View::Dashboard;
        self.selected = None;
        self.detail = None;
        self.history.clear();
        self.message.clear();
        self.summary = Default::default();
        self.issues.clear();
        self.health = Default::default();
        self.top_pages.clear();
        self.fix_first.clear();
        self.ignore_rules.clear();
        self.ignore_draft = None;
        self.comparison = None;
        self.sitemap = None;
        self.external.clear();
        self.external_search.clear();
        self.results.query = queries::GridQuery {
            crawl_id,
            ..Default::default()
        };
        self.results.reset(&self.worker);
        self.worker.send(Request::Overview(crawl_id));
        self.worker.send(Request::ListIgnore(project_id));
    }

    /// `(crawl id, created)` of the other completed crawls of the open project, newest first.
    fn baselines(&self, crawl_id: i64) -> Vec<(i64, String)> {
        self.projects
            .iter()
            .find(|p| Some(p.id) == self.project_id)
            .map(|p| {
                p.crawls
                    .iter()
                    .filter(|c| c.id != crawl_id && c.status == status::COMPLETED)
                    .map(|c| (c.id, c.created.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn compare_with(&mut self, baseline: i64, current: i64) {
        self.comparison = None;
        self.view = View::Compare;
        self.worker.send(Request::Compare { baseline, current });
    }

    fn select(&mut self, id: i64, remember: bool) {
        if let Some(previous) = self.selected
            && remember
            && previous != id
        {
            self.history.push(previous);
        }
        self.selected = Some(id);
        self.worker.send(Request::Detail(id));
    }

    fn refresh(&mut self) {
        self.last_refresh = Instant::now();
        let Some(crawl_id) = self.crawl_id else {
            return;
        };
        self.results.refresh(&self.worker);
        self.worker.send(Request::Overview(crawl_id));
        if self.view == View::External {
            self.worker.send(Request::External(crawl_id));
        }
        if self.view == View::Sitemap {
            self.worker.send(Request::Sitemap(crawl_id));
        }
        if let Some(id) = self.selected {
            self.worker.send(Request::Detail(id));
        }
    }

    fn receive(&mut self) {
        if let Some(Ok(version)) = self.update_check.as_ref().map(|r| r.try_recv()) {
            self.new_version = Some(version);
        }
        while let Ok(response) = self.worker.responses.try_recv() {
            match response {
                Response::Projects(p) => self.projects = p,
                Response::Count { generation, count } => self.results.on_count(generation, count),
                Response::Page {
                    generation,
                    epoch,
                    index,
                    rows,
                } => self.results.on_page(generation, epoch, index, rows),
                Response::Overview {
                    crawl_id,
                    summary,
                    issues,
                    health,
                    top_pages,
                    fix_first,
                } => {
                    if Some(crawl_id) == self.crawl_id {
                        self.summary = summary;
                        self.issues = issues;
                        self.health = health;
                        self.top_pages = top_pages;
                        self.fix_first = fix_first;
                    }
                }
                Response::Detail(id, detail) => {
                    if self.selected == Some(id) {
                        self.detail = detail;
                    }
                }
                Response::External(crawl_id, rows) => {
                    if Some(crawl_id) == self.crawl_id {
                        self.external = rows;
                    }
                }
                Response::Created {
                    project_id,
                    crawl_id,
                } => {
                    self.starting = false;
                    self.engine = Some(crawler::spawn(self.db.clone(), crawl_id));
                    self.open_crawl(project_id, crawl_id);
                    self.worker.send(Request::Projects);
                }
                Response::Ignore(project_id, rules) => {
                    if self.project_id == Some(project_id) {
                        self.ignore_rules = rules;
                        // Counters, lists and details depend on the rules.
                        self.refresh();
                    }
                }
                Response::Sitemap(crawl_id, view) => {
                    if Some(crawl_id) == self.crawl_id {
                        self.sitemap = Some(view);
                    }
                }
                Response::Compare(c) => {
                    if Some(c.current) == self.crawl_id {
                        self.comparison = Some(c);
                    }
                }
                Response::Message(m) => self.message = m,
                Response::Error(e) => {
                    self.starting = false;
                    self.results.retry();
                    self.message = format!("Error: {e}");
                }
            }
        }
    }

    fn poll_engine(&mut self, ctx: &egui::Context) {
        let Some(engine) = &self.engine else { return };
        if engine.is_finished() {
            let finished = engine.crawl_id;
            self.engine = None;
            self.worker.send(Request::Projects);
            if self.crawl_id == Some(finished) {
                self.refresh();
                // Do not move the user away while they are inspecting a URL.
                if self.selected.is_none() && self.view != View::Setup {
                    self.view = View::Dashboard;
                }
            }
            return;
        }
        if self.last_refresh.elapsed() >= REFRESH {
            let watching = self.crawl_id == Some(engine.crawl_id);
            if watching {
                self.refresh();
            } else {
                self.last_refresh = Instant::now();
            }
        }
        ctx.request_repaint_after(Duration::from_millis(200));
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if let Some(logo) = &self.logo {
                ui.add(egui::Image::new((logo.id(), egui::vec2(28.0, 28.0))));
            }
            ui.label(
                egui::RichText::new("Analixy Crawler")
                    .size(17.0)
                    .strong()
                    .color(theme::TEXT),
            );
        });
        ui.add_space(10.0);
        let button = theme::primary_button("+ New project").min_size(egui::vec2(0.0, 32.0));
        if ui
            .vertical_centered_justified(|ui| ui.add(button))
            .inner
            .clicked()
        {
            self.form = Default::default();
            self.view = View::Setup;
        }
        ui.add_space(10.0);
        let mut open = None;
        let mut new_in = None;
        let mut delete = None;
        let running = self.engine.as_ref().map(|e| e.crawl_id);
        let live = if self.engine.as_ref().is_some_and(CrawlHandle::is_paused) {
            "paused"
        } else {
            "running"
        };
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                self.nav(ui);
                ui.label(egui::RichText::new("PROJECTS").small().color(theme::MUTED));
                for project in &self.projects {
                    egui::CollapsingHeader::new(&project.name)
                        .id_salt(project.id)
                        .default_open(
                            self.project_id == Some(project.id) || self.projects.len() == 1,
                        )
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(egui::RichText::new(&project.start_url).weak())
                                    .truncate(),
                            );
                            if ui.button("New crawl").clicked() {
                                new_in = Some(project.clone());
                            }
                            for crawl in &project.crawls {
                                let state = if running == Some(crawl.id) {
                                    live
                                } else {
                                    status_text(&crawl.status)
                                };
                                if ui
                                    .selectable_label(
                                        self.crawl_id == Some(crawl.id),
                                        format!("{} · {state}", crawl.created),
                                    )
                                    .clicked()
                                {
                                    open = Some((project.id, crawl.id));
                                }
                            }
                            let busy = project.crawls.iter().any(|c| running == Some(c.id));
                            if self.confirm_delete == Some(project.id) {
                                ui.horizontal(|ui| {
                                    if ui.button("Confirm delete").clicked() {
                                        delete = Some(project.id);
                                    }
                                    if ui.button("Cancel").clicked() {
                                        self.confirm_delete = None;
                                    }
                                });
                            } else if ui
                                .add_enabled(!busy, egui::Button::new("Delete project").small())
                                .clicked()
                            {
                                self.confirm_delete = Some(project.id);
                            }
                        });
                }
                if self.projects.is_empty() {
                    ui.weak("No projects yet.");
                }
            });
        if let Some((project, crawl)) = open {
            self.open_crawl(project, crawl);
        }
        if let Some(project) = new_in {
            // Use the project URL rather than the settings of the last crawl.
            self.form = Default::default();
            self.form.settings.start_url = project.start_url;
            self.form.project = Some((project.id, project.name));
            self.view = View::Setup;
        }
        if let Some(id) = delete {
            self.confirm_delete = None;
            if self.project_id == Some(id) {
                self.project_id = None;
                self.crawl_id = None;
                self.selected = None;
                self.detail = None;
                self.view = View::Home;
            }
            self.form = Default::default();
            self.worker.send(Request::DeleteProject(id));
        }
    }

    /// Menu of the open crawl; findings are listed under "Issues".
    fn nav(&mut self, ui: &mut egui::Ui) {
        if self.crawl_id.is_none() {
            return;
        }
        let width = ui.available_width();
        let item = |selected: bool, label: String| {
            egui::Button::selectable(selected, label)
                .right_text("")
                .min_size(egui::vec2(width, 30.0))
        };
        let dashboard = item(self.view == View::Dashboard, "Dashboard".into());
        if ui.add(dashboard).clicked() {
            self.view = View::Dashboard;
        }

        let explorer = item(
            self.view == View::Results && self.results.query.rule.is_none(),
            "URL explorer".into(),
        );
        if ui.add(explorer).clicked() {
            if self.results.query.rule.take().is_some() {
                self.results.reset(&self.worker);
            }
            self.view = View::Results;
        }
        let external = item(self.view == View::External, "External links".into());
        if ui.add(external).clicked()
            && let Some(crawl_id) = self.crawl_id
        {
            self.view = View::External;
            self.worker.send(Request::External(crawl_id));
        }
        let sitemap = item(self.view == View::Sitemap, "Sitemap & robots".into());
        if ui.add(sitemap).clicked()
            && let Some(crawl_id) = self.crawl_id
        {
            self.view = View::Sitemap;
            self.worker.send(Request::Sitemap(crawl_id));
        }

        let arrow = if self.issues_open { "−" } else { "+" };
        let issues = egui::Button::selectable(
            self.view == View::Issues,
            format!("Issues ({})", self.issues.len()),
        )
        .right_text(arrow)
        .min_size(egui::vec2(width, 30.0));
        if ui.add(issues).clicked() {
            // The first click shows the list; clicking again on that page toggles it.
            if self.view == View::Issues || !self.issues_open {
                self.issues_open = !self.issues_open;
            }
            self.view = View::Issues;
        }
        let mut chosen = None;
        if self.issues_open {
            for issue in &self.issues {
                let active = self.view == View::Results
                    && self.results.query.rule.as_deref() == Some(issue.rule.as_str());
                let color = match issue.severity {
                    ERROR => theme::ERROR_COLOR,
                    WARNING => theme::WARN_COLOR,
                    _ => PRIMARY,
                };
                ui.horizontal(|ui| {
                    let (dot, _) =
                        ui.allocate_exact_size(egui::vec2(14.0, 8.0), egui::Sense::hover());
                    ui.painter().circle_filled(
                        dot.right_center() - egui::vec2(3.5, 0.0),
                        3.5,
                        color,
                    );
                    let title = rule_title(&issue.rule);
                    let button = egui::Button::selectable(active, title)
                        .frame_when_inactive(false)
                        .right_text(issue.urls.to_string())
                        .truncate()
                        .min_size(egui::vec2(ui.available_width(), 26.0));
                    if ui.add(button).on_hover_text(title).clicked() {
                        chosen = Some(issue.rule.clone());
                    }
                });
            }
        }
        if let Some(rule) = chosen {
            self.open_rule(rule);
        }

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let Some(crawl_id) = self.crawl_id else {
            return;
        };
        let (name, url) = self
            .projects
            .iter()
            .find(|p| Some(p.id) == self.project_id)
            .map(|p| (p.name.clone(), p.start_url.clone()))
            .unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(name)
                    .size(18.0)
                    .strong()
                    .color(theme::TEXT),
            );
            let color = match self.summary.status.as_str() {
                status::COMPLETED => OK_COLOR,
                status::FAILED | status::CANCELLED => ui.visuals().error_fg_color,
                status::RUNNING => PRIMARY,
                _ => ui.visuals().warn_fg_color,
            };
            theme::badge(ui, status_text(&self.summary.status), color);
            ui.add(egui::Label::new(egui::RichText::new(url).color(theme::MUTED)).truncate());
        });
        ui.horizontal_wrapped(|ui| {
            let engine_here = self.engine.as_ref().filter(|e| e.crawl_id == crawl_id);
            if let Some(engine) = engine_here {
                if engine.is_paused() {
                    if ui.button("Resume").clicked() {
                        engine.resume();
                    }
                } else if ui.button("Pause").clicked() {
                    engine.pause();
                }
                if ui.button("Stop crawl").clicked() {
                    engine.cancel();
                }
                ui.spinner();
            } else if matches!(
                self.summary.status.as_str(),
                status::INTERRUPTED | status::PAUSED | status::FAILED
            ) && ui
                .add_enabled(self.engine.is_none(), egui::Button::new("Continue crawl"))
                .on_disabled_hover_text("Another crawl is running")
                .clicked()
            {
                self.engine = Some(crawler::spawn(self.db.clone(), crawl_id));
                self.summary.status = status::RUNNING.into();
            }
            let s = &self.summary;
            ui.label(format!("Pending {}", s.pending));
            ui.colored_label(OK_COLOR, format!("Completed {}", s.done));
            ui.colored_label(ui.visuals().warn_fg_color, format!("Blocked {}", s.blocked));
            ui.colored_label(ui.visuals().error_fg_color, format!("Errors {}", s.errors));
            ui.separator();
            if ui.button("Export table to CSV…").clicked()
                && let Some(path) = save_dialog("analixy-results.csv")
            {
                self.worker
                    .send(Request::ExportTable(self.results.query.clone(), path));
            }
            if ui
                .button("Export markdown report…")
                .on_hover_text("Findings with affected URLs, ready to hand to an AI assistant")
                .clicked()
            {
                self.report_open = true;
            }
            let baselines = self.baselines(crawl_id);
            let previous = baselines.iter().find(|c| c.0 < crawl_id).map(|c| c.0);
            if ui
                .add_enabled(
                    previous.is_some() && self.summary.status == status::COMPLETED,
                    egui::Button::new("Compare with previous crawl"),
                )
                .on_disabled_hover_text("Needs a finished crawl and an earlier completed crawl")
                .clicked()
                && let Some(baseline) = previous
            {
                self.compare_with(baseline, crawl_id);
            }
            // The broken link report also works during a crawl, with the data so far.
            if ui.button("Broken link report…").clicked()
                && let Some(path) = save_dialog("analixy-broken-links.csv")
            {
                self.worker.send(Request::ExportBroken(crawl_id, path));
            }
        });
        let s = &self.summary;
        let mut warnings = Vec::new();
        if s.url_limit_hit {
            warnings.push("URL limit reached: the crawl is incomplete.");
        }
        if s.depth_limit_hit {
            warnings.push("Some URLs were not crawled because of the depth limit.");
        }
        if s.status == status::CANCELLED {
            warnings.push("Crawl cancelled: results are partial.");
        }
        if s.status != status::COMPLETED && s.status != status::CANCELLED {
            warnings.push("Crawl not finished: site-wide findings (broken links, duplicates, etc.) are computed at the end.");
        }
        for w in warnings {
            ui.colored_label(ui.visuals().warn_fg_color, w);
        }
        if !s.note.is_empty() {
            ui.collapsing("Crawl notes", |ui| {
                egui::ScrollArea::vertical()
                    .max_height(80.0)
                    .show(ui, |ui| ui.label(s.note.trim_end()));
            });
        }
    }

    fn issues_view(&mut self, ui: &mut egui::Ui) {
        let mut chosen = None;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                if self.issues.is_empty() {
                    ui.weak("No findings yet.");
                }
                egui::Grid::new("issues")
                    .num_columns(3)
                    .striped(true)
                    .min_col_width(80.0)
                    .show(ui, |ui| {
                        ui.strong("Priority");
                        ui.strong("Finding");
                        ui.strong("Affected URLs");
                        ui.end_row();
                        for issue in &self.issues {
                            let (label, color) = match issue.severity {
                                ERROR => ("Error", ui.visuals().error_fg_color),
                                WARNING => ("Warning", ui.visuals().warn_fg_color),
                                _ => ("Info", ui.visuals().weak_text_color()),
                            };
                            ui.colored_label(color, label);
                            if ui.link(rule_title(&issue.rule)).clicked() {
                                chosen = Some(issue.rule.clone());
                            }
                            ui.label(issue.urls.to_string());
                            ui.end_row();
                        }
                    });
            });
        if let Some(rule) = chosen {
            self.open_rule(rule);
        }
    }

    /// Goes to the URLs affected by a finding.
    fn open_rule(&mut self, rule: String) {
        self.results.query.rule = Some(rule);
        self.results.query.filter = queries::Filter::All;
        self.results.query.search.clear();
        self.results.reset(&self.worker);
        self.view = View::Results;
        self.detail_tab = detail::Tab::Findings;
    }

    fn home(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.35).max(0.0));
            if ui
                .add(theme::primary_button("Create project").min_size(egui::vec2(180.0, 40.0)))
                .clicked()
            {
                self.form = Default::default();
                self.view = View::Setup;
            }
        });
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.receive();
        let ctx = ui.ctx().clone();
        self.poll_engine(&ctx);

        egui::Panel::left("projects")
            .default_size(230.0)
            .resizable(true)
            .frame(theme::sidebar_frame())
            .show(ui, |ui| {
                egui::Panel::bottom("version")
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| self.version_info(ui));
                self.sidebar(ui);
            });
        if !matches!(self.view, View::Home | View::Setup) {
            egui::Panel::top("toolbar")
                .frame(theme::page_frame())
                .show(ui, |ui| {
                    ui.add_space(4.0);
                    self.toolbar(ui);
                    ui.add_space(4.0);
                });
        }
        if !self.message.is_empty() {
            egui::Panel::bottom("message").show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.small_button("×").clicked() {
                        self.message.clear();
                    }
                    ui.label(&self.message);
                });
            });
        }
        let mut action = None;
        if self.view == View::Results
            && self.selected.is_some()
            && let Some(d) = &self.detail
        {
            egui::Panel::bottom("detail")
                .resizable(true)
                .default_size(300.0)
                .size_range(160.0..=600.0)
                .show(ui, |ui| {
                    action = detail::show(
                        ui,
                        d,
                        &mut self.detail_tab,
                        !self.history.is_empty(),
                        self.results.query.rule.as_deref(),
                    );
                    ui.take_available_space();
                });
        }
        let central = egui::CentralPanel::default().frame(theme::page_frame());
        central.show(ui, |ui| match self.view {
            View::Home => self.home(ui),
            View::Setup => {
                if let Some((project_id, name, settings)) = self.form.show(ui) {
                    if self.engine.is_some() {
                        self.form.error =
                            "A crawl is running; wait for it to finish or stop it first.".into();
                    } else if !self.starting {
                        self.starting = true;
                        self.worker.send(Request::CreateCrawl {
                            project_id,
                            name,
                            settings: Box::new(settings),
                        });
                    }
                }
            }
            View::Dashboard => {
                let finished = self.summary.status == status::COMPLETED;
                match dashboard::show(
                    ui,
                    &self.health,
                    &self.issues,
                    &self.fix_first,
                    &self.top_pages,
                    &self.ignore_rules,
                    finished,
                ) {
                    Some(dashboard::Action::Rule(rule)) => self.open_rule(rule),
                    Some(dashboard::Action::OpenPage(id)) => {
                        if self.results.query.rule.take().is_some() {
                            self.results.reset(&self.worker);
                        }
                        self.view = View::Results;
                        self.select(id, true);
                    }
                    Some(dashboard::Action::Issues) => self.view = View::Issues,
                    Some(dashboard::Action::DeleteIgnore(rule_id)) => {
                        if let Some(project_id) = self.project_id {
                            self.worker.send(Request::DeleteIgnore {
                                project_id,
                                rule_id,
                            });
                        }
                    }
                    None => {}
                }
            }
            View::Results => {
                self.results.filter_bar(ui, &self.worker);
                ui.separator();
                if let Some(id) = self.results.table(ui, &self.worker, self.selected) {
                    self.select(id, true);
                }
            }
            View::Issues => self.issues_view(ui),
            View::Sitemap => match &self.sitemap {
                Some(view) => sitemap::show(ui, view),
                None => {
                    ui.weak("Loading…");
                }
            },
            View::Compare => {
                if let (Some(c), Some(crawl_id)) = (&self.comparison, self.crawl_id) {
                    let choices = self.baselines(crawl_id);
                    if let Some(baseline) = compare::show(ui, c, &choices) {
                        self.compare_with(baseline, crawl_id);
                    }
                } else {
                    ui.weak("Comparing…");
                }
            }
            View::External => {
                if let Some(id) = external::show(ui, &self.external, &mut self.external_search) {
                    // Show the source page with its outlinks open.
                    if self.results.query.rule.take().is_some() {
                        self.results.reset(&self.worker);
                    }
                    self.view = View::Results;
                    self.detail_tab = detail::Tab::Outlinks;
                    self.select(id, false);
                }
            }
        });
        self.ignore_dialog(ui.ctx());
        self.report_dialog(ui.ctx());
        match action {
            Some(detail::Action::Open(id)) => self.select(id, true),
            Some(detail::Action::Ignore { rule, url, target }) => {
                self.ignore_draft = Some(IgnoreDraft {
                    rule,
                    url_pattern: escape_glob(&url),
                    target_pattern: escape_glob(&target),
                });
            }
            Some(detail::Action::Back) => {
                if let Some(id) = self.history.pop() {
                    self.select(id, false);
                }
            }
            Some(detail::Action::Close) => {
                self.selected = None;
                self.detail = None;
                self.history.clear();
            }
            None => {}
        }
    }
}

impl App {
    /// Choices for the markdown report; they are kept for the session.
    fn report_dialog(&mut self, ctx: &egui::Context) {
        if !self.report_open {
            return;
        }
        let Some(crawl_id) = self.crawl_id else {
            self.report_open = false;
            return;
        };
        let previous = self
            .baselines(crawl_id)
            .into_iter()
            .find(|c| c.0 < crawl_id)
            .map(|c| c.0);
        let (mut export, mut cancel) = (false, false);
        egui::Window::new("Markdown report")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                let options = &mut self.report_options;
                ui.label("Findings to include");
                for (value, label) in [
                    (3, "Errors only"),
                    (2, "Errors and warnings"),
                    (1, "All findings"),
                ] {
                    ui.radio_value(&mut options.min_severity, value, label);
                }
                ui.add_space(4.0);
                ui.label("URLs listed per finding");
                ui.horizontal(|ui| {
                    for value in [10, 25, 100] {
                        ui.radio_value(&mut options.urls_per_rule, value, value.to_string());
                    }
                });
                ui.add_space(4.0);
                ui.add_enabled(
                    previous.is_some(),
                    egui::Checkbox::new(
                        &mut self.report_changes,
                        "Include changes since previous crawl",
                    ),
                )
                .on_disabled_hover_text("There is no earlier completed crawl");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    export = ui.add(theme::primary_button("Export…")).clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        if export {
            self.report_open = false;
            if let Some(path) = save_dialog_as("analixy-report.md", "Markdown", &["md"]) {
                let mut options = self.report_options.clone();
                options.compare_with = previous.filter(|_| self.report_changes);
                self.worker
                    .send(Request::ExportReport(crawl_id, options, path));
            }
        } else if cancel {
            self.report_open = false;
        }
    }

    /// Confirms an ignore rule; the patterns start as the exact finding and can be widened.
    fn ignore_dialog(&mut self, ctx: &egui::Context) {
        let Some(draft) = &mut self.ignore_draft else {
            return;
        };
        let mut add = false;
        let mut cancel = false;
        egui::Window::new("Ignore finding")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(format!("Finding: {}", rule_title(&draft.rule)));
                ui.label(
                    egui::RichText::new(
                        "Matching findings are hidden in this project, in every crawl. \
                         `*` matches any text; leave a field empty to match anything.",
                    )
                    .weak(),
                );
                ui.add_space(6.0);
                ui.label("Page URL pattern");
                ui.add(egui::TextEdit::singleline(&mut draft.url_pattern).desired_width(480.0));
                ui.label("Target pattern");
                ui.add(egui::TextEdit::singleline(&mut draft.target_pattern).desired_width(480.0));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    add = ui.add(theme::primary_button("Add ignore rule")).clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        if add && let (Some(project_id), Some(draft)) = (self.project_id, self.ignore_draft.take())
        {
            self.worker.send(Request::AddIgnore {
                project_id,
                rule: draft.rule,
                url_pattern: draft.url_pattern,
                target_pattern: draft.target_pattern,
            });
        } else if cancel {
            self.ignore_draft = None;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

fn save_dialog(name: &str) -> Option<PathBuf> {
    save_dialog_as(name, "CSV", &["csv"])
}

fn save_dialog_as(name: &str, filter: &str, extensions: &[&str]) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_file_name(name)
        .add_filter(filter, extensions)
        .save_file()
}

fn status_text(value: &str) -> &str {
    match value {
        status::RUNNING => "Running",
        status::PAUSED => "Paused",
        status::INTERRUPTED => "Interrupted",
        status::COMPLETED => "Completed",
        status::CANCELLED => "Cancelled",
        status::FAILED => "Failed",
        other => other,
    }
}
