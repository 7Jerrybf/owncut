//! 影像特效。每個特效有一個可加關鍵影格的強度值。

use crate::anim::Animated;
use crate::frame::Frame;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EffectKind {
    Brightness,
    Contrast,
    Saturation,
    Hue,
    Temperature,
    Grayscale,
    Sepia,
    Invert,
    Blur,
    Sharpen,
    Vignette,
    Pixelate,
    RgbSplit,
    Glitch,
    Noise,
    Mirror,
    Flip,
    ChromaKey,
}

impl EffectKind {
    pub const ALL: [EffectKind; 18] = [
        EffectKind::Brightness,
        EffectKind::Contrast,
        EffectKind::Saturation,
        EffectKind::Hue,
        EffectKind::Temperature,
        EffectKind::Grayscale,
        EffectKind::Sepia,
        EffectKind::Invert,
        EffectKind::Blur,
        EffectKind::Sharpen,
        EffectKind::Vignette,
        EffectKind::Pixelate,
        EffectKind::RgbSplit,
        EffectKind::Glitch,
        EffectKind::Noise,
        EffectKind::Mirror,
        EffectKind::Flip,
        EffectKind::ChromaKey,
    ];

    pub fn key(self) -> &'static str {
        match self {
            EffectKind::Brightness => "brightness",
            EffectKind::Contrast => "contrast",
            EffectKind::Saturation => "saturation",
            EffectKind::Hue => "hue",
            EffectKind::Temperature => "temperature",
            EffectKind::Grayscale => "grayscale",
            EffectKind::Sepia => "sepia",
            EffectKind::Invert => "invert",
            EffectKind::Blur => "blur",
            EffectKind::Sharpen => "sharpen",
            EffectKind::Vignette => "vignette",
            EffectKind::Pixelate => "pixelate",
            EffectKind::RgbSplit => "rgb_split",
            EffectKind::Glitch => "glitch",
            EffectKind::Noise => "noise",
            EffectKind::Mirror => "mirror",
            EffectKind::Flip => "flip",
            EffectKind::ChromaKey => "chroma_key",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            EffectKind::Brightness => "亮度",
            EffectKind::Contrast => "對比",
            EffectKind::Saturation => "飽和度",
            EffectKind::Hue => "色相",
            EffectKind::Temperature => "色溫",
            EffectKind::Grayscale => "黑白",
            EffectKind::Sepia => "復古棕",
            EffectKind::Invert => "負片",
            EffectKind::Blur => "模糊",
            EffectKind::Sharpen => "銳化",
            EffectKind::Vignette => "暗角",
            EffectKind::Pixelate => "馬賽克",
            EffectKind::RgbSplit => "色彩分離",
            EffectKind::Glitch => "故障風",
            EffectKind::Noise => "膠卷雜訊",
            EffectKind::Mirror => "左右鏡像",
            EffectKind::Flip => "上下翻轉",
            EffectKind::ChromaKey => "綠幕去背",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }

    /// 只有開／關兩種狀態的特效（強度過半即生效）。
    pub fn is_toggle(self) -> bool {
        matches!(self, EffectKind::Mirror | EffectKind::Flip)
    }

    /// (最小值, 最大值, 預設值)
    pub fn range(self) -> (f64, f64, f64) {
        match self {
            EffectKind::Brightness => (-1.0, 1.0, 0.2),
            EffectKind::Contrast => (0.0, 2.0, 1.3),
            EffectKind::Saturation => (0.0, 3.0, 1.5),
            EffectKind::Hue => (-180.0, 180.0, 60.0),
            EffectKind::Temperature => (-1.0, 1.0, 0.3),
            EffectKind::ChromaKey => (0.0, 1.0, 0.35),
            EffectKind::Blur | EffectKind::Sharpen => (0.0, 1.0, 0.3),
            _ => (0.0, 1.0, 1.0),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    pub kind: EffectKind,
    pub amount: Animated,
    /// 綠幕去背的鍵色。
    #[serde(default = "default_key_color")]
    pub color: [u8; 3],
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn default_key_color() -> [u8; 3] {
    [0, 255, 0]
}

fn yes() -> bool {
    true
}

impl Effect {
    pub fn new(kind: EffectKind) -> Self {
        Self { kind, amount: Animated::new(kind.range().2), color: default_key_color(), enabled: true }
    }
}

/// 快速可重現的雜湊雜訊。
fn hash(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn clamp8(v: f32) -> u8 {
    (v + 0.5).clamp(0.0, 255.0) as u8
}

/// 逐像素色彩運算。
fn map_color(frame: &mut Frame, f: impl Fn([f32; 3]) -> [f32; 3] + Sync) {
    frame.data.par_chunks_mut((frame.width as usize * 4).max(4)).for_each(|row| {
        for p in row.chunks_exact_mut(4) {
            let out = f([p[0] as f32, p[1] as f32, p[2] as f32]);
            for c in 0..3 {
                p[c] = clamp8(out[c]);
            }
        }
    });
}

/// 帶座標的逐像素運算。
fn map_xy(frame: &mut Frame, f: impl Fn(usize, usize, &mut [u8]) + Sync) {
    let w = frame.width as usize;
    if w == 0 {
        return;
    }
    frame.data.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            f(x, y, p);
        }
    });
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// `time` 供動態特效（雜訊、故障）使用。
pub fn apply(frame: &mut Frame, effect: &Effect, local_time: f64, time: f64) {
    if !effect.enabled {
        return;
    }
    let (lo, hi, _) = effect.kind.range();
    let a = effect.amount.at(local_time).clamp(lo, hi) as f32;
    let (w, h) = (frame.width as usize, frame.height as usize);
    if w == 0 || h == 0 {
        return;
    }
    let short = w.min(h) as f32;
    let tick = (time * 24.0) as u64;
    match effect.kind {
        EffectKind::Brightness => map_color(frame, |c| c.map(|v| v + a * 255.0)),
        EffectKind::Contrast => map_color(frame, |c| c.map(|v| (v - 128.0) * a + 128.0)),
        EffectKind::Saturation => map_color(frame, |c| mix([luma(c); 3], c, a)),
        EffectKind::Hue => {
            // 繞灰階軸旋轉色彩。
            let (s, co) = a.to_radians().sin_cos();
            let k = (1.0 - co) / 3.0;
            let q = s / 3.0f32.sqrt();
            map_color(frame, |c| {
                [
                    c[0] * (co + k) + c[1] * (k - q) + c[2] * (k + q),
                    c[0] * (k + q) + c[1] * (co + k) + c[2] * (k - q),
                    c[0] * (k - q) + c[1] * (k + q) + c[2] * (co + k),
                ]
            });
        }
        EffectKind::Temperature => map_color(frame, |c| [c[0] + 40.0 * a, c[1] + 8.0 * a, c[2] - 40.0 * a]),
        EffectKind::Grayscale => map_color(frame, |c| mix(c, [luma(c); 3], a)),
        EffectKind::Sepia => map_color(frame, |c| {
            let [r, g, b] = c;
            let s = [
                0.393 * r + 0.769 * g + 0.189 * b,
                0.349 * r + 0.686 * g + 0.168 * b,
                0.272 * r + 0.534 * g + 0.131 * b,
            ];
            mix(c, s, a)
        }),
        EffectKind::Invert => map_color(frame, |c| mix(c, c.map(|v| 255.0 - v), a)),
        EffectKind::Blur => frame.blur((a * short * 0.06).round() as usize),
        EffectKind::Sharpen => {
            let mut soft = frame.clone();
            soft.blur(((short / 360.0).round() as usize).max(2));
            let k = a * 2.5;
            frame.data.par_chunks_mut(4).zip(soft.data.par_chunks(4)).for_each(|(p, s)| {
                for c in 0..3 {
                    p[c] = clamp8(p[c] as f32 + (p[c] as f32 - s[c] as f32) * k);
                }
            });
        }
        EffectKind::Vignette => map_xy(frame, |x, y, p| {
            let dx = (x as f32 + 0.5) / w as f32 - 0.5;
            let dy = (y as f32 + 0.5) / h as f32 - 0.5;
            let d = ((dx * dx + dy * dy).sqrt() / 0.707 - 0.35).max(0.0) / 0.65;
            let gain = 1.0 - a * d * d;
            for c in &mut p[..3] {
                *c = clamp8(*c as f32 * gain);
            }
        }),
        EffectKind::Pixelate => {
            let block = (a * short * 0.05).round() as usize;
            if block > 1 {
                let src = frame.data.clone();
                map_xy(frame, |x, y, p| {
                    let sx = (x / block * block + block / 2).min(w - 1);
                    let sy = (y / block * block + block / 2).min(h - 1);
                    p.copy_from_slice(&src[(sy * w + sx) * 4..(sy * w + sx) * 4 + 4]);
                });
            }
        }
        EffectKind::RgbSplit => {
            let off = (a * w as f32 * 0.015).round() as usize;
            if off > 0 {
                let src = frame.data.clone();
                map_xy(frame, |x, y, p| {
                    p[0] = src[(y * w + (x + off).min(w - 1)) * 4];
                    p[2] = src[(y * w + x.saturating_sub(off)) * 4 + 2];
                });
            }
        }
        EffectKind::Glitch => {
            if a > 0.0 {
                let src = frame.data.clone();
                let band = (h / 24).max(1);
                map_xy(frame, |x, y, p| {
                    let r = hash((y / band) as u64 ^ (tick / 2).wrapping_mul(1009));
                    if (r % 100) as f32 >= a * 35.0 {
                        return;
                    }
                    let max_off = (w as f32 * 0.12 * a) as i64 + 1;
                    let off = ((r >> 8) % (2 * max_off as u64 + 1)) as i64 - max_off;
                    let sx = (x as i64 + off).rem_euclid(w as i64) as usize;
                    let i = (y * w + sx) * 4;
                    let j = (y * w + (sx + w / 100 + 1) % w) * 4;
                    p[0] = src[j];
                    p[1] = src[i + 1];
                    p[2] = src[i + 2];
                    p[3] = src[i + 3];
                });
            }
        }
        EffectKind::Noise => map_xy(frame, |x, y, p| {
            let r = hash((y * w + x) as u64 ^ tick.wrapping_mul(0x1_0000_0001));
            let n = ((r & 0xFF) as f32 - 127.5) * a * 0.5;
            for c in &mut p[..3] {
                *c = clamp8(*c as f32 + n);
            }
        }),
        EffectKind::Mirror => {
            if a >= 0.5 {
                frame.data.par_chunks_mut(w * 4).for_each(|row| {
                    for x in 0..w / 2 {
                        for c in 0..4 {
                            row.swap(x * 4 + c, (w - 1 - x) * 4 + c);
                        }
                    }
                });
            }
        }
        EffectKind::Flip => {
            if a >= 0.5 {
                let src = frame.data.clone();
                frame.data.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                    row.copy_from_slice(&src[(h - 1 - y) * w * 4..(h - y) * w * 4]);
                });
            }
        }
        EffectKind::ChromaKey => {
            // 在色度平面上比較距離，對光影變化較不敏感。
            let chroma = |c: [f32; 3]| {
                let y = luma(c);
                [(c[2] - y) / 1.8556, (c[0] - y) / 1.5748]
            };
            let key = chroma(effect.color.map(|v| v as f32));
            let inner = a * 128.0;
            let soft = 24.0;
            let key_channel = (0..3).max_by_key(|&i| effect.color[i]).unwrap_or(1);
            frame.data.par_chunks_mut(4).for_each(|p| {
                let c = chroma([p[0] as f32, p[1] as f32, p[2] as f32]);
                let d = ((c[0] - key[0]).powi(2) + (c[1] - key[1]).powi(2)).sqrt();
                let keep = ((d - inner) / soft).clamp(0.0, 1.0);
                p[3] = clamp8(p[3] as f32 * keep);
                // 去除邊緣的反光色。
                if keep > 0.0 && d < inner + soft * 3.0 {
                    let other = p[(key_channel + 1) % 3].max(p[(key_channel + 2) % 3]);
                    p[key_channel] = p[key_channel].min(other);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_effect_runs_on_tiny_frames() {
        for kind in EffectKind::ALL {
            for (w, h) in [(1, 1), (3, 5), (64, 36)] {
                let mut f = Frame::filled(w, h, [10, 200, 30, 255]);
                apply(&mut f, &Effect::new(kind), 0.0, 1.23);
                assert_eq!(f.data.len(), (w * h * 4) as usize);
            }
        }
    }

    #[test]
    fn chroma_key_removes_green_keeps_red() {
        let mut green = Frame::filled(2, 2, [10, 240, 20, 255]);
        let mut red = Frame::filled(2, 2, [220, 30, 40, 255]);
        let e = Effect::new(EffectKind::ChromaKey);
        apply(&mut green, &e, 0.0, 0.0);
        apply(&mut red, &e, 0.0, 0.0);
        assert_eq!(green.pixel(0, 0)[3], 0);
        assert_eq!(red.pixel(0, 0)[3], 255);
    }
}
