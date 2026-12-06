//! 頂部工具列、左側功能選單與底部狀態列。

use super::icons::{self, Icon};
use super::panels::Tab;
use super::theme;
use super::App;
use eframe::egui::{self, Align, Align2, Color32, FontId, Layout, Rect, Sense, pos2, vec2};
use owncut_core::Project;

pub const RAIL_W: f32 = 84.0;
const RAIL_ITEM_H: f32 = 54.0;

pub fn top_bar(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal_centered(|ui| {
        ui.label(egui::RichText::new("OwnCut").heading().strong().color(Color32::WHITE));
        ui.separator();
        if ui.add(icons::labeled(Icon::FilePlus, "新專案")).clicked() && app.confirm_discard() {
            app.reset_to(Project::default(), None);
            app.panels.media.clear();
            if app.persist {
                super::session::remember(None);
            }
        }
        if ui.add(icons::labeled(Icon::Folder, "開啟")).on_hover_text("Ctrl+O").clicked() {
            app.open_dialog();
        }
        if ui.add(icons::labeled(Icon::Save, "儲存")).on_hover_text("Ctrl+S").clicked() {
            app.save(false);
        }
        if ui.add(icons::button(Icon::SaveAs)).on_hover_text("另存新檔（Ctrl+Shift+S）").clicked() {
            app.save(true);
        }
        let backup = format!("開啟自動備份資料夾\n編輯中每 {} 秒自動備份，下次啟動會自動還原。\n{}", super::session::AUTOSAVE_SECS, super::session::dir().display());
        if ui.add(icons::button(Icon::Folder)).on_hover_text(backup).clicked() {
            super::session::reveal();
        }
        ui.separator();
        if ui.add_enabled(!app.undo.is_empty(), icons::button(Icon::Undo)).on_hover_text("復原（Ctrl+Z）").clicked() {
            app.undo();
        }
        if ui.add_enabled(!app.redo.is_empty(), icons::button(Icon::Redo)).on_hover_text("重做（Ctrl+Y）").clicked() {
            app.redo();
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(theme::primary(icons::labeled(Icon::Export, "匯出影片"))).clicked() {
                app.panels.export_open = true;
            }
        });
    });
}

/// 直式功能選單：圖示在上、文字在下。
pub fn rail(app: &mut App, ui: &mut egui::Ui) {
    // 視窗較矮時可捲動，不讓項目消失。
    egui::ScrollArea::vertical()
        .id_salt("rail_scroll")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| rail_items(app, ui));
}

fn rail_items(app: &mut App, ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing.y = 2.0;
    for (tab, icon, label) in [
        (Tab::Media, Icon::Film, "媒體"),
        (Tab::Effects, Icon::Sparkle, "特效"),
        (Tab::Transitions, Icon::Transition, "轉場"),
        (Tab::Text, Icon::Type, "標題"),
        (Tab::Download, Icon::Download, "下載"),
        (Tab::Subtitle, Icon::Captions, "字幕"),
        (Tab::Speech, Icon::Mic, "配音"),
    ] {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), RAIL_ITEM_H), Sense::click());
        let selected = app.panels.tab == tab;
        let fill = if selected {
            theme::ACCENT.gamma_multiply(0.28)
        } else if response.hovered() {
            theme::CARD
        } else {
            Color32::TRANSPARENT
        };
        let color = if selected { Color32::WHITE } else { theme::MUTED };
        ui.painter().rect_filled(rect, 10.0, fill);
        if selected {
            let mark = Rect::from_min_size(pos2(rect.left(), rect.top() + 12.0), vec2(3.0, rect.height() - 24.0));
            ui.painter().rect_filled(mark, 2.0, theme::ACCENT);
        }
        icons::image(icon, 24.0)
            .tint(color)
            .paint_at(ui, Rect::from_center_size(pos2(rect.center().x, rect.top() + 19.0), vec2(24.0, 24.0)));
        ui.painter().text(pos2(rect.center().x, rect.bottom() - 12.0), Align2::CENTER_CENTER, label, FontId::proportional(14.5), color);
        if response.clicked() {
            app.panels.tab = tab;
        }
    }
}

pub fn status_bar(app: &mut App, ui: &mut egui::Ui) {
    for job in &app.jobs.running {
        let (fraction, text) = job.task.status();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(&job.name).strong());
            if fraction >= 0.0 {
                ui.add(egui::ProgressBar::new(fraction).desired_width(260.0).show_percentage());
            } else {
                ui.spinner();
            }
            ui.label(egui::RichText::new(text).color(theme::MUTED));
            if ui.add(icons::labeled(Icon::Close, "取消")).clicked() {
                job.task.cancel();
            }
        });
    }
    super::updates::notices(app, ui);
    let mut dismiss = false;
    ui.horizontal(|ui| match &app.message {
        Some((text, is_error)) => {
            let (icon, color) = if *is_error { (Icon::Alert, theme::DANGER) } else { (Icon::Check, theme::SUCCESS) };
            icons::show(ui, icon, 17.0, color);
            // 長訊息（如 ffmpeg 錯誤）只顯示開頭，完整內容放在提示中。
            let first = text.lines().next().unwrap_or_default();
            let label = ui.add(egui::Label::new(egui::RichText::new(first).small().color(color)).truncate());
            label.on_hover_text(text);
            let close = egui::Button::image(icons::image(Icon::Close, 14.0).tint(theme::MUTED)).frame(false);
            dismiss = ui.add(close).on_hover_text("關閉訊息").clicked();
        }
        None => {
            ui.label(egui::RichText::new("就緒").small().color(theme::MUTED));
        }
    });
    if dismiss {
        app.message = None;
    }
}
