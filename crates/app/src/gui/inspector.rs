//! 右側屬性面板：變形與關鍵影格、動畫、特效、文字、聲音、AI 工具。

use super::icons::{self, Icon};
use super::theme;
use super::panels::Tab;
use super::timeline::clip_icon;
use super::App;
use eframe::egui::{self, Color32, DragValue, Slider, vec2};
use owncut_core::ai::matting::MatteModel;
use owncut_core::anim::{Animated, Easing, LoopAnim, Transition};
use owncut_core::effects::EffectKind;
use owncut_core::project::TextStyle;
use owncut_core::transition::{ClipTransition, MAX_LENGTH, MIN_LENGTH, TransitionKind};
use owncut_core::{Clip, Content, TrackKind};

/// 不帶底框的小圖示按鈕。
fn small_icon(ui: &mut egui::Ui, icon: Icon, color: Color32, tip: &str) -> bool {
    let button = egui::Button::image(icons::image(icon, 17.0).tint(color))
        .frame_when_inactive(false)
        .min_size(vec2(26.0, 26.0));
    ui.add(button).on_hover_text(tip).clicked()
}

/// 一個可加關鍵影格的屬性列。
fn animated_row(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut Animated,
    local: f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let on_key = value.key_index(local);
        let icon = if on_key.is_some() { Icon::DiamondFilled } else { Icon::Diamond };
        let color = if value.is_animated() { theme::WARNING } else { theme::MUTED };
        if small_icon(ui, icon, color, "在播放點新增／移除關鍵影格") {
            match on_key {
                Some(_) => value.remove_key(local),
                None => value.set_key(local, value.at(local), Easing::EaseInOut),
            }
        }
        ui.allocate_ui_with_layout(vec2(52.0, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(52.0);
            ui.label(label);
        });
        let mut v = value.at(local);
        let drag = DragValue::new(&mut v).range(range).speed(speed).max_decimals(3);
        if ui.add_sized(vec2(74.0, 28.0), drag).changed() {
            value.edit(local, v);
        }
        if value.is_animated() {
            if let Some(i) = value.key_index(local) {
                let easing = &mut value.keys[i].easing;
                egui::ComboBox::from_id_salt((label, "easing"))
                    .width(60.0)
                    .selected_text(easing.label())
                    .show_ui(ui, |ui| {
                        for e in Easing::ALL {
                            ui.selectable_value(easing, e, e.label());
                        }
                    });
            }
            if small_icon(ui, Icon::Close, theme::MUTED, "清除所有關鍵影格") {
                value.value = value.at(local);
                value.keys.clear();
            }
        }
    });
}

fn color_row(ui: &mut egui::Ui, label: &str, color: &mut [u8; 4]) {
    ui.horizontal(|ui| {
        ui.color_edit_button_srgba_unmultiplied(color);
        ui.label(label);
    });
}

fn text_section(ui: &mut egui::Ui, t: &mut TextStyle) {
    ui.add(egui::TextEdit::multiline(&mut t.text).desired_rows(3).desired_width(f32::INFINITY));
    ui.add(Slider::new(&mut t.size, 0.02..=0.4).text("字級"));
    ui.horizontal(|ui| {
        ui.checkbox(&mut t.bold, "粗體");
        ui.checkbox(&mut t.shadow, "陰影");
        for (v, l) in [(0, "靠左"), (1, "置中"), (2, "靠右")] {
            ui.selectable_value(&mut t.align, v, l);
        }
    });
    color_row(ui, "文字顏色", &mut t.color);
    ui.add(Slider::new(&mut t.outline, 0.0..=0.2).text("外框"));
    color_row(ui, "外框顏色", &mut t.outline_color);
    let mut has_bg = t.background.is_some();
    if ui.checkbox(&mut has_bg, "底色").changed() {
        t.background = has_bg.then_some([0, 0, 0, 180]);
    }
    if let Some(bg) = &mut t.background {
        color_row(ui, "底色", bg);
    }
    ui.horizontal(|ui| {
        if ui.add(icons::labeled(Icon::Type, "選擇字型")).clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("字型", &["ttf", "otf", "ttc"]).pick_file() {
                t.font = Some(p);
            }
        }
        match &t.font {
            Some(p) => {
                ui.label(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                if small_icon(ui, Icon::Close, theme::MUTED, "改回系統字型") {
                    t.font = None;
                }
            }
            None => {
                ui.weak("系統字型");
            }
        }
    });
}

fn animation_section(ui: &mut egui::Ui, clip: &mut Clip) {
    let a = &mut clip.animations;
    for (title, slot, duration) in [
        ("入場", &mut a.enter, &mut a.enter_duration),
        ("出場", &mut a.exit, &mut a.exit_duration),
    ] {
        ui.horizontal(|ui| {
            ui.label(title);
            egui::ComboBox::from_id_salt(title).selected_text(slot.label()).show_ui(ui, |ui| {
                for t in Transition::ALL {
                    ui.selectable_value(slot, t, t.label());
                }
            });
            if *slot != Transition::None {
                ui.add(DragValue::new(duration).range(0.05..=10.0).speed(0.05).suffix(" 秒"));
            }
        });
    }
    ui.horizontal(|ui| {
        ui.label("循環");
        egui::ComboBox::from_id_salt("loop").selected_text(a.looping.label()).show_ui(ui, |ui| {
            for l in LoopAnim::ALL {
                ui.selectable_value(&mut a.looping, l, l.label());
            }
        });
    });
    if a.looping != LoopAnim::None {
        ui.add(Slider::new(&mut a.loop_period, 0.1..=10.0).logarithmic(true).text("週期（秒）"));
        ui.add(Slider::new(&mut a.loop_strength, 0.1..=3.0).text("強度"));
    }
}

fn effect_section(ui: &mut egui::Ui, clip: &mut Clip, local: f64, browse: &mut bool) {
    if clip.effects.is_empty() {
        ui.weak("把左側「特效」拖到時間軸片段上即可套用。");
    }
    if ui.add(icons::labeled(Icon::Sparkle, "瀏覽特效")).clicked() {
        *browse = true;
    }
    let mut remove = None;
    for (i, e) in clip.effects.iter_mut().enumerate() {
        ui.separator();
        ui.horizontal(|ui| {
            ui.checkbox(&mut e.enabled, egui::RichText::new(e.kind.label()).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if small_icon(ui, Icon::Trash, theme::DANGER, "移除特效") {
                    remove = Some(i);
                }
                if e.kind == EffectKind::ChromaKey {
                    ui.color_edit_button_srgb(&mut e.color).on_hover_text("要去除的顏色");
                }
            });
        });
        if e.kind.is_toggle() {
            continue;
        }
        let (lo, hi, default) = e.kind.range();
        ui.push_id(e.kind.key(), |ui| {
            ui.horizontal(|ui| {
                let mut v = e.amount.at(local);
                ui.spacing_mut().slider_width = (ui.available_width() - 60.0).max(80.0);
                if ui.add(Slider::new(&mut v, lo..=hi).show_value(false)).changed() {
                    e.amount.edit(local, v);
                }
                if ui.small_button("重設").clicked() {
                    e.amount.edit(local, default);
                }
            });
            animated_row(ui, "強度", &mut e.amount, local, lo..=hi, (hi - lo) / 200.0);
        });
    }
    if let Some(i) = remove {
        clip.effects.remove(i);
    }
}

fn transition_section(ui: &mut egui::Ui, slot: &mut Option<ClipTransition>, joined: bool, browse: &mut bool) {
    let Some(t) = slot else { return };
    if !joined {
        ui.colored_label(theme::WARNING, "前面沒有緊鄰的片段，轉場暫時不會出現");
    }
    egui::ComboBox::from_id_salt("transition_kind").selected_text(t.kind.label()).show_ui(ui, |ui| {
        for k in TransitionKind::ALL {
            ui.selectable_value(&mut t.kind, k, k.label());
        }
    });
    ui.add(Slider::new(&mut t.duration, MIN_LENGTH..=MAX_LENGTH).text("秒"));
    ui.weak("以兩段交界為中心；長度不會超過較短的片段。");
    ui.horizontal(|ui| {
        if ui.add(icons::labeled(Icon::Transition, "瀏覽轉場")).clicked() {
            *browse = true;
        }
        if ui.add(icons::labeled(Icon::Trash, "移除")).clicked() {
            *slot = None;
        }
    });
}

/// 可收合的屬性分組卡片。
fn section(ui: &mut egui::Ui, title: &str, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    theme::card(ui, |ui| {
        egui::CollapsingHeader::new(egui::RichText::new(title).strong())
            .default_open(open)
            .show_unindented(ui, add);
    });
}

enum Action {
    RemoveBackground(MatteModel),
    SeparateVocals,
    AutoSubtitle,
}

/// 多選時的批次操作。
fn multi_selection(app: &mut App, ui: &mut egui::Ui) {
    ui.heading(format!("已選取 {} 個片段", app.selected.len()));
    ui.label(egui::RichText::new("拖曳任一片段可整組移動；把特效拖到其中一段會套用到整組。").color(theme::MUTED));
    ui.horizontal_wrapped(|ui| {
        if ui.add(icons::labeled(Icon::Scissors, "分割")).on_hover_text("在播放點分割（S）").clicked() {
            app.split_selected();
        }
        if ui.add(icons::labeled(Icon::Copy, "複製")).on_hover_text("Ctrl+D").clicked() {
            app.duplicate_selected();
        }
        if ui.add(icons::labeled(Icon::Trash, "刪除")).on_hover_text("Delete").clicked() {
            app.delete_selected(false);
        }
    });
    theme::card(ui, |ui| {
        ui.label(egui::RichText::new("特效").strong());
        let ids = app.editable_selection();
        let used: Vec<EffectKind> = EffectKind::ALL
            .into_iter()
            .filter(|&k| ids.iter().filter_map(|&id| app.project.clip(id)).any(|c| c.effects.iter().any(|e| e.kind == k)))
            .collect();
        if used.is_empty() {
            ui.weak("選取的片段尚未套用特效。");
        }
        for kind in used {
            ui.horizontal(|ui| {
                if small_icon(ui, Icon::Trash, theme::DANGER, "從所有選取片段移除") {
                    for &id in &ids {
                        if let Some(c) = app.project.clip_mut(id) {
                            c.effects.retain(|e| e.kind != kind);
                        }
                    }
                }
                ui.label(kind.label());
            });
        }
        if ui.add(icons::labeled(Icon::Sparkle, "瀏覽特效")).clicked() {
            app.panels.tab = Tab::Effects;
        }
    });
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    if app.selected.len() > 1 {
        multi_selection(app, ui);
        return;
    }
    let Some(id) = app.selected.primary().filter(|&id| app.project.clip(id).is_some()) else {
        project_settings(app, ui);
        return;
    };
    let playhead = app.playhead;
    let mut action = None;
    let mut browse = false;
    let mut browse_transitions = false;
    let joined = app.project.find(id).is_some_and(|(t, c)| {
        let track = &app.project.tracks[t];
        track.previous_adjacent(&track.clips[c]).is_some()
    });
    let busy_matte = app.jobs.is_running(super::JOB_MATTE);
    let busy_separate = app.jobs.is_running(super::JOB_SEPARATE);
    let busy_subtitle = app.jobs.is_running(super::JOB_SUBTITLE);
    let mut gpu = app.panels.use_gpu;

    let Some((track_index, _)) = app.project.find(id) else { return };
    let mut new_duration = None;
    if app.project.tracks[track_index].locked {
        ui.colored_label(theme::WARNING, "軌道已鎖定");
        ui.disable();
    }
    let Some(clip) = app.project.clip_mut(id) else { return };
    let local = (playhead - clip.start).clamp(0.0, clip.duration);
    let inside = clip.contains(playhead);

    ui.horizontal(|ui| {
        icons::show(ui, clip_icon(&clip.content, clip.is_subtitle), 22.0, theme::ACCENT);
        ui.add(egui::TextEdit::singleline(&mut clip.name).desired_width(f32::INFINITY));
    });
    ui.label(egui::RichText::new(format!("播放點在片段的第 {local:.2} 秒")).small().color(theme::MUTED));
    if !inside {
        ui.colored_label(theme::WARNING, "播放點不在片段內，關鍵影格會落在邊緣");
    }
    ui.horizontal(|ui| {
        ui.label("長度");
        let mut d = clip.duration;
        if ui.add(DragValue::new(&mut d).speed(0.05).range(0.05..=36_000.0).suffix(" 秒")).changed() {
            new_duration = Some(clip.start + d);
        }
        if clip.content.source_duration().is_some() {
            ui.label("速度");
            let mut s = clip.speed;
            if ui.add(DragValue::new(&mut s).speed(0.01).range(0.1..=10.0).suffix("×")).changed() {
                // 長度只縮不增，避免蓋到後方片段。
                let old = clip.duration;
                clip.set_speed(s);
                clip.duration = clip.duration.min(old);
            }
        }
    });

    if let Content::Text(t) = &mut clip.content {
        let is_subtitle = &mut clip.is_subtitle;
        section(ui, "文字", true, |ui| {
            text_section(ui, t);
            ui.checkbox(is_subtitle, "視為字幕（匯出 SRT）");
        });
    }
    if let Content::Solid { color } = &mut clip.content {
        theme::card(ui, |ui| color_row(ui, "色塊顏色", color));
    }

    if clip.content.is_visual() {
        if clip.transition.is_some() {
            section(ui, "轉場（進入本片段）", true, |ui| {
                transition_section(ui, &mut clip.transition, joined, &mut browse_transitions)
            });
        }
        section(ui, "位置與變形", true, |ui| {
            let t = &mut clip.transform;
            animated_row(ui, "水平", &mut t.x, local, -3.0..=3.0, 0.002);
            animated_row(ui, "垂直", &mut t.y, local, -3.0..=3.0, 0.002);
            animated_row(ui, "縮放", &mut t.scale, local, 0.0..=10.0, 0.005);
            animated_row(ui, "旋轉", &mut t.rotation, local, -3600.0..=3600.0, 0.5);
            animated_row(ui, "透明度", &mut t.opacity, local, 0.0..=1.0, 0.005);
            if ui.button("重設").clicked() {
                *t = Default::default();
            }
        });
        section(ui, "動畫（入場／出場／循環）", true, |ui| animation_section(ui, clip));
        let has_effects = !clip.effects.is_empty();
        section(ui, "特效", has_effects, |ui| effect_section(ui, clip, local, &mut browse));
    }

    if clip.content.has_audio() {
        section(ui, "聲音", true, |ui| {
            ui.checkbox(&mut clip.muted, "靜音此片段");
            animated_row(ui, "音量", &mut clip.volume, local, 0.0..=4.0, 0.01);
            ui.add(Slider::new(&mut clip.fade_in, 0.0..=10.0).text("淡入（秒）"));
            ui.add(Slider::new(&mut clip.fade_out, 0.0..=10.0).text("淡出（秒）"));
        });
    }

    let is_video = matches!(clip.content, Content::Video { .. });
    let is_image = matches!(clip.content, Content::Image { .. });
    let has_audio = clip.content.has_audio();
    if is_video || is_image || has_audio {
        section(ui, "AI 工具", true, |ui| {
            ui.checkbox(&mut gpu, "使用顯示卡加速");
            if is_video || is_image {
                ui.horizontal(|ui| {
                    ui.label("背景移除");
                    if ui.add_enabled(!busy_matte, icons::labeled(Icon::Person, "人像")).clicked() {
                        action = Some(Action::RemoveBackground(MatteModel::Person));
                    }
                    if ui.add_enabled(!busy_matte, icons::labeled(Icon::Cube, "一般物體")).clicked() {
                        action = Some(Action::RemoveBackground(MatteModel::General));
                    }
                });
                if let Some(m) = &mut clip.matte {
                    ui.checkbox(&mut m.enabled, "套用去背遮罩");
                }
            }
            if has_audio {
                if ui.add_enabled(!busy_separate, icons::labeled(Icon::Waveform, "分離人聲／伴奏")).clicked() {
                    action = Some(Action::SeparateVocals);
                }
                if ui.add_enabled(!busy_subtitle, icons::labeled(Icon::Captions, "自動產生字幕")).clicked() {
                    action = Some(Action::AutoSubtitle);
                }
                ui.weak("字幕語言與模型在左側「字幕」分頁設定");
            }
        });
    }

    app.panels.use_gpu = gpu;
    if browse {
        app.panels.tab = Tab::Effects;
    }
    if browse_transitions {
        app.panels.tab = Tab::Transitions;
    }
    if let Some(end) = new_duration {
        app.project.trim_end(id, end);
    }
    match action {
        Some(Action::RemoveBackground(kind)) => app.start_matte(ui.ctx(), id, kind),
        Some(Action::SeparateVocals) => app.start_separate(ui.ctx(), id),
        Some(Action::AutoSubtitle) => app.start_subtitles(ui.ctx(), id),
        None => {}
    }
}

fn project_settings(app: &mut App, ui: &mut egui::Ui) {
    ui.heading("專案設定");
    let p = &mut app.project;
    ui.text_edit_singleline(&mut p.name);
    ui.label("畫面比例");
    ui.horizontal_wrapped(|ui| {
        for (label, w, h) in [("16:9", 1920, 1080), ("9:16", 1080, 1920), ("1:1", 1080, 1080), ("4:5", 1080, 1350), ("21:9", 2560, 1080)] {
            if ui.selectable_label(p.width == w && p.height == h, label).clicked() {
                (p.width, p.height) = (w, h);
            }
        }
    });
    ui.label(format!("{} × {}", p.width, p.height));
    ui.horizontal_wrapped(|ui| {
        ui.label("影格率");
        for fps in [24.0, 25.0, 30.0, 50.0, 60.0] {
            ui.selectable_value(&mut p.fps, fps, format!("{fps}"));
        }
    });
    ui.horizontal(|ui| {
        ui.color_edit_button_srgb(&mut p.background);
        ui.label("背景色");
    });
    let videos = p.tracks.iter().filter(|t| t.kind == TrackKind::Video).count();
    ui.weak(format!("{videos} 條影像軌、{} 條音訊軌", p.tracks.len() - videos));
    ui.separator();
    ui.label(egui::RichText::new("點選時間軸上的片段即可編輯屬性。").color(theme::MUTED));
    theme::card(ui, |ui| {
        ui.label(egui::RichText::new("快捷鍵").strong());
        egui::Grid::new("shortcuts").num_columns(2).spacing(vec2(18.0, 6.0)).show(ui, |ui| {
            for (key, action) in [
                ("空白鍵", "播放／暫停"),
                ("Ctrl + 點擊", "加選／取消"),
                ("Shift + 點擊", "範圍選取"),
                ("S", "分割片段"),
                ("Delete", "刪除片段"),
                ("Ctrl + D", "複製片段"),
                ("Ctrl + Z / Y", "復原／重做"),
                ("← →", "逐格移動"),
            ] {
                ui.label(egui::RichText::new(key).monospace().small());
                ui.label(egui::RichText::new(action).color(theme::MUTED));
                ui.end_row();
            }
        });
    });
}
