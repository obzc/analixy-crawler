//! Results table: only the visible range and its surroundings are requested.

use super::worker::{Request, Worker};
use crate::storage::queries::{COLUMNS, Filter, GridQuery, Row};
use egui_extras::{Column, TableBuilder};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

pub const PAGE_SIZE: usize = 200;
const CACHED_PAGES: usize = 12;
const ROW_HEIGHT: f32 = 20.0;

#[derive(Default)]
pub struct Results {
    pub query: GridQuery,
    pub total: usize,
    generation: u64,
    /// Increases during a live crawl; old pages are shown until new ones arrive.
    epoch: u64,
    pages: HashMap<usize, (u64, Vec<Row>)>,
    in_flight: HashSet<usize>,
    count_pending: bool,
    scroll_to_top: bool,
}

impl Results {
    /// The query changed: discard everything.
    pub fn reset(&mut self, worker: &Worker) {
        self.generation = worker.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.pages.clear();
        self.in_flight.clear();
        self.total = 0;
        self.scroll_to_top = true;
        self.count_pending = false;
        self.request_count(worker);
    }

    /// Lets requests left unanswered after an error be made again.
    pub fn retry(&mut self) {
        self.in_flight.clear();
        self.count_pending = false;
    }

    pub fn refresh(&mut self, worker: &Worker) {
        self.epoch += 1;
        self.request_count(worker);
    }

    fn request_count(&mut self, worker: &Worker) {
        if self.query.crawl_id != 0 && !self.count_pending {
            self.count_pending = true;
            worker.send(Request::Count {
                generation: self.generation,
                query: self.query.clone(),
            });
        }
    }

    pub fn on_count(&mut self, generation: u64, count: usize) {
        if generation == self.generation {
            self.total = count;
            self.count_pending = false;
        }
    }

    pub fn on_page(&mut self, generation: u64, epoch: u64, index: usize, rows: Vec<Row>) {
        if generation != self.generation {
            return;
        }
        self.in_flight.remove(&index);
        self.pages.insert(index, (epoch, rows));
        while self.pages.len() > CACHED_PAGES {
            let Some(&far) = self.pages.keys().max_by_key(|k| k.abs_diff(index)) else {
                break;
            };
            self.pages.remove(&far);
        }
    }

    fn ensure(&mut self, index: usize, worker: &Worker) {
        let fresh = self.pages.get(&index).is_some_and(|p| p.0 >= self.epoch);
        if fresh || !self.in_flight.insert(index) {
            return;
        }
        // Continue by keyset if the previous page is current.
        let after = index
            .checked_sub(1)
            .and_then(|i| self.pages.get(&i))
            .filter(|(epoch, rows)| *epoch >= self.epoch && rows.len() == PAGE_SIZE)
            .and_then(|(_, rows)| rows.last())
            .map(|r| r.cursor.clone());
        worker.send(Request::Page {
            generation: self.generation,
            epoch: self.epoch,
            index,
            query: self.query.clone(),
            after,
            limit: PAGE_SIZE,
        });
    }

    /// Search and filter bar.
    pub fn filter_bar(&mut self, ui: &mut egui::Ui, worker: &Worker) {
        let before = self.query.clone();
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.query.search)
                    .hint_text("Search URL or title")
                    .desired_width(260.0),
            );
            for (filter, label) in Filter::ALL {
                ui.selectable_value(&mut self.query.filter, filter, label);
            }
            if let Some(rule) = &self.query.rule
                && ui
                    .button(format!(
                        "Finding: {}  ×",
                        crate::audit::rules::rule_title(rule)
                    ))
                    .clicked()
            {
                self.query.rule = None;
            }
            ui.weak(format!("{} URL", self.total));
        });
        if before != self.query {
            self.reset(worker);
        }
    }

    /// Returns the URL id of the clicked row.
    pub fn table(
        &mut self,
        ui: &mut egui::Ui,
        worker: &Worker,
        selected: Option<i64>,
    ) -> Option<i64> {
        let mut clicked = None;
        let mut sort_clicked = None;
        let mut visible: Option<(usize, usize)> = None;
        let height = ui.available_height();
        let to_top = std::mem::take(&mut self.scroll_to_top);
        egui::ScrollArea::horizontal()
            .auto_shrink(false)
            .show(ui, |ui| {
                let mut table = TableBuilder::new(ui)
                    .id_salt("results")
                    .striped(true)
                    .sense(egui::Sense::click())
                    .auto_shrink(false)
                    .min_scrolled_height(0.0)
                    .max_scroll_height(height)
                    .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
                if to_top {
                    table = table.vertical_scroll_offset(0.0);
                }
                for column in COLUMNS {
                    table = table.column(
                        Column::initial(column.width)
                            .at_least(40.0)
                            .clip(true)
                            .resizable(true),
                    );
                }
                table
                    .header(24.0, |mut header| {
                        for (i, column) in COLUMNS.iter().enumerate() {
                            header.col(|ui| {
                                let arrow =
                                    match (self.query.sort == Some(i), self.query.descending) {
                                        (false, _) => "",
                                        (true, false) => " ↑",
                                        (true, true) => " ↓",
                                    };
                                let text = egui::RichText::new(format!("{}{arrow}", column.title))
                                    .strong();
                                if ui.add(egui::Button::new(text).frame(false)).clicked() {
                                    sort_clicked = Some(i);
                                }
                            });
                        }
                    })
                    .body(|body| {
                        body.rows(ROW_HEIGHT, self.total, |mut row| {
                            let index = row.index();
                            visible = Some(match visible {
                                Some((a, b)) => (a.min(index), b.max(index)),
                                None => (index, index),
                            });
                            let data = self
                                .pages
                                .get(&(index / PAGE_SIZE))
                                .and_then(|p| p.1.get(index % PAGE_SIZE));
                            row.set_selected(data.is_some_and(|d| Some(d.id) == selected));
                            for i in 0..COLUMNS.len() {
                                let (_, response) = row.col(|ui| match data {
                                    Some(d) => cell(ui, i, &d.cells[i]),
                                    None => {
                                        ui.weak("…");
                                    }
                                });
                                if let Some(d) = data {
                                    super::theme::copy_menu(
                                        &response,
                                        &[
                                            ("Copy cell", &d.cells[i]),
                                            ("Copy URL", &d.cells[0]),
                                            ("Copy row", &d.cells.join("\t")),
                                        ],
                                    );
                                }
                            }
                            if row.response().clicked() {
                                clicked = data.map(|d| d.id);
                            }
                        });
                    });
            });

        if let Some((first, last)) = visible {
            let last_page = self.total.saturating_sub(1) / PAGE_SIZE;
            // Fetch the neighbouring page when close to a page boundary.
            let from = first.saturating_sub(PAGE_SIZE / 4) / PAGE_SIZE;
            let to = ((last + PAGE_SIZE / 4) / PAGE_SIZE).min(last_page);
            for index in from..=to {
                self.ensure(index, worker);
            }
        }
        if let Some(i) = sort_clicked {
            // ascending → descending → discovery order
            (self.query.sort, self.query.descending) =
                match (self.query.sort, self.query.descending) {
                    (Some(c), false) if c == i => (Some(i), true),
                    (Some(c), true) if c == i => (None, false),
                    _ => (Some(i), false),
                };
            self.reset(worker);
        }
        clicked
    }
}

fn cell(ui: &mut egui::Ui, column: usize, text: &str) {
    let color = match COLUMNS[column].sql {
        "status" | "final_status" => match text.chars().next() {
            Some('2') => Some(super::OK_COLOR),
            Some('3') => Some(ui.visuals().warn_fg_color),
            Some('4' | '5') => Some(ui.visuals().error_fg_color),
            _ => None,
        },
        _ => None,
    };
    let mut rich = egui::RichText::new(text);
    if let Some(c) = color {
        rich = rich.color(c);
    }
    ui.add(egui::Label::new(rich).truncate().selectable(false));
}
