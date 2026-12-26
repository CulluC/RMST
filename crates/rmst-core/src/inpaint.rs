use std::cmp::Ordering;
use std::collections::BinaryHeap;

use crate::color::{pick_wcag_text_color, RgbFrame};
use crate::types::{RmstColor, RmstRect};

/// A repaired, blurred, edge-feathered RGBA8888 patch backing one translated block.
/// Rendered directly underneath the translated text so the patch blends seamlessly
/// into gradients, game scenes, videos, and manga artwork without hard rectangular borders.
#[derive(Debug, Clone)]
pub struct RepairedPatch {
    pub bounds: RmstRect,
    pub width: u32,
    pub height: u32,
    /// Premultiplied/straight RGBA8888 bytes (`width * height * 4`).
    pub rgba: Vec<u8>,
    pub text_color: RmstColor,
}

#[derive(Clone, Copy)]
struct HeapNode {
    time: f32,
    seq: u32,
    x: i32,
    y: i32,
}

impl PartialEq for HeapNode {
    fn eq(&self, other: &Self) -> bool {
        self.time == other.time && self.seq == other.seq
    }
}
impl Eq for HeapNode {}

impl PartialOrd for HeapNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for HeapNode {
    fn cmp(&self, other: &Self) -> Ordering {
        // Min-heap by arrival time, tie-break by insertion order.
        other
            .time
            .total_cmp(&self.time)
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

/// Generates a natural repaired RGBA patch for `block_rect`:
/// 1. Crops a padded region (including feather margin) around the block.
/// 2. Builds a text-stroke ink mask inside the block by comparing against the sampled local background,
///    then dilates the mask by 2px to cover anti-aliased fringes and thin outlines.
/// 3. Runs Fast-Marching distance-weighted inpainting from known border pixels inward.
/// 4. Applies a gentle separable box blur + slight background wash to settle busy details.
/// 5. Applies a smooth alpha feather ramp along the outer edges so no rectangular seam is visible.
pub fn build_repaired_patch(
    frame: &RgbFrame,
    block_rect: &RmstRect,
    glyph_height: f32,
    bg_color: RmstColor,
) -> Option<RepairedPatch> {
    if frame.width < 8 || frame.height < 8 || !block_rect.is_valid() {
        return None;
    }

    let feather = (glyph_height * 0.30).clamp(4.0, 12.0).round() as i32;
    let inner_pad = (glyph_height * 0.14).clamp(2.0, 6.0).round() as i32;
    let total_pad = feather + inner_pad;

    let fw = frame.width as i32;
    let fh = frame.height as i32;

    let x0 = (block_rect.left().floor() as i32 - total_pad).clamp(0, fw - 1);
    let y0 = (block_rect.top().floor() as i32 - total_pad).clamp(0, fh - 1);
    let x1 = (block_rect.right().ceil() as i32 + total_pad).clamp(x0 + 1, fw);
    let y1 = (block_rect.bottom().ceil() as i32 + total_pad).clamp(y0 + 1, fh);

    let cw = (x1 - x0) as usize;
    let ch = (y1 - y0) as usize;
    if cw < 4 || ch < 4 || cw * ch > 900_000 {
        return None;
    }

    // 1. Copy RGB crop out of frame.
    let mut rgb = vec![0u8; cw * ch * 3];
    for y in 0..ch {
        let sy = (y0 as usize) + y;
        let src_start = (sy * (frame.width as usize) + (x0 as usize)) * 3;
        let dst_start = y * cw * 3;
        rgb[dst_start..dst_start + cw * 3]
            .copy_from_slice(&frame.data[src_start..src_start + cw * 3]);
    }

    // 2. Build text-ink mask strictly within the inner block box (leaving the outer ring known).
    let bx0 = ((block_rect.left().floor() as i32 - inner_pad) - x0).clamp(1, (cw as i32 - 2).max(1)) as usize;
    let by0 = ((block_rect.top().floor() as i32 - inner_pad) - y0).clamp(1, (ch as i32 - 2).max(1)) as usize;
    let bx1 = ((block_rect.right().ceil() as i32 + inner_pad) - x0).clamp(bx0 as i32 + 1, (cw as i32 - 1).max(1)) as usize;
    let by1 = ((block_rect.bottom().ceil() as i32 + inner_pad) - y0).clamp(by0 as i32 + 1, (ch as i32 - 1).max(1)) as usize;

    let raw_mask = build_text_mask(&rgb, cw, ch, bx0, by0, bx1, by1, bg_color);
    let mask = dilate_mask(&raw_mask, cw, ch, 2);

    // 3. Fast-Marching inpainting over masked pixels.
    let inpaint_radius = (glyph_height * 0.20).clamp(3.0, 6.0).round() as i32;
    let mut repaired = inpaint_fmm(&rgb, &mask, cw, ch, inpaint_radius);

    // 4. Determine whether the surrounding region is flat/drawn or textured/photographic.
    // On flat surfaces (like white comic bubbles), blurring a uniform surface preserves it cleanly;
    // on busy game/video scenes, a light blur + subtle background wash prevents visual clutter.
    let blur_radius = (glyph_height * 0.14).clamp(1.0, 4.0).round() as usize;
    if blur_radius >= 1 {
        repaired = separable_box_blur(&repaired, cw, ch, blur_radius);
    }

    // Gentle wash (20% toward sampled background) settles remaining faint smudges.
    for px in repaired.chunks_exact_mut(3) {
        px[0] = ((px[0] as u32 * 80 + bg_color.r as u32 * 20) / 100) as u8;
        px[1] = ((px[1] as u32 * 80 + bg_color.g as u32 * 20) / 100) as u8;
        px[2] = ((px[2] as u32 * 80 + bg_color.b as u32 * 20) / 100) as u8;
    }

    // Compute average color of the repaired interior to pick optimal WCAG text color.
    let mut sr: u64 = 0;
    let mut sg: u64 = 0;
    let mut sb: u64 = 0;
    let mut sc: u64 = 0;
    for y in by0..by1 {
        for x in bx0..bx1 {
            let o = (y * cw + x) * 3;
            sr += repaired[o] as u64;
            sg += repaired[o + 1] as u64;
            sb += repaired[o + 2] as u64;
            sc += 1;
        }
    }
    let avg_plate = if sc > 0 {
        RmstColor::rgba(
            (sr / sc).min(255) as u8,
            (sg / sc).min(255) as u8,
            (sb / sc).min(255) as u8,
            255,
        )
    } else {
        bg_color
    };
    let text_color = pick_wcag_text_color(avg_plate);

    // 5. Pack RGBA8888 with smooth outer edge alpha feathering.
    let feather_f = feather.max(1) as f32;
    let mut rgba = vec![0u8; cw * ch * 4];
    for y in 0..ch {
        let dy_edge = y.min(ch - 1 - y) as f32;
        let ay = smoothstep(0.0, feather_f, dy_edge);
        for x in 0..cw {
            let dx_edge = x.min(cw - 1 - x) as f32;
            let ax = smoothstep(0.0, feather_f, dx_edge);
            let alpha = (ax * ay * 255.0).round().clamp(0.0, 255.0) as u8;

            let src = (y * cw + x) * 3;
            let dst = (y * cw + x) * 4;
            // Premultiplied RGBA for clean CoreGraphics rendering (kCGImageAlphaPremultipliedLast).
            let a_u32 = alpha as u32;
            rgba[dst] = ((repaired[src] as u32 * a_u32 + 127) / 255) as u8;
            rgba[dst + 1] = ((repaired[src + 1] as u32 * a_u32 + 127) / 255) as u8;
            rgba[dst + 2] = ((repaired[src + 2] as u32 * a_u32 + 127) / 255) as u8;
            rgba[dst + 3] = alpha;
        }
    }

    Some(RepairedPatch {
        bounds: RmstRect::new(x0 as f32, y0 as f32, cw as f32, ch as f32),
        width: cw as u32,
        height: ch as u32,
        rgba,
        text_color,
    })
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Identifies text strokes + outlines inside `[bx0..bx1, by0..by1]` by distance from local background
/// and local edge contrast. Never masks the outer ring so FMM always has clean boundary pixels.
fn build_text_mask(
    rgb: &[u8],
    cw: usize,
    ch: usize,
    bx0: usize,
    by0: usize,
    bx1: usize,
    by1: usize,
    bg: RmstColor,
) -> Vec<u8> {
    let mut mask = vec![0u8; cw * ch];
    let bg_r = bg.r as i32;
    let bg_g = bg.g as i32;
    let bg_b = bg.b as i32;

    // Estimate per-row background from left/right outer margin pixels so vertical gradients
    // (common in game dialogue boxes and UI headers) don't get falsely masked as text.
    let mut row_bg = vec![(bg_r, bg_g, bg_b); ch];
    for y in by0..by1 {
        let lx = bx0.saturating_sub(2);
        let rx = (bx1 + 1).min(cw - 1);
        let lo = (y * cw + lx) * 3;
        let ro = (y * cw + rx) * 3;
        let mr = (rgb[lo] as i32 + rgb[ro] as i32) / 2;
        let mg = (rgb[lo + 1] as i32 + rgb[ro + 1] as i32) / 2;
        let mb = (rgb[lo + 2] as i32 + rgb[ro + 2] as i32) / 2;
        // Blend row-margin color with global sampled bg to remain resilient if one edge hits art.
        let dist_global = (mr - bg_r).abs() + (mg - bg_g).abs() + (mb - bg_b).abs();
        if dist_global < 120 {
            row_bg[y] = (mr, mg, mb);
        }
    }

    let mut masked_count = 0usize;
    let area = (bx1 - bx0) * (by1 - by0);

    for y in by0..by1 {
        let (rr, rg, rb) = row_bg[y];
        for x in bx0..bx1 {
            let o = (y * cw + x) * 3;
            let dr = (rgb[o] as i32 - rr).abs();
            let dg = (rgb[o + 1] as i32 - rg).abs();
            let db = (rgb[o + 2] as i32 - rb).abs();
            let diff = dr.max(dg).max(db);
            let l1 = dr + dg + db;

            if diff >= 28 || l1 >= 68 {
                mask[y * cw + x] = 1;
                masked_count += 1;
            }
        }
    }

    // Safety guard: if background is extremely busy (>82% masked), still mask the interior cleanly
    // so FMM fills from the clean outer perimeter instead of leaving legible text fragments.
    if area > 0 && masked_count * 100 / area > 82 {
        for y in by0..by1 {
            for x in bx0..bx1 {
                mask[y * cw + x] = 1;
            }
        }
    }

    mask
}

fn dilate_mask(src: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
    // Separable horizontal then vertical dilation (keeps outer 1px border unmasked for FMM).
    let mut tmp = vec![0u8; w * h];
    for y in 1..h.saturating_sub(1) {
        let row = y * w;
        for x in 1..w.saturating_sub(1) {
            let x0 = x.saturating_sub(radius).max(1);
            let x1 = (x + radius).min(w - 2);
            let mut hit = 0u8;
            for kx in x0..=x1 {
                if src[row + kx] != 0 {
                    hit = 1;
                    break;
                }
            }
            tmp[row + x] = hit;
        }
    }

    let mut dst = vec![0u8; w * h];
    for y in 1..h.saturating_sub(1) {
        let y0 = y.saturating_sub(radius).max(1);
        let y1 = (y + radius).min(h - 2);
        for x in 1..w.saturating_sub(1) {
            let mut hit = 0u8;
            for ky in y0..=y1 {
                if tmp[ky * w + x] != 0 {
                    hit = 1;
                    break;
                }
            }
            dst[y * w + x] = hit;
        }
    }
    dst
}

/// Fast-Marching Method (Telea-style distance & directional-weighted inpainting).
/// Marches inward from the known narrow band surrounding every hole, reconstructing
/// smooth gradients and flat paper seamlessly with zero external C/OpenCV dependencies.
fn inpaint_fmm(src: &[u8], mask: &[u8], w: usize, h: usize, radius: i32) -> Vec<u8> {
    const KNOWN: u8 = 0;
    const BAND: u8 = 1;
    const INSIDE: u8 = 2;

    let mut out = src.to_vec();
    let total = w * h;
    let mut state = vec![KNOWN; total];
    let mut dist = vec![1.0e6f32; total];

    let mut has_hole = false;
    for i in 0..total {
        if mask[i] != 0 {
            state[i] = INSIDE;
            has_hole = true;
        }
    }
    if !has_hole {
        return out;
    }

    let mut heap = BinaryHeap::new();
    let mut seq = 0u32;

    // Seed narrow band: INSIDE pixels 4-adjacent to at least one KNOWN pixel.
    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            if state[idx] != INSIDE {
                continue;
            }
            let touches_known = (x > 0 && state[idx - 1] == KNOWN)
                || (x + 1 < w && state[idx + 1] == KNOWN)
                || (y > 0 && state[idx - w] == KNOWN)
                || (y + 1 < h && state[idx + w] == KNOWN);
            if touches_known {
                state[idx] = BAND;
                dist[idx] = 0.0;
                heap.push(HeapNode {
                    time: 0.0,
                    seq,
                    x: x as i32,
                    y: y as i32,
                });
                seq += 1;
            }
        }
    }

    let r2 = radius * radius;
    let wi = w as i32;
    let hi = h as i32;

    while let Some(node) = heap.pop() {
        let idx = (node.y as usize) * w + (node.x as usize);
        if state[idx] == KNOWN {
            continue;
        }

        // Reconstruct pixel from KNOWN neighbors within `radius`, weighted by inverse distance^2
        // and level-set proximity.
        let mut sum_r = 0.0f32;
        let mut sum_g = 0.0f32;
        let mut sum_b = 0.0f32;
        let mut sum_w = 0.0f32;

        let ky0 = (node.y - radius).max(0);
        let ky1 = (node.y + radius).min(hi - 1);
        let kx0 = (node.x - radius).max(0);
        let kx1 = (node.x + radius).min(wi - 1);

        for ky in ky0..=ky1 {
            let dy = ky - node.y;
            let dy2 = dy * dy;
            let row = (ky as usize) * w;
            for kx in kx0..=kx1 {
                let dx = kx - node.x;
                let d2 = dx * dx + dy2;
                if d2 == 0 || d2 > r2 {
                    continue;
                }
                let n_idx = row + (kx as usize);
                if state[n_idx] != KNOWN {
                    continue;
                }
                let w_dst = 1.0 / ((d2 as f32) * (d2 as f32).sqrt());
                let w_lev = 1.0 / (1.0 + (dist[idx] - dist[n_idx]).abs());
                let weight = w_dst * w_lev;

                let o = n_idx * 3;
                sum_r += out[o] as f32 * weight;
                sum_g += out[o + 1] as f32 * weight;
                sum_b += out[o + 2] as f32 * weight;
                sum_w += weight;
            }
        }

        if sum_w > 1e-6 {
            let o = idx * 3;
            out[o] = (sum_r / sum_w).round().clamp(0.0, 255.0) as u8;
            out[o + 1] = (sum_g / sum_w).round().clamp(0.0, 255.0) as u8;
            out[o + 2] = (sum_b / sum_w).round().clamp(0.0, 255.0) as u8;
        }
        state[idx] = KNOWN;

        // Expand to 4-neighbors that are still INSIDE.
        for (nx, ny) in [
            (node.x - 1, node.y),
            (node.x + 1, node.y),
            (node.x, node.y - 1),
            (node.x, node.y + 1),
        ] {
            if nx < 0 || ny < 0 || nx >= wi || ny >= hi {
                continue;
            }
            let n_idx = (ny as usize) * w + (nx as usize);
            if state[n_idx] != INSIDE {
                continue;
            }
            let next_t = solve_eikonal(nx, ny, w, h, &state, &dist);
            if next_t < dist[n_idx] {
                dist[n_idx] = next_t;
            }
            state[n_idx] = BAND;
            heap.push(HeapNode {
                time: dist[n_idx],
                seq,
                x: nx,
                y: ny,
            });
            seq += 1;
        }
    }

    out
}

fn solve_eikonal(x: i32, y: i32, w: usize, h: usize, state: &[u8], dist: &[f32]) -> f32 {
    let wi = w as i32;
    let hi = h as i32;
    let get = |px: i32, py: i32| -> Option<f32> {
        if px < 0 || py < 0 || px >= wi || py >= hi {
            return None;
        }
        let idx = (py as usize) * w + (px as usize);
        if state[idx] == 0 {
            Some(dist[idx])
        } else {
            None
        }
    };

    let tx = match (get(x - 1, y), get(x + 1, y)) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) | (None, Some(a)) => Some(a),
        (None, None) => None,
    };
    let ty = match (get(x, y - 1), get(x, y + 1)) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) | (None, Some(a)) => Some(a),
        (None, None) => None,
    };

    match (tx, ty) {
        (Some(a), Some(b)) => {
            if (a - b).abs() >= 1.0 {
                a.min(b) + 1.0
            } else {
                0.5 * (a + b + (2.0 - (a - b) * (a - b)).max(0.0).sqrt())
            }
        }
        (Some(a), None) | (None, Some(a)) => a + 1.0,
        (None, None) => 1.0,
    }
}

fn separable_box_blur(src: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
    let mut tmp = vec![0u8; w * h * 3];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let x0 = x.saturating_sub(radius);
            let x1 = (x + radius).min(w - 1);
            let count = (x1 - x0 + 1) as u32;
            let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
            for kx in x0..=x1 {
                let o = (row + kx) * 3;
                sr += src[o] as u32;
                sg += src[o + 1] as u32;
                sb += src[o + 2] as u32;
            }
            let d = (row + x) * 3;
            tmp[d] = (sr / count) as u8;
            tmp[d + 1] = (sg / count) as u8;
            tmp[d + 2] = (sb / count) as u8;
        }
    }

    let mut dst = vec![0u8; w * h * 3];
    for y in 0..h {
        let y0 = y.saturating_sub(radius);
        let y1 = (y + radius).min(h - 1);
        let count = (y1 - y0 + 1) as u32;
        for x in 0..w {
            let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
            for ky in y0..=y1 {
                let o = (ky * w + x) * 3;
                sr += tmp[o] as u32;
                sg += tmp[o + 1] as u32;
                sb += tmp[o + 2] as u32;
            }
            let d = (y * w + x) * 3;
            dst[d] = (sr / count) as u8;
            dst[d + 1] = (sg / count) as u8;
            dst[d + 2] = (sb / count) as u8;
        }
    }
    dst
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repairs_dark_text_strokes_on_gradient_and_feathers_edges() {
        let w = 120u32;
        let h = 70u32;
        let mut bgra = vec![0u8; (w * h * 4) as usize];

        // Paint a smooth horizontal blue-to-teal gradient background.
        for y in 0..h {
            for x in 0..w {
                let r = (30 + (x * 60 / w)) as u8;
                let g = (80 + (x * 80 / w)) as u8;
                let b = (140 + (y * 50 / h)) as u8;
                let o = ((y * w + x) * 4) as usize;
                bgra[o] = b;
                bgra[o + 1] = g;
                bgra[o + 2] = r;
                bgra[o + 3] = 255;
            }
        }

        // Stamp bright white text strokes inside (24..96, 22..48).
        for y in 26..44 {
            for x in (28..92).step_by(6) {
                let o = ((y * w + x) * 4) as usize;
                bgra[o] = 255;
                bgra[o + 1] = 255;
                bgra[o + 2] = 255;
            }
        }

        let rgb = RgbFrame::from_bgra(&bgra, w, h, w * 4).unwrap();
        let rect = RmstRect::new(24.0, 22.0, 72.0, 26.0);
        let (bg, _) = rgb.sample_block_colors(&rect);
        let patch = build_repaired_patch(&rgb, &rect, 20.0, bg).unwrap();

        assert!(patch.width > 72);
        assert!(patch.height > 26);
        assert_eq!(patch.rgba.len(), (patch.width * patch.height * 4) as usize);

        // Outer corner must be feathered to transparent (alpha == 0).
        assert_eq!(patch.rgba[3], 0);

        // Center pixel must be fully opaque and close to the repaired blue-teal gradient (not white 255!).
        let cx = (patch.width / 2) as usize;
        let cy = (patch.height / 2) as usize;
        let co = (cy * patch.width as usize + cx) * 4;
        assert_eq!(patch.rgba[co + 3], 255);
        assert!(patch.rgba[co] < 130, "white text stroke should be inpainted away, got r={}", patch.rgba[co]);
    }
}
