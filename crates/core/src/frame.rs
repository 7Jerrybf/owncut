//! RGBA 影格（非預乘 alpha）與合成基本運算。

use rayon::prelude::*;

#[derive(Clone, Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// 圖層放到畫布上的方式。
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    /// 圖層中心在畫布上的像素座標。
    pub cx: f64,
    pub cy: f64,
    /// 圖層像素到畫布像素的倍率。
    pub scale: f64,
    /// 高度額外倍率（1.0＝等比例）。
    pub stretch: f64,
    /// 順時針角度。
    pub rotation: f64,
    pub opacity: f64,
    /// 由左至右可見比例。
    pub wipe: f64,
}

impl Frame {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height, data: vec![0; width as usize * height as usize * 4] }
    }

    pub fn filled(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        let mut f = Self::new(width, height);
        // 以整列為平行單位，列內迴圈才能向量化。
        f.data.par_chunks_mut((width as usize * 4).max(4)).for_each(|row| {
            row.chunks_exact_mut(4).for_each(|p| p.copy_from_slice(&rgba));
        });
        f
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [self.data[i], self.data[i + 1], self.data[i + 2], self.data[i + 3]]
    }

    /// 雙線性取樣；以預乘方式混合，避免透明邊緣出現黑邊。超出範圍視為透明。
    #[inline]
    fn sample(&self, x: f64, y: f64) -> [f32; 4] {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = ((x - x0) as f32, (y - y0) as f32);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let mut acc = [0.0f32; 4];
        for (dx, dy, w) in [
            (0, 0, (1.0 - fx) * (1.0 - fy)),
            (1, 0, fx * (1.0 - fy)),
            (0, 1, (1.0 - fx) * fy),
            (1, 1, fx * fy),
        ] {
            let (px, py) = (x0 + dx, y0 + dy);
            if w <= 0.0 || px < 0 || py < 0 || px >= self.width as i64 || py >= self.height as i64 {
                continue;
            }
            let i = (py as usize * self.width as usize + px as usize) * 4;
            let p = &self.data[i..i + 4];
            let a = p[3] as f32 / 255.0 * w;
            acc[0] += p[0] as f32 * a;
            acc[1] += p[1] as f32 * a;
            acc[2] += p[2] as f32 * a;
            acc[3] += a;
        }
        acc
    }

    /// 將 `layer` 依 `place` 疊到自身（畫布，視為不透明）。
    pub fn composite(&mut self, layer: &Frame, place: Placement) {
        let opacity = place.opacity.clamp(0.0, 1.0) as f32;
        if opacity <= 0.0 || place.scale <= 1e-6 || place.stretch <= 1e-6 || place.wipe <= 0.0 || layer.width == 0 || layer.height == 0 {
            return;
        }
        let (sin, cos) = place.rotation.to_radians().sin_cos();
        let (lw, lh) = (layer.width as f64, layer.height as f64);
        // 旋轉後的外接矩形。
        let (hw, hh) = (lw * place.scale / 2.0, lh * place.scale * place.stretch / 2.0);
        let ext_x = (hw * cos).abs() + (hh * sin).abs();
        let ext_y = (hw * sin).abs() + (hh * cos).abs();
        let x_min = ((place.cx - ext_x).floor() - 1.0).max(0.0) as usize;
        let x_max = ((place.cx + ext_x).ceil() + 1.0).clamp(0.0, self.width as f64) as usize;
        let y_min = ((place.cy - ext_y).floor() - 1.0).max(0.0) as usize;
        let y_max = ((place.cy + ext_y).ceil() + 1.0).clamp(0.0, self.height as f64) as usize;
        if x_min >= x_max || y_min >= y_max {
            return;
        }

        let stride = self.width as usize * 4;
        let rows = &mut self.data[y_min * stride..y_max * stride];

        // 常見情況：不旋轉、不縮放、整數對齊，直接逐像素混合。
        let left = place.cx - lw / 2.0;
        let top = place.cy - lh / 2.0;
        let aligned = place.rotation == 0.0
            && (place.scale - 1.0).abs() < 1e-9
            && (place.stretch - 1.0).abs() < 1e-9
            && (left - left.round()).abs() < 1e-6
            && (top - top.round()).abs() < 1e-6;
        if aligned {
            let (left, top) = (left.round() as i64, top.round() as i64);
            let visible = (left + (lw * place.wipe.min(1.0)).round() as i64).max(0) as usize;
            let x0 = left.max(0) as usize;
            let x1 = x_max.min(visible).min((left + layer.width as i64).max(0) as usize);
            rows.par_chunks_mut(stride).enumerate().for_each(|(i, row)| {
                let sy = (y_min + i) as i64 - top;
                if sy < 0 || sy >= layer.height as i64 || x0 >= x1 {
                    return;
                }
                let sx = (x0 as i64 - left) as usize;
                let src_start = (sy as usize * layer.width as usize + sx) * 4;
                let src = &layer.data[src_start..src_start + (x1 - x0) * 4];
                let dst = &mut row[x0 * 4..x1 * 4];
                let op = (opacity * 256.0) as u32;
                for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                    let a = (s[3] as u32 * op) >> 8;
                    if a >= 255 {
                        d[..3].copy_from_slice(&s[..3]);
                    } else if a > 0 {
                        for c in 0..3 {
                            d[c] = ((s[c] as u32 * a + d[c] as u32 * (255 - a) + 127) / 255) as u8;
                        }
                    }
                }
            });
            return;
        }

        let (inv, inv_y) = (1.0 / place.scale, 1.0 / (place.scale * place.stretch));
        let wipe_x = lw * place.wipe.min(1.0);
        rows.par_chunks_mut(stride).enumerate().for_each(|(i, row)| {
            let ry = (y_min + i) as f64 + 0.5 - place.cy;
            for x in x_min..x_max {
                let rx = x as f64 + 0.5 - place.cx;
                // 反向旋轉回圖層座標。
                let lx = (rx * cos + ry * sin) * inv + lw / 2.0;
                let ly = (-rx * sin + ry * cos) * inv_y + lh / 2.0;
                if lx < -0.5 || ly < -0.5 || lx > lw + 0.5 || ly > lh + 0.5 || lx > wipe_x {
                    continue;
                }
                let s = layer.sample(lx - 0.5, ly - 0.5);
                let a = s[3] * opacity;
                if a <= 0.001 {
                    continue;
                }
                let d = &mut row[x * 4..x * 4 + 3];
                for c in 0..3 {
                    // s[c] 已預乘 alpha。
                    d[c] = (s[c] * opacity + d[c] as f32 * (1.0 - a) + 0.5).min(255.0) as u8;
                }
            }
        });
    }

    /// 三次方框模糊近似高斯模糊。
    pub fn blur(&mut self, radius: usize) {
        let radius = radius.min(200);
        if radius == 0 || self.data.is_empty() {
            return;
        }
        let (w, h) = (self.width as usize, self.height as usize);
        premultiply(&mut self.data);
        let mut tmp = vec![0u8; self.data.len()];
        let r = (radius / 2).max(1);
        for _ in 0..3 {
            // 水平模糊後轉置，重複一次即完成垂直方向。
            box_blur_transpose(&self.data, &mut tmp, w, h, r);
            box_blur_transpose(&tmp, &mut self.data, h, w, r);
        }
        unpremultiply(&mut self.data);
    }
}

fn premultiply(data: &mut [u8]) {
    data.par_chunks_mut(4).for_each(|p| {
        let a = p[3] as u32;
        if a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    });
}

fn unpremultiply(data: &mut [u8]) {
    data.par_chunks_mut(4).for_each(|p| {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    });
}

/// 對 `src`（w×h）做水平方框模糊，輸出為轉置後的 h×w。邊緣以最近像素延伸。
fn box_blur_transpose(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let mut lines = vec![0u8; src.len()];
    lines.par_chunks_mut(w * 4).zip(src.par_chunks(w * 4)).take(h).for_each(|(out, row)| {
        let n = (2 * r + 1) as u32;
        let at = |i: isize, c: usize| row[(i.clamp(0, w as isize - 1) as usize) * 4 + c] as u32;
        let mut sum = [0u32; 4];
        for c in 0..4 {
            for i in -(r as isize)..=r as isize {
                sum[c] += at(i, c);
            }
        }
        for x in 0..w {
            for c in 0..4 {
                out[x * 4 + c] = ((sum[c] + n / 2) / n) as u8;
                sum[c] += at(x as isize + r as isize + 1, c);
                sum[c] -= at(x as isize - r as isize, c);
            }
        }
    });
    dst.par_chunks_mut(h * 4).enumerate().for_each(|(x, col)| {
        for y in 0..h {
            col[y * 4..y * 4 + 4].copy_from_slice(&lines[(y * w + x) * 4..(y * w + x) * 4 + 4]);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(cx: f64, cy: f64) -> Placement {
        Placement { cx, cy, scale: 1.0, stretch: 1.0, rotation: 0.0, opacity: 1.0, wipe: 1.0 }
    }

    #[test]
    fn composite_centers_layer() {
        let mut canvas = Frame::filled(8, 8, [0, 0, 0, 255]);
        canvas.composite(&Frame::filled(2, 2, [255, 0, 0, 255]), place(4.0, 4.0));
        assert_eq!(canvas.pixel(3, 3), [255, 0, 0, 255]);
        assert_eq!(canvas.pixel(4, 4), [255, 0, 0, 255]);
        assert_eq!(canvas.pixel(2, 2), [0, 0, 0, 255]);
    }

    #[test]
    fn composite_offscreen_and_rotated_do_not_panic() {
        let mut canvas = Frame::filled(8, 8, [0, 0, 0, 255]);
        let layer = Frame::filled(4, 4, [0, 255, 0, 255]);
        canvas.composite(&layer, place(-100.0, 3.0));
        canvas.composite(&layer, place(100.0, 100.0));
        canvas.composite(&layer, Placement { rotation: 45.0, scale: 3.0, ..place(0.0, 0.0) });
        assert_eq!(canvas.pixel(0, 0), [0, 255, 0, 255]);
    }

    #[test]
    fn blur_preserves_flat_color() {
        let mut f = Frame::filled(10, 7, [100, 150, 200, 255]);
        f.blur(5);
        assert_eq!(f.pixel(0, 0), [100, 150, 200, 255]);
        assert_eq!(f.pixel(9, 6), [100, 150, 200, 255]);
    }
}
