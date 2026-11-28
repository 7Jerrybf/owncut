//! 背景移除：產生灰階遮罩，原素材不會被修改。
//! - 人像：Robust Video Matting（含時間記憶，邊緣穩定）
//! - 一般物體：U²-Net（逐格顯著物偵測）

use super::{RVM, U2NETP, ensure, generated_path, session};
use crate::ffmpeg;
use crate::project::Matte;
use crate::task::Task;
use anyhow::{Context, Result, bail};
use ort::session::Session;
use ort::value::{Tensor, TensorRef};
use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatteModel {
    Person,
    General,
}

impl MatteModel {
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "person" => Some(MatteModel::Person),
            "general" => Some(MatteModel::General),
            _ => None,
        }
    }
}

/// 遮罩長邊上限；合成時會放大到素材尺寸。
const MAX_SIDE: u32 = 1280;

enum Engine {
    Rvm { session: Session, state: Vec<(Vec<i64>, Vec<f32>)> },
    U2net { session: Session },
}

impl Engine {
    fn new(kind: MatteModel, gpu: bool, task: &Task) -> Result<Self> {
        Ok(match kind {
            MatteModel::Person => Engine::Rvm {
                session: session(&ensure(&RVM, task)?, gpu)?,
                state: vec![(vec![1, 1, 1, 1], vec![0.0]); 4],
            },
            MatteModel::General => Engine::U2net { session: session(&ensure(&U2NETP, task)?, gpu)? },
        })
    }

    /// 輸入 RGB 影格，回傳同尺寸的 alpha。
    fn run(&mut self, rgb: &[u8], w: usize, h: usize) -> Result<Vec<u8>> {
        match self {
            Engine::Rvm { session, state } => {
                let mut src = vec![0f32; 3 * w * h];
                for (i, p) in rgb.chunks_exact(3).enumerate() {
                    for c in 0..3 {
                        src[c * w * h + i] = p[c] as f32 / 255.0;
                    }
                }
                let ratio = [(512.0 / w.max(h) as f32).min(1.0)];
                let r: Vec<Tensor<f32>> = state
                    .iter()
                    .map(|(shape, data)| Tensor::from_array((shape.clone(), data.clone())))
                    .collect::<ort::Result<_>>()?;
                let mut r = r.into_iter();
                let mut next = || r.next().context("缺少遞迴狀態");
                let outputs = session.run(ort::inputs![
                    "src" => TensorRef::from_array_view(([1usize, 3, h, w], &src[..]))?,
                    "r1i" => next()?,
                    "r2i" => next()?,
                    "r3i" => next()?,
                    "r4i" => next()?,
                    "downsample_ratio" => TensorRef::from_array_view(([1usize], &ratio[..]))?,
                ])?;
                for (i, slot) in state.iter_mut().enumerate() {
                    let (shape, data) = outputs[format!("r{}o", i + 1).as_str()].try_extract_tensor::<f32>()?;
                    *slot = (shape.to_vec(), data.to_vec());
                }
                let (_, alpha) = outputs["pha"].try_extract_tensor::<f32>()?;
                if alpha.len() != w * h {
                    bail!("模型輸出尺寸不符");
                }
                Ok(alpha.iter().map(|&a| (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8).collect())
            }
            Engine::U2net { session } => {
                const S: usize = 320;
                let img = image::RgbImage::from_raw(w as u32, h as u32, rgb.to_vec()).context("影格大小錯誤")?;
                let small = image::imageops::resize(&img, S as u32, S as u32, image::imageops::FilterType::Triangle);
                let peak = small.as_raw().iter().copied().max().unwrap_or(255).max(1) as f32;
                let (mean, std) = ([0.485, 0.456, 0.406], [0.229, 0.224, 0.225]);
                let mut src = vec![0f32; 3 * S * S];
                for (i, p) in small.as_raw().chunks_exact(3).enumerate() {
                    for c in 0..3 {
                        src[c * S * S + i] = (p[c] as f32 / peak - mean[c]) / std[c];
                    }
                }
                let tensor = TensorRef::from_array_view(([1usize, 3, S, S], &src[..]))?;
                let outputs = session.run(ort::inputs![tensor])?;
                let (_, out) = outputs[0].try_extract_tensor::<f32>()?;
                if out.len() < S * S {
                    bail!("模型輸出尺寸不符");
                }
                let out = &out[..S * S];
                let lo = out.iter().copied().fold(f32::MAX, f32::min);
                let hi = out.iter().copied().fold(f32::MIN, f32::max);
                let range = (hi - lo).max(1e-6);
                let mask: Vec<u8> = out.iter().map(|v| ((v - lo) / range * 255.0) as u8).collect();
                let mask = image::GrayImage::from_raw(S as u32, S as u32, mask).context("遮罩大小錯誤")?;
                Ok(image::imageops::resize(&mask, w as u32, h as u32, image::imageops::FilterType::Triangle).into_raw())
            }
        }
    }
}

fn matte_size(w: u32, h: u32) -> (u32, u32) {
    let k = (MAX_SIDE as f64 / w.max(h) as f64).min(1.0);
    let even = |v: u32| (((v as f64 * k) / 2.0).round() as u32 * 2).max(2);
    (even(w), even(h))
}

/// 為素材 `[start, start+duration)` 產生遮罩。圖片忽略時間參數。
pub fn remove_background(
    source: &Path,
    start: f64,
    duration: f64,
    kind: MatteModel,
    gpu: bool,
    task: &Task,
) -> Result<Matte> {
    let info = ffmpeg::probe(source)?;
    if !info.has_video {
        bail!("素材沒有影像");
    }
    let mut engine = Engine::new(kind, gpu, task)?;
    if info.is_image {
        task.report(0.0, "移除背景中");
        let img = image::open(source)?.to_rgb8();
        let (w, h) = matte_size(img.width(), img.height());
        let img = image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle);
        let mut alpha = Vec::new();
        // RVM 需要數次迭代讓遞迴狀態穩定。
        let passes = if kind == MatteModel::Person { 4 } else { 1 };
        for _ in 0..passes {
            alpha = engine.run(img.as_raw(), w as usize, h as usize)?;
        }
        let path = generated_path("matte", "png")?;
        image::GrayImage::from_raw(w, h, alpha).context("遮罩大小錯誤")?.save(&path)?;
        return Ok(Matte { path, source_offset: 0.0, enabled: true });
    }

    let (w, h) = matte_size(info.width, info.height);
    let fps = if info.fps > 1.0 { info.fps.min(60.0) } else { 30.0 };
    let total = (duration * fps).ceil().max(1.0) as u64;
    let path = generated_path("matte", "mp4")?;

    let mut decoder = ffmpeg::ffmpeg()
        .args(["-ss", &format!("{start:.6}"), "-t", &format!("{duration:.6}"), "-i"])
        .arg(source)
        .args(["-an", "-vf", &format!("fps={fps:.6},scale={w}:{h}"), "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("無法啟動 ffmpeg")?;
    let mut encoder = ffmpeg::ffmpeg()
        .args(["-y", "-f", "rawvideo", "-pix_fmt", "gray", "-s", &format!("{w}x{h}"), "-r", &format!("{fps:.6}")])
        .args(["-i", "pipe:0", "-c:v", "libx264", "-preset", "veryfast", "-crf", "12", "-pix_fmt", "yuv420p"])
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("無法啟動 ffmpeg")?;

    let result = (|| -> Result<u64> {
        let mut input = decoder.stdout.take().context("缺少 stdout")?;
        let mut output = encoder.stdin.take().context("缺少 stdin")?;
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        let mut frames = 0;
        while input.read_exact(&mut rgb).is_ok() {
            task.check()?;
            let alpha = engine.run(&rgb, w as usize, h as usize)?;
            output.write_all(&alpha)?;
            frames += 1;
            task.report((frames as f32 / total as f32).min(1.0), format!("移除背景中 {frames}/{total}"));
        }
        Ok(frames)
    })();
    if result.is_err() {
        let _ = decoder.kill();
        let _ = encoder.kill();
    }
    let _ = decoder.wait();
    let status = encoder.wait()?;
    match result {
        Ok(frames) if frames > 0 && status.success() => Ok(Matte { path, source_offset: start, enabled: true }),
        other => {
            let _ = std::fs::remove_file(&path);
            other?;
            bail!("無法產生遮罩影片")
        }
    }
}
