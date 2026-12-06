//! 自動更新：向 GitHub Releases 查詢新版本，下載、驗證後套用。

use crate::task::Task;
use crate::{fetch, ffmpeg};
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const REPOSITORY: &str = "7Jerrybf/owncut";
/// 驗證更新檔簽章用的公鑰（minisign 格式的 base64 那一行）。
/// 對應的私鑰只放在發行者的電腦上，用 `packaging/sign.ps1` 簽署；見 DEVELOPMENT 說明。
pub const UPDATE_PUBLIC_KEY: &str = "RWTbHlXO1MtsRqfrrYPU8F9btiU+mOX8VLMqz5dlAPyzqtgtj030++c4";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
/// 免安裝版的標記檔，隨 ZIP 一起提供。
const PORTABLE_MARK: &str = "owncut-portable.txt";
/// Inno Setup 安裝後留下的解除安裝程式。
const INSTALL_MARK: &str = "unins000.exe";

/// 這份程式的安裝方式，決定如何更新。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Install {
    Setup,
    Portable,
    /// 自行建置或無法判斷：只通知，不自動替換檔案。
    Source,
}

impl Install {
    pub fn detect() -> Self {
        exe_dir().map_or(Install::Source, |dir| Self::of(&dir))
    }

    fn of(dir: &Path) -> Self {
        if dir.join(INSTALL_MARK).is_file() {
            Install::Setup
        } else if dir.join(PORTABLE_MARK).is_file() {
            Install::Portable
        } else {
            Install::Source
        }
    }

    /// 該安裝方式使用的發行檔名稱。需與 `packaging/package.ps1` 一致。
    fn asset_name(self, version: &str) -> Option<String> {
        match self {
            Install::Setup => Some(format!("OwnCut-Setup-{version}.exe")),
            Install::Portable => Some(format!("OwnCut-{version}-win64.zip")),
            Install::Source => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    url: String,
    sha256: String,
    /// 與發行檔同名加上 `.minisig` 的簽章檔。
    signature_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// 版本說明頁面。
    pub page: String,
    /// 可自動套用的檔案；None 時只能手動下載。
    pub asset: Option<Asset>,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

/// `v1.2.3` 或 `1.2.3`；其他格式（含預先發行版）回傳 None。
fn version_number(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.strip_prefix('v').unwrap_or(text).split('.').map(|p| p.parse().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// 解析 GitHub 回應；版本沒有比較新時回傳 None。
fn newer_release(json: &str, current: &str, install: Install) -> Result<Option<Release>> {
    let api: ApiRelease = serde_json::from_str(json).context("無法解析版本資訊")?;
    let (Some(latest), Some(now)) = (version_number(&api.tag_name), version_number(current)) else {
        return Ok(None);
    };
    if latest <= now {
        return Ok(None);
    }
    let version = format!("{}.{}.{}", latest.0, latest.1, latest.2);
    let wanted = install.asset_name(&version);
    // 沒有雜湊或簽章檔就無法驗證，不自動安裝。
    let signature_name = wanted.as_ref().map(|w| format!("{w}.minisig"));
    let signature_url = api
        .assets
        .iter()
        .find(|a| Some(&a.name) == signature_name.as_ref())
        .map(|a| a.browser_download_url.clone());
    let asset = signature_url.and_then(|signature_url| {
        api.assets.into_iter().filter(|a| Some(&a.name) == wanted.as_ref()).find_map(|a| {
            let sha256 = a.digest?.strip_prefix("sha256:")?.to_string();
            let trusted = |u: &str| u.starts_with("https://github.com/");
            (trusted(&a.browser_download_url) && trusted(&signature_url)).then(|| Asset {
                name: a.name,
                url: a.browser_download_url,
                sha256,
                signature_url: signature_url.clone(),
            })
        })
    });
    Ok(Some(Release { version, page: api.html_url, asset }))
}

/// 查詢是否有新版本。尚未發行任何版本時回傳 None。
pub fn check() -> Result<Option<Release>> {
    let url = format!("https://api.github.com/repos/{REPOSITORY}/releases/latest");
    let mut response = match ureq::get(&url).header("User-Agent", fetch::USER_AGENT).call() {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(e) => return Err(e).context("無法檢查更新"),
    };
    let json = response.body_mut().read_to_string()?;
    newer_release(&json, CURRENT_VERSION, Install::detect())
}

/// 用發行者的公鑰驗證 minisign 簽章；公鑰沒設定或簽章不符都會失敗。
fn verify_signature(public_key: &str, data: &[u8], signature: &str) -> Result<()> {
    let key = minisign_verify::PublicKey::from_base64(public_key).context("程式內建的更新公鑰無效")?;
    let signature = minisign_verify::Signature::decode(signature).context("簽章檔格式不正確")?;
    key.verify(data, &signature, false).context("更新檔的簽章不符，已取消安裝")
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

/// 已下載並驗證、等待套用的更新。
#[derive(Debug)]
pub struct Prepared {
    install: Install,
    file: PathBuf,
}

/// 下載更新檔並驗證。
pub fn prepare(release: &Release, task: &Task) -> Result<Prepared> {
    let install = Install::detect();
    let asset = release.asset.as_ref().context("這個版本沒有可自動安裝的檔案，請到發行頁面下載")?;
    let dir = std::env::temp_dir().join(format!("owncut-update-{}", std::process::id()));
    let file = dir.join(&asset.name);
    let label = format!("下載 OwnCut {}", release.version);
    fetch::download_verified(&asset.url, &file, &asset.sha256, &label, task)?;
    let mut response = ureq::get(&asset.signature_url)
        .header("User-Agent", fetch::USER_AGENT)
        .call()
        .context("無法下載簽章檔")?;
    let signature = response.body_mut().read_to_string()?;
    if let Err(e) = verify_signature(UPDATE_PUBLIC_KEY, &std::fs::read(&file)?, &signature) {
        let _ = std::fs::remove_file(&file);
        return Err(e);
    }
    Ok(Prepared { install, file })
}

impl Prepared {
    /// 套用更新並啟動新版本。呼叫成功後目前的程式應立即結束。
    pub fn launch(&self) -> Result<()> {
        match self.install {
            Install::Setup => {
                // 安裝程式完成後會自行啟動新版本。
                // 介面程式沒有主控台，標準輸入輸出必須明確指定，否則 Windows 可能拒絕建立行程
                // （os error 50）。直接啟動失敗時改由 shell 啟動。
                const ARGS: [&str; 4] = ["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS"];
                let mut direct = ffmpeg::command(&self.file);
                direct.args(ARGS).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
                if let Err(first) = direct.spawn() {
                    let mut shell = ffmpeg::command("cmd");
                    shell.args(["/C", "start", "", "/B"]).arg(&self.file).args(ARGS);
                    shell
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn()
                        .with_context(|| format!("無法啟動安裝程式（{first}）"))?;
                }
            }
            Install::Portable => {
                let dir = exe_dir().context("找不到程式位置")?;
                replace_files(&self.file, &dir)?;
                let exe = std::env::current_exe()?;
                ffmpeg::command(exe).spawn().context("更新完成，但無法重新啟動，請手動開啟")?;
            }
            Install::Source => bail!("這個版本無法自動更新"),
        }
        Ok(())
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// 用 ZIP 內容替換程式資料夾中的檔案。執行中的檔案不能覆寫但可以改名，
/// 因此舊檔改成 `.old`，下次啟動時清掉。任何一步失敗就全部還原。
fn replace_files(archive: &Path, dir: &Path) -> Result<()> {
    let staging = dir.join(".update");
    let _ = std::fs::remove_dir_all(&staging);
    let files = fetch::unzip(archive, &staging, &Task::new(), |p| Some(p.to_path_buf()))
        .context("無法解壓更新檔（程式資料夾可能沒有寫入權限）")?;
    let mut done: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    let result = (|| -> Result<()> {
        for new in &files {
            let target = dir.join(new.strip_prefix(&staging)?);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let old = if target.exists() {
                let old = with_suffix(&target, ".old");
                let _ = std::fs::remove_file(&old);
                std::fs::rename(&target, &old).with_context(|| format!("無法替換 {}", target.display()))?;
                Some(old)
            } else {
                None
            };
            done.push((target.clone(), old));
            std::fs::rename(new, &target).with_context(|| format!("無法寫入 {}", target.display()))?;
        }
        Ok(())
    })();
    if result.is_err() {
        for (target, old) in done.into_iter().rev() {
            let _ = std::fs::remove_file(&target);
            if let Some(old) = old {
                let _ = std::fs::rename(old, target);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// 清掉上次更新留下的舊檔。
pub fn cleanup() {
    let Some(dir) = exe_dir().filter(|d| Install::of(d) == Install::Portable) else { return };
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        if path.extension().is_some_and(|e| e == "old") {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const JSON: &str = r#"{
        "tag_name": "v1.2.0",
        "html_url": "https://github.com/7Jerrybf/owncut/releases/tag/v1.2.0",
        "assets": [
            {"name": "OwnCut-Setup-1.2.0.exe", "digest": "sha256:aa",
             "browser_download_url": "https://github.com/7Jerrybf/owncut/releases/download/v1.2.0/OwnCut-Setup-1.2.0.exe"},
            {"name": "OwnCut-Setup-1.2.0.exe.minisig",
             "browser_download_url": "https://github.com/7Jerrybf/owncut/releases/download/v1.2.0/OwnCut-Setup-1.2.0.exe.minisig"},
            {"name": "OwnCut-1.2.0-win64.zip", "digest": null,
             "browser_download_url": "https://github.com/7Jerrybf/owncut/releases/download/v1.2.0/OwnCut-1.2.0-win64.zip"}
        ]
    }"#;

    #[test]
    fn only_newer_versions_are_offered() {
        let find = |current| newer_release(JSON, current, Install::Setup).unwrap();
        assert!(find("1.2.0").is_none());
        assert!(find("1.10.0").is_none());
        let release = find("0.9.9").unwrap();
        assert_eq!(release.version, "1.2.0");
        assert_eq!(release.asset.unwrap().name, "OwnCut-Setup-1.2.0.exe");
        assert_eq!(version_number("v1.2.0-beta"), None);
    }

    #[test]
    fn files_without_a_signature_are_not_installed() {
        let unsigned = JSON.replace(r#""OwnCut-Setup-1.2.0.exe.minisig""#, r#""other""#);
        assert!(newer_release(&unsigned, "0.1.0", Install::Setup).unwrap().unwrap().asset.is_none());
    }

    #[test]
    fn signature_must_match_the_file_and_key() {
        let minisign::KeyPair { pk, sk } = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let other = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let public = |pk: minisign::PublicKey| pk.to_box().unwrap().to_string().lines().nth(1).unwrap().to_string();
        let data = b"installer bytes";
        let sig = minisign::sign(None, &sk, &data[..], None, None).unwrap().into_string();
        assert!(verify_signature(&public(pk.clone()), data, &sig).is_ok());
        assert!(verify_signature(&public(pk), b"tampered", &sig).is_err());
        assert!(verify_signature(&public(other.pk), data, &sig).is_err());
        assert!(verify_signature("UNSET", data, &sig).is_err());
    }

    #[test]
    fn unverifiable_files_are_not_installed() {
        // ZIP 沒有雜湊；原始碼建置沒有對應檔案。
        for install in [Install::Portable, Install::Source] {
            assert!(newer_release(JSON, "0.1.0", install).unwrap().unwrap().asset.is_none());
        }
    }

    #[test]
    fn portable_update_replaces_files() {
        let root = std::env::temp_dir().join(format!("owncut-replace-{}", std::process::id()));
        let app = root.join("app");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("owncut.exe"), "old").unwrap();
        std::fs::write(app.join("keep.json"), "mine").unwrap();
        let archive = root.join("new.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        for (name, body) in [("owncut.exe", "new"), ("DirectML.dll", "dll")] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        replace_files(&archive, &app).unwrap();
        let read = |name: &str| std::fs::read_to_string(app.join(name)).unwrap();
        assert_eq!((read("owncut.exe"), read("DirectML.dll")), ("new".into(), "dll".into()));
        assert_eq!((read("owncut.exe.old"), read("keep.json")), ("old".into(), "mine".into()));
        assert!(!app.join(".update").exists());
        let _ = std::fs::remove_dir_all(root);
    }
}
