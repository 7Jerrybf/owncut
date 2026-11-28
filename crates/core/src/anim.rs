//! 關鍵影格、緩動曲線，以及入場／出場／循環動畫預設。

use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Easing {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    /// 維持目前值直到下一個關鍵影格。
    Hold,
    Back,
    Bounce,
}

impl Easing {
    pub const ALL: [Easing; 7] = [
        Easing::Linear,
        Easing::EaseIn,
        Easing::EaseOut,
        Easing::EaseInOut,
        Easing::Hold,
        Easing::Back,
        Easing::Bounce,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Easing::Linear => "linear",
            Easing::EaseIn => "ease_in",
            Easing::EaseOut => "ease_out",
            Easing::EaseInOut => "ease_in_out",
            Easing::Hold => "hold",
            Easing::Back => "back",
            Easing::Bounce => "bounce",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Easing::Linear => "線性",
            Easing::EaseIn => "漸快",
            Easing::EaseOut => "漸慢",
            Easing::EaseInOut => "平滑",
            Easing::Hold => "定格",
            Easing::Back => "回彈",
            Easing::Bounce => "彈跳",
        }
    }

    pub fn apply(self, p: f64) -> f64 {
        let p = p.clamp(0.0, 1.0);
        match self {
            Easing::Linear => p,
            Easing::EaseIn => p * p * p,
            Easing::EaseOut => 1.0 - (1.0 - p).powi(3),
            Easing::EaseInOut => {
                if p < 0.5 {
                    4.0 * p * p * p
                } else {
                    1.0 - (-2.0 * p + 2.0).powi(3) / 2.0
                }
            }
            Easing::Hold => {
                if p >= 1.0 { 1.0 } else { 0.0 }
            }
            Easing::Back => {
                let c = 1.70158;
                1.0 + (c + 1.0) * (p - 1.0).powi(3) + c * (p - 1.0).powi(2)
            }
            Easing::Bounce => {
                let (n, d) = (7.5625, 2.75);
                if p < 1.0 / d {
                    n * p * p
                } else if p < 2.0 / d {
                    let q = p - 1.5 / d;
                    n * q * q + 0.75
                } else if p < 2.5 / d {
                    let q = p - 2.25 / d;
                    n * q * q + 0.9375
                } else {
                    let q = p - 2.625 / d;
                    n * q * q + 0.984375
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    /// 相對於片段開頭的秒數。
    pub t: f64,
    pub v: f64,
    /// 從此影格到下一個影格的緩動方式。
    #[serde(default)]
    pub easing: Easing,
}

/// 可加上關鍵影格的數值。沒有關鍵影格時使用 `value`。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Animated {
    pub value: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<Keyframe>,
}

/// 兩個關鍵影格時間差小於此值視為同一個。
pub const KEY_EPS: f64 = 1.0 / 120.0;

impl Animated {
    pub fn new(value: f64) -> Self {
        Self { value, keys: Vec::new() }
    }

    pub fn is_animated(&self) -> bool {
        !self.keys.is_empty()
    }

    pub fn at(&self, t: f64) -> f64 {
        let Some(first) = self.keys.first() else {
            return self.value;
        };
        if t <= first.t {
            return first.v;
        }
        for pair in self.keys.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if t < b.t {
                let p = (t - a.t) / (b.t - a.t).max(1e-9);
                return a.v + (b.v - a.v) * a.easing.apply(p);
            }
        }
        self.keys.last().map(|k| k.v).unwrap_or(self.value)
    }

    pub fn key_index(&self, t: f64) -> Option<usize> {
        self.keys.iter().position(|k| (k.t - t).abs() < KEY_EPS)
    }

    pub fn set_key(&mut self, t: f64, v: f64, easing: Easing) {
        match self.key_index(t) {
            Some(i) => {
                self.keys[i].v = v;
                self.keys[i].easing = easing;
            }
            None => {
                let i = self.keys.partition_point(|k| k.t < t);
                self.keys.insert(i, Keyframe { t, v, easing });
            }
        }
    }

    pub fn remove_key(&mut self, t: f64) {
        if let Some(i) = self.key_index(t) {
            let removed = self.keys.remove(i);
            if self.keys.is_empty() {
                self.value = removed.v;
            }
        }
    }

    /// 介面調整數值：有關鍵影格時寫入目前時間點，否則改固定值。
    pub fn edit(&mut self, t: f64, v: f64) {
        if self.keys.is_empty() {
            self.value = v;
        } else {
            let easing = self.key_index(t).map(|i| self.keys[i].easing).unwrap_or_default();
            self.set_key(t, v, easing);
        }
    }

    /// 將片段在 `at` 秒處切開，回傳 (前半, 後半)。切點數值保持連續。
    pub fn split(&self, at: f64) -> (Animated, Animated) {
        if self.keys.is_empty() {
            return (self.clone(), self.clone());
        }
        let v = self.at(at);
        let easing = self.keys.iter().rev().find(|k| k.t <= at).map(|k| k.easing).unwrap_or_default();
        let mut left = Animated {
            value: self.value,
            keys: self.keys.iter().copied().filter(|k| k.t < at - KEY_EPS).collect(),
        };
        left.set_key(at, v, easing);
        let mut right = Animated {
            value: self.value,
            keys: self
                .keys
                .iter()
                .filter(|k| k.t > at + KEY_EPS)
                .map(|k| Keyframe { t: k.t - at, ..*k })
                .collect(),
        };
        right.set_key(0.0, v, easing);
        (left, right)
    }

    /// 片段開頭被裁掉 `delta` 秒時平移關鍵影格。
    pub fn shift(&mut self, delta: f64) {
        for k in &mut self.keys {
            k.t -= delta;
        }
    }
}

/// 入場與出場動畫。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Transition {
    #[default]
    None,
    Fade,
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    ZoomIn,
    ZoomOut,
    Spin,
    Pop,
    Bounce,
    Wipe,
    Blur,
    Typewriter,
}

impl Transition {
    pub const ALL: [Transition; 14] = [
        Transition::None,
        Transition::Fade,
        Transition::SlideLeft,
        Transition::SlideRight,
        Transition::SlideUp,
        Transition::SlideDown,
        Transition::ZoomIn,
        Transition::ZoomOut,
        Transition::Spin,
        Transition::Pop,
        Transition::Bounce,
        Transition::Wipe,
        Transition::Blur,
        Transition::Typewriter,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Transition::None => "none",
            Transition::Fade => "fade",
            Transition::SlideLeft => "slide_left",
            Transition::SlideRight => "slide_right",
            Transition::SlideUp => "slide_up",
            Transition::SlideDown => "slide_down",
            Transition::ZoomIn => "zoom_in",
            Transition::ZoomOut => "zoom_out",
            Transition::Spin => "spin",
            Transition::Pop => "pop",
            Transition::Bounce => "bounce",
            Transition::Wipe => "wipe",
            Transition::Blur => "blur",
            Transition::Typewriter => "typewriter",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Transition::None => "無",
            Transition::Fade => "淡化",
            Transition::SlideLeft => "向左滑動",
            Transition::SlideRight => "向右滑動",
            Transition::SlideUp => "向上滑動",
            Transition::SlideDown => "向下滑動",
            Transition::ZoomIn => "放大",
            Transition::ZoomOut => "縮小",
            Transition::Spin => "旋轉",
            Transition::Pop => "彈出",
            Transition::Bounce => "彈跳",
            Transition::Wipe => "擦除",
            Transition::Blur => "模糊",
            Transition::Typewriter => "打字機（文字）",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.key() == key)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoopAnim {
    #[default]
    None,
    Pulse,
    Shake,
    Float,
    Spin,
    Swing,
    Blink,
    Jump,
}

impl LoopAnim {
    pub const ALL: [LoopAnim; 8] = [
        LoopAnim::None,
        LoopAnim::Pulse,
        LoopAnim::Shake,
        LoopAnim::Float,
        LoopAnim::Spin,
        LoopAnim::Swing,
        LoopAnim::Blink,
        LoopAnim::Jump,
    ];

    pub fn key(self) -> &'static str {
        match self {
            LoopAnim::None => "none",
            LoopAnim::Pulse => "pulse",
            LoopAnim::Shake => "shake",
            LoopAnim::Float => "float",
            LoopAnim::Spin => "spin",
            LoopAnim::Swing => "swing",
            LoopAnim::Blink => "blink",
            LoopAnim::Jump => "jump",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LoopAnim::None => "無",
            LoopAnim::Pulse => "脈動",
            LoopAnim::Shake => "震動",
            LoopAnim::Float => "漂浮",
            LoopAnim::Spin => "持續旋轉",
            LoopAnim::Swing => "搖擺",
            LoopAnim::Blink => "閃爍",
            LoopAnim::Jump => "跳躍",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.key() == key)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Animations {
    pub enter: Transition,
    pub enter_duration: f64,
    pub exit: Transition,
    pub exit_duration: f64,
    pub looping: LoopAnim,
    /// 一次循環的秒數。
    pub loop_period: f64,
    /// 循環動畫強度，1.0 為預設。
    pub loop_strength: f64,
}

impl Default for Animations {
    fn default() -> Self {
        Self {
            enter: Transition::None,
            enter_duration: 0.5,
            exit: Transition::None,
            exit_duration: 0.5,
            looping: LoopAnim::None,
            loop_period: 1.0,
            loop_strength: 1.0,
        }
    }
}

/// 動畫疊加在片段基本變形之上的修正量。
#[derive(Clone, Copy, Debug)]
pub struct AnimState {
    /// 以畫布寬／高為單位的位移。
    pub dx: f64,
    pub dy: f64,
    pub scale: f64,
    pub rotation: f64,
    pub opacity: f64,
    /// 以畫布短邊為單位的模糊半徑。
    pub blur: f64,
    /// 由左至右顯示的比例。
    pub wipe: f64,
    /// 文字顯示比例（打字機）。
    pub reveal: f64,
}

impl Default for AnimState {
    fn default() -> Self {
        Self { dx: 0.0, dy: 0.0, scale: 1.0, rotation: 0.0, opacity: 1.0, blur: 0.0, wipe: 1.0, reveal: 1.0 }
    }
}

impl Animations {
    /// `t` 為片段內時間，`duration` 為片段長度。
    pub fn evaluate(&self, t: f64, duration: f64) -> AnimState {
        let mut s = AnimState::default();
        if self.enter != Transition::None && self.enter_duration > 0.0 && t < self.enter_duration {
            apply_transition(&mut s, self.enter, t / self.enter_duration, false);
        }
        let remaining = duration - t;
        if self.exit != Transition::None && self.exit_duration > 0.0 && remaining < self.exit_duration {
            apply_transition(&mut s, self.exit, remaining / self.exit_duration, true);
        }
        if self.looping != LoopAnim::None {
            let phase = t / self.loop_period.max(0.05);
            let k = self.loop_strength;
            let wave = (phase * TAU).sin();
            match self.looping {
                LoopAnim::None => {}
                LoopAnim::Pulse => s.scale *= 1.0 + 0.08 * k * wave,
                LoopAnim::Shake => {
                    s.dx += 0.012 * k * (phase * TAU * 7.0).sin();
                    s.dy += 0.008 * k * (phase * TAU * 9.0).cos();
                }
                LoopAnim::Float => s.dy += 0.025 * k * wave,
                LoopAnim::Spin => s.rotation += 360.0 * phase * k,
                LoopAnim::Swing => s.rotation += 12.0 * k * wave,
                LoopAnim::Blink => s.opacity *= 1.0 - (0.5 * k).min(1.0) * (1.0 - (phase * TAU).cos()),
                LoopAnim::Jump => s.dy -= 0.06 * k * (phase * PI).sin().abs(),
            }
        }
        s
    }
}

/// `p`: 0 = 完全離場，1 = 完全就位。出場時移動方向延續（例如「向左滑動」往左離開）。
fn apply_transition(s: &mut AnimState, kind: Transition, p: f64, exiting: bool) {
    let p = p.clamp(0.0, 1.0);
    let q = 1.0 - Easing::EaseOut.apply(p);
    let dir = if exiting { -1.0 } else { 1.0 };
    match kind {
        Transition::None => {}
        Transition::Fade => s.opacity *= p,
        Transition::SlideLeft => s.dx += q * dir,
        Transition::SlideRight => s.dx -= q * dir,
        Transition::SlideUp => s.dy += q * dir,
        Transition::SlideDown => s.dy -= q * dir,
        Transition::ZoomIn => {
            s.scale *= 1.0 - 0.8 * q;
            s.opacity *= p;
        }
        Transition::ZoomOut => {
            s.scale *= 1.0 + 1.2 * q;
            s.opacity *= p;
        }
        Transition::Spin => {
            s.rotation += -180.0 * q * dir;
            s.scale *= 1.0 - 0.7 * q;
            s.opacity *= p;
        }
        Transition::Pop => {
            s.scale *= Easing::Back.apply(p).max(0.0);
            s.opacity *= (p * 3.0).min(1.0);
        }
        Transition::Bounce => {
            s.dy -= 0.6 * (1.0 - Easing::Bounce.apply(p));
            s.opacity *= (p * 4.0).min(1.0);
        }
        Transition::Wipe => s.wipe *= p,
        Transition::Blur => {
            s.blur += 0.05 * q;
            s.opacity *= p;
        }
        Transition::Typewriter => s.reveal *= p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframes_interpolate() {
        let mut a = Animated::new(5.0);
        assert_eq!(a.at(3.0), 5.0);
        a.set_key(2.0, 10.0, Easing::Linear);
        a.set_key(0.0, 0.0, Easing::Linear);
        assert_eq!(a.at(1.0), 5.0);
        assert_eq!(a.at(-1.0), 0.0);
        assert_eq!(a.at(9.0), 10.0);
    }

    #[test]
    fn split_is_continuous() {
        let mut a = Animated::new(0.0);
        a.set_key(0.0, 0.0, Easing::Linear);
        a.set_key(4.0, 8.0, Easing::Linear);
        let (l, r) = a.split(1.0);
        assert!((l.at(1.0) - 2.0).abs() < 1e-9);
        assert!((r.at(0.0) - 2.0).abs() < 1e-9);
        assert!((r.at(3.0) - 8.0).abs() < 1e-9);
    }

    #[test]
    fn enter_and_exit_settle() {
        let anims = Animations { enter: Transition::Fade, exit: Transition::Fade, ..Default::default() };
        assert_eq!(anims.evaluate(0.0, 5.0).opacity, 0.0);
        assert_eq!(anims.evaluate(2.0, 5.0).opacity, 1.0);
        assert!(anims.evaluate(4.99, 5.0).opacity < 0.05);
    }
}
