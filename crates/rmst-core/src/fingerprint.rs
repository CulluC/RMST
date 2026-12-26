use crate::types::RmstRect;

/// Compact 1-byte-per-pixel grayscale snapshot used to immediately re-baseline
/// watched text-band fingerprints after an OCR commit.
#[derive(Debug, Clone)]
pub struct LumaFrame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl LumaFrame {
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

        let mut data = vec![0u8; w * h];
        for y in 0..h {
            let src_row = &pixels[y * stride..y * stride + w * 4];
            let dst_row = &mut data[y * w..(y + 1) * w];
            for x in 0..w {
                let off = x * 4;
                let b = src_row[off] as u32;
                let g = src_row[off + 1] as u32;
                let r = src_row[off + 2] as u32;
                dst_row[x] = ((77 * r + 150 * g + 29 * b) >> 8) as u8;
            }
        }

        Some(Self {
            width,
            height,
            data,
        })
    }
}

/// Coarse, noise-tolerant brightness grid summary modeled after OverTranslate's FrameFingerprint.
/// Immune to video compression noise, subpixel AA jitter, and slight scene lighting drift.
#[derive(Debug, Clone)]
pub struct FrameFingerprint {
    cells: Vec<u8>,
    mean_luma: u8,
}

pub const CELLS_X: usize = 32;
pub const FULL_AREA_CELLS_Y: usize = 16;
pub const TEXT_BAND_CELLS_Y: usize = 8;
const SAMPLE_STEP: usize = 2;

/// Brightness delta (0..255) required for a single cell to count as changed.
pub const CELL_TOLERANCE: u8 = 16;

/// Percentage of cells (0..100) that must exceed CELL_TOLERANCE for the frame to count as changed.
pub const CHANGED_CELL_PERCENT: u8 = 5;

impl FrameFingerprint {
    pub fn capture(
        pixels: &[u8],
        width: u32,
        height: u32,
        bytes_per_row: u32,
        bands: Option<&[RmstRect]>,
    ) -> Self {
        if width == 0 || height == 0 || bytes_per_row < width.saturating_mul(4) {
            return Self {
                cells: Vec::new(),
                mean_luma: 0,
            };
        }

        let stride = bytes_per_row as usize;
        let w = width as usize;
        let h = height as usize;

        let cells = match bands {
            Some(rects) if !rects.is_empty() => {
                let mut out = Vec::with_capacity(rects.len() * CELLS_X * TEXT_BAND_CELLS_Y);
                for rect in rects {
                    if let Some((x0, y0, rw, rh)) = clip_rect(rect, w, h) {
                        summarise_rect(pixels, stride, x0, y0, rw, rh, CELLS_X, TEXT_BAND_CELLS_Y, &mut out);
                    }
                }
                out
            }
            _ => {
                let mut out = Vec::with_capacity(CELLS_X * FULL_AREA_CELLS_Y);
                summarise_rect(pixels, stride, 0, 0, w, h, CELLS_X, FULL_AREA_CELLS_Y, &mut out);
                out
            }
        };

        let mean_luma = if cells.is_empty() {
            0
        } else {
            let sum: u64 = cells.iter().map(|&c| c as u64).sum();
            (sum / cells.len() as u64).min(255) as u8
        };

        Self { cells, mean_luma }
    }

    pub fn capture_luma(luma: &LumaFrame, bands: Option<&[RmstRect]>) -> Self {
        let w = luma.width as usize;
        let h = luma.height as usize;
        if w == 0 || h == 0 {
            return Self {
                cells: Vec::new(),
                mean_luma: 0,
            };
        }

        let cells = match bands {
            Some(rects) if !rects.is_empty() => {
                let mut out = Vec::with_capacity(rects.len() * CELLS_X * TEXT_BAND_CELLS_Y);
                for rect in rects {
                    if let Some((x0, y0, rw, rh)) = clip_rect(rect, w, h) {
                        summarise_luma_rect(&luma.data, w, x0, y0, rw, rh, CELLS_X, TEXT_BAND_CELLS_Y, &mut out);
                    }
                }
                out
            }
            _ => {
                let mut out = Vec::with_capacity(CELLS_X * FULL_AREA_CELLS_Y);
                summarise_luma_rect(&luma.data, w, 0, 0, w, h, CELLS_X, FULL_AREA_CELLS_Y, &mut out);
                out
            }
        };

        let mean_luma = if cells.is_empty() {
            0
        } else {
            let sum: u64 = cells.iter().map(|&c| c as u64).sum();
            (sum / cells.len() as u64).min(255) as u8
        };

        Self { cells, mean_luma }
    }

    pub fn mean_luma(&self) -> u8 {
        self.mean_luma
    }

    /// Returns the percentage (0..=100) of cells that shifted beyond `CELL_TOLERANCE`.
    pub fn diff_percent(&self, other: &Self) -> u8 {
        if self.cells.len() != other.cells.len() {
            return 100;
        }
        if self.cells.is_empty() {
            return 0;
        }

        let mut moved: usize = 0;
        for (&a, &b) in self.cells.iter().zip(other.cells.iter()) {
            if a.abs_diff(b) > CELL_TOLERANCE {
                moved += 1;
            }
        }
        ((moved * 100) / self.cells.len()).min(100) as u8
    }

    pub fn differs(&self, other: &Self) -> (bool, u8) {
        let pct = self.diff_percent(other);
        (pct >= CHANGED_CELL_PERCENT, pct)
    }
}

fn clip_rect(rect: &RmstRect, frame_w: usize, frame_h: usize) -> Option<(usize, usize, usize, usize)> {
    let x0 = rect.left().floor().max(0.0) as usize;
    let y0 = rect.top().floor().max(0.0) as usize;
    let x1 = (rect.right().ceil().max(0.0) as usize).min(frame_w);
    let y1 = (rect.bottom().ceil().max(0.0) as usize).min(frame_h);
    if x1 <= x0 || y1 <= y0 {
        None
    } else {
        Some((x0, y0, x1 - x0, y1 - y0))
    }
}

#[allow(clippy::too_many_arguments)]
fn summarise_rect(
    pixels: &[u8],
    stride: usize,
    origin_x: usize,
    origin_y: usize,
    rect_w: usize,
    rect_h: usize,
    cells_x: usize,
    cells_y: usize,
    out: &mut Vec<u8>,
) {
    for cy in 0..cells_y {
        let y_start = origin_y + (cy * rect_h) / cells_y;
        let y_end = (origin_y + ((cy + 1) * rect_h) / cells_y).max(y_start + 1);
        for cx in 0..cells_x {
            let x_start = origin_x + (cx * rect_w) / cells_x;
            let x_end = (origin_x + ((cx + 1) * rect_w) / cells_x).max(x_start + 1);

            let mut sum: u64 = 0;
            let mut count: u64 = 0;

            let mut y = y_start;
            while y < y_end {
                let row_start = y * stride;
                if row_start + x_end * 4 > pixels.len() {
                    break;
                }
                let mut x = x_start;
                while x < x_end {
                    let off = row_start + x * 4;
                    let b = pixels[off] as u64;
                    let g = pixels[off + 1] as u64;
                    let r = pixels[off + 2] as u64;
                    sum += (77 * r + 150 * g + 29 * b) >> 8;
                    count += 1;
                    x += SAMPLE_STEP;
                }
                y += SAMPLE_STEP;
            }

            let avg = if count == 0 {
                0
            } else {
                (sum / count).min(255) as u8
            };
            out.push(avg);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn summarise_luma_rect(
    luma: &[u8],
    stride: usize,
    origin_x: usize,
    origin_y: usize,
    rect_w: usize,
    rect_h: usize,
    cells_x: usize,
    cells_y: usize,
    out: &mut Vec<u8>,
) {
    for cy in 0..cells_y {
        let y_start = origin_y + (cy * rect_h) / cells_y;
        let y_end = (origin_y + ((cy + 1) * rect_h) / cells_y).max(y_start + 1);
        for cx in 0..cells_x {
            let x_start = origin_x + (cx * rect_w) / cells_x;
            let x_end = (origin_x + ((cx + 1) * rect_w) / cells_x).max(x_start + 1);

            let mut sum: u64 = 0;
            let mut count: u64 = 0;

            let mut y = y_start;
            while y < y_end {
                let row_start = y * stride;
                if row_start + x_end > luma.len() {
                    break;
                }
                let mut x = x_start;
                while x < x_end {
                    sum += luma[row_start + x] as u64;
                    count += 1;
                    x += SAMPLE_STEP;
                }
                y += SAMPLE_STEP;
            }

            let avg = if count == 0 {
                0
            } else {
                (sum / count).min(255) as u8
            };
            out.push(avg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_small_compression_noise_but_detects_real_change() {
        let w = 128u32;
        let h = 64u32;
        let stride = w * 4;
        let base = vec![100u8; (stride * h) as usize];
        let noisy = vec![110u8; (stride * h) as usize]; // +10 luma < tolerance 16
        let mut subtitle_changed = base.clone();
        // Paint bright subtitle strip covering ~20% of the region.
        for y in 40..54 {
            for x in 10..118 {
                let off = (y * stride + x * 4) as usize;
                subtitle_changed[off] = 245;
                subtitle_changed[off + 1] = 245;
                subtitle_changed[off + 2] = 245;
            }
        }

        let fp_base = FrameFingerprint::capture(&base, w, h, stride, None);
        let fp_noisy = FrameFingerprint::capture(&noisy, w, h, stride, None);
        let fp_sub = FrameFingerprint::capture(&subtitle_changed, w, h, stride, None);

        assert_eq!(fp_base.differs(&fp_noisy), (false, 0));
        let (changed, pct) = fp_base.differs(&fp_sub);
        assert!(changed);
        assert!(pct >= 10);
    }

    #[test]
    fn watches_only_text_bands_ignoring_outside_motion() {
        let w = 128u32;
        let h = 64u32;
        let stride = w * 4;
        let base = vec![40u8; (stride * h) as usize];
        let mut outside_motion = base.clone();
        // Bright flash in top half (outside the bottom subtitle band).
        for y in 0..24 {
            for x in 0..w {
                let off = (y * stride + x * 4) as usize;
                outside_motion[off] = 240;
                outside_motion[off + 1] = 240;
                outside_motion[off + 2] = 240;
            }
        }

        let bands = [RmstRect::new(0.0, 40.0, 128.0, 20.0)];
        let fp1 = FrameFingerprint::capture(&base, w, h, stride, Some(&bands));
        let fp2 = FrameFingerprint::capture(&outside_motion, w, h, stride, Some(&bands));

        assert_eq!(fp1.differs(&fp2), (false, 0));
    }
}
