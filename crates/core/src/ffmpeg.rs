//! 外部工具（ffmpeg／ffprobe／yt-dlp）的尋找、執行與解碼。

use crate::frame::Frame;
use crate::task::Task;
use anyhow::{Context, Result, bail};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// 尋找工具：環境變數 `OWNCUT_<NAME>` → 執行檔同目錄 → 自動下載的依賴 → PATH。
pub fn tool(name: &str) -> PathBuf {
    let env = format!("OWNCUT_{}", name.to_ascii_uppercase().replace('-', "_"));
    if let Some(p) = std::env::var_os(env) {
        return PathBuf::from(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        let beside = exe.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        if beside.exists() {
            return beside;
        }
    }
    for dir in [crate::setup::ffmpeg_dir(), crate::setup::deno_dir()] {
        let downloaded = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        if downloaded.exists() {
            return downloaded;
        }
    }
    PathBuf::from(name)
}

/// 建立子行程指令；Windows 上不彈出主控台視窗。
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut cmd = Command::new(program);
    cmd.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub fn ffmpeg() -> Command {
    let mut cmd = command(tool("ffmpeg"));
    cmd.args(["-hide_banner", "-nostdin", "-v", "error"]);
    cmd
}

/// 保留輸出最後幾行供錯誤訊息使用。
pub fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// 執行子行程，逐行回報 stdout，可取消。失敗時附上 stderr 結尾。
pub fn run_streaming(mut cmd: Command, task: &Task, mut on_line: impl FnMut(&str)) -> Result<()> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().with_context(|| format!("無法啟動 {program}，請確認已安裝並在 PATH 中"))?;

    let stdout = child.stdout.take().context("缺少 stdout")?;
    let mut stderr = child.stderr.take().context("缺少 stderr")?;
    let (tx, rx) = mpsc::channel::<String>();
    let out_thread = std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut buf = Vec::new();
        while reader.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
            let _ = tx.send(String::from_utf8_lossy(&buf).trim_end().to_string());
            buf.clear();
        }
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });

    loop {
        if task.is_cancelled() {
            kill_tree(&mut child);
            bail!("已取消");
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => on_line(&line),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = child.wait()?;
    let _ = out_thread.join();
    let err = err_thread.join().unwrap_or_default();
    if !status.success() {
        bail!("{program} 執行失敗（{status}）\n{}", tail(&err, 8));
    }
    Ok(())
}

/// 連同子行程一起結束（yt-dlp 會再啟動 ffmpeg）。
fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        let _ = command("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// 執行 ffmpeg 並依 `duration` 換算進度。`cmd` 需已包含輸出路徑。
pub fn run_with_progress(mut cmd: Command, duration: f64, task: &Task, label: &str) -> Result<()> {
    cmd.args(["-progress", "pipe:1", "-nostats"]);
    task.report(0.0, label);
    run_streaming(cmd, task, |line| {
        if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.parse::<f64>().ok()) {
            if duration > 0.0 {
                task.report((us / 1e6 / duration).clamp(0.0, 1.0) as f32, label);
            }
        }
    })
}

#[derive(Clone, Debug, Default)]
pub struct MediaInfo {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub has_video: bool,
    pub has_audio: bool,
    pub is_image: bool,
}

pub fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "bmp" | "webp"))
}

fn parse_rate(s: &str) -> f64 {
    match s.split_once('/') {
        Some((a, b)) => {
            let (a, b): (f64, f64) = (a.parse().unwrap_or(0.0), b.parse().unwrap_or(0.0));
            if b > 0.0 { a / b } else { 0.0 }
        }
        None => s.parse().unwrap_or(0.0),
    }
}

pub fn probe(path: &Path) -> Result<MediaInfo> {
    if !path.is_file() {
        bail!("找不到檔案：{}", path.display());
    }
    if is_image_path(path) {
        let (width, height) = image::image_dimensions(path).context("無法讀取圖片")?;
        return Ok(MediaInfo { width, height, has_video: true, is_image: true, ..Default::default() });
    }
    let out = command(tool("ffprobe"))
        .args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams"])
        .arg(path)
        .output()
        .context("無法啟動 ffprobe，請確認已安裝 FFmpeg")?;
    if !out.status.success() {
        bail!("無法分析媒體檔：{}", tail(&String::from_utf8_lossy(&out.stderr), 4));
    }
    let json: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let num = |v: &serde_json::Value| v.as_str().and_then(|s| s.parse::<f64>().ok());
    let mut info = MediaInfo { duration: num(&json["format"]["duration"]).unwrap_or(0.0), ..Default::default() };
    for s in json["streams"].as_array().into_iter().flatten() {
        match s["codec_type"].as_str() {
            // 封面圖不算影片。
            Some("video") if s["disposition"]["attached_pic"].as_i64() != Some(1) && !info.has_video => {
                info.has_video = true;
                info.width = s["width"].as_u64().unwrap_or(0) as u32;
                info.height = s["height"].as_u64().unwrap_or(0) as u32;
                info.fps = parse_rate(s["avg_frame_rate"].as_str().unwrap_or("0"));
                let rotation = s["side_data_list"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find_map(|d| d["rotation"].as_f64())
                    .unwrap_or(0.0);
                // ffmpeg 解碼時會自動轉正。
                if (rotation.abs() % 180.0 - 90.0).abs() < 1.0 {
                    std::mem::swap(&mut info.width, &mut info.height);
                }
                if info.duration <= 0.0 {
                    info.duration = num(&s["duration"]).unwrap_or(0.0);
                }
            }
            Some("audio") => info.has_audio = true,
            _ => {}
        }
    }
    if !info.has_video && !info.has_audio {
        bail!("檔案內沒有影像或聲音");
    }
    Ok(info)
}

/// 擷取單一影格做縮圖：保持比例置入 `width`×`height`，空白處透明。
pub fn thumbnail(path: &Path, time: f64, width: u32, height: u32) -> Result<Frame> {
    let size = width as usize * height as usize * 4;
    let filter = format!(
        "scale={width}:{height}:force_original_aspect_ratio=decrease,format=rgba,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=black@0"
    );
    // 指定時間超過最後一格時往前退。
    for t in [time, time - 0.5, 0.0] {
        let mut cmd = ffmpeg();
        if t > 0.0 {
            cmd.args(["-ss", &format!("{t:.3}")]);
        }
        cmd.arg("-i").arg(path).args(["-an", "-sn", "-frames:v", "1", "-vf", &filter]);
        cmd.args(["-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"]);
        let out = cmd.output().context("無法啟動 ffmpeg")?;
        if out.stdout.len() == size {
            return Ok(Frame { width, height, data: out.stdout });
        }
    }
    bail!("無法產生縮圖：{}", path.display())
}

/// `atempo` 單級僅支援 0.5～100，超出時串接。
fn atempo_chain(mut speed: f64) -> String {
    let mut parts = Vec::new();
    while speed < 0.5 {
        parts.push("atempo=0.5".to_string());
        speed /= 0.5;
    }
    parts.push(format!("atempo={speed:.6}"));
    parts.join(",")
}

/// 解碼成交錯立體聲 i16。`speed` 以不變調方式處理。
pub fn decode_audio(path: &Path, rate: u32, speed: f64) -> Result<Vec<i16>> {
    let mut cmd = ffmpeg();
    cmd.arg("-i").arg(path).args(["-vn", "-sn"]);
    if (speed - 1.0).abs() > 1e-6 {
        cmd.args(["-af", &atempo_chain(speed)]);
    }
    cmd.args(["-ac", "2", "-ar", &rate.to_string(), "-f", "s16le", "pipe:1"]);
    let out = cmd.output().context("無法啟動 ffmpeg")?;
    if !out.status.success() {
        bail!("音訊解碼失敗：{}", tail(&String::from_utf8_lossy(&out.stderr), 4));
    }
    Ok(out.stdout.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect())
}

/// 解碼子行程與預讀執行緒。影格緩衝區用完後送回重複使用。
struct Stream {
    child: Child,
    frames: mpsc::Receiver<Vec<u8>>,
    recycle: mpsc::Sender<Vec<u8>>,
}

/// 常駐的影格解碼器：依固定取樣率循序輸出，往回或大幅跳躍時才重啟。
pub struct VideoDecoder {
    path: PathBuf,
    width: u32,
    height: u32,
    /// 每一秒素材時間輸出的影格數。
    rate: f64,
    start: f64,
    next_index: i64,
    stream: Option<Stream>,
    last: Option<Frame>,
    ended: bool,
}

impl VideoDecoder {
    pub fn new(path: &Path, width: u32, height: u32, rate: f64) -> Self {
        Self {
            path: path.to_path_buf(),
            width: width.max(1),
            height: height.max(1),
            rate: rate.max(0.01),
            start: 0.0,
            next_index: 0,
            stream: None,
            last: None,
            ended: false,
        }
    }

    pub fn matches(&self, path: &Path, width: u32, height: u32, rate: f64) -> bool {
        self.path == path && self.width == width && self.height == height && (self.rate - rate).abs() < 1e-6
    }

    fn stop(&mut self) {
        if let Some(Stream { mut child, frames, .. }) = self.stream.take() {
            // 先丟棄接收端，讓預讀執行緒不會卡在傳送。
            drop(frames);
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn restart(&mut self, at: f64) -> Result<()> {
        self.stop();
        self.start = at.max(0.0);
        self.next_index = 0;
        self.last = None;
        self.ended = false;
        let filter = format!("fps={:.6},scale={}:{}:flags=bilinear", self.rate, self.width, self.height);
        let mut cmd = ffmpeg();
        cmd.args(["-ss", &format!("{:.6}", self.start)])
            .arg("-i")
            .arg(&self.path)
            .args(["-an", "-sn", "-vf", &filter, "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd.spawn().context("無法啟動 ffmpeg 解碼器")?;
        let mut stdout = child.stdout.take().context("缺少 stdout")?;
        let (tx, frames) = mpsc::sync_channel::<Vec<u8>>(2);
        let (recycle, returned) = mpsc::channel::<Vec<u8>>();
        let size = self.width as usize * self.height as usize * 4;
        // 讀取與合成同時進行。
        std::thread::spawn(move || {
            loop {
                let mut buf = returned.try_recv().unwrap_or_default();
                buf.resize(size, 0);
                if stdout.read_exact(&mut buf).is_err() || tx.send(buf).is_err() {
                    break;
                }
            }
        });
        self.stream = Some(Stream { child, frames, recycle });
        Ok(())
    }

    fn read_next(&mut self) -> bool {
        let Some(stream) = &self.stream else { return false };
        let Ok(data) = stream.frames.recv() else {
            self.ended = true;
            self.stop();
            return false;
        };
        let frame = Frame { width: self.width, height: self.height, data };
        if let Some(old) = self.last.replace(frame) {
            let _ = stream.recycle.send(old.data);
        }
        self.next_index += 1;
        true
    }

    /// 取得素材時間 `time` 的影格。超過結尾時回傳最後一格。
    pub fn frame_at(&mut self, time: f64) -> Result<&Frame> {
        let time = time.max(0.0);
        let index = ((time - self.start) * self.rate + 1e-3).floor() as i64;
        let backwards = index < self.next_index - 1;
        let far_ahead = index > self.next_index + (self.rate * 3.0) as i64;
        let never_started = self.stream.is_none() && !self.ended;
        if never_started || backwards || (far_ahead && !self.ended) {
            self.restart(time)?;
        }
        let index = ((time - self.start) * self.rate + 1e-3).floor() as i64;
        while self.next_index <= index && !self.ended {
            if !self.read_next() {
                break;
            }
        }
        if self.last.is_none() {
            // 起點落在最後一格之後：往前退再解一次。
            let mut back = 0.25;
            while self.last.is_none() && back <= 4.0 {
                self.restart(time - back)?;
                while self.read_next() && self.start + self.next_index as f64 / self.rate <= time {}
                back *= 4.0;
            }
        }
        self.last.as_ref().with_context(|| format!("無法解碼影格：{}", self.path.display()))
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atempo_stays_in_range() {
        assert_eq!(atempo_chain(2.0), "atempo=2.000000");
        assert_eq!(atempo_chain(0.1).matches("atempo").count(), 4);
    }

    #[test]
    fn parses_rates() {
        assert!((parse_rate("30000/1001") - 29.97).abs() < 0.01);
        assert_eq!(parse_rate("0/0"), 0.0);
    }
}
