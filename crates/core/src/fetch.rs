//! 下載檔案、驗證雜湊與解壓縮。

use crate::task::Task;
use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// 部分服務（GitHub API）要求用戶端提供名稱。
pub(crate) const USER_AGENT: &str = concat!("OwnCut/", env!("CARGO_PKG_VERSION"));

/// 下載到 `dest`；完成且完整才會出現該檔案。
pub(crate) fn download(url: &str, dest: &Path, label: &str, task: &Task) -> Result<()> {
    let dir = dest.parent().context("無效的下載路徑")?;
    std::fs::create_dir_all(dir)?;
    task.report(0.0, label);
    let mut response =
        ureq::get(url).header("User-Agent", USER_AGENT).call().with_context(|| format!("下載失敗：{url}"))?;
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

pub(crate) fn sha256(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// 下載並核對 SHA-256；不符時刪除檔案。下載回來的程式一律要經過這裡。
pub(crate) fn download_verified(url: &str, dest: &Path, expected: &str, label: &str, task: &Task) -> Result<()> {
    download(url, dest, label, task)?;
    task.report(-1.0, "驗證檔案");
    let actual = sha256(dest)?;
    if !actual.eq_ignore_ascii_case(expected) {
        let _ = std::fs::remove_file(dest);
        bail!("下載的檔案驗證失敗（SHA-256 不符），已刪除");
    }
    Ok(())
}

/// 解壓 zip 中 `pick` 指定檔名的檔案到 `dir`。回傳寫出的路徑。
/// `pick` 收到壓縮檔內路徑，回傳要存成的相對路徑；None 表示略過。
pub(crate) fn unzip(
    archive: &Path,
    dir: &Path,
    task: &Task,
    pick: impl Fn(&Path) -> Option<PathBuf>,
) -> Result<Vec<PathBuf>> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(archive)?).context("壓縮檔格式錯誤")?;
    let mut written = Vec::new();
    let total = zip.len();
    for i in 0..total {
        task.check()?;
        let mut entry = zip.by_index(i)?;
        if !entry.is_file() {
            continue;
        }
        // 拒絕跳出目標資料夾的路徑。
        let name = entry.enclosed_name().context("壓縮檔含有不安全的路徑")?;
        let Some(relative) = pick(&name) else { continue };
        let target = dir.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        task.report(i as f32 / total as f32, "解壓縮");
        let mut file = std::fs::File::create(&target)?;
        std::io::copy(&mut entry, &mut file)?;
        written.push(target);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_match_known_value() {
        let path = std::env::temp_dir().join(format!("owncut-hash-{}", std::process::id()));
        std::fs::write(&path, b"abc").unwrap();
        let hash = sha256(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(hash, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
