//! 自動字幕：FFmpeg 內建的 whisper.cpp 濾鏡。

use super::{Model, SILERO_VAD, ensure, models_dir};
use crate::ffmpeg;
use crate::srt::{self, Segment};
use crate::task::Task;
use anyhow::{Context, Result, bail};
use std::path::Path;
use zhconv::{Variant, zhconv};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhisperModel {
    Base,
    Small,
    LargeTurbo,
}

impl WhisperModel {
    pub const ALL: [WhisperModel; 3] = [WhisperModel::Base, WhisperModel::Small, WhisperModel::LargeTurbo];

    pub fn label(self) -> &'static str {
        match self {
            WhisperModel::Base => "base（148 MB，快）",
            WhisperModel::Small => "small（488 MB，均衡）",
            WhisperModel::LargeTurbo => "large-v3-turbo（1.6 GB，最準）",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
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
        Self { model: WhisperModel::Base, language: "auto".into(), traditional: true, translate: false, max_chars: 22 }
    }
}

/// 辨識素材 `[start, start+duration)` 的語音。時間相對於 `start`。
pub fn transcribe(path: &Path, start: f64, duration: f64, options: &Options, task: &Task) -> Result<Vec<Segment>> {
    let lang = options.language.trim();
    // 此字串會進入 ffmpeg 濾鏡描述，只接受語言代碼。
    if lang.is_empty() || lang.len() > 8 || !lang.chars().all(|c| c.is_ascii_alphabetic()) {
        bail!("語言代碼格式錯誤：{lang}");
    }
    let model = options.model.model();
    ensure(&model, task)?;
    // VAD 可改善斷句；下載失敗時不影響辨識。
    let vad = ensure(&SILERO_VAD, task).is_ok();
    task.check()?;

    let dir = models_dir();
    let output = format!("job-{}-{}.srt", std::process::id(), std::time::UNIX_EPOCH.elapsed()?.as_nanos());
    // 在模型目錄執行並使用相對路徑，避開濾鏡字串的 Windows 路徑跳脫問題。
    let mut filter = format!(
        "whisper=model={}:language={lang}:queue=20:format=srt:destination={output}:translate={}",
        model.file, options.translate
    );
    if vad {
        filter.push_str(&format!(":vad_model={}", SILERO_VAD.file));
    }
    let absolute = std::path::absolute(path)?;
    let mut cmd = ffmpeg::ffmpeg();
    cmd.current_dir(&dir)
        .args(["-ss", &format!("{start:.3}"), "-t", &format!("{duration:.3}")])
        .arg("-i")
        .arg(&absolute)
        .args(["-vn", "-af", &filter, "-f", "null", "-"]);
    let result = ffmpeg::run_with_progress(cmd, duration, task, "語音辨識中");
    let srt_path = dir.join(&output);
    let text = std::fs::read_to_string(&srt_path);
    let _ = std::fs::remove_file(&srt_path);
    result?;
    let text = text.context("沒有產生字幕檔")?;

    let mut segments = srt::parse(&text)?;
    for s in &mut segments {
        let t = s.text.replace('\n', " ").trim().to_string();
        let is_chinese = !options.translate && t.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
        let is_japanese = t.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c));
        s.text = if is_chinese && !is_japanese {
            let t = full_width_punctuation(&t);
            if options.traditional { zhconv(&t, Variant::ZhTW) } else { t }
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
