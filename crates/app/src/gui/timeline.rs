//! 多軌時間軸：素材縮圖、波形、拖曳與裁切。

use super::icons::{self, Icon};
use super::theme;
use super::thumbs::{PEAKS_PER_SECOND, Thumbs};
use super::App;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use owncut_core::anim::{LoopAnim, Transition};
use owncut_core::effects::Effect;
use owncut_core::project::MAX_TRACK_VOLUME;
use owncut_core::transition::{ClipTransition, SpanDrag, TransitionKind};
use owncut_core::{Clip, Content, Project, Track, TrackKind};

pub const HEADER_W: f32 = 176.0;
pub const VIDEO_ROW_H: f32 = 64.0;
pub const AUDIO_ROW_H: f32 = 60.0;
pub const ROW_GAP: f32 = 4.0;
const RULER_H: f32 = 28.0;
/// 片段上方名稱列高度。
const LABEL_H: f32 = 20.0;
const EDGE: f32 = 9.0;
/// 吸附距離（像素）。
const SNAP: f32 = 8.0;
const THUMB_H: u32 = 90;

#[derive(Clone, Copy, PartialEq)]
pub enum DragMode {
    Move,
    TrimStart,
    TrimEnd,
    /// 拖曳轉場的起點、終點或整段。
    TransitionStart,
    TransitionEnd,
    TransitionMove,
}

impl DragMode {
    fn is_transition(self) -> bool {
        matches!(self, DragMode::TransitionStart | DragMode::TransitionEnd | DragMode::TransitionMove)
    }
}

#[derive(Clone, Copy)]
pub struct Drag {
    pub id: u64,
    pub mode: DragMode,
    /// 拖曳起點與片段開頭（或被拖曳的轉場邊緣）的時間差。
    pub grab: f64,
}

pub struct View {
    pub pixels_per_second: f32,
    pub scroll: f64,
    pub snap: bool,
    pub drag: Option<Drag>,
    /// 在片段上按右鍵時的時間，供「在此處分割」使用。
    pub menu_time: f64,
}

impl Default for View {
    fn default() -> Self {
        Self { pixels_per_second: 60.0, scroll: 0.0, snap: true, drag: None, menu_time: 0.0 }
    }
}

pub fn clip_icon(content: &Content, subtitle: bool) -> Icon {
    match content {
        _ if subtitle => Icon::Captions,
        Content::Video { .. } => Icon::Film,
        Content::Image { .. } => Icon::Image,
        Content::Audio { .. } => Icon::Music,
        Content::Text(_) => Icon::Type,
        Content::Solid { .. } => Icon::Square,
    }
}

fn clip_color(content: &Content, subtitle: bool) -> Color32 {
    match content {
        _ if subtitle => Color32::from_rgb(150, 108, 24),
        Content::Video { .. } => Color32::from_rgb(42, 92, 160),
        Content::Image { .. } => Color32::from_rgb(34, 124, 116),
        Content::Audio { .. } => Color32::from_rgb(40, 104, 74),
        Content::Text(_) => Color32::from_rgb(140, 66, 140),
        Content::Solid { .. } => Color32::from_rgb(92, 96, 112),
    }
}

/// 找最近的吸附點。
fn snap_time(project: &Project, t: f64, ignore: &[u64], playhead: f64, tolerance: f64) -> Option<f64> {
    project
        .clips()
        .filter(|c| !ignore.contains(&c.id))
        .flat_map(|c| [c.start, c.end()])
        .chain([0.0, playhead])
        .map(|p| (p, (p - t).abs()))
        .filter(|(_, d)| *d <= tolerance)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(p, _)| p)
}

fn tick_step(pps: f32) -> f64 {
    [0.1, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 120.0, 300.0, 600.0]
        .into_iter()
        .find(|s| *s as f32 * pps >= 90.0)
        .unwrap_or(1800.0)
}

pub fn format_time(t: f64) -> String {
    let t = t.max(0.0);
    format!("{:02}:{:05.2}", (t / 60.0) as u64, t % 60.0)
}

/// 縮圖取樣時間的間距：取 2 的次方，縮放時間軸時可沿用已解碼的圖。
fn thumbnail_step(seconds_per_tile: f64) -> f64 {
    2f64.powi(seconds_per_tile.max(0.05).log2().floor() as i32)
}

/// 在片段內容區鋪滿素材縮圖。
fn draw_thumbnails(painter: &egui::Painter, thumbs: &mut Thumbs, clip: &Clip, area: Rect, left: f32, pps: f32) {
    let (path, sw, sh, duration) = match &clip.content {
        Content::Video { path, width, height, source_duration, .. } => (path, *width, *height, Some(*source_duration)),
        Content::Image { path, width, height } => (path, *width, *height, None),
        _ => return,
    };
    let aspect = (sw.max(1) as f32 / sh.max(1) as f32).clamp(0.4, 2.8);
    let thumb_w = ((THUMB_H as f32 * aspect / 2.0).round() as u32 * 2).max(2);
    let tile_w = area.height() * thumb_w as f32 / THUMB_H as f32;
    let visible = area.intersect(painter.clip_rect());
    if !visible.is_positive() || tile_w < 1.0 {
        return;
    }
    let painter = painter.with_clip_rect(visible);
    let step = thumbnail_step((tile_w / pps) as f64 * clip.speed);
    let first = ((visible.left() - left) / tile_w).floor().max(0.0) as usize;
    let last = ((visible.right() - left) / tile_w).ceil().max(0.0) as usize;
    for i in first..last {
        let x = left + i as f32 * tile_w;
        let time = match duration {
            Some(d) => {
                // 取格子中央對應的素材時間。
                let center = clip.source_in + ((i as f32 + 0.5) * tile_w / pps) as f64 * clip.speed;
                ((center / step).floor() * step).clamp(0.0, (d - 0.1).max(0.0))
            }
            None => 0.0,
        };
        if let Some(texture) = thumbs.get(path, time, thumb_w, THUMB_H) {
            let tile = Rect::from_min_size(pos2(x, area.top()), vec2(tile_w, area.height()));
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(texture, tile, uv, Color32::WHITE);
        }
    }
}

fn draw_waveform(
    painter: &egui::Painter,
    thumbs: &mut Thumbs,
    clip: &Clip,
    area: Rect,
    left: f32,
    pps: f32,
    color: Color32,
    level: f32,
) {
    let Some(path) = clip.content.path() else { return };
    let visible = area.intersect(painter.clip_rect());
    if !visible.is_positive() {
        return;
    }
    let Some(peaks) = thumbs.waveform(path, clip.speed) else { return };
    let volume = clip.volume.value.clamp(0.0, 4.0) as f32 * level;
    // 波形資料已套用變速。
    let origin = clip.source_in / clip.speed;
    let index = |x: f32| ((origin + ((x - left) / pps) as f64) * PEAKS_PER_SECOND as f64).max(0.0) as usize;
    let mut x = visible.left().floor();
    while x < visible.right() {
        let (a, b) = (index(x), index(x + 2.0));
        let peak = peaks.get(a..b.max(a + 1).min(peaks.len())).into_iter().flatten().copied().fold(0.0, f32::max);
        let h = (peak * volume).min(1.0) * area.height() * 0.92;
        if h >= 0.5 {
            let bar = Rect::from_min_max(pos2(x, area.bottom() - h), pos2(x + 1.4, area.bottom()));
            painter.with_clip_rect(visible).rect_filled(bar, 0.0, color);
        }
        x += 2.0;
    }
}

fn draw_clip(painter: &egui::Painter, thumbs: &mut Thumbs, clip: &Clip, rect: Rect, lane: Rect, pps: f32, selected: bool, dimmed: bool, level: f32) {
    let color = clip_color(&clip.content, clip.is_subtitle);
    painter.rect_filled(rect, 6.0, color);
    let body = Rect::from_min_max(pos2(rect.left(), rect.top() + LABEL_H), rect.max).shrink2(vec2(1.5, 0.0));
    let body = body.translate(vec2(0.0, -1.5));
    match &clip.content {
        Content::Video { has_audio, .. } => {
            draw_thumbnails(painter, thumbs, clip, body, rect.left(), pps);
            if *has_audio && !clip.muted {
                let strip = Rect::from_min_max(pos2(body.left(), body.bottom() - 16.0), body.max);
                painter.rect_filled(strip.intersect(painter.clip_rect()), 0.0, Color32::from_black_alpha(140));
                draw_waveform(painter, thumbs, clip, strip, rect.left(), pps, Color32::from_rgb(150, 205, 255), level);
            }
        }
        Content::Image { .. } => draw_thumbnails(painter, thumbs, clip, body, rect.left(), pps),
        Content::Audio { .. } => {
            draw_waveform(painter, thumbs, clip, body, rect.left(), pps, Color32::from_rgb(160, 240, 190), level);
        }
        Content::Text(t) => {
            let line = t.text.replace('\n', " ");
            painter.with_clip_rect(body.intersect(painter.clip_rect())).text(
                pos2(body.left().max(lane.left()) + 8.0, body.center().y),
                Align2::LEFT_CENTER,
                line,
                FontId::proportional(17.0),
                Color32::from_white_alpha(215),
            );
        }
        Content::Solid { color } => {
            let [r, g, b, a] = *color;
            painter.rect_filled(body.shrink(4.0), 4.0, Color32::from_rgba_unmultiplied(r, g, b, a));
        }
    }

    // 名稱列：片段左緣捲出畫面時文字仍貼齊可見範圍。
    let visible = rect.intersect(lane);
    let label = painter.with_clip_rect(visible.intersect(painter.clip_rect()));
    let icon_rect = Rect::from_min_size(pos2(visible.left() + 6.0, rect.top() + 3.0), vec2(14.0, 14.0));
    let ui_icon = icons::image(clip_icon(&clip.content, clip.is_subtitle), 14.0).tint(Color32::WHITE);
    if icon_rect.right() < visible.right() {
        // 使用同一個裁切範圍繪製圖示。
        if let Ok(egui::load::TexturePoll::Ready { texture }) = ui_icon.load_for_size(label.ctx(), icon_rect.size()) {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            label.image(texture.id, icon_rect, uv, Color32::WHITE);
        }
    }
    label.text(
        pos2(icon_rect.right() + 5.0, rect.top() + LABEL_H / 2.0 + 0.5),
        Align2::LEFT_CENTER,
        // 文字片段的內容已顯示在下方，名稱列只標類型。
        match &clip.content {
            Content::Text(_) if clip.is_subtitle => "字幕",
            Content::Text(_) => "文字",
            _ => &clip.name,
        },
        FontId::proportional(13.5),
        Color32::WHITE,
    );

    // 入場／出場動畫範圍。
    let x_of = |t: f64| rect.left() + ((t - clip.start) * pps as f64) as f32;
    for (active, from, to) in [
        (clip.animations.enter != Default::default(), clip.start, clip.start + clip.animations.enter_duration),
        (clip.animations.exit != Default::default(), clip.end() - clip.animations.exit_duration, clip.end()),
    ] {
        if active {
            let bar = Rect::from_min_max(
                pos2(x_of(from.max(clip.start)), rect.bottom() - 4.0),
                pos2(x_of(to.min(clip.end())), rect.bottom() - 1.0),
            );
            painter.rect_filled(bar, 1.0, theme::WARNING);
        }
    }

    if dimmed {
        painter.rect_filled(rect, 6.0, Color32::from_black_alpha(150));
    }
    let stroke = if selected { Stroke::new(2.5, Color32::WHITE) } else { Stroke::new(1.0, Color32::from_black_alpha(160)) };
    painter.rect_stroke(rect, 6.0, stroke, StrokeKind::Inside);
    if selected {
        // 左右裁切把手。
        for x in [rect.left() + 2.0, rect.right() - 7.0] {
            let handle = Rect::from_min_size(pos2(x, rect.center().y - 12.0), vec2(5.0, 24.0));
            painter.rect_filled(handle, 2.0, Color32::WHITE);
        }
        let t = &clip.transform;
        let animated = [&t.x, &t.y, &t.scale, &t.rotation, &t.opacity, &clip.volume]
            .into_iter()
            .chain(clip.effects.iter().map(|e| &e.amount));
        for k in animated.flat_map(|a| a.keys.iter()) {
            let c = pos2(x_of(clip.start + k.t), rect.top() + LABEL_H + 7.0);
            painter.add(egui::Shape::convex_polygon(
                vec![c + vec2(0.0, -5.5), c + vec2(5.5, 0.0), c + vec2(0.0, 5.5), c + vec2(-5.5, 0.0)],
                theme::WARNING,
                Stroke::new(1.0, Color32::BLACK),
            ));
        }
    }
}

fn toolbar(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        let playing = app.player.is_some();
        if ui.add(icons::button(if playing { Icon::Pause } else { Icon::Play })).on_hover_text("播放／暫停（空白鍵）").clicked() {
            app.toggle_play();
        }
        ui.separator();
        let selected = !app.selected.is_empty();
        if ui.add_enabled(selected, icons::labeled(Icon::Scissors, "分割")).on_hover_text("在播放點分割（S）").clicked() {
            app.split_selected();
        }
        if ui.add_enabled(selected, icons::labeled(Icon::Trash, "刪除")).on_hover_text("Delete").clicked() {
            app.delete_selected(false);
        }
        if ui.add_enabled(selected, icons::button(Icon::Ripple)).on_hover_text("波紋刪除：後方片段遞補（Shift+Delete）").clicked() {
            app.delete_selected(true);
        }
        if ui.add_enabled(selected, icons::button(Icon::Copy)).on_hover_text("再製片段（Ctrl+D）").clicked() {
            app.duplicate_selected();
        }
        ui.separator();
        if ui.add(icons::button(Icon::Magnet).selected(app.view.snap)).on_hover_text("吸附開關").clicked() {
            app.view.snap = !app.view.snap;
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(icons::labeled(Icon::Music, "＋音訊軌")).clicked() {
                let n = app.project.tracks.len() + 1;
                app.project.add_track(TrackKind::Audio, format!("音訊 {n}"));
            }
            if ui.add(icons::labeled(Icon::Film, "＋影片軌")).clicked() {
                let n = app.project.tracks.len() + 1;
                app.project.add_track(TrackKind::Video, format!("疊加 {n}"));
            }
            ui.separator();
            if ui.add(icons::button(Icon::Fit)).on_hover_text("顯示全部內容").clicked() {
                let width = (ui.ctx().content_rect().width() - HEADER_W - 60.0).max(100.0);
                app.view.pixels_per_second = (width as f64 / app.project.duration().max(1.0)).clamp(4.0, 600.0) as f32;
                app.view.scroll = 0.0;
            }
            if ui.add(icons::button(Icon::ZoomIn)).on_hover_text("放大（Ctrl+滾輪）").clicked() {
                app.view.pixels_per_second = (app.view.pixels_per_second * 1.4).min(600.0);
            }
            ui.add(egui::Slider::new(&mut app.view.pixels_per_second, 4.0..=600.0).logarithmic(true).show_value(false));
            if ui.add(icons::button(Icon::ZoomOut)).on_hover_text("縮小").clicked() {
                app.view.pixels_per_second = (app.view.pixels_per_second / 1.4).max(4.0);
            }
        });
    });
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    toolbar(app, ui);
    let pps = app.view.pixels_per_second;

    // 尺標
    ui.spacing_mut().item_spacing.y = ROW_GAP;
    let (ruler, ruler_response) = ui.allocate_exact_size(vec2(ui.available_width(), RULER_H), Sense::click_and_drag());
    let origin_x = ruler.left() + HEADER_W;
    let lane_width = (ruler.right() - origin_x).max(1.0);
    let scroll = app.view.scroll;
    let x_of = move |t: f64| origin_x + ((t - scroll) * pps as f64) as f32;
    let t_of = move |x: f32| scroll + ((x - origin_x) / pps) as f64;

    if let Some(p) = ruler_response.interact_pointer_pos() {
        if ruler_response.clicked() || ruler_response.dragged() {
            app.seek(t_of(p.x.max(origin_x)));
        }
    }
    let painter = ui.painter().with_clip_rect(Rect::from_min_max(pos2(origin_x - 8.0, ruler.top()), ruler.max));
    painter.rect_filled(ruler, 4.0, theme::BG);
    let step = tick_step(pps);
    let mut tick = (scroll / step).floor() * step;
    while x_of(tick) < ruler.right() {
        let x = x_of(tick);
        if x >= origin_x - 0.5 {
            painter.line_segment([pos2(x, ruler.bottom() - 9.0), pos2(x, ruler.bottom())], Stroke::new(1.0, theme::MUTED));
            painter.text(pos2(x + 4.0, ruler.top() + 4.0), Align2::LEFT_TOP, format_time(tick), FontId::monospace(12.5), theme::MUTED);
        }
        // 次刻度。
        for i in 1..5 {
            let x = x_of(tick + step * i as f64 / 5.0);
            if x >= origin_x {
                painter.line_segment([pos2(x, ruler.bottom() - 4.0), pos2(x, ruler.bottom())], Stroke::new(1.0, theme::BORDER));
            }
        }
        tick += step;
    }

    let output = egui::ScrollArea::vertical().id_salt("tracks").auto_shrink([false, false]).show(ui, |ui| {
        tracks(app, ui, origin_x, &x_of, &t_of);
    });

    // 滾輪：Ctrl 縮放、Shift 或水平滾動平移。
    let area = Rect::from_min_max(ruler.min, pos2(ruler.right(), output.inner_rect.bottom()));
    if ui.rect_contains_pointer(area) {
        let (zoom, delta, pointer) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta(), i.pointer.hover_pos()));
        if zoom != 1.0 {
            let anchor_x = pointer.map_or(origin_x, |p| p.x.max(origin_x));
            let anchor_t = t_of(anchor_x);
            app.view.pixels_per_second = (pps * zoom).clamp(4.0, 600.0);
            app.view.scroll = (anchor_t - ((anchor_x - origin_x) / app.view.pixels_per_second) as f64).max(0.0);
        } else if delta.x != 0.0 {
            app.view.scroll = (app.view.scroll - (delta.x / pps) as f64).max(0.0);
        }
    }
    // 播放時自動翻頁。
    if app.player.is_some() {
        let x = x_of(app.playhead);
        if x > origin_x + lane_width * 0.95 || x < origin_x {
            app.view.scroll = (app.playhead - (lane_width * 0.1 / pps) as f64).max(0.0);
        }
    }

    let x = x_of(app.playhead);
    if x >= origin_x - 0.5 {
        let painter = ui.painter();
        painter.line_segment(
            [pos2(x, ruler.top() + 8.0), pos2(x, output.inner_rect.bottom())],
            Stroke::new(2.0, theme::PLAYHEAD),
        );
        painter.add(egui::Shape::convex_polygon(
            vec![pos2(x - 7.0, ruler.top()), pos2(x + 7.0, ruler.top()), pos2(x, ruler.top() + 11.0)],
            theme::PLAYHEAD,
            Stroke::NONE,
        ));
    }
}

/// Shift 範圍：兩個片段所圍的軌道與時間內的所有片段。
fn clips_between(project: &Project, a: u64, b: u64) -> Vec<u64> {
    let (Some((ta, ia)), Some((tb, ib))) = (project.find(a), project.find(b)) else { return vec![b] };
    let (ca, cb) = (&project.tracks[ta].clips[ia], &project.tracks[tb].clips[ib]);
    let (from, to) = (ca.start.min(cb.start), ca.end().max(cb.end()));
    project.tracks[ta.min(tb)..=ta.max(tb)]
        .iter()
        .flat_map(|t| t.clips.iter())
        .filter(|c| c.start < to - 1e-6 && c.end() > from + 1e-6)
        .map(|c| c.id)
        .collect()
}

/// 整組拖曳：抓住的片段移到 `start`，其他片段保持相對位置。
/// 換軌只套用在與抓住片段同類的軌道，影像與聲音可以一起平移。
fn move_selection(project: &mut Project, ids: &[u64], grabbed: u64, target: Option<usize>, start: f64) {
    let Some((from, _)) = project.find(grabbed) else { return };
    let kind = project.tracks[from].kind;
    let origin = project.clip(grabbed).map_or(0.0, |c| c.start);
    let members: Vec<(u64, usize, f64)> =
        ids.iter().filter_map(|&id| project.find(id).map(|(t, c)| (id, t, project.tracks[t].clips[c].start))).collect();
    let earliest = members.iter().map(|m| m.2).fold(f64::MAX, f64::min);
    // 最前面的片段不能超出時間軸開頭。
    let delta = (start - origin).max(-earliest);
    let shift = target.map_or(0, |t| t as isize - from as isize);
    let plan = |shift: isize, project: &Project| -> Vec<(u64, usize, f64)> {
        members
            .iter()
            .map(|&(id, t, s)| {
                let dest = if project.tracks[t].kind == kind { t.checked_add_signed(shift).unwrap_or(usize::MAX) } else { t };
                (id, dest, (s + delta).max(0.0))
            })
            .collect()
    };
    let moves = plan(shift, project);
    // 目標軌道放不下時，仍可在原軌道左右移動。
    if !project.move_clips(&moves) && shift != 0 {
        let moves = plan(0, project);
        project.move_clips(&moves);
    }
}

/// 轉場拖到片段上時要放在哪個交界：左半部是本段開頭，右半部是下一段開頭。
/// 回傳 (套用的片段, 交界時間)。
fn junction_for(track: &Track, clip: &Clip, right_half: bool) -> Option<(u64, f64)> {
    let own = track.previous_adjacent(clip).map(|_| (clip.id, clip.start));
    let next = track
        .clips
        .iter()
        .find(|c| track.previous_adjacent(c).is_some_and(|p| p.id == clip.id))
        .map(|c| (c.id, c.start));
    if right_half { next.or(own) } else { own.or(next) }
}

/// 轉場列的高度與抓取邊緣的寬度。
const SPAN_H: f32 = 14.0;
const SPAN_EDGE: f32 = 9.0;
/// 轉場列太窄時仍保留的可抓取寬度。
const SPAN_MIN_W: f32 = 34.0;

/// 時間軸上對轉場的操作。
#[derive(Default)]
struct TransitionInput {
    clicked: Option<u64>,
    removed: Option<u64>,
    started: Option<(u64, DragMode, f64)>,
}

/// 交界上的轉場：下緣的長條可拖曳調整時間，中央圖示用來點選。
fn transition_markers(
    ui: &mut egui::Ui,
    track: &Track,
    lane: Rect,
    x_of: &dyn Fn(f64) -> f32,
    t_of: &dyn Fn(f32) -> f64,
    dragging: Option<Drag>,
    input: &mut TransitionInput,
) {
    let painter = ui.painter().with_clip_rect(lane.intersect(ui.clip_rect()));
    for clip in &track.clips {
        let (Some(t), Some((from, to))) = (clip.transition, track.transition_span(clip)) else { continue };
        let span = Rect::from_min_max(
            pos2(x_of(from), lane.bottom() - SPAN_H - 3.0),
            pos2(x_of(to), lane.bottom() - 3.0),
        );
        let grab = Rect::from_center_size(span.center(), vec2((span.width() + SPAN_EDGE).max(SPAN_MIN_W), SPAN_H + 4.0));
        let mark = Rect::from_center_size(pos2(x_of(clip.start), lane.center().y - 2.0), vec2(22.0, 22.0));
        let mode_at = |p: Pos2| {
            if p.x < grab.left() + SPAN_EDGE {
                DragMode::TransitionStart
            } else if p.x > grab.right() - SPAN_EDGE {
                DragMode::TransitionEnd
            } else {
                DragMode::TransitionMove
            }
        };
        let sense = if track.locked { Sense::click() } else { Sense::click_and_drag() };
        let id = ui.scope_id().with(("transition", clip.id));
        let visible = grab.intersect(lane);
        let bar = visible.is_positive().then(|| ui.interact(visible, id.with("span"), sense));
        // 圖示後註冊，重疊時優先。
        let icon = lane.contains(mark.center()).then(|| ui.interact(mark, id, sense));

        let active = dragging.filter(|d| d.id == clip.id && d.mode.is_transition());
        let hovered = bar.as_ref().is_some_and(egui::Response::hovered) || active.is_some();
        let fill = if hovered { theme::ACCENT.gamma_multiply(0.85) } else { Color32::from_white_alpha(120) };
        painter.rect_filled(span, 3.0, fill);
        if !track.locked {
            // 兩端的把手。
            for x in [span.left(), span.right()] {
                let handle = Rect::from_center_size(pos2(x, span.center().y), vec2(4.0, SPAN_H + 2.0));
                painter.rect_filled(handle, 2.0, Color32::WHITE);
            }
        }

        let tip = format!(
            "{}　{:.1} 秒\n拖曳兩端調整長度，拖曳中間改變位置\n點擊編輯、右鍵移除",
            t.kind.label(),
            to - from
        );
        if let Some(response) = &bar {
            if let Some(p) = response.hover_pos().filter(|_| !track.locked) {
                ui.ctx().set_cursor_icon(if mode_at(p) == DragMode::TransitionMove {
                    egui::CursorIcon::Grab
                } else {
                    egui::CursorIcon::ResizeHorizontal
                });
            }
        }
        if let Some(response) = &icon {
            let fill = if response.hovered() { theme::ACCENT } else { Color32::from_black_alpha(215) };
            painter.rect_filled(mark, 5.0, fill);
            painter.rect_stroke(mark, 5.0, Stroke::new(1.0, Color32::WHITE), StrokeKind::Inside);
            icons::image(Icon::Transition, 15.0).tint(Color32::WHITE).paint_at(ui, mark.shrink(3.5));
        }
        for (response, on_icon) in [(bar, false), (icon, true)] {
            let Some(response) = response else { continue };
            if response.clicked() {
                input.clicked = Some(clip.id);
            }
            if response.drag_started_by(egui::PointerButton::Primary) {
                let press = ui.input(|i| i.pointer.press_origin()).unwrap_or(span.center());
                let mode = if on_icon { DragMode::TransitionMove } else { mode_at(press) };
                let anchor = if mode == DragMode::TransitionEnd { to } else { from };
                input.started = Some((clip.id, mode, t_of(press.x) - anchor));
            }
            // 拖曳中改顯示即時秒數，不用提示框遮住。
            let response = if active.is_none() { response.on_hover_text(&tip) } else { response };
            response.context_menu(|ui| {
                if ui.add_enabled(!track.locked, icons::labeled(Icon::Trash, "移除轉場")).clicked() {
                    input.removed = Some(clip.id);
                    ui.close();
                }
            });
        }
        if active.is_some() {
            let text = format!("{:.2} 秒（前 {:.2}／後 {:.2}）", to - from, clip.start - from, to - clip.start);
            let galley = painter.layout_no_wrap(text, egui::FontId::proportional(12.0), Color32::WHITE);
            let size = galley.size() + vec2(10.0, 4.0);
            // 靠近軌道邊緣時往內收，避免被裁掉。
            let x = (span.center().x - size.x / 2.0).min(lane.right() - size.x).max(lane.left());
            let label = Rect::from_min_size(pos2(x, lane.top() + 3.0), size);
            painter.rect_filled(label, 4.0, Color32::from_black_alpha(225));
            painter.galley(label.min + vec2(5.0, 2.0), galley, Color32::WHITE);
        }
    }
}

/// 片段右鍵選單的操作，套用到目前選取的所有片段。
#[derive(Clone, Copy)]
enum ClipAction {
    SplitHere,
    SplitAtPlayhead,
    Cut,
    Copy,
    Paste,
    Duplicate,
    Delete,
    RippleDelete,
    Transition(Option<TransitionKind>),
    Enter(Transition),
    Exit(Transition),
    Loop(LoopAnim),
    Mute(bool),
}

/// 片段右鍵選單的內容。
fn clip_menu(ui: &mut egui::Ui, app: &App) -> Option<ClipAction> {
    let mut action = None;
    let selected = || app.selected.items().iter().filter_map(|&id| app.project.clip(id));
    let editable = !app.editable_selection().is_empty();
    let visual = selected().any(|c| c.content.is_visual());
    let sounds: Vec<&Clip> = selected().filter(|c| c.content.has_audio()).collect();
    ui.set_min_width(190.0);
    if app.selected.len() > 1 {
        ui.label(egui::RichText::new(format!("已選取 {} 個片段", app.selected.len())).small().color(theme::MUTED));
    }
    let item = |ui: &mut egui::Ui, button: egui::Button, chosen: ClipAction, action: &mut Option<ClipAction>| {
        if ui.add_enabled(editable, button).clicked() {
            *action = Some(chosen);
            ui.close();
        }
    };
    item(ui, icons::labeled(Icon::Scissors, "在此處分割"), ClipAction::SplitHere, &mut action);
    item(ui, egui::Button::new("在播放點分割").shortcut_text("S"), ClipAction::SplitAtPlayhead, &mut action);
    ui.separator();
    item(ui, egui::Button::new("剪下").shortcut_text("Ctrl+X"), ClipAction::Cut, &mut action);
    // 複製不修改專案，鎖定軌道上的片段也能複製。
    if ui.add(icons::labeled(Icon::Copy, "複製").shortcut_text("Ctrl+C")).clicked() {
        action = Some(ClipAction::Copy);
        ui.close();
    }
    let paste = egui::Button::new("貼到播放點").shortcut_text("Ctrl+V");
    if ui.add_enabled(!app.clipboard.is_empty(), paste).clicked() {
        action = Some(ClipAction::Paste);
        ui.close();
    }
    item(ui, egui::Button::new("再製").shortcut_text("Ctrl+D"), ClipAction::Duplicate, &mut action);
    ui.separator();
    item(ui, icons::labeled(Icon::Trash, "刪除").shortcut_text("Delete"), ClipAction::Delete, &mut action);
    item(ui, icons::labeled(Icon::Ripple, "波紋刪除").shortcut_text("Shift+Delete"), ClipAction::RippleDelete, &mut action);
    if visual {
        ui.separator();
        ui.add_enabled_ui(editable, |ui| {
            ui.menu_button("轉場", |ui| {
                for kind in TransitionKind::ALL {
                    item(ui, egui::Button::new(kind.label()), ClipAction::Transition(Some(kind)), &mut action);
                }
                ui.separator();
                item(ui, egui::Button::new("移除轉場"), ClipAction::Transition(None), &mut action);
            });
            ui.menu_button("入場動畫", |ui| {
                for a in Transition::ALL {
                    item(ui, egui::Button::new(a.label()), ClipAction::Enter(a), &mut action);
                }
            });
            ui.menu_button("出場動畫", |ui| {
                for a in Transition::ALL {
                    item(ui, egui::Button::new(a.label()), ClipAction::Exit(a), &mut action);
                }
            });
            ui.menu_button("循環動畫", |ui| {
                for a in LoopAnim::ALL {
                    item(ui, egui::Button::new(a.label()), ClipAction::Loop(a), &mut action);
                }
            });
        });
    }
    if !sounds.is_empty() {
        ui.separator();
        let muted = sounds.iter().all(|c| c.muted);
        let label = if muted { "取消靜音" } else { "靜音" };
        item(ui, egui::Button::new(label), ClipAction::Mute(!muted), &mut action);
    }
    action
}

fn apply_clip_action(app: &mut App, ctx: &egui::Context, action: ClipAction) {
    let ids = app.editable_selection();
    let each = |app: &mut App, change: &dyn Fn(&mut Clip)| {
        for &id in &ids {
            if let Some(c) = app.project.clip_mut(id) {
                change(c);
            }
        }
    };
    match action {
        ClipAction::SplitHere => app.split_selected_at(app.view.menu_time),
        ClipAction::SplitAtPlayhead => app.split_selected(),
        ClipAction::Cut => app.cut_selected(ctx),
        ClipAction::Copy => app.copy_selected(ctx),
        ClipAction::Paste => app.paste(),
        ClipAction::Duplicate => app.duplicate_selected(),
        ClipAction::Delete => app.delete_selected(false),
        ClipAction::RippleDelete => app.delete_selected(true),
        ClipAction::Transition(Some(kind)) => {
            app.set_transitions(ClipTransition::new(kind), &ids);
            if let Some(id) = app.selected.primary() {
                app.show_transition(id);
            }
        }
        ClipAction::Transition(None) => each(app, &|c| c.transition = None),
        ClipAction::Enter(a) => each(app, &|c| {
            if c.content.is_visual() {
                c.animations.enter = a;
            }
        }),
        ClipAction::Exit(a) => each(app, &|c| {
            if c.content.is_visual() {
                c.animations.exit = a;
            }
        }),
        ClipAction::Loop(a) => each(app, &|c| {
            if c.content.is_visual() {
                c.animations.looping = a;
            }
        }),
        ClipAction::Mute(muted) => each(app, &|c| {
            if c.content.has_audio() {
                c.muted = muted;
            }
        }),
    }
}

/// 軌道右鍵選單中，需要在畫完所有軌道後才能執行的操作。
#[derive(Clone, Copy)]
enum TrackAction {
    SelectAll,
    Paste,
    InsertAbove,
    InsertBelow,
    Duplicate,
    MoveUp,
    MoveDown,
    Remove,
}

/// 影像軌的聲音通常分在音訊軌；只有仍帶聲音或已靜音的影像軌才顯示靜音開關。
fn shows_mute(track: &Track) -> bool {
    track.kind == TrackKind::Audio || track.muted || track.clips.iter().any(|c| c.content.has_audio())
}

/// 音訊軌標頭的音量滑桿；按兩下回到 100%。
fn volume_slider(ui: &mut egui::Ui, rect: Rect, id: egui::Id, volume: &mut f64) -> egui::Response {
    let slider_rect = Rect::from_min_max(rect.min, pos2(rect.right() - 40.0, rect.bottom()));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(slider_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().slider_width = slider_rect.width();
    // 滑桿粗細取「內文字高」與 `interact_size.y` 較大者，兩者都縮小才能配合標頭。
    child.style_mut().text_styles.insert(egui::TextStyle::Body, FontId::proportional(10.0));
    child.spacing_mut().interact_size.y = 12.0;
    child.spacing_mut().slider_rail_height = 4.0;
    // 預設的滑軌顏色與標頭底色太接近。
    child.visuals_mut().widgets.inactive.bg_fill = theme::BORDER;
    child.visuals_mut().selection.bg_fill = theme::ACCENT;
    let before = *volume;
    // 滑桿預設只感應拖曳，加上點擊才能偵測按兩下與右鍵。
    let response = child
        .add(egui::Slider::new(volume, 0.0..=MAX_TRACK_VOLUME).show_value(false).trailing_fill(true))
        .interact(Sense::click_and_drag());
    // 右鍵用來開選單，不改變音量。
    if ui.input(|i| i.pointer.secondary_down() || i.pointer.secondary_released()) {
        *volume = before;
    }
    if response.double_clicked() {
        *volume = 1.0;
    }
    let percent = format!("{:.0}%", *volume * 100.0);
    ui.painter().text(
        pos2(rect.right(), rect.center().y),
        Align2::RIGHT_CENTER,
        percent,
        FontId::proportional(12.5),
        theme::MUTED,
    );
    response.on_hover_text("軌道音量（按兩下回到 100%）")
}

/// 軌道右鍵選單。改名與開關直接修改軌道，其餘操作交給呼叫端。
fn track_menu(
    response: &egui::Response,
    track: &mut Track,
    index: usize,
    count: usize,
    can_paste: bool,
) -> Option<TrackAction> {
    let mut action = None;
    let kind = match track.kind {
        TrackKind::Video => "影片軌",
        TrackKind::Audio => "音訊軌",
    };
    // 點選單內的文字框或開關時不關閉。
    egui::Popup::context_menu(response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_min_width(180.0);
        ui.text_edit_singleline(&mut track.name);
        ui.separator();
        if shows_mute(track) {
            ui.checkbox(&mut track.muted, "靜音");
        }
        if track.kind == TrackKind::Video {
            ui.checkbox(&mut track.hidden, "隱藏畫面");
        }
        ui.checkbox(&mut track.locked, "鎖定");
        ui.separator();
        let mut item = |ui: &mut egui::Ui, enabled: bool, button: egui::Button, chosen: TrackAction| {
            if ui.add_enabled(enabled, button).clicked() {
                action = Some(chosen);
                ui.close();
            }
        };
        item(ui, !track.clips.is_empty(), egui::Button::new("選取軌道上所有片段"), TrackAction::SelectAll);
        item(ui, can_paste, egui::Button::new("貼到播放點").shortcut_text("Ctrl+V"), TrackAction::Paste);
        ui.separator();
        item(ui, true, egui::Button::new(format!("在上方新增{kind}")), TrackAction::InsertAbove);
        item(ui, true, egui::Button::new(format!("在下方新增{kind}")), TrackAction::InsertBelow);
        item(ui, true, icons::labeled(Icon::Copy, "複製軌道"), TrackAction::Duplicate);
        item(ui, index + 1 < count, egui::Button::new("上移"), TrackAction::MoveUp);
        item(ui, index > 0, egui::Button::new("下移"), TrackAction::MoveDown);
        ui.separator();
        item(ui, !track.locked, icons::labeled(Icon::Trash, "刪除軌道"), TrackAction::Remove);
    });
    action
}

fn apply_track_action(app: &mut App, index: usize, action: TrackAction) {
    match action {
        TrackAction::Paste => app.paste(),
        TrackAction::SelectAll => {
            app.select_clips(app.project.tracks[index].clips.iter().map(|c| c.id).collect());
        }
        // 畫面上方 = 索引較大。
        TrackAction::InsertAbove | TrackAction::InsertBelow => {
            let kind = app.project.tracks[index].kind;
            let name = app.project.next_track_name(kind);
            let at = if matches!(action, TrackAction::InsertAbove) { index + 1 } else { index };
            app.project.insert_track(at, kind, name);
        }
        TrackAction::Duplicate => {
            app.project.duplicate_track(index);
        }
        TrackAction::MoveUp => app.project.tracks.swap(index, index + 1),
        TrackAction::MoveDown => app.project.tracks.swap(index, index - 1),
        TrackAction::Remove => app.remove_track(index),
    }
}

/// 完全落在指定範圍內的軌道標頭小按鈕。
fn header_button(ui: &mut egui::Ui, rect: Rect, id: egui::Id, icon: Icon, color: Color32, on: bool, enabled: bool, tip: &str) -> egui::Response {
    let response = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let visuals = &ui.visuals().widgets;
    let fill = if enabled && response.hovered() {
        visuals.hovered.bg_fill
    } else if on {
        theme::BG
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 5.0, fill);
    let color = if enabled { color } else { theme::BORDER };
    icons::image(icon, 16.0).tint(color).paint_at(ui, Rect::from_center_size(rect.center(), vec2(16.0, 16.0)));
    response.on_hover_text(tip)
}

fn tracks(
    app: &mut App,
    ui: &mut egui::Ui,
    origin_x: f32,
    x_of: &dyn Fn(f64) -> f32,
    t_of: &dyn Fn(f32) -> f64,
) {
    let count = app.project.tracks.len();
    ui.spacing_mut().item_spacing.y = ROW_GAP;
    let mut rows: Vec<(usize, Rect)> = Vec::with_capacity(count);
    let mut track_action = None;
    let can_paste = !app.clipboard.is_empty();
    let mut clicked = None;
    let mut started: Option<(u64, DragMode, f64)> = None;
    let mut dropped = None;
    let mut right_clicked = None;
    let mut clip_action = None;
    let mut dropped_transition = None;
    let mut markers = TransitionInput::default();
    let pps = app.view.pixels_per_second;
    let modifiers = ui.input(|i| i.modifiers);
    let dragging_effect = egui::DragAndDrop::has_payload_of_type::<Effect>(ui.ctx());
    let dragging_transition = egui::DragAndDrop::has_payload_of_type::<ClipTransition>(ui.ctx());

    // 畫面上方 = 較上層。
    for index in (0..count).rev() {
        let is_video = app.project.tracks[index].kind == TrackKind::Video;
        let height = if is_video { VIDEO_ROW_H } else { AUDIO_ROW_H };
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        // 以軌道 id 識別，排序後右鍵選單仍對應同一軌。
        let row_id = ui.scope_id().with(("track-row", app.project.tracks[index].id));
        let row_response = ui.interact(row, row_id, Sense::click());
        rows.push((index, row));
        let header = Rect::from_min_size(row.min, vec2(HEADER_W - 6.0, height));
        let lane = Rect::from_min_max(pos2(origin_x, row.top()), row.max);
        ui.painter().rect_filled(header, 6.0, theme::CARD);
        ui.painter().rect_filled(lane, 4.0, theme::BG);

        if row_response.clicked() {
            // 按著 Ctrl／Shift 點空白處時保留目前的多選。
            if !modifiers.command && !modifiers.shift {
                app.selected.clear();
            }
            if let Some(p) = row_response.interact_pointer_pos() {
                if p.x >= origin_x {
                    app.seek(t_of(p.x));
                }
            }
        }

        let track = &mut app.project.tracks[index];
        let track_id = ui.scope_id().with(("track", track.id));
        // 上排：類型、名稱、刪除；下排：靜音、隱藏、鎖定。
        let delete = Rect::from_min_size(pos2(header.right() - 28.0, header.top() + 4.0), vec2(24.0, 24.0));
        let kind_icon = Rect::from_center_size(pos2(header.left() + 16.0, delete.center().y), vec2(16.0, 16.0));
        icons::image(if is_video { Icon::Film } else { Icon::Music }, 16.0).tint(theme::MUTED).paint_at(ui, kind_icon);
        let name_rect = Rect::from_min_max(pos2(kind_icon.right() + 6.0, delete.top()), pos2(delete.left() - 4.0, delete.bottom()));
        let mut head = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(track_id)
                .max_rect(name_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        head.set_clip_rect(name_rect.intersect(ui.clip_rect()));
        let name = head
            .add(egui::Label::new(egui::RichText::new(&track.name).strong()).truncate().sense(Sense::click()))
            .on_hover_text("按右鍵開啟軌道選項");
        let tip = match (track.locked, track.clips.len()) {
            (true, _) => "軌道已鎖定，解鎖後才能刪除".to_string(),
            (false, 0) => "刪除軌道".to_string(),
            (false, n) => format!("刪除軌道（含 {n} 個片段）"),
        };
        let hover = ui.rect_contains_pointer(delete);
        let color = if hover { theme::DANGER } else { theme::MUTED };
        let delete = header_button(ui, delete, track_id.with("delete"), Icon::Trash, color, false, !track.locked, &tip);
        if delete.clicked() {
            track_action = Some((index, TrackAction::Remove));
        }
        // 空白處與標頭上的元件按右鍵都開啟軌道選單。
        let mut menu_targets = vec![row_response, name, delete];

        let has_mute = shows_mute(track);
        let mut x = header.left() + 6.0;
        let mut toggle = |ui: &mut egui::Ui, key: &str, on: &mut bool, icon_on: Icon, icon_off: Icon, tip: &str| {
            let rect = Rect::from_min_size(pos2(x, header.bottom() - 28.0), vec2(28.0, 24.0));
            x += 32.0;
            let icon = if *on { icon_on } else { icon_off };
            let color = if *on { theme::WARNING } else { theme::MUTED };
            let response = header_button(ui, rect, track_id.with(key), icon, color, *on, true, tip);
            if response.clicked() {
                *on = !*on;
            }
            menu_targets.push(response);
        };
        if has_mute {
            toggle(ui, "mute", &mut track.muted, Icon::VolumeOff, Icon::Volume, "靜音");
        }
        if is_video {
            toggle(ui, "hide", &mut track.hidden, Icon::EyeOff, Icon::Eye, "隱藏畫面");
        }
        toggle(ui, "lock", &mut track.locked, Icon::Lock, Icon::Unlock, "鎖定");
        if !is_video {
            let rect = Rect::from_min_max(
                pos2(header.left() + 74.0, header.bottom() - 28.0),
                pos2(header.right() - 6.0, header.bottom() - 4.0),
            );
            menu_targets.push(volume_slider(ui, rect, track_id.with("volume"), &mut track.volume));
        }
        for response in &menu_targets {
            if let Some(action) = track_menu(response, track, index, count, can_paste) {
                track_action = Some((index, action));
            }
        }

        let painter = ui.painter().with_clip_rect(lane.intersect(ui.clip_rect()));
        for clip in &app.project.tracks[index].clips {
            let rect = Rect::from_min_max(
                pos2(x_of(clip.start), row.top() + 2.0),
                pos2(x_of(clip.end()), row.bottom() - 2.0),
            );
            let visible = rect.intersect(lane);
            if !visible.is_positive() {
                continue;
            }
            let selected = app.selected.contains(&clip.id);
            let track = &app.project.tracks[index];
            let dimmed = track.hidden || (clip.muted && matches!(clip.content, Content::Audio { .. }))
                || (track.muted && !is_video);
            // 畫面外的列不需要解碼縮圖。
            if ui.is_rect_visible(row) {
                let level = track.volume as f32;
                draw_clip(&painter, &mut app.thumbs, clip, rect, lane, pps, selected, dimmed, level);
            }

            let response = ui.interact(visible, ui.scope_id().with(("clip", clip.id)), Sense::click_and_drag());
            let edge = |p: Pos2| {
                let edge = EDGE.min(rect.width() / 4.0);
                if p.x < rect.left() + edge {
                    DragMode::TrimStart
                } else if p.x > rect.right() - edge {
                    DragMode::TrimEnd
                } else {
                    DragMode::Move
                }
            };
            if dragging_effect {
                if response.dnd_hover_payload::<Effect>().is_some() {
                    let ok = clip.content.is_visual() && !track.locked;
                    let color = if ok { theme::ACCENT } else { theme::DANGER };
                    painter.rect_filled(rect, 6.0, color.gamma_multiply(0.25));
                    painter.rect_stroke(rect, 6.0, Stroke::new(3.0, color), StrokeKind::Inside);
                }
                if let Some(effect) = response.dnd_release_payload::<Effect>() {
                    dropped = Some(((*effect).clone(), clip.id));
                }
                continue;
            }
            if dragging_transition {
                let right = ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| p.x > rect.center().x);
                let junction = junction_for(track, clip, right).filter(|_| is_video && !track.locked);
                if response.dnd_hover_payload::<ClipTransition>().is_some() {
                    match junction {
                        Some((_, time)) => {
                            let bar = Rect::from_center_size(pos2(x_of(time), row.center().y), vec2(8.0, height));
                            painter.rect_filled(bar, 3.0, theme::ACCENT);
                        }
                        None => {
                            painter.rect_stroke(rect, 6.0, Stroke::new(3.0, theme::DANGER), StrokeKind::Inside);
                        }
                    }
                }
                if let Some(t) = response.dnd_release_payload::<ClipTransition>() {
                    // 沒有交界時仍交給套用流程，由它說明原因。
                    dropped_transition = Some((*t, junction.map_or(clip.id, |j| j.0)));
                }
                continue;
            }
            if let Some(p) = response.hover_pos() {
                ui.ctx().set_cursor_icon(if edge(p) == DragMode::Move {
                    egui::CursorIcon::Grab
                } else {
                    egui::CursorIcon::ResizeHorizontal
                });
            }
            if response.clicked() {
                clicked = Some(clip.id);
            }
            if response.secondary_clicked() {
                let at = response.interact_pointer_pos().map_or(app.playhead, |p| t_of(p.x));
                right_clicked = Some((clip.id, at));
            }
            response.context_menu(|ui| {
                if let Some(action) = clip_menu(ui, app) {
                    clip_action = Some(action);
                }
            });
            if response.drag_started_by(egui::PointerButton::Primary) {
                // 以按下的位置判斷抓到哪裡。
                let press = ui.input(|i| i.pointer.press_origin()).unwrap_or(rect.center());
                started = Some((clip.id, edge(press), t_of(press.x) - clip.start));
            }
        }
        if !dragging_effect && !dragging_transition {
            let track = &app.project.tracks[index];
            transition_markers(ui, track, lane, x_of, t_of, app.view.drag, &mut markers);
        }
    }

    if let Some(id) = markers.clicked {
        app.select_clip(id);
    }
    if let Some(c) = markers.removed.and_then(|id| app.project.clip_mut(id)) {
        c.transition = None;
    }
    if let Some((id, mode, grab)) = markers.started {
        // 右側面板跟著顯示這個轉場。
        app.select_clip(id);
        app.view.drag = Some(Drag { id, mode, grab });
    }

    if let Some(id) = clicked {
        if modifiers.shift {
            let project = &app.project;
            app.selected.click(id, modifiers, |&a, &b| clips_between(project, a, b));
            app.include_linked();
        } else if modifiers.command {
            app.toggle_clip(id);
        } else {
            app.select_clip(id);
        }
    }

    // 在未選取的片段上按右鍵時先改選它；已選取的保留整組。
    if let Some((id, at)) = right_clicked {
        app.view.menu_time = at;
        if !app.selected.contains(&id) {
            if modifiers.command {
                app.selected.set(id);
            } else {
                app.select_clip(id);
            }
        }
    }

    if let Some((id, mode, grab)) = started {
        // 拖曳已選取的片段時保留整組；拖曳其他片段則改選它。
        if !app.selected.contains(&id) {
            if modifiers.shift {
                app.selected.click(id, egui::Modifiers::COMMAND, |_, &b| vec![b]);
                app.include_linked();
            } else if modifiers.command {
                app.toggle_clip(id);
            } else {
                app.select_clip(id);
            }
        } else if modifiers.command && app.project.linked(id).len() == app.selected.len() {
            // Ctrl 拖曳連動組中的一段：只移動它。
            if app.project.linked(id).iter().all(|i| app.selected.contains(i)) {
                app.selected.set(id);
            }
        }
        if app.editable(id) {
            app.view.drag = Some(Drag { id, mode, grab });
        }
    }

    if let Some(drag) = app.view.drag {
        let (down, pointer) = ui.input(|i| (i.pointer.primary_down(), i.pointer.interact_pos()));
        if !down {
            app.view.drag = None;
        } else if let (Some(p), Some(clip)) = (pointer, app.project.clip(drag.id).cloned()) {
            let tolerance = (SNAP / app.view.pixels_per_second) as f64;
            let snapping = app.view.snap;
            let moving = match drag.mode {
                DragMode::Move if app.selected.contains(&drag.id) => app.editable_selection(),
                // 裁切時帶著一起選取的連動片段。
                DragMode::TrimStart | DragMode::TrimEnd => {
                    let mut ids = app.project.linked(drag.id);
                    ids.retain(|&i| i == drag.id || (app.selected.contains(&i) && app.editable(i)));
                    ids
                }
                _ => vec![drag.id],
            };
            let snap = |t: f64| {
                if snapping { snap_time(&app.project, t, &moving, app.playhead, tolerance) } else { None }
            };
            let t = t_of(p.x);
            let free = ui.input(|i| i.modifiers.alt) || !snapping;
            match drag.mode {
                mode if mode.is_transition() => {
                    let playhead = app.playhead;
                    let Some((index, _)) = app.project.find(drag.id) else { return };
                    let track = &mut app.project.tracks[index];
                    let wanted = t - drag.grab;
                    let to_playhead =
                        |t: f64| if !free && (t - playhead).abs() < tolerance { playhead } else { t };
                    let change = match mode {
                        DragMode::TransitionStart => SpanDrag::Start(to_playhead(wanted)),
                        DragMode::TransitionEnd => SpanDrag::End(to_playhead(wanted)),
                        _ => {
                            // 接近置中時吸附回交界中央。
                            let length = track
                                .clips
                                .iter()
                                .find(|c| c.id == drag.id)
                                .and_then(|c| track.transition_span(c))
                                .map_or(0.0, |(from, to)| to - from);
                            let centred = clip.start - length / 2.0;
                            let near = !free && (wanted - centred).abs() < tolerance;
                            SpanDrag::Move(if near { centred } else { wanted })
                        }
                    };
                    track.drag_transition(drag.id, change);
                    ui.ctx().set_cursor_icon(if mode == DragMode::TransitionMove {
                        egui::CursorIcon::Grabbing
                    } else {
                        egui::CursorIcon::ResizeHorizontal
                    });
                }
                DragMode::TrimStart => {
                    let v = snap(t).unwrap_or(t);
                    app.project.trim_clips(&moving, drag.id, true, v);
                }
                DragMode::TrimEnd => {
                    let v = snap(t).unwrap_or(t);
                    app.project.trim_clips(&moving, drag.id, false, v);
                }
                DragMode::Move => {
                    let raw = (t - drag.grab).max(0.0);
                    // 開頭或結尾都可吸附。
                    let start = snap(raw)
                        .or_else(|| snap(raw + clip.duration).map(|e| e - clip.duration))
                        .unwrap_or(raw);
                    let target = rows
                        .iter()
                        .find(|(_, r)| p.y >= r.top() && p.y < r.bottom() + ROW_GAP)
                        .map(|(i, _)| *i);
                    move_selection(&mut app.project, &moving, drag.id, target, start);
                }
                _ => {}
            }
        }
    }

    if let Some((effect, id)) = dropped {
        app.apply_effect(effect, Some(id));
    }
    if let Some((transition, id)) = dropped_transition {
        app.apply_transition(transition, Some(id));
    }
    if let Some(action) = clip_action {
        apply_clip_action(app, ui.ctx(), action);
    }
    if let Some((index, action)) = track_action {
        apply_track_action(app, index, action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_actions_edit_the_right_track() {
        let mut app = App::new(egui::Context::default());
        let content = Content::Solid { color: [255, 0, 0, 255] };
        let id = app.project.add_clip(Clip::new("c", content, 0.0, 4.0));
        let index = app.project.find(id).unwrap().0;
        let track = app.project.tracks[index].id;
        let count = app.project.tracks.len();
        let position = |app: &App| app.project.tracks.iter().position(|t| t.id == track).unwrap();

        apply_track_action(&mut app, index, TrackAction::SelectAll);
        assert_eq!(app.selected.items(), [id]);
        apply_track_action(&mut app, index, TrackAction::InsertBelow);
        assert_eq!(position(&app), index + 1);
        apply_track_action(&mut app, index + 1, TrackAction::InsertAbove);
        assert_eq!(position(&app), index + 1);
        assert!(app.project.tracks[index + 2].clips.is_empty());

        app.project.tracks[index + 1].locked = true;
        apply_track_action(&mut app, index + 1, TrackAction::Duplicate);
        let copy = &app.project.tracks[index + 2];
        assert!(!copy.locked && copy.id != track);
        assert_eq!(copy.clips.len(), 1);
        assert_ne!(copy.clips[0].id, id);
        // 鎖定的軌道不能刪除。
        apply_track_action(&mut app, index + 1, TrackAction::Remove);
        assert_eq!(app.project.tracks.len(), count + 3);
        apply_track_action(&mut app, index + 1, TrackAction::MoveDown);
        assert_eq!(position(&app), index);
        apply_track_action(&mut app, index, TrackAction::MoveUp);
        assert_eq!(position(&app), index + 1);
    }

    #[test]
    fn clip_actions_apply_to_the_whole_selection() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone());
        let solid = |start| Clip::new("c", Content::Solid { color: [255, 0, 0, 255] }, start, 2.0);
        let ids: Vec<u64> = [0.0, 2.0, 4.0].into_iter().map(|s| app.project.add_clip(solid(s))).collect();
        app.selected.replace(ids.clone());
        apply_clip_action(&mut app, &ctx, ClipAction::Transition(Some(TransitionKind::Circle)));
        apply_clip_action(&mut app, &ctx, ClipAction::Enter(Transition::Fade));
        assert_eq!(app.project.clips().filter(|c| c.transition.is_some()).count(), 2);
        assert!(app.project.clips().all(|c| c.animations.enter == Transition::Fade));
        app.view.menu_time = 1.0;
        apply_clip_action(&mut app, &ctx, ClipAction::SplitHere);
        assert_eq!(app.project.clips().count(), 4);
        app.selected.replace(ids);
        apply_clip_action(&mut app, &ctx, ClipAction::Delete);
        assert_eq!(app.project.clips().count(), 1);
    }

    #[test]
    fn thumbnail_steps_are_stable_powers_of_two() {
        assert_eq!(thumbnail_step(1.0), 1.0);
        assert_eq!(thumbnail_step(1.9), 1.0);
        assert_eq!(thumbnail_step(5.0), 4.0);
        assert_eq!(thumbnail_step(0.3), 0.25);
        assert!(thumbnail_step(0.0) > 0.0);
    }
}
