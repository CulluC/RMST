/// Aspect-preserving 196-patch encoder preprocessing for `manga-ocr-base-CPT-flex`.

use crate::manga::pillow::resize_bilinear;

pub const PATCHES: usize = 196;
pub const PATCH_SIZE: usize = 16;
pub const PATCH_LENGTH: usize = 3 * PATCH_SIZE * PATCH_SIZE; // 768
const TABLE_SIDE: usize = 14;

/// Finds the largest scale whose 16px patch grid fits within 196 patches.
pub fn grid(height: usize, width: usize) -> (f64, usize, usize) {
    let mut low = 1e-4f64;
    let mut high = 1000.0f64;
    let h = height as f64;
    let w = width as f64;
    let ps = PATCH_SIZE as f64;

    for _ in 0..60 {
        let mid = (low + high) * 0.5;
        if (h * mid / ps).ceil() * (w * mid / ps).ceil() <= PATCHES as f64 {
            low = mid;
        } else {
            high = mid;
        }
    }

    let rows = (h * low / ps).ceil().max(1.0) as usize;
    let cols = (w * low / ps).ceil().max(1.0) as usize;
    (low, rows, cols)
}

/// Fills one block's encoder tensors:
/// - `patches`: `[196 * 768]`
/// - `mask`: `[196]`
/// - `positions`: `[196 * 196]`
pub fn fill(
    grey: &[u8],
    width: usize,
    height: usize,
    patches: &mut [f32],
    mask: &mut [f32],
    positions: &mut [f32],
) {
    patches.fill(0.0);
    mask.fill(0.0);
    positions.fill(0.0);

    let (scale, rows, cols) = grid(height, width);
    let small_w = ((width as f64 * scale).round() as usize).clamp(1, cols * PATCH_SIZE);
    let small_h = ((height as f64 * scale).round() as usize).clamp(1, rows * PATCH_SIZE);
    let small = resize_bilinear(grey, width, height, 1, small_w, small_h);
    let fill_val = border_median(&small, small_w, small_h);

    for row in 0..rows {
        for col in 0..cols {
            let patch_idx = row * cols + col;
            let patch = &mut patches[patch_idx * PATCH_LENGTH..(patch_idx + 1) * PATCH_LENGTH];
            for y in 0..PATCH_SIZE {
                let sy = row * PATCH_SIZE + y;
                for x in 0..PATCH_SIZE {
                    let sx = col * PATCH_SIZE + x;
                    let val = if sy < small_h && sx < small_w {
                        small[sy * small_w + sx]
                    } else {
                        fill_val
                    };
                    let v = (val as f32 / 255.0 - 0.5) / 0.5;
                    let at = y * PATCH_SIZE + x;
                    patch[at] = v;
                    patch[PATCH_SIZE * PATCH_SIZE + at] = v;
                    patch[2 * PATCH_SIZE * PATCH_SIZE + at] = v;
                }
            }
        }
    }

    let real = (rows * cols).min(PATCHES);
    for m in &mut mask[..real] {
        *m = 1.0;
    }
    position_weights(rows, cols, positions);
}

fn border_median(small: &[u8], w: usize, h: usize) -> u8 {
    let mut edge = Vec::with_capacity(2 * w + 2 * h);
    for x in 0..w {
        edge.push(small[x]);
    }
    for x in 0..w {
        edge.push(small[(h - 1) * w + x]);
    }
    for y in 0..h {
        edge.push(small[y * w]);
    }
    for y in 0..h {
        edge.push(small[y * w + (w - 1)]);
    }
    edge.sort_unstable();
    let mid = edge.len() / 2;
    (((edge[mid - 1] as u16) + (edge[mid] as u16)) / 2) as u8
}

fn position_weights(rows: usize, cols: usize, weights: &mut [f32]) {
    if rows == TABLE_SIDE && cols == TABLE_SIDE {
        for i in 0..PATCHES {
            weights[i * PATCHES + i] = 1.0;
        }
        return;
    }

    let down = cubic_weights(rows);
    let across = cubic_weights(cols);
    for i in 0..rows {
        for j in 0..cols {
            let p = i * cols + j;
            if p >= PATCHES {
                continue;
            }
            let row = &mut weights[p * PATCHES..(p + 1) * PATCHES];
            for a in 0..TABLE_SIDE {
                for b in 0..TABLE_SIDE {
                    let w = down[i][a] * across[j][b];
                    row[a * TABLE_SIDE + b] = if w == 0.0 { 0.0 } else { w as f32 };
                }
            }
        }
    }
}

fn cubic_weights(size: usize) -> Vec<[f64; TABLE_SIDE]> {
    const A: f64 = -0.75;
    let mut weights = vec![[0.0f64; TABLE_SIDE]; size];
    let scale = TABLE_SIDE as f64 / size as f64;

    for (i, row) in weights.iter_mut().enumerate() {
        let x = scale * (i as f64 + 0.5) - 0.5;
        let floor = x.floor();
        let t = x - floor;
        let k = [
            ((A * (t + 1.0) - 5.0 * A) * (t + 1.0) + 8.0 * A) * (t + 1.0) - 4.0 * A,
            ((A + 2.0) * t - (A + 3.0)) * t * t + 1.0,
            ((A + 2.0) * (1.0 - t) - (A + 3.0)) * (1.0 - t) * (1.0 - t) + 1.0,
            ((A * (2.0 - t) - 5.0 * A) * (2.0 - t) + 8.0 * A) * (2.0 - t) - 4.0 * A,
        ];
        for (tap, &kv) in k.iter().enumerate() {
            let idx = ((floor as isize) - 1 + (tap as isize)).clamp(0, (TABLE_SIDE - 1) as isize) as usize;
            row[idx] += kv;
        }
    }

    weights
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_grid_never_exceeds_196() {
        for (h, w) in [(224, 224), (400, 80), (80, 400), (30, 120), (600, 300)] {
            let (_, r, c) = grid(h, w);
            assert!(r * c <= PATCHES, "grid({h},{w}) -> {r}x{c} > {PATCHES}");
            assert!(r >= 1 && c >= 1);
        }
    }
}
