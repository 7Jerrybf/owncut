//! 播放：以音訊裝置實際消耗的取樣數作為時鐘；沒有裝置時改用系統時間。

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use owncut_core::Project;
use owncut_core::audio::{self, AudioCache};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Shared {
    /// 立體聲交錯取樣。
    queue: Mutex<VecDeque<f32>>,
    played: AtomicU64,
    stop: AtomicBool,
    project: Mutex<Arc<Project>>,
}

enum Clock {
    Audio { _stream: cpal::Stream, rate: u32 },
    System(Instant),
}

pub struct Player {
    shared: Arc<Shared>,
    clock: Clock,
    start: f64,
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    shared: Arc<Shared>,
) -> Option<cpal::Stream> {
    let channels = config.channels as usize;
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                let mut queue = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
                let mut consumed = 0;
                for frame in data.chunks_mut(channels) {
                    let (l, r) = if queue.len() >= 2 {
                        consumed += 1;
                        (queue.pop_front().unwrap_or(0.0), queue.pop_front().unwrap_or(0.0))
                    } else {
                        (0.0, 0.0)
                    };
                    for (i, out) in frame.iter_mut().enumerate() {
                        let v = match (channels, i) {
                            (1, _) => (l + r) * 0.5,
                            (_, 0) => l,
                            (_, 1) => r,
                            _ => 0.0,
                        };
                        *out = T::from_sample(v);
                    }
                }
                shared.played.fetch_add(consumed, Ordering::Relaxed);
            },
            |e| eprintln!("音訊裝置：{e}"),
            None,
        )
        .ok()
}

fn open_stream(shared: &Arc<Shared>) -> Option<(cpal::Stream, u32)> {
    let device = cpal::default_host().default_output_device()?;
    let supported = device.default_output_config().ok()?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let rate = config.sample_rate;
    let s = shared.clone();
    let stream = match format {
        cpal::SampleFormat::F32 => build::<f32>(&device, config, s),
        cpal::SampleFormat::I16 => build::<i16>(&device, config, s),
        cpal::SampleFormat::I32 => build::<i32>(&device, config, s),
        cpal::SampleFormat::U16 => build::<u16>(&device, config, s),
        _ => None,
    }?;
    stream.play().ok()?;
    Some((stream, rate))
}

impl Player {
    pub fn new(project: Arc<Project>, cache: AudioCache, start: f64) -> Self {
        let shared = Arc::new(Shared { project: Mutex::new(project), ..Default::default() });
        let clock = match open_stream(&shared) {
            Some((stream, rate)) => {
                let feeder = shared.clone();
                std::thread::spawn(move || {
                    const BLOCK: usize = 1024;
                    let mut mixed = 0u64;
                    let mut block = vec![0f32; BLOCK * 2];
                    while !feeder.stop.load(Ordering::Relaxed) {
                        // 預先混好約 0.15 秒。
                        if feeder.queue.lock().unwrap_or_else(|e| e.into_inner()).len() > rate as usize * 3 / 10 {
                            std::thread::sleep(Duration::from_millis(5));
                            continue;
                        }
                        let project = feeder.project.lock().unwrap_or_else(|e| e.into_inner()).clone();
                        let t = start + mixed as f64 / rate as f64;
                        let _ = audio::mix(&project, &cache, t, rate, &mut block, false);
                        feeder.queue.lock().unwrap_or_else(|e| e.into_inner()).extend(&block);
                        mixed += BLOCK as u64;
                    }
                });
                Clock::Audio { _stream: stream, rate }
            }
            None => Clock::System(Instant::now()),
        };
        Self { shared, clock, start }
    }

    pub fn set_project(&self, project: Arc<Project>) {
        *self.shared.project.lock().unwrap_or_else(|e| e.into_inner()) = project;
    }

    pub fn position(&self) -> f64 {
        self.start
            + match &self.clock {
                Clock::Audio { rate, .. } => self.shared.played.load(Ordering::Relaxed) as f64 / *rate as f64,
                Clock::System(since) => since.elapsed().as_secs_f64(),
            }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}
