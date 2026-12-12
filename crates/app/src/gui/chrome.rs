//! 頂部工具列、左側功能選單與底部狀態列。

use super::icons::{self, Icon};
use super::panels::Tab;
use super::theme;
use super::App;
use eframe::egui::{self, Align, Align2, Color32, FontId, Layout, Rect, Sense, pos2, vec2};
use owncut_core::Project;

pub const RAIL_W: f32 = 72.0;
const RAIL_ITEM_H: f32 = 56.0;

/// 頂部列的按鈕：沒有滑鼠停在上面時不畫底框。
fn flat(button: egui::Button<'_>) -> egui::Button<'_> {
    button.frame_when_inactive(false)
}

pub fn top_bar(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal_centered(|ui| {
        ui.label(egui::RichText::new("OwnCut").heading().strong().color(theme::TEXT));
        ui.add_space(6.0);
        if ui.add(flat(icons::labeled(Icon::FilePlus, "新專案"))).clicked() && app.confirm_discard() {
            app.reset_to(Project::default(), None);
            app.panels.media.clear();
            if app.persist {
                super::session::remember(None);
            }
        }
        if ui.add(flat(icons::labeled(Icon::Folder, "開啟"))).on_hover_text("Ctrl+O").clicked() {
            app.open_dialog();
        }
        if ui.add(flat(icons::labeled(Icon::Save, "儲存"))).on_hover_text("Ctrl+S").clicked() {
            app.save(false);
        }
        if ui.add(flat(icons::button(Icon::SaveAs))).on_hover_text("另存新檔（Ctrl+Shift+S）").clicked() {
            app.save(true);
        }
        let backup = format!("開啟自動備份資料夾\n編輯中每 {} 秒自動備份，下次啟動會自動還原。\n{}", super::session::AUTOSAVE_SECS, super::session::dir().display());
        if ui.add(flat(icons::button(Icon::Folder))).on_hover_text(backup).clicked() {
            super::session::reveal();
        }
        ui.separator();
        if ui.add_enabled(!app.undo.is_empty(), flat(icons::button(Icon::Undo))).on_hover_text("復原（Ctrl+Z）").clicked() {
            app.undo();
        }
        if ui.add_enabled(!app.redo.is_empty(), flat(icons::button(Icon::Redo))).on_hover_text("重做（Ctrl+Y）").clicked() {
            app.redo();
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(theme::primary(Icon::Export, "匯出影片")).clicked() {
                app.panels.export_open = true;
            }
            // 專案名稱與儲存狀態置於剩下的空間中央。
            ui.with_layout(Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| project_title(app, ui));
        });
    });
}

fn project_title(app: &App, ui: &mut egui::Ui) {
    let name = app
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .map_or_else(|| app.project.name.clone(), |n| n.to_string_lossy().into_owned());
    let state = if !app.dirty() {
        "已儲存"
    } else if app.autosaved.as_ref() == Some(&app.project) {
        "已自動備份"
    } else {
        "尚未儲存"
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(&name, 0.0, egui::TextFormat::simple(FontId::proportional(14.0), theme::TEXT));
    job.append(state, 10.0, egui::TextFormat::simple(FontId::proportional(12.5), theme::MUTED));
    ui.add(egui::Label::new(job).truncate());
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
    // 視窗較矮時壓低每一項，盡量不用捲動。
    let height = ((ui.available_height() - 12.0) / 7.0).clamp(44.0, RAIL_ITEM_H);
    for (tab, icon, label) in [
        (Tab::Media, Icon::Film, "媒體"),
        (Tab::Effects, Icon::Sparkle, "特效"),
        (Tab::Transitions, Icon::Transition, "轉場"),
        (Tab::Text, Icon::Type, "標題"),
        (Tab::Download, Icon::Download, "下載"),
        (Tab::Subtitle, Icon::Captions, "字幕"),
        (Tab::Speech, Icon::Mic, "配音"),
    ] {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        let selected = app.panels.tab == tab;
        let fill = if selected {
            Color32::from_rgb(38, 40, 46)
        } else if response.hovered() {
            theme::CARD
        } else {
            Color32::TRANSPARENT
        };
        let color = if selected { theme::ACCENT } else { theme::MUTED };
        ui.painter().rect_filled(rect, 8.0, fill);
        icons::image(icon, 22.0)
            .tint(color)
            .paint_at(ui, Rect::from_center_size(pos2(rect.center().x, rect.top() + height * 0.35), vec2(22.0, 22.0)));
        ui.painter().text(pos2(rect.center().x, rect.bottom() - height * 0.2), Align2::CENTER_CENTER, label, FontId::proportional(12.5), color);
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
    let format = format!("{} × {} · {} fps", app.project.width, app.project.height, app.project.fps);
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(egui::RichText::new(format).small().color(theme::MUTED));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| match &app.message {
                Some((text, is_error)) => {
                    let (icon, color) =
                        if *is_error { (Icon::Alert, theme::DANGER) } else { (Icon::Check, theme::SUCCESS) };
                    icons::show(ui, icon, 16.0, color);
                    // 長訊息（如 ffmpeg 錯誤）只顯示開頭，完整內容放在提示中。
                    let first = text.lines().next().unwrap_or_default();
                    let width = (ui.available_width() - 28.0).max(0.0);
                    let label = egui::Label::new(egui::RichText::new(first).small().color(color)).truncate();
                    ui.scope(|ui| {
                        ui.set_max_width(width);
                        ui.add(label).on_hover_text(text);
                    });
                    let close = egui::Button::image(icons::image(Icon::Close, 14.0).tint(theme::MUTED)).frame(false);
                    dismiss = ui.add(close).on_hover_text("關閉訊息").clicked();
                }
                None => {
                    ui.label(egui::RichText::new("就緒").small().color(theme::MUTED));
                }
            });
        });
    });
    if dismiss {
        app.message = None;
    }
}
