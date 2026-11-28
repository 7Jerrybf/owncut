//! 本機 AI 功能與模型管理。模型於第一次使用時下載，素材不會上傳到任何服務。

pub mod matting;
pub mod separate;
pub mod subtitles;

use crate::task::Task;
use anyhow::{Context, Result, bail};
use ort::environment::Environment;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct Model {
    pub file: &'static str,
    pub url: &'static str,
    pub approx_mb: u32,
}

pub const RVM: Model = Model {
    file: "rvm_mobilenetv3_fp32.onnx",
    url: "https://github.com/PeterL1n/RobustVideoMatting/releases/download/v1.0.0/rvm_mobilenetv3_fp32.onnx",
    approx_mb: 15,
};
pub const U2NETP: Model = Model {
    file: "u2netp.onnx",
    url: "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2netp.onnx",
    approx_mb: 5,
};
pub const MDX_VOCAL: Model = Model {
    file: "UVR-MDX-NET-Voc_FT.onnx",
    url: "https://github.com/TRvlvr/model_repo/releases/download/all_public_uvr_models/UVR-MDX-NET-Voc_FT.onnx",
    approx_mb: 64,
};
pub const SILERO_VAD: Model = Model {
    file: "ggml-silero-v5.1.2.bin",
    url: "https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v5.1.2.bin",
    approx_mb: 1,
};

/// OwnCut 資料目錄（模型、產生的素材）。可用 `OWNCUT_DATA` 覆寫。
pub fn data_dir() -> PathBuf {
    std::env::var_os("OWNCUT_DATA")
        .map(PathBuf::from)
        .or_else(|| dirs::data_local_dir().map(|d| d.join("OwnCut")))
        .unwrap_or_else(|| PathBuf::from("owncut-data"))
}

pub fn models_dir() -> PathBuf {
    data_dir().join("models")
}

/// 產生新素材的不重複路徑。
pub fn generated_path(prefix: &str, extension: &str) -> Result<PathBuf> {
    let dir = data_dir().join("generated");
    std::fs::create_dir_all(&dir)?;
    let stamp = std::time::UNIX_EPOCH.elapsed().map(|d| d.as_millis()).unwrap_or(0);
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(dir.join(format!("{prefix}-{stamp}-{n}.{extension}")))
}

/// 回傳模型路徑，不存在時下載。
pub fn ensure(model: &Model, task: &Task) -> Result<PathBuf> {
    let path = models_dir().join(model.file);
    if path.is_file() {
        return Ok(path);
    }
    download(model.url, &path, &format!("下載模型 {}（約 {} MB）", model.file, model.approx_mb), task)?;
    Ok(path)
}

fn download(url: &str, dest: &Path, label: &str, task: &Task) -> Result<()> {
    let dir = dest.parent().context("無效的模型路徑")?;
    std::fs::create_dir_all(dir)?;
    task.report(0.0, label);
    let mut response = ureq::get(url).call().with_context(|| format!("下載失敗：{url}"))?;
    let length: Option<u64> =
        response.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
    // 暫存檔名含行程編號，避免兩個執行個體互相覆寫。
    let partial = dest.with_extension(format!("{}.part", std::process::id()));
    let result = (|| -> Result<()> {
        let mut file = std::fs::File::create(&partial)?;
        let mut reader = response.body_mut().as_reader();
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = 0u64;
        loop {
            task.check()?;
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])?;
            done += n as u64;
            if let Some(len) = length {
                task.report(done as f32 / len as f32, label);
            }
        }
        if length.is_some_and(|len| len != done) {
            bail!("下載不完整");
        }
        file.sync_all()?;
        Ok(())
    })();
    match result {
        Ok(()) => Ok(std::fs::rename(&partial, dest)?),
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            Err(e)
        }
    }
}

/// 整個行程共用一個 ONNX Runtime 環境（關閉遙測）。
fn environment() -> Result<&'static Environment> {
    static ENV: Mutex<Option<&'static Environment>> = Mutex::new(None);
    let mut slot = ENV.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(env) = *slot {
        return Ok(env);
    }
    let env = ort::init().with_telemetry(false).build().map_err(|e| anyhow::anyhow!("無法初始化 ONNX Runtime：{e}"))?;
    let env: &'static Environment = Box::leak(Box::new(env));
    *slot = Some(env);
    Ok(env)
}

/// 建立推論工作階段。`gpu` 為 true 時嘗試 DirectML，失敗自動退回 CPU。
fn session(path: &Path, gpu: bool) -> Result<Session> {
    let env = environment()?;
    let build = |gpu: bool| -> Result<Session, String> {
        let mut builder = Session::builder(env)
            .map_err(|e| e.to_string())?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| e.to_string())?;
        #[cfg(windows)]
        if gpu {
            builder = builder
                .with_memory_pattern(false)
                .map_err(|e| e.to_string())?
                .with_execution_providers([ort::ep::DirectML::default().build().error_on_failure()])
                .map_err(|e| e.to_string())?;
        }
        let _ = gpu;
        builder.commit_from_file(path).map_err(|e| e.to_string())
    };
    if gpu {
        if let Ok(s) = build(true) {
            return Ok(s);
        }
    }
    build(false).map_err(|e| anyhow::anyhow!("無法載入模型 {}：{e}", path.display()))
}
