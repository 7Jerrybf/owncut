//! 標題與字幕的文字點陣化（支援中文、外框、陰影、底色）。

use crate::frame::Frame;
use crate::project::TextStyle;
use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use anyhow::{Context, Result};
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// 系統中可用的中文字型（依優先順序）。
pub fn system_fonts() -> Vec<PathBuf> {
    [
        "C:\\Windows\\Fonts\\msjh.ttc",
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\mingliu.ttc",
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "C:\\Windows\\Fonts\\seguisym.ttf",
        "C:\\Windows\\Fonts\\arial.ttf",
        "/System/Library/Fonts/PingFang.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ]
    .iter()
    .map(PathBuf::from)
    .filter(|p| p.exists())
    .collect()
}

fn load_font(path: &Path) -> Result<Arc<FontVec>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<FontVec>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(f) = cache.lock().unwrap().get(path) {
        return Ok(f.clone());
    }
    let data = std::fs::read(path).with_context(|| format!("無法讀取字型 {}", path.display()))?;
    let font = Arc::new(FontVec::try_from_vec_and_index(data, 0).context("字型格式不支援")?);
    cache.lock().unwrap().insert(path.to_path_buf(), font.clone());
    Ok(font)
}

/// 主要字型加上缺字時的備援。
fn font_chain(custom: Option<&Path>) -> Result<Vec<Arc<FontVec>>> {
    let mut chain = Vec::new();
    if let Some(p) = custom {
        if let Ok(f) = load_font(p) {
            chain.push(f);
        }
    }
    chain.extend(system_fonts().iter().filter_map(|p| load_font(p).ok()));
    if chain.is_empty() {
        anyhow::bail!("找不到任何可用字型，請在文字屬性指定字型檔");
    }
    Ok(chain)
}

struct Placed {
    font: usize,
    glyph: ab_glyph::Glyph,
}

/// 斷行：超過寬度時在空白處換行，中日文可在任意字換行。
fn wrap(line: &str, max_width: f32, advance: impl Fn(char) -> f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut width = 0.0;
    for ch in line.chars() {
        let a = advance(ch);
        if width + a > max_width && !current.is_empty() {
            // 英文單字盡量不拆開。
            match current.rfind(' ') {
                Some(i) if ch.is_ascii_alphanumeric() && i > 0 => {
                    let rest = current.split_off(i + 1);
                    lines.push(current.trim_end().to_string());
                    current = rest;
                }
                _ => {
                    lines.push(current.trim_end().to_string());
                    current = String::new();
                }
            }
            width = current.chars().map(&advance).sum();
        }
        if current.is_empty() && ch == ' ' {
            continue;
        }
        current.push(ch);
        width += a;
    }
    lines.push(current);
    lines
}

/// 以圓形範圍做遮罩膨脹，用於外框與粗體。
fn dilate(mask: &[u8], w: usize, h: usize, radius: f32) -> Vec<u8> {
    if radius <= 0.0 {
        return mask.to_vec();
    }
    let r = radius.ceil() as isize;
    let offsets: Vec<(isize, isize, f32)> = (-r..=r)
        .flat_map(|dy| (-r..=r).map(move |dx| (dx, dy)))
        .filter_map(|(dx, dy)| {
            let weight = (radius + 0.5 - ((dx * dx + dy * dy) as f32).sqrt()).clamp(0.0, 1.0);
            (weight > 0.0).then_some((dx, dy, weight))
        })
        .collect();
    let mut out = vec![0u8; mask.len()];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, out_px) in row.iter_mut().enumerate() {
            let mut best = mask[y * w + x] as f32;
            for &(dx, dy, weight) in &offsets {
                if best >= 255.0 {
                    break;
                }
                let (sx, sy) = (x as isize + dx, y as isize + dy);
                if sx >= 0 && sy >= 0 && (sx as usize) < w && (sy as usize) < h {
                    best = best.max(mask[sy as usize * w + sx as usize] as f32 * weight);
                }
            }
            *out_px = best as u8;
        }
    });
    out
}

/// 把單色遮罩以 source-over 疊到非預乘影格。
fn paint(frame: &mut Frame, mask: &[u8], color: [u8; 4], offset: usize) {
    let w = frame.width as usize;
    let h = frame.height as usize;
    frame.data.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        if y < offset || y >= h {
            return;
        }
        for x in offset..w {
            let m = mask[(y - offset) * w + (x - offset)];
            if m == 0 {
                continue;
            }
            let sa = m as f32 / 255.0 * color[3] as f32 / 255.0;
            let p = &mut row[x * 4..x * 4 + 4];
            let da = p[3] as f32 / 255.0;
            let oa = sa + da * (1.0 - sa);
            if oa <= 0.0 {
                continue;
            }
            for c in 0..3 {
                p[c] = ((color[c] as f32 * sa + p[c] as f32 * da * (1.0 - sa)) / oa + 0.5) as u8;
            }
            p[3] = (oa * 255.0 + 0.5) as u8;
        }
    });
}

/// 依畫布尺寸繪製文字，回傳剛好包住文字的透明影格。
/// `reveal` 為打字機動畫顯示比例；版面以完整文字計算，不會跳動。
pub fn render(style: &TextStyle, canvas_w: u32, canvas_h: u32, reveal: f64) -> Result<Frame> {
    let fonts = font_chain(style.font.as_deref())?;
    let short = canvas_w.min(canvas_h) as f32;
    let px = (style.size.clamp(0.005, 1.0) as f32 * short).max(4.0);
    let scale = PxScale::from(px * 1.25);

    let font_for = |ch: char| fonts.iter().position(|f| f.glyph_id(ch).0 != 0).unwrap_or(0);
    let advance = |ch: char| {
        let f = fonts[font_for(ch)].as_scaled(scale);
        f.h_advance(f.glyph_id(ch))
    };

    let max_width = canvas_w as f32 * 0.92;
    let lines: Vec<String> = style.text.lines().flat_map(|l| wrap(l, max_width, advance)).take(64).collect();
    let widths: Vec<f32> = lines.iter().map(|l| l.chars().map(advance).sum()).collect();
    let block_w = widths.iter().copied().fold(1.0, f32::max);

    let primary = fonts[0].as_scaled(scale);
    let line_h = (primary.ascent() - primary.descent() + primary.line_gap()).max(px) * 1.05;
    let block_h = line_h * lines.len().max(1) as f32;

    let outline = (style.outline.clamp(0.0, 0.3) as f32 * px).min(24.0);
    let bold = if style.bold { px * 0.018 } else { 0.0 };
    let shadow = if style.shadow { (px * 0.07).ceil() as usize } else { 0 };
    let pad_x = (px * 0.35 + outline + shadow as f32).ceil();
    let pad_y = (px * 0.15 + outline + shadow as f32).ceil();
    let w = ((block_w + pad_x * 2.0).ceil() as u32).min(8192);
    let h = ((block_h + pad_y * 2.0).ceil() as u32).min(8192);

    let total: usize = lines.iter().map(|l| l.chars().count()).sum();
    let mut remaining = (total as f64 * reveal.clamp(0.0, 1.0)).round() as usize;

    let mut placed = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let mut x = pad_x
            + match style.align {
                0 => 0.0,
                2 => block_w - widths[i],
                _ => (block_w - widths[i]) / 2.0,
            };
        let baseline = pad_y + line_h * i as f32 + primary.ascent();
        for ch in line.chars() {
            if remaining == 0 {
                break;
            }
            remaining -= 1;
            let font = font_for(ch);
            let id = fonts[font].glyph_id(ch);
            placed.push(Placed { font, glyph: id.with_scale_and_position(scale, point(x, baseline)) });
            x += advance(ch);
        }
    }

    let (wu, hu) = (w as usize, h as usize);
    let mut mask = vec![0u8; wu * hu];
    for p in placed {
        if let Some(outlined) = fonts[p.font].outline_glyph(p.glyph) {
            let b = outlined.px_bounds();
            outlined.draw(|gx, gy, c| {
                let x = b.min.x as i64 + gx as i64;
                let y = b.min.y as i64 + gy as i64;
                if x >= 0 && y >= 0 && (x as usize) < wu && (y as usize) < hu {
                    let m = &mut mask[y as usize * wu + x as usize];
                    *m = (*m).max((c.clamp(0.0, 1.0) * 255.0) as u8);
                }
            });
        }
    }
    let fill = dilate(&mask, wu, hu, bold);
    let border = if outline > 0.0 { Some(dilate(&fill, wu, hu, outline)) } else { None };

    let mut frame = match style.background {
        Some(bg) if !style.text.is_empty() => Frame::filled(w, h, bg),
        _ => Frame::new(w, h),
    };
    if shadow > 0 {
        paint(&mut frame, border.as_deref().unwrap_or(&fill), [0, 0, 0, 150], shadow);
    }
    if let Some(border) = &border {
        paint(&mut frame, border, style.outline_color, 0);
    }
    paint(&mut frame, &fill, style.color, 0);
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_cjk_and_words() {
        let w = |_: char| 1.0;
        assert_eq!(wrap("一二三四五", 2.0, w), vec!["一二", "三四", "五"]);
        assert_eq!(wrap("hello world", 8.0, w), vec!["hello", "world"]);
    }

    #[test]
    fn renders_chinese_text() {
        if system_fonts().is_empty() {
            return;
        }
        let frame = render(&TextStyle::default(), 640, 360, 1.0).unwrap();
        assert!(frame.data.chunks(4).any(|p| p[3] == 255 && p[0] == 255));
        let hidden = render(&TextStyle::default(), 640, 360, 0.0).unwrap();
        assert_eq!((hidden.width, hidden.height), (frame.width, frame.height));
        assert!(hidden.data.chunks(4).all(|p| p[3] == 0));
    }
}
