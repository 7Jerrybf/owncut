//! 影片匯出：自行合成影格，透過管線交給 ffmpeg 編碼（支援 4K 與 NVENC）。
//! 輸出格式由副檔名決定：MP4、MOV、MKV、WebM、GIF，或只輸出聲音的 MP3、WAV。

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
    Vp9,
}

impl Codec {
    pub const ALL: [Codec; 4] = [Codec::H264, Codec::H265, Codec::Av1, Codec::Vp9];

    pub fn label(self) -> &'static str {
        match self {
            Codec::H264 => "H.264",
            Codec::H265 => "H.265 (HEVC)",
            Codec::Av1 => "AV1",
            Codec::Vp9 => "VP9",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.to_ascii_lowercase().as_str() {
            "h264" | "avc" => Some(Codec::H264),
            "h265" | "hevc" => Some(Codec::H265),
            "av1" => Some(Codec::Av1),
            "vp9" => Some(Codec::Vp9),
            _ => None,
        }
    }

    /// 顯示卡編碼器名稱；沒有對應硬體編碼時回傳 None。
    fn nvenc(self) -> Option<&'static str> {
        match self {
            Codec::H264 => Some("h264_nvenc"),
            Codec::H265 => Some("hevc_nvenc"),
            Codec::Av1 => Some("av1_nvenc"),
            Codec::Vp9 => None,
        }
    }

    pub fn has_hardware(self) -> bool {
        self.nvenc().is_some()
    }

    /// 品質估算用：相同畫質下相對於 H.264 的檔案大小。
    fn size_factor(self) -> f64 {
        match self {
            Codec::H264 => 1.0,
            Codec::H265 => 0.65,
            Codec::Vp9 => 0.7,
            Codec::Av1 => 0.55,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Mp4,
    Mov,
    Mkv,
    WebM,
    Gif,
    Mp3,
    Wav,
}

impl Format {
    pub const ALL: [Format; 7] =
        [Format::Mp4, Format::Mov, Format::Mkv, Format::WebM, Format::Gif, Format::Mp3, Format::Wav];

    pub fn extension(self) -> &'static str {
        match self {
            Format::Mp4 => "mp4",
            Format::Mov => "mov",
            Format::Mkv => "mkv",
            Format::WebM => "webm",
            Format::Gif => "gif",
            Format::Mp3 => "mp3",
            Format::Wav => "wav",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Mp4 => "MP4（通用）",
            Format::Mov => "MOV（剪輯軟體）",
            Format::Mkv => "MKV",
            Format::WebM => "WebM（網頁）",
            Format::Gif => "GIF 動圖（無聲）",
            Format::Mp3 => "MP3（只有聲音）",
            Format::Wav => "WAV（無損聲音）",
        }
    }

    /// 依副檔名判斷；不認得的副檔名當成 MP4 類的影片，容器仍由 ffmpeg 依副檔名決定。
    pub fn from_path(path: &Path) -> Self {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        Format::ALL.into_iter().find(|f| f.extension() == ext).unwrap_or(Format::Mp4)
    }

    pub fn has_video(self) -> bool {
        !matches!(self, Format::Mp3 | Format::Wav)
    }

    /// 可選的影片編碼；第一個是預設。GIF 與聲音格式沒有選擇。
    pub fn codecs(self) -> &'static [Codec] {
        match self {
            Format::Mp4 | Format::Mkv => &[Codec::H264, Codec::H265, Codec::Av1, Codec::Vp9],
            Format::Mov => &[Codec::H264, Codec::H265],
            Format::WebM => &[Codec::Vp9, Codec::Av1],
            Format::Gif | Format::Mp3 | Format::Wav => &[],
        }
    }

    pub fn default_codec(self) -> Codec {
        self.codecs().first().copied().unwrap_or(Codec::H264)
    }

    /// 能否指定目標檔案大小。
    pub fn supports_target_size(self) -> bool {
        !self.codecs().is_empty()
    }
}

/// 輸出比例與專案不同時的處理方式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fit {
    /// 完整畫面，空白處補黑邊。
    #[default]
    Pad,
    /// 放大填滿，裁掉超出的部分。
    Crop,
}

impl Fit {
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "pad" => Some(Fit::Pad),
            "crop" => Some(Fit::Crop),
            _ => None,
        }
    }
}

/// 常用平台的一鍵設定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    YouTube,
    YouTube4k,
    Shorts,
    Instagram,
    Discord,
    Gif,
}

impl Platform {
    pub const ALL: [Platform; 6] = [
        Platform::YouTube,
        Platform::YouTube4k,
        Platform::Shorts,
        Platform::Instagram,
        Platform::Discord,
        Platform::Gif,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Platform::YouTube => "youtube",
            Platform::YouTube4k => "youtube4k",
            Platform::Shorts => "shorts",
            Platform::Instagram => "instagram",
            Platform::Discord => "discord",
            Platform::Gif => "gif",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Platform::ALL.into_iter().find(|p| p.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Platform::YouTube => "YouTube 1080p",
            Platform::YouTube4k => "YouTube 4K",
            Platform::Shorts => "Shorts／Reels／TikTok（9:16）",
            Platform::Instagram => "Instagram 貼文（4:5）",
            Platform::Discord => "Discord（10 MB 內）",
            Platform::Gif => "GIF 動圖",
        }
    }

    pub fn format(self) -> Format {
        match self {
            Platform::Gif => Format::Gif,
            _ => Format::Mp4,
        }
    }

    /// 固定的畫面比例；None 表示沿用專案比例。
    pub fn aspect(self) -> Option<(u32, u32)> {
        match self {
            Platform::YouTube | Platform::YouTube4k => Some((16, 9)),
            Platform::Shorts => Some((9, 16)),
            Platform::Instagram => Some((4, 5)),
            Platform::Discord | Platform::Gif => None,
        }
    }

    pub fn short_side(self) -> u32 {
        match self {
            Platform::YouTube4k => 2160,
            Platform::Discord => 720,
            Platform::Gif => 480,
            _ => 1080,
        }
    }

    /// 套用整組設定（輸出路徑與黑邊／裁切方式維持原樣）。
    pub fn apply(self, project: &Project, s: &mut ExportSettings) {
        (s.width, s.height) = match self.aspect() {
            Some(aspect) => size_for_aspect(aspect, self.short_side()),
            None => size_for(project, self.short_side()),
        };
        s.fps = match self {
            Platform::Shorts | Platform::Instagram | Platform::Discord => project.fps.min(30.0),
            Platform::Gif => project.fps.min(GIF_FPS),
            _ => project.fps,
        };
        s.codec = Codec::H264;
        s.quality = match self {
            Platform::YouTube | Platform::YouTube4k => 18,
            _ => 20,
        };
        s.target_mb = (self == Platform::Discord).then_some(10.0);
    }
}

/// GIF 預設影格率。
pub const GIF_FPS: f64 = 15.0;
/// 影片位元率下限（kbps），再低幾乎無法觀看。
const MIN_VIDEO_KBPS: f64 = 100.0;
/// 指定大小時保留給容器與位元率誤差的比例。
const TARGET_MARGIN: f64 = 0.94;
/// 指定大小時最多編碼幾次。
const MAX_ROUNDS: u32 = 3;

/// 解析度預設以短邊表示，直式專案同樣適用。
pub const PRESETS: [(&str, &str, u32); 5] =
    [("4k", "4K (2160p)", 2160), ("1440p", "2K (1440p)", 1440), ("1080p", "Full HD (1080p)", 1080), ("720p", "HD (720p)", 720), ("480p", "SD (480p)", 480)];

/// 依專案長寬比換算出指定短邊的偶數尺寸。
pub fn size_for(project: &Project, short_side: u32) -> (u32, u32) {
    size_for_aspect((project.width, project.height), short_side)
}

/// 依指定比例換算出指定短邊的偶數尺寸。
pub fn size_for_aspect((w, h): (u32, u32), short_side: u32) -> (u32, u32) {
    let (w, h) = (w.max(1) as f64, h.max(1) as f64);
    let k = short_side as f64 / w.min(h);
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).clamp(2, 8192);
    (even(w * k), even(h * k))
}

/// 合成畫面用的尺寸（維持專案比例），以及把它轉成輸出尺寸的 ffmpeg 濾鏡。
fn render_plan(project: &Project, width: u32, height: u32, fit: Fit) -> ((u32, u32), Option<String>) {
    let (pw, ph) = (project.width as f64, project.height as f64);
    let (kx, ky) = (width as f64 / pw, height as f64 / ph);
    // 只差偶數進位時直接合成輸出尺寸。
    if (pw * ky - width as f64).abs() < 2.0 || (ph * kx - height as f64).abs() < 2.0 {
        return ((width, height), None);
    }
    let k = match fit {
        Fit::Pad => kx.min(ky),
        Fit::Crop => kx.max(ky),
    };
    let side = |v: f64, limit: u32| {
        let half = v * k / 2.0;
        match fit {
            Fit::Pad => ((half + 1e-6).floor() as u32 * 2).clamp(2, limit),
            Fit::Crop => ((half - 1e-6).ceil() as u32 * 2).max(limit),
        }
    };
    let size = (side(pw, width), side(ph, height));
    let filter = match fit {
        Fit::Pad => format!("pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=black"),
        Fit::Crop => format!("crop={width}:{height}"),
    };
    (size, Some(filter))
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
    /// 目標檔案大小（MB）；指定時改用固定位元率，忽略 `quality`。
    pub target_mb: Option<f64>,
    /// 聲音位元率（kbps），WAV 不使用。
    pub audio_kbps: u32,
    /// 輸出比例與專案不同時的處理方式。
    pub fit: Fit,
}

impl ExportSettings {
    pub fn new(project: &Project, output: impl Into<PathBuf>, short_side: u32) -> Self {
        let output = output.into();
        let format = Format::from_path(&output);
        let (width, height) = size_for(project, short_side);
        let fps = if format == Format::Gif { project.fps.min(GIF_FPS) } else { project.fps };
        Self {
            output,
            width,
            height,
            fps,
            codec: format.default_codec(),
            hardware: true,
            quality: 20,
            target_mb: None,
            audio_kbps: 192,
            fit: Fit::Pad,
        }
    }

    pub fn format(&self) -> Format {
        Format::from_path(&self.output)
    }

    /// 檢查設定並算出 (影片位元率, 聲音位元率)；影片位元率只在指定大小時有值。
    pub fn bitrates(&self, duration: f64) -> Result<(Option<u32>, u32)> {
        let format = self.format();
        if format.has_video() {
            if self.width < 2 || self.height < 2 || self.width % 2 != 0 || self.height % 2 != 0 {
                bail!("匯出尺寸必須為偶數");
            }
            if !(1.0..=240.0).contains(&self.fps) {
                bail!("影格率需介於 1～240");
            }
        }
        if format == Format::Gif && self.fps > 50.0 {
            bail!("GIF 影格率最高 50");
        }
        if !format.codecs().is_empty() && !format.codecs().contains(&self.codec) {
            let allowed: Vec<_> = format.codecs().iter().map(|c| c.label()).collect();
            bail!("{} 不支援 {}，可用：{}", format.extension(), self.codec.label(), allowed.join("、"));
        }
        let Some(mb) = self.target_mb else { return Ok((None, self.audio_kbps)) };
        if !format.supports_target_size() {
            bail!("指定檔案大小只適用於影片格式");
        }
        if !(mb.is_finite() && mb > 0.0) {
            bail!("目標大小必須大於 0");
        }
        let duration = duration.max(0.1);
        let total = mb * 8000.0 * TARGET_MARGIN / duration;
        // 空間不多時讓出聲音位元率給畫面。
        let audio = match total {
            t if t < 500.0 => self.audio_kbps.min(64),
            t if t < 1200.0 => self.audio_kbps.min(96),
            _ => self.audio_kbps,
        };
        // SVT-AV1 的平均位元率常超出一成左右，先保留空間。
        let accuracy = if self.codec == Codec::Av1 { 0.88 } else { 1.0 };
        let video = (total - audio as f64) * accuracy;
        if video < MIN_VIDEO_KBPS {
            let need = (MIN_VIDEO_KBPS + 64.0) * duration / (8000.0 * TARGET_MARGIN);
            bail!("目標大小太小：這段影片至少需要約 {:.1} MB", need + 0.05);
        }
        Ok((Some(video.min(400_000.0) as u32), audio))
    }

    /// 預估檔案大小（位元組）。指定大小與聲音格式較準；依畫質匯出只是粗估，實際隨畫面內容差很多。
    pub fn estimated_bytes(&self, duration: f64) -> Option<u64> {
        let (video, audio) = self.bitrates(duration).ok()?;
        let pixels = self.width as f64 * self.height as f64 * self.fps * duration;
        let sound = audio as f64 * 125.0 * duration;
        let bytes = match self.format() {
            Format::Wav => SAMPLE_RATE as f64 * 4.0 * duration,
            Format::Mp3 => sound,
            Format::Gif => pixels * 0.25,
            _ => match video {
                Some(v) => v as f64 * 125.0 * duration + sound,
                // CRF 20 的 H.264 約每像素 0.1 位元，每加 6 大小減半。
                None => {
                    let bits = 0.1 * 2f64.powf((20.0 - self.quality as f64) / 6.0) * self.codec.size_factor();
                    pixels * bits / 8.0 + sound
                }
            },
        };
        Some(bytes as u64)
    }
}

/// 實際試編一格，確認顯示卡與驅動支援。
pub fn nvenc_available(codec: Codec) -> bool {
    let Some(name) = codec.nvenc() else { return false };
    ffmpeg::ffmpeg()
        .args(["-f", "lavfi", "-i", "color=black:s=320x240:d=0.1", "-frames:v", "1", "-c:v", name, "-f", "null", "-"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn encoder_args(s: &ExportSettings, hardware: bool, bitrate: Option<u32>) -> Vec<String> {
    let q = s.quality.clamp(0, 51).to_string();
    let mut args: Vec<&str> = match (s.codec, s.codec.nvenc().filter(|_| hardware)) {
        (_, Some(name)) => vec!["-c:v", name, "-preset", "p5", "-rc", "vbr"],
        (Codec::H264, None) => vec!["-c:v", "libx264", "-preset", "medium"],
        (Codec::H265, None) => vec!["-c:v", "libx265", "-preset", "medium", "-x265-params", "log-level=error"],
        (Codec::Av1, None) => vec!["-c:v", "libsvtav1", "-preset", "8"],
        (Codec::Vp9, None) => vec!["-c:v", "libvpx-vp9", "-deadline", "good", "-cpu-used", "4", "-row-mt", "1"],
    };
    let rate = bitrate.map(|k| (format!("{k}k"), format!("{}k", k * 2)));
    let hardware = hardware && s.codec.has_hardware();
    match &rate {
        Some((target, buffer)) => {
            args.extend(["-b:v", target]);
            // SVT-AV1 的平均位元率模式不接受上限設定。
            if hardware || s.codec != Codec::Av1 {
                args.extend(["-maxrate", target, "-bufsize", buffer]);
            }
        }
        None if hardware => args.extend(["-cq", &q, "-b:v", "0"]),
        None if s.codec == Codec::Vp9 => args.extend(["-crf", &q, "-b:v", "0"]),
        None => args.extend(["-crf", &q]),
    }
    let mut args: Vec<String> = args.into_iter().map(String::from).collect();
    if s.codec == Codec::H265 && matches!(s.format(), Format::Mp4 | Format::Mov) {
        args.extend(["-tag:v".into(), "hvc1".into()]);
    }
    args
}

fn audio_args(format: Format, kbps: u32) -> Vec<String> {
    let rate = format!("{kbps}k");
    let args: Vec<&str> = match format {
        Format::Wav => vec!["-c:a", "pcm_s16le"],
        Format::Mp3 => vec!["-c:a", "libmp3lame", "-b:a", &rate],
        Format::WebM => vec!["-c:a", "libopus", "-b:a", &rate],
        _ => vec!["-c:a", "aac", "-b:a", &rate],
    };
    args.into_iter().map(String::from).collect()
}

/// 命令列與腳本共用的文字選項；沒指定的沿用平台預設或一般預設。
#[derive(Clone, Debug, Default)]
pub struct ExportOptions {
    platform: Option<Platform>,
    preset: Option<u32>,
    aspect: Option<(u32, u32)>,
    size: Option<(u32, u32)>,
    fit: Option<Fit>,
    fps: Option<f64>,
    codec: Option<Codec>,
    quality: Option<u32>,
    target_mb: Option<f64>,
}

impl ExportOptions {
    pub const KEYS: [&str; 9] =
        ["platform", "preset", "aspect", "size", "fit", "fps", "codec", "quality", "target_mb"];

    pub fn set(&mut self, key: &str, value: &str) -> Result<()> {
        let pair = |separator: char| -> Option<(u32, u32)> {
            let (a, b) = value.split_once(separator)?;
            let (a, b) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
            (a > 0 && b > 0).then_some((a, b))
        };
        match key {
            "platform" => {
                let keys: Vec<_> = Platform::ALL.iter().map(|p| p.key()).collect();
                self.platform = Some(
                    Platform::from_key(value).with_context(|| format!("未知平台：{value}（{}）", keys.join("、")))?,
                );
            }
            "preset" => {
                let found = PRESETS.into_iter().find(|p| p.0 == value);
                self.preset = Some(found.with_context(|| format!("未知預設：{value}（4k、1440p、1080p、720p、480p）"))?.2);
            }
            "aspect" => self.aspect = Some(pair(':').context("比例格式為 寬:高，例如 9:16")?),
            "size" => self.size = Some(pair('x').context("尺寸格式為 寬x高，例如 1080x1920")?),
            "fit" => self.fit = Some(Fit::from_key(value).context("fit 需為 pad 或 crop")?),
            "fps" => self.fps = Some(value.parse().context("fps 需為數字")?),
            "codec" => self.codec = Some(Codec::from_key(value).context("編碼需為 h264、h265、av1 或 vp9")?),
            "quality" => self.quality = Some(value.parse().context("quality 需為整數")?),
            "target_mb" => self.target_mb = Some(value.parse().context("target_mb 需為數字")?),
            other => bail!("未知的匯出選項：{other}"),
        }
        Ok(())
    }

    pub fn build(&self, project: &Project, output: impl Into<PathBuf>) -> Result<ExportSettings> {
        let mut s = ExportSettings::new(project, output, 1080);
        let format = s.format();
        if let Some(platform) = self.platform {
            if (platform.format() == Format::Gif) != (format == Format::Gif) || !format.has_video() {
                bail!("平台 {} 的輸出檔應為 .{}", platform.key(), platform.format().extension());
            }
            platform.apply(project, &mut s);
            // 平台預設是 H.264；改用其他容器時換成它支援的編碼。
            if !format.codecs().is_empty() && !format.codecs().contains(&s.codec) {
                s.codec = format.default_codec();
            }
        } else if format == Format::Gif {
            (s.width, s.height) = size_for(project, Platform::Gif.short_side());
        }
        if self.preset.is_some() || self.aspect.is_some() {
            let aspect = self.aspect.or_else(|| self.platform.and_then(Platform::aspect));
            let short = self.preset.unwrap_or_else(|| s.width.min(s.height));
            (s.width, s.height) = size_for_aspect(aspect.unwrap_or((project.width, project.height)), short);
        }
        if let Some(size) = self.size {
            (s.width, s.height) = size;
        }
        s.fit = self.fit.unwrap_or(s.fit);
        s.fps = self.fps.unwrap_or(s.fps);
        s.codec = self.codec.unwrap_or(s.codec);
        if let Some(q) = self.quality {
            s.quality = q;
            // 明確指定品質時取代平台預設的目標大小。
            s.target_mb = None;
        }
        s.target_mb = self.target_mb.or(s.target_mb);
        s.bitrates(project.duration())?;
        Ok(s)
    }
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
    let mut attempt = settings.clone();
    for round in 1.. {
        encode(project, &attempt, task)?;
        let (Some(wanted), Some(current)) = (settings.target_mb, attempt.target_mb) else { break };
        let size = std::fs::metadata(&settings.output)?.len() as f64 / 1e6;
        if size <= wanted {
            break;
        }
        // 編碼器沒壓到目標內：依超出的比例調低位元率再編一次。
        if round >= MAX_ROUNDS {
            bail!("檔案為 {size:.1} MB，仍超過目標 {wanted} MB；請降低解析度或加大目標大小（檔案已保留）");
        }
        attempt.target_mb = Some(current * wanted / size * 0.97);
        task.report(0.0, format!("檔案 {size:.1} MB 超過目標，降低位元率重新匯出"));
    }
    task.report(1.0, "匯出完成");
    Ok(())
}

fn encode(project: &Project, settings: &ExportSettings, task: &Task) -> Result<()> {
    let duration = project.duration();
    if duration <= 0.0 {
        bail!("時間軸是空的，沒有可匯出的內容");
    }
    let s = settings;
    let format = s.format();
    let (video_kbps, audio_kbps) = s.bitrates(duration)?;
    // 避免覆寫到時間軸正在使用的素材。
    if let Ok(target) = s.output.canonicalize() {
        let clash = project.clips().filter_map(|c| c.content.path()).any(|p| p.canonicalize().is_ok_and(|p| p == target));
        if clash {
            bail!("輸出路徑是專案使用中的素材，請改用其他檔名");
        }
    }

    let hardware = s.hardware && format.codecs().contains(&s.codec) && nvenc_available(s.codec);
    let audio_file = if format == Format::Gif {
        None
    } else {
        let cache = AudioCache::default();
        cache.preload(project, task)?;
        let stamp = std::time::UNIX_EPOCH.elapsed().map(|d| d.as_nanos()).unwrap_or(0);
        let file = TempFile(std::env::temp_dir().join(format!("owncut-{}-{stamp}.f32", std::process::id())));
        task.report(0.0, "混音中");
        write_audio(project, &cache, duration, &file.0, task)?;
        Some(file)
    };

    // 完成後才改成目標檔名，取消或失敗不會留下壞檔。
    let ext = s.output.extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_string();
    let partial = TempFile(s.output.with_extension(format!("partial.{ext}")));
    let raw_audio = |cmd: &mut std::process::Command, path: &Path| {
        cmd.args(["-f", "f32le", "-ar", &SAMPLE_RATE.to_string(), "-ac", "2", "-i"]).arg(path);
    };

    if !format.has_video() {
        let mut cmd = ffmpeg::ffmpeg();
        cmd.arg("-y");
        if let Some(file) = &audio_file {
            raw_audio(&mut cmd, &file.0);
        }
        cmd.args(audio_args(format, audio_kbps)).arg(&partial.0);
        ffmpeg::run_with_progress(cmd, duration, task, "匯出聲音")?;
        return finish(&partial.0, &s.output);
    }

    let ((render_w, render_h), fit_filter) = render_plan(project, s.width, s.height, s.fit);
    let mut filters: Vec<String> = fit_filter.into_iter().collect();
    filters.push(match format {
        // 每格各自產生色盤，不必把整段影片留在記憶體。
        Format::Gif => "split[a][b];[a]palettegen=stats_mode=single[p];[b][p]paletteuse=new=1:dither=bayer".into(),
        _ => "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p".into(),
    });

    let mut cmd = ffmpeg::ffmpeg();
    cmd.args(["-y", "-f", "rawvideo", "-pix_fmt", "rgba"])
        .args(["-s", &format!("{render_w}x{render_h}"), "-r", &format!("{}", s.fps), "-i", "pipe:0"]);
    if let Some(file) = &audio_file {
        raw_audio(&mut cmd, &file.0);
        cmd.args(["-map", "0:v", "-map", "1:a"]);
    }
    cmd.args(["-vf", &filters.join(",")]);
    if format == Format::Gif {
        cmd.args(["-loop", "0"]);
    } else {
        cmd.args(encoder_args(s, hardware, video_kbps))
            .args(["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"])
            .args(audio_args(format, audio_kbps));
        if matches!(format, Format::Mp4 | Format::Mov) {
            cmd.args(["-movflags", "+faststart"]);
        }
    }
    cmd.arg(&partial.0).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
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
    let encoder = match format {
        Format::Gif => "GIF",
        _ if hardware => "NVENC",
        _ => "CPU",
    };
    let mut failure = None;
    for i in 0..total {
        if task.is_cancelled() {
            failure = Some(anyhow::anyhow!("已取消"));
            break;
        }
        let frame = renderer.render(project, i as f64 / s.fps, render_w, render_h);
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
    finish(&partial.0, &s.output)
}

fn finish(partial: &Path, output: &Path) -> Result<()> {
    std::fs::rename(partial, output).with_context(|| format!("無法寫入 {}", output.display()))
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

    #[test]
    fn other_aspects_pad_or_crop() {
        let p = Project::new(1920, 1080, 30.0);
        assert_eq!(render_plan(&p, 1280, 720, Fit::Pad), ((1280, 720), None));
        assert_eq!(render_plan(&p, 854, 480, Fit::Crop), ((854, 480), None));
        let (size, filter) = render_plan(&p, 1080, 1920, Fit::Pad);
        assert_eq!(size, (1080, 606));
        assert!(filter.unwrap().starts_with("pad=1080:1920"));
        let (size, filter) = render_plan(&p, 1080, 1920, Fit::Crop);
        assert_eq!(size, (3414, 1920));
        assert_eq!(filter.unwrap(), "crop=1080:1920");
    }

    #[test]
    fn target_size_sets_the_bitrate() {
        let p = Project::new(1920, 1080, 30.0);
        let mut s = ExportSettings::new(&p, "a.mp4", 720);
        s.target_mb = Some(10.0);
        let (video, audio) = s.bitrates(60.0).unwrap();
        let total = (video.unwrap() + audio) as f64 * 60.0 / 8000.0;
        assert!(total < 10.0 && total > 9.0, "{total}");
        assert!(s.estimated_bytes(60.0).unwrap() < 10_000_000);
        // 長影片壓不進去時說明至少需要多大。
        assert!(s.bitrates(3600.0).unwrap_err().to_string().contains("至少需要"));
        s.output = "a.gif".into();
        assert!(s.bitrates(60.0).is_err());
    }

    #[test]
    fn format_follows_the_extension() {
        let p = Project::new(1920, 1080, 30.0);
        let webm = ExportSettings::new(&p, "a.WEBM", 720);
        assert_eq!((webm.format(), webm.codec), (Format::WebM, Codec::Vp9));
        assert_eq!(ExportSettings::new(&p, "a.gif", 480).fps, GIF_FPS);
        let mut mov = ExportSettings::new(&p, "a.mov", 720);
        mov.codec = Codec::Vp9;
        assert!(mov.bitrates(1.0).is_err());
    }

    #[test]
    fn platforms_fill_in_settings() {
        let p = Project::new(1920, 1080, 60.0);
        let mut s = ExportSettings::new(&p, "a.mp4", 480);
        Platform::Shorts.apply(&p, &mut s);
        assert_eq!((s.width, s.height, s.fps), (1080, 1920, 30.0));
        Platform::Discord.apply(&p, &mut s);
        assert_eq!((s.width, s.height, s.target_mb), (1280, 720, Some(10.0)));
        Platform::YouTube4k.apply(&p, &mut s);
        assert_eq!((s.width, s.height, s.fps, s.target_mb), (3840, 2160, 60.0, None));
    }
}
