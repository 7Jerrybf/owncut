//! 預覽畫面上的移動模式：輔助線、外框、吸附、拖曳、滾輪縮放與拖曳邊角／邊緣自由縮放。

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
    /// 正在拖曳縮放把手時的起始狀態。
    resize: Option<Resize>,
}

/// 縮放把手的起始狀態。
#[derive(Clone, Copy)]
struct Resize {
    /// 把手方向：-1／0／1，(1, 1) 為右下角、(1, 0) 為右邊緣。
    handle: (f32, f32),
    center: Pos2,
    /// 起始外框尺寸（螢幕像素）。
    w: f32,
    h: f32,
    degrees: f32,
    /// 縮放為 1、未拉伸時的尺寸（螢幕像素）與動畫縮放。
    base: (f64, f64),
    anim_scale: f64,
    anim_offset: (f64, f64),
}

/// 八個把手：四角與四邊中點。
const HANDLES: [(f32, f32); 8] =
    [(-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (-1.0, 1.0), (-1.0, 0.0)];
/// 把手可點擊範圍（螢幕像素）。
const GRAB: f32 = 9.0;

fn handle_pos(center: Pos2, extent: egui::Vec2, degrees: f32, handle: (f32, f32)) -> Pos2 {
    let rotation = egui::emath::Rot2::from_angle(degrees.to_radians());
    center + rotation * (vec2(handle.0, handle.1) * 0.5 * extent)
}

fn resize_cursor(handle: (f32, f32)) -> egui::CursorIcon {
    match handle {
        (0.0, _) => egui::CursorIcon::ResizeVertical,
        (_, 0.0) => egui::CursorIcon::ResizeHorizontal,
        (x, y) if x * y > 0.0 => egui::CursorIcon::ResizeNwSe,
        _ => egui::CursorIcon::ResizeNeSw,
    }
}

/// 依指標位置算出新的 (x, y, scale, stretch)。對側的邊角／邊緣保持不動；
/// `uniform` 為真時（角落把手）維持原本長寬比。
fn resize_to(r: &Resize, pointer: Pos2, screen: Rect, uniform: bool) -> (f64, f64, f64, f64) {
    const MIN: f32 = 6.0;
    let rotation = egui::emath::Rot2::from_angle(r.degrees.to_radians());
    // 指標換算到外框自己的座標軸（原點在起始中心）。
    let p = rotation.inverse() * (pointer - r.center);
    let (hx, hy) = r.handle;
    let axis = |h: f32, size: f32, p: f32| -> (f32, f32) {
        if h == 0.0 {
            return (size, 0.0);
        }
        let anchor = -h * size / 2.0;
        let len = ((p - anchor) * h).max(MIN);
        (len, anchor + h * len / 2.0)
    };
    let (mut w, mut cx) = axis(hx, r.w, p.x);
    let (mut h, mut cy) = axis(hy, r.h, p.y);
    if uniform && r.w > 0.0 && r.h > 0.0 {
        let f = (w / r.w).max(h / r.h);
        (w, h) = (r.w * f, r.h * f);
        cx = -hx * r.w / 2.0 + hx * w / 2.0;
        cy = -hy * r.h / 2.0 + hy * h / 2.0;
    }
    let center = r.center + rotation * vec2(cx, cy);
    let scale = (w as f64 / (r.base.0 * r.anim_scale)).clamp(0.01, 10.0);
    let stretch = (h as f64 / (r.base.1 * r.anim_scale * scale)).clamp(0.05, 20.0);
    let x = ((center.x - screen.center().x) / screen.width()) as f64 - r.anim_offset.0;
    let y = ((center.y - screen.center().y) / screen.height()) as f64 - r.anim_offset.1;
    (x, y, scale, stretch)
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
    let stretch = t.stretch.at(local).max(0.0);
    let (w, h) = size.unwrap_or((0.0, 0.0));
    let extent = vec2((w * scale) as f32 * screen.width(), (h * scale * stretch) as f32 * screen.height());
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

    let (center, extent, degrees) = placement(clip, local, size, screen);
    let grab = |at: Pos2| {
        (extent.x > 0.0)
            .then(|| HANDLES.into_iter().find(|&h| handle_pos(center, extent, degrees, h).distance(at) <= GRAB))
            .flatten()
    };
    if response.drag_started() {
        let press = ui.input(|i| i.pointer.press_origin());
        app.move_drag = press.map(|press| {
            let resize = grab(press).zip(size).map(|(handle, (bw, bh))| Resize {
                handle,
                center,
                w: extent.x,
                h: extent.y,
                degrees,
                base: (bw * screen.width() as f64, bh * screen.height() as f64),
                anim_scale: clip.animations.evaluate(local, clip.duration).scale.max(1e-3),
                anim_offset: {
                    let a = clip.animations.evaluate(local, clip.duration);
                    (a.dx, a.dy)
                },
            });
            MoveDrag { id, press, x: clip.transform.x.at(local), y: clip.transform.y.at(local), resize }
        });
    }
    if !response.dragged() {
        app.move_drag = None;
    }

    let mut lines = (None, None);
    if let (Some(drag), Some(pointer)) = (app.move_drag.filter(|d| d.id == id), response.interact_pointer_pos()) {
        if let Some(r) = drag.resize {
            let uniform = r.handle.0 != 0.0 && r.handle.1 != 0.0 && ui.input(|i| i.modifiers.shift);
            let (x, y, scale, stretch) = resize_to(&r, pointer, screen, uniform);
            clip.transform.x.edit(local, x);
            clip.transform.y.edit(local, y);
            clip.transform.scale.edit(local, scale);
            clip.transform.stretch.edit(local, stretch);
        } else {
        let delta = pointer - drag.press;
        let mut x = drag.x + (delta.x / screen.width()) as f64;
        let mut y = drag.y + (delta.y / screen.height()) as f64;
        // 按住 Alt 暫停吸附。旋轉時外框邊緣不水平，只吸附中心。
        if !ui.input(|i| i.modifiers.alt) {
            let scale = clip.transform.scale.at(local);
            let straight = clip.transform.rotation.at(local).abs() < 0.01;
            let extent = size.filter(|_| straight).map(|(w, h)| (w * scale, h * scale * clip.transform.stretch.at(local)));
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
    }
    if response.hovered() || response.dragged() {
        let active = app.move_drag.and_then(|d| d.resize).map(|r| r.handle);
        let hovered = response.hover_pos().and_then(grab);
        ui.ctx().set_cursor_icon(active.or(hovered).map_or(egui::CursorIcon::Move, resize_cursor));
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
        // 邊緣中點的把手（方形）。
        for h in HANDLES.into_iter().filter(|h| h.0 == 0.0 || h.1 == 0.0) {
            let at = handle_pos(center, extent, degrees, h);
            let square = Rect::from_center_size(at, vec2(8.0, 8.0));
            painter.rect(square, 1.5, Color32::WHITE, Stroke::new(1.5, theme::ACCENT), StrokeKind::Inside);
        }
    }
    painter.circle(center, 4.0, theme::ACCENT, Stroke::new(1.5, Color32::WHITE));
    let t = &clip.transform;
    note(&format!(
        "X {:.3}　Y {:.3}　縮放 {:.0}%　寬高比 {:.0}%　（滾輪縮放；拖曳邊角／邊緣自由縮放，角落 Shift 等比例；Alt 暫停吸附）",
        t.x.at(local),
        t.y.at(local),
        t.scale.at(local) * 100.0,
        t.stretch.at(local) * 100.0
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_a_corner_keeps_the_opposite_corner_fixed() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 500.0));
        let r = Resize {
            handle: (1.0, 1.0),
            center: screen.center(),
            w: 400.0,
            h: 200.0,
            degrees: 0.0,
            base: (400.0, 200.0),
            anim_scale: 1.0,
            anim_offset: (0.0, 0.0),
        };
        // 右下角從 (700, 350) 拖到 (900, 350)：寬變 600、高不變，左上角 (300, 150) 不動。
        let (x, y, scale, stretch) = resize_to(&r, pos2(900.0, 350.0), screen, false);
        assert!((scale - 1.5).abs() < 1e-6);
        assert!((stretch - 1.0 / 1.5).abs() < 1e-6);
        assert!((x - 0.1).abs() < 1e-6 && y.abs() < 1e-6);
    }

    #[test]
    fn snaps_to_center_and_edges_only_when_close() {
        assert_eq!(snap_axis(0.004, Some(0.5), 0.01), (0.0, Some(0.0)));
        assert_eq!(snap_axis(-0.245, Some(0.5), 0.01), (-0.25, Some(-0.5)));
        assert_eq!(snap_axis(0.252, Some(0.5), 0.01), (0.25, Some(0.5)));
        assert_eq!(snap_axis(0.1, Some(0.5), 0.01), (0.1, None));
        assert_eq!(snap_axis(-0.245, None, 0.01), (-0.245, None));
    }
}
