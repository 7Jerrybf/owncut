//! 左側功能面板與匯出視窗。

use super::icons::{self, Icon};
use super::theme;
use super::{App, JOB_DOWNLOAD, JOB_EXPORT, JOB_SCRIPT, JOB_TTS};
use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use owncut_core::ai::subtitles;
use owncut_core::anim::Transition;
use owncut_core::export::{Codec, ExportSettings, PRESETS, size_for};
use owncut_core::ops::{self, TitleStyle};
use owncut_core::tts::Voice;
use owncut_core::{Clip, Content, download, script, srt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Media,
    Text,
    Download,
    Subtitle,
    Speech,
    Script,
}

pub struct Panels {
    pub tab: Tab,
    pub media: Vec<PathBuf>,
    pub url: String,
    pub download_dir: PathBuf,
    pub download_options: download::Options,
    pub subtitle: subtitles::Options,
    pub tts_text: String,
    pub tts_voice: String,
    pub tts_rate: i32,
    pub voices: Arc<Mutex<Option<Vec<Voice>>>>,
    voices_requested: bool,
    pub script: String,
    pub script_log: Arc<Mutex<Vec<String>>>,
    pub use_gpu: bool,
    pub export_open: bool,
    export_path: Option<PathBuf>,
    export_short: u32,
    export_codec: Codec,
    export_hardware: bool,
    export_quality: u32,
}

impl Default for Panels {
    fn default() -> Self {
        Self {
            tab: Tab::Media,
            media: Vec::new(),
            url: String::new(),
            download_dir: download::default_dir(),
            download_options: Default::default(),
            subtitle: Default::default(),
            tts_text: "大家好，歡迎收看今天的影片。".into(),
            tts_voice: String::new(),
            tts_rate: 0,
            voices: Default::default(),
            voices_requested: false,
            script: script::EXAMPLE.into(),
            script_log: Default::default(),
            use_gpu: true,
            export_open: false,
            export_path: None,
            export_short: 1080,
            export_codec: Codec::H264,
            export_hardware: true,
            export_quality: 20,
        }
    }
}

/// 佔滿面板寬度的主要動作按鈕。
fn wide_primary(ui: &mut egui::Ui, enabled: bool, icon: Icon, text: &str) -> bool {
    let button = theme::primary(icons::labeled(icon, text)).min_size(vec2(ui.available_width(), 42.0));
    ui.add_enabled(enabled, button).clicked()
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).small().color(theme::MUTED));
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let title = match app.panels.tab {
        Tab::Media => "媒體庫",
        Tab::Text => "標題與圖形",
        Tab::Download => "網址下載",
        Tab::Subtitle => "字幕",
        Tab::Speech => "文字轉語音",
        Tab::Script => "腳本",
    };
    ui.heading(title);
    ui.add_space(4.0);
    egui::ScrollArea::vertical().id_salt("panel").auto_shrink([false, false]).show(ui, |ui| match app.panels.tab {
        Tab::Media => media(app, ui),
        Tab::Text => titles(app, ui),
        Tab::Download => downloads(app, ui),
        Tab::Subtitle => subtitle_panel(app, ui),
        Tab::Speech => speech(app, ui),
        Tab::Script => scripting(app, ui),
    });
}

fn is_audio(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(e.to_ascii_lowercase().as_str(), "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg" | "opus")
    })
}

/// 媒體庫中的一張素材卡。回傳 (要加入時間軸, 要移除)。
fn media_card(app: &mut App, ui: &mut egui::Ui, path: &Path, width: f32) -> (bool, bool) {
    let thumb_h = width * 9.0 / 16.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, thumb_h + 26.0), Sense::click());
    let picture = Rect::from_min_size(rect.min, vec2(width, thumb_h));
    if !ui.is_rect_visible(rect) {
        return (false, false);
    }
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
    let border = if response.hovered() { theme::ACCENT } else { theme::BORDER };
    ui.painter().rect_stroke(picture, 8.0, Stroke::new(1.5, border), StrokeKind::Inside);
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
    let fill = if plus_response.hovered() { theme::ACCENT } else { Color32::from_black_alpha(190) };
    ui.painter().circle_filled(plus.center(), 15.0, fill);
    icons::image(Icon::Plus, 18.0).tint(Color32::WHITE).paint_at(ui, plus.shrink(6.0));
    let add = plus_response.on_hover_text("加到播放點").clicked() || response.double_clicked();

    let mut forget = false;
    response.on_hover_text(path.display().to_string()).context_menu(|ui| {
        if ui.add(icons::labeled(Icon::Close, "從清單移除")).clicked() {
            forget = true;
            ui.close();
        }
    });
    (add, forget)
}

fn media(app: &mut App, ui: &mut egui::Ui) {
    if wide_primary(ui, true, Icon::Plus, "匯入素材") {
        app.import_dialog();
    }
    hint(ui, "可拖放檔案進視窗。按＋或按兩下加到播放點。");
    ui.add_space(4.0);
    let files = app.panels.media.clone();
    let gap = ui.spacing().item_spacing.x;
    let columns = ((ui.available_width() + gap) / (130.0 + gap)).floor().max(1.0);
    let width = ((ui.available_width() - gap * (columns - 1.0)) / columns).floor();
    let mut add = None;
    let mut forget = None;
    ui.horizontal_wrapped(|ui| {
        for (i, path) in files.iter().enumerate() {
            let (a, f) = media_card(app, ui, path, width);
            if a {
                add = Some(path.clone());
            }
            if f {
                forget = Some(i);
            }
        }
    });
    if let Some(p) = add {
        app.add_to_timeline(&p);
    }
    if let Some(i) = forget {
        app.panels.media.remove(i);
    }
}

fn titles(app: &mut App, ui: &mut egui::Ui) {
    hint(ui, "點選樣式，加到播放點位置。");
    let size = vec2(ui.available_width(), 42.0);
    for style in TitleStyle::ALL {
        let icon = if style == TitleStyle::Caption { Icon::Captions } else { Icon::Type };
        if ui.add(icons::labeled(icon, style.label()).min_size(size)).clicked() {
            let clip = ops::title_clip(style, style.label(), app.playhead, ops::STILL_DURATION);
            app.selected = Some(app.project.add_clip(clip));
        }
    }
    if ui.add(icons::labeled(Icon::Sparkle, "打字機標題").min_size(size)).clicked() {
        let mut clip = ops::title_clip(TitleStyle::Title, "逐字出現的標題", app.playhead, ops::STILL_DURATION);
        clip.animations.enter = Transition::Typewriter;
        clip.animations.enter_duration = 1.5;
        app.selected = Some(app.project.add_clip(clip));
    }
    ui.separator();
    if ui.add(icons::labeled(Icon::Square, "色塊／背景").min_size(size)).clicked() {
        let clip = Clip::new("色塊", Content::Solid { color: [30, 60, 120, 255] }, app.playhead, ops::STILL_DURATION);
        app.selected = Some(app.project.add_clip(clip));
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
    let ready = !app.panels.url.trim().is_empty() && !app.jobs.is_running(JOB_DOWNLOAD);
    if wide_primary(ui, ready, Icon::Download, "下載並匯入") {
        app.start_download(ui.ctx());
    }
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
    ui.checkbox(&mut o.traditional, "中文轉台灣繁體");
    ui.checkbox(&mut o.translate, "翻譯成英文");
    ui.add(egui::Slider::new(&mut o.max_chars, 8..=40).text("每段字數"));
    let target = app.selected.filter(|&id| app.project.clip(id).is_some_and(|c| c.content.has_audio()));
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
        let selected = app.selected == Some(id);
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
        app.selected = Some(id);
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
    ui.add(egui::TextEdit::multiline(&mut app.panels.tts_text).desired_rows(5).desired_width(f32::INFINITY));
    let voices = app.panels.voices.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match voices {
        None => {
            ui.spinner();
        }
        Some(list) => {
            if app.panels.tts_voice.is_empty() {
                if let Some(v) = list.first() {
                    app.panels.tts_voice = v.id.clone();
                }
            }
            let current = list.iter().find(|v| v.id == app.panels.tts_voice).map_or("系統預設", |v| &v.label);
            egui::ComboBox::from_id_salt("voice")
                .width(ui.available_width() - 8.0)
                .truncate()
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for v in &list {
                        ui.selectable_value(&mut app.panels.tts_voice, v.id.clone(), &v.label);
                    }
                });
        }
    }
    if app.panels.tts_voice.starts_with("edge:") {
        ui.colored_label(theme::WARNING, "線上語音會把文字傳送到 Microsoft 伺服器");
    }
    ui.add(egui::Slider::new(&mut app.panels.tts_rate, -10..=10).text("語速"));
    let ready = !app.panels.tts_text.trim().is_empty() && !app.jobs.is_running(JOB_TTS);
    if wide_primary(ui, ready, Icon::Volume, "產生語音並加到播放點") {
        app.start_tts(ui.ctx());
    }
    hint(ui, "安裝 edge-tts（pip install edge-tts）可增加更自然的線上語音。");
}

fn scripting(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        let ready = !app.jobs.is_running(JOB_SCRIPT);
        if ui.add_enabled(ready, theme::primary(icons::labeled(Icon::Play, "執行"))).clicked() {
            app.start_script(ui.ctx());
        }
        if ui.add(icons::labeled(Icon::Folder, "開啟")).clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("Rhai 腳本", &["rhai"]).pick_file() {
                match std::fs::read_to_string(&p) {
                    Ok(s) => app.panels.script = s,
                    Err(e) => app.error(format!("無法開啟：{e}")),
                }
            }
        }
        if ui.add(icons::labeled(Icon::Save, "儲存")).clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("Rhai 腳本", &["rhai"]).set_file_name("script.rhai").save_file() {
                if let Err(e) = std::fs::write(p, &app.panels.script) {
                    app.error(format!("無法儲存：{e}"));
                }
            }
        }
    });
    ui.colored_label(theme::WARNING, "腳本可讀寫檔案與下載，請只執行信任的腳本。");
    ui.add(
        egui::TextEdit::multiline(&mut app.panels.script)
            .code_editor()
            .desired_rows(18)
            .desired_width(f32::INFINITY),
    );
    ui.label(egui::RichText::new("輸出").strong());
    for line in app.panels.script_log.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        ui.monospace(line);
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
        .default_width(420.0)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            let (path, short, codec, hardware, quality) = (
                &mut app.panels.export_path,
                &mut app.panels.export_short,
                &mut app.panels.export_codec,
                &mut app.panels.export_hardware,
                &mut app.panels.export_quality,
            );
            ui.label(egui::RichText::new("解析度").strong());
            for (_, label, value) in PRESETS {
                let (w, h) = size_for(&app.project, value);
                ui.radio_value(short, value, format!("{label}　{w}×{h}"));
            }
            ui.separator();
            egui::ComboBox::from_label("編碼").selected_text(codec.label()).show_ui(ui, |ui| {
                for c in Codec::ALL {
                    ui.selectable_value(codec, c, c.label());
                }
            });
            ui.checkbox(hardware, "NVIDIA 硬體編碼（不支援時自動改用 CPU）");
            ui.add(egui::Slider::new(quality, 14..=35).text("品質（越小越清晰）"));
            ui.separator();
            ui.horizontal(|ui| {
                if ui.add(icons::labeled(Icon::Folder, "輸出位置")).clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("MP4", &["mp4"])
                        .add_filter("MKV", &["mkv"])
                        .set_file_name(format!("{}.mp4", app.project.name))
                        .save_file()
                    {
                        *path = Some(p);
                    }
                }
                let text = path.as_ref().map_or("尚未選擇".into(), |p| p.display().to_string());
                ui.add(egui::Label::new(egui::RichText::new(&text).small()).truncate()).on_hover_text(text);
            });
            let ready = path.is_some() && app.project.duration() > 0.0 && !app.jobs.is_running(JOB_EXPORT);
            if wide_primary(ui, ready, Icon::Export, "開始匯出") {
                if let Some(p) = path.clone() {
                    let mut s = ExportSettings::new(&app.project, p, *short);
                    (s.codec, s.hardware, s.quality) = (*codec, *hardware, *quality);
                    start = Some(s);
                }
            }
        });
    app.panels.export_open = open;
    if let Some(settings) = start {
        app.panels.export_open = false;
        app.start_export(ctx, settings);
    }
}
