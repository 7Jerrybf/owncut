//! 同一軌道上相鄰兩段畫面之間的轉場。

use crate::anim::Easing;
use crate::frame::{Frame, Placement};
use crate::project::{Clip, Track};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// 兩段相距小於此秒數視為相鄰。
pub const ADJACENT_EPS: f64 = 0.05;
pub const MIN_LENGTH: f64 = 0.1;
pub const MAX_LENGTH: f64 = 5.0;
pub const DEFAULT_LENGTH: f64 = 0.8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionKind {
    Dissolve,
    FadeBlack,
    FadeWhite,
    WipeLeft,
    WipeRight,
    WipeUp,
    PushLeft,
    PushUp,
    Circle,
    Zoom,
    Blur,
}

impl TransitionKind {
    pub const ALL: [TransitionKind; 11] = [
        TransitionKind::Dissolve,
        TransitionKind::FadeBlack,
        TransitionKind::FadeWhite,
        TransitionKind::WipeLeft,
        TransitionKind::WipeRight,
        TransitionKind::WipeUp,
        TransitionKind::PushLeft,
        TransitionKind::PushUp,
        TransitionKind::Circle,
        TransitionKind::Zoom,
        TransitionKind::Blur,
    ];

    pub fn key(self) -> &'static str {
        match self {
            TransitionKind::Dissolve => "dissolve",
            TransitionKind::FadeBlack => "fade_black",
            TransitionKind::FadeWhite => "fade_white",
            TransitionKind::WipeLeft => "wipe_left",
            TransitionKind::WipeRight => "wipe_right",
            TransitionKind::WipeUp => "wipe_up",
            TransitionKind::PushLeft => "push_left",
            TransitionKind::PushUp => "push_up",
            TransitionKind::Circle => "circle",
            TransitionKind::Zoom => "zoom",
            TransitionKind::Blur => "blur",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TransitionKind::Dissolve => "交叉溶接",
            TransitionKind::FadeBlack => "淡入黑場",
            TransitionKind::FadeWhite => "閃白",
            TransitionKind::WipeLeft => "向左擦除",
            TransitionKind::WipeRight => "向右擦除",
            TransitionKind::WipeUp => "向上擦除",
            TransitionKind::PushLeft => "向左推移",
            TransitionKind::PushUp => "向上推移",
            TransitionKind::Circle => "圓形展開",
            TransitionKind::Zoom => "縮放進入",
            TransitionKind::Blur => "模糊過渡",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }

    /// 這種轉場可調整的參數（長度、節奏與對齊所有轉場都有）。
    pub fn params(self) -> &'static [Param] {
        use Param::*;
        match self {
            TransitionKind::Dissolve => &[],
            TransitionKind::FadeBlack | TransitionKind::FadeWhite => &[Color, Hold],
            TransitionKind::WipeLeft | TransitionKind::WipeRight | TransitionKind::WipeUp => &[Angle, Softness],
            TransitionKind::PushLeft | TransitionKind::PushUp => &[Reverse],
            TransitionKind::Circle => &[Center, Softness, Reverse],
            TransitionKind::Zoom => &[Center, Strength, Reverse],
            TransitionKind::Blur => &[Strength],
        }
    }

    /// `strength` 的（最小值, 最大值, 預設值）：縮放是起始大小，模糊是模糊半徑佔短邊的比例。
    pub fn strength_range(self) -> (f64, f64, f64) {
        match self {
            TransitionKind::Blur => (0.01, 0.25, 0.08),
            _ => (0.0, 0.95, 0.3),
        }
    }

    pub fn default_angle(self) -> f64 {
        match self {
            TransitionKind::WipeLeft => 180.0,
            TransitionKind::WipeUp => 270.0,
            _ => 0.0,
        }
    }

    pub fn default_color(self) -> [u8; 3] {
        if self == TransitionKind::FadeWhite { [255; 3] } else { [0; 3] }
    }
}

/// 依轉場種類而異的參數。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Param {
    Softness,
    Angle,
    Center,
    Reverse,
    Color,
    Hold,
    Strength,
}

impl Param {
    /// 腳本使用的名稱。
    pub fn key(self) -> &'static str {
        match self {
            Param::Softness => "softness",
            Param::Angle => "angle",
            Param::Center => "x／y",
            Param::Reverse => "reverse",
            Param::Color => "color",
            Param::Hold => "hold",
            Param::Strength => "strength",
        }
    }
}

pub const DEFAULT_SOFTNESS: f64 = 0.04;
pub const MAX_SOFTNESS: f64 = 0.5;
pub const MAX_HOLD: f64 = 0.8;

/// 進入某片段時使用的轉場，預設以兩段交界為中心。
/// 沒有設定（None）的參數使用該種轉場的預設值。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipTransition {
    pub kind: TransitionKind,
    /// 總秒數。
    pub duration: f64,
    /// 進度曲線；None 為各轉場預設的節奏。
    #[serde(default)]
    pub easing: Option<Easing>,
    /// 相對於交界的位置：-1 完全在交界前、0 置中、1 完全在交界後。
    #[serde(default)]
    pub align: f64,
    /// 擦除與圓形的柔邊寬度，佔畫面短邊的比例。
    #[serde(default)]
    pub softness: Option<f64>,
    /// 擦除方向（度）：0 向右、90 向下。
    #[serde(default)]
    pub angle: Option<f64>,
    /// 圓形與縮放的中心，畫面寬高為 0～1。
    #[serde(default)]
    pub center: Option<[f64; 2]>,
    /// 反向：推移換邊、圓形與縮放改為收合舊畫面。
    #[serde(default)]
    pub reverse: bool,
    /// 淡場的顏色。
    #[serde(default)]
    pub color: Option<[u8; 3]>,
    /// 淡場停在純色的比例。
    #[serde(default)]
    pub hold: Option<f64>,
    /// 縮放的起始大小或模糊半徑，見 [`TransitionKind::strength_range`]。
    #[serde(default)]
    pub strength: Option<f64>,
}

impl ClipTransition {
    pub fn new(kind: TransitionKind) -> Self {
        Self {
            kind,
            duration: DEFAULT_LENGTH,
            easing: None,
            align: 0.0,
            softness: None,
            angle: None,
            center: None,
            reverse: false,
            color: None,
            hold: None,
            strength: None,
        }
    }

    /// 換成另一種轉場：保留長度、節奏與對齊，其餘參數意義不同所以回到預設。
    pub fn set_kind(&mut self, kind: TransitionKind) {
        if kind != self.kind {
            *self = Self { duration: self.duration, easing: self.easing, align: self.align, ..Self::new(kind) };
        }
    }

    /// 把線性進度換成畫面使用的進度（0～1）。
    fn curve(&self, p: f64) -> f64 {
        match self.easing {
            Some(e) => e.apply(p).clamp(0.0, 1.0),
            // 預設：混合類維持等速，位移類加減速較自然。
            None => match self.kind {
                TransitionKind::Dissolve
                | TransitionKind::FadeBlack
                | TransitionKind::FadeWhite
                | TransitionKind::Blur => p,
                _ => p * p * (3.0 - 2.0 * p),
            },
        }
    }
}

/// 在時間軸上拖曳轉場的方式，數值是目標時間。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpanDrag {
    /// 移動起點，終點不動。
    Start(f64),
    /// 移動終點，起點不動。
    End(f64),
    /// 長度不變，整段移到這個起點。
    Move(f64),
}

/// 某一時間點正在進行的轉場。
pub struct Active<'a> {
    pub from: &'a Clip,
    pub to: &'a Clip,
    pub transition: ClipTransition,
    /// 0（全是前段）～1（全是後段）。
    pub progress: f64,
}

impl Track {
    /// 緊接在 `clip` 前面的片段。
    pub fn previous_adjacent(&self, clip: &Clip) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id != clip.id && (c.end() - clip.start).abs() < ADJACENT_EPS)
    }

    /// `clip` 的轉場實際佔用的時間範圍；沒有轉場或前面沒有相鄰片段時為 None。
    /// 交界兩側各自不超過該片段的一半，因此相鄰的轉場不會互相重疊。
    pub fn transition_span(&self, clip: &Clip) -> Option<(f64, f64)> {
        let t = clip.transition?;
        let previous = self.previous_adjacent(clip)?;
        let total = t.duration.clamp(MIN_LENGTH, MAX_LENGTH).min(clip.duration).min(previous.duration);
        let align = t.align.clamp(-1.0, 1.0);
        let before = (total * (1.0 - align) / 2.0).min(previous.duration / 2.0);
        let after = (total * (1.0 + align) / 2.0).min(clip.duration / 2.0);
        Some((clip.start - before, clip.start + after))
    }

    /// 依拖曳結果改寫 `id` 片段的轉場長度與對齊。
    /// 範圍一定跨在交界上，且兩側各自不超過該片段的一半。
    pub fn drag_transition(&mut self, id: u64, drag: SpanDrag) {
        let Some(index) = self.clips.iter().position(|c| c.id == id) else { return };
        let clip = &self.clips[index];
        let (Some((from, to)), Some(previous)) = (self.transition_span(clip), self.previous_adjacent(clip)) else {
            return;
        };
        let cut = clip.start;
        let (max_before, max_after) = (previous.duration / 2.0, clip.duration / 2.0);
        let longest = MAX_LENGTH.min(clip.duration).min(previous.duration);
        let (mut before, mut after) = (cut - from, to - cut);
        // 拖動一側時，長度需落在上下限之間。
        let limit = |wanted: f64, other: f64, side: f64| {
            let high = side.min(longest - other).max(0.0);
            wanted.clamp((MIN_LENGTH - other).clamp(0.0, high), high)
        };
        match drag {
            SpanDrag::Start(t) => before = limit(cut - t, after, max_before),
            SpanDrag::End(t) => after = limit(t - cut, before, max_after),
            SpanDrag::Move(t) => {
                let total = before + after;
                let low = (total - max_after).max(0.0);
                before = (cut - t).clamp(low, total.min(max_before).max(low));
                after = total - before;
            }
        }
        let total = before + after;
        if let Some(t) = &mut self.clips[index].transition {
            if total > 0.0 {
                t.duration = total;
                t.align = ((after - before) / total).clamp(-1.0, 1.0);
            }
        }
    }

    pub fn transition_at(&self, time: f64) -> Option<Active<'_>> {
        self.clips.iter().find_map(|to| {
            let (start, end) = self.transition_span(to)?;
            if time < start || time >= end {
                return None;
            }
            Some(Active {
                from: self.previous_adjacent(to)?,
                to,
                transition: to.transition?,
                progress: (time - start) / (end - start),
            })
        })
    }
}

/// 逐像素決定取自後段的比例（0～1）。
fn mask(from: &Frame, to: &Frame, weight: impl Fn(f32, f32) -> f32 + Sync) -> Frame {
    let mut out = from.clone();
    let stride = (from.width as usize * 4).max(4);
    out.data.par_chunks_mut(stride).zip(to.data.par_chunks(stride)).enumerate().for_each(|(y, (a, b))| {
        for (x, (a, b)) in a.chunks_exact_mut(4).zip(b.chunks_exact(4)).enumerate() {
            let k = (weight(x as f32 + 0.5, y as f32 + 0.5).clamp(0.0, 1.0) * 256.0) as u32;
            for c in 0..4 {
                a[c] = ((a[c] as u32 * (256 - k) + b[c] as u32 * k) >> 8) as u8;
            }
        }
    });
    out
}

/// 往單一顏色淡出。
fn toward(frame: &Frame, [r, g, b]: [u8; 3], amount: f32) -> Frame {
    let flat = Frame::filled(frame.width, frame.height, [r, g, b, 255]);
    mask(frame, &flat, |_, _| amount)
}

/// 把兩張同尺寸的完整畫面依進度混合。
pub fn blend(t: &ClipTransition, from: Frame, to: Frame, progress: f64) -> Frame {
    let linear = progress.clamp(0.0, 1.0);
    // 兩端固定是原畫面，任何參數組合都不會跳動。
    if linear <= 0.0 {
        return from;
    }
    if linear >= 1.0 {
        return to;
    }
    let p = t.curve(linear) as f32;
    if (from.width, from.height) != (to.width, to.height) || from.data.is_empty() {
        return if p < 0.5 { from } else { to };
    }
    let kind = t.kind;
    let (w, h) = (from.width as f32, from.height as f32);
    // 擦除邊緣的柔化寬度。
    let softness = t.softness.unwrap_or(DEFAULT_SOFTNESS).clamp(0.0, MAX_SOFTNESS) as f32;
    let soft = (w.min(h) * softness).max(1.0);
    let edge = |position: f32, length: f32| (p * (length + soft) - position) / soft;
    let [fx, fy] = t.center.unwrap_or([0.5, 0.5]).map(|v| v.clamp(0.0, 1.0));
    let (lo, hi, default) = kind.strength_range();
    let strength = t.strength.unwrap_or(default).clamp(lo, hi);
    match kind {
        TransitionKind::Dissolve => mask(&from, &to, |_, _| p),
        TransitionKind::FadeBlack | TransitionKind::FadeWhite => {
            let color = t.color.unwrap_or(kind.default_color());
            let hold = t.hold.unwrap_or(0.0).clamp(0.0, MAX_HOLD) as f32;
            // 前後各用多少進度淡出、淡入。
            let ramp = (1.0 - hold) / 2.0;
            if p < ramp {
                toward(&from, color, p / ramp)
            } else if p > 1.0 - ramp {
                toward(&to, color, (1.0 - p) / ramp)
            } else {
                toward(&from, color, 1.0)
            }
        }
        TransitionKind::WipeLeft | TransitionKind::WipeRight | TransitionKind::WipeUp => {
            let (sin, cos) = (t.angle.unwrap_or(kind.default_angle()) as f32).to_radians().sin_cos();
            // 清掉浮點誤差，讓正交方向剛好對齊像素。
            let snap = |v: f32| if v.abs() < 1e-5 { 0.0 } else { v };
            let (dx, dy) = (snap(cos), snap(sin));
            let first = (dx * w).min(0.0) + (dy * h).min(0.0);
            let length = (dx * w).abs() + (dy * h).abs();
            mask(&from, &to, |x, y| edge(x * dx + y * dy - first, length))
        }
        TransitionKind::Circle => {
            let (cx, cy) = (w * fx as f32, h * fy as f32);
            // 到最遠角落的距離。
            let reach = cx.max(w - cx).hypot(cy.max(h - cy));
            let distance = |x: f32, y: f32| (x - cx).hypot(y - cy);
            if t.reverse {
                let radius = (1.0 - p) * (reach + soft);
                mask(&from, &to, |x, y| (distance(x, y) - radius) / soft + 1.0)
            } else {
                mask(&from, &to, |x, y| edge(distance(x, y), reach))
            }
        }
        TransitionKind::PushLeft | TransitionKind::PushUp => {
            let horizontal = kind == TransitionKind::PushLeft;
            let (width, height) = (from.width as usize, from.height as usize);
            let length = if horizontal { width } else { height };
            let moved = ((p as f64 * length as f64).round() as usize).min(length);
            // 反向等同於把兩張畫面對調後倒著推。
            let (first, second, shift) =
                if t.reverse { (&to, &from, length - moved) } else { (&from, &to, moved) };
            let mut out = from.clone();
            out.data.par_chunks_mut(width * 4).enumerate().for_each(|(y, row)| {
                if horizontal {
                    let start = y * width * 4;
                    let kept = (width - shift) * 4;
                    row[..kept].copy_from_slice(&first.data[start + shift * 4..start + width * 4]);
                    row[kept..].copy_from_slice(&second.data[start..start + shift * 4]);
                } else {
                    let (source, sy) =
                        if y + shift < height { (first, y + shift) } else { (second, y + shift - height) };
                    row.copy_from_slice(&source.data[sy * width * 4..(sy + 1) * width * 4]);
                }
            });
            out
        }
        TransitionKind::Zoom => {
            // 一般：新畫面由小放大浮現；反向：舊畫面縮小淡出。
            let (mut out, layer, shown) = if t.reverse { (to, from, 1.0 - p as f64) } else { (from, to, p as f64) };
            let scale = strength + (1.0 - strength) * shown;
            let (ax, ay) = (w as f64 * fx, h as f64 * fy);
            let place = Placement {
                cx: ax + (w as f64 / 2.0 - ax) * scale,
                cy: ay + (h as f64 / 2.0 - ay) * scale,
                scale,
                stretch: 1.0,
                rotation: 0.0,
                opacity: shown,
                wipe: 1.0,
            };
            out.composite(&layer, place);
            out
        }
        TransitionKind::Blur => {
            // 中段最模糊，兩端清晰。
            let radius = ((1.0 - (2.0 * p - 1.0).abs()) as f64 * w.min(h) as f64 * strength).round() as usize;
            let (mut a, mut b) = (from, to);
            a.blur(radius);
            b.blur(radius);
            mask(&a, &b, |_, _| p)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [200, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 200, 255];

    fn mix(t: &ClipTransition, w: u32, h: u32, p: f64) -> Frame {
        blend(t, Frame::filled(w, h, RED), Frame::filled(w, h, BLUE), p)
    }

    #[test]
    fn every_kind_starts_on_the_old_picture_and_ends_on_the_new() {
        for kind in TransitionKind::ALL {
            let plain = ClipTransition::new(kind);
            let mut extreme = plain;
            extreme.easing = Some(Easing::Bounce);
            extreme.reverse = true;
            (extreme.softness, extreme.angle) = (Some(MAX_SOFTNESS), Some(37.0));
            (extreme.center, extreme.hold, extreme.strength) = (Some([0.0, 1.0]), Some(MAX_HOLD), Some(0.0));
            for t in [plain, extreme] {
                for (w, h) in [(1, 1), (3, 5), (64, 36)] {
                    // 緊鄰兩端的進度也要接近原畫面。
                    for p in [0.0, 0.4, 0.999_999, 1.0] {
                        assert_eq!(mix(&t, w, h, p).data.len(), (w * h * 4) as usize);
                    }
                    assert_eq!(mix(&t, w, h, 0.0).pixel(w / 2, h / 2), RED, "{kind:?}");
                    assert_eq!(mix(&t, w, h, 1.0).pixel(w / 2, h / 2), BLUE, "{kind:?}");
                }
            }
        }
    }

    #[test]
    fn parameters_change_the_picture() {
        let mut fade = ClipTransition::new(TransitionKind::FadeBlack);
        fade.color = Some([0, 255, 0]);
        fade.hold = Some(0.6);
        assert_eq!(mix(&fade, 8, 8, 0.35).pixel(4, 4), [0, 255, 0, 255]);

        // 向右擦除先露出左側；角度轉 180 度後先露出右側。
        let mut wipe = ClipTransition::new(TransitionKind::WipeRight);
        let frame = mix(&wipe, 64, 36, 0.5);
        assert_eq!((frame.pixel(2, 18), frame.pixel(61, 18)), (BLUE, RED));
        wipe.angle = Some(180.0);
        let frame = mix(&wipe, 64, 36, 0.5);
        assert_eq!((frame.pixel(2, 18), frame.pixel(61, 18)), (RED, BLUE));

        let mut push = ClipTransition::new(TransitionKind::PushLeft);
        assert_eq!(mix(&push, 64, 36, 0.5).pixel(61, 18), BLUE);
        push.reverse = true;
        let frame = mix(&push, 64, 36, 0.5);
        assert_eq!((frame.pixel(2, 18), frame.pixel(61, 18)), (BLUE, RED));

        let mut circle = ClipTransition::new(TransitionKind::Circle);
        circle.center = Some([0.0, 0.0]);
        let frame = mix(&circle, 64, 36, 0.4);
        assert_eq!((frame.pixel(1, 1), frame.pixel(62, 34)), (BLUE, RED));
        circle.reverse = true;
        let frame = mix(&circle, 64, 36, 0.6);
        assert_eq!((frame.pixel(1, 1), frame.pixel(62, 34)), (RED, BLUE));

        let mut dissolve = ClipTransition::new(TransitionKind::Dissolve);
        let even = mix(&dissolve, 4, 4, 0.25).pixel(2, 2);
        dissolve.easing = Some(Easing::EaseIn);
        assert!(mix(&dissolve, 4, 4, 0.25).pixel(2, 2)[0] > even[0]);
    }

    #[test]
    fn alignment_moves_the_span_without_leaving_either_half() {
        let mut project = crate::Project::new(64, 36, 30.0);
        let clip = |start: f64| Clip::new("c", crate::Content::Solid { color: RED }, start, 2.0);
        project.add_clip(clip(0.0));
        let second = project.add_clip(clip(2.0));
        let mut t = ClipTransition::new(TransitionKind::Dissolve);
        t.duration = 0.8;
        for (align, expected) in [(0.0, (1.6, 2.4)), (-1.0, (1.2, 2.0)), (1.0, (2.0, 2.8))] {
            t.align = align;
            project.clip_mut(second).unwrap().transition = Some(t);
            let (track, index) = project.find(second).unwrap();
            let track = &project.tracks[track];
            let span = track.transition_span(&track.clips[index]).unwrap();
            assert!((span.0 - expected.0).abs() < 1e-9 && (span.1 - expected.1).abs() < 1e-9, "{span:?}");
        }
        // 超長轉場靠一側時，那一側仍只能用到一半。
        t.duration = 5.0;
        project.clip_mut(second).unwrap().transition = Some(t);
        let (track, index) = project.find(second).unwrap();
        let track = &project.tracks[track];
        assert_eq!(track.transition_span(&track.clips[index]), Some((2.0, 3.0)));
    }

    #[test]
    fn dragging_changes_length_and_position_within_limits() {
        let mut track = {
            let mut p = crate::Project::new(64, 36, 30.0);
            p.add_clip(Clip::new("a", crate::Content::Solid { color: RED }, 0.0, 4.0));
            let b = p.add_clip(Clip::new("b", crate::Content::Solid { color: BLUE }, 4.0, 2.0));
            let t = ClipTransition { duration: 1.0, ..ClipTransition::new(TransitionKind::Dissolve) };
            p.clip_mut(b).unwrap().transition = Some(t);
            let (t, _) = p.find(b).unwrap();
            p.tracks.swap_remove(t)
        };
        let id = track.clips[1].id;
        let mut check = |drag, from: f64, to: f64| {
            track.drag_transition(id, drag);
            let span = track.transition_span(&track.clips[1]).unwrap();
            assert!((span.0 - from).abs() < 1e-9 && (span.1 - to).abs() < 1e-9, "{drag:?} {span:?}");
        };
        check(SpanDrag::Start(3.0), 3.0, 4.5);
        check(SpanDrag::End(4.2), 3.0, 4.2);
        // 後段只有 2 秒：總長上限 2 秒，交界後最多 1 秒。
        check(SpanDrag::Start(0.0), 2.2, 4.2);
        check(SpanDrag::End(9.0), 2.2, 4.2);
        // 整段移動時長度不變，且不能離開交界。
        check(SpanDrag::Move(3.5), 3.0, 5.0);
        check(SpanDrag::Move(9.0), 4.0 - 1.0, 5.0);
        check(SpanDrag::Move(0.0), 2.0, 4.0);
        // 縮到底仍保有最短長度。
        check(SpanDrag::Start(9.0), 3.9, 4.0);
        check(SpanDrag::End(0.0), 3.9, 4.0);
    }

    #[test]
    fn old_projects_load_with_default_parameters() {
        let t: ClipTransition = serde_json::from_str(r#"{"kind":"Circle","duration":1.5}"#).unwrap();
        assert_eq!(t, ClipTransition { duration: 1.5, ..ClipTransition::new(TransitionKind::Circle) });
    }
}
