//! 預覽畫面：合成在背景執行緒進行，只處理最新的請求。

use eframe::egui;
use owncut_core::Project;
use owncut_core::compositor::Renderer;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

/// 合成結果：畫面、錯誤、各片段尺寸。
type Output = (egui::ColorImage, Vec<String>, HashMap<u64, (f64, f64)>);

struct Request {
    project: Arc<Project>,
    time: f64,
    width: u32,
    height: u32,
}

pub struct Preview {
    requests: Sender<Request>,
    frames: Receiver<Output>,
    last: Option<(Arc<Project>, i64, u32, u32)>,
    pub texture: Option<egui::TextureHandle>,
    pub errors: Vec<String>,
    /// 畫面上各片段在縮放 1.0 時佔畫布的比例。
    pub bounds: HashMap<u64, (f64, f64)>,
}

impl Preview {
    pub fn new(ctx: egui::Context) -> Self {
        let (req_tx, req_rx) = channel::<Request>();
        let (frame_tx, frame_rx) = channel();
        std::thread::spawn(move || {
            let mut renderer = Renderer::new();
            renderer.stable_decode = true;
            while let Ok(mut req) = req_rx.recv() {
                while let Ok(newer) = req_rx.try_recv() {
                    req = newer;
                }
                let frame = renderer.render(&req.project, req.time, req.width, req.height);
                let image = egui::ColorImage::from_rgba_premultiplied(
                    [frame.width as usize, frame.height as usize],
                    &frame.data,
                );
                if frame_tx.send((image, renderer.errors.clone(), renderer.bounds.clone())).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self { requests: req_tx, frames: frame_rx, last: None, texture: None, errors: Vec::new(), bounds: HashMap::new() }
    }

    /// 內容、時間或尺寸改變時才送出新請求。
    pub fn update(&mut self, ctx: &egui::Context, project: &Arc<Project>, time: f64, short_side: u32) {
        let (width, height) = owncut_core::export::size_for(project, short_side);
        let frame_index = (time * project.fps + 1e-3).floor() as i64;
        let changed = self.last.as_ref().is_none_or(|(p, f, w, h)| {
            !Arc::ptr_eq(p, project) || (*f, *w, *h) != (frame_index, width, height)
        });
        if changed {
            let time = frame_index as f64 / project.fps;
            let _ = self.requests.send(Request { project: project.clone(), time, width, height });
            self.last = Some((project.clone(), frame_index, width, height));
        }
        if let Some((image, errors, bounds)) = self.frames.try_iter().last() {
            self.errors = errors;
            self.bounds = bounds;
            match &mut self.texture {
                Some(t) => t.set(image, egui::TextureOptions::LINEAR),
                None => self.texture = Some(ctx.load_texture("preview", image, egui::TextureOptions::LINEAR)),
            }
        }
    }
}
