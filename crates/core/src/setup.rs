//! 首次使用時下載 FFmpeg 到使用者資料夾。

use crate::ai::data_dir;
use crate::task::Task;
use crate::{fetch, ffmpeg};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

/// 固定版本與雜湊，避免上游更新造成行為改變。shared 版體積較小且含 `whisper` 濾鏡。
const URL: &str =
    "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-full_build-shared.zip";
const SHA256: &str = "d010a19b78d5eae62dca8d4c7f195acd56dae8ed6fb85f72821edd9437da2898";
pub const FFMPEG_DOWNLOAD_MB: u32 = 105;

/// 自動下載的 FFmpeg 所在位置。
pub fn ffmpeg_dir() -> PathBuf {
    data_dir().join("ffmpeg")
}

/// ffmpeg 與 ffprobe 是否都能執行。
pub fn ffmpeg_available() -> bool {
    ["ffmpeg", "ffprobe"].iter().all(|name| {
        ffmpeg::command(ffmpeg::tool(name)).arg("-version").output().is_ok_and(|o| o.status.success())
    })
}

/// 壓縮檔內要保留的檔案：`bin` 裡的執行檔與函式庫，以及授權條款。
fn wanted(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    if name.eq_ignore_ascii_case("LICENSE") {
        return Some(name.into());
    }
    let in_bin = path.parent()?.file_name()? == "bin";
    let lower = name.to_ascii_lowercase();
    let keep = lower.ends_with(".dll") || matches!(lower.as_str(), "ffmpeg.exe" | "ffprobe.exe");
    (in_bin && keep).then(|| name.into())
}

pub fn install_ffmpeg(task: &Task) -> Result<()> {
    if !cfg!(windows) {
        bail!("自動下載只支援 Windows，請用系統的套件管理工具安裝 FFmpeg");
    }
    let root = data_dir();
    let archive = root.join(format!("ffmpeg-{}.zip", std::process::id()));
    let staging = root.join(format!("ffmpeg-{}.new", std::process::id()));
    let result = (|| -> Result<()> {
        let label = format!("下載 FFmpeg（約 {FFMPEG_DOWNLOAD_MB} MB）");
        fetch::download_verified(URL, &archive, SHA256, &label, task)?;
        let files = fetch::unzip(&archive, &staging, task, wanted)?;
        if !files.iter().any(|f| f.ends_with("ffmpeg.exe")) {
            bail!("壓縮檔裡找不到 ffmpeg.exe");
        }
        let target = ffmpeg_dir();
        if target.exists() {
            std::fs::remove_dir_all(&target).context("無法移除舊的 FFmpeg（是否正在使用？）")?;
        }
        std::fs::rename(&staging, &target)?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&archive);
    let _ = std::fs::remove_dir_all(&staging);
    result?;
    task.report(1.0, "FFmpeg 安裝完成");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_needed_files() {
        let pick = |p: &str| wanted(Path::new(p));
        assert_eq!(pick("ff/bin/ffmpeg.exe"), Some("ffmpeg.exe".into()));
        assert_eq!(pick("ff/bin/avcodec-63.dll"), Some("avcodec-63.dll".into()));
        assert_eq!(pick("ff/LICENSE"), Some("LICENSE".into()));
        assert_eq!(pick("ff/bin/ffplay.exe"), None);
        assert_eq!(pick("ff/lib/avcodec.dll"), None);
        assert_eq!(pick("ff/doc/ffmpeg.html"), None);
    }
}
