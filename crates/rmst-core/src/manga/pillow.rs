/// Exact Pillow-compatible luma conversion and bilinear resampling (port of Pillow's Resample.c)
/// so inputs to RT-DETR (640x640) and manga-ocr CPT-flex match their training preprocessing.

const PRECISION_BITS: i32 = 22;

/// Pillow's `convert("L")`: L = R*299/1000 + G*587/1000 + B*114/1000, rounded.
pub fn rgb_to_luma(rgb: &[u8]) -> Vec<u8> {
    let n = rgb.len() / 3;
    let mut luma = vec![0u8; n];
    for i in 0..n {
        let r = rgb[i * 3] as u32;
        let g = rgb[i * 3 + 1] as u32;
        let b = rgb[i * 3 + 2] as u32;
        luma[i] = ((r * 19595 + g * 38470 + b * 7471 + 0x8000) >> 16) as u8;
    }
    luma
}

/// Pillow's `resize((out_w, out_h), BILINEAR)` over packed 8-bit channels (`channels` = 1 or 3).
pub fn resize_bilinear(
    pixels: &[u8],
    width: usize,
    height: usize,
    channels: usize,
    out_w: usize,
    out_h: usize,
) -> Vec<u8> {
    let across = if width == out_w {
        pixels.to_vec()
    } else {
        let (x_bounds, x_weights, x_ksize) = coefficients(width, out_w);
        horizontal(pixels, width, height, channels, out_w, &x_bounds, &x_weights, x_ksize)
    };

    if height == out_h {
        across
    } else {
        let (y_bounds, y_weights, y_ksize) = coefficients(height, out_h);
        vertical(&across, out_w, height, channels, out_h, &y_bounds, &y_weights, y_ksize)
    }
}

#[allow(clippy::too_many_arguments)]
fn horizontal(
    src: &[u8],
    width: usize,
    height: usize,
    channels: usize,
    out_w: usize,
    bounds: &[usize],
    weights: &[i32],
    ksize: usize,
) -> Vec<u8> {
    let mut dst = vec![0u8; out_w * height * channels];
    let half = 1i64 << (PRECISION_BITS - 1);

    for y in 0..height {
        let row_in = y * width * channels;
        let row_out = y * out_w * channels;
        for x in 0..out_w {
            let start = bounds[x * 2];
            let count = bounds[x * 2 + 1];
            let k = x * ksize;
            for c in 0..channels {
                let mut sum = half;
                for i in 0..count {
                    sum += src[row_in + (start + i) * channels + c] as i64 * weights[k + i] as i64;
                }
                dst[row_out + x * channels + c] = clip(sum);
            }
        }
    }
    dst
}

#[allow(clippy::too_many_arguments)]
fn vertical(
    src: &[u8],
    width: usize,
    _height: usize,
    channels: usize,
    out_h: usize,
    bounds: &[usize],
    weights: &[i32],
    ksize: usize,
) -> Vec<u8> {
    let stride = width * channels;
    let mut dst = vec![0u8; stride * out_h];
    let half = 1i64 << (PRECISION_BITS - 1);

    for y in 0..out_h {
        let start = bounds[y * 2];
        let count = bounds[y * 2 + 1];
        let k = y * ksize;
        for x in 0..stride {
            let mut sum = half;
            for i in 0..count {
                sum += src[(start + i) * stride + x] as i64 * weights[k + i] as i64;
            }
            dst[y * stride + x] = clip(sum);
        }
    }
    dst
}

#[inline]
fn clip(sum: i64) -> u8 {
    let v = sum >> PRECISION_BITS;
    v.clamp(0, 255) as u8
}

fn coefficients(in_size: usize, out_size: usize) -> (Vec<usize>, Vec<i32>, usize) {
    let scale = in_size as f64 / out_size as f64;
    let filter_scale = scale.max(1.0);
    let support = filter_scale;
    let ksize = (support.ceil() as usize) * 2 + 1;

    let mut bounds = vec![0usize; out_size * 2];
    let mut weights = vec![0i32; out_size * ksize];
    let mut k = vec![0.0f64; ksize];
    let fixed_scale = (1u64 << PRECISION_BITS) as f64;

    for xx in 0..out_size {
        let center = (xx as f64 + 0.5) * scale;
        let inverse = 1.0 / filter_scale;
        let xmin = ((center - support + 0.5).floor() as isize).max(0) as usize;
        let xmax = (((center + support + 0.5).floor() as isize).min(in_size as isize) as usize)
            .saturating_sub(xmin);

        let mut total = 0.0f64;
        for x in 0..xmax {
            let d = ((x + xmin) as f64 - center + 0.5).abs() * inverse;
            let w = if d < 1.0 { 1.0 - d } else { 0.0 };
            k[x] = w;
            total += w;
        }

        for x in 0..xmax {
            let w = if total != 0.0 { k[x] / total } else { 0.0 };
            weights[xx * ksize + x] = if w < 0.0 {
                (-0.5 + w * fixed_scale) as i32
            } else {
                (0.5 + w * fixed_scale) as i32
            };
        }

        bounds[xx * 2] = xmin;
        bounds[xx * 2 + 1] = xmax;
    }

    (bounds, weights, ksize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizes_uniform_image_preserving_value() {
        let src = vec![180u8; 40 * 30 * 3];
        let dst = resize_bilinear(&src, 40, 30, 3, 16, 16);
        assert_eq!(dst.len(), 16 * 16 * 3);
        assert!(dst.iter().all(|&v| v == 180));
    }
}
