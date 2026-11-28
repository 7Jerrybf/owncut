//! 影片匯出：自行合成影格，透過管線交給 ffmpeg 編碼（支援 4K 與 NVENC）。

use crate::audio::{self, AudioCache, SAMPLE_RATE};
use crate::compositor::Renderer;
use crate::ffmpeg;
use crate::project::Project;
use crate::task::Task;
use anyhow::{Context, Result, bail};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    H265,
    Av1,
}

impl Codec {
    pub const ALL: [Codec; 3] = [Codec::H264, Codec::H265, Codec::Av1];

    pub fn label(self) -> &'static str {
        match self {
            Codec::H264 => "H.264",
            Codec::H265 => "H.265 (HEVC)",
            Codec::Av1 => "AV1",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.to_ascii_lowercase().as_str() {
            "h264" | "avc" => Some(Codec::H264),
            "h265" | "hevc" => Some(Codec::H265),
            "av1" => Some(Codec::Av1),
            _ => None,
        }
    }
}

/// 解析度預設以短邊表示，直式專案同樣適用。
pub const PRESETS: [(&str, &str, u32); 5] =
    [("4k", "4K (2160p)", 2160), ("1440p", "2K (1440p)", 1440), ("1080p", "Full HD (1080p)", 1080), ("720p", "HD (720p)", 720), ("480p", "SD (480p)", 480)];

/// 依專案長寬比換算出指定短邊的偶數尺寸。
pub fn size_for(project: &Project, short_side: u32) -> (u32, u32) {
    let (w, h) = (project.width as f64, project.height as f64);
    let k = short_side as f64 / w.min(h);
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).clamp(2, 8192);
    (even(w * k), even(h * k))
}

#[derive(Clone, Debug)]
pub struct ExportSettings {
    pub output: PathBuf,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub codec: Codec,
    /// 使用 NVIDIA 硬體編碼（無法使用時自動退回軟體）。
    pub hardware: bool,
    /// 品質參數（CRF／CQ），越小越好。
    pub quality: u32,
}

impl ExportSettings {
    pub fn new(project: &Project, output: impl Into<PathBuf>, short_side: u32) -> Self {
        let (width, height) = size_for(project, short_side);
        Self { output: output.into(), width, height, fps: project.fps, codec: Codec::H264, hardware: true, quality: 20 }
    }
}

fn nvenc_name(codec: Codec) -> &'static str {
    match codec {
        Codec::H264 => "h264_nvenc",
        Codec::H265 => "hevc_nvenc",
        Codec::Av1 => "av1_nvenc",
    }
}

/// 實際試編一格，確認顯示卡與驅動支援。
pub fn nvenc_available(codec: Codec) -> bool {
    ffmpeg::ffmpeg()
        .args(["-f", "lavfi", "-i", "color=black:s=320x240:d=0.1", "-frames:v", "1", "-c:v", nvenc_name(codec), "-f", "null", "-"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn encoder_args(s: &ExportSettings, hardware: bool) -> Vec<String> {
    let q = s.quality.clamp(0, 51).to_string();
    let args: Vec<&str> = match (s.codec, hardware) {
        (c, true) => vec!["-c:v", nvenc_name(c), "-preset", "p5", "-rc", "vbr", "-cq", &q, "-b:v", "0"],
        (Codec::H264, false) => vec!["-c:v", "libx264", "-preset", "medium", "-crf", &q],
        (Codec::H265, false) => vec!["-c:v", "libx265", "-preset", "medium", "-crf", &q, "-x265-params", "log-level=error"],
        (Codec::Av1, false) => vec!["-c:v", "libsvtav1", "-preset", "8", "-crf", &q],
    };
    let mut args: Vec<String> = args.into_iter().map(String::from).collect();
    if s.codec == Codec::H265 {
        args.extend(["-tag:v".into(), "hvc1".into()]);
    }
    args
}

/// 暫存檔離開範圍時刪除。
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_audio(project: &Project, cache: &AudioCache, duration: f64, path: &Path, task: &Task) -> Result<()> {
    let mut out = BufWriter::new(std::fs::File::create(path)?);
    let total = (duration * SAMPLE_RATE as f64).round() as u64;
    let mut done = 0u64;
    let mut block = vec![0f32; SAMPLE_RATE as usize * 2];
    while done < total {
        task.check()?;
        let n = (total - done).min(SAMPLE_RATE as u64) as usize;
        audio::mix(project, cache, done as f64 / SAMPLE_RATE as f64, SAMPLE_RATE, &mut block[..n * 2], true)?;
        for s in &block[..n * 2] {
            out.write_all(&s.to_le_bytes())?;
        }
        done += n as u64;
    }
    out.flush()?;
    Ok(())
}

pub fn export(project: &Project, settings: &ExportSettings, task: &Task) -> Result<()> {
    let duration = project.duration();
    if duration <= 0.0 {
        bail!("時間軸是空的，沒有可匯出的內容");
    }
    let s = settings;
    if s.width < 2 || s.height < 2 || s.width % 2 != 0 || s.height % 2 != 0 || !(1.0..=240.0).contains(&s.fps) {
        bail!("匯出尺寸必須為偶數，影格率需介於 1～240");
    }
    // 避免覆寫到時間軸正在使用的素材。
    if let Ok(target) = s.output.canonicalize() {
        let clash = project.clips().filter_map(|c| c.content.path()).any(|p| p.canonicalize().is_ok_and(|p| p == target));
        if clash {
            bail!("輸出路徑是專案使用中的素材，請改用其他檔名");
        }
    }

    let hardware = s.hardware && nvenc_available(s.codec);
    let cache = AudioCache::default();
    cache.preload(project, task)?;
    let stamp = std::time::UNIX_EPOCH.elapsed().map(|d| d.as_nanos()).unwrap_or(0);
    let audio_file = TempFile(std::env::temp_dir().join(format!("owncut-{}-{stamp}.f32", std::process::id())));
    task.report(0.0, "混音中");
    write_audio(project, &cache, duration, &audio_file.0, task)?;

    // 完成後才改成目標檔名，取消或失敗不會留下壞檔。
    let ext = s.output.extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_string();
    let partial = TempFile(s.output.with_extension(format!("partial.{ext}")));

    let mut cmd = ffmpeg::ffmpeg();
    cmd.args(["-y", "-f", "rawvideo", "-pix_fmt", "rgba"])
        .args(["-s", &format!("{}x{}", s.width, s.height), "-r", &format!("{}", s.fps), "-i", "pipe:0"])
        .args(["-f", "f32le", "-ar", &SAMPLE_RATE.to_string(), "-ac", "2", "-i"])
        .arg(&audio_file.0)
        .args(["-map", "0:v", "-map", "1:a"])
        .args(["-vf", "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p"])
        .args(encoder_args(s, hardware))
        .args(["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"])
        .args(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"])
        .arg(&partial.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().context("無法啟動 ffmpeg")?;
    let mut stdin = child.stdin.take().context("缺少 stdin")?;
    let mut stderr = child.stderr.take().context("缺少 stderr")?;
    let errors = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });

    // 寫入與合成分屬不同執行緒，讓兩邊重疊進行。
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(3);
    let writer = std::thread::spawn(move || -> std::io::Result<()> {
        for frame in rx {
            stdin.write_all(&frame)?;
        }
        Ok(())
    });

    let total = (duration * s.fps - 1e-6).ceil().max(1.0) as u64;
    let mut renderer = Renderer::new();
    let started = Instant::now();
    let encoder = if hardware { "NVENC" } else { "CPU" };
    let mut failure = None;
    for i in 0..total {
        if task.is_cancelled() {
            failure = Some(anyhow::anyhow!("已取消"));
            break;
        }
        let frame = renderer.render(project, i as f64 / s.fps, s.width, s.height);
        // 匯出時任何素材錯誤都應中止，而非默默輸出缺畫面的影片。
        if let Some(e) = renderer.errors.first() {
            failure = Some(anyhow::anyhow!("{e}"));
            break;
        }
        if tx.send(frame.data).is_err() {
            break;
        }
        let speed = (i + 1) as f64 / started.elapsed().as_secs_f64().max(1e-3);
        task.report((i + 1) as f32 / total as f32, format!("匯出中 {}/{total}（{speed:.1} fps，{encoder}）", i + 1));
    }
    drop(tx);
    let write_result = writer.join().map_err(|_| anyhow::anyhow!("寫入執行緒異常結束"))?;
    if failure.is_some() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let log = errors.join().unwrap_or_default();
    if let Some(e) = failure {
        return Err(e);
    }
    if !status.success() {
        bail!("編碼失敗（{status}）\n{}", ffmpeg::tail(&log, 8));
    }
    write_result.context("傳送影格給 ffmpeg 失敗")?;
    std::fs::rename(&partial.0, &s.output).with_context(|| format!("無法寫入 {}", s.output.display()))?;
    task.report(1.0, "匯出完成");
    Ok(())
}

/// 匯出單一影格為圖片（封面、檢查用）。
pub fn snapshot(project: &Project, time: f64, width: u32, height: u32, output: &Path) -> Result<()> {
    let mut renderer = Renderer::new();
    let frame = renderer.render(project, time, width, height);
    if let Some(e) = renderer.errors.first() {
        bail!("{e}");
    }
    image::RgbaImage::from_raw(width, height, frame.data)
        .context("影格大小錯誤")?
        .save(output)
        .with_context(|| format!("無法寫入 {}", output.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_sizes_follow_aspect() {
        assert_eq!(size_for(&Project::new(1920, 1080, 30.0), 2160), (3840, 2160));
        assert_eq!(size_for(&Project::new(1080, 1920, 30.0), 2160), (2160, 3840));
    }
}
