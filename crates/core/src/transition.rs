//! 同一軌道上相鄰兩段畫面之間的轉場。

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
}

/// 進入某片段時使用的轉場，以兩段交界為中心。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipTransition {
    pub kind: TransitionKind,
    /// 總秒數。
    pub duration: f64,
}

impl ClipTransition {
    pub fn new(kind: TransitionKind) -> Self {
        Self { kind, duration: DEFAULT_LENGTH }
    }
}

/// 某一時間點正在進行的轉場。
pub struct Active<'a> {
    pub from: &'a Clip,
    pub to: &'a Clip,
    pub kind: TransitionKind,
    /// 0（全是前段）～1（全是後段）。
    pub progress: f64,
}

impl Track {
    /// 緊接在 `clip` 前面的片段。
    pub fn previous_adjacent(&self, clip: &Clip) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id != clip.id && (c.end() - clip.start).abs() < ADJACENT_EPS)
    }

    /// `clip` 的轉場實際佔用的時間範圍；沒有轉場或前面沒有相鄰片段時為 None。
    /// 長度不超過兩段中較短者，因此相鄰的轉場不會互相重疊。
    pub fn transition_span(&self, clip: &Clip) -> Option<(f64, f64)> {
        let t = clip.transition?;
        let previous = self.previous_adjacent(clip)?;
        let half = t.duration.clamp(MIN_LENGTH, MAX_LENGTH).min(clip.duration).min(previous.duration) / 2.0;
        Some((clip.start - half, clip.start + half))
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
                kind: to.transition?.kind,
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

/// 往單一灰階淡出。
fn toward(frame: &Frame, level: u8, amount: f32) -> Frame {
    let flat = Frame::filled(frame.width, frame.height, [level, level, level, 255]);
    mask(frame, &flat, |_, _| amount)
}

/// 把兩張同尺寸的完整畫面依進度混合。
pub fn blend(kind: TransitionKind, from: Frame, to: Frame, progress: f64) -> Frame {
    let p = progress.clamp(0.0, 1.0) as f32;
    if (from.width, from.height) != (to.width, to.height) || from.data.is_empty() {
        return if p < 0.5 { from } else { to };
    }
    let (w, h) = (from.width as f32, from.height as f32);
    // 加減速讓位移類轉場較自然。
    let eased = p * p * (3.0 - 2.0 * p);
    // 擦除邊緣的柔化寬度。
    let soft = (w.min(h) * 0.04).max(1.0);
    let edge = |position: f32, length: f32| (eased * (length + soft) - position) / soft;
    match kind {
        TransitionKind::Dissolve => mask(&from, &to, |_, _| p),
        TransitionKind::FadeBlack | TransitionKind::FadeWhite => {
            let level = if kind == TransitionKind::FadeBlack { 0 } else { 255 };
            if p < 0.5 { toward(&from, level, p * 2.0) } else { toward(&to, level, (1.0 - p) * 2.0) }
        }
        TransitionKind::WipeLeft => mask(&from, &to, |x, _| edge(w - x, w)),
        TransitionKind::WipeRight => mask(&from, &to, |x, _| edge(x, w)),
        TransitionKind::WipeUp => mask(&from, &to, |_, y| edge(h - y, h)),
        TransitionKind::Circle => {
            let reach = (w * w + h * h).sqrt() / 2.0;
            mask(&from, &to, |x, y| edge(((x - w / 2.0).powi(2) + (y - h / 2.0).powi(2)).sqrt(), reach))
        }
        TransitionKind::PushLeft | TransitionKind::PushUp => {
            let horizontal = kind == TransitionKind::PushLeft;
            let (width, height) = (from.width as usize, from.height as usize);
            let length = if horizontal { width } else { height };
            let shift = ((eased as f64 * length as f64).round() as usize).min(length);
            let mut out = from.clone();
            out.data.par_chunks_mut(width * 4).enumerate().for_each(|(y, row)| {
                if horizontal {
                    let start = y * width * 4;
                    let kept = (width - shift) * 4;
                    row[..kept].copy_from_slice(&from.data[start + shift * 4..start + width * 4]);
                    row[kept..].copy_from_slice(&to.data[start..start + shift * 4]);
                } else {
                    let (source, sy) = if y + shift < height { (&from, y + shift) } else { (&to, y + shift - height) };
                    row.copy_from_slice(&source.data[sy * width * 4..(sy + 1) * width * 4]);
                }
            });
            out
        }
        TransitionKind::Zoom => {
            let mut out = from;
            let place = Placement {
                cx: w as f64 / 2.0,
                cy: h as f64 / 2.0,
                scale: 0.3 + 0.7 * eased as f64,
                rotation: 0.0,
                opacity: eased as f64,
                wipe: 1.0,
            };
            out.composite(&to, place);
            out
        }
        TransitionKind::Blur => {
            // 中段最模糊，兩端清晰。
            let radius = ((1.0 - (2.0 * p - 1.0).abs()) * w.min(h) * 0.08).round() as usize;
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

    #[test]
    fn every_kind_starts_on_the_old_picture_and_ends_on_the_new() {
        let red = [200, 0, 0, 255];
        let blue = [0, 0, 200, 255];
        for kind in TransitionKind::ALL {
            for (w, h) in [(1, 1), (3, 5), (64, 36)] {
                let frames = || (Frame::filled(w, h, red), Frame::filled(w, h, blue));
                let (a, b) = frames();
                assert_eq!(blend(kind, a, b, 0.0).pixel(w / 2, h / 2), red, "{kind:?}");
                let (a, b) = frames();
                assert_eq!(blend(kind, a, b, 1.0).pixel(w / 2, h / 2), blue, "{kind:?}");
                let (a, b) = frames();
                assert_eq!(blend(kind, a, b, 0.4).data.len(), (w * h * 4) as usize);
            }
        }
    }
}
