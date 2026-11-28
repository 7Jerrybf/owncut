//! 下載外部依賴（FFmpeg、Deno）到使用者資料夾。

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
/// yt-dlp 下載 YouTube 時需要的 JavaScript 執行環境。
const DENO_URL: &str =
    "https://github.com/denoland/deno/releases/download/v2.9.8/deno-x86_64-pc-windows-msvc.zip";
const DENO_SHA256: &str = "cba84b26e0df5ae7f74fc66b86a95b866872a86292ebd84fa1e959927edd93bf";
pub const DENO_DOWNLOAD_MB: u32 = 43;

/// 自動下載的 FFmpeg 所在位置。
pub fn ffmpeg_dir() -> PathBuf {
    data_dir().join("ffmpeg")
}

/// 自動下載的 Deno 所在位置。
pub fn deno_dir() -> PathBuf {
    data_dir().join("deno")
}

fn runs(name: &str, version_flag: &str) -> bool {
    ffmpeg::command(ffmpeg::tool(name)).arg(version_flag).output().is_ok_and(|o| o.status.success())
}

/// ffmpeg 與 ffprobe 是否都能執行。
pub fn ffmpeg_available() -> bool {
    runs("ffmpeg", "-version") && runs("ffprobe", "-version")
}

pub fn deno_available() -> bool {
    runs("deno", "--version")
}

/// 有沒有任何一種 yt-dlp 能用的 JavaScript 執行環境。
pub fn js_runtime_available() -> bool {
    deno_available() || runs("node", "--version")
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

/// 一個可下載的依賴。
struct Package {
    name: &'static str,
    url: &'static str,
    sha256: &'static str,
    megabytes: u32,
    /// 解壓後一定要存在的執行檔。
    program: &'static str,
    pick: fn(&Path) -> Option<PathBuf>,
}

pub fn install_ffmpeg(task: &Task) -> Result<()> {
    let package = Package {
        name: "FFmpeg",
        url: URL,
        sha256: SHA256,
        megabytes: FFMPEG_DOWNLOAD_MB,
        program: "ffmpeg.exe",
        pick: wanted,
    };
    install(&package, &ffmpeg_dir(), task)
}

pub fn install_deno(task: &Task) -> Result<()> {
    let package = Package {
        name: "Deno",
        url: DENO_URL,
        sha256: DENO_SHA256,
        megabytes: DENO_DOWNLOAD_MB,
        program: "deno.exe",
        pick: |path| (path == Path::new("deno.exe")).then(|| path.to_path_buf()),
    };
    install(&package, &deno_dir(), task)
}

/// 下載、驗證並解壓到 `target`；全部成功才取代舊版。
fn install(package: &Package, target: &Path, task: &Task) -> Result<()> {
    let name = package.name;
    if !cfg!(windows) {
        bail!("自動下載只支援 Windows，請用系統的套件管理工具安裝 {name}");
    }
    let archive = target.with_extension(format!("{}.zip", std::process::id()));
    let staging = target.with_extension(format!("{}.new", std::process::id()));
    let result = (|| -> Result<()> {
        let label = format!("下載 {name}（約 {} MB）", package.megabytes);
        fetch::download_verified(package.url, &archive, package.sha256, &label, task)?;
        let files = fetch::unzip(&archive, &staging, task, package.pick)?;
        if !files.iter().any(|f| f.ends_with(package.program)) {
            bail!("壓縮檔裡找不到 {}", package.program);
        }
        if target.exists() {
            std::fs::remove_dir_all(target).with_context(|| format!("無法移除舊的 {name}（是否正在使用？）"))?;
        }
        std::fs::rename(&staging, target)?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&archive);
    let _ = std::fs::remove_dir_all(&staging);
    result?;
    task.report(1.0, format!("{name} 安裝完成"));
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
