//! 文字轉語音，三種引擎：
//! - Edge 線上語音（最自然）：需要 `edge-tts`，文字會傳送到 Microsoft 伺服器。
//! - 本機模型：Breeze2-VITS（台灣華語），以 ONNX Runtime 在 CPU 上離線執行。
//! - 系統語音（Windows SAPI）：離線、免下載。

mod local;
mod text;

use crate::ai::{data_dir, generated_path};
use crate::ffmpeg;
use crate::task::Task;
use anyhow::{Context, Result, anyhow, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Edge,
    Local,
    System,
}

impl Engine {
    pub const ALL: [Engine; 3] = [Engine::Edge, Engine::Local, Engine::System];

    pub fn label(self) -> &'static str {
        match self {
            Engine::Edge => "Edge 線上",
            Engine::Local => "本機模型",
            Engine::System => "系統語音",
        }
    }

    /// 依語音代號判斷引擎。
    pub fn of(voice: &str) -> Engine {
        if voice.starts_with("edge:") {
            Engine::Edge
        } else if voice.starts_with("local:") {
            Engine::Local
        } else {
            Engine::System
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voice {
    /// 傳給引擎的名稱；Edge 語音以 `edge:`、本機模型以 `local:` 開頭。
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// 語音代號；空字串表示自動選擇。
    pub voice: String,
    /// 語速 -10～10。
    pub rate: i32,
    /// 音調 -50～50 Hz，只有 Edge 語音支援。
    pub pitch: i32,
    /// 每一行之間額外停頓的秒數。
    pub pause: f64,
}

const EDGE_VOICES: [(&str, &str); 6] = [
    ("zh-TW-HsiaoChenNeural", "曉臻（台灣女聲）"),
    ("zh-TW-YunJheNeural", "雲哲（台灣男聲）"),
    ("zh-TW-HsiaoYuNeural", "曉雨（台灣女聲）"),
    ("zh-CN-XiaoxiaoNeural", "曉曉（中國女聲）"),
    ("en-US-JennyNeural", "Jenny（美式英語）"),
    ("ja-JP-NanamiNeural", "七海（日語）"),
];

/// 本機模型的語音代號。
pub const LOCAL_VOICE: &str = "local:breeze2";

const LIST_SCRIPT: &str = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Speech
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer
$s.GetInstalledVoices() | Where-Object { $_.Enabled } | ForEach-Object { "$($_.VoiceInfo.Name)`t$($_.VoiceInfo.Culture)" }
"#;

// 所有使用者輸入都經由環境變數與檔案傳遞，不拼接進指令。
const SPEAK_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Speech
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer
if ($env:OWNCUT_VOICE) { $s.SelectVoice($env:OWNCUT_VOICE) }
$s.Rate = [int]$env:OWNCUT_RATE
$text = [System.IO.File]::ReadAllText($env:OWNCUT_TEXT, [System.Text.Encoding]::UTF8)
$s.SetOutputToWaveFile($env:OWNCUT_OUT)
$s.Speak($text)
$s.Dispose()
"#;

fn powershell(script: &str) -> Command {
    let mut cmd = ffmpeg::command("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    cmd
}

/// 在 OwnCut 資料目錄執行 Python 模組，避免載入目前目錄裡的同名檔案。
fn python(program: &str) -> Command {
    let mut cmd = ffmpeg::command(ffmpeg::tool(program));
    let dir = data_dir();
    if std::fs::create_dir_all(&dir).is_ok() {
        cmd.current_dir(dir);
    }
    cmd
}

fn succeeds(mut cmd: Command) -> bool {
    cmd.output().is_ok_and(|o| o.status.success())
}

/// 找出可用的 edge-tts：獨立指令，或安裝在 Python 裡（`pip --user` 通常不在 PATH）。
fn edge_command() -> Option<Command> {
    let build = |program: &str| {
        if program == "edge-tts" {
            ffmpeg::command(ffmpeg::tool(program))
        } else {
            let mut cmd = python(program);
            cmd.args(["-m", "edge_tts"]);
            cmd
        }
    };
    ["edge-tts", "python", "py"].into_iter().find_map(|program| {
        let mut probe = build(program);
        probe.arg("--version");
        succeeds(probe).then(|| build(program))
    })
}

pub fn edge_available() -> bool {
    edge_command().is_some()
}

/// 用 pip 把 edge-tts 安裝到目前使用者的 Python。
pub fn install_edge(task: &Task) -> Result<()> {
    let program = ["python", "py"]
        .into_iter()
        .find(|&p| {
            let mut cmd = python(p);
            cmd.args(["-m", "pip", "--version"]);
            succeeds(cmd)
        })
        .context("找不到 Python。請先安裝（winget install Python.Python.3.13），再重新啟動 OwnCut")?;
    task.report(-1.0, "安裝 edge-tts");
    let mut cmd = python(program);
    cmd.args(["-m", "pip", "install", "--user", "--upgrade", "--disable-pip-version-check", "edge-tts"]);
    ffmpeg::run_streaming(cmd, task, |_| {})?;
    if !edge_available() {
        bail!("安裝完成但仍無法執行 edge-tts");
    }
    task.report(1.0, "安裝完成");
    Ok(())
}

/// 可用語音，依自然度排列：Edge、本機模型、系統語音。
pub fn voices() -> Vec<Voice> {
    let mut out = Vec::new();
    if edge_available() {
        out.extend(EDGE_VOICES.iter().map(|(id, label)| Voice { id: format!("edge:{id}"), label: format!("{label}，線上") }));
    }
    out.push(Voice { id: LOCAL_VOICE.into(), label: "Breeze2 台灣女聲（離線，首次下載約 124 MB）".into() });
    if cfg!(windows) {
        if let Ok(o) = powershell(LIST_SCRIPT).output() {
            let mut system: Vec<Voice> = String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(|line| line.trim().split_once('\t'))
                .map(|(name, culture)| Voice { id: name.into(), label: format!("{name}（{culture}，離線）") })
                .collect();
            // 中文語音排在前面。
            system.sort_by_key(|v| !v.label.contains("zh-"));
            out.extend(system);
        }
    }
    out
}

/// 未指定語音時：有 edge-tts 就用台灣女聲，否則用本機模型。
fn default_voice() -> String {
    if edge_available() { format!("edge:{}", EDGE_VOICES[0].0) } else { LOCAL_VOICE.into() }
}

/// 合成語音並回傳聲音檔。
pub fn synthesize(text: &str, options: &Options, task: &Task) -> Result<PathBuf> {
    if text.trim().is_empty() {
        bail!("請輸入要朗讀的文字");
    }
    let voice = if options.voice.is_empty() { default_voice() } else { options.voice.clone() };
    let rate = options.rate.clamp(-10, 10);
    let pause = options.pause.clamp(0.0, 5.0);
    let out = match Engine::of(&voice) {
        Engine::Local => {
            if voice != LOCAL_VOICE {
                bail!("未知的本機語音：{voice}");
            }
            local::synthesize(text, rate, pause, task)?
        }
        engine => {
            // 需要停頓時逐行合成再接起來；否則整段送出，語調較連貫。
            let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            let pieces = if pause > 0.0 { lines } else { vec![text] };
            let mut files = Vec::new();
            let result = pieces.iter().enumerate().try_for_each(|(i, piece)| -> Result<()> {
                task.check()?;
                task.report(i as f32 / pieces.len() as f32, "產生語音中");
                files.push(match engine {
                    Engine::Edge => edge(piece, voice.trim_start_matches("edge:"), rate, options.pitch, task)?,
                    _ => system(piece, &voice, rate, task)?,
                });
                Ok(())
            });
            let joined = result.and_then(|()| match files.as_slice() {
                [only] => Ok(only.clone()),
                many => join(many, pause, task),
            });
            if files.len() > 1 || joined.is_err() {
                files.iter().for_each(|f| drop(std::fs::remove_file(f)));
            }
            joined?
        }
    };
    if std::fs::metadata(&out).context("語音引擎沒有產生檔案")?.len() < 100 {
        bail!("語音引擎產生了空白檔案");
    }
    task.report(1.0, "語音完成");
    Ok(out)
}

fn with_text_file(text: &str, run: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let file = generated_path("tts-input", "txt")?;
    std::fs::write(&file, text)?;
    let result = run(&file);
    let _ = std::fs::remove_file(&file);
    result
}

fn edge(text: &str, name: &str, rate: i32, pitch: i32, task: &Task) -> Result<PathBuf> {
    let out = generated_path("tts", "mp3")?;
    with_text_file(text, |input| {
        // 服務偶爾不回傳聲音，重試幾次。
        let mut attempt = 0;
        loop {
            let mut cmd = edge_command().context("尚未安裝 edge-tts，請在配音面板按「安裝 edge-tts」")?;
            cmd.arg("--file")
                .arg(input)
                .arg(format!("--voice={name}"))
                .arg(format!("--rate={:+}%", rate * 8))
                .arg(format!("--pitch={:+}Hz", pitch.clamp(-50, 50)))
                .arg("--write-media")
                .arg(&out);
            match ffmpeg::run_streaming(cmd, task, |_| {}) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    attempt += 1;
                    if attempt >= 3 || task.is_cancelled() {
                        let _ = std::fs::remove_file(&out);
                        return Err(e.context("Edge 語音服務沒有回應，請確認網路連線，或改用其他語音"));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(800));
                }
            }
        }
    })?;
    Ok(out)
}

fn system(text: &str, voice: &str, rate: i32, task: &Task) -> Result<PathBuf> {
    if !cfg!(windows) {
        return Err(anyhow!("此系統沒有內建語音，請改用 Edge 或本機模型"));
    }
    let out = generated_path("tts", "wav")?;
    with_text_file(text, |input| {
        let mut cmd = powershell(SPEAK_SCRIPT);
        cmd.env("OWNCUT_VOICE", voice)
            .env("OWNCUT_RATE", rate.to_string())
            .env("OWNCUT_TEXT", input)
            .env("OWNCUT_OUT", &out);
        ffmpeg::run_streaming(cmd, task, |_| {})
    })?;
    Ok(out)
}

/// 依序接起多個聲音檔，中間插入靜音。
fn join(files: &[PathBuf], pause: f64, task: &Task) -> Result<PathBuf> {
    let out = generated_path("tts", "wav")?;
    let mut cmd = ffmpeg::ffmpeg();
    let mut filter = String::new();
    let mut inputs = String::new();
    for (i, file) in files.iter().enumerate() {
        cmd.arg("-i").arg(file);
        if i + 1 < files.len() {
            filter.push_str(&format!("[{i}:a]apad=pad_dur={pause:.3}[p{i}];"));
            inputs.push_str(&format!("[p{i}]"));
        } else {
            inputs.push_str(&format!("[{i}:a]"));
        }
    }
    filter.push_str(&format!("{inputs}concat=n={}:v=0:a=1[out]", files.len()));
    // 行數多時濾鏡描述很長，經由檔案傳入。
    let script = generated_path("tts-filter", "txt")?;
    std::fs::write(&script, filter)?;
    cmd.arg("-/filter_complex").arg(&script).args(["-map", "[out]", "-y"]).arg(&out);
    let result = ffmpeg::run_streaming(cmd, task, |_| {});
    let _ = std::fs::remove_file(&script);
    result.map(|()| out)
}
