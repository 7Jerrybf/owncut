//! OwnCut 核心：專案模型、影像合成、混音、匯出、AI 工具、下載與腳本。
//! 不相依任何 GUI，圖形介面與命令列共用同一套邏輯。

pub mod ai;
pub mod anim;
pub mod audio;
pub mod compositor;
pub mod download;
pub mod effects;
pub mod export;
mod fetch;
pub mod ffmpeg;
pub mod frame;
pub mod ops;
pub mod project;
pub mod script;
pub mod setup;
pub mod srt;
pub mod task;
pub mod text;
pub mod transition;
pub mod tts;
pub mod update;

pub use project::{Clip, Content, Project, Track, TrackKind};
pub use task::Task;
