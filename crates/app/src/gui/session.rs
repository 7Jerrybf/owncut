//! 工作階段還原：記住上次開啟的專案，並定時把未儲存的編輯備份成草稿，
//! 下次啟動時預設回到上次的狀態。

use owncut_core::{Project, ai::data_dir};
use std::path::{Path, PathBuf};

/// 多久備份一次未儲存的編輯。
pub const AUTOSAVE_SECS: u64 = 20;

pub fn dir() -> PathBuf {
    data_dir().join("session")
}

pub fn draft_path() -> PathBuf {
    dir().join("draft.json")
}

fn session_path() -> PathBuf {
    dir().join("last-project.txt")
}

/// 記下目前的專案檔位置（草稿也屬於它）；沒有檔案（新專案）時傳 `None`。
pub fn remember(path: Option<&Path>) {
    let _ = std::fs::create_dir_all(dir());
    match path {
        Some(p) => {
            let _ = std::fs::write(session_path(), p.to_string_lossy().as_bytes());
        }
        None => {
            let _ = std::fs::remove_file(session_path());
        }
    }
}

pub fn last_path() -> Option<PathBuf> {
    let text = std::fs::read_to_string(session_path()).ok()?;
    let path = PathBuf::from(text.trim());
    path.exists().then_some(path)
}

pub fn write_draft(project: &Project) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir())?;
    project.save(&draft_path())
}

pub fn read_draft() -> Option<Project> {
    let path = draft_path();
    path.exists().then(|| Project::load(&path).ok()).flatten()
}

pub fn clear_draft() {
    let _ = std::fs::remove_file(draft_path());
}

/// 在檔案總管（或對應的檔案管理員）開啟備份資料夾。
pub fn reveal() {
    let dir = dir();
    let _ = std::fs::create_dir_all(&dir);
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program).arg(dir).spawn();
}
