pub mod patch;
pub mod pillow;

use std::ffi::{c_char, CStr, CString};
use std::fs;
use std::path::Path;
use std::sync::Mutex;

use crate::color::RgbFrame;
use crate::manga::patch::{fill, PATCHES, PATCH_LENGTH};
use crate::manga::pillow::{resize_bilinear, rgb_to_luma};
use crate::types::{OcrTextBlock, RmstColor, RmstRect};

const DETECTOR_SIZE: usize = 640;
const SCORE_FLOOR: f32 = 0.30;
const MIN_SIDE: f32 = 4.0;
const DUPLICATE_OVERLAP: f32 = 0.70;
const MAX_TOKENS: i32 = 160;
const BATCH_CAP: usize = 4;

#[repr(C)]
struct OrtMangaEngine {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct OrtMangaDetection {
    label: i64,
    score: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

extern "C" {
    fn ort_manga_engine_open(
        dylib_path: *const c_char,
        model_dir: *const c_char,
        threads: i32,
        err: *mut c_char,
        err_cap: usize,
    ) -> *mut OrtMangaEngine;

    fn ort_manga_engine_close(eng: *mut OrtMangaEngine);

    fn ort_manga_detect(
        eng: *mut OrtMangaEngine,
        images_nchw: *const f32,
        orig_w: i64,
        orig_h: i64,
        out_boxes: *mut OrtMangaDetection,
        max_boxes: usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> i32;

    fn ort_manga_recognize_batch(
        eng: *mut OrtMangaEngine,
        batch_n: i32,
        patches: *const f32,
        patch_mask: *const f32,
        pos_weights: *const f32,
        memory_mask: *const f32,
        max_tokens: i32,
        out_tokens: *mut i64,
        out_token_lens: *mut i32,
        out_confidences: *mut f32,
        err: *mut c_char,
        err_cap: usize,
    ) -> i32;
}

struct LoadedMangaEngine {
    raw: *mut OrtMangaEngine,
    vocab: Vec<String>,
}

// OrtMangaEngine is strictly guarded behind a process-wide Mutex (one page at a time).
unsafe impl Send for LoadedMangaEngine {}

impl Drop for LoadedMangaEngine {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { ort_manga_engine_close(self.raw) };
            self.raw = std::ptr::null_mut();
        }
    }
}

static GLOBAL_MANGA: Mutex<Option<LoadedMangaEngine>> = Mutex::new(None);

pub fn is_ready() -> bool {
    GLOBAL_MANGA
        .lock()
        .map(|g| g.is_some())
        .unwrap_or(false)
}

pub fn initialize(dylib_path: &str, model_dir: &str, threads: i32) -> Result<(), String> {
    let mut guard = GLOBAL_MANGA.lock().map_err(|_| "manga mutex poisoned".to_string())?;
    if guard.is_some() {
        return Ok(());
    }

    let vocab_path = Path::new(model_dir).join("vocab.txt");
    let vocab_content = fs::read_to_string(&vocab_path)
        .map_err(|e| format!("failed to read vocab.txt: {e}"))?;
    let vocab: Vec<String> = vocab_content.lines().map(|l| l.to_string()).collect();
    if vocab.len() < 100 {
        return Err("vocab.txt is unexpectedly small".to_string());
    }

    let c_dylib = CString::new(dylib_path).map_err(|_| "invalid dylib path".to_string())?;
    let c_dir = CString::new(model_dir).map_err(|_| "invalid model dir".to_string())?;
    let mut err_buf = [0u8; 512];

    let raw = unsafe {
        ort_manga_engine_open(
            c_dylib.as_ptr(),
            c_dir.as_ptr(),
            threads,
            err_buf.as_mut_ptr() as *mut c_char,
            err_buf.len(),
        )
    };
    if raw.is_null() {
        let msg = unsafe { CStr::from_ptr(err_buf.as_ptr() as *const c_char) }
            .to_string_lossy()
            .into_owned();
        return Err(msg);
    }

    *guard = Some(LoadedMangaEngine { raw, vocab });
    Ok(())
}

pub fn detect_and_recognize(frame: &RgbFrame) -> Result<Vec<OcrTextBlock>, String> {
    let guard = GLOBAL_MANGA.lock().map_err(|_| "manga mutex poisoned".to_string())?;
    let engine = guard
        .as_ref()
        .ok_or_else(|| "manga OCR engine is not initialized".to_string())?;

    let w = frame.width as usize;
    let h = frame.height as usize;
    if w < 8 || h < 8 {
        return Ok(Vec::new());
    }

    // 1. Detect text regions with RT-DETR (640x640).
    let text_boxes = detect_boxes(engine.raw, &frame.data, w, h)?;
    if text_boxes.is_empty() {
        return Ok(Vec::new());
    }

    // 2. Recognize each detected text box with manga-ocr CPT-flex in batches of up to 4.
    let mut results = Vec::with_capacity(text_boxes.len());
    for chunk in text_boxes.chunks(BATCH_CAP) {
        let batch_readings = recognize_chunk(engine, &frame.data, w, h, chunk)?;
        for (rect, (text, conf)) in chunk.iter().zip(batch_readings.into_iter()) {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let char_count = trimmed.chars().count().max(1) as f32;
            let area = (rect.width * rect.height).max(1.0);
            // Sensible character-size estimate for overlay auto-fit font sizing.
            let est_glyph = (area / char_count).sqrt().clamp(12.0, 42.0);
            results.push(OcrTextBlock {
                text: trimmed.to_string(),
                bounds: *rect,
                line_count: 2, // Hint center-alignment for manga bubbles.
                glyph_height: est_glyph,
                confidence: conf,
                bg_color: RmstColor::DARK_BG,
                text_color: RmstColor::LIGHT_TEXT,
                patch: None,
            });
        }
    }

    // Order roughly right-to-left, top-to-bottom (standard manga reading order).
    results.sort_by(|a, b| {
        a.bounds
            .top()
            .total_cmp(&b.bounds.top())
            .then_with(|| b.bounds.right().total_cmp(&a.bounds.right()))
    });

    Ok(results)
}

fn detect_boxes(
    raw: *mut OrtMangaEngine,
    rgb: &[u8],
    w: usize,
    h: usize,
) -> Result<Vec<RmstRect>, String> {
    let small = resize_bilinear(rgb, w, h, 3, DETECTOR_SIZE, DETECTOR_SIZE);
    let plane = DETECTOR_SIZE * DETECTOR_SIZE;
    let mut input = vec![0.0f32; 3 * plane];
    for p in 0..plane {
        input[p] = small[p * 3] as f32 / 255.0;
        input[plane + p] = small[p * 3 + 1] as f32 / 255.0;
        input[2 * plane + p] = small[p * 3 + 2] as f32 / 255.0;
    }

    let mut raw_boxes = vec![
        OrtMangaDetection {
            label: 0,
            score: 0.0,
            x0: 0.0,
            y0: 0.0,
            x1: 0.0,
            y1: 0.0,
        };
        300
    ];
    let mut err_buf = [0u8; 512];

    let count = unsafe {
        ort_manga_detect(
            raw,
            input.as_ptr(),
            w as i64,
            h as i64,
            raw_boxes.as_mut_ptr(),
            raw_boxes.len(),
            err_buf.as_mut_ptr() as *mut c_char,
            err_buf.len(),
        )
    };
    if count < 0 {
        let msg = unsafe { CStr::from_ptr(err_buf.as_ptr() as *const c_char) }
            .to_string_lossy()
            .into_owned();
        return Err(format!("detector failed: {msg}"));
    }

    let fw = w as f32;
    let fh = h as f32;
    let mut candidates: Vec<(f32, RmstRect)> = Vec::new();
    for det in &raw_boxes[..count as usize] {
        // label 0 = bubble outline; label 1 = text_in_bubble; label 2 = text_outside_bubble.
        if det.label == 0 || !(det.score >= SCORE_FLOOR) {
            continue;
        }
        if !det.x0.is_finite() || !det.y0.is_finite() || !det.x1.is_finite() || !det.y1.is_finite() {
            continue;
        }
        let x0 = det.x0.max(0.0).min(fw);
        let y0 = det.y0.max(0.0).min(fh);
        let x1 = det.x1.max(0.0).min(fw);
        let y1 = det.y1.max(0.0).min(fh);
        if x1 - x0 < MIN_SIDE || y1 - y0 < MIN_SIDE {
            continue;
        }
        candidates.push((det.score, RmstRect::new(x0, y0, x1 - x0, y1 - y0)));
    }

    // Highest score first; suppress duplicate text_bubble + text_free overlaps.
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut kept: Vec<RmstRect> = Vec::new();
    for (_, rect) in candidates {
        let dup = kept.iter().any(|other| {
            let ix0 = other.left().max(rect.left());
            let iy0 = other.top().max(rect.top());
            let ix1 = other.right().min(rect.right());
            let iy1 = other.bottom().min(rect.bottom());
            let inter = (ix1 - ix0).max(0.0) * (iy1 - iy0).max(0.0);
            let min_area = (other.width * other.height).min(rect.width * rect.height);
            inter > DUPLICATE_OVERLAP * min_area
        });
        if !dup {
            kept.push(rect);
        }
    }

    Ok(kept)
}

fn recognize_chunk(
    engine: &LoadedMangaEngine,
    rgb: &[u8],
    w: usize,
    h: usize,
    chunk: &[RmstRect],
) -> Result<Vec<(String, f32)>, String> {
    let n = chunk.len();
    let mut patches = vec![0.0f32; n * PATCHES * PATCH_LENGTH];
    let mut patch_mask = vec![0.0f32; n * PATCHES];
    let mut pos_weights = vec![0.0f32; n * PATCHES * PATCHES];
    let mut memory_mask = vec![0.0f32; n * (PATCHES + 1)];

    for (i, rect) in chunk.iter().enumerate() {
        let (crop_rgb, cw, ch) = crop_rgb(rgb, w, h, rect);
        let grey = rgb_to_luma(&crop_rgb);
        fill(
            &grey,
            cw,
            ch,
            &mut patches[i * PATCHES * PATCH_LENGTH..(i + 1) * PATCHES * PATCH_LENGTH],
            &mut patch_mask[i * PATCHES..(i + 1) * PATCHES],
            &mut pos_weights[i * PATCHES * PATCHES..(i + 1) * PATCHES * PATCHES],
        );
        memory_mask[i * (PATCHES + 1)] = 1.0;
        memory_mask[i * (PATCHES + 1) + 1..(i + 1) * (PATCHES + 1)]
            .copy_from_slice(&patch_mask[i * PATCHES..(i + 1) * PATCHES]);
    }

    let mut out_tokens = vec![0i64; n * MAX_TOKENS as usize];
    let mut out_lens = vec![0i32; n];
    let mut out_confs = vec![0.0f32; n];
    let mut err_buf = [0u8; 512];

    let rc = unsafe {
        ort_manga_recognize_batch(
            engine.raw,
            n as i32,
            patches.as_ptr(),
            patch_mask.as_ptr(),
            pos_weights.as_ptr(),
            memory_mask.as_ptr(),
            MAX_TOKENS,
            out_tokens.as_mut_ptr(),
            out_lens.as_mut_ptr(),
            out_confs.as_mut_ptr(),
            err_buf.as_mut_ptr() as *mut c_char,
            err_buf.len(),
        )
    };
    if rc < 0 {
        let msg = unsafe { CStr::from_ptr(err_buf.as_ptr() as *const c_char) }
            .to_string_lossy()
            .into_owned();
        return Err(format!("recognizer failed: {msg}"));
    }

    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let len = out_lens[i].max(0) as usize;
        let ids = &out_tokens[i * MAX_TOKENS as usize..i * MAX_TOKENS as usize + len];
        let text = decode_tokens(&engine.vocab, ids);
        out.push((text, out_confs[i]));
    }
    Ok(out)
}

fn crop_rgb(rgb: &[u8], w: usize, h: usize, rect: &RmstRect) -> (Vec<u8>, usize, usize) {
    let x0 = (rect.left().floor() as isize - 2).clamp(0, (w - 1) as isize) as usize;
    let y0 = (rect.top().floor() as isize - 2).clamp(0, (h - 1) as isize) as usize;
    let x1 = (rect.right().ceil() as isize + 2).clamp((x0 + 1) as isize, w as isize) as usize;
    let y1 = (rect.bottom().ceil() as isize + 2).clamp((y0 + 1) as isize, h as isize) as usize;
    let cw = (x1 - x0).max(1);
    let ch = (y1 - y0).max(1);
    let mut crop = vec![0u8; cw * ch * 3];
    for y in 0..ch {
        let src = ((y0 + y) * w + x0) * 3;
        let dst = y * cw * 3;
        crop[dst..dst + cw * 3].copy_from_slice(&rgb[src..src + cw * 3]);
    }
    (crop, cw, ch)
}

fn decode_tokens(vocab: &[String], ids: &[i64]) -> String {
    let mut raw = String::new();
    for &id in ids {
        if id <= 0 {
            break;
        }
        if let Some(tok) = vocab.get(id as usize) {
            if tok.starts_with('[') && tok.ends_with(']') {
                continue;
            }
            raw.push_str(tok);
        }
    }
    post_process(&raw.replace("##", ""))
}

fn post_process(text: &str) -> String {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut normalized = String::with_capacity(compact.len());
    let mut dot_run = 0usize;

    let flush_dots = |out: &mut String, run: &mut usize| {
        if *run >= 2 {
            for _ in 0..*run {
                out.push('.');
            }
        } else if *run == 1 {
            out.push('・');
        }
        *run = 0;
    };

    for ch in compact.chars() {
        if ch == '…' {
            flush_dots(&mut normalized, &mut dot_run);
            normalized.push_str("...");
        } else if ch == '・' || ch == '.' {
            dot_run += 1;
        } else {
            flush_dots(&mut normalized, &mut dot_run);
            // Convert fullwidth ASCII punctuation/alphanumerics (FF01..FF5E) to halfwidth.
            if ('\u{FF01}'..='\u{FF5E}').contains(&ch) {
                if let Some(hw) = char::from_u32((ch as u32) - 0xFEE0) {
                    normalized.push(hw);
                    continue;
                }
            }
            normalized.push(ch);
        }
    }
    flush_dots(&mut normalized, &mut dot_run);
    normalized
}
