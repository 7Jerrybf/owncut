//! 縮圖與波形快取。解碼在背景執行緒，介面只讀已完成的結果。

use eframe::egui::{self, ColorImage, TextureHandle, TextureId, TextureOptions};
use owncut_core::audio::{self, AudioCache};
use owncut_core::ffmpeg;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

pub const PEAKS_PER_SECOND: u32 = 100;
const WORKERS: usize = 3;
const QUEUE_LIMIT: usize = 240;
const TEXTURE_LIMIT: usize = 600;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: PathBuf,
    millis: i64,
    width: u32,
    height: u32,
}

enum Slot {
    Pending,
    Ready { texture: TextureHandle, used: u64 },
    Failed,
}

#[derive(Default)]
struct Queue {
    /// 後進先出：最近要求的（目前看得到的）優先處理。
    pending: Mutex<Vec<Key>>,
    wake: Condvar,
    stop: AtomicBool,
}

type Peaks = Arc<Vec<f32>>;
type WaveKey = (PathBuf, u32);

pub struct Thumbs {
    ctx: egui::Context,
    queue: Arc<Queue>,
    results: Receiver<(Key, Option<ColorImage>)>,
    slots: HashMap<Key, Slot>,
    waves: HashMap<WaveKey, Option<Peaks>>,
    wave_tx: Sender<(WaveKey, Peaks)>,
    wave_rx: Receiver<(WaveKey, Peaks)>,
    audio: AudioCache,
    frame: u64,
}

fn worker(queue: Arc<Queue>, results: Sender<(Key, Option<ColorImage>)>, ctx: egui::Context) {
    loop {
        let key = {
            let mut pending = queue.pending.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if queue.stop.load(Ordering::Relaxed) {
                    return;
                }
                match pending.pop() {
                    Some(k) => break k,
                    None => pending = queue.wake.wait(pending).unwrap_or_else(|e| e.into_inner()),
                }
            }
        };
        let image = ffmpeg::thumbnail(&key.path, key.millis as f64 / 1000.0, key.width, key.height)
            .ok()
            .map(|f| ColorImage::from_rgba_unmultiplied([f.width as usize, f.height as usize], &f.data));
        if results.send((key, image)).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

impl Thumbs {
    pub fn new(ctx: egui::Context, audio: AudioCache) -> Self {
        let queue = Arc::new(Queue::default());
        let (tx, results) = channel();
        for _ in 0..WORKERS {
            let (q, tx, ctx) = (queue.clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || worker(q, tx, ctx));
        }
        let (wave_tx, wave_rx) = channel();
        Self { ctx, queue, results, slots: HashMap::new(), waves: HashMap::new(), wave_tx, wave_rx, audio, frame: 0 }
    }

    /// 每個畫面開始時收取結果並淘汰太久沒用的材質。
    pub fn update(&mut self) {
        self.frame += 1;
        for (key, image) in self.results.try_iter() {
            let slot = match image {
                Some(image) => Slot::Ready {
                    texture: self.ctx.load_texture("thumb", image, TextureOptions::LINEAR),
                    used: self.frame,
                },
                None => Slot::Failed,
            };
            self.slots.insert(key, slot);
        }
        for (key, peaks) in self.wave_rx.try_iter() {
            self.waves.insert(key, Some(peaks));
        }
        if self.slots.len() > TEXTURE_LIMIT {
            let frame = self.frame;
            self.slots.retain(|_, s| match s {
                Slot::Ready { used, .. } => frame - *used < 2,
                Slot::Pending => true,
                Slot::Failed => false,
            });
        }
    }

    /// 取得縮圖。尚未完成時回傳同一素材中時間最接近的一張。
    pub fn get(&mut self, path: &Path, time: f64, width: u32, height: u32) -> Option<TextureId> {
        let key = Key { path: path.to_path_buf(), millis: (time.max(0.0) * 1000.0).round() as i64, width, height };
        match self.slots.get_mut(&key) {
            Some(Slot::Ready { texture, used }) => {
                *used = self.frame;
                return Some(texture.id());
            }
            Some(Slot::Failed) => return None,
            Some(Slot::Pending) => {}
            None => self.request(key.clone()),
        }
        let frame = self.frame;
        self.slots
            .iter_mut()
            .filter(|(k, _)| k.path == key.path && (k.width, k.height) == (width, height))
            .filter_map(|(k, s)| match s {
                Slot::Ready { texture, used } => Some(((k.millis - key.millis).abs(), texture.id(), used)),
                _ => None,
            })
            .min_by_key(|(d, ..)| *d)
            .map(|(_, id, used)| {
                *used = frame;
                id
            })
    }

    fn request(&mut self, key: Key) {
        let mut pending = self.queue.pending.lock().unwrap_or_else(|e| e.into_inner());
        if pending.len() >= QUEUE_LIMIT {
            // 丟掉最舊的要求，之後需要時會重新提出。
            let old = pending.remove(0);
            self.slots.remove(&old);
        }
        pending.push(key.clone());
        self.slots.insert(key, Slot::Pending);
        self.queue.wake.notify_one();
    }

    /// 波形峰值（已套用變速）。第一次呼叫時在背景計算。
    pub fn waveform(&mut self, path: &Path, speed: f64) -> Option<Peaks> {
        let key = (path.to_path_buf(), (speed * 1000.0).round() as u32);
        if let Some(w) = self.waves.get(&key) {
            return w.clone();
        }
        self.waves.insert(key.clone(), None);
        let (cache, tx, ctx) = (self.audio.clone(), self.wave_tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            // 解碼失敗時給空波形，避免重複嘗試。
            let peaks = cache.get(&key.0, speed).map(|s| audio::peaks(&s, PEAKS_PER_SECOND)).unwrap_or_default();
            let _ = tx.send((key, Arc::new(peaks)));
            ctx.request_repaint();
        });
        None
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        self.queue.stop.store(true, Ordering::Relaxed);
        // 持鎖通知，避免工作執行緒剛檢查完旗標就睡著。
        let _guard = self.queue.pending.lock().unwrap_or_else(|e| e.into_inner());
        self.queue.wake.notify_all();
    }
}
