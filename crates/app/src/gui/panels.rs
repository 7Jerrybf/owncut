//! 左側功能面板與匯出視窗。

use super::icons::{self, Icon};
use super::inspector::InspectorTab;
use super::library::{self, Library};
use super::selection::Selection;
use super::theme;
use super::{App, JOB_DOWNLOAD, JOB_EXPORT, JOB_TTS, JOB_YTDLP};
use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use owncut_core::ai::subtitles;
use owncut_core::anim::Transition;
use owncut_core::export::{
    Codec, ExportSettings, Fit, Format, GIF_FPS, PRESETS, Platform, size_for, size_for_aspect,
};
use owncut_core::ops::{self, TitleStyle};
use owncut_core::tts::{self, Engine, Voice};
use owncut_core::{Clip, Content, Project, download, srt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Media,
    Effects,
    Transitions,
    Text,
    Download,
    Subtitle,
    Speech,
}

pub struct Panels {
    pub tab: Tab,
    /// 右側屬性面板目前的分頁。
    pub inspector_tab: InspectorTab,
    /// 媒體庫的搜尋字串。
    pub search: String,
    pub media: Vec<PathBuf>,
    pub media_selected: Selection<PathBuf>,
    pub library: Library,
    pub url: String,
    pub download_dir: PathBuf,
    pub download_options: download::Options,
    pub subtitle: subtitles::Options,
    pub tts_text: String,
    pub tts: tts::Options,
    pub voices: Arc<Mutex<Option<Vec<Voice>>>>,
    voices_requested: bool,
    pub use_gpu: bool,
    pub export_open: bool,
    pub export: ExportForm,
}

impl Default for Panels {
    fn default() -> Self {
        Self {
            tab: Tab::Media,
            inspector_tab: InspectorTab::Picture,
            search: String::new(),
            media: Vec::new(),
            media_selected: Default::default(),
            library: Default::default(),
            url: String::new(),
            download_dir: download::default_dir(),
            download_options: Default::default(),
            subtitle: Default::default(),
            tts_text: "大家好，歡迎收看今天的影片。".into(),
            tts: Default::default(),
            voices: Default::default(),
            voices_requested: false,
            use_gpu: true,
            export_open: false,
            export: Default::default(),
        }
    }
}

/// 匯出視窗可選的畫面比例。
const ASPECTS: [(u32, u32); 5] = [(16, 9), (9, 16), (1, 1), (4, 5), (21, 9)];

#[derive(Clone, Copy, PartialEq)]
pub enum Aspect {
    Project,
    Ratio(u32, u32),
    Custom,
}

/// 匯出視窗目前的選擇。
#[derive(Clone)]
pub struct ExportForm {
    /// 套用中的平台預設；手動改任何設定後變回自訂。
    pub platform: Option<Platform>,
    pub path: Option<PathBuf>,
    pub format: Format,
    pub aspect: Aspect,
    /// 解析度（短邊）。
    pub short: u32,
    pub custom: (u32, u32),
    pub fit: Fit,
    /// None 表示沿用專案影格率。
    pub fps: Option<f64>,
    pub codec: Codec,
    pub hardware: bool,
    pub quality: u32,
    pub by_size: bool,
    pub target_mb: f64,
    pub audio_kbps: u32,
}

impl Default for ExportForm {
    fn default() -> Self {
        Self {
            platform: None,
            path: None,
            format: Format::Mp4,
            aspect: Aspect::Project,
            short: 1080,
            custom: (1920, 1080),
            fit: Fit::Pad,
            fps: None,
            codec: Codec::H264,
            hardware: true,
            quality: 20,
            by_size: false,
            target_mb: 25.0,
            audio_kbps: 192,
        }
    }
}

impl ExportForm {
    pub fn size(&self, project: &Project) -> (u32, u32) {
        match self.aspect {
            Aspect::Project => size_for(project, self.short),
            Aspect::Ratio(w, h) => size_for_aspect((w, h), self.short),
            Aspect::Custom => (self.custom.0 / 2 * 2, self.custom.1 / 2 * 2),
        }
    }

    pub fn apply(&mut self, platform: Platform, project: &Project) {
        let mut s = ExportSettings::new(project, "x.mp4", platform.short_side());
        platform.apply(project, &mut s);
        self.platform = Some(platform);
        self.format = platform.format();
        self.aspect = platform.aspect().map_or(Aspect::Project, |(w, h)| Aspect::Ratio(w, h));
        self.short = platform.short_side();
        self.fps = (s.fps != project.fps).then_some(s.fps);
        self.codec = s.codec;
        self.quality = s.quality;
        self.by_size = s.target_mb.is_some();
        if let Some(mb) = s.target_mb {
            self.target_mb = mb;
        }
    }

    /// 目前選擇對應的匯出設定。尚未選輸出位置時用暫時檔名，只供估算。
    pub fn settings(&self, project: &Project) -> ExportSettings {
        let output = self.output().unwrap_or_else(|| PathBuf::from(format!("x.{}", self.format.extension())));
        let mut s = ExportSettings::new(project, output, self.short);
        (s.width, s.height) = self.size(project);
        s.fit = self.fit;
        s.fps = self.fps.unwrap_or(if self.format == Format::Gif { project.fps.min(GIF_FPS) } else { project.fps });
        s.codec = self.codec;
        s.hardware = self.hardware;
        s.quality = self.quality;
        s.target_mb = (self.by_size && self.format.supports_target_size()).then_some(self.target_mb);
        s.audio_kbps = self.audio_kbps;
        s
    }

    /// 輸出路徑，副檔名跟著目前格式。
    pub fn output(&self) -> Option<PathBuf> {
        self.path.as_ref().map(|p| p.with_extension(self.format.extension()))
    }
}

fn format_size(bytes: u64) -> String {
    match bytes as f64 {
        b if b >= 1e9 => format!("{:.2} GB", b / 1e9),
        b if b >= 1e6 => format!("{:.1} MB", b / 1e6),
        b => format!("{:.0} KB", (b / 1e3).max(1.0)),
    }
}

/// 佔滿面板寬度的主要動作按鈕。
fn wide_primary(ui: &mut egui::Ui, enabled: bool, icon: Icon, text: &str) -> bool {
    let button = theme::primary(icon, text).min_size(vec2(ui.available_width(), 38.0));
    ui.add_enabled(enabled, button).clicked()
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).small().color(theme::MUTED));
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let title = match app.panels.tab {
        Tab::Media => "媒體庫",
        Tab::Effects => "特效",
        Tab::Transitions => "轉場",
        Tab::Text => "標題與圖形",
        Tab::Download => "網址下載",
        Tab::Subtitle => "字幕",
        Tab::Speech => "文字轉語音",
    };
    ui.horizontal(|ui| {
        ui.heading(title);
        if app.panels.tab == Tab::Media {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(icons::labeled(Icon::Plus, "匯入素材")).on_hover_text("Ctrl+I").clicked() {
                    app.import_dialog();
                }
            });
        }
    });
    ui.add_space(4.0);
    // 預覽與參數固定在上方，清單在下方捲動。
    match app.panels.tab {
        Tab::Effects => library::effect_detail(app, ui),
        Tab::Transitions => library::transition_detail(app, ui),
        _ => {}
    }
    egui::ScrollArea::vertical().id_salt("panel").auto_shrink([false, false]).show(ui, |ui| match app.panels.tab {
        Tab::Media => media(app, ui),
        Tab::Effects => library::effect_list(app, ui),
        Tab::Transitions => library::transition_list(app, ui),
        Tab::Text => titles(app, ui),
        Tab::Download => downloads(app, ui),
        Tab::Subtitle => subtitle_panel(app, ui),
        Tab::Speech => speech(app, ui),
    });
}

fn is_audio(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(e.to_ascii_lowercase().as_str(), "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg" | "opus")
    })
}

/// 素材卡上的操作。
enum CardAction {
    Click(egui::Modifiers),
    Add,
    Remove,
}

/// 媒體庫中的一張素材卡。
fn media_card(app: &mut App, ui: &mut egui::Ui, path: &PathBuf, width: f32) -> Option<CardAction> {
    let thumb_h = width * 9.0 / 16.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, thumb_h + 26.0), Sense::click());
    let picture = Rect::from_min_size(rect.min, vec2(width, thumb_h));
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let selected = app.panels.media_selected.contains(path);
    // 右鍵或＋按在已選取的素材上時，動作套用到整組。
    let count = if selected { app.panels.media_selected.len() } else { 1 };
    let suffix = if count > 1 { format!("（{count} 個）") } else { String::new() };
    ui.painter().rect_filled(picture, 8.0, theme::BG);
    if is_audio(path) {
        icons::image(Icon::Music, 34.0)
            .tint(theme::SUCCESS)
            .paint_at(ui, Rect::from_center_size(picture.center(), vec2(34.0, 34.0)));
    } else if let Some(texture) = app.thumbs.get(path, 1.0, 240, 136) {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(texture, picture.shrink(1.0), uv, Color32::WHITE);
    } else {
        icons::image(Icon::Image, 28.0)
            .tint(theme::MUTED)
            .paint_at(ui, Rect::from_center_size(picture.center(), vec2(28.0, 28.0)));
    }
    if selected {
        ui.painter().rect_filled(picture, 8.0, theme::ACCENT.gamma_multiply(0.22));
        let mark = Rect::from_min_size(picture.min + vec2(6.0, 6.0), vec2(20.0, 20.0));
        ui.painter().circle_filled(mark.center(), 10.0, theme::ACCENT);
        icons::image(Icon::Check, 14.0).tint(theme::ON_ACCENT).paint_at(ui, mark.shrink(3.0));
    }
    let border = if selected {
        Stroke::new(2.5, theme::ACCENT)
    } else if response.hovered() {
        Stroke::new(1.5, theme::ACCENT)
    } else {
        Stroke::new(1.5, theme::BORDER)
    };
    ui.painter().rect_stroke(picture, 8.0, border, StrokeKind::Inside);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let name_rect = Rect::from_min_max(pos2(rect.left(), picture.bottom()), rect.max);
    ui.painter().with_clip_rect(name_rect.intersect(ui.clip_rect())).text(
        pos2(name_rect.left() + 2.0, name_rect.center().y),
        Align2::LEFT_CENTER,
        &name,
        FontId::proportional(14.0),
        theme::TEXT,
    );

    // 右下角的加入按鈕（整張卡片按兩下也可以）。
    let plus = Rect::from_min_size(picture.right_bottom() - vec2(36.0, 36.0), vec2(30.0, 30.0));
    let plus_response = ui.interact(plus, response.id.with("add"), Sense::click());
    let hot = plus_response.hovered();
    let fill = if hot { theme::ACCENT } else { Color32::from_black_alpha(190) };
    ui.painter().circle_filled(plus.center(), 15.0, fill);
    icons::image(Icon::Plus, 18.0).tint(if hot { theme::ON_ACCENT } else { Color32::WHITE }).paint_at(ui, plus.shrink(6.0));

    let mut action = None;
    if plus_response.on_hover_text(format!("加到播放點{suffix}")).clicked() || response.double_clicked() {
        action = Some(CardAction::Add);
    } else if response.clicked() {
        action = Some(CardAction::Click(ui.input(|i| i.modifiers)));
    }
    response.on_hover_text(path.display().to_string()).context_menu(|ui| {
        if ui.add(icons::labeled(Icon::Plus, format!("加到播放點{suffix}"))).clicked() {
            action = Some(CardAction::Add);
            ui.close();
        }
        if ui.add(icons::labeled(Icon::Close, format!("從清單移除{suffix}"))).clicked() {
            action = Some(CardAction::Remove);
            ui.close();
        }
    });
    action
}

/// 動作的對象：點到已選取的素材就是整組（依清單順序），否則只有它自己。
fn card_targets(app: &App, path: &PathBuf) -> Vec<PathBuf> {
    let selected = &app.panels.media_selected;
    if selected.contains(path) {
        app.panels.media.iter().filter(|p| selected.contains(p)).cloned().collect()
    } else {
        vec![path.clone()]
    }
}

fn remove_media(app: &mut App, targets: &[PathBuf]) {
    app.panels.media.retain(|p| !targets.contains(p));
    app.panels.media_selected.retain(|p| !targets.contains(p));
}

fn media(app: &mut App, ui: &mut egui::Ui) {
    ui.add(
        egui::TextEdit::singleline(&mut app.panels.search)
            .hint_text("搜尋素材")
            .margin(vec2(10.0, 6.0))
            .desired_width(f32::INFINITY),
    );
    let query = app.panels.search.trim().to_lowercase();
    let matches = |p: &PathBuf| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains(&query));
    let files: Vec<PathBuf> = app.panels.media.iter().filter(|p| query.is_empty() || matches(p)).cloned().collect();
    if let Some(first) = app.panels.media_selected.primary() {
        let targets = card_targets(app, &first);
        theme::card(ui, |ui| {
            ui.label(egui::RichText::new(format!("已選 {} 個素材", targets.len())).strong());
            ui.horizontal_wrapped(|ui| {
                if ui.add(theme::primary(Icon::Plus, "依序加入")).clicked() {
                    app.add_to_timeline(&targets);
                }
                if ui.add(icons::labeled(Icon::Trash, "移除")).on_hover_text("只從清單移除，不刪除檔案").clicked() {
                    remove_media(app, &targets);
                }
                if ui.button("取消選取").clicked() {
                    app.panels.media_selected.clear();
                }
            });
        });
    }
    let gap = ui.spacing().item_spacing.x;
    let columns = ((ui.available_width() + gap) / (130.0 + gap)).floor().max(1.0);
    let width = ((ui.available_width() - gap * (columns - 1.0)) / columns).floor();
    let mut pending = None;
    ui.horizontal_wrapped(|ui| {
        for path in &files {
            if let Some(action) = media_card(app, ui, path, width) {
                pending = Some((path.clone(), action));
            }
        }
    });
    if files.is_empty() && !app.panels.media.is_empty() {
        hint(ui, "找不到符合的素材。");
    }
    ui.add_space(4.0);
    hint(ui, "可拖放檔案進視窗。Ctrl／Shift＋點擊可多選，按＋或按兩下加到播放點。");
    let Some((path, action)) = pending else { return };
    match action {
        CardAction::Click(modifiers) => app.panels.media_selected.click(path, modifiers, |a, b| {
            let index = |p: &PathBuf| files.iter().position(|f| f == p);
            match (index(a), index(b)) {
                (Some(i), Some(j)) => files[i.min(j)..=i.max(j)].to_vec(),
                _ => vec![b.clone()],
            }
        }),
        CardAction::Add => {
            let targets = card_targets(app, &path);
            app.add_to_timeline(&targets);
        }
        CardAction::Remove => {
            let targets = card_targets(app, &path);
            remove_media(app, &targets);
        }
    }
}

fn titles(app: &mut App, ui: &mut egui::Ui) {
    hint(ui, "點選樣式，加到播放點位置。");
    let size = vec2(ui.available_width(), 42.0);
    for style in TitleStyle::ALL {
        let icon = if style == TitleStyle::Caption { Icon::Captions } else { Icon::Type };
        if ui.add(icons::labeled(icon, style.label()).min_size(size)).clicked() {
            let clip = ops::title_clip(style, style.label(), app.playhead, ops::STILL_DURATION);
            app.selected.set(app.project.add_clip(clip));
        }
    }
    if ui.add(icons::labeled(Icon::Sparkle, "打字機標題").min_size(size)).clicked() {
        let mut clip = ops::title_clip(TitleStyle::Title, "逐字出現的標題", app.playhead, ops::STILL_DURATION);
        clip.animations.enter = Transition::Typewriter;
        clip.animations.enter_duration = 1.5;
        app.selected.set(app.project.add_clip(clip));
    }
    ui.separator();
    if ui.add(icons::labeled(Icon::Square, "色塊／背景").min_size(size)).clicked() {
        let clip = Clip::new("色塊", Content::Solid { color: [30, 60, 120, 255] }, app.playhead, ops::STILL_DURATION);
        app.selected.set(app.project.add_clip(clip));
    }
}

fn downloads(app: &mut App, ui: &mut egui::Ui) {
    ui.label("貼上 YouTube 或其他網站的影片網址");
    ui.add(
        egui::TextEdit::singleline(&mut app.panels.url)
            .hint_text("https://…")
            .margin(vec2(10.0, 8.0))
            .desired_width(f32::INFINITY),
    );
    let o = &mut app.panels.download_options;
    ui.checkbox(&mut o.audio_only, "只下載聲音");
    if !o.audio_only {
        egui::ComboBox::from_label("畫質上限")
            .selected_text(o.max_height.map_or("最佳".into(), |h| format!("{h}p")))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut o.max_height, None, "最佳");
                for h in [2160, 1440, 1080, 720, 480] {
                    ui.selectable_value(&mut o.max_height, Some(h), format!("{h}p"));
                }
            });
    }
    ui.horizontal(|ui| {
        if ui.add(icons::labeled(Icon::Folder, "儲存位置")).clicked() {
            if let Some(d) = rfd::FileDialog::new().pick_folder() {
                app.panels.download_dir = d;
            }
        }
        let dir = app.panels.download_dir.display().to_string();
        ui.add(egui::Label::new(egui::RichText::new(&dir).small()).truncate()).on_hover_text(dir);
    });
    // 更新 yt-dlp 時會替換執行檔，兩者不能同時進行。
    let idle = !app.jobs.is_running(JOB_DOWNLOAD) && !app.jobs.is_running(JOB_YTDLP);
    let ready = !app.panels.url.trim().is_empty() && idle;
    if wide_primary(ui, ready, Icon::Download, "下載並匯入") {
        app.start_download(ui.ctx());
    }
    if ui.add_enabled(idle, egui::Button::new("更新 yt-dlp")).on_hover_text("下載失敗時先更新再試一次").clicked() {
        app.start_update_yt_dlp(ui.ctx());
    }
    super::updates::js_runtime_notice(app, ui);
    ui.separator();
    hint(ui, "請僅下載您擁有權利或授權使用的內容，並遵守各網站服務條款。");
}

fn subtitle_panel(app: &mut App, ui: &mut egui::Ui) {
    let o = &mut app.panels.subtitle;
    egui::ComboBox::from_label("模型").width(190.0).selected_text(o.model.label()).show_ui(ui, |ui| {
        for m in subtitles::WhisperModel::ALL {
            ui.selectable_value(&mut o.model, m, m.label());
        }
    });
    egui::ComboBox::from_label("語言").selected_text(o.language.clone()).show_ui(ui, |ui| {
        for (code, label) in [("auto", "自動偵測"), ("zh", "中文"), ("en", "英文"), ("ja", "日文"), ("ko", "韓文")] {
            ui.selectable_value(&mut o.language, code.to_string(), label);
        }
    });
    if o.model == subtitles::WhisperModel::Breeze && !["auto", "zh", "en"].contains(&o.language.as_str()) {
        hint(ui, "Breeze 是為台灣中文（含中英混合）訓練的，其他語言請改用 large-v3-turbo。");
    }
    ui.checkbox(&mut o.traditional, "中文轉台灣繁體");
    ui.checkbox(&mut o.translate, "翻譯成英文");
    if o.translate && o.model.for_translation() != o.model {
        hint(ui, "這個模型不支援翻譯，翻譯時改用 small。");
    }
    ui.add(egui::Slider::new(&mut o.max_chars, 8..=40).text("每段字數"));
    // 主要選取沒有聲音時（例如分離出的影像），改用選取中第一個有聲音的片段。
    let target = app
        .selected
        .items()
        .iter()
        .rev()
        .copied()
        .find(|&id| app.project.clip(id).is_some_and(|c| c.content.has_audio()));
    let ready = target.is_some() && !app.jobs.is_running(super::JOB_SUBTITLE);
    if wide_primary(ui, ready, Icon::Mic, "為選取片段產生字幕") {
        if let Some(id) = target {
            app.start_subtitles(ui.ctx(), id);
        }
    }
    if target.is_none() {
        hint(ui, "請先在時間軸點選有聲音的片段。");
    }
    hint(ui, "第一次使用會下載模型，語音辨識在本機執行。");
    ui.separator();
    ui.horizontal(|ui| {
        if ui.add(icons::labeled(Icon::Folder, "匯入 SRT")).clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("字幕", &["srt"]).pick_file() {
                let result = std::fs::read_to_string(&p).map_err(anyhow::Error::from).and_then(|s| srt::parse(&s));
                match result {
                    Ok(segments) => {
                        let n = ops::add_subtitles(&mut app.project, &segments, 0.0, 1.0, f64::MAX).len();
                        app.status(format!("匯入 {n} 段字幕"));
                    }
                    Err(e) => app.error(format!("匯入字幕失敗（需為 UTF-8）：{e:#}")),
                }
            }
        }
        if ui.add(icons::labeled(Icon::Export, "匯出 SRT")).clicked() {
            let segments = ops::subtitle_segments(&app.project);
            if segments.is_empty() {
                app.error("目前沒有字幕片段");
            } else if let Some(p) = rfd::FileDialog::new().add_filter("字幕", &["srt"]).set_file_name("subtitles.srt").save_file()
            {
                match std::fs::write(&p, srt::write(&segments)) {
                    Ok(()) => app.status(format!("已匯出 {}", p.display())),
                    Err(e) => app.error(format!("匯出失敗：{e}")),
                }
            }
        }
    });
    // 字幕清單可直接改字，點時間跳到該段。
    let mut ids: Vec<(f64, u64)> = app.project.clips().filter(|c| c.is_subtitle).map(|c| (c.start, c.id)).collect();
    ids.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut jump = None;
    for (start, id) in ids {
        let selected = app.selected.contains(&id);
        theme::card(ui, |ui| {
            let time = egui::RichText::new(super::timeline::format_time(start)).monospace().small();
            if ui.add(egui::Button::new(time).selected(selected)).on_hover_text("跳到這段").clicked() {
                jump = Some((start, id));
            }
            if let Some(Content::Text(t)) = app.project.clip_mut(id).map(|c| &mut c.content) {
                ui.add(egui::TextEdit::multiline(&mut t.text).desired_rows(1).desired_width(f32::INFINITY));
            }
        });
    }
    if let Some((t, id)) = jump {
        app.selected.set(id);
        app.seek(t);
    }
}

fn speech(app: &mut App, ui: &mut egui::Ui) {
    if !app.panels.voices_requested {
        app.panels.voices_requested = true;
        let slot = app.panels.voices.clone();
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let list = owncut_core::tts::voices();
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(list);
            ctx.request_repaint();
        });
    }
    ui.add(egui::TextEdit::multiline(&mut app.panels.tts_text).desired_rows(3).desired_width(f32::INFINITY));
    let voices = app.panels.voices.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let busy = app.jobs.is_running(JOB_TTS);
    let Some(list) = voices else {
        ui.spinner();
        return;
    };
    // 清單依自然度排列，預設用第一個。
    if app.panels.tts.voice.is_empty() {
        if let Some(v) = list.first() {
            app.panels.tts.voice = v.id.clone();
        }
    }
    let mut engine = Engine::of(&app.panels.tts.voice);
    ui.horizontal_wrapped(|ui| {
        for e in Engine::ALL {
            if ui.selectable_value(&mut engine, e, e.label()).clicked() {
                // 尚未安裝時沒有語音可選，保留代號讓面板顯示安裝按鈕。
                app.panels.tts.voice = list
                    .iter()
                    .find(|v| Engine::of(&v.id) == e)
                    .map_or_else(|| if e == Engine::Edge { "edge:".into() } else { String::new() }, |v| v.id.clone());
            }
        }
    });
    let choices: Vec<&Voice> = list.iter().filter(|v| Engine::of(&v.id) == engine).collect();
    let installed = !choices.is_empty();
    if installed {
        if !choices.iter().any(|v| v.id == app.panels.tts.voice) {
            app.panels.tts.voice = choices[0].id.clone();
        }
        let current = choices.iter().find(|v| v.id == app.panels.tts.voice).map_or("", |v| &v.label);
        egui::ComboBox::from_id_salt("voice")
            .width(ui.available_width() - 8.0)
            .truncate()
            .selected_text(current)
            .show_ui(ui, |ui| {
                for v in &choices {
                    ui.selectable_value(&mut app.panels.tts.voice, v.id.clone(), &v.label);
                }
            });
    }
    match engine {
        Engine::Edge => {
            ui.colored_label(theme::WARNING, "線上語音會把文字傳送到 Microsoft 伺服器");
            if !installed {
                hint(ui, "最自然的選擇。需要 Python，按下後會用 pip 安裝 edge-tts。");
                if wide_primary(ui, !busy, Icon::Download, "安裝 edge-tts") {
                    app.start_install_edge(ui.ctx());
                }
                return;
            }
        }
        Engine::Local => hint(ui, "離線執行。中文為主，英文會逐字母唸出。模型未標示授權，商用前請確認。"),
        Engine::System => {}
    }
    let o = &mut app.panels.tts;
    ui.add(egui::Slider::new(&mut o.rate, -10..=10).text("語速"));
    if engine == Engine::Edge {
        ui.add(egui::Slider::new(&mut o.pitch, -50..=50).text("音調"));
    }
    ui.add(egui::Slider::new(&mut o.pause, 0.0..=2.0).fixed_decimals(1).text("換行停頓（秒）"));
    let ready = installed && !app.panels.tts_text.trim().is_empty() && !busy;
    if wide_primary(ui, ready, Icon::Volume, "產生語音並加到播放點") {
        app.start_tts(ui.ctx());
    }
}

/// 匯出欄位的一列：左側標題，右側的選項可換行。
fn field(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(84.0, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(84.0);
            ui.label(egui::RichText::new(label).color(theme::MUTED));
        });
        ui.vertical(|ui| ui.horizontal_wrapped(add));
    });
}

/// 平台以外的畫面、格式與大小設定。
fn export_fields(ui: &mut egui::Ui, form: &mut ExportForm, project: &Project) {
    field(ui, "格式", |ui| {
        for f in Format::ALL {
            ui.selectable_value(&mut form.format, f, f.label());
        }
    });
    if !form.format.codecs().is_empty() && !form.format.codecs().contains(&form.codec) {
        form.codec = form.format.default_codec();
    }
    if form.format.has_video() {
        video_fields(ui, form, project);
    }
    if form.format.supports_target_size() {
        if form.codec.has_hardware() {
            ui.checkbox(&mut form.hardware, "NVIDIA 硬體編碼（不支援時自動改用 CPU）");
        }
        ui.separator();
        field(ui, "檔案大小", |ui| {
            ui.selectable_value(&mut form.by_size, false, "依畫質");
            ui.selectable_value(&mut form.by_size, true, "指定大小");
        });
        if form.by_size {
            field(ui, "目標", |ui| {
                ui.add(egui::DragValue::new(&mut form.target_mb).range(0.5..=100_000.0).speed(0.5).suffix(" MB"));
                for mb in [10.0, 25.0, 50.0, 100.0] {
                    ui.selectable_value(&mut form.target_mb, mb, format!("{mb}"));
                }
            });
        } else {
            field(ui, "畫質", |ui| {
                for (label, q) in [("高畫質", 18), ("標準", 23), ("小檔案", 28)] {
                    ui.selectable_value(&mut form.quality, q, label);
                }
            });
            ui.add(egui::Slider::new(&mut form.quality, 14..=35).text("品質（越小越清晰）"));
        }
    }
    if !matches!(form.format, Format::Gif | Format::Wav) {
        field(ui, "聲音位元率", |ui| {
            for kbps in [96, 128, 192, 320] {
                ui.selectable_value(&mut form.audio_kbps, kbps, format!("{kbps}k"));
            }
        });
    }
}

/// 有畫面的格式才需要的欄位。
fn video_fields(ui: &mut egui::Ui, form: &mut ExportForm, project: &Project) {
    let name = |a: Aspect| match a {
        Aspect::Project => "跟專案".to_string(),
        Aspect::Ratio(w, h) => format!("{w}:{h}"),
        Aspect::Custom => "自訂".into(),
    };
    let before = form.aspect;
    field(ui, "畫面比例", |ui| {
        let ratios = ASPECTS.map(|(w, h)| Aspect::Ratio(w, h));
        for a in [Aspect::Project].into_iter().chain(ratios).chain([Aspect::Custom]) {
            ui.selectable_value(&mut form.aspect, a, name(a));
        }
    });
    // 切到自訂時從目前尺寸開始改。
    if form.aspect == Aspect::Custom && before != Aspect::Custom {
        let previous = ExportForm { aspect: before, ..form.clone() };
        form.custom = previous.size(project);
    }

    field(ui, "解析度", |ui| {
        if form.aspect == Aspect::Custom {
            ui.add(egui::DragValue::new(&mut form.custom.0).range(16..=8192).speed(2));
            ui.label("×");
            ui.add(egui::DragValue::new(&mut form.custom.1).range(16..=8192).speed(2));
        } else {
            for p in PRESETS.iter() {
                ui.selectable_value(&mut form.short, p.2, p.1);
            }
            let (w, h) = form.size(project);
            ui.label(egui::RichText::new(format!("{w}×{h}")).small().color(theme::MUTED));
        }
    });

    let (w, h) = form.size(project);
    // 比例明顯不同時才需要選擇補黑邊或裁切。
    if (w as f64 / h as f64 - project.width as f64 / project.height as f64).abs() > 0.01 {
        field(ui, "比例不同時", |ui| {
            ui.selectable_value(&mut form.fit, Fit::Pad, "補黑邊");
            ui.selectable_value(&mut form.fit, Fit::Crop, "裁切填滿");
        });
    }

    let default = if form.format == Format::Gif { project.fps.min(GIF_FPS) } else { project.fps };
    field(ui, "影格率", |ui| {
        let choices: &[f64] =
            if form.format == Format::Gif { &[10.0, 15.0, 24.0, 30.0] } else { &[24.0, 25.0, 30.0, 50.0, 60.0] };
        ui.selectable_value(&mut form.fps, None, format!("自動（{default}）"));
        for &f in choices {
            ui.selectable_value(&mut form.fps, Some(f), format!("{f}"));
        }
    });
    if form.format == Format::Gif {
        form.fps = form.fps.map(|f| f.min(50.0));
    }

    if !form.format.codecs().is_empty() {
        field(ui, "編碼", |ui| {
            for &c in form.format.codecs() {
                ui.selectable_value(&mut form.codec, c, c.label());
            }
        });
    }
}

/// 左側的平台預設清單。
fn platform_list(ui: &mut egui::Ui, form: &mut ExportForm, project: &Project) {
    ui.label(egui::RichText::new("平台預設").small().color(theme::MUTED));
    let width = ui.available_width();
    let mut chosen = form.platform;
    for p in std::iter::once(None).chain(Platform::ALL.into_iter().map(Some)) {
        // 規格由套用預設後的實際設定算出。
        let spec = p.map_or_else(
            || "自行調整右側設定".to_string(),
            |p| {
                let mut preview = form.clone();
                preview.apply(p, project);
                let (w, h) = preview.size(project);
                format!("{w}×{h} · {}", p.format().extension().to_uppercase())
            },
        );
        let mut job = egui::text::LayoutJob::default();
        let title = p.map_or("自訂", Platform::label);
        job.append(title, 0.0, egui::TextFormat::simple(FontId::proportional(14.0), theme::TEXT));
        job.append(&format!("\n{spec}"), 0.0, egui::TextFormat::simple(FontId::proportional(12.0), theme::MUTED));
        let button = egui::Button::selectable(chosen == p, job).wrap().min_size(vec2(width, 46.0));
        if ui.add(button).clicked() {
            chosen = p;
        }
    }
    match chosen {
        Some(p) if form.platform != Some(p) => form.apply(p, project),
        None => form.platform = None,
        _ => {}
    }
}

pub fn export_window(app: &mut App, ctx: &egui::Context) {
    if !app.panels.export_open {
        return;
    }
    let mut open = true;
    let mut start = None;
    egui::Window::new("匯出影片")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            let form = &mut app.panels.export;
            let project = &app.project;
            // 內容可捲動，匯出按鈕固定在下方。
            let height = (ui.ctx().content_rect().height() - 260.0).clamp(200.0, 520.0);
            ui.horizontal_top(|ui| {
                // 固定高度，直向分隔線才不會把視窗撐到超出畫面。
                ui.set_height(height);
                ui.vertical(|ui| {
                    ui.set_width(230.0);
                    egui::ScrollArea::vertical()
                        .id_salt("export_platforms")
                        .max_height(height)
                        .show(ui, |ui| platform_list(ui, form, project));
                });
                ui.separator();
                ui.vertical(|ui| {
                    ui.set_width(500.0);
                    egui::ScrollArea::vertical().id_salt("export_fields").max_height(height).show(ui, |ui| {
                        let before = form.settings(project);
                        export_fields(ui, form, project);
                        // 手動改過設定就不再算是平台預設（只改黑邊／裁切與硬體編碼除外）。
                        let after = form.settings(project);
                        let key = |s: &ExportSettings| {
                            (s.format(), s.width, s.height, s.fps, s.codec, s.quality, s.target_mb, s.audio_kbps)
                        };
                        if key(&before) != key(&after) {
                            form.platform = None;
                        }
                    });
                });
            });
            ui.separator();

            let settings = form.settings(project);
            let duration = project.duration();
            let problem = settings.bitrates(duration).err();
            match (&problem, settings.estimated_bytes(duration)) {
                (Some(e), _) => {
                    ui.colored_label(theme::WARNING, e.to_string());
                }
                (None, Some(bytes)) if duration > 0.0 => {
                    let size = format_size(bytes);
                    let text = match (settings.format(), settings.target_mb) {
                        (_, Some(mb)) => format!("目標 {mb} MB 以內（預計約 {size}）"),
                        (Format::Mp3 | Format::Wav, _) => format!("預估大小約 {size}"),
                        _ => format!("粗估大小約 {size}（實際依畫面內容差異很大）"),
                    };
                    ui.label(format!("長度 {}　{text}", super::timeline::format_time(duration)));
                    // 位元率太低時畫面會明顯模糊。
                    if let Ok((Some(kbps), _)) = settings.bitrates(duration) {
                        let pixels = settings.width as f64 * settings.height as f64 * settings.fps;
                        if (kbps as f64 * 1000.0 / pixels) < 0.03 {
                            ui.colored_label(theme::WARNING, "位元率偏低，建議降低解析度或加大目標大小");
                        }
                    }
                }
                _ => {
                    ui.weak("時間軸是空的");
                }
            }
            ui.horizontal(|ui| {
                if ui.add(icons::labeled(Icon::Folder, "輸出位置")).clicked() {
                    let ext = form.format.extension();
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter(ext.to_uppercase(), &[ext])
                        .set_file_name(format!("{}.{ext}", project.name))
                        .save_file()
                    {
                        form.path = Some(p);
                    }
                }
                let text = form.output().map_or("尚未選擇".into(), |p| p.display().to_string());
                ui.add(egui::Label::new(egui::RichText::new(&text).small()).truncate()).on_hover_text(text);
            });
            if form.output().is_some_and(|p| p.exists()) {
                ui.colored_label(theme::WARNING, "這個檔案已存在，匯出會覆蓋它");
            }
            let ready = form.path.is_some() && problem.is_none() && duration > 0.0 && !app.jobs.is_running(JOB_EXPORT);
            if wide_primary(ui, ready, Icon::Export, "開始匯出") {
                start = Some(form.settings(project));
            }
        });
    app.panels.export_open = open;
    if let Some(settings) = start {
        app.panels.export_open = false;
        app.start_export(ctx, settings);
    }
}
