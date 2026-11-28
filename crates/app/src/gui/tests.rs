//! 無視窗的介面互動測試：送入合成的滑鼠事件。

use super::*;
use super::panels::Tab;
use eframe::egui::{Event, PointerButton, Pos2, RawInput, Rect, pos2, vec2};
use owncut_core::Content;

/// 時間軸上第 `t` 秒的水平座標（每秒 60 像素）。
fn x_at(t: f32) -> f32 {
    timeline::HEADER_W + t * 60.0
}

fn frame(ctx: &egui::Context, app: &mut App, events: Vec<Event>) {
    let input =
        RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 500.0))), events, ..Default::default() };
    let mut output = ctx.run_ui(input, |ui| timeline::show(app, ui));
    // 沒有繪圖後端，材質更新直接丟棄。
    output.textures_delta.clear();
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() }
}

fn click(ctx: &egui::Context, app: &mut App, pos: Pos2) {
    frame(ctx, app, vec![Event::PointerMoved(pos)]);
    frame(ctx, app, vec![button(pos, true)]);
    frame(ctx, app, vec![button(pos, false)]);
}

fn drag(ctx: &egui::Context, app: &mut App, from: Pos2, to: Pos2) {
    frame(ctx, app, vec![Event::PointerMoved(from)]);
    frame(ctx, app, vec![button(from, true)]);
    for i in 1..=6 {
        let p = from + (to - from) * (i as f32 / 6.0);
        frame(ctx, app, vec![Event::PointerMoved(p)]);
    }
    frame(ctx, app, vec![button(to, false)]);
    frame(ctx, app, vec![]);
}

fn setup() -> (egui::Context, App, u64, f32) {
    let ctx = egui::Context::default();
    let mut app = App::new(ctx.clone());
    app.view.snap = false;
    let content = Content::Solid { color: [255, 0, 0, 255] };
    let id = app.project.add_clip(Clip::new("c", content, 0.0, 4.0));
    frame(&ctx, &mut app, vec![]);
    // 由上往下找出片段所在的列。
    let y = (30..400)
        .step_by(4)
        .map(|y| y as f32)
        .find(|&y| {
            app.selected = None;
            click(&ctx, &mut app, pos2(x_at(2.0), y));
            app.selected == Some(id)
        })
        .expect("點擊片段應能選取");
    // 取列的中段，避免落在邊界。
    (ctx, app, id, y + 24.0)
}

#[test]
fn drag_moves_clip() {
    let (ctx, mut app, id, y) = setup();
    drag(&ctx, &mut app, pos2(x_at(2.0), y), pos2(x_at(5.0), y));
    let clip = app.project.clip(id).unwrap();
    assert!((clip.start - 3.0).abs() < 0.05, "start = {}", clip.start);
    assert_eq!(clip.duration, 4.0);
    assert!(app.view.drag.is_none());
}

#[test]
fn dragging_edges_trims_clip() {
    let (ctx, mut app, id, y) = setup();
    drag(&ctx, &mut app, pos2(x_at(4.0) - 3.0, y), pos2(x_at(2.0), y));
    assert!((app.project.clip(id).unwrap().duration - 2.0).abs() < 0.1);
    drag(&ctx, &mut app, pos2(x_at(0.0) + 3.0, y), pos2(x_at(1.0), y));
    let clip = app.project.clip(id).unwrap();
    assert!((clip.start - 1.0).abs() < 0.1, "start = {}", clip.start);
    assert!((clip.end() - 2.0).abs() < 0.1);
}

#[test]
fn drag_moves_clip_to_another_track() {
    let (ctx, mut app, id, y) = setup();
    let before = app.project.find(id).unwrap().0;
    // 上一列是更上層的影像軌。
    let up = timeline::VIDEO_ROW_H + timeline::ROW_GAP;
    drag(&ctx, &mut app, pos2(x_at(2.0), y), pos2(x_at(2.0), y - up));
    assert_eq!(app.project.find(id).unwrap().0, before + 1);
}

#[test]
fn split_then_undo_redo() {
    let (_ctx, mut app, _id, _y) = setup();
    app.committed = app.project.clone();
    app.playhead = 1.0;
    app.split_selected();
    assert_eq!(app.project.clips().count(), 2);
    app.undo.push(std::mem::replace(&mut app.committed, app.project.clone()));
    app.undo();
    assert_eq!(app.project.clips().count(), 1);
    app.redo();
    assert_eq!(app.project.clips().count(), 2);
}

#[test]
fn every_panel_renders_for_every_clip_kind() {
    use owncut_core::effects::{Effect, EffectKind};
    use owncut_core::project::TextStyle;
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    theme::apply(&ctx);
    let mut app = App::new(ctx.clone());
    let contents = [
        Content::Video { path: "v.mp4".into(), width: 640, height: 360, source_duration: 9.0, has_audio: true },
        Content::Image { path: "i.png".into(), width: 64, height: 64 },
        Content::Audio { path: "a.wav".into(), source_duration: 9.0 },
        Content::Text(TextStyle::default()),
        Content::Solid { color: [1, 2, 3, 255] },
    ];
    let mut ids = vec![None];
    for content in contents {
        let mut clip = Clip::new("c", content, 0.0, 4.0);
        clip.effects = EffectKind::ALL.into_iter().map(Effect::new).collect();
        clip.transform.x.set_key(0.0, 0.1, Default::default());
        clip.is_subtitle = true;
        ids.push(Some(app.project.add_clip(clip)));
    }
    let before = app.project.clone();
    app.panels.export_open = true;
    for tab in [Tab::Media, Tab::Text, Tab::Download, Tab::Subtitle, Tab::Speech, Tab::Script] {
        app.panels.tab = tab;
        for &id in &ids {
            app.selected = id;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120.0, 2400.0))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                app.thumbs.update();
                app.layout(ui);
                panels::export_window(&mut app, ui.ctx());
            });
            output.textures_delta.clear();
        }
    }
    // 只是顯示畫面不應修改專案。
    assert_eq!(app.project, before);
}

#[test]
fn every_icon_loads() {
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    let mut output = ctx.run_ui(RawInput::default(), |ui| {
        for &icon in icons::Icon::ALL {
            let result = icons::image(icon, 24.0).load_for_size(ui.ctx(), vec2(24.0, 24.0));
            assert!(matches!(result, Ok(egui::load::TexturePoll::Ready { .. })), "{icon:?} 無法載入");
        }
    });
    output.textures_delta.clear();
}

#[test]
fn stepping_stays_on_frame_boundaries() {
    let ctx = egui::Context::default();
    let mut app = App::new(ctx);
    app.playhead = 0.51;
    app.step(1.0 / app.project.fps);
    assert!((app.playhead - 16.0 / 30.0).abs() < 1e-9);
    app.step(-100.0);
    assert_eq!(app.playhead, 0.0);
}

#[test]
fn clicking_the_preview_scrubber_seeks() {
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    theme::apply(&ctx);
    let mut app = App::new(ctx.clone());
    app.project.add_clip(Clip::new("c", Content::Solid { color: [255, 0, 0, 255] }, 0.0, 10.0));
    let show = |app: &mut App, events: Vec<Event>| {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| transport::show(app, ui));
        output.textures_delta.clear();
    };
    show(&mut app, vec![]);
    // 進度列在控制區上緣；水平置中點約為一半長度。
    let found = (300..390).step_by(3).any(|y| {
        let p = pos2(300.0, y as f32);
        show(&mut app, vec![Event::PointerMoved(p)]);
        show(&mut app, vec![button(p, true)]);
        show(&mut app, vec![button(p, false)]);
        (app.playhead - 5.0).abs() < 0.3
    });
    assert!(found, "playhead = {}", app.playhead);
}
