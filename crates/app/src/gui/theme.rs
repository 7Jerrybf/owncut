//! 色彩、字級與間距。

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle, vec2};

pub const ACCENT: Color32 = Color32::from_rgb(79, 124, 255);
pub const BG: Color32 = Color32::from_rgb(14, 16, 20);
pub const PANEL: Color32 = Color32::from_rgb(23, 26, 32);
pub const CARD: Color32 = Color32::from_rgb(32, 36, 45);
pub const BORDER: Color32 = Color32::from_rgb(44, 49, 60);
pub const TEXT: Color32 = Color32::from_rgb(228, 231, 238);
pub const MUTED: Color32 = Color32::from_rgb(142, 150, 166);
pub const WARNING: Color32 = Color32::from_rgb(255, 196, 77);
pub const DANGER: Color32 = Color32::from_rgb(255, 107, 107);
pub const SUCCESS: Color32 = Color32::from_rgb(95, 211, 141);
pub const PLAYHEAD: Color32 = Color32::from_rgb(255, 84, 96);

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, FontId::new(22.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(16.5, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(16.5, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(15.5, FontFamily::Monospace)),
        ]
        .into();
        let s = &mut style.spacing;
        s.item_spacing = vec2(8.0, 8.0);
        s.button_padding = vec2(10.0, 6.0);
        s.interact_size = vec2(44.0, 30.0);
        s.icon_width = 20.0;
        s.icon_width_inner = 11.0;
        s.slider_width = 160.0;
        s.combo_width = 120.0;
        s.window_margin = Margin::same(16);
        s.menu_margin = Margin::same(8);

        let v = &mut style.visuals;
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.extreme_bg_color = BG;
        v.faint_bg_color = CARD;
        v.selection.bg_fill = ACCENT.gamma_multiply(0.55);
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        v.hyperlink_color = ACCENT;
        v.warn_fg_color = WARNING;
        v.error_fg_color = DANGER;
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(8);

        let w = &mut v.widgets;
        w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        for (state, fill, text) in [
            (&mut w.inactive, CARD, TEXT),
            (&mut w.hovered, Color32::from_rgb(47, 53, 66), Color32::WHITE),
            (&mut w.active, Color32::from_rgb(58, 66, 84), Color32::WHITE),
            (&mut w.open, CARD, TEXT),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.fg_stroke = Stroke::new(1.0, text);
            state.corner_radius = CornerRadius::same(7);
        }
    });
}

/// 主要動作按鈕（強調色底）。
pub fn primary(button: egui::Button<'_>) -> egui::Button<'_> {
    button.fill(ACCENT)
}

/// 面板外框。
pub fn panel(fill: Color32, margin: i8) -> egui::Frame {
    egui::Frame::new().fill(fill).inner_margin(Margin::same(margin))
}

/// 屬性面板中的分組卡片。
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(BG.gamma_multiply(0.6))
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(10)
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}
