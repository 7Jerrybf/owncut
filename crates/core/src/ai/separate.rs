//! 人聲／伴奏分離：MDX-Net (UVR Voc_FT) ONNX 模型。

use super::{MDX_VOCAL, ensure, generated_path, session};
use crate::ffmpeg;
use crate::task::Task;
use anyhow::{Context, Result, bail};
use ort::value::TensorRef;
use rustfft::{Fft, FftPlanner, num_complex::Complex32};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

// 以下參數必須與模型訓練時一致。
const RATE: u32 = 44_100;
const N_FFT: usize = 7680;
const HOP: usize = 1024;
const DIM_F: usize = 3072;
const DIM_T: usize = 256;
const CHUNK: usize = HOP * (DIM_T - 1);
const TRIM: usize = N_FFT / 2;
const GEN: usize = CHUNK - 2 * TRIM;
const COMPENSATE: f32 = 1.021;

struct Stft {
    window: Vec<f32>,
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
}

impl Stft {
    fn new() -> Self {
        let window = (0..N_FFT)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N_FFT as f32).cos())
            .collect();
        let mut planner = FftPlanner::new();
        Self { window, forward: planner.plan_fft_forward(N_FFT), inverse: planner.plan_fft_inverse(N_FFT) }
    }

    /// 寫入 `[實部, 虛部]` 兩個 DIM_F×DIM_T 平面（置中、鏡射補邊）。
    fn forward(&self, wave: &[f32], re: &mut [f32], im: &mut [f32]) {
        let n = wave.len() as isize;
        let reflect = |mut i: isize| {
            if i < 0 {
                i = -i;
            }
            if i >= n {
                i = 2 * (n - 1) - i;
            }
            wave[i as usize]
        };
        let mut buf = vec![Complex32::default(); N_FFT];
        for t in 0..DIM_T {
            let start = (t * HOP) as isize - (N_FFT / 2) as isize;
            for (i, b) in buf.iter_mut().enumerate() {
                *b = Complex32::new(reflect(start + i as isize) * self.window[i], 0.0);
            }
            self.forward.process(&mut buf);
            for f in 0..DIM_F {
                re[f * DIM_T + t] = buf[f].re;
                im[f * DIM_T + t] = buf[f].im;
            }
        }
    }

    fn inverse(&self, re: &[f32], im: &[f32]) -> Vec<f32> {
        let len = CHUNK + N_FFT;
        let mut out = vec![0f32; len];
        let mut norm = vec![0f32; len];
        let mut buf = vec![Complex32::default(); N_FFT];
        for t in 0..DIM_T {
            buf.fill(Complex32::default());
            for f in 0..DIM_F {
                buf[f] = Complex32::new(re[f * DIM_T + t], im[f * DIM_T + t]);
                // 實數訊號的共軛對稱。
                if f > 0 {
                    buf[N_FFT - f] = buf[f].conj();
                }
            }
            self.inverse.process(&mut buf);
            let start = t * HOP;
            for i in 0..N_FFT {
                let w = self.window[i];
                out[start + i] += buf[i].re / N_FFT as f32 * w;
                norm[start + i] += w * w;
            }
        }
        (N_FFT / 2..N_FFT / 2 + CHUNK).map(|i| out[i] / norm[i].max(1e-8)).collect()
    }
}

fn write_wav(path: &Path, left: &[f32], right: &[f32]) -> Result<()> {
    let data_len = u32::try_from(left.len() * 4).context("音訊太長，無法寫成 WAV")?;
    let mut w = BufWriter::new(std::fs::File::create(path)?);
    w.write_all(b"RIFF")?;
    w.write_all(&(36 + data_len).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&16u32.to_le_bytes())?;
    w.write_all(&1u16.to_le_bytes())?;
    w.write_all(&2u16.to_le_bytes())?;
    w.write_all(&RATE.to_le_bytes())?;
    w.write_all(&(RATE * 4).to_le_bytes())?;
    w.write_all(&4u16.to_le_bytes())?;
    w.write_all(&16u16.to_le_bytes())?;
    w.write_all(b"data")?;
    w.write_all(&data_len.to_le_bytes())?;
    for (l, r) in left.iter().zip(right) {
        for s in [l, r] {
            w.write_all(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())?;
        }
    }
    w.flush()?;
    Ok(())
}

pub struct Stems {
    pub vocals: PathBuf,
    pub instrumental: PathBuf,
}

/// 分離整個素材的聲音，輸出兩個與原素材等長的 WAV。
pub fn separate(source: &Path, gpu: bool, task: &Task) -> Result<Stems> {
    let model = ensure(&MDX_VOCAL, task)?;
    task.report(0.0, "讀取音訊");
    let pcm = ffmpeg::decode_audio(source, RATE, 1.0)?;
    let n = pcm.len() / 2;
    if n == 0 {
        bail!("素材沒有聲音");
    }
    let pad = GEN - n % GEN;
    let channels: Vec<Vec<f32>> = (0..2)
        .map(|c| {
            let mut v = vec![0f32; TRIM + n + pad + TRIM];
            for i in 0..n {
                v[TRIM + i] = pcm[i * 2 + c] as f32 / 32768.0;
            }
            v
        })
        .collect();

    task.report(0.0, "載入分離模型");
    let mut session = session(&model, gpu)?;
    let stft = Stft::new();
    let mut vocals = [Vec::with_capacity(n + pad), Vec::with_capacity(n + pad)];
    let plane = DIM_F * DIM_T;
    let mut input = vec![0f32; 4 * plane];
    let chunks = (n + pad) / GEN;
    for k in 0..chunks {
        task.check()?;
        task.report(k as f32 / chunks as f32, "分離人聲中");
        let offset = k * GEN;
        for c in 0..2 {
            let (re, im) = input[c * 2 * plane..(c * 2 + 2) * plane].split_at_mut(plane);
            stft.forward(&channels[c][offset..offset + CHUNK], re, im);
        }
        // 模型訓練時最低 3 個頻帶固定為零。
        for p in input.chunks_mut(plane) {
            p[..3 * DIM_T].fill(0.0);
        }
        let tensor = TensorRef::from_array_view(([1usize, 4, DIM_F, DIM_T], &input[..]))?;
        let outputs = session.run(ort::inputs![tensor])?;
        let (_, spec) = outputs[0].try_extract_tensor::<f32>()?;
        if spec.len() != 4 * plane {
            bail!("模型輸出尺寸不符");
        }
        for c in 0..2 {
            let wave = stft.inverse(&spec[c * 2 * plane..(c * 2 + 1) * plane], &spec[(c * 2 + 1) * plane..(c * 2 + 2) * plane]);
            vocals[c].extend(wave[TRIM..CHUNK - TRIM].iter().map(|v| v * COMPENSATE));
        }
    }
    for v in &mut vocals {
        v.truncate(n);
    }
    let instrumental: Vec<Vec<f32>> =
        (0..2).map(|c| (0..n).map(|i| channels[c][TRIM + i] - vocals[c][i]).collect()).collect();
    let stems = Stems { vocals: generated_path("vocals", "wav")?, instrumental: generated_path("instrumental", "wav")? };
    write_wav(&stems.vocals, &vocals[0], &vocals[1])?;
    write_wav(&stems.instrumental, &instrumental[0], &instrumental[1])?;
    task.report(1.0, "分離完成");
    Ok(stems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stft_roundtrip() {
        let stft = Stft::new();
        let wave: Vec<f32> = (0..CHUNK).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        let (mut re, mut im) = (vec![0.0; DIM_F * DIM_T], vec![0.0; DIM_F * DIM_T]);
        stft.forward(&wave, &mut re, &mut im);
        let back = stft.inverse(&re, &im);
        let err = wave.iter().zip(&back).skip(TRIM).take(GEN).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 1e-3, "誤差 {err}");
    }
}
