//! 貼上網址下載素材（呼叫 yt-dlp）。

use crate::ffmpeg;
use crate::task::Task;
use anyhow::{Result, bail};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Options {
    /// 最高解析度（高度），None 表示最佳畫質。
    pub max_height: Option<u32>,
    pub audio_only: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { max_height: Some(1080), audio_only: false }
    }
}

pub fn default_dir() -> PathBuf {
    dirs::video_dir().map(|d| d.join("OwnCut")).unwrap_or_else(|| crate::ai::data_dir().join("downloads"))
}

fn validate(url: &str) -> Result<&str> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!("請貼上完整的 http(s) 網址");
    }
    Ok(url)
}

fn has_program(name: &str) -> bool {
    ffmpeg::command(ffmpeg::tool(name)).arg("--version").output().is_ok_and(|o| o.status.success())
}

/// 讓 yt-dlp 更新自己（它會驗證下載的檔案）。網站改版時舊版常無法下載。
pub fn update_yt_dlp(task: &Task) -> Result<String> {
    if !has_program("yt-dlp") {
        bail!("找不到 yt-dlp");
    }
    let mut cmd = ffmpeg::command(ffmpeg::tool("yt-dlp"));
    cmd.env("PYTHONIOENCODING", "utf-8").args(["--encoding", "utf-8", "--ignore-config", "-U"]);
    task.report(-1.0, "檢查 yt-dlp 更新");
    let mut last = String::new();
    ffmpeg::run_streaming(cmd, task, |line| {
        if !line.trim().is_empty() {
            last = line.trim().to_string();
            task.report(-1.0, &last);
        }
    })?;
    task.report(1.0, "yt-dlp 檢查完成");
    Ok(last)
}

/// 下載單一影片，回傳檔案路徑。
pub fn download(url: &str, dir: &Path, options: &Options, task: &Task) -> Result<PathBuf> {
    let url = validate(url)?;
    std::fs::create_dir_all(dir)?;
    let mut cmd = ffmpeg::command(ffmpeg::tool("yt-dlp"));
    cmd.env("PYTHONIOENCODING", "utf-8")
        .args(["--encoding", "utf-8", "--ignore-config", "--no-playlist", "--no-simulate", "--newline", "--progress"])
        .args(["--progress-template", "download:OWNPCT %(progress._percent_str)s|%(progress._speed_str)s"])
        .args(["--print", "after_move:OWNFILE %(filepath)s"])
        .args(["--windows-filenames", "--trim-filenames", "120", "-o", "%(title).80s [%(id)s].%(ext)s"])
        .arg("-P")
        .arg(dir);
    if options.audio_only {
        cmd.args(["-f", "ba/b", "-x", "--audio-format", "m4a"]);
    } else {
        // 優先 mp4／h264，剪輯解碼較快；沒有時退回任何格式。
        let sort = match options.max_height {
            Some(h) => format!("res:{h},vcodec:h264,acodec:m4a"),
            None => "res,fps".to_string(),
        };
        cmd.args(["-f", "bv*+ba/b", "-S", &sort, "--merge-output-format", "mp4"]);
    }
    // 合併影音需要 FFmpeg；不在 PATH 上（例如自動下載的）時要告訴 yt-dlp 位置。
    let found = ffmpeg::tool("ffmpeg");
    if let Some(dir) = found.parent().filter(|d| !d.as_os_str().is_empty()) {
        cmd.arg("--ffmpeg-location").arg(dir);
    }
    // YouTube 需要 JavaScript 執行環境。yt-dlp 只會在 PATH 找 deno，其他位置要指明；
    // 沒有 deno 時改用 node。
    if has_program("deno") {
        let deno = ffmpeg::tool("deno");
        if deno.parent().is_some_and(|d| !d.as_os_str().is_empty()) {
            let mut runtime = std::ffi::OsString::from("deno:");
            runtime.push(deno);
            cmd.arg("--js-runtimes").arg(runtime);
        }
    } else if has_program("node") {
        cmd.args(["--js-runtimes", "node"]);
    }
    cmd.arg("--").arg(url);

    task.report(-1.0, "解析網址中");
    let mut file = None;
    ffmpeg::run_streaming(cmd, task, |line| {
        if let Some(path) = line.strip_prefix("OWNFILE ") {
            file = Some(PathBuf::from(path.trim()));
        } else if let Some(rest) = line.strip_prefix("OWNPCT ") {
            let (pct, speed) = rest.split_once('|').unwrap_or((rest, ""));
            if let Ok(v) = pct.trim().trim_end_matches('%').parse::<f32>() {
                task.report(v / 100.0, format!("下載中 {} {}", pct.trim(), speed.trim()));
            }
        } else if line.starts_with("[Merger]") || line.starts_with("[ExtractAudio]") {
            task.report(-1.0, "合併影音中");
        }
    })?;
    match file {
        Some(f) if f.is_file() => {
            task.report(1.0, "下載完成");
            Ok(f)
        }
        _ => bail!("yt-dlp 沒有回報下載檔案"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_urls() {
        assert!(validate("--exec=calc").is_err());
        assert!(validate("file:///c:/x").is_err());
        assert!(validate("https://a b").is_err());
        assert_eq!(validate(" https://youtu.be/x ").unwrap(), "https://youtu.be/x");
    }
}
