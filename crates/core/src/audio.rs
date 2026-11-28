//! 多軌混音。素材解碼後快取為 48 kHz 立體聲，預覽與匯出共用。

use crate::ffmpeg;
use crate::project::{Clip, Project};
use anyhow::{Result, anyhow};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

pub const SAMPLE_RATE: u32 = 48_000;

type Key = (PathBuf, u32);

#[derive(Clone)]
enum Entry {
    Loading,
    Ready(Arc<Vec<i16>>),
    Failed(String),
}

#[derive(Default)]
struct Shared {
    map: Mutex<HashMap<Key, Entry>>,
    changed: Condvar,
}

#[derive(Clone, Default)]
pub struct AudioCache {
    shared: Arc<Shared>,
}

fn key(path: &Path, speed: f64) -> Key {
    (path.to_path_buf(), (speed * 1000.0).round() as u32)
}

impl AudioCache {
    fn start_loading(&self, k: Key) {
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let entry = match ffmpeg::decode_audio(&k.0, SAMPLE_RATE, k.1 as f64 / 1000.0) {
                Ok(samples) => Entry::Ready(Arc::new(samples)),
                Err(e) => Entry::Failed(e.to_string()),
            };
            shared.map.lock().unwrap().insert(k, entry);
            shared.changed.notify_all();
        });
    }

    /// 不阻塞：尚未解碼完成時回傳 None，並在背景開始解碼。
    pub fn try_get(&self, path: &Path, speed: f64) -> Option<Arc<Vec<i16>>> {
        let k = key(path, speed);
        let mut map = self.shared.map.lock().unwrap();
        match map.get(&k) {
            Some(Entry::Ready(a)) => Some(a.clone()),
            Some(_) => None,
            None => {
                map.insert(k.clone(), Entry::Loading);
                drop(map);
                self.start_loading(k);
                None
            }
        }
    }

    pub fn get(&self, path: &Path, speed: f64) -> Result<Arc<Vec<i16>>> {
        self.try_get(path, speed);
        let k = key(path, speed);
        let mut map = self.shared.map.lock().unwrap();
        loop {
            match map.get(&k) {
                Some(Entry::Ready(a)) => return Ok(a.clone()),
                Some(Entry::Failed(e)) => return Err(anyhow!("{}：{e}", k.0.display())),
                _ => map = self.shared.changed.wait(map).unwrap(),
            }
        }
    }

    /// 等待專案用到的所有音訊解碼完成。
    pub fn preload(&self, project: &Project, task: &crate::Task) -> Result<()> {
        let sources: Vec<(&Path, f64)> = audible(project)
            .filter_map(|c| c.content.path().map(|p| (p, c.speed)))
            .collect();
        for (p, s) in &sources {
            self.try_get(p, *s);
        }
        for (i, (p, s)) in sources.iter().enumerate() {
            task.check()?;
            task.report(i as f32 / sources.len() as f32, "解碼音訊");
            self.get(p, *s)?;
        }
        Ok(())
    }
}

/// 會發出聲音的片段（排除靜音軌道與片段）。
pub fn audible(project: &Project) -> impl Iterator<Item = &Clip> {
    project
        .tracks
        .iter()
        .filter(|t| !t.muted)
        .flat_map(|t| t.clips.iter())
        .filter(|c| !c.muted && c.content.has_audio())
}

/// 波形：每秒 `per_second` 個峰值（0～1）。
pub fn peaks(samples: &[i16], per_second: u32) -> Vec<f32> {
    let chunk = (SAMPLE_RATE / per_second.max(1)).max(1) as usize * 2;
    samples
        .chunks(chunk)
        .map(|c| c.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0)
        .collect()
}

fn gain(clip: &Clip, local: f64) -> f32 {
    let mut g = clip.volume.at(local).clamp(0.0, 4.0);
    if clip.fade_in > 0.0 {
        g *= (local / clip.fade_in).clamp(0.0, 1.0);
    }
    if clip.fade_out > 0.0 {
        g *= ((clip.duration - local) / clip.fade_out).clamp(0.0, 1.0);
    }
    g as f32
}

/// 把 `[start, start + out.len()/2 / rate)` 混音寫入 `out`（交錯立體聲，覆寫原內容）。
/// `blocking` 為 false 時，尚未解碼完成的素材暫時靜音。
pub fn mix(project: &Project, cache: &AudioCache, start: f64, rate: u32, out: &mut [f32], blocking: bool) -> Result<()> {
    out.fill(0.0);
    let frames = out.len() / 2;
    let end = start + frames as f64 / rate as f64;
    for clip in audible(project) {
        if clip.end() <= start || clip.start >= end {
            continue;
        }
        let Some(path) = clip.content.path() else { continue };
        let samples = if blocking {
            cache.get(path, clip.speed)?
        } else {
            match cache.try_get(path, clip.speed) {
                Some(s) => s,
                None => continue,
            }
        };
        let total = samples.len() / 2;
        let first = (((clip.start - start) * rate as f64).ceil().max(0.0)) as usize;
        let last = ((((clip.end() - start) * rate as f64).ceil()).max(0.0) as usize).min(frames);
        let mut g = 0.0;
        for i in first..last {
            let local = start + i as f64 / rate as f64 - clip.start;
            // 音量每 64 個取樣更新一次即可。
            if i == first || i % 64 == 0 {
                g = gain(clip, local);
            }
            // 快取已套用變速，因此素材起點也要除以速度。
            let pos = (clip.source_in / clip.speed + local).max(0.0) * SAMPLE_RATE as f64;
            let index = pos as usize;
            if index + 1 >= total {
                break;
            }
            let f = (pos - index as f64) as f32;
            for c in 0..2 {
                let a = samples[index * 2 + c] as f32;
                let b = samples[(index + 1) * 2 + c] as f32;
                out[i * 2 + c] += (a + (b - a) * f) / 32768.0 * g;
            }
        }
    }
    for s in out.iter_mut() {
        *s = s.clamp(-1.0, 1.0);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_follow_loudness() {
        let mut samples = vec![0i16; SAMPLE_RATE as usize * 2];
        samples[SAMPLE_RATE as usize..].fill(i16::MIN);
        let p = peaks(&samples, 10);
        assert_eq!(p.len(), 10);
        assert_eq!(p[0], 0.0);
        assert_eq!(p[9], 1.0);
    }
}
