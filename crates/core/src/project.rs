//! 專案資料模型與時間軸編輯操作。

use crate::anim::{Animated, Animations};
use crate::effects::Effect;
use crate::transition::ClipTransition;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 片段最短長度（秒）。
pub const MIN_DURATION: f64 = 0.05;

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
    /// 順時針角度。
    pub rotation: Animated,
    pub opacity: Animated,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            x: Animated::new(0.0),
            y: Animated::new(0.0),
            scale: Animated::new(1.0),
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
        [&mut t.x, &mut t.y, &mut t.scale, &mut t.rotation, &mut t.opacity, &mut self.volume]
            .into_iter()
            .chain(self.effects.iter_mut().map(|e| &mut e.amount))
    }

    /// 依屬性名稱取得可動畫數值（腳本與介面共用）。
    pub fn property_mut(&mut self, name: &str) -> Option<&mut Animated> {
        Some(match name {
            "x" => &mut self.transform.x,
            "y" => &mut self.transform.y,
            "scale" => &mut self.transform.scale,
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
        let track = Track { id, name: name.into(), kind, muted: false, hidden: false, locked: false, clips: Vec::new() };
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
        for clip in &mut copy.clips {
            clip.id = self.new_id();
        }
        self.tracks.insert(index + 1, copy);
        Some(index + 1)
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

    #[test]
    fn project_roundtrip() {
        let mut p = Project::default();
        p.add_clip(text_clip(0.0, 2.0));
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
    }
}
