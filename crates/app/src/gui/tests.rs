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
            app.selected.clear();
            click(&ctx, &mut app, pos2(x_at(2.0), y));
            app.selected.primary() == Some(id)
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
    for tab in [Tab::Media, Tab::Effects, Tab::Transitions, Tab::Text, Tab::Download, Tab::Subtitle, Tab::Speech] {
        app.panels.tab = tab;
        for (inspector_tab, &id) in ids.iter().flat_map(|id| {
            use super::inspector::InspectorTab::*;
            [Picture, Sound, Animation, Effects].into_iter().map(move |t| (t, id))
        }) {
            app.panels.inspector_tab = inspector_tab;
            match id {
                Some(id) => app.selected.set(id),
                None => app.selected.clear(),
            }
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

/// 帶修飾鍵點擊。
fn click_with(ctx: &egui::Context, app: &mut App, pos: Pos2, modifiers: egui::Modifiers) {
    frame(ctx, app, vec![Event::ModifiersChanged(modifiers)]);
    click(ctx, app, pos);
    frame(ctx, app, vec![Event::ModifiersChanged(egui::Modifiers::NONE)]);
}

fn add_solid(app: &mut App, start: f64) -> u64 {
    app.project.add_clip(Clip::new("c", Content::Solid { color: [0, 255, 0, 255] }, start, 2.0))
}

#[test]
fn ctrl_and_shift_click_select_many_clips() {
    let (ctx, mut app, a, y) = setup();
    let b = add_solid(&mut app, 5.0);
    let c = add_solid(&mut app, 8.0);
    frame(&ctx, &mut app, vec![]);
    // 避免連續點擊被當成雙擊，位置各自不同。
    click(&ctx, &mut app, pos2(x_at(1.0), y));
    click_with(&ctx, &mut app, pos2(x_at(9.0), y), egui::Modifiers::COMMAND);
    assert_eq!(app.selected.items(), [a, c]);
    click_with(&ctx, &mut app, pos2(x_at(9.2), y), egui::Modifiers::COMMAND);
    assert_eq!(app.selected.items(), [a]);
    click_with(&ctx, &mut app, pos2(x_at(1.5), y), egui::Modifiers::NONE);
    click_with(&ctx, &mut app, pos2(x_at(8.5), y), egui::Modifiers::SHIFT);
    assert_eq!(app.selected.len(), 3);
    assert!(app.selected.contains(&b));
    // 按著 Ctrl 點空白處保留多選。
    click_with(&ctx, &mut app, pos2(x_at(15.0), y), egui::Modifiers::COMMAND);
    assert_eq!(app.selected.len(), 3);
    app.delete_selected(false);
    assert_eq!(app.project.clips().count(), 0);
    assert!(app.selected.is_empty());
}

#[test]
fn dragging_a_selected_clip_moves_the_group() {
    let (ctx, mut app, a, y) = setup();
    let b = add_solid(&mut app, 5.0);
    app.selected.replace(vec![a, b]);
    frame(&ctx, &mut app, vec![]);
    drag(&ctx, &mut app, pos2(x_at(1.0), y), pos2(x_at(3.0), y));
    assert!((app.project.clip(a).unwrap().start - 2.0).abs() < 0.05);
    assert!((app.project.clip(b).unwrap().start - 7.0).abs() < 0.05);
    assert_eq!(app.selected.len(), 2);
    // 往左拖過頭時整組停在開頭，間距不變。
    drag(&ctx, &mut app, pos2(x_at(3.0), y), pos2(x_at(0.0), y));
    assert!(app.project.clip(a).unwrap().start < 0.05);
    assert!((app.project.clip(b).unwrap().start - 5.0).abs() < 0.05);
}

#[test]
fn header_trash_button_deletes_the_track() {
    let (ctx, mut app, id, _y) = setup();
    let before = app.project.tracks.len();
    let x = timeline::HEADER_W - 22.0;
    let index = app.project.find(id).unwrap().0;
    app.project.tracks[index].locked = true;
    let sweep = |ctx: &egui::Context, app: &mut App| {
        for y in (30..400).step_by(6) {
            click(ctx, app, pos2(x, y as f32));
            if app.project.clip(id).is_none() {
                break;
            }
        }
    };
    sweep(&ctx, &mut app);
    // 鎖定的軌道刪不掉，其他軌道可以。
    assert!(app.project.clip(id).is_some());
    assert!(app.project.tracks.len() < before);
    app.project.tracks.iter_mut().for_each(|t| t.locked = false);
    sweep(&ctx, &mut app);
    assert!(app.project.clip(id).is_none());
    assert!(app.selected.is_empty());
}

#[test]
fn right_click_opens_the_track_menu_on_header_and_empty_lane() {
    let (ctx, mut app, _, y) = setup();
    let secondary = |pos: Pos2, pressed: bool| Event::PointerButton {
        pos,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Default::default(),
    };
    // 名稱、標頭空白處、時間軸空白處。
    for x in [40.0, timeline::HEADER_W - 40.0, x_at(10.0)] {
        let pos = pos2(x, y);
        let before = app.playhead;
        frame(&ctx, &mut app, vec![Event::PointerMoved(pos)]);
        frame(&ctx, &mut app, vec![secondary(pos, true)]);
        frame(&ctx, &mut app, vec![secondary(pos, false)]);
        frame(&ctx, &mut app, vec![]);
        assert!(egui::Popup::is_any_open(&ctx), "x = {x}");
        assert_eq!(app.playhead, before, "右鍵不應移動播放點");
        let escape =
            Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        frame(&ctx, &mut app, vec![escape]);
        frame(&ctx, &mut app, vec![]);
        assert!(!egui::Popup::is_any_open(&ctx), "x = {x}");
    }
}

/// 加入一組連動的影像與聲音，回傳 (影像, 聲音)。
fn add_pair(app: &mut App, start: f64) -> (u64, u64) {
    let content = Content::Video { path: "v.mp4".into(), width: 64, height: 36, source_duration: 20.0, has_audio: true };
    let ids = ops::add_separated(&mut app.project, Clip::new("v", content, start, 4.0));
    (ids[0], ids[1])
}

#[test]
fn linked_audio_follows_unless_ctrl_picks_one() {
    let ctx = egui::Context::default();
    let mut app = App::new(ctx.clone());
    app.view.snap = false;
    let (video, audio) = add_pair(&mut app, 0.0);
    let (other, other_audio) = add_pair(&mut app, 6.0);
    app.select_clip(video);
    assert_eq!(app.selected_pair(), Some((video, audio)));
    // Ctrl 點連動組中的一段：只留它。
    app.toggle_clip(video);
    assert_eq!(app.selected.items(), [video]);
    app.delete_selected(false);
    assert!(app.project.clip(video).is_none() && app.project.clip(audio).is_some());
    // 沒有選取時 Ctrl 點擊也是單獨選取；再加選另一組時各組一起選。
    app.selected.clear();
    app.toggle_clip(other);
    assert_eq!(app.selected.items(), [other]);
    app.toggle_clip(audio);
    assert_eq!(app.selected.len(), 3);
    assert!(app.selected.contains(&other_audio));
    app.toggle_clip(other);
    assert_eq!(app.selected.items(), [audio]);
}

#[test]
fn split_and_duplicate_keep_pairs() {
    let mut app = App::new(egui::Context::default());
    let (video, _) = add_pair(&mut app, 0.0);
    app.select_clip(video);
    app.split_selected_at(2.0);
    assert!(app.selected_pair().is_some());
    app.duplicate_selected();
    assert!(app.selected_pair().is_some());
    assert_eq!(app.project.clips().count(), 6);
}

fn secondary(ctx: &egui::Context, app: &mut App, pos: Pos2) {
    let event = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Default::default(),
    };
    frame(ctx, app, vec![Event::PointerMoved(pos)]);
    frame(ctx, app, vec![event(true)]);
    frame(ctx, app, vec![event(false)]);
    frame(ctx, app, vec![]);
}

#[test]
fn right_click_on_a_clip_selects_it_and_opens_a_menu() {
    let (ctx, mut app, id, y) = setup();
    let other = add_solid(&mut app, 6.0);
    app.selected.clear();
    frame(&ctx, &mut app, vec![]);
    secondary(&ctx, &mut app, pos2(x_at(1.5), y));
    assert!(egui::Popup::is_any_open(&ctx));
    assert_eq!(app.selected.items(), [id]);
    assert!((app.view.menu_time - 1.5).abs() < 0.05, "{}", app.view.menu_time);
    assert!(app.view.drag.is_none());
    // 已多選時保留整組。
    app.selected.replace(vec![id, other]);
    secondary(&ctx, &mut app, pos2(x_at(7.0), y));
    assert_eq!(app.selected.len(), 2);
}

#[test]
fn trimming_a_pair_trims_both() {
    let ctx = egui::Context::default();
    let mut app = App::new(ctx.clone());
    app.view.snap = false;
    let (video, audio) = add_pair(&mut app, 0.0);
    frame(&ctx, &mut app, vec![]);
    let y = (30..400)
        .step_by(4)
        .map(|y| y as f32)
        .find(|&y| {
            app.selected.clear();
            click(&ctx, &mut app, pos2(x_at(2.0), y));
            app.selected.primary() == Some(video)
        })
        .expect("點擊影像應能選取整組")
        + 24.0;
    assert!(app.selected.contains(&audio));
    drag(&ctx, &mut app, pos2(x_at(4.0) - 3.0, y), pos2(x_at(2.0), y));
    let length = |app: &App, id| app.project.clip(id).unwrap().duration;
    assert!((length(&app, video) - 2.0).abs() < 0.1);
    assert_eq!(length(&app, video), length(&app, audio));
}

#[test]
fn showing_multi_and_pair_panels_changes_nothing() {
    use owncut_core::transition::{ClipTransition, TransitionKind};
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    theme::apply(&ctx);
    let mut app = App::new(ctx.clone());
    let (a, a_sound) = add_pair(&mut app, 0.0);
    let (b, b_sound) = add_pair(&mut app, 4.0);
    // 兩段的設定不同，單純顯示面板不能互相覆蓋。
    app.project.clip_mut(b).unwrap().transition = Some(ClipTransition::new(TransitionKind::Circle));
    app.project.clip_mut(a).unwrap().animations.enter_duration = 2.0;
    app.project.clip_mut(a).unwrap().transform.scale.value = 2.0;
    app.project.clip_mut(a_sound).unwrap().fade_in = 1.0;
    let before = app.project.clone();
    for selected in [vec![a_sound, a], vec![a_sound, a, b_sound, b], vec![b_sound, b, a_sound, a]] {
        app.selected.replace(selected);
        for _ in 0..3 {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120.0, 2400.0))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.layout(ui));
            output.textures_delta.clear();
        }
        assert_eq!(app.project, before);
    }
}

#[test]
fn clipboard_shortcuts_copy_cut_and_paste_at_the_playhead() {
    let ctx = egui::Context::default();
    let mut app = App::new(ctx.clone());
    let (video, _) = add_pair(&mut app, 0.0);
    app.select_clip(video);
    let send = |app: &mut App, event: Event| {
        let input = RawInput { events: vec![event], ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| app.shortcuts(ui.ctx()));
        output.textures_delta.clear();
    };
    send(&mut app, Event::Copy);
    app.playhead = 8.0;
    send(&mut app, Event::Paste("x".into()));
    assert_eq!(app.project.clips().count(), 4);
    let (pasted, _) = app.selected_pair().expect("貼上後選取新的那一組");
    assert_eq!(app.project.clip(pasted).unwrap().start, 8.0);
    send(&mut app, Event::Cut);
    assert_eq!(app.project.clips().count(), 2);
    app.playhead = 20.0;
    send(&mut app, Event::Paste("x".into()));
    assert_eq!(app.project.clips().count(), 4);
    // 鎖定的片段不能剪下。
    app.project.tracks.iter_mut().for_each(|t| t.locked = true);
    send(&mut app, Event::Cut);
    assert_eq!(app.project.clips().count(), 4);
}

#[test]
fn audio_track_header_slider_sets_the_track_volume() {
    let ctx = egui::Context::default();
    let mut app = App::new(ctx.clone());
    frame(&ctx, &mut app, vec![]);
    let audio = |app: &App| app.project.tracks.iter().find(|t| t.kind == TrackKind::Audio).unwrap().volume;
    // 滑桿在音訊軌標頭下排；由下往上找出它的列。
    let (from, to) = (timeline::HEADER_W - 82.0, 78.0);
    let y = (30..400)
        .step_by(4)
        .map(|y| y as f32)
        .find(|&y| {
            drag(&ctx, &mut app, pos2(from, y), pos2(to, y));
            audio(&app) < 0.2
        })
        .expect("拖曳滑桿應降低音量");
    // 右鍵開選單但不改音量。
    let before = audio(&app);
    secondary(&ctx, &mut app, pos2(from, y));
    assert!(egui::Popup::is_any_open(&ctx));
    assert_eq!(audio(&app), before);
    // 按兩下回到原始音量。
    let escape = Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
    frame(&ctx, &mut app, vec![escape]);
    // 隔一段時間，避免與前面的右鍵合計成連點。
    for _ in 0..60 {
        frame(&ctx, &mut app, vec![]);
    }
    click(&ctx, &mut app, pos2(from, y));
    click(&ctx, &mut app, pos2(from, y));
    assert_eq!(audio(&app), 1.0);
    // 影像軌不受影響。
    assert!(app.project.tracks.iter().filter(|t| t.kind == TrackKind::Video).all(|t| t.volume == 1.0));
}

#[test]
fn export_window_keeps_platform_presets_and_follows_the_format() {
    use owncut_core::export::{Format, Platform};
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    theme::apply(&ctx);
    let mut app = App::new(ctx.clone());
    add_solid(&mut app, 0.0);
    app.panels.export_open = true;
    app.panels.export.path = Some("out.mp4".into());
    let show = |app: &mut App| {
        for _ in 0..3 {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120.0, 720.0))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| panels::export_window(app, ui.ctx()));
            output.textures_delta.clear();
        }
    };
    for platform in Platform::ALL {
        let project = app.project.clone();
        app.panels.export.apply(platform, &project);
        show(&mut app);
        // 單純顯示視窗不會把預設改掉。
        assert!(app.panels.export.platform == Some(platform), "{platform:?}");
        let s = app.panels.export.settings(&app.project);
        assert!(s.bitrates(app.project.duration()).is_ok(), "{platform:?}");
        assert_eq!(s.format(), platform.format());
    }
    for format in Format::ALL {
        app.panels.export.format = format;
        show(&mut app);
        let s = app.panels.export.settings(&app.project);
        assert_eq!(s.format(), format);
        assert!(s.bitrates(2.0).is_ok(), "{format:?}");
    }
}

#[test]
fn update_and_ffmpeg_notices_render_and_survive_new_projects() {
    use owncut_core::update::Release;
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    theme::apply(&ctx);
    let mut app = App::new(ctx.clone());
    app.environment.release =
        Some(Release { version: "9.9.9".into(), page: "https://example.invalid".into(), asset: None });
    app.environment.ffmpeg_missing = true;
    app.environment.js_missing = true;
    app.panels.tab = panels::Tab::Download;
    for dismissed in [false, true] {
        app.environment.ffmpeg_dismissed = dismissed;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120.0, 720.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            app.layout(ui);
            updates::ffmpeg_window(&mut app, ui.ctx());
        });
        output.textures_delta.clear();
    }
    // 開新專案不能中斷安裝中的工作。
    app.jobs.spawn(&ctx, updates::JOB_FFMPEG, |_| Err(anyhow!("x")));
    app.jobs.spawn(&ctx, JOB_EXPORT, |_| Err(anyhow!("x")));
    app.reset_to(Project::default(), None);
    assert!(app.jobs.is_running(updates::JOB_FFMPEG));
    assert!(!app.jobs.is_running(JOB_EXPORT));
}

#[test]
fn dragging_an_effect_from_the_panel_applies_it() {
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    theme::apply(&ctx);
    let mut app = App::new(ctx.clone());
    app.panels.tab = Tab::Effects;
    let a = add_solid(&mut app, 0.0);
    let b = add_solid(&mut app, 3.0);
    app.selected.replace(vec![a, b]);
    let show = |app: &mut App, events: Vec<Event>| {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.layout(ui));
        output.textures_delta.clear();
    };
    show(&mut app, vec![]);
    show(&mut app, vec![]);
    // 在左側面板由上往下找第一個可拖曳的特效。
    let from = (80..450)
        .step_by(8)
        .map(|y| pos2(150.0, y as f32))
        .find(|&p| {
            show(&mut app, vec![Event::PointerMoved(p)]);
            show(&mut app, vec![button(p, true)]);
            show(&mut app, vec![Event::PointerMoved(p + vec2(30.0, 0.0))]);
            let found = egui::DragAndDrop::has_payload_of_type::<owncut_core::effects::Effect>(&ctx);
            show(&mut app, vec![button(p + vec2(30.0, 0.0), false)]);
            show(&mut app, vec![]);
            found
        })
        .expect("特效應可拖曳");
    // 掃描時間軸找到片段並放開。
    let applied = (500..880).step_by(10).any(|y| {
        let to = pos2(x_at(1.0), y as f32);
        show(&mut app, vec![Event::PointerMoved(from)]);
        show(&mut app, vec![button(from, true)]);
        show(&mut app, vec![Event::PointerMoved(from + vec2(30.0, 0.0))]);
        show(&mut app, vec![Event::PointerMoved(to)]);
        show(&mut app, vec![button(to, false)]);
        show(&mut app, vec![]);
        !app.project.clip(a).unwrap().effects.is_empty()
    });
    assert!(applied, "放到片段上應套用特效");
    // 目標在多選中，整組都套用。
    assert_eq!(app.project.clip(b).unwrap().effects.len(), 1);
}

#[test]
fn effects_skip_audio_and_do_not_duplicate() {
    use owncut_core::effects::{Effect, EffectKind};
    let mut app = App::new(egui::Context::default());
    let picture = add_solid(&mut app, 0.0);
    let content = Content::Audio { path: "a.wav".into(), source_duration: 9.0 };
    let sound = app.project.add_clip(Clip::new("a", content, 0.0, 4.0));
    app.selected.replace(vec![picture, sound]);
    app.apply_effect(Effect::new(EffectKind::Blur), None);
    app.apply_effect(Effect::new(EffectKind::Blur), None);
    assert_eq!(app.project.clip(picture).unwrap().effects.len(), 1);
    assert!(app.project.clip(sound).unwrap().effects.is_empty());
}

#[test]
fn duplicating_a_group_keeps_its_layout() {
    let mut app = App::new(egui::Context::default());
    let a = add_solid(&mut app, 0.0);
    let b = add_solid(&mut app, 3.0);
    app.selected.replace(vec![a, b]);
    app.duplicate_selected();
    let starts: Vec<f64> = app.selected.items().iter().map(|&id| app.project.clip(id).unwrap().start).collect();
    assert_eq!(starts, [5.0, 8.0]);
}

#[test]
fn preview_only_moves_clips_in_move_mode() {
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    theme::apply(&ctx);
    let mut app = App::new(ctx.clone());
    let id = add_solid(&mut app, 0.0);
    app.selected.set(id);
    let show = |app: &mut App, events: Vec<Event>| {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| transport::show(app, ui));
        output.textures_delta.clear();
    };
    let drag = |app: &mut App| {
        let from = pos2(300.0, 150.0);
        show(app, vec![Event::PointerMoved(from)]);
        show(app, vec![button(from, true)]);
        for i in 1..=5 {
            show(app, vec![Event::PointerMoved(from + vec2(20.0 * i as f32, 0.0))]);
        }
        show(app, vec![button(from + vec2(100.0, 0.0), false)]);
        show(app, vec![]);
    };
    show(&mut app, vec![]);
    let before = app.project.clone();
    drag(&mut app);
    assert_eq!(app.project, before, "預設不可移動");
    app.move_mode = true;
    drag(&mut app);
    let x = app.project.clip(id).unwrap().transform.x.value;
    assert!(x > 0.1 && x < 0.3, "x = {x}");
}

#[test]
fn reapplying_an_effect_updates_its_parameters() {
    use owncut_core::effects::EffectKind;
    let mut app = App::new(egui::Context::default());
    let id = add_solid(&mut app, 0.0);
    app.selected.set(id);
    let mut draft = app.panels.library.draft(EffectKind::Blur).clone();
    app.apply_effect(draft.clone(), None);
    draft.amount.value = 0.9;
    app.apply_effect(draft.clone(), None);
    assert_eq!(app.project.clip(id).unwrap().effects, [draft.clone()]);
    // 有關鍵影格時保留動畫。
    app.project.clip_mut(id).unwrap().effects[0].amount.set_key(0.0, 0.2, Default::default());
    app.apply_effect(draft, None);
    assert!(app.project.clip(id).unwrap().effects[0].amount.is_animated());
}

#[test]
fn transitions_need_a_junction() {
    use owncut_core::transition::{ClipTransition, TransitionKind};
    let mut app = App::new(egui::Context::default());
    let first = add_solid(&mut app, 0.0);
    let second = add_solid(&mut app, 2.0);
    let apart = add_solid(&mut app, 9.0);
    let wipe = ClipTransition::new(TransitionKind::WipeLeft);
    app.apply_transition(wipe, Some(first));
    app.apply_transition(wipe, Some(apart));
    assert!(app.project.clips().all(|c| c.transition.is_none()));
    app.apply_transition_everywhere(wipe);
    assert_eq!(app.project.clip(second).unwrap().transition, Some(wipe));
    assert_eq!(app.project.clips().filter(|c| c.transition.is_some()).count(), 1);
}

#[test]
fn applying_a_transition_shows_it_and_its_settings_can_be_tried() {
    use owncut_core::transition::{ClipTransition, TransitionKind};
    let (ctx, mut app, _, _) = setup();
    let second = add_solid(&mut app, 4.0);
    let mut circle = ClipTransition::new(TransitionKind::Circle);
    circle.align = 1.0;
    app.apply_transition(circle, Some(second));
    // 播放點移到轉場中段，右側面板顯示這一段的參數。
    assert!((app.playhead - 4.4).abs() < 1e-6, "{}", app.playhead);
    assert_eq!(app.selected.primary(), Some(second));
    for kind in TransitionKind::ALL {
        app.project.clip_mut(second).unwrap().transition.as_mut().unwrap().set_kind(kind);
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.project.clip(second).unwrap().transition.map(|t| (t.kind, t.align)), Some((kind, 1.0)));
    }
    app.play_range(3.5, 5.3);
    assert_eq!(app.stop_at, Some(5.3));
    app.seek(1.0);
    assert_eq!(app.stop_at, None);
}

#[test]
fn dragging_the_transition_bar_retimes_it() {
    use owncut_core::transition::{ClipTransition, TransitionKind};
    let (ctx, mut app, first, y) = setup();
    let second = add_solid(&mut app, 4.0);
    let mut dissolve = ClipTransition::new(TransitionKind::Dissolve);
    dissolve.duration = 1.0;
    app.apply_transition(dissolve, Some(second));
    app.selected.clear();
    frame(&ctx, &mut app, vec![]);
    let span = |app: &App| {
        let (t, c) = app.project.find(second).unwrap();
        app.project.tracks[t].transition_span(&app.project.tracks[t].clips[c]).unwrap()
    };
    let starts = |app: &App| (app.project.clip(first).unwrap().start, app.project.clip(second).unwrap().start);
    let before = starts(&app);
    // 轉場長條在片段下緣。
    let bar = y + 26.0;
    let close = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 0.1 && (a.1 - b.1).abs() < 0.1;

    // 拖右端：只改終點。
    drag(&ctx, &mut app, pos2(x_at(4.5), bar), pos2(x_at(4.9), bar));
    assert!(close(span(&app), (3.5, 4.9)), "{:?}", span(&app));
    // 拖左端：只改起點。
    drag(&ctx, &mut app, pos2(x_at(3.5), bar), pos2(x_at(3.2), bar));
    assert!(close(span(&app), (3.2, 4.9)), "{:?}", span(&app));
    // 拖中間：整段移動。
    drag(&ctx, &mut app, pos2(x_at(4.4), bar), pos2(x_at(4.2), bar));
    assert!(close(span(&app), (3.0, 4.7)), "{:?}", span(&app));
    assert_eq!(app.selected.primary(), Some(second));
    // 片段本身不受影響。
    assert_eq!(starts(&app), before);
}

#[test]
fn dropping_a_transition_near_a_cut_applies_it_to_the_later_clip() {
    use owncut_core::transition::{ClipTransition, TransitionKind};
    let (ctx, mut app, first, y) = setup();
    let second = add_solid(&mut app, 4.0);
    frame(&ctx, &mut app, vec![]);
    // 放在前一段的右半部，應套到後一段開頭。
    let from = pos2(x_at(12.0), y);
    let to = pos2(x_at(3.5), y);
    frame(&ctx, &mut app, vec![Event::PointerMoved(from)]);
    frame(&ctx, &mut app, vec![button(from, true)]);
    egui::DragAndDrop::set_payload(&ctx, ClipTransition::new(TransitionKind::Circle));
    frame(&ctx, &mut app, vec![Event::PointerMoved(to)]);
    frame(&ctx, &mut app, vec![button(to, false)]);
    frame(&ctx, &mut app, vec![]);
    assert!(app.project.clip(first).unwrap().transition.is_none());
    assert_eq!(app.project.clip(second).unwrap().transition.map(|t| t.kind), Some(TransitionKind::Circle));
}
