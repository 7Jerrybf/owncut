//! 色彩、字級與間距。

use super::icons::{self, Icon};
use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle, vec2};

pub const ACCENT: Color32 = Color32::from_rgb(242, 169, 59);
/// 強調色底上的文字。
pub const ON_ACCENT: Color32 = Color32::from_rgb(26, 18, 4);
/// 強調色的淡底，用於選取狀態。
pub const ACCENT_DIM: Color32 = Color32::from_rgb(62, 49, 28);
pub const BG: Color32 = Color32::from_rgb(16, 17, 19);
pub const PANEL: Color32 = Color32::from_rgb(23, 24, 27);
pub const CARD: Color32 = Color32::from_rgb(34, 36, 41);
pub const BORDER: Color32 = Color32::from_rgb(42, 44, 49);
pub const TEXT: Color32 = Color32::from_rgb(232, 232, 234);
pub const MUTED: Color32 = Color32::from_rgb(154, 157, 165);
pub const WARNING: Color32 = Color32::from_rgb(255, 214, 102);
pub const DANGER: Color32 = Color32::from_rgb(255, 107, 107);
pub const SUCCESS: Color32 = Color32::from_rgb(95, 211, 141);
pub const PLAYHEAD: Color32 = ACCENT;

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, FontId::new(18.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(15.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(15.0, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(13.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(14.0, FontFamily::Monospace)),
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
        v.selection.bg_fill = ACCENT_DIM;
        v.selection.stroke = Stroke::new(1.0, ACCENT);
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
            (&mut w.hovered, Color32::from_rgb(46, 48, 55), Color32::WHITE),
            (&mut w.active, Color32::from_rgb(58, 61, 68), Color32::WHITE),
            (&mut w.open, CARD, TEXT),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.fg_stroke = Stroke::new(1.0, text);
            state.corner_radius = CornerRadius::same(6);
        }
    });
}

/// 主要動作按鈕（強調色底、深色字）。
pub fn primary(icon: Icon, text: &str) -> egui::Button<'static> {
    let image = icons::image(icon, icons::SIZE).tint(ON_ACCENT);
    let text = egui::RichText::new(text).color(ON_ACCENT).strong();
    egui::Button::image_and_text(image, text).fill(ACCENT).min_size(vec2(0.0, 34.0))
}

/// 面板外框。
pub fn panel(fill: Color32, margin: i8) -> egui::Frame {
    egui::Frame::new().fill(fill).inner_margin(Margin::same(margin))
}

/// 屬性面板中的分組卡片。
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(BG)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(8)
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}
