//! 右側屬性面板：變形與關鍵影格、動畫、特效、文字、聲音、AI 工具。

use super::icons::{self, Icon};
use super::theme;
use super::panels::Tab;
use super::timeline::clip_icon;
use super::App;
use eframe::egui::{self, Align2, Color32, DragValue, FontId, Rect, Sense, Slider, SliderClamping, pos2, vec2};
use owncut_core::ai::matting::MatteModel;
use owncut_core::anim::{Animated, Animations, Easing, LoopAnim, Transition};
use owncut_core::effects::EffectKind;
use owncut_core::project::TextStyle;
use owncut_core::transition::{
    ClipTransition, DEFAULT_SOFTNESS, MAX_HOLD, MAX_LENGTH, MAX_SOFTNESS, MIN_LENGTH, Param, TransitionKind,
};
use owncut_core::{Clip, Content, TrackKind};

/// 屬性面板的分頁。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InspectorTab {
    Picture,
    Sound,
    Animation,
    Effects,
}

impl InspectorTab {
    fn label(self) -> &'static str {
        match self {
            InspectorTab::Picture => "畫面",
            InspectorTab::Sound => "聲音",
            InspectorTab::Animation => "動畫",
            InspectorTab::Effects => "特效",
        }
    }
}

/// 畫出分頁列並回傳要顯示的分頁。偏好的分頁不適用時顯示第一個，偏好本身保留。
fn tab_bar(ui: &mut egui::Ui, preferred: &mut InspectorTab, available: &[InspectorTab]) -> Option<InspectorTab> {
    let first = *available.first()?;
    let mut current = if available.contains(preferred) { *preferred } else { first };
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let width = row.width() / available.len() as f32;
    for (index, &tab) in available.iter().enumerate() {
        let rect = Rect::from_min_size(row.min + vec2(width * index as f32, 0.0), vec2(width, row.height()));
        let response = ui.interact(rect, ui.scope_id().with(("inspector_tab", index)), Sense::click());
        if response.clicked() {
            current = tab;
            *preferred = tab;
        }
        let color = if current == tab || response.hovered() { theme::TEXT } else { theme::MUTED };
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, tab.label(), FontId::proportional(14.5), color);
        let line = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 2.0), rect.max);
        ui.painter().rect_filled(line, 0.0, if current == tab { theme::ACCENT } else { theme::BORDER });
    }
    Some(current)
}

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
    animated_row_with(ui, label, value, local, range, speed, None);
}

/// 把倍率顯示成百分比（1.0 → 100%），可拖曳或直接輸入，精度 1%。
fn percent(drag: DragValue<'_>) -> DragValue<'_> {
    drag.custom_formatter(|v, _| format!("{:.0}", v * 100.0))
        .custom_parser(|s| s.trim().trim_end_matches('%').trim().parse::<f64>().ok().map(|p| p / 100.0))
        .suffix("%")
}

fn animated_row_with(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut Animated,
    local: f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
    style: Option<for<'a> fn(DragValue<'a>) -> DragValue<'a>>,
) {
    let on_key = value.key_index(local);
    let mut v = value.at(local);
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        // 內距小一點，圖示按鈕才能維持 26 寬，整列不會撐寬面板。
        ui.spacing_mut().button_padding = vec2(4.0, 4.0);
        ui.allocate_ui_with_layout(vec2(48.0, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(48.0);
            ui.label(label);
        });
        // 數值框、關鍵影格按鈕與間距之外的寬度給滑桿。
        ui.spacing_mut().slider_width = (ui.available_width() - 62.0 - 26.0 - 2.0 * 6.0).max(40.0);
        // 滑桿只涵蓋常用範圍；超出的值照樣顯示，可在數值框輸入。
        let mut slider = Slider::new(&mut v, slider_range(label, &range)).show_value(false).clamping(SliderClamping::Never);
        if style.is_some() {
            slider = slider.step_by(0.01);
        }
        changed |= ui.add(slider).changed();
        let mut drag = DragValue::new(&mut v).range(range).speed(speed).max_decimals(3);
        if let Some(style) = style {
            drag = style(drag);
        }
        changed |= ui.add_sized(vec2(62.0, 26.0), drag).changed();
        let icon = if on_key.is_some() { Icon::DiamondFilled } else { Icon::Diamond };
        let color = if value.is_animated() { theme::ACCENT } else { theme::MUTED };
        if small_icon(ui, icon, color, "在播放點新增／移除關鍵影格") {
            match on_key {
                Some(_) => value.remove_key(local),
                None => value.set_key(local, value.at(local), Easing::EaseInOut),
            }
        }
    });
    if changed {
        value.edit(local, v);
    }
    if value.is_animated() {
        ui.horizontal(|ui| {
            ui.add_space(54.0);
            if let Some(i) = value.key_index(local) {
                let easing = &mut value.keys[i].easing;
                egui::ComboBox::from_id_salt((label, "easing")).width(90.0).selected_text(easing.label()).show_ui(
                    ui,
                    |ui| {
                        for e in Easing::ALL {
                            ui.selectable_value(easing, e, e.label());
                        }
                    },
                );
            }
            if ui.small_button("清除關鍵影格").clicked() {
                value.value = value.at(local);
                value.keys.clear();
            }
        });
    }
}

/// 屬性滑桿的顯示範圍。
fn slider_range(label: &str, range: &std::ops::RangeInclusive<f64>) -> std::ops::RangeInclusive<f64> {
    match label {
        "水平" | "垂直" => -1.0..=1.0,
        "縮放" => 0.0..=3.0,
        "高度比" => 0.25..=3.0,
        "旋轉" => -180.0..=180.0,
        "音量" => 0.0..=2.0,
        _ => range.clone(),
    }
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

fn animation_section(ui: &mut egui::Ui, a: &mut Animations) {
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

fn sound_section(ui: &mut egui::Ui, clip: &mut Clip, local: f64) {
    ui.checkbox(&mut clip.muted, "靜音此片段");
    animated_row_with(ui, "音量", &mut clip.volume, local, 0.0..=4.0, 0.01, Some(percent));
    ui.add(Slider::new(&mut clip.fade_in, 0.0..=10.0).text("淡入（秒）"));
    ui.add(Slider::new(&mut clip.fade_out, 0.0..=10.0).text("淡出（秒）"));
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
            animated_row(ui, "強度", &mut e.amount, local, lo..=hi, (hi - lo) / 200.0);
            if ui.small_button("重設").clicked() {
                e.amount.edit(local, default);
            }
        });
    }
    if let Some(i) = remove {
        clip.effects.remove(i);
    }
}

/// 轉場參數控制項，屬性面板與轉場面板共用。只列出這種轉場用得到的參數。
pub fn transition_params(ui: &mut egui::Ui, t: &mut ClipTransition) {
    ui.spacing_mut().slider_width = (ui.available_width() - 130.0).clamp(60.0, 160.0);
    ui.add(Slider::new(&mut t.duration, MIN_LENGTH..=MAX_LENGTH).text("長度（秒）"));
    let name = |e: Option<Easing>| e.map_or("自動", Easing::label);
    ui.horizontal(|ui| {
        ui.label("節奏");
        egui::ComboBox::from_id_salt("transition_easing").selected_text(name(t.easing)).show_ui(ui, |ui| {
            use Easing::*;
            for e in [None, Some(Linear), Some(EaseIn), Some(EaseOut), Some(EaseInOut), Some(Bounce)] {
                ui.selectable_value(&mut t.easing, e, name(e));
            }
        });
    });
    ui.add(Slider::new(&mut t.align, -1.0..=1.0).text("對齊"))
        .on_hover_text("-1：在交界前完成　0：跨在交界中央　1：從交界開始");
    let kind = t.kind;
    for &param in kind.params() {
        match param {
            Param::Angle => {
                let mut v = t.angle.unwrap_or(kind.default_angle());
                if ui.add(Slider::new(&mut v, 0.0..=360.0).suffix("°").text("方向")).changed() {
                    t.angle = Some(v);
                }
            }
            Param::Softness => {
                let mut v = t.softness.unwrap_or(DEFAULT_SOFTNESS);
                if ui.add(Slider::new(&mut v, 0.0..=MAX_SOFTNESS).text("柔邊")).changed() {
                    t.softness = Some(v);
                }
            }
            Param::Center => {
                let [mut x, mut y] = t.center.unwrap_or([0.5, 0.5]);
                let a = ui.add(Slider::new(&mut x, 0.0..=1.0).text("中心水平"));
                let b = ui.add(Slider::new(&mut y, 0.0..=1.0).text("中心垂直"));
                if a.changed() || b.changed() {
                    t.center = Some([x, y]);
                }
            }
            Param::Strength => {
                let (lo, hi, default) = kind.strength_range();
                let mut v = t.strength.unwrap_or(default);
                let label = if kind == TransitionKind::Blur { "模糊程度" } else { "起始大小" };
                if ui.add(Slider::new(&mut v, lo..=hi).text(label)).changed() {
                    t.strength = Some(v);
                }
            }
            Param::Hold => {
                let mut v = t.hold.unwrap_or(0.0);
                if ui.add(Slider::new(&mut v, 0.0..=MAX_HOLD).text("停留比例")).on_hover_text("停在純色畫面的時間").changed() {
                    t.hold = Some(v);
                }
            }
            Param::Color => {
                ui.horizontal(|ui| {
                    let mut v = t.color.unwrap_or(kind.default_color());
                    if ui.color_edit_button_srgb(&mut v).changed() {
                        t.color = Some(v);
                    }
                    ui.label("顏色");
                });
            }
            Param::Reverse => {
                ui.checkbox(&mut t.reverse, "反向");
            }
        }
    }
    if ui.small_button("重設參數").clicked() {
        *t = ClipTransition::new(kind);
    }
}

/// 轉場區塊要求外層執行的動作。
enum TransitionAction {
    /// 把播放點移到轉場的指定進度。
    Preview(f64),
    Play,
    Everywhere(ClipTransition),
    Browse,
}

fn transition_section(
    ui: &mut egui::Ui,
    slot: &mut Option<ClipTransition>,
    joined: bool,
    progress: Option<f64>,
) -> Option<TransitionAction> {
    let Some(t) = slot else { return None };
    let mut action = None;
    let mut remove = false;
    if !joined {
        ui.colored_label(theme::WARNING, "前面沒有緊鄰的片段，轉場暫時不會出現");
    }
    let mut kind = t.kind;
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("transition_kind").selected_text(kind.label()).show_ui(ui, |ui| {
            for k in TransitionKind::ALL {
                ui.selectable_value(&mut kind, k, k.label());
            }
        });
        if ui.add_enabled(joined, icons::labeled(Icon::Play, "播放轉場")).clicked() {
            action = Some(TransitionAction::Play);
        }
    });
    t.set_kind(kind);
    // 預覽控制放在參數上方，調整時不用捲動。
    if let Some(mut p) = progress {
        ui.spacing_mut().slider_width = (ui.available_width() - 130.0).clamp(60.0, 160.0);
        let slider = Slider::new(&mut p, 0.0..=1.0).show_value(false).text("預覽位置");
        if ui.add(slider).on_hover_text("拖曳查看轉場過程").changed() {
            action = Some(TransitionAction::Preview(p));
        }
    }
    ui.separator();
    transition_params(ui, t);
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        if ui.button("套用到全部接點").on_hover_text("把目前的種類與參數套到所有交界").clicked() {
            action = Some(TransitionAction::Everywhere(*t));
        }
        if ui.add(icons::labeled(Icon::Transition, "瀏覽轉場")).clicked() {
            action = Some(TransitionAction::Browse);
        }
        if ui.add(icons::labeled(Icon::Trash, "移除")).clicked() {
            remove = true;
        }
    });
    if remove {
        *slot = None;
    }
    action
}

/// 可收合的屬性分組，以分隔線區隔。
fn section(ui: &mut egui::Ui, title: &str, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(egui::RichText::new(title).strong()).default_open(open).show_unindented(ui, add);
    ui.separator();
}

enum Action {
    RemoveBackground(MatteModel),
    SeparateVocals,
    AutoSubtitle,
}

/// 選取中可編輯且符合條件的片段。
fn batch_ids(app: &App, wanted: impl Fn(&Clip) -> bool) -> Vec<u64> {
    let mut ids = app.editable_selection();
    ids.retain(|&id| app.project.clip(id).is_some_and(&wanted));
    ids
}

/// 只把有改動的欄位寫到每個片段，其他欄位保留各自的值。
fn spread<T: PartialEq + Clone>(app: &mut App, ids: &[u64], before: &T, after: &T, set: impl Fn(&mut Clip, T)) {
    if before == after {
        return;
    }
    for &id in ids {
        if let Some(c) = app.project.clip_mut(id) {
            set(c, after.clone());
        }
    }
}

fn batch_transition(app: &mut App, ui: &mut egui::Ui) {
    let ids = batch_ids(app, |c| c.content.is_visual());
    if ids.is_empty() {
        return;
    }
    // 主要項目優先作為範本。
    let shared = ids.iter().rev().find_map(|&id| app.project.clip(id).and_then(|c| c.transition));
    section(ui, "轉場（套用到選取的片段）", true, |ui| {
        let mut kind = shared.map(|t| t.kind);
        egui::ComboBox::from_id_salt("transition_kind_multi")
            .selected_text(kind.map_or("加入轉場…", TransitionKind::label))
            .show_ui(ui, |ui| {
                for k in TransitionKind::ALL {
                    ui.selectable_value(&mut kind, Some(k), k.label());
                }
            });
        let Some(kind) = kind else {
            ui.weak("轉場會加在與前一段緊鄰的片段開頭。");
            return;
        };
        let mut t = shared.unwrap_or_else(|| ClipTransition::new(kind));
        t.set_kind(kind);
        if shared.is_some() {
            transition_params(ui, &mut t);
        }
        // 換種類或第一次加入時套到所有交界；調參數只更新已有轉場的片段。
        if shared.map(|s| s.kind) != Some(kind) {
            app.set_transitions(t, &ids);
        } else if shared != Some(t) {
            for &id in &ids {
                if let Some(c) = app.project.clip_mut(id).filter(|c| c.transition.is_some()) {
                    c.transition = Some(t);
                }
            }
        }
        if shared.is_some() {
            ui.horizontal_wrapped(|ui| {
                if ui.button("套用到選取的全部交界").clicked() {
                    app.set_transitions(t, &ids);
                }
                if ui.add(icons::labeled(Icon::Trash, "移除轉場")).clicked() {
                    for &id in &ids {
                        if let Some(c) = app.project.clip_mut(id) {
                            c.transition = None;
                        }
                    }
                }
            });
        }
    });
}

fn batch_animation(app: &mut App, ui: &mut egui::Ui) {
    let ids = batch_ids(app, |c| c.content.is_visual());
    let Some(before) = ids.last().and_then(|&id| app.project.clip(id)).map(|c| c.animations.clone()) else { return };
    let mut a = before.clone();
    section(ui, "動畫（套用到選取的片段）", true, |ui| animation_section(ui, &mut a));
    macro_rules! field {
        ($name:ident) => {
            spread(app, &ids, &before.$name, &a.$name, |c, v| c.animations.$name = v);
        };
    }
    field!(enter);
    field!(enter_duration);
    field!(exit);
    field!(exit_duration);
    field!(looping);
    field!(loop_period);
    field!(loop_strength);
}

fn batch_transform(app: &mut App, ui: &mut egui::Ui) {
    let ids = batch_ids(app, |c| c.content.is_visual());
    let playhead = app.playhead;
    let local = |c: &Clip| (playhead - c.start).clamp(0.0, c.duration);
    let Some(template) = ids.last().and_then(|&id| app.project.clip(id)).cloned() else { return };
    section(ui, "位置與變形（套用到選取的片段）", false, |ui| {
        for (label, name, range, speed) in [
            ("水平", "x", -3.0..=3.0, 0.002),
            ("垂直", "y", -3.0..=3.0, 0.002),
            ("縮放", "scale", 0.0..=10.0, 0.005),
            ("高度比", "stretch", 0.05..=20.0, 0.005),
            ("旋轉", "rotation", -3600.0..=3600.0, 0.5),
            ("透明度", "opacity", 0.0..=1.0, 0.005),
        ] {
            let mut source = template.clone();
            let Some(value) = source.property_mut(name) else { continue };
            let mut v = value.at(local(&template));
            ui.horizontal(|ui| {
                ui.label(label);
                if ui.add(DragValue::new(&mut v).range(range).speed(speed).max_decimals(3)).changed() {
                    for &id in &ids {
                        if let Some(c) = app.project.clip_mut(id) {
                            let at = local(c);
                            if let Some(value) = c.property_mut(name) {
                                value.edit(at, v);
                            }
                        }
                    }
                }
            });
        }
        if ui.button("重設").clicked() {
            for &id in &ids {
                if let Some(c) = app.project.clip_mut(id) {
                    c.transform = Default::default();
                }
            }
        }
    });
}

fn batch_sound(app: &mut App, ui: &mut egui::Ui) {
    let ids = batch_ids(app, |c| c.content.has_audio());
    let Some(template) = ids.last().and_then(|&id| app.project.clip(id)).cloned() else { return };
    let playhead = app.playhead;
    let local = |c: &Clip| (playhead - c.start).clamp(0.0, c.duration);
    section(ui, "聲音（套用到選取的片段）", true, |ui| {
        let mut muted = template.muted;
        ui.checkbox(&mut muted, "靜音");
        spread(app, &ids, &template.muted, &muted, |c, v| c.muted = v);
        let before = template.volume.at(local(&template));
        let mut volume = before;
        ui.add(
            Slider::new(&mut volume, 0.0..=4.0)
                .step_by(0.01)
                .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
                .custom_parser(|s| s.trim().trim_end_matches('%').trim().parse::<f64>().ok().map(|p| p / 100.0))
                .text("音量"),
        );
        spread(app, &ids, &before, &volume, |c, v| {
            let at = local(c);
            c.volume.edit(at, v);
        });
        let (mut fade_in, mut fade_out) = (template.fade_in, template.fade_out);
        ui.add(Slider::new(&mut fade_in, 0.0..=10.0).text("淡入（秒）"));
        ui.add(Slider::new(&mut fade_out, 0.0..=10.0).text("淡出（秒）"));
        spread(app, &ids, &template.fade_in, &fade_in, |c, v| c.fade_in = v);
        spread(app, &ids, &template.fade_out, &fade_out, |c, v| c.fade_out = v);
    });
}

/// 多選時的批次操作。
fn multi_selection(app: &mut App, ui: &mut egui::Ui) {
    ui.heading(format!("已選取 {} 個片段", app.selected.len()));
    ui.label(egui::RichText::new("拖曳任一片段可整組移動；把特效拖到其中一段會套用到整組。").color(theme::MUTED));
    ui.horizontal_wrapped(|ui| {
        if ui.add(icons::labeled(Icon::Scissors, "分割")).on_hover_text("在播放點分割（S）").clicked() {
            app.split_selected();
        }
        if ui.add(icons::labeled(Icon::Copy, "再製")).on_hover_text("Ctrl+D").clicked() {
            app.duplicate_selected();
        }
        if ui.add(icons::labeled(Icon::Trash, "刪除")).on_hover_text("Delete").clicked() {
            app.delete_selected(false);
        }
    });
    batch_transition(app, ui);
    batch_animation(app, ui);
    batch_transform(app, ui);
    batch_sound(app, ui);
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
    // 連動的影像與聲音視為同一個片段編輯。
    let pair = app.selected_pair();
    if app.selected.len() > 1 && pair.is_none() {
        multi_selection(app, ui);
        return;
    }
    let primary = pair.map(|p| p.0).or_else(|| app.selected.primary());
    let Some(id) = primary.filter(|&id| app.project.clip(id).is_some()) else {
        project_settings(app, ui);
        return;
    };
    let playhead = app.playhead;
    let mut action = None;
    let mut browse = false;
    let mut transition_action = None;
    let mut edit_next = None;
    // 轉場時間範圍與下一段的轉場需要看整條軌道，先算好再借用片段。
    let (joined, span, next) = app.project.find(id).map_or((false, None, None), |(t, c)| {
        let track = &app.project.tracks[t];
        let clip = &track.clips[c];
        let next = track
            .clips
            .iter()
            .find(|n| n.transition.is_some() && track.previous_adjacent(n).is_some_and(|p| p.id == id));
        (track.previous_adjacent(clip).is_some(), track.transition_span(clip), next.map(|n| n.id))
    });
    let progress = span.map(|(from, to)| ((playhead - from) / (to - from)).clamp(0.0, 1.0));
    let busy_matte = app.jobs.is_running(super::JOB_MATTE);
    let busy_separate = app.jobs.is_running(super::JOB_SEPARATE);
    let busy_subtitle = app.jobs.is_running(super::JOB_SUBTITLE);
    let mut gpu = app.panels.use_gpu;
    let mut preferred = app.panels.inspector_tab;

    let Some((track_index, _)) = app.project.find(id) else { return };
    let mut new_duration = None;
    // 聲音來自連動片段時，聲音設定與聲音工具改作用在它身上。
    let partner = pair.map(|p| p.1).filter(|&a| app.editable(a));
    let mut new_speed = None;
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
                new_speed = Some((clip.speed, clip.duration));
            }
        }
    });

    let visual = clip.content.is_visual();
    let is_video = matches!(clip.content, Content::Video { .. });
    let is_image = matches!(clip.content, Content::Image { .. });
    let has_audio = clip.content.has_audio() || partner.is_some();
    let mut available = Vec::new();
    if visual {
        available.push(InspectorTab::Picture);
    }
    if has_audio {
        available.push(InspectorTab::Sound);
    }
    if visual {
        available.extend([InspectorTab::Animation, InspectorTab::Effects]);
    }
    let tab = tab_bar(ui, &mut preferred, &available);

    match tab {
        Some(InspectorTab::Picture) => {
            if let Content::Text(t) = &mut clip.content {
                let is_subtitle = &mut clip.is_subtitle;
                section(ui, "文字", true, |ui| {
                    text_section(ui, t);
                    ui.checkbox(is_subtitle, "視為字幕（匯出 SRT）");
                });
            }
            if let Content::Solid { color } = &mut clip.content {
                color_row(ui, "色塊顏色", color);
            }
            section(ui, "位置與變形", true, |ui| {
                let t = &mut clip.transform;
                animated_row(ui, "水平", &mut t.x, local, -3.0..=3.0, 0.002);
                animated_row(ui, "垂直", &mut t.y, local, -3.0..=3.0, 0.002);
                animated_row(ui, "縮放", &mut t.scale, local, 0.0..=10.0, 0.005);
                animated_row(ui, "高度比", &mut t.stretch, local, 0.05..=20.0, 0.005);
                animated_row(ui, "旋轉", &mut t.rotation, local, -3600.0..=3600.0, 0.5);
                animated_row(ui, "透明度", &mut t.opacity, local, 0.0..=1.0, 0.005);
                if ui.button("重設").clicked() {
                    *t = Default::default();
                }
            });
            if is_video || is_image {
                section(ui, "AI 背景移除", true, |ui| {
                    ui.checkbox(&mut gpu, "使用顯示卡加速");
                    ui.horizontal(|ui| {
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
                });
            }
        }
        Some(InspectorTab::Animation) => {
            if clip.transition.is_some() {
                section(ui, "轉場（進入本片段）", true, |ui| {
                    transition_action = transition_section(ui, &mut clip.transition, joined, progress);
                });
            } else if ui.add(icons::labeled(Icon::Transition, "瀏覽轉場")).clicked() {
                transition_action = Some(TransitionAction::Browse);
            }
            if let Some(next) = next {
                if ui.add(icons::labeled(Icon::Transition, "編輯與下一段的轉場")).clicked() {
                    edit_next = Some(next);
                }
            }
            section(ui, "動畫（入場／出場／循環）", true, |ui| animation_section(ui, &mut clip.animations));
        }
        Some(InspectorTab::Effects) => effect_section(ui, clip, local, &mut browse),
        Some(InspectorTab::Sound) => {
            if clip.content.has_audio() {
                section(ui, "聲音", true, |ui| sound_section(ui, clip, local));
            }
        }
        None => {}
    }

    app.panels.use_gpu = gpu;
    if let Some(audio) = partner {
        if let Some(c) = app.project.clip_mut(audio) {
            if let Some((speed, duration)) = new_speed {
                c.speed = speed;
                c.duration = duration.min(c.max_duration());
            }
            let local = (playhead - c.start).clamp(0.0, c.duration);
            if tab == Some(InspectorTab::Sound) {
                section(ui, "聲音（連動的音訊）", true, |ui| {
                    sound_section(ui, c, local);
                    ui.weak("按住 Ctrl 點選單一片段可分開調整。");
                });
            }
        }
    }
    if tab == Some(InspectorTab::Sound) {
        section(ui, "AI 聲音工具", true, |ui| {
            ui.checkbox(&mut gpu, "使用顯示卡加速");
            if ui.add_enabled(!busy_separate, icons::labeled(Icon::Waveform, "分離人聲／伴奏")).clicked() {
                action = Some(Action::SeparateVocals);
            }
            if ui.add_enabled(!busy_subtitle, icons::labeled(Icon::Captions, "自動產生字幕")).clicked() {
                action = Some(Action::AutoSubtitle);
            }
            ui.weak("字幕語言與模型在左側「字幕」分頁設定");
        });
    }
    app.panels.inspector_tab = preferred;
    let sound_id = partner.unwrap_or(id);
    if browse {
        app.panels.tab = Tab::Effects;
    }
    match (transition_action, span) {
        (Some(TransitionAction::Preview(p)), Some((from, to))) => {
            // 終點本身已經不算在轉場內，停在它前面一點。
            app.seek(from + (to - from) * p.min(0.999));
        }
        (Some(TransitionAction::Play), Some((from, to))) => app.play_range(from - 0.5, to + 0.5),
        (Some(TransitionAction::Everywhere(t)), _) => app.apply_transition_everywhere(t),
        (Some(TransitionAction::Browse), _) => app.panels.tab = Tab::Transitions,
        _ => {}
    }
    if let Some(next) = edit_next {
        app.select_clip(next);
        app.show_transition(next);
    }
    if let Some(end) = new_duration {
        let mut ids = vec![id];
        ids.extend(partner);
        app.project.trim_clips(&ids, id, false, end);
    }
    match action {
        Some(Action::RemoveBackground(kind)) => app.start_matte(ui.ctx(), id, kind),
        Some(Action::SeparateVocals) => app.start_separate(ui.ctx(), sound_id),
        Some(Action::AutoSubtitle) => app.start_subtitles(ui.ctx(), sound_id),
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
                ("Ctrl + 點擊", "單獨選取／加選"),
                ("Shift + 點擊", "範圍選取"),
                ("Ctrl + A", "全選"),
                ("右鍵", "片段／軌道選單"),
                ("S", "分割片段"),
                ("Delete", "刪除片段"),
                ("Ctrl + C / X / V", "複製／剪下／貼上"),
                ("Ctrl + D", "再製片段"),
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
