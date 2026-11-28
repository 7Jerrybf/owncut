//! 預覽畫面上的移動模式：輔助線、外框、吸附、拖曳與滾輪縮放。

use super::App;
use super::theme;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, pos2, vec2};
use owncut_core::Clip;

/// 吸附距離（螢幕像素）。
const SNAP: f32 = 7.0;

#[derive(Clone, Copy)]
pub struct MoveDrag {
    id: u64,
    /// 按下時的指標位置與片段位置；吸附以原始位移計算，才拉得開。
    press: Pos2,
    x: f64,
    y: f64,
}

/// 單一軸的吸附：回傳 (調整後位置, 對齊的畫布座標)。座標以畫布中心為 0、整個邊長為 1。
fn snap_axis(value: f64, size: Option<f64>, tolerance: f64) -> (f64, Option<f64>) {
    // (片段中心應在的位置, 對齊線位置)
    let mut targets = vec![(0.0, 0.0)];
    if let Some(s) = size {
        targets.push((s / 2.0 - 0.5, -0.5));
        targets.push((0.5 - s / 2.0, 0.5));
    }
    targets
        .into_iter()
        .filter(|(at, _)| (value - at).abs() <= tolerance)
        .min_by(|a, b| (value - a.0).abs().total_cmp(&(value - b.0).abs()))
        .map_or((value, None), |(at, line)| (at, Some(line)))
}

/// 片段在播放點的中心、尺寸（螢幕座標）與角度。
fn placement(clip: &Clip, local: f64, size: Option<(f64, f64)>, screen: Rect) -> (Pos2, egui::Vec2, f32) {
    let anim = clip.animations.evaluate(local, clip.duration);
    let t = &clip.transform;
    let center = screen.center()
        + vec2(
            (t.x.at(local) + anim.dx) as f32 * screen.width(),
            (t.y.at(local) + anim.dy) as f32 * screen.height(),
        );
    let scale = (t.scale.at(local) * anim.scale).max(0.0);
    let (w, h) = size.unwrap_or((0.0, 0.0));
    let extent = vec2((w * scale) as f32 * screen.width(), (h * scale) as f32 * screen.height());
    (center, extent, (t.rotation.at(local) + anim.rotation) as f32)
}

fn guides(painter: &egui::Painter, screen: Rect) {
    let faint = Stroke::new(1.0, Color32::from_white_alpha(50));
    // 三分線。
    for i in 1..3 {
        let f = i as f32 / 3.0;
        painter.vline(screen.left() + screen.width() * f, screen.y_range(), faint);
        painter.hline(screen.x_range(), screen.top() + screen.height() * f, faint);
    }
    // 中心線（虛線）。
    let center = Stroke::new(1.0, Color32::from_white_alpha(130));
    for line in [
        [pos2(screen.center().x, screen.top()), pos2(screen.center().x, screen.bottom())],
        [pos2(screen.left(), screen.center().y), pos2(screen.right(), screen.center().y)],
    ] {
        painter.extend(Shape::dashed_line(&line, center, 6.0, 5.0));
    }
    // 安全框。
    let safe = Rect::from_center_size(screen.center(), screen.size() * 0.9);
    painter.rect_stroke(safe, 0.0, faint, StrokeKind::Inside);
}

pub fn move_mode(app: &mut App, ui: &mut egui::Ui, screen: Rect) {
    let response = ui.interact(screen, ui.scope_id().with("canvas"), Sense::click_and_drag());
    let painter = ui.painter().with_clip_rect(screen.expand(6.0).intersect(ui.clip_rect()));
    guides(&painter, screen);

    let playhead = app.playhead;
    let target = app.selected.primary().filter(|&id| {
        app.editable(id) && app.project.clip(id).is_some_and(|c| c.content.is_visual() && c.contains(playhead))
    });
    let note = |text: &str| {
        let at = screen.center_bottom() - vec2(0.0, 10.0);
        let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(14.0), Color32::WHITE);
        let area = Align2::CENTER_BOTTOM.anchor_size(at, galley.size());
        painter.rect_filled(area.expand2(vec2(8.0, 3.0)), 5.0, Color32::from_black_alpha(190));
        painter.galley(area.min, galley, Color32::WHITE);
    };
    let Some(id) = target else {
        app.move_drag = None;
        note("在時間軸選取播放點上的畫面片段，即可拖曳移動");
        return;
    };
    let size = app.preview.bounds.get(&id).copied();
    let Some(clip) = app.project.clip_mut(id) else { return };
    let local = playhead - clip.start;

    if response.drag_started() {
        let press = ui.input(|i| i.pointer.press_origin());
        app.move_drag = press.map(|press| MoveDrag { id, press, x: clip.transform.x.at(local), y: clip.transform.y.at(local) });
    }
    if !response.dragged() {
        app.move_drag = None;
    }

    let mut lines = (None, None);
    if let (Some(drag), Some(pointer)) = (app.move_drag.filter(|d| d.id == id), response.interact_pointer_pos()) {
        let delta = pointer - drag.press;
        let mut x = drag.x + (delta.x / screen.width()) as f64;
        let mut y = drag.y + (delta.y / screen.height()) as f64;
        // 按住 Alt 暫停吸附。旋轉時外框邊緣不水平，只吸附中心。
        if !ui.input(|i| i.modifiers.alt) {
            let scale = clip.transform.scale.at(local);
            let straight = clip.transform.rotation.at(local).abs() < 0.01;
            let extent = size.filter(|_| straight).map(|(w, h)| (w * scale, h * scale));
            (x, lines.0) = snap_axis(x, extent.map(|e| e.0), (SNAP / screen.width()) as f64);
            (y, lines.1) = snap_axis(y, extent.map(|e| e.1), (SNAP / screen.height()) as f64);
        }
        // 數值沒變就不寫入，避免無謂的重繪。
        if x != clip.transform.x.at(local) {
            clip.transform.x.edit(local, x);
        }
        if y != clip.transform.y.at(local) {
            clip.transform.y.edit(local, y);
        }
    }
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
        let wheel = ui.input(|i| i.smooth_scroll_delta().y);
        if wheel != 0.0 {
            let s = clip.transform.scale.at(local) * (wheel as f64 * 0.002).exp();
            clip.transform.scale.edit(local, s.clamp(0.01, 10.0));
        }
    }

    // 目前吸附到的線。
    let active = Stroke::new(2.0, theme::WARNING);
    if let Some(x) = lines.0 {
        painter.vline(screen.center().x + x as f32 * screen.width(), screen.y_range(), active);
    }
    if let Some(y) = lines.1 {
        painter.hline(screen.x_range(), screen.center().y + y as f32 * screen.height(), active);
    }
    // 片段外框與中心點。
    let (center, extent, degrees) = placement(clip, local, size, screen);
    if extent.x > 0.0 {
        let rotation = egui::emath::Rot2::from_angle(degrees.to_radians());
        let corners: Vec<Pos2> = [vec2(-0.5, -0.5), vec2(0.5, -0.5), vec2(0.5, 0.5), vec2(-0.5, 0.5)]
            .into_iter()
            .map(|c| center + rotation * (c * extent))
            .collect();
        painter.add(Shape::closed_line(corners.clone(), Stroke::new(1.5, theme::ACCENT)));
        for c in corners {
            painter.circle(c, 4.0, Color32::WHITE, Stroke::new(1.5, theme::ACCENT));
        }
    }
    painter.circle(center, 4.0, theme::ACCENT, Stroke::new(1.5, Color32::WHITE));
    let t = &clip.transform;
    note(&format!(
        "X {:.3}　Y {:.3}　縮放 {:.0}%　（滾輪縮放，Alt 暫停吸附）",
        t.x.at(local),
        t.y.at(local),
        t.scale.at(local) * 100.0
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snaps_to_center_and_edges_only_when_close() {
        assert_eq!(snap_axis(0.004, Some(0.5), 0.01), (0.0, Some(0.0)));
        assert_eq!(snap_axis(-0.245, Some(0.5), 0.01), (-0.25, Some(-0.5)));
        assert_eq!(snap_axis(0.252, Some(0.5), 0.01), (0.25, Some(0.5)));
        assert_eq!(snap_axis(0.1, Some(0.5), 0.01), (0.1, None));
        assert_eq!(snap_axis(-0.245, None, 0.01), (-0.245, None));
    }
}
