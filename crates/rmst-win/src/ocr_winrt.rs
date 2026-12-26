use crate::settings::SourceLanguage;
use rmst_core::types::{RawOcrLine, RmstRect};
use std::path::PathBuf;

pub struct MangaAssets {
    pub dll_path: PathBuf,
    pub model_dir: PathBuf,
}

/// Locates `onnxruntime.dll` and `models/manga-vertical/` relative to RMST.exe or the workspace.
pub fn locate_manga_assets() -> Option<MangaAssets> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.to_path_buf());
            if let Some(p1) = dir.parent() {
                roots.push(p1.to_path_buf());
                if let Some(p2) = p1.parent() {
                    roots.push(p2.to_path_buf());
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }

    let mut dll_path: Option<PathBuf> = None;
    let mut model_dir: Option<PathBuf> = None;

    for root in &roots {
        if dll_path.is_none() {
            for rel in [
                "onnxruntime.dll",
                "runtime/onnxruntime-win-x64/onnxruntime.dll",
                "runtime/onnxruntime/lib/onnxruntime.dll",
            ] {
                let candidate = root.join(rel);
                if candidate.is_file() {
                    dll_path = Some(candidate);
                    break;
                }
            }
        }
        if model_dir.is_none() {
            for rel in ["models/manga-vertical", "manga-vertical"] {
                let candidate = root.join(rel);
                if candidate.join("detector.onnx").is_file()
                    && candidate.join("ocr-encoder.fp16.onnx").is_file()
                    && candidate.join("vocab.txt").is_file()
                {
                    model_dir = Some(candidate);
                    break;
                }
            }
        }
    }

    Some(MangaAssets {
        dll_path: dll_path?,
        model_dir: model_dir?,
    })
}

/// Runs Windows 10/11 built-in WinRT OCR (`Windows.Media.Ocr.OcrEngine`) on a top-down BGRA frame.
#[cfg(windows)]
pub fn recognize_winrt(
    bgra: &[u8],
    width: u32,
    height: u32,
    source_lang: SourceLanguage,
) -> Result<Vec<RawOcrLine>, String> {
    use windows::core::HSTRING;
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    if width == 0 || height == 0 || bgra.len() < (width as usize * height as usize * 4) {
        return Ok(Vec::new());
    }

    let engine = match source_lang.winrt_tag() {
        Some(tag) => {
            let lang = Language::CreateLanguage(&HSTRING::from(tag))
                .map_err(|e| format!("Invalid OCR language {tag}: {e}"))?;
            if OcrEngine::IsLanguageSupported(&lang).unwrap_or(false) {
                OcrEngine::TryCreateFromLanguage(&lang)
                    .map_err(|e| format!("OcrEngine::TryCreateFromLanguage({tag}) failed: {e}"))?
            } else {
                OcrEngine::TryCreateFromUserProfileLanguages()
                    .map_err(|e| format!("Windows OCR language {tag} not installed; fallback failed: {e}"))?
            }
        }
        None => OcrEngine::TryCreateFromUserProfileLanguages()
            .map_err(|e| format!("OcrEngine::TryCreateFromUserProfileLanguages failed: {e}"))?,
    };

    let writer = DataWriter::new().map_err(|e| format!("DataWriter::new: {e}"))?;
    writer
        .WriteBytes(&bgra[..(width as usize * height as usize * 4)])
        .map_err(|e| format!("DataWriter::WriteBytes: {e}"))?;
    let buffer = writer
        .DetachBuffer()
        .map_err(|e| format!("DataWriter::DetachBuffer: {e}"))?;

    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        width as i32,
        height as i32,
        BitmapAlphaMode::Premultiplied,
    )
    .map_err(|e| format!("SoftwareBitmap::CreateCopyWithAlphaFromBuffer: {e}"))?;

    let ocr_result = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("RecognizeAsync: {e}"))?
        .get()
        .map_err(|e| format!("RecognizeAsync::get: {e}"))?;

    let lines = ocr_result
        .Lines()
        .map_err(|e| format!("OcrResult::Lines: {e}"))?;
    let count = lines.Size().unwrap_or(0);
    let mut out = Vec::with_capacity(count as usize);

    for i in 0..count {
        let Ok(line) = lines.GetAt(i) else { continue };
        let text = line.Text().map(|s| s.to_string()).unwrap_or_default();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(words) = line.Words() else { continue };
        let wcount = words.Size().unwrap_or(0);
        if wcount == 0 {
            continue;
        }
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;
        for wi in 0..wcount {
            if let Ok(word) = words.GetAt(wi) {
                if let Ok(r) = word.BoundingRect() {
                    min_x = min_x.min(r.X);
                    min_y = min_y.min(r.Y);
                    max_x = max_x.max(r.X + r.Width);
                    max_y = max_y.max(r.Y + r.Height);
                }
            }
        }
        if max_x > min_x && max_y > min_y {
            out.push(RawOcrLine {
                text: trimmed.to_string(),
                bounds: RmstRect {
                    x: min_x,
                    y: min_y,
                    width: max_x - min_x,
                    height: max_y - min_y,
                },
                confidence: 0.9,
            });
        }
    }

    Ok(out)
}

#[cfg(not(windows))]
pub fn recognize_winrt(
    _bgra: &[u8],
    _width: u32,
    _height: u32,
    _source_lang: SourceLanguage,
) -> Result<Vec<RawOcrLine>, String> {
    Ok(Vec::new())
}
