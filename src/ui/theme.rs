//! Açık tema ve ortak görsel parçalar.

use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke};

/// Marka rengi (#2463EB).
pub const PRIMARY: Color32 = Color32::from_rgb(0x24, 0x63, 0xEB);
pub const OK_COLOR: Color32 = Color32::from_rgb(0x15, 0x80, 0x3D);
pub const ERROR_COLOR: Color32 = Color32::from_rgb(0xDC, 0x26, 0x26);
pub const WARN_COLOR: Color32 = Color32::from_rgb(0xC2, 0x6A, 0x05);
pub const TEXT: Color32 = Color32::from_rgb(0x11, 0x18, 0x27);
pub const MUTED: Color32 = Color32::from_rgb(0x6B, 0x72, 0x80);
pub const BORDER: Color32 = Color32::from_rgb(0xE5, 0xE7, 0xEB);
const SUBTLE: Color32 = Color32::from_rgb(0xF9, 0xFA, 0xFB);
const HOVER: Color32 = Color32::from_rgb(0xF3, 0xF4, 0xF6);

/// Sistem temasından bağımsız olarak beyaz arayüz.
pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Light);
    ctx.all_styles_mut(|style| {
        let mut v = egui::Visuals::light();
        v.panel_fill = Color32::WHITE;
        v.window_fill = Color32::WHITE;
        v.extreme_bg_color = Color32::WHITE;
        v.faint_bg_color = SUBTLE;
        v.selection.bg_fill = Color32::from_rgb(0xE3, 0xEC, 0xFD);
        v.selection.stroke.color = Color32::from_rgb(0x12, 0x35, 0x80);
        v.hyperlink_color = PRIMARY;
        v.error_fg_color = ERROR_COLOR;
        v.warn_fg_color = WARN_COLOR;
        let radius = CornerRadius::same(6);
        let w = &mut v.widgets;
        for state in [
            &mut w.noninteractive,
            &mut w.inactive,
            &mut w.hovered,
            &mut w.active,
            &mut w.open,
        ] {
            state.corner_radius = radius;
        }
        w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        w.noninteractive.fg_stroke.color = Color32::from_rgb(0x37, 0x41, 0x51);
        w.inactive.bg_fill = HOVER;
        w.inactive.weak_bg_fill = HOVER;
        w.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        style.visuals = v;
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 4.0);
    });
}

pub fn card() -> Frame {
    Frame::new()
        .fill(Color32::WHITE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
}

pub fn sidebar_frame() -> Frame {
    Frame::new().fill(SUBTLE).inner_margin(Margin::same(12))
}

pub fn page_frame() -> Frame {
    Frame::new()
        .fill(Color32::WHITE)
        .inner_margin(Margin::symmetric(16, 10))
}

pub fn primary_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE).strong()).fill(PRIMARY)
}

pub fn badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    Frame::new()
        .fill(color.gamma_multiply(0.1))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| ui.label(RichText::new(text).small().color(color)));
}

/// Sağ tık menüsü: (menü yazısı, panoya kopyalanacak metin). Boş metinler atlanır.
pub fn copy_menu(response: &egui::Response, items: &[(&str, &str)]) {
    response.context_menu(|ui| {
        ui.set_min_width(150.0);
        for (label, text) in items.iter().filter(|i| !i.1.is_empty()) {
            if ui.button(*label).clicked() {
                ui.ctx().copy_text((*text).to_owned());
                ui.close();
            }
        }
    });
}

/// Sağ tıkla kopyalanabilen, satır kaydıran metin.
pub fn copyable(ui: &mut egui::Ui, text: &str, rich: RichText) {
    let response = ui.add(egui::Label::new(rich).wrap().sense(egui::Sense::click()));
    copy_menu(&response, &[("Copy", text)]);
}
