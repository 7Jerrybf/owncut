//! 圖形介面主程式：版面、快捷鍵、復原重做、背景工作。

mod canvas;
mod chrome;
mod icons;
mod inspector;
mod jobs;
mod library;
mod panels;
mod player;
mod preview;
mod selection;
mod session;
mod theme;
mod thumbs;
mod timeline;
mod transport;
mod updates;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, anyhow};
use eframe::egui::{self, Key, Modifiers};
use jobs::Jobs;
use selection::Selection;
use owncut_core::ai::matting::{self, MatteModel};
use owncut_core::ai::{separate, subtitles};
use owncut_core::audio::AudioCache;
use owncut_core::export::{self, ExportSettings};
use owncut_core::effects::Effect;
use owncut_core::transition::ClipTransition;
use owncut_core::{Clip, Project, TrackKind, download, ops, tts};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const JOB_EXPORT: &str = "匯出影片";
const JOB_DOWNLOAD: &str = "下載素材";
const JOB_YTDLP: &str = "更新 yt-dlp";
const JOB_SUBTITLE: &str = "自動字幕";
const JOB_SEPARATE: &str = "人聲分離";
const JOB_MATTE: &str = "背景移除";
const JOB_TTS: &str = "文字轉語音";
const HISTORY_LIMIT: usize = 200;

pub struct App {
    project: Project,
    /// 提供給背景執行緒的唯讀快照。
    shared: Arc<Project>,
    /// 最近一次寫入復原紀錄的狀態。
    committed: Project,
    saved: Project,
    undo: Vec<Project>,
    redo: Vec<Project>,
    path: Option<PathBuf>,
    selected: Selection<u64>,
    /// 剪貼簿中的片段與原軌道 id。
    clipboard: Vec<(u64, Clip)>,
    playhead: f64,
    /// 試播片段時，到這個時間就停下。
    stop_at: Option<f64>,
    player: Option<player::Player>,
    audio: AudioCache,
    preview: preview::Preview,
    preview_quality: u32,
    thumbs: thumbs::Thumbs,
    view: timeline::View,
    /// 開啟後才能在預覽畫面拖曳、縮放片段。
    move_mode: bool,
    move_drag: Option<canvas::MoveDrag>,
    panels: panels::Panels,
    jobs: Jobs,
    environment: updates::Environment,
    message: Option<(String, bool)>,
    allow_close: bool,
    /// 是否寫入工作階段資料（只有真正的視窗才會，測試不會）。
    persist: bool,
    last_autosave: std::time::Instant,
    /// 最近一次備份的內容，沒變動就不重寫。
    autosaved: Option<Project>,
}

pub fn run(open: Option<PathBuf>) -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([1120.0, 720.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "OwnCut",
        options,
        Box::new(move |cc| {
            install_fonts(&cc.egui_ctx);
            egui_extras::install_image_loaders(&cc.egui_ctx);
            theme::apply(&cc.egui_ctx);
            let mut app = App::new(cc.egui_ctx.clone());
            app.check_environment(&cc.egui_ctx);
            app.persist = true;
            match open {
                Some(p) => app.load(&p),
                None => app.restore_session(),
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow!("無法啟動介面：{e}"))
}

/// egui 內建字型沒有中文，加入系統中文字型。
fn install_fonts(ctx: &egui::Context) {
    let Some(bytes) = owncut_core::text::system_fonts().first().and_then(|p| std::fs::read(p).ok()) else {
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("cjk".into(), Arc::new(egui::FontData::from_owned(bytes)));
    for family in fonts.families.values_mut() {
        // 放在預設英文字型之後作為備援。
        family.insert(1.min(family.len()), "cjk".into());
    }
    ctx.set_fonts(fonts);
}

impl App {
    fn new(ctx: egui::Context) -> Self {
        let project = Project::default();
        let audio = AudioCache::default();
        Self {
            shared: Arc::new(project.clone()),
            committed: project.clone(),
            saved: project.clone(),
            project,
            undo: Vec::new(),
            redo: Vec::new(),
            path: None,
            selected: Default::default(),
            clipboard: Vec::new(),
            playhead: 0.0,
            stop_at: None,
            player: None,
            thumbs: thumbs::Thumbs::new(ctx.clone(), audio.clone()),
            audio,
            preview: preview::Preview::new(ctx),
            preview_quality: 540,
            view: Default::default(),
            move_mode: false,
            move_drag: None,
            panels: Default::default(),
            jobs: Default::default(),
            environment: Default::default(),
            message: None,
            allow_close: false,
            persist: false,
            last_autosave: std::time::Instant::now(),
            autosaved: None,
        }
    }

    fn status(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), false));
    }

    fn error(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), true));
    }

    fn dirty(&self) -> bool {
        self.project != self.saved
    }

    fn seek(&mut self, t: f64) {
        self.stop_at = None;
        self.playhead = t.max(0.0);
        if self.player.is_some() {
            self.player = Some(player::Player::new(self.shared.clone(), self.audio.clone(), self.playhead));
        }
    }

    fn toggle_play(&mut self) {
        self.stop_at = None;
        if self.player.take().is_some() {
            return;
        }
        if self.playhead >= self.project.duration() - 0.01 {
            self.playhead = 0.0;
        }
        if self.project.duration() > 0.0 {
            self.player = Some(player::Player::new(self.shared.clone(), self.audio.clone(), self.playhead));
        }
    }

    /// 逐格移動並對齊影格邊界。
    fn step(&mut self, delta: f64) {
        let frame = 1.0 / self.project.fps;
        self.seek((((self.playhead + delta) / frame).round()) * frame);
    }

    fn snapshot_dialog(&mut self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new().add_filter("PNG", &["png"]).set_file_name("frame.png").save_file() else {
            return;
        };
        let (project, t) = (self.project.clone(), self.playhead);
        self.jobs.spawn(ctx, "擷取畫面", move |_| {
            export::snapshot(&project, t, project.width, project.height, &path)?;
            Ok(Box::new(move |_: &mut Project| Ok(format!("已儲存 {}", path.display()))))
        });
    }

    /// 在播放點分割所有選取的片段，之後選取後半段。
    fn split_selected(&mut self) {
        self.split_selected_at(self.playhead);
    }

    fn split_selected_at(&mut self, at: f64) {
        let ids = self.editable_selection();
        match self.project.split_clips(&ids, at) {
            Ok(right) if !right.is_empty() => self.selected.replace(right),
            Ok(_) => {}
            Err(e) => self.error(e.to_string()),
        }
    }

    /// 選取片段與它連動的影像／聲音。
    fn select_clip(&mut self, id: u64) {
        self.selected.replace(self.project.linked(id));
    }

    /// 選取多個片段，連動的片段一起選。
    fn select_clips(&mut self, ids: Vec<u64>) {
        self.selected.replace(ids);
        self.include_linked();
    }

    fn include_linked(&mut self) {
        let linked = self.selected.items().iter().flat_map(|&id| self.project.linked(id)).collect::<Vec<_>>();
        // `include` 會略過已選取的；重複的連動片段先去掉。
        let mut unique = Vec::new();
        for id in linked {
            if !unique.contains(&id) {
                unique.push(id);
            }
        }
        self.selected.include(unique);
    }

    /// Ctrl 點擊。只選一個片段時可單獨調整它；選到多組時，各組的影像與聲音一起選。
    fn toggle_clip(&mut self, id: u64) {
        let group = self.project.linked(id);
        let current = self.selected.items().to_vec();
        let inside = current.iter().all(|i| group.contains(i));
        if current == [id] {
            self.selected.clear();
        } else if current.is_empty() || (inside && current.len() == group.len()) {
            self.selected.set(id);
        } else if inside {
            self.selected.replace(group);
        } else if self.selected.contains(&id) {
            self.selected.retain(|i| !group.contains(i));
            self.include_linked();
        } else {
            // 剛點的這組放在最後，成為主要項目。
            let mut ids: Vec<u64> = current.into_iter().filter(|i| !group.contains(i)).collect();
            ids.extend(group);
            self.select_clips(ids);
        }
    }

    /// 剛好選取一組連動的影像與聲音時，回傳 (影像, 聲音)。
    fn selected_pair(&self) -> Option<(u64, u64)> {
        let &[a, b] = self.selected.items() else { return None };
        let (x, y) = (self.project.clip(a)?, self.project.clip(b)?);
        if x.link.is_none() || x.link != y.link || x.content.is_visual() == y.content.is_visual() {
            return None;
        }
        Some(if x.content.is_visual() { (a, b) } else { (b, a) })
    }

    fn editable(&self, id: u64) -> bool {
        self.project.find(id).is_some_and(|(t, _)| !self.project.tracks[t].locked)
    }

    /// 選取中且軌道未鎖定的片段。
    fn editable_selection(&self) -> Vec<u64> {
        self.selected.items().iter().copied().filter(|&id| self.editable(id)).collect()
    }

    fn delete_selected(&mut self, ripple: bool) {
        for id in self.editable_selection() {
            if ripple {
                self.project.ripple_delete(id);
            } else {
                self.project.remove_clip(id);
            }
        }
        let project = &self.project;
        self.selected.retain(|&id| project.clip(id).is_some());
    }

    /// 把指定片段放進剪貼簿。
    fn copy_clips(&mut self, ctx: &egui::Context, ids: &[u64]) {
        let mut clips: Vec<(u64, Clip)> = ids
            .iter()
            .filter_map(|&id| self.project.find(id))
            .map(|(t, c)| (self.project.tracks[t].id, self.project.tracks[t].clips[c].clone()))
            .collect();
        if clips.is_empty() {
            return;
        }
        clips.sort_by(|a, b| a.1.start.total_cmp(&b.1.start));
        // 系統剪貼簿是空的時候 Ctrl+V 不會送出貼上事件，所以放一段說明文字。
        ctx.copy_text(format!("OwnCut 片段 ×{}", clips.len()));
        self.status(format!("已複製 {} 個片段，按 Ctrl+V 貼到播放點", clips.len()));
        self.clipboard = clips;
    }

    fn copy_selected(&mut self, ctx: &egui::Context) {
        let ids = self.selected.items().to_vec();
        self.copy_clips(ctx, &ids);
    }

    /// 剪下只處理未鎖定軌道上的片段。
    fn cut_selected(&mut self, ctx: &egui::Context) {
        let ids = self.editable_selection();
        self.copy_clips(ctx, &ids);
        self.delete_selected(false);
    }

    /// 貼到播放點並選取貼上的片段。
    fn paste(&mut self) {
        if self.clipboard.is_empty() {
            return self.error("剪貼簿裡沒有片段，請先用 Ctrl+C 複製");
        }
        let pasted = self.project.paste_clips(&self.clipboard, self.playhead);
        self.selected.replace(pasted);
    }

    /// 再製選取的片段，整組接在原本範圍之後並保持相對位置。
    fn duplicate_selected(&mut self) {
        let ids = self.selected.items().to_vec();
        let clips: Vec<&Clip> = ids.iter().filter_map(|&id| self.project.clip(id)).collect();
        if clips.is_empty() {
            return;
        }
        let first = clips.iter().map(|c| c.start).fold(f64::MAX, f64::min);
        let last = clips.iter().map(|c| c.end()).fold(0.0, f64::max);
        let copies = self.project.duplicate_clips(&ids, last - first);
        self.selected.replace(copies);
    }

    /// 套用特效到片段。目標在多選之中時，整組一起套用；已有同一特效則更新參數。
    fn apply_effect(&mut self, effect: Effect, target: Option<u64>) {
        if let Some(id) = target.filter(|id| !self.selected.contains(id)) {
            self.select_clip(id);
        }
        let (mut applied, mut updated, mut present, mut skipped) = (0, 0, 0, 0);
        for id in self.selected.items().to_vec() {
            let editable = self.editable(id);
            let follows = self.has_selected_picture(id);
            match self.project.clip_mut(id) {
                Some(c) if editable && c.content.is_visual() => {
                    match c.effects.iter_mut().find(|e| e.kind == effect.kind) {
                        None => {
                            c.effects.push(effect.clone());
                            applied += 1;
                        }
                        // 有關鍵影格的特效不覆蓋，以免毀掉動畫。
                        Some(e) if !e.amount.is_animated() && *e != effect => {
                            *e = effect.clone();
                            updated += 1;
                        }
                        Some(_) => present += 1,
                    }
                }
                // 跟著影像一起選到的聲音不算略過。
                Some(_) if editable && follows => {}
                _ => skipped += 1,
            }
        }
        let name = effect.kind.label();
        if applied + updated > 0 {
            self.panels.inspector_tab = inspector::InspectorTab::Effects;
            let note = if skipped > 0 { format!("（略過 {skipped} 個音訊或鎖定的片段）") } else { String::new() };
            self.status(format!("已套用「{name}」到 {} 個片段{note}", applied + updated));
        } else if present > 0 {
            self.status(format!("片段已經有「{name}」特效"));
        } else if skipped > 0 {
            self.error("音訊或鎖定軌道上的片段無法套用特效");
        } else {
            self.error("請先選取片段，或把特效拖到時間軸的片段上");
        }
    }

    /// 與 `id` 連動的影像片段是否也在選取中。
    fn has_selected_picture(&self, id: u64) -> bool {
        self.project.linked(id).into_iter().any(|other| {
            other != id && self.selected.contains(&other) && self.project.clip(other).is_some_and(|c| c.content.is_visual())
        })
    }

    /// 在片段開頭加上轉場。目標在多選之中時，整組一起套用。
    fn apply_transition(&mut self, transition: ClipTransition, target: Option<u64>) {
        if let Some(id) = target.filter(|id| !self.selected.contains(id)) {
            self.select_clip(id);
        }
        let ids = self.selected.items().to_vec();
        self.set_transitions(transition, &ids);
        if let Some(id) = self.selected.primary() {
            self.show_transition(id);
        }
    }

    /// 停在片段開頭轉場的中段，讓預覽畫面直接反映參數調整。
    fn show_transition(&mut self, id: u64) {
        self.panels.inspector_tab = inspector::InspectorTab::Animation;
        let span = self.project.find(id).and_then(|(t, c)| {
            let track = &self.project.tracks[t];
            track.transition_span(&track.clips[c])
        });
        if let Some((from, to)) = span.filter(|_| self.player.is_none()) {
            self.seek((from + to) / 2.0);
        }
    }

    /// 播放一小段後自動停下。
    fn play_range(&mut self, from: f64, to: f64) {
        self.player = None;
        self.seek(from);
        self.toggle_play();
        self.stop_at = Some(to);
    }

    fn apply_transition_everywhere(&mut self, transition: ClipTransition) {
        let ids: Vec<u64> = self.project.clips().map(|c| c.id).collect();
        self.set_transitions(transition, &ids);
    }

    /// 片段是否可以加轉場：未鎖定的影像軌，且前面緊接著另一段。
    fn has_junction(&self, id: u64) -> bool {
        self.project.find(id).is_some_and(|(t, c)| {
            let track = &self.project.tracks[t];
            track.kind == TrackKind::Video && !track.locked && track.previous_adjacent(&track.clips[c]).is_some()
        })
    }

    fn set_transitions(&mut self, transition: ClipTransition, ids: &[u64]) {
        let targets: Vec<u64> = ids.iter().copied().filter(|&id| self.has_junction(id)).collect();
        for &id in &targets {
            if let Some(c) = self.project.clip_mut(id) {
                c.transition = Some(transition);
            }
        }
        if targets.is_empty() {
            self.error("轉場需要加在兩段緊鄰畫面的交界（套在後面那一段），請先讓片段首尾相接");
        } else {
            let name = transition.kind.label();
            self.status(format!("已在 {} 個交界加入「{name}」轉場，可在右側面板調整參數", targets.len()));
        }
    }

    fn remove_track(&mut self, index: usize) {
        if self.project.tracks.get(index).is_some_and(|t| !t.locked) {
            let name = self.project.tracks[index].name.clone();
            self.project.remove_track(index);
            let project = &self.project;
            self.selected.retain(|&id| project.clip(id).is_some());
            self.status(format!("已刪除軌道「{name}」，按 Ctrl+Z 可復原"));
        }
    }

    fn remember_media(&mut self, path: &Path) {
        if !self.panels.media.iter().any(|p| p == path) {
            self.panels.media.push(path.to_path_buf());
        }
    }

    /// 把素材依序接在播放點之後；影片的聲音會分到音訊軌。
    fn add_to_timeline(&mut self, paths: &[PathBuf]) {
        let mut start = self.playhead;
        let mut added = Vec::new();
        for path in paths {
            match ops::clip_from_file(path, start) {
                Ok(clip) => {
                    start = clip.end();
                    let ids = ops::add_separated(&mut self.project, clip);
                    for &id in &ids {
                        self.warm_audio(id);
                    }
                    // 影像片段放最後，成為屬性面板顯示的主要項目。
                    added.extend(ids.into_iter().rev());
                    self.remember_media(path);
                }
                Err(e) => self.error(format!("無法加入素材 {}：{e:#}", path.display())),
            }
        }
        if !added.is_empty() {
            self.selected.replace(added);
        }
    }

    /// 先在背景解碼聲音，按播放時就不會缺音。
    fn warm_audio(&self, id: u64) {
        if let Some(c) = self.project.clip(id).filter(|c| c.content.has_audio()) {
            if let Some(p) = c.content.path() {
                self.audio.try_get(p, c.speed);
            }
        }
    }

    fn import_dialog(&mut self) {
        let files = rfd::FileDialog::new()
            .add_filter("媒體", &["mp4", "mov", "mkv", "webm", "avi", "m4v", "gif", "mp3", "wav", "m4a", "aac", "flac", "ogg", "opus", "png", "jpg", "jpeg", "webp", "bmp"])
            .add_filter("所有檔案", &["*"])
            .pick_files();
        self.add_to_timeline(&files.unwrap_or_default());
    }

    fn reset_to(&mut self, project: Project, path: Option<PathBuf>) {
        // 背景工作的片段編號屬於舊專案，必須取消；安裝類工作與專案無關。
        self.jobs.cancel_except(&[updates::JOB_FFMPEG, updates::JOB_DENO, updates::JOB_UPDATE, JOB_YTDLP]);
        self.player = None;
        self.committed = project.clone();
        self.saved = project.clone();
        self.project = project;
        self.undo.clear();
        self.redo.clear();
        self.path = path;
        self.selected.clear();
        self.panels.media_selected.clear();
        self.playhead = 0.0;
        self.view = Default::default();
    }

    fn confirm_discard(&mut self) -> bool {
        if !self.dirty() {
            return true;
        }
        let yes = rfd::MessageDialog::new()
            .set_title("尚未儲存")
            .set_description("目前的變更尚未儲存，確定要放棄嗎？（自動備份的草稿也會一併刪除）")
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes;
        if yes && self.persist {
            session::clear_draft();
            self.autosaved = None;
        }
        yes
    }

    /// 把素材庫換成專案用到的檔案。
    fn rebuild_media(&mut self, project: &Project) {
        self.panels.media.clear();
        for c in project.clips() {
            if let Some(p) = c.content.path() {
                self.remember_media(&p.to_path_buf());
            }
        }
    }

    /// 啟動時回到上次的狀態：優先還原未儲存的草稿，否則開啟上次的專案檔。
    fn restore_session(&mut self) {
        let last = session::last_path();
        if let Some(draft) = session::read_draft() {
            // 以磁碟上的專案作為「已儲存」基準，草稿就會顯示為未儲存的變更。
            let baseline = last.as_deref().and_then(|p| Project::load(p).ok());
            self.rebuild_media(&draft);
            self.reset_to(draft.clone(), last.filter(|_| baseline.is_some()));
            self.saved = baseline.unwrap_or_default();
            self.autosaved = Some(draft);
            self.status(format!("已還原上次未儲存的編輯（備份在 {}）", session::draft_path().display()));
        } else if let Some(path) = last {
            self.load(&path);
        }
    }

    /// 定時備份未儲存的編輯；回到已儲存的狀態時刪除草稿。
    fn autosave(&mut self, ctx: &egui::Context) {
        if !self.persist {
            return;
        }
        if !self.dirty() {
            if self.autosaved.take().is_some() {
                session::clear_draft();
            }
            return;
        }
        let interval = std::time::Duration::from_secs(session::AUTOSAVE_SECS);
        let busy = ctx.input(|i| i.pointer.any_down());
        if self.last_autosave.elapsed() >= interval && !busy && self.autosaved.as_ref() != Some(&self.project) {
            self.last_autosave = std::time::Instant::now();
            if session::write_draft(&self.project).is_ok() {
                self.autosaved = Some(self.project.clone());
            }
        }
        ctx.request_repaint_after(interval);
    }

    fn load(&mut self, path: &Path) {
        match Project::load(path) {
            Ok(p) => {
                let media: Vec<PathBuf> = p.clips().filter_map(|c| c.content.path().map(Path::to_path_buf)).collect();
                self.reset_to(p, Some(path.to_path_buf()));
                self.panels.media.clear();
                for m in media {
                    self.remember_media(&m);
                }
                if self.persist {
                    session::remember(Some(path));
                }
                self.status(format!("已開啟 {}", path.display()));
            }
            Err(e) => self.error(format!("{e:#}")),
        }
    }

    fn open_dialog(&mut self) {
        if !self.confirm_discard() {
            return;
        }
        if let Some(p) = rfd::FileDialog::new().add_filter("OwnCut 專案", &["json"]).pick_file() {
            self.load(&p);
        }
    }

    fn save(&mut self, choose: bool) {
        let path = self.path.clone().filter(|_| !choose).or_else(|| {
            rfd::FileDialog::new()
                .add_filter("OwnCut 專案", &["json"])
                .set_file_name(format!("{}.json", self.project.name))
                .save_file()
        });
        let Some(path) = path else { return };
        match self.project.save(&path) {
            Ok(()) => {
                self.saved = self.project.clone();
                if self.persist {
                    session::remember(Some(&path));
                    session::clear_draft();
                    self.autosaved = None;
                }
                self.status(format!("已儲存 {}", path.display()));
                self.path = Some(path);
            }
            Err(e) => self.error(format!("{e:#}")),
        }
    }

    fn undo(&mut self) {
        if let Some(p) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.committed, p.clone()));
            self.project = p;
        }
    }

    fn redo(&mut self) {
        if let Some(p) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.committed, p.clone()));
            self.project = p;
        }
    }

    // ───── 背景工作 ─────

    fn media_clip(&self, id: u64) -> Result<(Clip, PathBuf)> {
        let clip = self.project.clip(id).context("找不到片段")?.clone();
        let path = clip.content.path().context("這個片段沒有素材檔案")?.to_path_buf();
        Ok((clip, path))
    }

    fn start_export(&mut self, ctx: &egui::Context, settings: ExportSettings) {
        let project = self.project.clone();
        self.jobs.spawn(ctx, JOB_EXPORT, move |task| {
            export::export(&project, &settings, task)?;
            Ok(Box::new(move |_: &mut Project| Ok(format!("已匯出 {}", settings.output.display()))))
        });
    }

    fn start_download(&mut self, ctx: &egui::Context) {
        let url = self.panels.url.clone();
        let dir = self.panels.download_dir.clone();
        let options = self.panels.download_options.clone();
        let start = self.playhead;
        self.jobs.spawn(ctx, JOB_DOWNLOAD, move |task| {
            let file = download::download(&url, &dir, &options, task)?;
            let clip = ops::clip_from_file(&file, start)?;
            Ok(Box::new(move |p: &mut Project| {
                ops::add_separated(p, clip);
                Ok(format!("已下載並匯入 {}", file.display()))
            }))
        });
    }

    fn start_update_yt_dlp(&mut self, ctx: &egui::Context) {
        self.jobs.spawn(ctx, JOB_YTDLP, |task| {
            let result = download::update_yt_dlp(task)?;
            Ok(Box::new(move |_: &mut Project| Ok(format!("yt-dlp：{result}"))))
        });
    }

    fn start_subtitles(&mut self, ctx: &egui::Context, id: u64) {
        let (clip, path) = match self.media_clip(id) {
            Ok(v) => v,
            Err(e) => return self.error(e.to_string()),
        };
        let options = self.panels.subtitle.clone();
        self.jobs.spawn(ctx, JOB_SUBTITLE, move |task| {
            let used = clip.duration * clip.speed;
            let segments = subtitles::transcribe(&path, clip.source_in, used, &options, task)?;
            Ok(Box::new(move |p: &mut Project| {
                // 依片段目前位置對齊；期間若被裁切，超出部分自動略過。
                let now = p.clip(id).context("原片段已被刪除")?;
                let origin = now.start - (now.source_in - clip.source_in) / now.speed;
                let (start, end, speed) = (now.start, now.end(), now.speed);
                let visible: Vec<_> = segments
                    .into_iter()
                    .filter(|s| origin + s.end / speed > start && origin + s.start / speed < end)
                    .map(|mut s| {
                        s.start = s.start.max((start - origin) * speed);
                        s
                    })
                    .collect();
                let n = ops::add_subtitles(p, &visible, origin, speed, end).len();
                Ok(if n == 0 { "沒有辨識到語音".into() } else { format!("已加入 {n} 段字幕") })
            }))
        });
    }

    fn start_separate(&mut self, ctx: &egui::Context, id: u64) {
        let (_, path) = match self.media_clip(id) {
            Ok(v) => v,
            Err(e) => return self.error(e.to_string()),
        };
        let gpu = self.panels.use_gpu;
        self.jobs.spawn(ctx, JOB_SEPARATE, move |task| {
            let stems = separate::separate(&path, gpu, task)?;
            Ok(Box::new(move |p: &mut Project| {
                ops::apply_stems(p, id, &stems)?;
                Ok("已分離成人聲與伴奏兩條音軌，原片段已靜音".into())
            }))
        });
    }

    fn start_matte(&mut self, ctx: &egui::Context, id: u64, kind: MatteModel) {
        let (clip, path) = match self.media_clip(id) {
            Ok(v) => v,
            Err(e) => return self.error(e.to_string()),
        };
        let gpu = self.panels.use_gpu;
        self.jobs.spawn(ctx, JOB_MATTE, move |task| {
            let used = clip.duration * clip.speed;
            let matte = matting::remove_background(&path, clip.source_in, used, kind, gpu, task)?;
            Ok(Box::new(move |p: &mut Project| {
                p.clip_mut(id).context("原片段已被刪除")?.matte = Some(matte);
                Ok("背景移除完成，把其他素材放在下層軌道即可換背景".into())
            }))
        });
    }

    fn start_tts(&mut self, ctx: &egui::Context) {
        let (text, options) = (self.panels.tts_text.clone(), self.panels.tts.clone());
        let start = self.playhead;
        self.jobs.spawn(ctx, JOB_TTS, move |task| {
            let file = tts::synthesize(&text, &options, task)?;
            let mut clip = ops::clip_from_file(&file, start)?;
            clip.name = format!("配音｜{}", text.chars().take(12).collect::<String>());
            Ok(Box::new(move |p: &mut Project| {
                p.add_clip(clip);
                Ok("已加入配音".into())
            }))
        });
    }

    fn start_install_edge(&mut self, ctx: &egui::Context) {
        let voices = self.panels.voices.clone();
        self.jobs.spawn(ctx, JOB_TTS, move |task| {
            tts::install_edge(task)?;
            let list = tts::voices();
            *voices.lock().unwrap_or_else(|e| e.into_inner()) = Some(list);
            Ok(Box::new(|_: &mut Project| Ok("edge-tts 安裝完成".into())))
        });
    }

    fn apply_finished_jobs(&mut self) {
        for (name, result) in self.jobs.finished() {
            match result.and_then(|apply| apply(&mut self.project)) {
                Ok(message) => {
                    let media: Vec<PathBuf> =
                        self.project.clips().filter_map(|c| c.content.path().map(Path::to_path_buf)).collect();
                    for m in media {
                        self.remember_media(&m);
                    }
                    self.status(message);
                }
                Err(e) => self.error(format!("{name}失敗：{e:#}")),
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let pressed = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::S) {
            self.save(true);
        } else if pressed(Modifiers::COMMAND, Key::S) {
            self.save(false);
        }
        if pressed(Modifiers::COMMAND, Key::O) {
            self.open_dialog();
        }
        if pressed(Modifiers::COMMAND, Key::I) {
            self.import_dialog();
        }
        // 打字時其餘快捷鍵讓給文字框。
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        // Ctrl+C／X／V 由系統轉成剪貼簿事件，不會以按鍵送達。
        let clipboard: Vec<egui::Event> = ctx.input(|i| {
            let wanted = |e: &&egui::Event| {
                matches!(e, egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) | egui::Event::PasteImage(_))
            };
            i.events.iter().filter(wanted).cloned().collect()
        });
        for event in clipboard {
            match event {
                egui::Event::Copy => self.copy_selected(ctx),
                egui::Event::Cut => self.cut_selected(ctx),
                _ => self.paste(),
            }
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || pressed(Modifiers::COMMAND, Key::Y) {
            self.redo();
        } else if pressed(Modifiers::COMMAND, Key::Z) {
            self.undo();
        }
        if pressed(Modifiers::COMMAND, Key::A) {
            self.selected.replace(self.project.clips().map(|c| c.id).collect());
        }
        if pressed(Modifiers::COMMAND, Key::D) {
            self.duplicate_selected();
        }
        if pressed(Modifiers::NONE, Key::Space) {
            self.toggle_play();
        }
        if pressed(Modifiers::NONE, Key::S) {
            self.split_selected();
        }
        if pressed(Modifiers::SHIFT, Key::Delete) {
            self.delete_selected(true);
        } else if pressed(Modifiers::NONE, Key::Delete) {
            self.delete_selected(false);
        }
        let frame = 1.0 / self.project.fps;
        if pressed(Modifiers::NONE, Key::ArrowLeft) {
            self.step(-frame);
        }
        if pressed(Modifiers::NONE, Key::ArrowRight) {
            self.step(frame);
        }
        if pressed(Modifiers::NONE, Key::Home) {
            self.seek(0.0);
        }
        if pressed(Modifiers::NONE, Key::End) {
            self.seek(self.project.duration());
        }
    }
}

impl App {
    fn layout(&mut self, ui: &mut egui::Ui) {
        // 復原、背景工作等可能讓選取的片段消失。
        let project = &self.project;
        self.selected.retain(|&id| project.clip(id).is_some());
        egui::Panel::top("menu")
            .exact_size(52.0)
            .frame(theme::panel(theme::PANEL, 10))
            .show(ui, |ui| chrome::top_bar(self, ui));
        egui::Panel::bottom("status").frame(theme::panel(theme::BG, 6)).show(ui, |ui| chrome::status_bar(self, ui));
        // 各面板大小跟著視窗調整，保留足夠的預覽空間。
        let window = ui.ctx().content_rect().size();
        let (width, height) = (window.x, window.y);
        let timeline_max = (height - 430.0).max(240.0);
        egui::Panel::bottom("timeline")
            .resizable(true)
            .default_size((height * 0.43).min(timeline_max))
            .size_range(220.0..=timeline_max)
            .frame(theme::panel(theme::PANEL, 10))
            .show(ui, |ui| timeline::show(self, ui));
        egui::Panel::left("rail")
            .resizable(false)
            .exact_size(chrome::RAIL_W)
            .frame(theme::panel(theme::BG, 6))
            .show(ui, |ui| chrome::rail(self, ui));
        egui::Panel::left("tools")
            .resizable(true)
            .default_size((width * 0.21).clamp(260.0, 320.0))
            .size_range(260.0..=(width * 0.28).max(260.0))
            .frame(theme::panel(theme::PANEL, 14))
            .show(ui, |ui| panels::show(self, ui));
        egui::Panel::right("inspector")
            .resizable(true)
            .default_size((width * 0.24).clamp(310.0, 360.0))
            .size_range(310.0..=(width * 0.29).max(310.0))
            .frame(theme::panel(theme::PANEL, 12))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("inspector_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| inspector::show(self, ui));
            });
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| transport::show(self, ui));
        library::drag_preview(ui.ctx());
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.apply_finished_jobs();
        self.shortcuts(&ctx);

        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        let (projects, media): (Vec<PathBuf>, Vec<PathBuf>) =
            dropped.into_iter().partition(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")));
        if let Some(p) = projects.first() {
            if self.confirm_discard() {
                self.load(p);
            }
        }
        if !media.is_empty() {
            self.add_to_timeline(&media);
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            if self.confirm_discard() {
                self.allow_close = true;
                self.jobs.cancel_all();
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }

        if let Some(player) = &self.player {
            self.playhead = player.position();
            if self.playhead >= self.project.duration() {
                self.playhead = self.project.duration();
                self.player = None;
            }
            if let Some(end) = self.stop_at.filter(|&end| self.playhead >= end) {
                self.playhead = end;
                self.player = None;
                self.stop_at = None;
            }
            ctx.request_repaint();
        }

        self.thumbs.update();
        self.autosave(&ctx);
        self.layout(ui);
        panels::export_window(self, &ctx);
        updates::ffmpeg_window(self, &ctx);
        self.apply_update(&ctx);

        // 專案有變動時更新快照。
        if *self.shared != self.project {
            self.shared = Arc::new(self.project.clone());
            if let Some(p) = &self.player {
                p.set_project(self.shared.clone());
            }
        }
        // 拖曳或打字結束後才記一步復原。
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.text_edit_focused();
        if !busy && self.project != self.committed {
            self.undo.push(std::mem::replace(&mut self.committed, self.project.clone()));
            if self.undo.len() > HISTORY_LIMIT {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        self.preview.update(&ctx, &self.shared, self.playhead, self.preview_quality);

        let title = format!(
            "{}{} - OwnCut",
            if self.dirty() { "● " } else { "" },
            self.path
                .as_ref()
                .and_then(|p| p.file_name())
                .map_or_else(|| self.project.name.clone(), |n| n.to_string_lossy().into_owned())
        );
        if ctx.input(|i| i.viewport().title.as_deref() != Some(title.as_str())) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }
}
