//! 啟動時的環境檢查：缺少依賴時協助下載、有新版本時協助更新。

use super::icons::{self, Icon};
use super::theme;
use super::App;
use eframe::egui::{self, Align2, vec2};
use owncut_core::setup;
use owncut_core::update::{self, Prepared, Release};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

pub const JOB_FFMPEG: &str = "安裝 FFmpeg";
pub const JOB_DENO: &str = "安裝 Deno";
pub const JOB_UPDATE: &str = "下載更新";

#[derive(Default)]
pub struct Environment {
    pub ffmpeg_missing: bool,
    /// 使用者關掉提示視窗後只在狀態列提醒。
    pub ffmpeg_dismissed: bool,
    /// 沒有 Deno 也沒有 Node.js，無法下載 YouTube。
    pub js_missing: bool,
    pub release: Option<Release>,
    checking: Option<Receiver<Release>>,
    /// 下載完成、等待重新啟動套用的更新。
    ready: Arc<Mutex<Option<Prepared>>>,
    /// 下載完成後要立刻詢問是否套用。
    apply_now: bool,
}

impl App {
    /// 啟動時呼叫一次。查詢更新在背景進行，失敗（例如沒有網路）時安靜略過。
    pub(super) fn check_environment(&mut self, ctx: &egui::Context) {
        update::cleanup();
        self.environment.ffmpeg_missing = !setup::ffmpeg_available();
        self.environment.js_missing = !setup::js_runtime_available();
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            if let Ok(Some(release)) = update::check() {
                let _ = tx.send(release);
                ctx.request_repaint();
            }
        });
        self.environment.checking = Some(rx);
    }

    fn start_install_ffmpeg(&mut self, ctx: &egui::Context) {
        self.jobs.spawn(ctx, JOB_FFMPEG, |task| {
            setup::install_ffmpeg(task)?;
            Ok(Box::new(|_: &mut owncut_core::Project| Ok("FFmpeg 安裝完成，可以匯入素材了".into())))
        });
    }

    fn start_install_deno(&mut self, ctx: &egui::Context) {
        self.jobs.spawn(ctx, JOB_DENO, |task| {
            setup::install_deno(task)?;
            Ok(Box::new(|_: &mut owncut_core::Project| Ok("Deno 安裝完成，可以下載 YouTube 了".into())))
        });
    }

    fn start_update(&mut self, ctx: &egui::Context, release: Release) {
        let ready = self.environment.ready.clone();
        self.environment.apply_now = true;
        self.jobs.spawn(ctx, JOB_UPDATE, move |task| {
            let prepared = update::prepare(&release, task)?;
            *ready.lock().unwrap_or_else(|e| e.into_inner()) = Some(prepared);
            Ok(Box::new(|_: &mut owncut_core::Project| Ok("更新下載完成".into())))
        });
    }

    /// 接收背景結果；更新下載完成時確認專案已儲存，然後重新啟動。
    pub(super) fn apply_update(&mut self, ctx: &egui::Context) {
        if let Some(release) = self.environment.checking.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.environment.release = Some(release);
        }
        // 安裝工作結束後重新偵測。
        if self.environment.ffmpeg_missing && self.message.as_ref().is_some_and(|m| m.0.starts_with("FFmpeg 安裝完成")) {
            self.environment.ffmpeg_missing = !setup::ffmpeg_available();
        }
        if self.environment.js_missing && self.message.as_ref().is_some_and(|m| m.0.starts_with("Deno 安裝完成")) {
            self.environment.js_missing = !setup::js_runtime_available();
        }
        if !self.environment.apply_now || self.environment.ready.lock().is_ok_and(|r| r.is_none()) {
            return;
        }
        self.environment.apply_now = false;
        self.restart_to_update(ctx);
    }

    fn restart_to_update(&mut self, ctx: &egui::Context) {
        if self.jobs.is_running(super::JOB_EXPORT) {
            return self.error("正在匯出影片，完成後再按「重新啟動以更新」");
        }
        if !self.confirm_discard() {
            return;
        }
        let ready = self.environment.ready.clone();
        let guard = ready.lock().unwrap_or_else(|e| e.into_inner());
        let Some(prepared) = guard.as_ref() else { return };
        match prepared.launch() {
            Ok(()) => {
                self.allow_close = true;
                self.jobs.cancel_all();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(e) => self.error(format!("更新失敗：{e:#}")),
        }
    }
}

/// 缺少 FFmpeg 時的提示視窗。
pub fn ffmpeg_window(app: &mut App, ctx: &egui::Context) {
    let environment = &app.environment;
    if !environment.ffmpeg_missing || environment.ffmpeg_dismissed || app.jobs.is_running(JOB_FFMPEG) {
        return;
    }
    let (mut install, mut later) = (false, false);
    egui::Window::new("需要 FFmpeg")
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.label("OwnCut 用 FFmpeg 讀取與匯出影片，這台電腦還沒有安裝。");
            ui.label(format!(
                "按下按鈕會下載約 {} MB（FFmpeg，GPL 授權，來源 gyan.dev），存放在 OwnCut 的資料夾，只需要一次。",
                setup::FFMPEG_DOWNLOAD_MB
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                install = ui.add(theme::primary(icons::labeled(Icon::Download, "下載並安裝"))).clicked();
                later = ui.button("稍後").clicked();
            });
        });
    if install {
        app.start_install_ffmpeg(ctx);
    }
    app.environment.ffmpeg_dismissed |= later;
}

/// 下載面板裡的提醒：缺少 YouTube 需要的執行環境。
pub fn js_runtime_notice(app: &mut App, ui: &mut egui::Ui) {
    if !app.environment.js_missing {
        return;
    }
    ui.horizontal(|ui| {
        icons::show(ui, Icon::Alert, 17.0, theme::WARNING);
        ui.label("下載 YouTube 需要 Deno");
    });
    let label = format!("下載並安裝 Deno（約 {} MB）", setup::DENO_DOWNLOAD_MB);
    if ui.add_enabled(!app.jobs.is_running(JOB_DENO), egui::Button::new(label)).clicked() {
        app.start_install_deno(ui.ctx());
    }
}

/// 狀態列上方的提醒。
pub fn notices(app: &mut App, ui: &mut egui::Ui) {
    let environment = &app.environment;
    if environment.ffmpeg_missing && environment.ffmpeg_dismissed && !app.jobs.is_running(JOB_FFMPEG) {
        ui.horizontal(|ui| {
            icons::show(ui, Icon::Alert, 17.0, theme::WARNING);
            ui.label("尚未安裝 FFmpeg，無法匯入與匯出影片");
            if ui.button("下載並安裝").clicked() {
                app.start_install_ffmpeg(ui.ctx());
            }
        });
    }
    let Some(release) = app.environment.release.clone() else { return };
    let downloading = app.jobs.is_running(JOB_UPDATE);
    let ready = app.environment.ready.lock().is_ok_and(|r| r.is_some());
    ui.horizontal(|ui| {
        icons::show(ui, Icon::Download, 17.0, theme::ACCENT);
        ui.label(format!("有新版本 {}（目前 {}）", release.version, update::CURRENT_VERSION));
        if ready {
            if ui.button("重新啟動以更新").clicked() {
                app.restart_to_update(ui.ctx());
            }
        } else if release.asset.is_some() && ui.add_enabled(!downloading, egui::Button::new("立即更新")).clicked() {
            app.start_update(ui.ctx(), release.clone());
        }
        ui.hyperlink_to("更新內容", &release.page);
        if ui.button("稍後").clicked() {
            app.environment.release = None;
        }
    });
}
