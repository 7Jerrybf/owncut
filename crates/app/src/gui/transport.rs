//! 中央預覽區：畫面、進度列與播放控制。

use super::icons::{self, Icon};
use super::theme;
use super::timeline::format_time;
use super::App;
use eframe::egui::{self, Align, Color32, Layout, Rect, Sense, Stroke, pos2, vec2};

const BAR_H: f32 = 80.0;
pub const PLAY_SIZE: f32 = 40.0;
/// 播放鍵以外的控制按鈕寬度與間距。
const STEP_W: f32 = 32.0;
const STEP_GAP: f32 = 4.0;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    egui::Panel::bottom("transport")
        .exact_size(BAR_H)
        .resizable(false)
        .frame(theme::panel(theme::PANEL, 8))
        .show(ui, |ui| controls(app, ui));
    egui::CentralPanel::default().frame(theme::panel(theme::BG, 14)).show(ui, |ui| canvas(app, ui));
}

/// 可點擊拖曳的進度列。
fn scrubber(app: &mut App, ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
    let duration = app.project.duration();
    let response = ui.interact(rect, ui.scope_id().with("scrubber"), Sense::click_and_drag());
    let track = Rect::from_center_size(rect.center(), vec2((rect.width() - 16.0).max(1.0), 4.0));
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
    let radius = if response.hovered() || response.dragged() { 7.0 } else { 5.0 };
    painter.circle_filled(pos2(x, track.center().y), radius, theme::TEXT);
}

/// 圓形播放鍵。
fn play_button(ui: &mut egui::Ui, playing: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(PLAY_SIZE, PLAY_SIZE), Sense::click());
    let fill = if response.hovered() { Color32::WHITE } else { theme::TEXT };
    ui.painter().circle(rect.center(), PLAY_SIZE / 2.0, fill, Stroke::NONE);
    let icon = if playing { Icon::Pause } else { Icon::Play };
    // 三角形的視覺中心略偏左，往右補一點。
    let offset = if playing { 0.0 } else { 1.5 };
    icons::image(icon, 18.0)
        .tint(theme::BG)
        .paint_at(ui, Rect::from_center_size(rect.center() + vec2(offset, 0.0), vec2(18.0, 18.0)));
    response.on_hover_text("播放／暫停（空白鍵）")
}

fn controls(app: &mut App, ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing.y = 6.0;
    scrubber(app, ui);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), PLAY_SIZE), Sense::hover());
    // 中間：播放控制。寬度固定，確保置中。
    let center_w = PLAY_SIZE + STEP_W * 4.0 + STEP_GAP * 4.0;
    let center = Rect::from_center_size(row.center(), vec2(center_w, row.height()));
    let left = Rect::from_min_max(row.min, pos2(center.left() - 4.0, row.bottom()));
    let right = Rect::from_min_max(pos2(center.right() + 4.0, row.top()), row.max);
    let child = |ui: &mut egui::Ui, id: &str, rect: Rect, layout: Layout| {
        let mut c = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect).layout(layout));
        c.set_clip_rect(rect.intersect(ui.clip_rect()));
        c
    };

    // 左側：目前時間／總長度。
    let mut ui_left = child(ui, "time", left, Layout::left_to_right(Align::Center));
    let mut time = egui::text::LayoutJob::default();
    let font = egui::FontId::monospace(12.5);
    time.append(&format_time(app.playhead), 2.0, egui::TextFormat::simple(font.clone(), theme::ACCENT));
    let total = format!("/{}", format_time(app.project.duration()));
    // 空間不夠時只顯示目前時間，總長度改放提示裡。
    if ui_left.available_width() >= 140.0 {
        time.append(&total, 0.0, egui::TextFormat::simple(font, theme::MUTED));
    }
    ui_left.add(egui::Label::new(time).truncate()).on_hover_text(format!("總長度 {}", &total[1..]));

    let frame = 1.0 / app.project.fps;
    let mut ui_center = child(ui, "buttons", center, Layout::left_to_right(Align::Center));
    ui_center.spacing_mut().item_spacing.x = STEP_GAP;
    // 讓按鈕寬度等於最小寬度，總寬才會等於 `center_w`。
    ui_center.spacing_mut().button_padding = vec2(6.0, 6.0);
    let flat = |icon| icons::button(icon).frame_when_inactive(false).min_size(vec2(STEP_W, STEP_W));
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
    ui_right.spacing_mut().item_spacing.x = STEP_GAP;
    // 最小視窗寬度下右側空間有限，按鈕收窄一點。
    ui_right.spacing_mut().button_padding = vec2(6.0, 6.0);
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
    let tip = "移動模式：開啟後可在預覽畫面拖曳、滾輪縮放選取的片段";
    let small = |icon| icons::button(icon).min_size(vec2(STEP_W, STEP_W));
    if ui_right.add(small(Icon::Move).selected(app.move_mode)).on_hover_text(tip).clicked() {
        app.move_mode = !app.move_mode;
        app.move_drag = None;
    }
    if ui_right.add(small(Icon::Camera)).on_hover_text("把目前畫面存成圖片").clicked() {
        app.snapshot_dialog(ui_right.ctx());
    }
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
        if c.add(theme::primary(Icon::Plus, "匯入素材")).clicked() {
            app.import_dialog();
        }
        return;
    }

    // 預設不可移動，避免誤拖；開啟移動模式才處理拖曳與滾輪。
    if app.move_mode {
        super::canvas::move_mode(app, ui, rect);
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
