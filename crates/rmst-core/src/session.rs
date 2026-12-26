use crate::cache::TranslationCache;
use crate::color::RgbFrame;
use crate::fingerprint::{FrameFingerprint, LumaFrame};
use crate::grouper::group_lines_directed;
use crate::inpaint::build_repaired_patch;
use crate::similarity::is_same_reading;
use crate::state::RegionStateMachine;
use crate::types::{OcrTextBlock, RawOcrLine, RmstFrameStats, RmstRect};

#[derive(Debug, Clone)]
pub struct CommittedOcrResult {
    pub blocks: Vec<OcrTextBlock>,
    pub text_changed: bool,
    pub combined_text: String,
}

pub struct Session {
    frame_index: u64,
    state: RegionStateMachine,
    last_combined_text: String,
    last_blocks: Vec<OcrTextBlock>,
    pending_ocr_luma: Option<LumaFrame>,
    pending_ocr_rgb: Option<RgbFrame>,
    cache: TranslationCache,
}

impl Session {
    pub fn new() -> Self {
        Self {
            frame_index: 0,
            state: RegionStateMachine::new(),
            last_combined_text: String::new(),
            last_blocks: Vec::new(),
            pending_ocr_luma: None,
            pending_ocr_rgb: None,
            cache: TranslationCache::new(),
        }
    }

    pub fn reset(&mut self) {
        self.frame_index = 0;
        self.state.reset();
        self.last_combined_text.clear();
        self.last_blocks.clear();
        self.pending_ocr_luma = None;
        self.pending_ocr_rgb = None;
    }

    pub fn cache_get(&self, key: &str) -> Option<&str> {
        self.cache.get(key)
    }

    pub fn cache_put(&mut self, key: String, value: String) {
        self.cache.put(key, value);
    }

    pub fn cache_clear(&mut self) {
        self.cache.clear();
    }

    pub fn ingest_bgra(
        &mut self,
        pixels: &[u8],
        width: u32,
        height: u32,
        bytes_per_row: u32,
    ) -> RmstFrameStats {
        self.frame_index += 1;
        let fp = FrameFingerprint::capture(
            pixels,
            width,
            height,
            bytes_per_row,
            self.state.watched_bands(),
        );
        let mean_luma = fp.mean_luma();
        let decision = self.state.evaluate(fp);

        if decision.should_ocr {
            if self.pending_ocr_luma.is_none() {
                self.pending_ocr_luma = LumaFrame::from_bgra(pixels, width, height, bytes_per_row);
            }
            self.pending_ocr_rgb = RgbFrame::from_bgra(pixels, width, height, bytes_per_row);
        }

        RmstFrameStats {
            frame_index: self.frame_index,
            width,
            height,
            mean_luma,
            changed: decision.changed,
            changed_percent: decision.changed_percent,
            should_ocr: decision.should_ocr,
            watching_bands: decision.watching_bands,
            reason: decision.reason,
        }
    }

    /// Accepts raw OCR lines, groups them into coherent text blocks, samples per-block
    /// background & WCAG text colors, updates watched text strips, and checks similarity.
    pub fn commit_ocr(
        &mut self,
        raw_lines: &[RawOcrLine],
        frame_width: u32,
        frame_height: u32,
        vertical_text: bool,
        enable_inpaint: bool,
    ) -> CommittedOcrResult {
        let luma = self
            .pending_ocr_luma
            .take()
            .filter(|f| f.width == frame_width && f.height == frame_height);
        let rgb = self
            .pending_ocr_rgb
            .as_ref()
            .filter(|f| f.width == frame_width && f.height == frame_height);

        let mut blocks = group_lines_directed(raw_lines, vertical_text);
        if let Some(rgb_frame) = rgb {
            for block in &mut blocks {
                let (bg, fg) = rgb_frame.sample_block_colors(&block.bounds);
                block.bg_color = bg;
                block.text_color = fg;
                if enable_inpaint {
                    if let Some(patch) =
                        build_repaired_patch(rgb_frame, &block.bounds, block.glyph_height, bg)
                    {
                        block.text_color = patch.text_color;
                        block.patch = Some(patch);
                    }
                }
            }
        }

        let combined_text = blocks
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        let bounds: Vec<RmstRect> = blocks.iter().map(|b| b.bounds).collect();
        self.state.update_text_bands(
            &bounds,
            frame_width as f32,
            frame_height as f32,
            luma.as_ref(),
        );

        let text_changed = if combined_text.is_empty() && self.last_combined_text.is_empty() {
            false
        } else if self.last_combined_text.is_empty() || combined_text.is_empty() {
            true
        } else {
            !is_same_reading(&self.last_combined_text, &combined_text)
        };

        if text_changed {
            self.last_combined_text = combined_text.clone();
            self.last_blocks = blocks.clone();
        } else if !blocks.is_empty() {
            self.last_blocks = blocks.clone();
        }

        CommittedOcrResult {
            blocks: self.last_blocks.clone(),
            text_changed,
            combined_text: self.last_combined_text.clone(),
        }
    }

    /// Runs the offline ONNX manga vertical OCR pipeline (RT-DETR detector + manga-ocr CPT-flex)
    /// directly on the latest ingested RGB frame, then runs color sampling, inpainting, band update,
    /// and similarity deduplication.
    pub fn recognize_manga(&mut self, enable_inpaint: bool) -> Result<CommittedOcrResult, String> {
        let rgb = self
            .pending_ocr_rgb
            .as_ref()
            .ok_or_else(|| "no frame available for manga OCR".to_string())?;
        let frame_w = rgb.width;
        let frame_h = rgb.height;

        let mut blocks = crate::manga::detect_and_recognize(rgb)?;
        for block in &mut blocks {
            let (bg, fg) = rgb.sample_block_colors(&block.bounds);
            block.bg_color = bg;
            block.text_color = fg;
            if enable_inpaint {
                if let Some(patch) =
                    build_repaired_patch(rgb, &block.bounds, block.glyph_height, bg)
                {
                    block.text_color = patch.text_color;
                    block.patch = Some(patch);
                }
            }
        }

        let luma = self
            .pending_ocr_luma
            .take()
            .filter(|f| f.width == frame_w && f.height == frame_h);
        let bounds: Vec<RmstRect> = blocks.iter().map(|b| b.bounds).collect();
        self.state
            .update_text_bands(&bounds, frame_w as f32, frame_h as f32, luma.as_ref());

        let combined_text = blocks
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        let text_changed = if combined_text.is_empty() && self.last_combined_text.is_empty() {
            false
        } else if self.last_combined_text.is_empty() || combined_text.is_empty() {
            true
        } else {
            !is_same_reading(&self.last_combined_text, &combined_text)
        };

        if text_changed {
            self.last_combined_text = combined_text.clone();
            self.last_blocks = blocks.clone();
        } else if !blocks.is_empty() {
            self.last_blocks = blocks.clone();
        }

        Ok(CommittedOcrResult {
            blocks: self.last_blocks.clone(),
            text_changed,
            combined_text: self.last_combined_text.clone(),
        })
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{RmstColor, RmstReadReason};

    #[test]
    fn evaluates_frames_samples_colors_and_commits_grouped_ocr() {
        let mut session = Session::new();
        let white = vec![245u8; 64 * 32 * 4];

        let s1 = session.ingest_bgra(&white, 64, 32, 64 * 4);
        assert!(s1.changed);
        assert!(s1.should_ocr);
        assert_eq!(s1.reason, RmstReadReason::Initial);

        let lines = vec![
            RawOcrLine {
                text: "Hello".into(),
                bounds: RmstRect::new(4.0, 4.0, 24.0, 12.0),
                confidence: 0.95,
            },
            RawOcrLine {
                text: "RMST".into(),
                bounds: RmstRect::new(32.0, 4.0, 24.0, 12.0),
                confidence: 0.96,
            },
        ];
        let r1 = session.commit_ocr(&lines, 64, 32, false, true);
        assert!(r1.text_changed);
        assert_eq!(r1.blocks.len(), 1);
        assert_eq!(r1.blocks[0].text, "Hello RMST");
        assert!(r1.blocks[0].bg_color.r >= 240);
        assert_eq!(r1.blocks[0].text_color, RmstColor::DARK_TEXT);
        assert!(r1.blocks[0].patch.is_some());

        let r2 = session.commit_ocr(&lines, 64, 32, false, false);
        assert!(!r2.text_changed);
    }
}
