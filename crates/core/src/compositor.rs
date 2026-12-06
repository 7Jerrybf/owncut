//! 依時間把所有軌道合成一張影格。預覽與匯出使用同一條路徑。

use crate::effects::{self, Effect};
use crate::ffmpeg::VideoDecoder;
use crate::frame::{Frame, Placement};
use crate::project::{Clip, Content, Project, TrackKind};
use crate::text;
use crate::transition;
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 解碼器閒置超過此影格數就關閉。
const DECODER_IDLE_LIMIT: u64 = 90;
const CACHE_LIMIT: usize = 64;

#[derive(Default)]
pub struct Renderer {
    /// (片段 id, 是否為遮罩)
    decoders: HashMap<(u64, bool), (VideoDecoder, u64)>,
    images: HashMap<(PathBuf, u32, u32), Arc<Frame>>,
    texts: HashMap<String, Arc<Frame>>,
    counter: u64,
    /// 最近一次合成中無法繪製的片段與原因。
    pub errors: Vec<String>,
    /// 最近一次合成各片段在縮放 1.0 時佔畫布寬高的比例（介面畫外框用）。
    pub bounds: HashMap<u64, (f64, f64)>,
    /// 互動預覽用：解碼尺寸分級，拖曳縮放時不必每次重啟解碼器。匯出保持精確尺寸。
    pub stable_decode: bool,
}

fn even_min(v: f64) -> u32 {
    (v.round() as u32).clamp(2, 8192)
}

impl Renderer {
    pub fn new() -> Self {
        Self::default()
    }

    /// 在 `width`×`height` 合成時間 `t`。版面以比例計算，任何解析度結果一致。
    pub fn render(&mut self, project: &Project, t: f64, width: u32, height: u32) -> Frame {
        self.counter += 1;
        self.errors.clear();
        self.bounds.clear();
        let [r, g, b] = project.background;
        let mut canvas = Frame::filled(width, height, [r, g, b, 255]);
        for track in project.tracks.iter().filter(|t| t.kind == TrackKind::Video && !t.hidden) {
            if let Some(active) = track.transition_at(t) {
                // 前後兩段各自疊在下層畫面上，再把兩張完整畫面混合。
                let mut from = canvas.clone();
                self.draw_or_report(project, active.from, t, &mut from);
                self.draw_or_report(project, active.to, t, &mut canvas);
                canvas = transition::blend(&active.transition, from, canvas, active.progress);
                continue;
            }
            for clip in track.clips.iter().filter(|c| c.contains(t) && c.content.is_visual()) {
                self.draw_or_report(project, clip, t, &mut canvas);
            }
        }
        let counter = self.counter;
        self.decoders.retain(|_, (_, used)| counter - *used <= DECODER_IDLE_LIMIT);
        canvas
    }

    fn draw_or_report(&mut self, project: &Project, clip: &Clip, t: f64, canvas: &mut Frame) {
        if let Err(e) = self.draw(project, clip, t, canvas) {
            self.errors.push(format!("{}：{e:#}", clip.name));
        }
    }

    fn draw(&mut self, project: &Project, clip: &Clip, t: f64, canvas: &mut Frame) -> Result<()> {
        // 轉場期間會畫到片段範圍外，動畫停在頭尾。
        let local = (t - clip.start).clamp(0.0, (clip.duration - 1e-6).max(0.0));
        let anim = clip.animations.evaluate(local, clip.duration);
        let tr = &clip.transform;
        let scale = tr.scale.at(local).max(0.0) * anim.scale;
        let opacity = tr.opacity.at(local).clamp(0.0, 1.0) * anim.opacity;
        let stretch = tr.stretch.at(local).max(0.0);
        if stretch <= 1e-3 || scale <= 1e-4 || opacity <= 1e-3 || anim.wipe <= 0.0 {
            return Ok(());
        }
        let (w, h) = (canvas.width as f64, canvas.height as f64);
        // 解碼尺寸取整段最大縮放，避免縮放動畫過程中不斷重啟解碼器。
        let mut peak = tr.scale.keys.iter().map(|k| k.v).reduce(f64::max).unwrap_or(tr.scale.value).max(0.05);
        // 向上拉伸時高度會超過等比例的大小，解碼尺寸要跟著加大。
        let tallest = tr.stretch.keys.iter().map(|k| k.v).reduce(f64::max).unwrap_or(tr.stretch.value);
        peak *= tallest.max(1.0);
        if self.stable_decode {
            // 取 2 的次方（至少 0.25）。
            peak = peak.max(0.25).log2().ceil().exp2();
        }

        // `layer_scale`：圖層像素到畫布像素。
        let (layer, layer_scale): (Arc<Frame>, f64) = match &clip.content {
            Content::Video { path, width: sw, height: sh, .. } => {
                let fit = (w / *sw as f64).min(h / *sh as f64);
                let decode = (fit * peak).min(1.0f64.max(fit));
                let (dw, dh) = (even_min(*sw as f64 * decode), even_min(*sh as f64 * decode));
                let rate = project.fps / clip.speed;
                // 轉場需要範圍外的素材畫面；素材不足時解碼器停在首格或末格。
                let source_time = (clip.source_in + (t - clip.start) * clip.speed).max(0.0);
                let mut frame = self.decode((clip.id, false), path, dw, dh, rate, source_time)?;
                if let Some(m) = clip.matte.as_ref().filter(|m| m.enabled) {
                    let mt = source_time - m.source_offset;
                    let mask = self.decode((clip.id, true), &m.path, dw, dh, rate, mt)?;
                    apply_matte(&mut frame, &mask);
                }
                (Arc::new(frame), *sw as f64 * fit / dw as f64)
            }
            Content::Image { path, width: sw, height: sh } => {
                let fit = (w / *sw as f64).min(h / *sh as f64);
                let decode = (fit * peak).min(1.0f64.max(fit));
                let (dw, dh) = (even_min(*sw as f64 * decode), even_min(*sh as f64 * decode));
                let mut frame = self.image(path, dw, dh)?;
                if let Some(m) = clip.matte.as_ref().filter(|m| m.enabled) {
                    let mask = self.image(&m.path, dw, dh)?;
                    apply_matte(Arc::make_mut(&mut frame), &mask);
                }
                (frame, *sw as f64 * fit / dw as f64)
            }
            Content::Text(style) => {
                // 放大的文字直接以較大字級繪製，保持銳利。
                let raster = peak.clamp(1.0, 4.0);
                // 字級與換行寬度都相對於點陣化畫布，放大後換行位置不變。
                let (rw, rh) = ((w * raster) as u32, (h * raster) as u32);
                let cache_key = format!("{rw}x{rh}:{:.3}:{style:?}", anim.reveal);
                let frame = match self.texts.get(&cache_key) {
                    Some(f) => f.clone(),
                    None => {
                        let f = Arc::new(text::render(style, rw, rh, anim.reveal)?);
                        if self.texts.len() >= CACHE_LIMIT {
                            self.texts.clear();
                        }
                        self.texts.insert(cache_key, f.clone());
                        f
                    }
                };
                (frame, 1.0 / raster)
            }
            Content::Solid { color } => (Arc::new(Frame::filled(canvas.width, canvas.height, *color)), 1.0),
            Content::Audio { .. } => return Ok(()),
        };

        let mut layer = layer;
        let active: Vec<&Effect> = clip.effects.iter().filter(|e| e.enabled).collect();
        if !active.is_empty() || anim.blur > 0.0 {
            let f = Arc::make_mut(&mut layer);
            for e in active {
                effects::apply(f, e, local, t);
            }
            if anim.blur > 0.0 {
                let radius = anim.blur * w.min(h) / layer_scale.max(1e-3);
                f.blur(radius.round() as usize);
            }
        }

        self.bounds.insert(clip.id, (layer.width as f64 * layer_scale / w, layer.height as f64 * layer_scale / h));
        let final_scale = layer_scale * scale;
        let mut cx = w / 2.0 + (tr.x.at(local) + anim.dx) * w;
        let mut cy = h / 2.0 + (tr.y.at(local) + anim.dy) * h;
        let rotation = tr.rotation.at(local) + anim.rotation;
        if rotation == 0.0 && (final_scale - 1.0).abs() < 1e-3 && (stretch - 1.0).abs() < 1e-3 {
            // 靜止圖層對齊整數像素，畫面較銳利。
            cx = (cx - layer.width as f64 / 2.0).round() + layer.width as f64 / 2.0;
            cy = (cy - layer.height as f64 / 2.0).round() + layer.height as f64 / 2.0;
        }
        let snapped = if (final_scale - 1.0).abs() < 1e-3 { 1.0 } else { final_scale };
        canvas.composite(&layer, Placement { cx, cy, scale: snapped, stretch, rotation, opacity, wipe: anim.wipe });
        Ok(())
    }

    fn decode(&mut self, key: (u64, bool), path: &Path, w: u32, h: u32, rate: f64, time: f64) -> Result<Frame> {
        let counter = self.counter;
        let entry = self.decoders.entry(key).or_insert_with(|| (VideoDecoder::new(path, w, h, rate), counter));
        if !entry.0.matches(path, w, h, rate) {
            entry.0 = VideoDecoder::new(path, w, h, rate);
        }
        entry.1 = counter;
        entry.0.frame_at(time).cloned()
    }

    fn image(&mut self, path: &Path, w: u32, h: u32) -> Result<Arc<Frame>> {
        let key = (path.to_path_buf(), w, h);
        if let Some(f) = self.images.get(&key) {
            return Ok(f.clone());
        }
        let img = image::open(path).with_context(|| format!("無法開啟圖片 {}", path.display()))?;
        let img = img.resize_exact(w, h, image::imageops::FilterType::Triangle).to_rgba8();
        let frame = Arc::new(Frame { width: w, height: h, data: img.into_raw() });
        if self.images.len() >= CACHE_LIMIT {
            self.images.clear();
        }
        self.images.insert(key, frame.clone());
        Ok(frame)
    }
}

/// 以遮罩亮度乘上透明度。
fn apply_matte(frame: &mut Frame, mask: &Frame) {
    for (p, m) in frame.data.chunks_exact_mut(4).zip(mask.data.chunks_exact(4)) {
        p[3] = ((p[3] as u32 * m[0] as u32 + 127) / 255) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Transition;

    #[test]
    fn solid_clip_with_fade() {
        let mut p = Project::new(64, 36, 30.0);
        let mut clip = Clip::new("red", Content::Solid { color: [255, 0, 0, 255] }, 0.0, 2.0);
        clip.animations.enter = Transition::Fade;
        clip.animations.enter_duration = 1.0;
        p.add_clip(clip);
        let mut r = Renderer::new();
        assert_eq!(r.render(&p, 0.0, 64, 36).pixel(32, 18), [0, 0, 0, 255]);
        let mid = r.render(&p, 0.5, 64, 36).pixel(32, 18);
        assert!(mid[0] > 100 && mid[0] < 255);
        assert_eq!(r.render(&p, 1.5, 64, 36).pixel(32, 18), [255, 0, 0, 255]);
        assert_eq!(r.render(&p, 2.0, 64, 36).pixel(32, 18), [0, 0, 0, 255]);
        assert!(r.errors.is_empty());
    }

    #[test]
    fn transition_blends_adjacent_clips_around_the_cut() {
        use crate::transition::{ClipTransition, TransitionKind};
        let mut p = Project::new(64, 36, 30.0);
        p.add_clip(Clip::new("r", Content::Solid { color: [200, 0, 0, 255] }, 0.0, 2.0));
        let mut blue = Clip::new("b", Content::Solid { color: [0, 0, 200, 255] }, 2.0, 2.0);
        blue.transition = Some(ClipTransition { duration: 1.0, ..ClipTransition::new(TransitionKind::Dissolve) });
        p.add_clip(blue);
        let mut r = Renderer::new();
        let mut at = |t: f64| r.render(&p, t, 64, 36).pixel(5, 5);
        assert_eq!(at(1.4), [200, 0, 0, 255]);
        assert_eq!(at(2.0), [100, 0, 100, 255]);
        assert!(at(1.75)[0] > at(2.25)[0]);
        assert_eq!(at(2.6), [0, 0, 200, 255]);
    }

    #[test]
    fn upper_track_covers_lower() {
        let mut p = Project::new(64, 36, 30.0);
        p.add_clip(Clip::new("r", Content::Solid { color: [255, 0, 0, 255] }, 0.0, 1.0));
        p.add_clip(Clip::new("b", Content::Solid { color: [0, 0, 255, 255] }, 0.0, 1.0));
        assert_eq!(Renderer::new().render(&p, 0.1, 64, 36).pixel(1, 1), [0, 0, 255, 255]);
    }
}
