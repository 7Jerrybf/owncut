//! 自動字幕：FFmpeg 內建的 whisper.cpp 濾鏡。
//!
//! 濾鏡自帶的 VAD 會讓辨識慢數十倍，固定長度的緩衝又可能把字切成兩半，
//! 因此這裡自行在安靜處切段，每段補靜音到濾鏡的緩衝長度後一次送入。

use super::{Model, ensure, models_dir};
use crate::ffmpeg;
use crate::srt::{self, Segment};
use crate::task::Task;
use anyhow::{Context, Result, bail};
use std::path::Path;
use zhconv::{Variant, zhconv};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhisperModel {
    Breeze,
    Base,
    Small,
    LargeTurbo,
}

impl WhisperModel {
    pub const ALL: [WhisperModel; 4] =
        [WhisperModel::Breeze, WhisperModel::LargeTurbo, WhisperModel::Small, WhisperModel::Base];

    pub fn label(self) -> &'static str {
        match self {
            WhisperModel::Breeze => "Breeze 台灣中文（1.1 GB）",
            WhisperModel::LargeTurbo => "large 多語言（1.6 GB）",
            WhisperModel::Small => "small（488 MB）",
            WhisperModel::Base => "base 草稿（148 MB）",
        }
    }

    /// 翻譯成英文時實際使用的模型：Breeze 與 turbo 沒有翻譯能力。
    pub fn for_translation(self) -> Self {
        match self {
            WhisperModel::Breeze | WhisperModel::LargeTurbo => WhisperModel::Small,
            other => other,
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "breeze" => Some(WhisperModel::Breeze),
            "base" => Some(WhisperModel::Base),
            "small" => Some(WhisperModel::Small),
            "large" | "large-v3-turbo" => Some(WhisperModel::LargeTurbo),
            _ => None,
        }
    }

    fn model(self) -> Model {
        macro_rules! m {
            ($f:literal, $mb:literal) => {
                Model {
                    file: $f,
                    url: concat!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/", $f),
                    approx_mb: $mb,
                }
            };
        }
        match self {
            // 第三方轉換的 ggml 檔（原模型：MediaTek-Research/Breeze-ASR-25，Apache-2.0）；固定版本。
            WhisperModel::Breeze => Model {
                file: "ggml-breeze-q5_0.bin",
                url: "https://huggingface.co/BRlin/Breeze-ASR-25-ggml/resolve/4ecbcda234ad3ef418670dc721b20c454876cec8/ggml-breeze-q5_0.bin",
                approx_mb: 1080,
            },
            WhisperModel::Base => m!("ggml-base.bin", 148),
            WhisperModel::Small => m!("ggml-small.bin", 488),
            WhisperModel::LargeTurbo => m!("ggml-large-v3-turbo.bin", 1620),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    pub model: WhisperModel,
    /// ISO 語言代碼，或 "auto"。
    pub language: String,
    /// 把中文結果轉為台灣繁體。
    pub traditional: bool,
    /// 翻譯成英文。
    pub translate: bool,
    /// 每段字幕最多字數。
    pub max_chars: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self { model: WhisperModel::Breeze, language: "auto".into(), traditional: true, translate: false, max_chars: 22 }
    }
}

/// whisper 濾鏡的取樣率。
const RATE: usize = 16_000;
/// 濾鏡緩衝長度（秒），每個切段都補滿到這個長度。
const WINDOW: usize = 30;
/// 切點範圍（秒）：在這之間找最安靜的位置。留下至少半秒的補白。
const CUT_MIN: usize = 18;
const CUT_MAX: f64 = 29.5;
/// 能量分析的音框（20 毫秒）。
const FRAME: usize = RATE / 50;
/// 低於此均方根值視為靜音（約 -50 dBFS）。
const SILENCE: f32 = 0.0032;

/// 辨識素材 `[start, start+duration)` 的語音。時間相對於 `start`。
pub fn transcribe(path: &Path, start: f64, duration: f64, options: &Options, task: &Task) -> Result<Vec<Segment>> {
    let lang = options.language.trim();
    // 此字串會進入 ffmpeg 濾鏡描述，只接受語言代碼。
    if lang.is_empty() || lang.len() > 8 || !lang.chars().all(|c| c.is_ascii_alphabetic()) {
        bail!("語言代碼格式錯誤：{lang}");
    }
    let chosen = if options.translate { options.model.for_translation() } else { options.model };
    let model = chosen.model();
    ensure(&model, task)?;
    task.check()?;

    let dir = models_dir();
    let job = format!("job-{}-{}", std::process::id(), std::time::UNIX_EPOCH.elapsed()?.as_nanos());
    let (decoded, windows, output) = (format!("{job}.pcm"), format!("{job}.win"), format!("{job}.srt"));
    let result = (|| -> Result<Option<(Vec<Chunk>, Vec<f32>, String)>> {
        task.report(-1.0, "讀取聲音");
        let mut cmd = ffmpeg::ffmpeg();
        cmd.args(["-ss", &format!("{start:.3}"), "-t", &format!("{duration:.3}")])
            .arg("-i")
            .arg(std::path::absolute(path)?)
            .args(["-vn", "-ac", "1", "-ar", &RATE.to_string(), "-f", "s16le"])
            .arg(dir.join(&decoded));
        ffmpeg::run_streaming(cmd, task, |_| {})?;
        let samples: Vec<i16> = std::fs::read(dir.join(&decoded))?
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        let energy = energy(&samples);
        let chunks = plan_chunks(&energy, samples.len());
        if chunks.is_empty() {
            return Ok(None);
        }
        let mut padded = Vec::with_capacity(chunks.len() * WINDOW * RATE * 2);
        for (i, c) in chunks.iter().enumerate() {
            padded.extend(samples[c.from..c.to].iter().flat_map(|s| s.to_le_bytes()));
            padded.resize((i + 1) * WINDOW * RATE * 2, 0);
        }
        std::fs::write(dir.join(&windows), padded)?;

        // 在模型目錄執行並使用相對路徑，避開濾鏡字串的 Windows 路徑跳脫問題。
        let filter = filter(model.file, lang, &output, options.translate);
        let mut cmd = ffmpeg::ffmpeg();
        cmd.current_dir(&dir)
            .args(["-f", "s16le", "-ar", &RATE.to_string(), "-ac", "1", "-i", &windows])
            .args(["-af", &filter, "-f", "null", "-"]);
        ffmpeg::run_with_progress(cmd, (chunks.len() * WINDOW) as f64, task, "語音辨識中")?;
        let text = std::fs::read_to_string(dir.join(&output)).context("沒有產生字幕檔")?;
        Ok(Some((chunks, energy, text)))
    })();
    for file in [&decoded, &windows, &output] {
        let _ = std::fs::remove_file(dir.join(file));
    }
    let Some((chunks, energy, text)) = result? else { return Ok(Vec::new()) };

    let mut segments = restore_times(srt::parse(&text)?, &chunks, &energy);
    for s in &mut segments {
        let t = s.text.replace('\n', " ").trim().to_string();
        let is_chinese = !options.translate && t.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
        let is_japanese = t.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c));
        s.text = if is_chinese && !is_japanese {
            let t = full_width_punctuation(&t);
            // Breeze 本身就輸出台灣用語，不再做詞彙轉換。
            if options.traditional && chosen != WhisperModel::Breeze { zhconv(&t, Variant::ZhTW) } else { t }
        } else {
            t
        };
    }
    segments.retain(|s| !s.text.is_empty() && s.start < duration);
    for s in &mut segments {
        s.end = s.end.min(duration);
    }
    segments.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut segments = split_long(segments, options.max_chars.max(8));
    // 切段後可能把逗號留在句尾。
    for s in &mut segments {
        s.text = s.text.trim_end_matches(['，', '、']).to_string();
    }
    segments.retain(|s| !s.text.is_empty());
    Ok(segments)
}

/// ffmpeg 濾鏡描述。固定每個音框 0.1 秒，讓緩衝剛好在切段邊界送出。
fn filter(model: &str, language: &str, output: &str, translate: bool) -> String {
    // FFmpeg 的 translate 選項只要出現就會連帶關掉 GPU（慢數十倍），
    // 所以只在需要時加入，並在它之後重新開啟 GPU。
    let translate = if translate { ":translate=true:use_gpu=true" } else { "" };
    format!(
        "asetnsamples=n={},whisper=model={model}:language={language}:queue={WINDOW}:format=srt:destination={output}{translate}",
        RATE / 10
    )
}

/// 送進辨識器的一段聲音（取樣位置）。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Chunk {
    from: usize,
    to: usize,
}

/// 每個音框的均方根值（0～1）。
fn energy(samples: &[i16]) -> Vec<f32> {
    samples
        .chunks(FRAME)
        .map(|f| (f.iter().map(|&s| (s as f32 / 32768.0).powi(2)).sum::<f32>() / f.len() as f32).sqrt())
        .collect()
}

/// 把聲音切成不超過緩衝長度的段落，切點選在最安靜的地方；整段靜音的部分略過。
fn plan_chunks(energy: &[f32], samples: usize) -> Vec<Chunk> {
    let max = (CUT_MAX * RATE as f64) as usize / FRAME;
    let min = CUT_MIN * RATE / FRAME;
    // 以 0.3 秒的平均能量找停頓，避免切在字中間的瞬間低點。
    const SPAN: usize = 15;
    let mut chunks = Vec::new();
    let mut from = 0;
    while from < energy.len() {
        let to = if energy.len() - from <= max {
            energy.len()
        } else {
            let quiet = |at: usize| energy[at - SPAN / 2..=at + SPAN / 2].iter().sum::<f32>();
            (from + min..from + max - SPAN / 2)
                .min_by(|&a, &b| quiet(a).total_cmp(&quiet(b)))
                .unwrap_or(from + max)
        };
        // 靜音段落送進辨識器容易產生不存在的字幕。
        if energy[from..to].iter().any(|&e| e >= SILENCE) {
            chunks.push(Chunk { from: from * FRAME, to: (to * FRAME).min(samples) });
        }
        from = to;
    }
    chunks
}

/// 把辨識器的時間換回原始聲音的時間，並去掉段落頭尾的靜音。
fn restore_times(segments: Vec<Segment>, chunks: &[Chunk], energy: &[f32]) -> Vec<Segment> {
    let seconds = |sample: usize| sample as f64 / RATE as f64;
    let loud = |t: f64| energy.get((t * RATE as f64) as usize / FRAME).is_some_and(|&e| e >= SILENCE);
    let step = FRAME as f64 / RATE as f64;
    segments
        .into_iter()
        .filter_map(|mut s| {
            let index = ((s.start + 0.01) / WINDOW as f64).floor().max(0.0) as usize;
            let chunk = chunks.get(index)?;
            let (from, to) = (seconds(chunk.from), seconds(chunk.to));
            let offset = from - (index * WINDOW) as f64;
            // 起點落在補白裡的是憑空產生的內容。
            if s.start + offset >= to {
                return None;
            }
            let mut start = (s.start + offset).max(from);
            let mut end = (s.end + offset).min(to);
            while start + 0.2 < end && !loud(start) {
                start += step;
            }
            while start + 0.2 < end && !loud(end - step) {
                end -= step;
            }
            s.start = start;
            s.end = end;
            Some(s)
        })
        .collect()
}

/// whisper 的中文常夾帶半形標點；轉成全形並去掉句尾逗號。數字中的符號保留。
fn full_width_punctuation(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let digit = |i: Option<usize>| i.and_then(|i| chars.get(i)).is_some_and(char::is_ascii_digit);
    let converted: String = chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            if digit(i.checked_sub(1)) && digit(Some(i + 1)) {
                return c;
            }
            match c {
                ',' => '，',
                '?' => '？',
                '!' => '！',
                ':' => '：',
                ';' => '；',
                other => other,
            }
        })
        .collect();
    converted.trim_end_matches(['，', '、']).to_string()
}

/// 過長的段落依標點／空白切分，時間按字數比例分配。
pub fn split_long(segments: Vec<Segment>, max_chars: usize) -> Vec<Segment> {
    let mut out = Vec::new();
    for seg in segments {
        // 英文字母較窄，半形字算半個字。
        let width = |c: char| if c.is_ascii() { 1 } else { 2 };
        let limit = max_chars * 2;
        if seg.text.chars().map(width).sum::<usize>() <= limit {
            out.push(seg);
            continue;
        }
        let mut parts: Vec<String> = Vec::new();
        let mut rest: Vec<char> = seg.text.chars().collect();
        while rest.iter().map(|&c| width(c)).sum::<usize>() > limit {
            let mut acc = 0;
            let mut hard = 0;
            for (i, &c) in rest.iter().enumerate() {
                acc += width(c);
                if acc > limit {
                    break;
                }
                hard = i + 1;
            }
            let soft = rest[..hard]
                .iter()
                .rposition(|&c| "，。！？、；,.!?; ".contains(c))
                .map(|i| i + 1)
                .filter(|&i| i >= hard / 3);
            // 沒有標點時，中文直接切，英文仍盡量切在空白。
            let cut = soft.unwrap_or(hard).max(1);
            let head: String = rest.drain(..cut).collect();
            parts.push(head.trim().to_string());
        }
        parts.push(rest.into_iter().collect::<String>().trim().to_string());
        parts.retain(|p| !p.is_empty());
        let total: usize = parts.iter().map(|p| p.chars().count()).sum();
        let mut t = seg.start;
        let span = seg.end - seg.start;
        for p in parts {
            let d = span * p.chars().count() as f64 / total.max(1) as f64;
            out.push(Segment { start: t, end: t + d, text: p });
            t += d;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_punctuation() {
        assert_eq!(full_width_punctuation("你好,售價 1,000 元?好,"), "你好，售價 1,000 元？好");
    }

    /// 產生能量序列：`quiet` 內的秒數是靜音。
    fn track(seconds: usize, quiet: &[(f64, f64)]) -> Vec<f32> {
        (0..seconds * 50)
            .map(|i| if quiet.iter().any(|&(a, b)| (a..b).contains(&(i as f64 / 50.0))) { 0.0 } else { 0.2 })
            .collect()
    }

    #[test]
    fn cuts_in_pauses_and_skips_silence() {
        let energy = track(100, &[(24.0, 25.0), (50.0, 90.0)]);
        let chunks = plan_chunks(&energy, 100 * RATE);
        assert!(chunks.iter().all(|c| c.to - c.from <= (CUT_MAX * RATE as f64) as usize));
        let first = chunks[0].to as f64 / RATE as f64;
        assert!((24.0..25.0).contains(&first), "{first}");
        // 全靜音的區段不送辨識。
        assert!(!chunks.iter().any(|c| c.from >= 55 * RATE && c.to <= 85 * RATE));
        assert_eq!(chunks.last().unwrap().to, 100 * RATE);
        assert!(plan_chunks(&track(5, &[(0.0, 5.0)]), 5 * RATE).is_empty());
    }

    #[test]
    fn restores_original_times() {
        let energy = track(60, &[(0.0, 1.0), (24.0, 26.0)]);
        let chunks = [Chunk { from: 0, to: 25 * RATE }, Chunk { from: 25 * RATE, to: 50 * RATE }];
        let seg = |start, end| Segment { start, end, text: "字".into() };
        let out = restore_times(vec![seg(0.0, 3.0), seg(30.0, 33.0), seg(56.0, 58.0)], &chunks, &energy);
        // 第三段落在第二段的補白中。
        assert_eq!(out.len(), 2);
        assert!((out[0].start - 1.0).abs() < 0.05 && (out[0].end - 3.0).abs() < 1e-9);
        assert!((out[1].start - 26.0).abs() < 0.05 && (out[1].end - 28.0).abs() < 1e-9);
    }

    #[test]
    fn filter_keeps_gpu_enabled() {
        assert!(!filter("m.bin", "zh", "o.srt", false).contains("translate"));
        assert!(filter("m.bin", "zh", "o.srt", true).ends_with("translate=true:use_gpu=true"));
    }

    #[test]
    fn splits_long_segments() {
        let seg = Segment { start: 0.0, end: 10.0, text: "今天天氣很好，我們一起去公園散步，然後再去吃晚餐".into() };
        let out = split_long(vec![seg.clone()], 10);
        assert!(out.len() >= 2);
        assert!(out.iter().all(|s| s.text.chars().count() <= 10));
        assert!((out.last().unwrap().end - 10.0).abs() < 1e-9);
        assert_eq!(out.iter().map(|s| s.text.clone()).collect::<String>(), seg.text);
    }
}
