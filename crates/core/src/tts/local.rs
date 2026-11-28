//! 本機語音：Breeze2-VITS（MediaTek Research），輸入為注音符號序列。
//! 模型卡沒有標示授權條款，散布或商用前請向原作者確認。

use super::text::Lexicon;
use crate::ai::{Model, ensure, generated_path, session};
use crate::task::Task;
use anyhow::{Context, Result, bail};
use ort::value::TensorRef;
use std::path::Path;

macro_rules! model {
    ($file:literal, $remote:literal, $mb:literal) => {
        Model {
            file: $file,
            url: concat!(
                "https://huggingface.co/MediaTek-Research/Breeze2-VITS-onnx/resolve/4592eb1dc4222707c7a6482d3df4bc263c441041/",
                $remote
            ),
            approx_mb: $mb,
        }
    };
}

const NETWORK: Model = model!("breeze2-vits.onnx", "breeze2-vits.onnx", 121);
const LEXICON: Model = model!("breeze2-lexicon.txt", "lexicon.txt", 3);
const TOKENS: Model = model!("breeze2-tokens.txt", "tokens.txt", 1);

const SAMPLE_RATE: u32 = 22_050;
/// 句子之間的停頓秒數。
const SENTENCE_GAP: f64 = 0.22;
/// 換行（段落）之間的基本停頓秒數。
const LINE_GAP: f64 = 0.45;

pub(super) fn synthesize(text: &str, rate: i32, pause: f64, task: &Task) -> Result<std::path::PathBuf> {
    let network = ensure(&NETWORK, task)?;
    let lexicon = std::fs::read_to_string(ensure(&LEXICON, task)?)?;
    let tokens = std::fs::read_to_string(ensure(&TOKENS, task)?)?;
    let lexicon = Lexicon::new(&lexicon, &tokens)?;
    let lines = lexicon.encode(text);
    let total: usize = lines.iter().map(Vec::len).sum();
    if total == 0 {
        bail!("本機語音只能朗讀中文、數字與英文字母，這段文字沒有可朗讀的內容");
    }
    task.report(-1.0, "載入語音模型");
    // 模型很小且輸入長度不固定，CPU 即可。
    let mut session = session(&network, false)?;
    // 語速：每增加 10 快一倍。
    let length = [2f32.powf(-rate as f32 / 10.0)];
    let silence = |seconds: f64| vec![0.0f32; (seconds * SAMPLE_RATE as f64) as usize];

    let mut audio = Vec::new();
    let mut done = 0;
    for (l, line) in lines.iter().enumerate() {
        if l > 0 {
            audio.extend(silence(LINE_GAP + pause));
        }
        for (s, ids) in line.iter().enumerate() {
            task.check()?;
            task.report(done as f32 / total as f32, "產生語音中");
            if s > 0 {
                audio.extend(silence(SENTENCE_GAP));
            }
            let n = ids.len();
            let x = TensorRef::from_array_view(([1usize, n], ids.as_slice()))?;
            let x_length = [n as i64];
            let (noise, noise_w, speaker) = ([0.667f32], [0.8f32], [0i64]);
            let outputs = session.run(ort::inputs![
                "x" => x,
                "x_length" => TensorRef::from_array_view(([1usize], &x_length[..]))?,
                "noise_scale" => TensorRef::from_array_view(([1usize], &noise[..]))?,
                "length_scale" => TensorRef::from_array_view(([1usize], &length[..]))?,
                "noise_scale_w" => TensorRef::from_array_view(([1usize], &noise_w[..]))?,
                "sid" => TensorRef::from_array_view(([1usize], &speaker[..]))?,
            ])?;
            let (_, samples) = outputs[0].try_extract_tensor::<f32>().context("語音模型輸出格式不符")?;
            audio.extend_from_slice(samples);
            done += 1;
        }
    }
    normalize(&mut audio);
    let out = generated_path("tts", "wav")?;
    write_wav(&out, &audio)?;
    Ok(out)
}

/// 模型輸出偏小聲，放大到固定峰值（約 -3 dBFS）。
fn normalize(samples: &mut [f32]) {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak > 1e-4 {
        samples.iter_mut().for_each(|s| *s *= 0.7 / peak);
    }
}

/// 單聲道 16 位元 WAV。
fn write_wav(path: &Path, samples: &[f32]) -> Result<()> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend((36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // PCM
    out.extend(1u16.to_le_bytes()); // 聲道
    out.extend(SAMPLE_RATE.to_le_bytes());
    out.extend((SAMPLE_RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend(data.to_le_bytes());
    out.extend(samples.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()));
    Ok(std::fs::write(path, out)?)
}
