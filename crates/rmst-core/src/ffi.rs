use std::ffi::{c_char, CStr, CString};
use std::ptr;
use std::slice;

use crate::core_version;
use crate::session::Session;
use crate::types::{RawOcrLine, RmstColor, RmstFrameStats, RmstReadReason, RmstRect};

pub struct RmstSession {
    inner: Session,
}

#[repr(C)]
pub struct RmstRawOcrLine {
    pub text: *const c_char,
    pub bounds: RmstRect,
    pub confidence: f32,
}

#[repr(C)]
pub struct RmstTextBlock {
    pub text: *mut c_char,
    pub bounds: RmstRect,
    pub line_count: u32,
    pub glyph_height: f32,
    pub confidence: f32,
    pub bg_color: RmstColor,
    pub text_color: RmstColor,
    pub patch_rgba: *mut u8,
    pub patch_rgba_len: usize,
    pub patch_width: u32,
    pub patch_height: u32,
    pub patch_bounds: RmstRect,
}

#[repr(C)]
pub struct RmstOcrCommitResult {
    pub blocks: *mut RmstTextBlock,
    pub block_count: usize,
    pub text_changed: bool,
}

#[no_mangle]
pub extern "C" fn rmst_core_version() -> *mut c_char {
    let version = core_version();
    CString::new(version)
        .expect("version string contains no interior NUL")
        .into_raw()
}

#[no_mangle]
pub unsafe extern "C" fn rmst_string_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        let _ = unsafe { CString::from_raw(ptr) };
    }
}

#[no_mangle]
pub extern "C" fn rmst_session_new() -> *mut RmstSession {
    Box::into_raw(Box::new(RmstSession {
        inner: Session::new(),
    }))
}

#[no_mangle]
pub unsafe extern "C" fn rmst_session_free(session: *mut RmstSession) {
    if !session.is_null() {
        let _ = unsafe { Box::from_raw(session) };
    }
}

#[no_mangle]
pub unsafe extern "C" fn rmst_session_reset(session: *mut RmstSession) {
    if !session.is_null() {
        let session = unsafe { &mut *session };
        session.inner.reset();
    }
}

#[no_mangle]
pub unsafe extern "C" fn rmst_cache_get(
    session: *const RmstSession,
    key: *const c_char,
) -> *mut c_char {
    if session.is_null() || key.is_null() {
        return ptr::null_mut();
    }
    let session = unsafe { &*session };
    let Ok(key_str) = unsafe { CStr::from_ptr(key) }.to_str() else {
        return ptr::null_mut();
    };
    match session.inner.cache_get(key_str) {
        Some(val) => CString::new(val.replace('\0', ""))
            .map(|c| c.into_raw())
            .unwrap_or(ptr::null_mut()),
        None => ptr::null_mut(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn rmst_cache_put(
    session: *mut RmstSession,
    key: *const c_char,
    value: *const c_char,
) {
    if session.is_null() || key.is_null() || value.is_null() {
        return;
    }
    let session = unsafe { &mut *session };
    let Ok(key_str) = unsafe { CStr::from_ptr(key) }.to_str() else {
        return;
    };
    let Ok(val_str) = unsafe { CStr::from_ptr(value) }.to_str() else {
        return;
    };
    session
        .inner
        .cache_put(key_str.to_string(), val_str.to_string());
}

#[no_mangle]
pub unsafe extern "C" fn rmst_cache_clear(session: *mut RmstSession) {
    if !session.is_null() {
        let session = unsafe { &mut *session };
        session.inner.cache_clear();
    }
}

#[no_mangle]
pub unsafe extern "C" fn rmst_session_ingest_bgra(
    session: *mut RmstSession,
    pixels: *const u8,
    byte_len: usize,
    width: u32,
    height: u32,
    bytes_per_row: u32,
) -> RmstFrameStats {
    if session.is_null() || pixels.is_null() || byte_len == 0 {
        return RmstFrameStats {
            frame_index: 0,
            width: 0,
            height: 0,
            mean_luma: 0,
            changed: false,
            changed_percent: 0,
            should_ocr: false,
            watching_bands: false,
            reason: RmstReadReason::None,
        };
    }

    let session = unsafe { &mut *session };
    let buf = unsafe { slice::from_raw_parts(pixels, byte_len) };
    session.inner.ingest_bgra(buf, width, height, bytes_per_row)
}

#[no_mangle]
pub unsafe extern "C" fn rmst_session_commit_ocr(
    session: *mut RmstSession,
    lines: *const RmstRawOcrLine,
    line_count: usize,
    frame_width: u32,
    frame_height: u32,
    vertical_text: bool,
    enable_inpaint: bool,
) -> RmstOcrCommitResult {
    if session.is_null() {
        return RmstOcrCommitResult {
            blocks: ptr::null_mut(),
            block_count: 0,
            text_changed: false,
        };
    }

    let session = unsafe { &mut *session };
    let mut raw_lines = Vec::with_capacity(line_count);
    if !lines.is_null() && line_count > 0 {
        let slice_lines = unsafe { slice::from_raw_parts(lines, line_count) };
        for item in slice_lines {
            if item.text.is_null() {
                continue;
            }
            if let Ok(text) = unsafe { CStr::from_ptr(item.text) }.to_str() {
                raw_lines.push(RawOcrLine {
                    text: text.to_string(),
                    bounds: item.bounds,
                    confidence: item.confidence,
                });
            }
        }
    }

    let committed = session.inner.commit_ocr(
        &raw_lines,
        frame_width,
        frame_height,
        vertical_text,
        enable_inpaint,
    );
    pack_ocr_result(committed)
}

#[no_mangle]
pub unsafe extern "C" fn rmst_manga_init(
    dylib_path: *const c_char,
    model_dir: *const c_char,
    threads: i32,
) -> *mut c_char {
    if dylib_path.is_null() || model_dir.is_null() {
        return CString::new("null dylib_path or model_dir").unwrap().into_raw();
    }
    let Ok(dylib_str) = unsafe { CStr::from_ptr(dylib_path) }.to_str() else {
        return CString::new("invalid utf8 in dylib_path").unwrap().into_raw();
    };
    let Ok(dir_str) = unsafe { CStr::from_ptr(model_dir) }.to_str() else {
        return CString::new("invalid utf8 in model_dir").unwrap().into_raw();
    };
    match crate::manga::initialize(dylib_str, dir_str, threads) {
        Ok(()) => ptr::null_mut(),
        Err(err) => CString::new(err.replace('\0', "")).unwrap_or_default().into_raw(),
    }
}

#[no_mangle]
pub extern "C" fn rmst_manga_is_ready() -> bool {
    crate::manga::is_ready()
}

#[no_mangle]
pub unsafe extern "C" fn rmst_session_recognize_manga(
    session: *mut RmstSession,
    enable_inpaint: bool,
) -> RmstOcrCommitResult {
    if session.is_null() {
        return RmstOcrCommitResult {
            blocks: ptr::null_mut(),
            block_count: 0,
            text_changed: false,
        };
    }
    let session = unsafe { &mut *session };
    match session.inner.recognize_manga(enable_inpaint) {
        Ok(committed) => pack_ocr_result(committed),
        Err(err) => {
            eprintln!("[rmst-core] recognize_manga error: {err}");
            RmstOcrCommitResult {
                blocks: ptr::null_mut(),
                block_count: 0,
                text_changed: false,
            }
        }
    }
}

fn pack_ocr_result(committed: crate::session::CommittedOcrResult) -> RmstOcrCommitResult {
    let ffi_blocks: Vec<RmstTextBlock> = committed
        .blocks
        .into_iter()
        .map(|block| {
            let safe_text = block.text.replace('\0', "");
            let c_str = CString::new(safe_text).unwrap_or_default();
            let (patch_rgba, patch_rgba_len, patch_width, patch_height, patch_bounds) =
                match block.patch {
                    Some(patch) if !patch.rgba.is_empty() => {
                        let len = patch.rgba.len();
                        let boxed = patch.rgba.into_boxed_slice();
                        (
                            Box::into_raw(boxed) as *mut u8,
                            len,
                            patch.width,
                            patch.height,
                            patch.bounds,
                        )
                    }
                    _ => (
                        ptr::null_mut(),
                        0,
                        0,
                        0,
                        RmstRect::new(0.0, 0.0, 0.0, 0.0),
                    ),
                };
            RmstTextBlock {
                text: c_str.into_raw(),
                bounds: block.bounds,
                line_count: block.line_count,
                glyph_height: block.glyph_height,
                confidence: block.confidence,
                bg_color: block.bg_color,
                text_color: block.text_color,
                patch_rgba,
                patch_rgba_len,
                patch_width,
                patch_height,
                patch_bounds,
            }
        })
        .collect();

    let count = ffi_blocks.len();
    let ptr = if count == 0 {
        ptr::null_mut()
    } else {
        let boxed = ffi_blocks.into_boxed_slice();
        Box::into_raw(boxed) as *mut RmstTextBlock
    };

    RmstOcrCommitResult {
        blocks: ptr,
        block_count: count,
        text_changed: committed.text_changed,
    }
}

#[no_mangle]
pub unsafe extern "C" fn rmst_ocr_result_free(result: RmstOcrCommitResult) {
    if result.blocks.is_null() || result.block_count == 0 {
        return;
    }
    let slice_ptr = ptr::slice_from_raw_parts_mut(result.blocks, result.block_count);
    let boxed: Box<[RmstTextBlock]> = unsafe { Box::from_raw(slice_ptr) };
    for block in boxed.iter() {
        if !block.text.is_null() {
            let _ = unsafe { CString::from_raw(block.text) };
        }
        if !block.patch_rgba.is_null() && block.patch_rgba_len > 0 {
            let patch_ptr = ptr::slice_from_raw_parts_mut(block.patch_rgba, block.patch_rgba_len);
            let _ = unsafe { Box::from_raw(patch_ptr) };
        }
    }
}
