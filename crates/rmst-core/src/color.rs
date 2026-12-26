use std::collections::HashMap;

use crate::types::{RmstColor, RmstRect};

/// Compact RGB snapshot (3 bytes/px) kept for the frame currently undergoing OCR
/// so we can sample accurate background colors behind each detected text block.
#[derive(Debug, Clone)]
pub struct RgbFrame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl RgbFrame {
    pub fn from_bgra(pixels: &[u8], width: u32, height: u32, bytes_per_row: u32) -> Option<Self> {
        let w = width as usize;
        let h = height as usize;
        let stride = bytes_per_row as usize;
        if w == 0 || h == 0 || stride < w.saturating_mul(4) {
            return None;
        }
        if pixels.len() < (h - 1).saturating_mul(stride) + w * 4 {
            return None;
        }

        let mut data = vec![0u8; w * h * 3];
        for y in 0..h {
            let src_row = &pixels[y * stride..y * stride + w * 4];
            let dst_row = &mut data[y * w * 3..(y + 1) * w * 3];
            for x in 0..w {
                let s = x * 4;
                let d = x * 3;
                dst_row[d] = src_row[s + 2]; // R
                dst_row[d + 1] = src_row[s + 1]; // G
                dst_row[d + 2] = src_row[s]; // B
            }
        }

        Some(Self {
            width,
            height,
            data,
        })
    }

    #[inline]
    fn pixel(&self, x: i32, y: i32) -> (u8, u8, u8) {
        let cx = x.clamp(0, self.width as i32 - 1) as usize;
        let cy = y.clamp(0, self.height as i32 - 1) as usize;
        let off = (cy * self.width as usize + cx) * 3;
        (self.data[off], self.data[off + 1], self.data[off + 2])
    }

    /// Samples the dominant background color around `rect` using quantized RGB bucket voting
    /// (immune to text strokes and thin bubble outlines), then chooses a high-contrast WCAG text color.
    pub fn sample_block_colors(&self, rect: &RmstRect) -> (RmstColor, RmstColor) {
        if self.width < 4 || self.height < 4 || !rect.is_valid() {
            return (RmstColor::DARK_BG, RmstColor::LIGHT_TEXT);
        }

        let max_x = self.width as i32 - 1;
        let max_y = self.height as i32 - 1;
        let x0 = (rect.left().floor() as i32).clamp(0, max_x);
        let x1 = (rect.right().ceil() as i32).clamp(0, max_x);
        let y0 = (rect.top().floor() as i32).clamp(0, max_y);
        let y1 = (rect.bottom().ceil() as i32).clamp(0, max_y);

        // Quantized 16-level per-channel bucket -> (count, sum_r, sum_g, sum_b).
        let mut buckets: HashMap<u16, (u32, u64, u64, u64)> = HashMap::new();
        let mut vote = |x: i32, y: i32| {
            let (r, g, b) = self.pixel(x, y);
            let key = (((r >> 4) as u16) << 8) | (((g >> 4) as u16) << 4) | ((b >> 4) as u16);
            let entry = buckets.entry(key).or_insert((0, 0, 0, 0));
            entry.0 += 1;
            entry.1 += r as u64;
            entry.2 += g as u64;
            entry.3 += b as u64;
        };

        let step_x = ((x1 - x0) / 36).max(1);
        let step_y = ((y1 - y0) / 24).max(1);

        // Sample perimeter ring 2px and 4px outside the text box (avoids glyph ink inside the box).
        for offset in [2i32, 4i32] {
            let ty = (y0 - offset).clamp(0, max_y);
            let by = (y1 + offset).clamp(0, max_y);
            let mut x = x0;
            while x <= x1 {
                vote(x, ty);
                vote(x, by);
                x += step_x;
            }

            let lx = (x0 - offset).clamp(0, max_x);
            let rx = (x1 + offset).clamp(0, max_x);
            let mut y = y0;
            while y <= y1 {
                vote(lx, y);
                vote(rx, y);
                y += step_y;
            }
        }

        // Also sample sparse interior grid points (weight = 1) so if a block fills the entire
        // capture crop, the dominant background paper/box still wins over thin glyph strokes.
        let inner_step_x = ((x1 - x0) / 16).max(2);
        let inner_step_y = ((y1 - y0) / 10).max(2);
        let mut y = y0 + 1;
        while y < y1 {
            let mut x = x0 + 1;
            while x < x1 {
                vote(x, y);
                x += inner_step_x;
            }
            y += inner_step_y;
        }

        let Some(&(count, sr, sg, sb)) = buckets.values().max_by_key(|v| v.0) else {
            return (RmstColor::DARK_BG, RmstColor::LIGHT_TEXT);
        };
        if count == 0 {
            return (RmstColor::DARK_BG, RmstColor::LIGHT_TEXT);
        }

        let bg = RmstColor::rgba(
            (sr / count as u64).min(255) as u8,
            (sg / count as u64).min(255) as u8,
            (sb / count as u64).min(255) as u8,
            245,
        );
        let text = pick_wcag_text_color(bg);
        (bg, text)
    }
}

/// Picks crisp dark or light text maximizing WCAG 2.1 contrast ratio against `bg`.
pub fn pick_wcag_text_color(bg: RmstColor) -> RmstColor {
    let dark_ratio = contrast_ratio(bg, RmstColor::DARK_TEXT);
    let light_ratio = contrast_ratio(bg, RmstColor::LIGHT_TEXT);
    if dark_ratio >= light_ratio {
        RmstColor::DARK_TEXT
    } else {
        RmstColor::LIGHT_TEXT
    }
}

pub fn contrast_ratio(a: RmstColor, b: RmstColor) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn relative_luminance(c: RmstColor) -> f32 {
    fn channel(v: u8) -> f32 {
        let s = v as f32 / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_dark_text_on_white_bubble_and_light_text_on_dark_subtitle() {
        let white_bg = RmstColor::rgba(252, 252, 250, 245);
        assert_eq!(pick_wcag_text_color(white_bg), RmstColor::DARK_TEXT);
        assert!(contrast_ratio(white_bg, RmstColor::DARK_TEXT) > 15.0);

        let dark_bg = RmstColor::rgba(18, 22, 28, 245);
        assert_eq!(pick_wcag_text_color(dark_bg), RmstColor::LIGHT_TEXT);
        assert!(contrast_ratio(dark_bg, RmstColor::LIGHT_TEXT) > 14.0);
    }

    #[test]
    fn samples_white_bubble_background_ignoring_black_text_strokes() {
        let w = 100u32;
        let h = 60u32;
        let mut bgra = vec![250u8; (w * h * 4) as usize];
        // Draw sparse black text strokes inside (20..80, 20..40).
        for y in 22..38 {
            for x in (22..78).step_by(5) {
                let off = ((y * w + x) * 4) as usize;
                bgra[off] = 10;
                bgra[off + 1] = 10;
                bgra[off + 2] = 10;
            }
        }

        let frame = RgbFrame::from_bgra(&bgra, w, h, w * 4).unwrap();
        let (bg, text) = frame.sample_block_colors(&RmstRect::new(20.0, 20.0, 60.0, 20.0));
        assert!(bg.r >= 240 && bg.g >= 240 && bg.b >= 240);
        assert_eq!(text, RmstColor::DARK_TEXT);
    }
}
