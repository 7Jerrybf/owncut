//! 專案資料模型與時間軸編輯操作。

use crate::anim::{Animated, Animations};
use crate::effects::Effect;
use crate::transition::ClipTransition;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 片段最短長度（秒）。
pub const MIN_DURATION: f64 = 0.05;
/// 軌道音量上限（1.0 為原始音量）。
pub const MAX_TRACK_VOLUME: f64 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    /// 影片、圖片、文字、色塊（影片本身的聲音也會播放）。
    Video,
    Audio,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    pub text: String,
    /// 字級，以畫布短邊為 1。
    pub size: f64,
    pub color: [u8; 4],
    pub outline_color: [u8; 4],
    /// 外框寬度，以字級為 1。
    pub outline: f64,
    pub shadow: bool,
    pub background: Option<[u8; 4]>,
    pub bold: bool,
    /// 0 靠左、1 置中、2 靠右。
    pub align: u8,
    /// 自訂字型檔；未指定時使用系統中文字型。
    pub font: Option<PathBuf>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            text: "標題文字".into(),
            size: 0.09,
            color: [255, 255, 255, 255],
            outline_color: [0, 0, 0, 255],
            outline: 0.06,
            shadow: true,
            background: None,
            bold: true,
            align: 1,
            font: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Content {
    Video { path: PathBuf, width: u32, height: u32, source_duration: f64, has_audio: bool },
    Image { path: PathBuf, width: u32, height: u32 },
    Audio { path: PathBuf, source_duration: f64 },
    Text(TextStyle),
    Solid { color: [u8; 4] },
}

impl Content {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Content::Video { path, .. } | Content::Image { path, .. } | Content::Audio { path, .. } => Some(path),
            _ => None,
        }
    }

    pub fn source_duration(&self) -> Option<f64> {
        match self {
            Content::Video { source_duration, .. } | Content::Audio { source_duration, .. } => Some(*source_duration),
            _ => None,
        }
    }

    pub fn has_audio(&self) -> bool {
        matches!(self, Content::Audio { .. } | Content::Video { has_audio: true, .. })
    }

    pub fn is_visual(&self) -> bool {
        !matches!(self, Content::Audio { .. })
    }
}

/// 位置以畫布中心為原點，x／y 的 1.0 等於畫布寬／高。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    pub x: Animated,
    pub y: Animated,
    pub scale: Animated,
    /// 高度相對寬度的倍率（1.0＝維持原比例），讓圖片可以自由拉伸變形。
    #[serde(default = "unit")]
    pub stretch: Animated,
    /// 順時針角度。
    pub rotation: Animated,
    pub opacity: Animated,
}

fn unit() -> Animated {
    Animated::new(1.0)
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            x: Animated::new(0.0),
            y: Animated::new(0.0),
            scale: Animated::new(1.0),
            stretch: Animated::new(1.0),
            rotation: Animated::new(0.0),
            opacity: Animated::new(1.0),
        }
    }
}

/// 背景移除產生的遮罩（灰階影片或圖片）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Matte {
    pub path: PathBuf,
    /// 遮罩第 0 秒對應的素材時間。
    pub source_offset: f64,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u64,
    pub name: String,
    /// 在時間軸上的開始秒數。
    pub start: f64,
    /// 在時間軸上的長度（秒）。
    pub duration: f64,
    /// 從素材的第幾秒開始取用。
    #[serde(default)]
    pub source_in: f64,
    #[serde(default = "one")]
    pub speed: f64,
    pub content: Content,
    #[serde(default)]
    pub transform: Transform,
    #[serde(default)]
    pub effects: Vec<Effect>,
    #[serde(default)]
    pub animations: Animations,
    #[serde(default = "unit_volume")]
    pub volume: Animated,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub fade_in: f64,
    #[serde(default)]
    pub fade_out: f64,
    #[serde(default)]
    pub matte: Option<Matte>,
    /// 標記為字幕，可匯出成 SRT。
    #[serde(default)]
    pub is_subtitle: bool,
    /// 從同軌前一個相鄰片段進入本片段的轉場。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<ClipTransition>,
    /// 同一組編號的片段彼此連動（匯入影片時分開的影像與聲音）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<u64>,
}

fn one() -> f64 {
    1.0
}

fn unit_volume() -> Animated {
    Animated::new(1.0)
}

impl Clip {
    pub fn new(name: impl Into<String>, content: Content, start: f64, duration: f64) -> Self {
        Self {
            id: 0,
            name: name.into(),
            start: start.max(0.0),
            duration: duration.max(MIN_DURATION),
            source_in: 0.0,
            speed: 1.0,
            content,
            transform: Transform::default(),
            effects: Vec::new(),
            animations: Animations::default(),
            volume: unit_volume(),
            muted: false,
            fade_in: 0.0,
            fade_out: 0.0,
            matte: None,
            is_subtitle: false,
            transition: None,
            link: None,
        }
    }

    pub fn end(&self) -> f64 {
        self.start + self.duration
    }

    pub fn contains(&self, t: f64) -> bool {
        t >= self.start - 1e-6 && t < self.end() - 1e-6
    }

    /// 時間軸時間換算成素材時間。
    pub fn source_time(&self, t: f64) -> f64 {
        self.source_in + (t - self.start).max(0.0) * self.speed
    }

    /// 素材長度允許的最大片段長度。
    pub fn max_duration(&self) -> f64 {
        match self.content.source_duration() {
            Some(d) => ((d - self.source_in) / self.speed).max(MIN_DURATION),
            None => f64::MAX,
        }
    }

    fn animated_mut(&mut self) -> impl Iterator<Item = &mut Animated> {
        let t = &mut self.transform;
        [&mut t.x, &mut t.y, &mut t.scale, &mut t.stretch, &mut t.rotation, &mut t.opacity, &mut self.volume]
            .into_iter()
            .chain(self.effects.iter_mut().map(|e| &mut e.amount))
    }

    /// 依屬性名稱取得可動畫數值（腳本與介面共用）。
    pub fn property_mut(&mut self, name: &str) -> Option<&mut Animated> {
        Some(match name {
            "x" => &mut self.transform.x,
            "y" => &mut self.transform.y,
            "scale" => &mut self.transform.scale,
            "stretch" => &mut self.transform.stretch,
            "rotation" => &mut self.transform.rotation,
            "opacity" => &mut self.transform.opacity,
            "volume" => &mut self.volume,
            other => {
                return self.effects.iter_mut().find(|e| e.kind.key() == other).map(|e| &mut e.amount);
            }
        })
    }

    /// 變更速度並保持使用相同的素材範圍。
    pub fn set_speed(&mut self, speed: f64) {
        let speed = speed.clamp(0.1, 10.0);
        let used = self.duration * self.speed;
        self.speed = speed;
        self.duration = (used / speed).max(MIN_DURATION);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: u64,
    pub name: String,
    pub kind: TrackKind,
    #[serde(default)]
    pub muted: bool,
    /// 整條軌道的音量，與片段音量相乘。
    #[serde(default = "one")]
    pub volume: f64,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub clips: Vec<Clip>,
}

impl Track {
    /// 同一軌道上 `[start, start+duration)` 是否沒有其他片段。
    pub fn is_free(&self, start: f64, duration: f64, ignore: Option<u64>) -> bool {
        self.clips
            .iter()
            .filter(|c| Some(c.id) != ignore)
            .all(|c| start + duration <= c.start + 1e-6 || start >= c.end() - 1e-6)
    }

    pub fn end(&self) -> f64 {
        self.clips.iter().map(Clip::end).fold(0.0, f64::max)
    }

    pub fn sort(&mut self) {
        self.clips.sort_by(|a, b| a.start.total_cmp(&b.start));
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub background: [u8; 3],
    /// 索引 0 為最底層。
    pub tracks: Vec<Track>,
    next_id: u64,
}

impl Default for Project {
    fn default() -> Self {
        Self::new(1920, 1080, 30.0)
    }
}

impl Project {
    pub fn new(width: u32, height: u32, fps: f64) -> Self {
        let mut p = Self {
            name: "未命名專案".into(),
            width: width.clamp(16, 8192) & !1,
            height: height.clamp(16, 8192) & !1,
            fps: if fps.is_finite() { fps.clamp(1.0, 240.0) } else { 30.0 },
            background: [0, 0, 0],
            tracks: Vec::new(),
            next_id: 1,
        };
        p.add_track(TrackKind::Audio, "音訊 1");
        p.add_track(TrackKind::Video, "影片 1");
        p.add_track(TrackKind::Video, "疊加 2");
        p
    }

    pub fn load(path: &Path) -> Result<Self> {
        let data = std::fs::read_to_string(path).with_context(|| format!("無法讀取 {}", path.display()))?;
        let mut p: Project = serde_json::from_str(&data).context("專案檔格式錯誤")?;
        p.width = p.width.clamp(16, 8192) & !1;
        p.height = p.height.clamp(16, 8192) & !1;
        p.fps = if p.fps.is_finite() { p.fps.clamp(1.0, 240.0) } else { 30.0 };
        p.link_separated();
        Ok(p)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        // 先寫暫存檔再改名，避免中途失敗毀掉原專案。
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, path).with_context(|| format!("無法儲存 {}", path.display()))?;
        Ok(())
    }

    pub fn new_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn duration(&self) -> f64 {
        self.tracks.iter().map(Track::end).fold(0.0, f64::max)
    }

    pub fn add_track(&mut self, kind: TrackKind, name: impl Into<String>) -> usize {
        // 音訊軌放在底部（索引前段），影像軌往上疊。
        let index = match kind {
            TrackKind::Audio => 0,
            TrackKind::Video => self.tracks.len(),
        };
        self.insert_track(index, kind, name)
    }

    /// 在指定索引插入空軌道，超出範圍時放到最上層。回傳實際索引。
    pub fn insert_track(&mut self, index: usize, kind: TrackKind, name: impl Into<String>) -> usize {
        let id = self.new_id();
        let track = Track { id, name: name.into(), kind, muted: false, volume: 1.0, hidden: false, locked: false, clips: Vec::new() };
        let index = index.min(self.tracks.len());
        self.tracks.insert(index, track);
        index
    }

    /// 連同片段複製軌道，放在原軌道上一層。副本不鎖定。
    pub fn duplicate_track(&mut self, index: usize) -> Option<usize> {
        let mut copy = self.tracks.get(index)?.clone();
        copy.id = self.new_id();
        copy.name = format!("{} 複本", copy.name);
        copy.locked = false;
        let mut links = Vec::with_capacity(copy.clips.len());
        for clip in &mut copy.clips {
            clip.id = self.new_id();
            links.push((clip.id, clip.link.take()));
        }
        self.tracks.insert(index + 1, copy);
        self.link_copies(&links);
        Some(index + 1)
    }

    /// 與 `id` 連動的所有片段（含自己）。影像排在最後，作為選取時的主要項目。
    pub fn linked(&self, id: u64) -> Vec<u64> {
        let Some(link) = self.clip(id).and_then(|c| c.link) else { return vec![id] };
        let mut group: Vec<&Clip> = self.clips().filter(|c| c.link == Some(link)).collect();
        group.sort_by_key(|c| (c.content.is_visual(), c.id == id));
        group.into_iter().map(|c| c.id).collect()
    }

    /// 複製或分割出的片段 `(新 id, 原本的連動編號)`：原本同組的新片段彼此連動。
    fn link_copies(&mut self, copies: &[(u64, Option<u64>)]) {
        let mut done = Vec::new();
        for &(_, old) in copies {
            let Some(old) = old.filter(|o| !done.contains(o)) else { continue };
            done.push(old);
            let members: Vec<u64> = copies.iter().filter(|c| c.1 == Some(old)).map(|c| c.0).collect();
            if members.len() < 2 {
                continue;
            }
            let link = self.new_id();
            for id in members {
                if let Some(c) = self.clip_mut(id) {
                    c.link = Some(link);
                }
            }
        }
    }

    /// 舊專案沒有連動資訊：同素材、同時間的無聲影像與音訊片段配成一組。
    fn link_separated(&mut self) {
        let silent: Vec<Clip> = self
            .clips()
            .filter(|c| c.link.is_none() && matches!(c.content, Content::Video { has_audio: false, .. }))
            .cloned()
            .collect();
        for video in silent {
            let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
            let found = self.clips().find(|c| {
                c.link.is_none()
                    && matches!(c.content, Content::Audio { .. })
                    && c.content.path() == video.content.path()
                    && near(c.start, video.start)
                    && near(c.duration, video.duration)
                    && near(c.source_in, video.source_in)
            });
            let Some(audio) = found.map(|c| c.id) else { continue };
            let link = self.new_id();
            for id in [video.id, audio] {
                if let Some(c) = self.clip_mut(id) {
                    c.link = Some(link);
                }
            }
        }
    }

    /// 複製片段，整組平移 `offset` 秒。回傳新片段的 id。
    pub fn duplicate_clips(&mut self, ids: &[u64], offset: f64) -> Vec<u64> {
        let clips: Vec<Clip> = ids.iter().filter_map(|&id| self.clip(id)).cloned().collect();
        let mut copies = Vec::with_capacity(clips.len());
        for mut c in clips {
            let link = c.link.take();
            c.start += offset;
            copies.push((self.add_clip(c), link));
        }
        self.link_copies(&copies);
        copies.into_iter().map(|c| c.0).collect()
    }

    /// 貼上 `(原軌道 id, 片段)`：最早的片段落在 `at`，其他保持相對位置。
    /// 原軌道放得下就放回原軌道，否則找其他空軌道。回傳新片段的 id。
    pub fn paste_clips(&mut self, clips: &[(u64, Clip)], at: f64) -> Vec<u64> {
        let first = clips.iter().map(|(_, c)| c.start).fold(f64::MAX, f64::min);
        let mut copies = Vec::with_capacity(clips.len());
        for (source, clip) in clips {
            let mut clip = clip.clone();
            let link = clip.link.take();
            clip.start = (clip.start - first + at).max(0.0);
            let wanted = if clip.content.is_visual() { TrackKind::Video } else { TrackKind::Audio };
            let original = self.tracks.iter().position(|t| {
                t.id == *source && t.kind == wanted && !t.locked && t.is_free(clip.start, clip.duration, None)
            });
            let track = original.unwrap_or_else(|| self.free_track(wanted, clip.start, clip.duration));
            let id = self.insert_clip(track, clip).expect("選定的軌道必定可放入");
            copies.push((id, link));
        }
        self.link_copies(&copies);
        copies.into_iter().map(|c| c.0).collect()
    }

    /// 在 `at` 切割多個片段。回傳後半段 id；全部都切不了時回傳錯誤。
    pub fn split_clips(&mut self, ids: &[u64], at: f64) -> Result<Vec<u64>> {
        let mut right = Vec::new();
        let mut failure = None;
        for &id in ids {
            let link = self.clip(id).and_then(|c| c.link);
            match self.split_clip(id, at) {
                Ok(new) => right.push((new, link)),
                Err(e) => failure = Some(e),
            }
        }
        match failure {
            Some(e) if right.is_empty() => Err(e),
            _ => {
                self.link_copies(&right);
                Ok(right.into_iter().map(|c| c.0).collect())
            }
        }
    }

    /// 一起裁切多個片段：`grabbed` 的邊緣移到 `to`，其他片段移動相同距離。
    /// 任一片段受限時，整組只移到它能到的位置。
    pub fn trim_clips(&mut self, ids: &[u64], grabbed: u64, at_start: bool, to: f64) {
        let edge = |p: &Project, id: u64| p.clip(id).map(|c| if at_start { c.start } else { c.end() });
        let trim = |p: &mut Project, id: u64, to: f64| {
            if at_start { p.trim_start(id, to) } else { p.trim_end(id, to) }
        };
        let Some(from) = edge(self, grabbed) else { return };
        let mut delta = to - from;
        if ids.len() > 1 {
            for &id in ids {
                let Some(old) = edge(self, id) else { continue };
                let mut probe = self.clone();
                trim(&mut probe, id, old + delta);
                let moved = edge(&probe, id).map_or(0.0, |new| new - old);
                if moved.abs() < delta.abs() {
                    delta = moved;
                }
            }
        }
        for &id in ids {
            if let Some(old) = edge(self, id) {
                trim(self, id, old + delta);
            }
        }
    }

    /// 新軌道的預設名稱，依同類軌道數量編號。
    pub fn next_track_name(&self, kind: TrackKind) -> String {
        let n = self.tracks.iter().filter(|t| t.kind == kind).count() + 1;
        let label = match kind {
            TrackKind::Video => "疊加",
            TrackKind::Audio => "音訊",
        };
        format!("{label} {n}")
    }

    pub fn remove_track(&mut self, index: usize) {
        if index < self.tracks.len() {
            self.tracks.remove(index);
        }
    }

    pub fn find(&self, id: u64) -> Option<(usize, usize)> {
        self.tracks.iter().enumerate().find_map(|(t, track)| {
            track.clips.iter().position(|c| c.id == id).map(|c| (t, c))
        })
    }

    pub fn clip(&self, id: u64) -> Option<&Clip> {
        self.find(id).map(|(t, c)| &self.tracks[t].clips[c])
    }

    pub fn clip_mut(&mut self, id: u64) -> Option<&mut Clip> {
        let (t, c) = self.find(id)?;
        Some(&mut self.tracks[t].clips[c])
    }

    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.tracks.iter().flat_map(|t| t.clips.iter())
    }

    /// 找出指定種類中第一條該時段空著的軌道（影像由下往上），沒有就新增。
    pub fn free_track(&mut self, kind: TrackKind, start: f64, duration: f64) -> usize {
        let found = self
            .tracks
            .iter()
            .position(|t| t.kind == kind && !t.locked && t.is_free(start, duration, None));
        found.unwrap_or_else(|| {
            let name = self.next_track_name(kind);
            self.add_track(kind, name)
        })
    }

    /// 放入軌道並指派新的 id；重疊或軌道種類不符時回傳錯誤。
    pub fn insert_clip(&mut self, track: usize, mut clip: Clip) -> Result<u64> {
        let Some(t) = self.tracks.get(track) else { bail!("軌道 {track} 不存在") };
        let wanted = if clip.content.is_visual() { TrackKind::Video } else { TrackKind::Audio };
        if t.kind != wanted {
            bail!("片段類型與軌道「{}」不符", t.name);
        }
        if !t.is_free(clip.start, clip.duration, None) {
            bail!("軌道「{}」該時段已有片段", t.name);
        }
        clip.id = self.new_id();
        let id = clip.id;
        self.tracks[track].clips.push(clip);
        self.tracks[track].sort();
        Ok(id)
    }

    /// 自動挑選軌道放入片段。
    pub fn add_clip(&mut self, clip: Clip) -> u64 {
        let kind = if clip.content.is_visual() { TrackKind::Video } else { TrackKind::Audio };
        let track = self.free_track(kind, clip.start, clip.duration);
        self.insert_clip(track, clip).expect("free_track 回傳的軌道必定可放入")
    }

    pub fn remove_clip(&mut self, id: u64) -> Option<Clip> {
        let (t, c) = self.find(id)?;
        Some(self.tracks[t].clips.remove(c))
    }

    /// 刪除並讓同軌後方片段往前遞補。
    pub fn ripple_delete(&mut self, id: u64) {
        let Some((t, _)) = self.find(id) else { return };
        let Some(removed) = self.remove_clip(id) else { return };
        for c in &mut self.tracks[t].clips {
            if c.start >= removed.end() - 1e-6 {
                c.start -= removed.duration;
            }
        }
    }

    /// 在時間軸時間 `at` 切割片段，回傳後半段 id。
    pub fn split_clip(&mut self, id: u64, at: f64) -> Result<u64> {
        let (t, c) = self.find(id).context("找不到片段")?;
        let clip = &self.tracks[t].clips[c];
        let offset = at - clip.start;
        if offset < MIN_DURATION || clip.duration - offset < MIN_DURATION {
            bail!("切割位置太靠近片段邊緣或不在片段內");
        }
        let mut right = clip.clone();
        let mut left = clip.clone();
        left.duration = offset;
        right.start = at;
        right.duration = clip.duration - offset;
        right.source_in = clip.source_time(at);
        // 圖片、文字沒有素材時間軸。
        if clip.content.source_duration().is_none() {
            right.source_in = 0.0;
        }
        for (l, r) in left.animated_mut().zip(right.animated_mut()) {
            let (a, b) = l.split(offset);
            *l = a;
            *r = b;
        }
        left.animations.exit = Default::default();
        left.fade_out = 0.0;
        right.animations.enter = Default::default();
        right.fade_in = 0.0;
        right.transition = None;
        // 後半段不沿用原本的連動；整組分割時由 `split_clips` 重新配對。
        right.link = None;
        right.id = self.new_id();
        let right_id = right.id;
        self.tracks[t].clips[c] = left;
        self.tracks[t].clips.insert(c + 1, right);
        Ok(right_id)
    }

    /// 移動片段到另一軌道／時間。若重疊則不動作並回傳 false。
    pub fn move_clip(&mut self, id: u64, track: usize, start: f64) -> bool {
        let Some((from, c)) = self.find(id) else { return false };
        let clip = &self.tracks[from].clips[c];
        let Some(dest) = self.tracks.get(track) else { return false };
        let start = start.max(0.0);
        if dest.kind != self.tracks[from].kind || dest.locked || !dest.is_free(start, clip.duration, Some(id)) {
            return false;
        }
        let mut clip = self.tracks[from].clips.remove(c);
        clip.start = start;
        self.tracks[track].clips.push(clip);
        self.tracks[track].sort();
        true
    }

    /// 整批移動片段 `(id, 目標軌道, 開始時間)`。任一個放不下就全部不動並回傳 false。
    pub fn move_clips(&mut self, moves: &[(u64, usize, f64)]) -> bool {
        let mut tracks = self.tracks.clone();
        let mut lifted = Vec::with_capacity(moves.len());
        // 先全部拿起來，群組成員之間才不會互相阻擋。
        for &(id, dest, start) in moves {
            let Some((from, c)) = tracks.iter().enumerate().find_map(|(t, track)| {
                track.clips.iter().position(|c| c.id == id).map(|c| (t, c))
            }) else {
                return false;
            };
            let Some(to) = tracks.get(dest) else { return false };
            if tracks[from].locked || to.locked || to.kind != tracks[from].kind || start < -1e-6 {
                return false;
            }
            let mut clip = tracks[from].clips.remove(c);
            clip.start = start.max(0.0);
            lifted.push((dest, clip));
        }
        for (dest, clip) in lifted {
            if !tracks[dest].is_free(clip.start, clip.duration, None) {
                return false;
            }
            tracks[dest].clips.push(clip);
            tracks[dest].sort();
        }
        self.tracks = tracks;
        true
    }

    /// 拖曳左緣：改變開始時間與素材起點，右緣固定。
    pub fn trim_start(&mut self, id: u64, new_start: f64) {
        let Some((t, c)) = self.find(id) else { return };
        let track = &self.tracks[t];
        let clip = &track.clips[c];
        let end = clip.end();
        let prev_end = track.clips.iter().filter(|o| o.id != id && o.end() <= clip.start + 1e-6).map(Clip::end).fold(0.0, f64::max);
        let min_from_source = if clip.content.source_duration().is_some() {
            clip.start - clip.source_in / clip.speed
        } else {
            0.0
        };
        let lo = prev_end.max(min_from_source).max(0.0);
        let start = new_start.clamp(lo.min(end - MIN_DURATION), end - MIN_DURATION);
        let clip = &mut self.tracks[t].clips[c];
        let delta = start - clip.start;
        if clip.content.source_duration().is_some() {
            clip.source_in = (clip.source_in + delta * clip.speed).max(0.0);
        }
        clip.start = start;
        clip.duration = end - start;
        for a in clip.animated_mut() {
            a.shift(delta);
        }
    }

    /// 拖曳右緣。
    pub fn trim_end(&mut self, id: u64, new_end: f64) {
        let Some((t, c)) = self.find(id) else { return };
        let track = &self.tracks[t];
        let clip = &track.clips[c];
        let next_start = track.clips.iter().filter(|o| o.id != id && o.start >= clip.end() - 1e-6).map(|o| o.start).fold(f64::MAX, f64::min);
        let hi = next_start.min(clip.start + clip.max_duration());
        let lo = clip.start + MIN_DURATION;
        let end = new_end.clamp(lo, hi.max(lo));
        let clip = &mut self.tracks[t].clips[c];
        clip.duration = end - clip.start;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_clip(start: f64, dur: f64) -> Clip {
        Clip::new("t", Content::Text(TextStyle::default()), start, dur)
    }

    #[test]
    fn split_and_ripple() {
        let mut p = Project::default();
        let a = p.add_clip(text_clip(0.0, 4.0));
        let c = p.add_clip(text_clip(4.0, 2.0));
        let b = p.split_clip(a, 1.0).unwrap();
        assert_eq!(p.clip(a).unwrap().duration, 1.0);
        assert_eq!(p.clip(b).unwrap().duration, 3.0);
        p.ripple_delete(b);
        assert_eq!(p.clip(c).unwrap().start, 1.0);
        assert!(p.split_clip(a, 99.0).is_err());
    }

    #[test]
    fn overlapping_clips_go_to_new_tracks() {
        let mut p = Project::default();
        let ids: Vec<_> = (0..4).map(|_| p.add_clip(text_clip(0.0, 2.0))).collect();
        let tracks: std::collections::HashSet<_> = ids.iter().map(|&i| p.find(i).unwrap().0).collect();
        assert_eq!(tracks.len(), 4);
    }

    #[test]
    fn trimming_respects_neighbours_and_source() {
        let mut p = Project::default();
        let content = Content::Audio { path: "a.wav".into(), source_duration: 10.0 };
        let a = p.add_clip(Clip::new("a", content, 0.0, 5.0));
        p.trim_end(a, 100.0);
        assert_eq!(p.clip(a).unwrap().duration, 10.0);
        p.trim_start(a, 2.0);
        assert_eq!(p.clip(a).unwrap().source_in, 2.0);
        p.trim_start(a, -5.0);
        assert_eq!(p.clip(a).unwrap().source_in, 0.0);
    }

    #[test]
    fn group_moves_are_all_or_nothing() {
        let mut p = Project::default();
        let a = p.add_clip(text_clip(0.0, 2.0));
        let b = p.add_clip(text_clip(2.0, 2.0));
        let c = p.add_clip(text_clip(6.0, 2.0));
        let t = p.find(a).unwrap().0;
        // 相鄰的兩段一起右移，彼此不算阻擋。
        assert!(p.move_clips(&[(a, t, 1.0), (b, t, 3.0)]));
        // b 會撞到 c，因此 a 也不能動。
        assert!(!p.move_clips(&[(a, t, 3.0), (b, t, 5.0)]));
        assert_eq!(p.clip(a).unwrap().start, 1.0);
        assert_eq!(p.clip(c).unwrap().start, 6.0);
        // 不能移到音訊軌。
        assert!(!p.move_clips(&[(a, 0, 1.0)]));
    }

    fn separated(p: &mut Project, start: f64) -> Vec<u64> {
        let content = Content::Video { path: "v.mp4".into(), width: 64, height: 36, source_duration: 20.0, has_audio: true };
        crate::ops::add_separated(p, Clip::new("v", content, start, 4.0))
    }

    #[test]
    fn linked_clips_stay_paired_through_edits() {
        let mut p = Project::default();
        let pair = separated(&mut p, 0.0);
        let (video, audio) = (pair[0], pair[1]);
        assert_eq!(p.linked(audio), [audio, video]);
        assert_eq!(p.linked(video), [audio, video]);
        let right = p.split_clips(&pair, 2.0).unwrap();
        assert_eq!(p.linked(right[0]).len(), 2);
        assert_eq!(p.linked(video).len(), 2);
        assert!(!p.linked(video).contains(&right[0]));
        let copies = p.duplicate_clips(&pair, 10.0);
        assert_eq!(p.linked(copies[0]).len(), 2);
        assert!(!p.linked(video).contains(&copies[0]));
        // 只分割其中一邊時，新的後半段沒有連動。
        let alone = p.split_clips(&[copies[0]], 11.0).unwrap();
        assert_eq!(p.linked(alone[0]), alone);
    }

    #[test]
    fn pasting_keeps_layout_tracks_and_links() {
        let mut p = Project::default();
        let pair = separated(&mut p, 1.0);
        let copied: Vec<(u64, Clip)> = pair
            .iter()
            .map(|&id| {
                let (t, c) = p.find(id).unwrap();
                (p.tracks[t].id, p.tracks[t].clips[c].clone())
            })
            .collect();
        let pasted = p.paste_clips(&copied, 10.0);
        for (&old, &new) in pair.iter().zip(&pasted) {
            assert_eq!(p.clip(new).unwrap().start, 10.0);
            assert_eq!(p.find(new).unwrap().0, p.find(old).unwrap().0);
        }
        assert_eq!(p.linked(pasted[0]).len(), 2);
        assert!(!p.linked(pair[0]).contains(&pasted[0]));
        // 同一位置再貼一次會改放到其他軌道。
        let again = p.paste_clips(&copied, 10.0);
        assert_ne!(p.find(again[0]).unwrap().0, p.find(pasted[0]).unwrap().0);
    }

    #[test]
    fn group_trim_stops_at_the_tightest_clip() {
        let mut p = Project::default();
        let pair = separated(&mut p, 0.0);
        let (video, audio) = (pair[0], pair[1]);
        // 只有音訊軌後方有片段擋住。
        let track = p.find(audio).unwrap().0;
        let blocker = Content::Audio { path: "a.wav".into(), source_duration: 9.0 };
        p.insert_clip(track, Clip::new("a", blocker, 6.0, 1.0)).unwrap();
        p.trim_clips(&pair, video, false, 12.0);
        assert_eq!((p.clip(video).unwrap().end(), p.clip(audio).unwrap().end()), (6.0, 6.0));
        p.trim_clips(&pair, video, true, 1.0);
        assert_eq!((p.clip(video).unwrap().start, p.clip(audio).unwrap().start), (1.0, 1.0));
    }

    #[test]
    fn old_projects_pair_separated_audio() {
        let mut p = Project::default();
        let pair = separated(&mut p, 1.0);
        for id in &pair {
            p.clip_mut(*id).unwrap().link = None;
        }
        p.link_separated();
        assert_eq!(p.linked(pair[0]).len(), 2);
    }

    #[test]
    fn project_roundtrip() {
        let mut p = Project::default();
        p.add_clip(text_clip(0.0, 2.0));
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
    }
}
