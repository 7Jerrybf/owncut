//! Rhai 腳本：以程式方式剪輯、套用 AI 功能與匯出。
//! 腳本具有讀寫檔案與下載的能力，只應執行信任的腳本。

use crate::ai::{matting, separate, subtitles};
use crate::anim::{Easing, LoopAnim, Transition};
use crate::effects::{Effect, EffectKind};
use crate::transition::{self, ClipTransition, Param, TransitionKind};
use crate::export::{self, ExportOptions};
use crate::ops::{self, TitleStyle};
use crate::project::{Clip, Content, Project, TrackKind};
use crate::task::Task;
use crate::{download, srt, tts};
use anyhow::{Context, Result, anyhow, bail};
use rhai::{Array, Dynamic, Engine, EvalAltResult, Map};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

type Out<T> = std::result::Result<T, Box<EvalAltResult>>;

#[derive(Clone)]
struct Host {
    project: Arc<Mutex<Project>>,
    base: PathBuf,
    task: Task,
}

fn err(e: anyhow::Error) -> Box<EvalAltResult> {
    format!("{e:#}").into()
}

fn num(v: &Dynamic) -> Result<f64> {
    let n = v
        .as_float()
        .ok()
        .or_else(|| v.as_int().ok().map(|i| i as f64))
        .or_else(|| v.as_bool().ok().map(|b| if b { 1.0 } else { 0.0 }));
    match n {
        Some(n) if n.is_finite() => Ok(n),
        _ => bail!("需要數值，收到 {}", v.type_name()),
    }
}

fn id_of(v: i64) -> Result<u64> {
    u64::try_from(v).map_err(|_| anyhow!("片段編號不可為負"))
}

pub fn parse_color(s: &str) -> Result<[u8; 4]> {
    let h = s.trim().trim_start_matches('#');
    if !(h.len() == 6 || h.len() == 8) || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("顏色格式應為 #RRGGBB 或 #RRGGBBAA");
    }
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0);
    Ok([byte(0), byte(2), byte(4), if h.len() == 8 { byte(6) } else { 255 }])
}

impl Host {
    fn path(&self, p: &str) -> PathBuf {
        self.base.join(p)
    }

    fn project(&self) -> std::sync::MutexGuard<'_, Project> {
        self.project.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn snapshot(&self) -> Project {
        self.project().clone()
    }

    fn with_clip<T>(&self, id: i64, f: impl FnOnce(&mut Clip) -> Result<T>) -> Result<T> {
        let id = id_of(id)?;
        let mut p = self.project();
        f(p.clip_mut(id).with_context(|| format!("找不到片段 {id}"))?)
    }

    fn add(&self, path: &str, start: f64, track: Option<i64>) -> Result<i64> {
        let clip = ops::clip_from_file(&self.path(path), start)?;
        let mut p = self.project();
        let id = match track {
            Some(t) => p.insert_clip(usize::try_from(t)?, clip)?,
            None => p.add_clip(clip),
        };
        Ok(id as i64)
    }

    fn set(&self, id: i64, prop: &str, value: Dynamic) -> Result<()> {
        // 需要重新排列或檢查軌道的屬性。
        if matches!(prop, "start" | "duration") {
            let v = num(&value)?;
            let clip_id = id_of(id)?;
            let mut p = self.project();
            let (t, _) = p.find(clip_id).context("找不到片段")?;
            if prop == "start" {
                if !p.move_clip(clip_id, t, v) {
                    bail!("目標時段已有其他片段");
                }
            } else {
                let start = p.clip(clip_id).context("找不到片段")?.start;
                p.trim_end(clip_id, start + v);
            }
            return Ok(());
        }
        self.with_clip(id, |c| {
            match prop {
                "x" | "y" | "scale" | "stretch" | "rotation" | "opacity" | "volume" => {
                    let a = c.property_mut(prop).context("沒有這個屬性")?;
                    a.keys.clear();
                    a.value = num(&value)?;
                }
                "speed" => {
                    let old = c.duration;
                    c.set_speed(num(&value)?);
                    // 放慢不可蓋到後方片段，因此長度不超過原本。
                    c.duration = c.duration.min(old);
                }
                "source_in" => {
                    c.source_in = num(&value)?.max(0.0);
                    c.duration = c.duration.min(c.max_duration());
                }
                "fade_in" => c.fade_in = num(&value)?.max(0.0),
                "fade_out" => c.fade_out = num(&value)?.max(0.0),
                "muted" => c.muted = num(&value)? != 0.0,
                "name" => c.name = value.to_string(),
                "text" | "size" | "color" | "outline" | "outline_color" | "background" | "bold" | "shadow" | "font" => {
                    let base = self.base.clone();
                    let Content::Text(t) = &mut c.content else { bail!("只有文字片段可以設定 {prop}") };
                    match prop {
                        "text" => t.text = value.to_string(),
                        "size" => t.size = num(&value)?,
                        "color" => t.color = parse_color(&value.to_string())?,
                        "outline" => t.outline = num(&value)?,
                        "outline_color" => t.outline_color = parse_color(&value.to_string())?,
                        "background" => t.background = Some(parse_color(&value.to_string())?),
                        "bold" => t.bold = num(&value)? != 0.0,
                        "shadow" => t.shadow = num(&value)? != 0.0,
                        _ => t.font = Some(base.join(value.to_string())),
                    }
                }
                _ => bail!("未知屬性：{prop}"),
            }
            Ok(())
        })
    }

    fn keyframe(&self, id: i64, prop: &str, t: f64, v: f64, easing: &str) -> Result<()> {
        let easing = Easing::ALL.into_iter().find(|e| e.key() == easing).with_context(|| format!("未知緩動：{easing}"))?;
        self.with_clip(id, |c| {
            let a = c.property_mut(prop).with_context(|| format!("無法對 {prop} 加關鍵影格（特效需先加入）"))?;
            a.set_key(t.max(0.0), v, easing);
            Ok(())
        })
    }

    fn effect(&self, id: i64, name: &str, amount: Option<f64>) -> Result<()> {
        let kind = EffectKind::from_key(name).with_context(|| format!("未知特效：{name}"))?;
        self.with_clip(id, |c| {
            let mut e = Effect::new(kind);
            if let Some(a) = amount {
                let (lo, hi, _) = kind.range();
                e.amount.value = a.clamp(lo, hi);
            }
            match c.effects.iter_mut().find(|x| x.kind == kind) {
                Some(x) => *x = e,
                None => c.effects.push(e),
            }
            Ok(())
        })
    }

    /// 在片段開頭加上與前一段之間的轉場；名稱 `none` 表示移除。
    fn transition(&self, id: i64, name: &str, seconds: Option<f64>, extra: &Map) -> Result<()> {
        let value = if name == "none" {
            None
        } else {
            let kind = TransitionKind::from_key(name).with_context(|| format!("未知轉場：{name}"))?;
            let seconds = seconds.unwrap_or(transition::DEFAULT_LENGTH);
            let mut value = ClipTransition::new(kind);
            value.duration = seconds.clamp(transition::MIN_LENGTH, transition::MAX_LENGTH);
            transition_params(&mut value, extra)?;
            Some(value)
        };
        let clip_id = id_of(id)?;
        let mut p = self.project();
        let (t, c) = p.find(clip_id).with_context(|| format!("找不到片段 {id}"))?;
        let track = &p.tracks[t];
        if value.is_some() && track.previous_adjacent(&track.clips[c]).is_none() {
            bail!("片段 {id} 前面沒有緊鄰的片段，無法加轉場");
        }
        p.tracks[t].clips[c].transition = value;
        Ok(())
    }

    fn animate(&self, id: i64, name: &str, seconds: f64, slot: u8) -> Result<()> {
        self.with_clip(id, |c| {
            let a = &mut c.animations;
            if slot == 2 {
                a.looping = LoopAnim::from_key(name).with_context(|| format!("未知循環動畫：{name}"))?;
                a.loop_period = seconds.max(0.05);
            } else {
                let t = Transition::from_key(name).with_context(|| format!("未知動畫：{name}"))?;
                if slot == 0 {
                    (a.enter, a.enter_duration) = (t, seconds.max(0.0));
                } else {
                    (a.exit, a.exit_duration) = (t, seconds.max(0.0));
                }
            }
            Ok(())
        })
    }

    /// 取得素材型片段的來源路徑與使用範圍。
    fn media(&self, id: i64) -> Result<(Clip, PathBuf, f64)> {
        let clip = self.project().clip(id_of(id)?).context("找不到片段")?.clone();
        let path = clip.content.path().context("這個片段沒有素材檔案")?.to_path_buf();
        let used = clip.duration * clip.speed;
        Ok((clip, path, used))
    }

    fn auto_subtitle(&self, id: i64, language: &str, model: &str) -> Result<Array> {
        let (clip, path, used) = self.media(id)?;
        if !clip.content.has_audio() {
            bail!("片段沒有聲音");
        }
        let options = subtitles::Options {
            language: language.into(),
            model: subtitles::WhisperModel::from_key(model).context("模型需為 breeze、large、small 或 base")?,
            ..Default::default()
        };
        let segments = subtitles::transcribe(&path, clip.source_in, used, &options, &self.task)?;
        let ids = ops::add_subtitles(&mut self.project(), &segments, clip.start, clip.speed, clip.end());
        Ok(ids.into_iter().map(|i| Dynamic::from_int(i as i64)).collect())
    }

    fn tts(&self, text: &str, options: tts::Options, start: f64) -> Result<i64> {
        let path = tts::synthesize(text, &options, &self.task)?;
        let mut clip = ops::clip_from_file(&path, start)?;
        clip.name = format!("配音｜{}", text.chars().take(12).collect::<String>());
        Ok(self.project().add_clip(clip) as i64)
    }

    fn remove_background(&self, id: i64, model: &str) -> Result<()> {
        let (clip, path, used) = self.media(id)?;
        let kind = matting::MatteModel::from_key(model).context("模型需為 person 或 general")?;
        let matte = matting::remove_background(&path, clip.source_in, used, kind, true, &self.task)?;
        self.with_clip(id, |c| {
            c.matte = Some(matte);
            Ok(())
        })
    }

    fn separate(&self, id: i64) -> Result<Array> {
        let (_, path, _) = self.media(id)?;
        let stems = separate::separate(&path, true, &self.task)?;
        let (v, i) = ops::apply_stems(&mut self.project(), id_of(id)?, &stems)?;
        Ok(vec![Dynamic::from_int(v as i64), Dynamic::from_int(i as i64)])
    }

    fn export(&self, path: &str, options: &[(&str, String)]) -> Result<()> {
        let project = self.snapshot();
        let mut wanted = ExportOptions::default();
        for (key, value) in options {
            wanted.set(key, value)?;
        }
        let settings = wanted.build(&project, self.path(path))?;
        export::export(&project, &settings, &self.task)
    }

    fn download(&self, url: &str, max_height: i64) -> Result<String> {
        let options = download::Options { max_height: u32::try_from(max_height).ok().filter(|&h| h > 0), audio_only: false };
        let file = download::download(url, &download::default_dir(), &options, &self.task)?;
        Ok(file.to_string_lossy().into_owned())
    }

    fn list(&self) -> Array {
        let p = self.project();
        let mut out = Array::new();
        for (ti, track) in p.tracks.iter().enumerate() {
            for c in &track.clips {
                let mut m = Map::new();
                m.insert("id".into(), Dynamic::from_int(c.id as i64));
                m.insert("name".into(), c.name.clone().into());
                m.insert("track".into(), Dynamic::from_int(ti as i64));
                m.insert("start".into(), Dynamic::from_float(c.start));
                m.insert("duration".into(), Dynamic::from_float(c.duration));
                out.push(m.into());
            }
        }
        out
    }
}

/// 腳本的轉場參數：`#{ easing: "linear", align: 1, angle: 45, softness: 0.2 }`。
fn transition_params(t: &mut ClipTransition, extra: &Map) -> Result<()> {
    let (mut x, mut y) = (None, None);
    for (key, value) in extra {
        let key = key.as_str();
        // 這種轉場用不到的參數直接報錯，避免設定了卻沒有效果。
        let used = |p: Param| {
            if t.kind.params().contains(&p) { Ok(()) } else { Err(anyhow!("轉場 {} 沒有參數 {key}", t.kind.key())) }
        };
        match key {
            "align" => t.align = num(value)?.clamp(-1.0, 1.0),
            "easing" => {
                let name = value.clone().into_string().map_err(|_| anyhow!("easing 需為字串"))?;
                let easing = Easing::ALL.into_iter().find(|e| e.key() == name);
                t.easing = Some(easing.with_context(|| format!("未知緩動：{name}"))?);
            }
            "softness" => {
                used(Param::Softness)?;
                t.softness = Some(num(value)?.clamp(0.0, transition::MAX_SOFTNESS));
            }
            "angle" => {
                used(Param::Angle)?;
                t.angle = Some(num(value)?.rem_euclid(360.0));
            }
            "x" => {
                used(Param::Center)?;
                x = Some(num(value)?.clamp(0.0, 1.0));
            }
            "y" => {
                used(Param::Center)?;
                y = Some(num(value)?.clamp(0.0, 1.0));
            }
            "reverse" => {
                used(Param::Reverse)?;
                t.reverse = value.as_bool().map_err(|_| anyhow!("reverse 需為 true 或 false"))?;
            }
            "color" => {
                used(Param::Color)?;
                let text = value.clone().into_string().map_err(|_| anyhow!("color 需為字串"))?;
                let [r, g, b, _] = parse_color(&text)?;
                t.color = Some([r, g, b]);
            }
            "hold" => {
                used(Param::Hold)?;
                t.hold = Some(num(value)?.clamp(0.0, transition::MAX_HOLD));
            }
            "strength" => {
                used(Param::Strength)?;
                let (lo, hi, _) = t.kind.strength_range();
                t.strength = Some(num(value)?.clamp(lo, hi));
            }
            other => bail!("未知的轉場參數：{other}"),
        }
    }
    if x.is_some() || y.is_some() {
        t.center = Some([x.unwrap_or(0.5), y.unwrap_or(0.5)]);
    }
    Ok(())
}

/// 腳本的語音選項：`#{ rate: 2, pitch: -5, pause: 0.5 }`。
fn tts_options(voice: &str, extra: &Map) -> Result<tts::Options> {
    let mut options = tts::Options { voice: voice.into(), ..Default::default() };
    for (key, value) in extra {
        let value = num(value)?;
        match key.as_str() {
            "rate" => options.rate = value.round() as i32,
            "pitch" => options.pitch = value.round() as i32,
            "pause" => options.pause = value,
            other => bail!("未知的語音選項：{other}"),
        }
    }
    Ok(options)
}

macro_rules! register {
    ($engine:ident, $host:ident, $name:literal, |$h:ident $(, $arg:ident : $ty:ty)*| -> $ret:ty $body:block) => {{
        let $h = $host.clone();
        $engine.register_fn($name, move |$($arg: $ty),*| -> Out<$ret> {
            $h.task.check().map_err(err)?;
            let result: Result<$ret> = (|| $body)();
            result.map_err(err)
        });
    }};
}

fn build_engine(host: &Host) -> Engine {
    let mut engine = Engine::new();
    engine.set_max_expr_depths(128, 64);
    let task = host.task.clone();
    engine.on_progress(move |_| task.is_cancelled().then(|| "已取消".into()));

    // 專案
    register!(engine, host, "new_project", |h, w: i64, ht: i64, fps: Dynamic| -> () {
        *h.project() = Project::new(u32::try_from(w)?, u32::try_from(ht)?, num(&fps)?);
        Ok(())
    });
    register!(engine, host, "load", |h, path: &str| -> () {
        *h.project() = Project::load(&h.path(path))?;
        Ok(())
    });
    register!(engine, host, "save", |h, path: &str| -> () { h.project().save(&h.path(path)) });
    register!(engine, host, "duration", |h| -> f64 { Ok(h.project().duration()) });
    register!(engine, host, "clips", |h| -> Array { Ok(h.list()) });
    register!(engine, host, "background", |h, color: &str| -> () {
        let c = parse_color(color)?;
        h.project().background = [c[0], c[1], c[2]];
        Ok(())
    });
    register!(engine, host, "add_track", |h, kind: &str, name: &str| -> i64 {
        let kind = match kind {
            "video" => TrackKind::Video,
            "audio" => TrackKind::Audio,
            _ => bail!("軌道種類需為 video 或 audio"),
        };
        Ok(h.project().add_track(kind, name) as i64)
    });

    // 片段
    register!(engine, host, "add", |h, path: &str| -> i64 {
        let start = h.project().duration();
        h.add(path, start, None)
    });
    register!(engine, host, "add", |h, path: &str, start: Dynamic| -> i64 { h.add(path, num(&start)?, None) });
    register!(engine, host, "add", |h, path: &str, start: Dynamic, track: i64| -> i64 {
        h.add(path, num(&start)?, Some(track))
    });
    register!(engine, host, "add_text", |h, text: &str, start: Dynamic, dur: Dynamic| -> i64 {
        let clip = ops::title_clip(TitleStyle::Title, text, num(&start)?, num(&dur)?);
        Ok(h.project().add_clip(clip) as i64)
    });
    register!(engine, host, "add_title", |h, style: &str, text: &str, start: Dynamic, dur: Dynamic| -> i64 {
        let style = TitleStyle::from_key(style).context("樣式需為 title、subtitle、lower_third、caption 或 neon")?;
        let clip = ops::title_clip(style, text, num(&start)?, num(&dur)?);
        Ok(h.project().add_clip(clip) as i64)
    });
    register!(engine, host, "add_color", |h, color: &str, start: Dynamic, dur: Dynamic| -> i64 {
        let content = Content::Solid { color: parse_color(color)? };
        let clip = Clip::new("色塊", content, num(&start)?, num(&dur)?);
        Ok(h.project().add_clip(clip) as i64)
    });
    register!(engine, host, "remove", |h, id: i64| -> () {
        h.project().remove_clip(id_of(id)?).context("找不到片段")?;
        Ok(())
    });
    register!(engine, host, "ripple_delete", |h, id: i64| -> () {
        h.project().ripple_delete(id_of(id)?);
        Ok(())
    });
    register!(engine, host, "split", |h, id: i64, at: Dynamic| -> i64 {
        Ok(h.project().split_clip(id_of(id)?, num(&at)?)? as i64)
    });
    register!(engine, host, "move_to", |h, id: i64, track: i64, start: Dynamic| -> () {
        if !h.project().move_clip(id_of(id)?, usize::try_from(track)?, num(&start)?) {
            bail!("無法移動：軌道種類不符、已鎖定或時段重疊");
        }
        Ok(())
    });
    register!(engine, host, "trim", |h, id: i64, start: Dynamic, end: Dynamic| -> () {
        let (id, start, end) = (id_of(id)?, num(&start)?, num(&end)?);
        let mut p = h.project();
        p.clip(id).context("找不到片段")?;
        p.trim_start(id, start);
        p.trim_end(id, end);
        Ok(())
    });
    register!(engine, host, "set", |h, id: i64, prop: &str, value: Dynamic| -> () { h.set(id, prop, value) });
    register!(engine, host, "keyframe", |h, id: i64, prop: &str, t: Dynamic, v: Dynamic| -> () {
        h.keyframe(id, prop, num(&t)?, num(&v)?, "linear")
    });
    register!(engine, host, "keyframe", |h, id: i64, prop: &str, t: Dynamic, v: Dynamic, easing: &str| -> () {
        h.keyframe(id, prop, num(&t)?, num(&v)?, easing)
    });

    // 特效與動畫
    register!(engine, host, "effect", |h, id: i64, name: &str| -> () { h.effect(id, name, None) });
    register!(engine, host, "effect", |h, id: i64, name: &str, amount: Dynamic| -> () {
        h.effect(id, name, Some(num(&amount)?))
    });
    register!(engine, host, "transition", |h, id: i64, name: &str| -> () {
        h.transition(id, name, None, &Map::new())
    });
    register!(engine, host, "transition", |h, id: i64, name: &str, secs: Dynamic| -> () {
        h.transition(id, name, Some(num(&secs)?), &Map::new())
    });
    register!(engine, host, "transition", |h, id: i64, name: &str, secs: Dynamic, extra: Map| -> () {
        h.transition(id, name, Some(num(&secs)?), &extra)
    });
    register!(engine, host, "animate_in", |h, id: i64, name: &str, secs: Dynamic| -> () {
        h.animate(id, name, num(&secs)?, 0)
    });
    register!(engine, host, "animate_out", |h, id: i64, name: &str, secs: Dynamic| -> () {
        h.animate(id, name, num(&secs)?, 1)
    });
    register!(engine, host, "animate_loop", |h, id: i64, name: &str, period: Dynamic| -> () {
        h.animate(id, name, num(&period)?, 2)
    });

    // AI 與下載
    register!(engine, host, "auto_subtitle", |h, id: i64| -> Array { h.auto_subtitle(id, "auto", "breeze") });
    register!(engine, host, "auto_subtitle", |h, id: i64, lang: &str| -> Array { h.auto_subtitle(id, lang, "breeze") });
    register!(engine, host, "auto_subtitle", |h, id: i64, lang: &str, model: &str| -> Array {
        h.auto_subtitle(id, lang, model)
    });
    register!(engine, host, "import_srt", |h, path: &str| -> i64 {
        let segments = srt::parse(&std::fs::read_to_string(h.path(path))?)?;
        Ok(ops::add_subtitles(&mut h.project(), &segments, 0.0, 1.0, f64::MAX).len() as i64)
    });
    register!(engine, host, "export_srt", |h, path: &str| -> () {
        let segments = ops::subtitle_segments(&h.snapshot());
        Ok(std::fs::write(h.path(path), srt::write(&segments))?)
    });
    register!(engine, host, "voices", |h| -> Array {
        let _ = &h;
        Ok(tts::voices().into_iter().map(|v| v.id.into()).collect())
    });
    register!(engine, host, "tts", |h, text: &str, start: Dynamic| -> i64 {
        h.tts(text, Default::default(), num(&start)?)
    });
    register!(engine, host, "tts", |h, text: &str, voice: &str, start: Dynamic| -> i64 {
        h.tts(text, tts::Options { voice: voice.into(), ..Default::default() }, num(&start)?)
    });
    register!(engine, host, "tts", |h, text: &str, voice: &str, start: Dynamic, extra: Map| -> i64 {
        h.tts(text, tts_options(voice, &extra)?, num(&start)?)
    });
    register!(engine, host, "remove_background", |h, id: i64| -> () { h.remove_background(id, "person") });
    register!(engine, host, "remove_background", |h, id: i64, model: &str| -> () { h.remove_background(id, model) });
    register!(engine, host, "separate_vocals", |h, id: i64| -> Array { h.separate(id) });
    register!(engine, host, "download", |h, url: &str| -> String { h.download(url, 1080) });
    register!(engine, host, "download", |h, url: &str, max_height: i64| -> String { h.download(url, max_height) });

    // 輸出
    register!(engine, host, "export_video", |h, path: &str| -> () { h.export(path, &[]) });
    register!(engine, host, "export_video", |h, path: &str, preset: &str| -> () {
        h.export(path, &[("preset", preset.into())])
    });
    register!(engine, host, "export_video", |h, path: &str, preset: &str, codec: &str| -> () {
        h.export(path, &[("preset", preset.into()), ("codec", codec.into())])
    });
    register!(engine, host, "export_video", |h, path: &str, options: Map| -> () {
        let options: Vec<(&str, String)> = options.iter().map(|(k, v)| (k.as_str(), v.to_string())).collect();
        h.export(path, &options)
    });
    register!(engine, host, "snapshot", |h, t: Dynamic, path: &str| -> () {
        let p = h.snapshot();
        export::snapshot(&p, num(&t)?, p.width, p.height, &h.path(path))
    });

    engine
}

/// 執行腳本。`base` 為相對路徑的基準目錄；成功時回傳修改後的專案。
/// 失敗時專案不會部分套用到呼叫端。
pub fn run(
    source: &str,
    project: Project,
    base: &Path,
    task: &Task,
    print: impl Fn(&str) + Send + Sync + 'static,
) -> Result<Project> {
    let host = Host { project: Arc::new(Mutex::new(project)), base: base.to_path_buf(), task: task.clone() };
    let mut engine = build_engine(&host);
    let print = Arc::new(print);
    let p = print.clone();
    engine.on_print(move |s| p(s));
    engine.on_debug(move |s, _, pos| print(&format!("[debug {pos}] {s}")));
    engine.run(source).map_err(|e| anyhow!("腳本錯誤：{e}"))?;
    Ok(host.snapshot())
}

pub const EXAMPLE: &str = r##"// OwnCut 腳本範例（Rhai）
new_project(1920, 1080, 30);
background("#101828");

let title = add_title("title", "我的第一支影片", 0, 4);
animate_in(title, "pop", 0.6);
animate_out(title, "fade", 0.5);
animate_loop(title, "float", 2.0);

let box_ = add_color("#2563eb", 0, 4);
set(box_, "scale", 0.25);
keyframe(box_, "x", 0, -0.35, "ease_in_out");
keyframe(box_, "x", 4, 0.35);
set(box_, "y", 0.28);

// let video = add("clip.mp4", 4);
// effect(video, "vignette", 0.8);
// auto_subtitle(video, "zh");
// export_video("output.mp4", "4k");

print(`總長度 ${duration()} 秒`);
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_script_runs() {
        let p = run(EXAMPLE, Project::default(), Path::new("."), &Task::new(), |_| {}).unwrap();
        assert_eq!(p.clips().count(), 2);
        assert_eq!(p.duration(), 4.0);
    }

    #[test]
    fn transition_parameters_are_applied_and_checked() {
        let setup = r##"
            add_color("#ff0000", 0.0, 2.0);
            let b = add_color("#0000ff", 2.0, 2.0);
        "##;
        let script = |call: &str| {
            run(&format!("{setup}{call}"), Project::default(), Path::new("."), &Task::new(), |_| {})
        };
        let p = script(r#"transition(b, "circle", 1.0, #{ x: 0.2, reverse: true, easing: "linear", align: 3 });"#)
            .unwrap();
        let t = p.clips().find_map(|c| c.transition).unwrap();
        assert_eq!(t.center, Some([0.2, 0.5]));
        assert_eq!((t.reverse, t.easing, t.align), (true, Some(Easing::Linear), 1.0));
        let e = script(r#"transition(b, "dissolve", 1.0, #{ angle: 90 });"#).unwrap_err();
        assert!(e.to_string().contains("沒有參數 angle"), "{e}");
    }

    #[test]
    fn errors_are_reported() {
        let e = run("split(999, 1.0);", Project::default(), Path::new("."), &Task::new(), |_| {});
        assert!(e.unwrap_err().to_string().contains("找不到片段"));
        assert!(parse_color("#12345").is_err());
        assert_eq!(parse_color("#ff000080").unwrap(), [255, 0, 0, 128]);
    }
}
