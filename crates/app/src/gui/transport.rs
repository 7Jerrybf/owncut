//! 中央預覽區：畫面、進度列與播放控制。

use super::icons::{self, Icon};
use super::theme;
use super::timeline::format_time;
use super::App;
use eframe::egui::{self, Align, Color32, Layout, Rect, Sense, Stroke, pos2, vec2};

const BAR_H: f32 = 86.0;
pub const PLAY_SIZE: f32 = 48.0;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    egui::Panel::bottom("transport")
        .exact_size(BAR_H)
        .resizable(false)
        .frame(theme::panel(theme::PANEL, 8))
        .show(ui, |ui| controls(app, ui));
    egui::CentralPanel::default().frame(theme::panel(theme::BG, 14)).show(ui, |ui| canvas(app, ui));
}

/// 目前時間、可點擊拖曳的進度列、總長度。
fn scrubber(app: &mut App, ui: &mut egui::Ui) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let duration = app.project.duration();
    let font = egui::FontId::monospace(15.0);
    let current = ui.painter().text(
        row.left_center() + vec2(2.0, 0.0),
        egui::Align2::LEFT_CENTER,
        format_time(app.playhead),
        font.clone(),
        Color32::WHITE,
    );
    let total = ui.painter().text(
        row.right_center() - vec2(2.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        format_time(duration),
        font,
        theme::MUTED,
    );
    let rect = Rect::from_min_max(pos2(current.right() + 6.0, row.top()), pos2(total.left() - 6.0, row.bottom()));
    let response = ui.interact(rect, ui.scope_id().with("scrubber"), Sense::click_and_drag());
    let track = Rect::from_center_size(rect.center(), vec2((rect.width() - 16.0).max(1.0), 5.0));
    if duration > 0.0 {
        if let Some(p) = response.interact_pointer_pos() {
            if response.clicked() || response.dragged() {
                let f = ((p.x - track.left()) / track.width()).clamp(0.0, 1.0);
                app.seek(f as f64 * duration);
            }
        }
    }
    let progress = if duration > 0.0 { (app.playhead / duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let x = track.left() + track.width() * progress;
    let painter = ui.painter();
    painter.rect_filled(track, 3.0, theme::BORDER);
    painter.rect_filled(Rect::from_min_max(track.min, pos2(x, track.bottom())), 3.0, theme::ACCENT);
    let radius = if response.hovered() || response.dragged() { 8.0 } else { 6.0 };
    painter.circle_filled(pos2(x, track.center().y), radius, Color32::WHITE);
}

/// 圓形播放鍵。
fn play_button(ui: &mut egui::Ui, playing: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(PLAY_SIZE, PLAY_SIZE), Sense::click());
    let fill = if response.hovered() { theme::ACCENT.gamma_multiply(1.2) } else { theme::ACCENT };
    ui.painter().circle(rect.center(), PLAY_SIZE / 2.0, fill, Stroke::NONE);
    let icon = if playing { Icon::Pause } else { Icon::Play };
    // 三角形的視覺中心略偏左，往右補一點。
    let offset = if playing { 0.0 } else { 1.5 };
    icons::image(icon, 22.0)
        .tint(Color32::WHITE)
        .paint_at(ui, Rect::from_center_size(rect.center() + vec2(offset, 0.0), vec2(22.0, 22.0)));
    response.on_hover_text("播放／暫停（空白鍵）")
}

fn controls(app: &mut App, ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing.y = 6.0;
    scrubber(app, ui);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), PLAY_SIZE), Sense::hover());
    // 中間：播放控制。寬度固定，確保置中。
    let center_w = PLAY_SIZE + 34.0 * 4.0 + 6.0 * 4.0;
    let center = Rect::from_center_size(row.center(), vec2(center_w, row.height()));
    let left = Rect::from_min_max(row.min, pos2(center.left() - 4.0, row.bottom()));
    let right = Rect::from_min_max(pos2(center.right() + 4.0, row.top()), row.max);
    let child = |ui: &mut egui::Ui, id: &str, rect: Rect, layout: Layout| {
        let mut c = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect).layout(layout));
        c.set_clip_rect(rect.intersect(ui.clip_rect()));
        c
    };

    let mut ui_left = child(ui, "tools", left, Layout::left_to_right(Align::Center));
    if ui_left.add(icons::button(Icon::Camera)).on_hover_text("把目前畫面存成圖片").clicked() {
        app.snapshot_dialog(ui_left.ctx());
    }

    let frame = 1.0 / app.project.fps;
    let mut ui_center = child(ui, "buttons", center, Layout::left_to_right(Align::Center));
    ui_center.spacing_mut().item_spacing.x = 6.0;
    // 讓按鈕寬度等於最小寬度 34，總寬才會等於 `center_w`。
    ui_center.spacing_mut().button_padding = vec2(7.0, 7.0);
    let flat = |icon| icons::button(icon).frame_when_inactive(false);
    if ui_center.add(flat(Icon::SkipStart)).on_hover_text("回到開頭（Home）").clicked() {
        app.seek(0.0);
    }
    if ui_center.add(flat(Icon::StepBack)).on_hover_text("上一格（←）").clicked() {
        app.step(-1.0 * frame);
    }
    if play_button(&mut ui_center, app.player.is_some()).clicked() {
        app.toggle_play();
    }
    if ui_center.add(flat(Icon::StepForward)).on_hover_text("下一格（→）").clicked() {
        app.step(frame);
    }
    if ui_center.add(flat(Icon::SkipEnd)).on_hover_text("跳到結尾（End）").clicked() {
        app.seek(app.project.duration());
    }

    let mut ui_right = child(ui, "quality", right, Layout::right_to_left(Align::Center));
    egui::ComboBox::from_id_salt("preview_quality")
        .width(44.0)
        .selected_text(format!("{}p", app.preview_quality))
        .show_ui(&mut ui_right, |ui| {
            for q in [360, 540, 720, 1080] {
                ui.selectable_value(&mut app.preview_quality, q, format!("{q}p"));
            }
        })
        .response
        .on_hover_text("預覽畫質（不影響匯出）");
}

fn canvas(app: &mut App, ui: &mut egui::Ui) {
    let available = ui.available_size();
    let aspect = app.project.width as f32 / app.project.height as f32;
    let mut size = vec2(available.x, available.x / aspect);
    if size.y > available.y {
        size = vec2(available.y * aspect, available.y);
    }
    let (area, _) = ui.allocate_exact_size(available, Sense::hover());
    let rect = Rect::from_center_size(area.center(), size);
    ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
    if let Some(texture) = &app.preview.texture {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
    }
    ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, theme::BORDER), egui::StrokeKind::Outside);

    if app.project.clips().next().is_none() {
        // 空專案引導。
        let mut c = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("empty")
                .max_rect(Rect::from_center_size(rect.center(), vec2(rect.width(), 150.0)))
                .layout(Layout::top_down(Align::Center)),
        );
        icons::show(&mut c, Icon::Film, 44.0, theme::MUTED);
        c.label(egui::RichText::new("拖放影片、圖片或音樂到這裡").color(theme::MUTED));
        if c.add(theme::primary(icons::labeled(Icon::Plus, "匯入素材"))).clicked() {
            app.import_dialog();
        }
        return;
    }

    // 直接在畫面上拖曳移動選取的片段，滾輪縮放。
    let response = ui.interact(rect, ui.scope_id().with("canvas"), Sense::drag());
    let playhead = app.playhead;
    if let Some(id) = app.selected.primary().filter(|&id| app.editable(id)) {
        if let Some(clip) = app.project.clip_mut(id).filter(|c| c.content.is_visual() && c.contains(playhead)) {
            let local = playhead - clip.start;
            let d = response.drag_delta();
            if d != egui::Vec2::ZERO {
                let t = &mut clip.transform;
                let x = t.x.at(local) + (d.x / rect.width()) as f64;
                let y = t.y.at(local) + (d.y / rect.height()) as f64;
                t.x.edit(local, x);
                t.y.edit(local, y);
            }
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
                let wheel = ui.input(|i| i.smooth_scroll_delta().y);
                if wheel != 0.0 {
                    let s = clip.transform.scale.at(local) * (wheel as f64 * 0.002).exp();
                    clip.transform.scale.edit(local, s.clamp(0.01, 10.0));
                }
            }
        }
    }
    if let Some(e) = app.preview.errors.first() {
        ui.painter().text(
            rect.left_top() + vec2(10.0, 10.0),
            egui::Align2::LEFT_TOP,
            e.lines().next().unwrap_or_default(),
            egui::FontId::proportional(15.0),
            theme::DANGER,
        );
    }
}
