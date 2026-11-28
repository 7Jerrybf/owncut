//! 圖形介面與腳本共用的高階操作：匯入素材、套用 AI 結果、字幕。

use crate::ai::separate::Stems;
use crate::ffmpeg;
use crate::project::{Clip, Content, Project, TextStyle, TrackKind};
use crate::srt::Segment;
use anyhow::{Context, Result, bail};
use std::path::Path;

/// 圖片與文字片段的預設長度。
pub const STILL_DURATION: f64 = 5.0;

/// 讀取媒體資訊並建立片段（尚未放入時間軸）。
pub fn clip_from_file(path: &Path, start: f64) -> Result<Clip> {
    let path = std::path::absolute(path)?;
    let info = ffmpeg::probe(&path)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "素材".into());
    let (content, duration) = if info.is_image {
        (Content::Image { path, width: info.width, height: info.height }, STILL_DURATION)
    } else if info.has_video && info.width > 0 && info.height > 0 {
        let duration = if info.duration > 0.0 { info.duration } else { STILL_DURATION };
        let content = Content::Video {
            path,
            width: info.width,
            height: info.height,
            source_duration: duration,
            has_audio: info.has_audio,
        };
        (content, duration)
    } else if info.has_audio {
        if info.duration <= 0.0 {
            bail!("無法取得音訊長度");
        }
        (Content::Audio { path, source_duration: info.duration }, info.duration)
    } else {
        bail!("不支援的媒體檔案");
    };
    Ok(Clip::new(name, content, start, duration))
}

/// 匯入素材到第一條放得下的軌道。
pub fn import(project: &mut Project, path: &Path, start: f64) -> Result<u64> {
    Ok(project.add_clip(clip_from_file(path, start)?))
}

/// 把含聲音的影片拆成無聲的影像片段與同步的音訊片段。其他片段原樣回傳。
pub fn split_av(mut clip: Clip) -> (Clip, Option<Clip>) {
    let Content::Video { path, source_duration, has_audio, .. } = &mut clip.content else { return (clip, None) };
    if !std::mem::replace(has_audio, false) {
        return (clip, None);
    }
    let content = Content::Audio { path: path.clone(), source_duration: *source_duration };
    let mut audio = Clip::new(clip.name.clone(), content, clip.start, clip.duration);
    audio.source_in = clip.source_in;
    audio.speed = clip.speed;
    audio.volume = clip.volume.clone();
    audio.muted = clip.muted;
    audio.fade_in = clip.fade_in;
    audio.fade_out = clip.fade_out;
    (clip, Some(audio))
}

/// 放入片段，影片的聲音另放到音訊軌。回傳新增的 id（影像在前）。
pub fn add_separated(project: &mut Project, clip: Clip) -> Vec<u64> {
    let (mut clip, mut audio) = split_av(clip);
    if let Some(audio) = &mut audio {
        let link = project.new_id();
        clip.link = Some(link);
        audio.link = Some(link);
    }
    std::iter::once(clip).chain(audio).map(|c| project.add_clip(c)).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleStyle {
    Title,
    Subtitle,
    LowerThird,
    Caption,
    Neon,
}

impl TitleStyle {
    pub const ALL: [TitleStyle; 5] =
        [TitleStyle::Title, TitleStyle::Subtitle, TitleStyle::LowerThird, TitleStyle::Caption, TitleStyle::Neon];

    pub fn label(self) -> &'static str {
        match self {
            TitleStyle::Title => "大標題",
            TitleStyle::Subtitle => "副標題",
            TitleStyle::LowerThird => "下方名條",
            TitleStyle::Caption => "字幕",
            TitleStyle::Neon => "霓虹",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "title" => Some(TitleStyle::Title),
            "subtitle" => Some(TitleStyle::Subtitle),
            "lower_third" => Some(TitleStyle::LowerThird),
            "caption" => Some(TitleStyle::Caption),
            "neon" => Some(TitleStyle::Neon),
            _ => None,
        }
    }
}

pub fn title_clip(style: TitleStyle, text: &str, start: f64, duration: f64) -> Clip {
    use crate::anim::Transition;
    let mut t = TextStyle { text: text.into(), ..TextStyle::default() };
    let (mut x, mut y) = (0.0, 0.0);
    let mut enter = Transition::None;
    match style {
        TitleStyle::Title => {
            t.size = 0.13;
            enter = Transition::Pop;
        }
        TitleStyle::Subtitle => {
            t.size = 0.065;
            t.bold = false;
            y = 0.14;
            enter = Transition::Fade;
        }
        TitleStyle::LowerThird => {
            t.size = 0.055;
            t.outline = 0.0;
            t.shadow = false;
            t.background = Some([20, 90, 200, 220]);
            t.align = 0;
            (x, y) = (-0.24, 0.30);
            enter = Transition::SlideRight;
        }
        TitleStyle::Caption => {
            t.size = 0.055;
            t.outline = 0.09;
            t.bold = false;
            y = 0.40;
        }
        TitleStyle::Neon => {
            t.size = 0.12;
            t.color = [255, 255, 255, 255];
            t.outline_color = [255, 0, 170, 255];
            t.outline = 0.11;
            enter = Transition::Blur;
        }
    }
    let name: String = text.chars().take(16).collect();
    let mut clip = Clip::new(name, Content::Text(t), start, duration);
    clip.transform.x.value = x;
    clip.transform.y.value = y;
    clip.animations.enter = enter;
    clip.is_subtitle = style == TitleStyle::Caption;
    clip
}

/// 新增字幕軌並放入各段字幕。`origin`／`speed` 把素材時間換算到時間軸。
pub fn add_subtitles(project: &mut Project, segments: &[Segment], origin: f64, speed: f64, limit: f64) -> Vec<u64> {
    if segments.is_empty() {
        return Vec::new();
    }
    let track = project.add_track(TrackKind::Video, "字幕");
    let mut ids = Vec::new();
    let mut previous_end = 0.0f64;
    for s in segments {
        let start = (origin + s.start / speed).max(previous_end);
        let end = (origin + s.end / speed).min(limit);
        if end - start < crate::project::MIN_DURATION {
            continue;
        }
        if let Ok(id) = project.insert_clip(track, title_clip(TitleStyle::Caption, &s.text, start, end - start)) {
            ids.push(id);
            previous_end = end;
        }
    }
    ids
}

/// 收集所有字幕片段，依時間排序。
pub fn subtitle_segments(project: &Project) -> Vec<Segment> {
    let mut out: Vec<Segment> = project
        .tracks
        .iter()
        .filter(|t| !t.hidden)
        .flat_map(|t| t.clips.iter())
        .filter(|c| c.is_subtitle)
        .filter_map(|c| match &c.content {
            Content::Text(t) => Some(Segment { start: c.start, end: c.end(), text: t.text.clone() }),
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

/// 把分離結果放上音訊軌並將原片段靜音。回傳 (人聲, 伴奏) 片段 id。
pub fn apply_stems(project: &mut Project, clip_id: u64, stems: &Stems) -> Result<(u64, u64)> {
    let source = project.clip(clip_id).context("原片段已被刪除")?.clone();
    let mut ids = Vec::new();
    for (label, path) in [("人聲", &stems.vocals), ("伴奏", &stems.instrumental)] {
        let mut clip = clip_from_file(path, source.start)?;
        clip.name = format!("{label}｜{}", source.name);
        clip.source_in = source.source_in;
        clip.speed = source.speed;
        clip.duration = source.duration.min(clip.max_duration());
        clip.volume = source.volume.clone();
        clip.fade_in = source.fade_in;
        clip.fade_out = source.fade_out;
        ids.push(project.add_clip(clip));
    }
    if let Some(c) = project.clip_mut(clip_id) {
        c.muted = true;
    }
    Ok((ids[0], ids[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_with_sound_becomes_two_clips() {
        let mut p = Project::default();
        let video = |has_audio| Content::Video { path: "v.mp4".into(), width: 64, height: 36, source_duration: 8.0, has_audio };
        let ids = add_separated(&mut p, Clip::new("v", video(true), 2.0, 8.0));
        assert_eq!(ids.len(), 2);
        let (picture, sound) = (p.clip(ids[0]).unwrap(), p.clip(ids[1]).unwrap());
        assert!(!picture.content.has_audio());
        assert!(matches!(sound.content, Content::Audio { .. }));
        assert_eq!((sound.start, sound.duration), (picture.start, picture.duration));
        assert_eq!(p.tracks[p.find(ids[1]).unwrap().0].kind, TrackKind::Audio);
        // 無聲影片只有一個片段。
        assert_eq!(add_separated(&mut p, Clip::new("m", video(false), 20.0, 8.0)).len(), 1);
    }

    #[test]
    fn subtitles_do_not_overlap() {
        let mut p = Project::default();
        let segs = vec![
            Segment { start: 0.0, end: 2.0, text: "一".into() },
            Segment { start: 1.5, end: 3.0, text: "二".into() },
            Segment { start: 8.0, end: 12.0, text: "三".into() },
        ];
        let ids = add_subtitles(&mut p, &segs, 1.0, 1.0, 10.0);
        assert_eq!(ids.len(), 3);
        let out = subtitle_segments(&p);
        assert!(out[1].start >= out[0].end - 1e-9);
        assert_eq!(out[2].end, 10.0);
    }
}
