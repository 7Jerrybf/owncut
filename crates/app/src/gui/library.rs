//! 特效與轉場面板：用目前畫面即時預覽、調整參數、拖曳套用。

use super::App;
use super::icons::Icon;
use super::theme;
use eframe::egui::{self, Align2, Color32, ColorImage, FontId, Rect, Sense, Slider, Stroke, StrokeKind, TextureHandle, pos2, vec2};
use owncut_core::compositor::Renderer;
use owncut_core::effects::{self, Effect, EffectKind};
use owncut_core::frame::Frame;
use owncut_core::transition::{self, ClipTransition, MAX_LENGTH, MIN_LENGTH, TransitionKind};
use owncut_core::{Clip, Project, TrackKind};
use std::sync::mpsc::{Receiver, Sender, channel};

/// 預覽圖短邊像素。
const PREVIEW_SHORT: u32 = 216;
const CARD_MIN_W: f32 = 112.0;
/// 轉場動畫一輪秒數（含頭尾停留）。
const CYCLE: f64 = 1.8;

/// 要在背景合成的一格畫面。
#[derive(Clone, PartialEq)]
struct Shot {
    project: Project,
    time: f64,
}

struct Worker {
    requests: Sender<Vec<Shot>>,
    results: Receiver<Vec<Frame>>,
}

/// 預覽素材：目前專案的畫面，沒有可用畫面時用示意圖。
struct Source {
    worker: Option<Worker>,
    requested: Vec<Shot>,
    frames: Vec<Frame>,
    /// 畫面每換一次加一，縮圖據此重做。
    version: u64,
}

impl Source {
    fn new(samples: usize) -> Self {
        Self { worker: None, requested: Vec::new(), frames: (0..samples).map(sample).collect(), version: 0 }
    }

    fn update(&mut self, ctx: &egui::Context, shots: Vec<Shot>) {
        if shots != self.requested {
            if shots.is_empty() {
                self.frames = (0..self.frames.len()).map(sample).collect();
                self.version += 1;
            } else {
                let worker = self.worker.get_or_insert_with(|| spawn(ctx.clone()));
                let _ = worker.requests.send(shots.clone());
            }
            self.requested = shots;
        }
        if let Some(frames) = self.worker.as_ref().and_then(|w| w.results.try_iter().last()) {
            if !self.requested.is_empty() {
                self.frames = frames;
                self.version += 1;
            }
        }
    }
}

fn spawn(ctx: egui::Context) -> Worker {
    let (requests, incoming) = channel::<Vec<Shot>>();
    let (outgoing, results) = channel();
    std::thread::spawn(move || {
        let mut renderer = Renderer::new();
        renderer.stable_decode = true;
        while let Ok(mut shots) = incoming.recv() {
            while let Ok(newer) = incoming.try_recv() {
                shots = newer;
            }
            let frames: Vec<Frame> = shots
                .iter()
                .map(|s| {
                    let (w, h) = owncut_core::export::size_for(&s.project, PREVIEW_SHORT);
                    renderer.render(&s.project, s.time, w, h)
                })
                .collect();
            if outgoing.send(frames).is_err() {
                break;
            }
            ctx.request_repaint();
        }
    });
    Worker { requests, results }
}

/// 示意圖：漸層、圓形與一塊綠色（示範去背）。兩種色調供轉場前後使用。
fn sample(variant: usize) -> Frame {
    let (w, h) = (384u32, 216u32);
    let mut frame = Frame::new(w, h);
    for (i, p) in frame.data.chunks_exact_mut(4).enumerate() {
        let (x, y) = ((i as u32 % w) as f32 / w as f32, (i as u32 / w) as f32 / h as f32);
        let mut c = if variant == 0 {
            [60.0 + 190.0 * x, 90.0 + 100.0 * y, 200.0 - 120.0 * x]
        } else {
            [30.0 + 60.0 * y, 160.0 - 110.0 * x, 90.0 + 150.0 * x]
        };
        let disc = if variant == 0 { (0.32, 0.45) } else { (0.68, 0.55) };
        if ((x - disc.0) * 16.0 / 9.0).powi(2) + (y - disc.1).powi(2) < 0.07 {
            c = [250.0, 225.0 - 90.0 * y, 120.0];
        }
        if variant == 0 && x > 0.68 && x < 0.9 && y > 0.25 && y < 0.75 {
            c = [0.0, 220.0, 20.0];
        }
        p.copy_from_slice(&[c[0] as u8, c[1] as u8, c[2] as u8, 255]);
    }
    frame
}

/// 只含這個片段的暫時專案，用來取得它自己的畫面。
fn isolated(project: &Project, clip: &Clip, time: f64, keep_effects: bool) -> Shot {
    let mut only = Project::new(project.width, project.height, project.fps);
    only.background = project.background;
    let mut clip = clip.clone();
    clip.animations = Default::default();
    clip.transition = None;
    if !keep_effects {
        clip.effects.clear();
    }
    only.add_clip(clip);
    Shot { project: only, time }
}

/// 特效預覽用的畫面：選取的片段優先，否則播放點上最上層的片段。
fn effect_shots(app: &App) -> Vec<Shot> {
    let visual = |c: &&Clip| c.content.is_visual();
    let selected = app.selected.items().iter().rev().filter_map(|&id| app.project.clip(id)).find(visual);
    let under = || {
        app.project
            .tracks
            .iter()
            .rev()
            .filter(|t| t.kind == TrackKind::Video && !t.hidden)
            .flat_map(|t| t.clips.iter())
            .find(|c| c.contains(app.playhead))
    };
    let Some(clip) = selected.or_else(under) else { return Vec::new() };
    let time = if clip.contains(app.playhead) { app.playhead } else { clip.start + clip.duration / 2.0 };
    vec![isolated(&app.project, clip, time, false)]
}

/// 轉場預覽的前後畫面：選取片段的接點優先，否則專案中第一個接點。
fn transition_shots(app: &App) -> Vec<Shot> {
    let junction = |id: u64| {
        let (t, c) = app.project.find(id)?;
        let track = &app.project.tracks[t];
        let to = &track.clips[c];
        let from = track.previous_adjacent(to).filter(|_| track.kind == TrackKind::Video)?;
        Some((from, to))
    };
    let found = app
        .selected
        .items()
        .iter()
        .rev()
        .find_map(|&id| junction(id))
        .or_else(|| app.project.clips().find_map(|c| junction(c.id)));
    let Some((from, to)) = found else { return Vec::new() };
    let last = (from.end() - 1.0 / app.project.fps).max(from.start);
    vec![isolated(&app.project, from, last, true), isolated(&app.project, to, to.start, true)]
}

fn upload(ctx: &egui::Context, slot: &mut Option<TextureHandle>, name: &str, frame: &Frame) {
    let image = ColorImage::from_rgba_unmultiplied([frame.width as usize, frame.height as usize], &frame.data);
    match slot {
        Some(t) => t.set(image, egui::TextureOptions::LINEAR),
        None => *slot = Some(ctx.load_texture(name, image, egui::TextureOptions::LINEAR)),
    }
}

/// 在 `area` 內保持比例置中畫出材質。
fn picture(ui: &egui::Ui, area: Rect, texture: &TextureHandle) {
    let size = texture.size_vec2();
    let fit = (area.width() / size.x).min(area.height() / size.y);
    let rect = Rect::from_center_size(area.center(), size * fit);
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
}

#[derive(Default)]
struct Thumb<K> {
    key: Option<K>,
    texture: Option<TextureHandle>,
}

pub struct Library {
    /// 每種特效目前調整的參數，套用與拖曳時使用。
    drafts: Vec<Effect>,
    effect: usize,
    effect_source: Source,
    effect_thumbs: Vec<Thumb<(u64, Effect)>>,
    effect_original: Thumb<u64>,
    pub transition: ClipTransition,
    transition_source: Source,
    transition_thumbs: Vec<Thumb<(u64, u32)>>,
    transition_detail: Option<TextureHandle>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            drafts: EffectKind::ALL.into_iter().map(Effect::new).collect(),
            effect: 0,
            effect_source: Source::new(1),
            effect_thumbs: EffectKind::ALL.iter().map(|_| Thumb { key: None, texture: None }).collect(),
            effect_original: Default::default(),
            transition: ClipTransition::new(TransitionKind::Dissolve),
            transition_source: Source::new(2),
            transition_thumbs: TransitionKind::ALL.iter().map(|_| Thumb { key: None, texture: None }).collect(),
            transition_detail: None,
        }
    }
}

impl Library {
    /// 目前選到的特效與其參數。
    #[cfg(test)]
    pub fn draft(&mut self, kind: EffectKind) -> &mut Effect {
        let i = self.drafts.iter().position(|e| e.kind == kind).expect("每種特效都有草稿");
        &mut self.drafts[i]
    }

    fn effect_texture(&mut self, ctx: &egui::Context, i: usize) -> Option<&TextureHandle> {
        let source = &self.effect_source;
        let key = (source.version, self.drafts[i].clone());
        if self.effect_thumbs[i].key.as_ref() != Some(&key) {
            let mut frame = source.frames.first()?.clone();
            let time = source.requested.first().map_or(0.0, |s| s.time);
            effects::apply(&mut frame, &key.1, 0.0, time);
            let thumb = &mut self.effect_thumbs[i];
            upload(ctx, &mut thumb.texture, "effect", &frame);
            thumb.key = Some(key);
        }
        self.effect_thumbs[i].texture.as_ref()
    }

    fn original_texture(&mut self, ctx: &egui::Context) -> Option<&TextureHandle> {
        let version = self.effect_source.version;
        if self.effect_original.key != Some(version) {
            let frame = self.effect_source.frames.first()?;
            upload(ctx, &mut self.effect_original.texture, "effect_original", frame);
            self.effect_original.key = Some(version);
        }
        self.effect_original.texture.as_ref()
    }

    fn blended(&self, t: &ClipTransition, progress: f64) -> Option<Frame> {
        let [a, b] = self.transition_source.frames.as_slice() else { return None };
        Some(transition::blend(t, a.clone(), b.clone(), progress))
    }

    fn transition_texture(&mut self, ctx: &egui::Context, i: usize, progress: f64) -> Option<&TextureHandle> {
        let key = (self.transition_source.version, (progress * 1000.0) as u32);
        if self.transition_thumbs[i].key != Some(key) {
            let frame = self.blended(&ClipTransition::new(TransitionKind::ALL[i]), progress)?;
            let thumb = &mut self.transition_thumbs[i];
            upload(ctx, &mut thumb.texture, "transition", &frame);
            thumb.key = Some(key);
        }
        self.transition_thumbs[i].texture.as_ref()
    }
}

/// 拖曳與播放中暫停更新預覽素材，避免拖慢操作。
fn may_refresh(app: &App, ui: &egui::Ui) -> bool {
    app.player.is_none() && !ui.input(|i| i.pointer.any_down())
}

/// 一張可點選、可拖曳的預覽卡片。
fn card(ui: &mut egui::Ui, width: f32, label: &str, chosen: bool) -> (egui::Response, Rect) {
    let (rect, response) = ui.allocate_exact_size(vec2(width, width * 9.0 / 16.0 + 24.0), Sense::click_and_drag());
    let area = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - 24.0));
    let hovered = response.hovered() || response.dragged();
    ui.painter().rect_filled(rect, 8.0, if hovered { theme::CARD } else { theme::BG });
    let border = if chosen {
        Stroke::new(2.5, theme::ACCENT)
    } else if hovered {
        Stroke::new(1.5, theme::ACCENT)
    } else {
        Stroke::new(1.5, theme::BORDER)
    };
    ui.painter().rect_stroke(rect, 8.0, border, StrokeKind::Inside);
    ui.painter().text(
        pos2(rect.center().x, rect.bottom() - 12.0),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(14.0),
        theme::TEXT,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    (response, area.shrink(4.0))
}

fn grid(ui: &egui::Ui) -> f32 {
    let gap = ui.spacing().item_spacing.x;
    let columns = ((ui.available_width() + gap) / (CARD_MIN_W + gap)).floor().max(1.0);
    ((ui.available_width() - gap * (columns - 1.0)) / columns).floor()
}

/// 上方預覽框尺寸：與參數左右並排，保留清單的高度。
fn preview_size(ui: &egui::Ui) -> egui::Vec2 {
    let width = (ui.available_width() * 0.48).clamp(100.0, 180.0).floor();
    vec2(width, (width * 9.0 / 16.0).max(66.0).floor())
}

/// 固定在清單上方：預覽與參數。
pub fn effect_detail(app: &mut App, ui: &mut egui::Ui) {
    if may_refresh(app, ui) {
        let shots = effect_shots(app);
        app.panels.library.effect_source.update(ui.ctx(), shots);
    }
    let mut apply = None;
    theme::card(ui, |ui| {
        let library = &mut app.panels.library;
        let i = library.effect;
        ui.horizontal_top(|ui| {
            let (area, response) = ui.allocate_exact_size(preview_size(ui), Sense::click_and_drag());
            let compare = response.is_pointer_button_down_on();
            let texture =
                if compare { library.original_texture(ui.ctx()) } else { library.effect_texture(ui.ctx(), i) };
            if let Some(t) = texture {
                picture(ui, area, t);
            }
            response.on_hover_text("按住可比較原圖");
            let draft = &mut library.drafts[i];
            let kind = draft.kind;
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let name = if compare { "原圖" } else { kind.label() };
                ui.add(egui::Label::new(egui::RichText::new(name).strong()).truncate());
                if kind.is_toggle() {
                    ui.label(egui::RichText::new("開關型特效").small().color(theme::MUTED));
                } else {
                    let (lo, hi, _) = kind.range();
                    ui.spacing_mut().slider_width = (ui.available_width() - 62.0).max(40.0);
                    ui.add(Slider::new(&mut draft.amount.value, lo..=hi)).on_hover_text("強度");
                }
                ui.horizontal(|ui| {
                    if ui.small_button("重設").clicked() {
                        *draft = Effect::new(kind);
                    }
                    if kind == EffectKind::ChromaKey {
                        ui.color_edit_button_srgb(&mut draft.color).on_hover_text("要去除的顏色");
                    }
                });
            });
        });
        let button = theme::primary(Icon::Plus, "套用到選取片段").min_size(vec2(ui.available_width(), 34.0));
        if ui.add_enabled(!app.selected.is_empty(), button).clicked() {
            apply = Some(app.panels.library.drafts[i].clone());
        }
    });
    if let Some(effect) = apply {
        app.apply_effect(effect, None);
    }
}

/// 特效清單：拖到時間軸片段上套用。
pub fn effect_list(app: &mut App, ui: &mut egui::Ui) {
    let width = grid(ui);
    let mut apply = None;
    ui.horizontal_wrapped(|ui| {
        let library = &mut app.panels.library;
        for (i, kind) in EffectKind::ALL.into_iter().enumerate() {
            let (response, area) = card(ui, width, kind.label(), library.effect == i);
            if ui.is_rect_visible(area) {
                if let Some(t) = library.effect_texture(ui.ctx(), i) {
                    picture(ui, area, t);
                }
            }
            if response.clicked() || response.drag_started() {
                library.effect = i;
            }
            response.dnd_set_drag_payload(library.drafts[i].clone());
            if response.double_clicked() {
                apply = Some(library.drafts[i].clone());
            }
            response.on_hover_text("點選調整參數；拖到時間軸片段或按兩下套用");
        }
    });
    if let Some(effect) = apply {
        app.apply_effect(effect, None);
    }
}

/// 目前時間在動畫循環中的進度：頭尾各停留一下。
fn looping(ui: &egui::Ui) -> f64 {
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    let phase = (ui.input(|i| i.time) / CYCLE).fract();
    ((phase - 0.2) / 0.6).clamp(0.0, 1.0)
}

pub fn transition_detail(app: &mut App, ui: &mut egui::Ui) {
    if may_refresh(app, ui) {
        let shots = transition_shots(app);
        app.panels.library.transition_source.update(ui.ctx(), shots);
    }
    let mut apply = None;
    theme::card(ui, |ui| {
        let library = &mut app.panels.library;
        ui.horizontal_top(|ui| {
            let (area, _) = ui.allocate_exact_size(preview_size(ui), Sense::hover());
            let progress = looping(ui);
            if let Some(frame) = library.blended(&library.transition, progress) {
                upload(ui.ctx(), &mut library.transition_detail, "transition_detail", &frame);
            }
            if let Some(t) = &library.transition_detail {
                picture(ui, area, t);
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let name = library.transition.kind.label();
                ui.add(egui::Label::new(egui::RichText::new(name).strong()).truncate());
                ui.spacing_mut().slider_width = (ui.available_width() - 62.0).max(40.0);
                ui.add(Slider::new(&mut library.transition.duration, MIN_LENGTH..=MAX_LENGTH))
                    .on_hover_text("轉場秒數");
                ui.label(egui::RichText::new("秒").small().color(theme::MUTED));
            });
        });
        egui::CollapsingHeader::new("更多參數").id_salt("library_transition").show_unindented(ui, |ui| {
            egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                super::inspector::transition_params(ui, &mut library.transition);
            });
        });
        let chosen = library.transition;
        ui.columns(2, |columns| {
            let width = |ui: &egui::Ui| vec2(ui.available_width(), 34.0);
            let ui = &mut columns[0];
            let selected = egui::Button::new(egui::RichText::new("套用到選取").color(theme::ON_ACCENT).strong()).fill(theme::ACCENT).min_size(width(ui));
            if ui.add_enabled(!app.selected.is_empty(), selected).clicked() {
                apply = Some((chosen, false));
            }
            let ui = &mut columns[1];
            if ui.add(egui::Button::new("全部接點").min_size(width(ui))).clicked() {
                apply = Some((chosen, true));
            }
        });
    });
    if let Some((t, everywhere)) = apply {
        if everywhere {
            app.apply_transition_everywhere(t);
        } else {
            app.apply_transition(t, None);
        }
    }
}

/// 轉場清單：拖到兩段畫面的交界。
pub fn transition_list(app: &mut App, ui: &mut egui::Ui) {
    let width = grid(ui);
    let mut apply = None;
    ui.horizontal_wrapped(|ui| {
        for (i, kind) in TransitionKind::ALL.into_iter().enumerate() {
            let chosen = app.panels.library.transition.kind == kind;
            let (response, area) = card(ui, width, kind.label(), chosen);
            let progress = if response.hovered() { looping(ui) } else { 0.5 };
            let library = &mut app.panels.library;
            if ui.is_rect_visible(area) {
                if let Some(t) = library.transition_texture(ui.ctx(), i, progress) {
                    picture(ui, area, t);
                }
            }
            if response.clicked() || response.drag_started() {
                library.transition.set_kind(kind);
            }
            let mut payload = library.transition;
            payload.set_kind(kind);
            response.dnd_set_drag_payload(payload);
            if response.double_clicked() {
                apply = Some(payload);
            }
            response.on_hover_text("拖到兩段畫面的交界，或按兩下套用到選取片段的開頭");
        }
    });
    if let Some(t) = apply {
        app.apply_transition(t, None);
    }
}

/// 拖曳特效或轉場時跟著游標的提示。
pub fn drag_preview(ctx: &egui::Context) {
    let effect = egui::DragAndDrop::payload::<Effect>(ctx).map(|e| format!("特效：{}", e.kind.label()));
    let transition =
        egui::DragAndDrop::payload::<ClipTransition>(ctx).map(|t| format!("轉場：{}", t.kind.label()));
    let Some(text) = effect.or(transition) else { return };
    let Some(pointer) = ctx.pointer_interact_pos() else { return };
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    egui::Area::new(egui::Id::unique("library_drag"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pointer + vec2(14.0, 10.0))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.add(egui::Label::new(text).extend());
            });
        });
}
