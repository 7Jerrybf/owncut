//! 文字轉語音。
//! - 系統語音（Windows SAPI）：離線。
//! - Edge 線上語音：需安裝 `edge-tts`，文字會傳送到 Microsoft 伺服器。

use crate::ai::generated_path;
use crate::ffmpeg;
use crate::task::Task;
use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voice {
    /// 傳給引擎的名稱；Edge 語音以 `edge:` 開頭。
    pub id: String,
    pub label: String,
}

const EDGE_VOICES: [(&str, &str); 6] = [
    ("zh-TW-HsiaoChenNeural", "曉臻（台灣女聲）"),
    ("zh-TW-YunJheNeural", "雲哲（台灣男聲）"),
    ("zh-TW-HsiaoYuNeural", "曉雨（台灣女聲）"),
    ("zh-CN-XiaoxiaoNeural", "曉曉（中國女聲）"),
    ("en-US-JennyNeural", "Jenny（美式英語）"),
    ("ja-JP-NanamiNeural", "七海（日語）"),
];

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

fn edge_available() -> bool {
    ffmpeg::command(ffmpeg::tool("edge-tts")).arg("--version").output().is_ok_and(|o| o.status.success())
}

pub fn voices() -> Vec<Voice> {
    let mut out = Vec::new();
    if cfg!(windows) {
        if let Ok(o) = powershell(LIST_SCRIPT).output() {
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                if let Some((name, culture)) = line.trim().split_once('\t') {
                    out.push(Voice { id: name.into(), label: format!("{name}（{culture}，離線）") });
                }
            }
        }
    }
    // 中文語音排在前面。
    out.sort_by_key(|v| !v.label.contains("zh-"));
    if edge_available() {
        out.extend(EDGE_VOICES.iter().map(|(id, label)| Voice { id: format!("edge:{id}"), label: format!("{label}，線上") }));
    }
    out
}

/// 合成語音。`voice` 空字串使用系統預設；`rate` 範圍 -10～10。
pub fn synthesize(text: &str, voice: &str, rate: i32, task: &Task) -> Result<PathBuf> {
    if text.trim().is_empty() {
        bail!("請輸入要朗讀的文字");
    }
    let rate = rate.clamp(-10, 10);
    let text_file = generated_path("tts-input", "txt")?;
    std::fs::write(&text_file, text)?;
    task.report(-1.0, "產生語音中");
    let result = if let Some(name) = voice.strip_prefix("edge:") {
        let out = generated_path("tts", "mp3")?;
        let mut cmd = ffmpeg::command(ffmpeg::tool("edge-tts"));
        cmd.arg("--file")
            .arg(&text_file)
            .arg(format!("--voice={name}"))
            .arg(format!("--rate={:+}%", rate * 8))
            .arg("--write-media")
            .arg(&out);
        ffmpeg::run_streaming(cmd, task, |_| {}).map(|_| out)
    } else if cfg!(windows) {
        let out = generated_path("tts", "wav")?;
        let mut cmd = powershell(SPEAK_SCRIPT);
        cmd.env("OWNCUT_VOICE", voice)
            .env("OWNCUT_RATE", rate.to_string())
            .env("OWNCUT_TEXT", &text_file)
            .env("OWNCUT_OUT", &out);
        ffmpeg::run_streaming(cmd, task, |_| {}).map(|_| out)
    } else {
        Err(anyhow::anyhow!("此系統沒有內建語音，請安裝 edge-tts"))
    };
    let _ = std::fs::remove_file(&text_file);
    let out = result?;
    if std::fs::metadata(&out).context("語音引擎沒有產生檔案")?.len() < 100 {
        bail!("語音引擎產生了空白檔案");
    }
    task.report(1.0, "語音完成");
    Ok(out)
}
