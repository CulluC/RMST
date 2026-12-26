use crate::fingerprint::{FrameFingerprint, LumaFrame};
use crate::types::{RmstReadReason, RmstRect};

/// Time-based thresholds matching OverTranslate's RealtimeRegionState design:
/// polling speed affects latency, while recognition rate is bounded in milliseconds.
const POLL_INTERVAL_MS: u64 = 150;
const SEARCH_INTERVAL_MS: u64 = 300;
const FULL_RESCAN_INTERVAL_MS: u64 = 1050;
const IDLE_SCAN_INTERVAL_MS: u64 = 3000;

const MAX_SEARCH_UNSETTLED_POLLS: u32 = ((SEARCH_INTERVAL_MS / POLL_INTERVAL_MS) as u32).saturating_sub(1);
const MAX_TEXT_UNSETTLED_POLLS: u32 = 1;
const FULL_RESCAN_POLLS: u32 = (FULL_RESCAN_INTERVAL_MS / POLL_INTERVAL_MS) as u32;
const IDLE_SCAN_POLLS: u32 = (IDLE_SCAN_INTERVAL_MS / POLL_INTERVAL_MS) as u32;

#[derive(Debug, Clone, Copy)]
pub struct StateDecision {
    pub changed: bool,
    pub changed_percent: u8,
    pub should_ocr: bool,
    pub watching_bands: bool,
    pub reason: RmstReadReason,
}

/// Decides poll-by-poll whether a watched region needs OCR now.
pub struct RegionStateMachine {
    watched_bands: Vec<RmstRect>,
    last_read_fp: Option<FrameFingerprint>,
    pending_fp: Option<FrameFingerprint>,
    unsettled_polls: u32,
    quiet_polls_since_read: u32,
    has_ever_read: bool,
}

impl RegionStateMachine {
    pub fn new() -> Self {
        Self {
            watched_bands: Vec::new(),
            last_read_fp: None,
            pending_fp: None,
            unsettled_polls: 0,
            quiet_polls_since_read: 0,
            has_ever_read: false,
        }
    }

    pub fn reset(&mut self) {
        self.watched_bands.clear();
        self.last_read_fp = None;
        self.pending_fp = None;
        self.unsettled_polls = 0;
        self.quiet_polls_since_read = 0;
        self.has_ever_read = false;
    }

    pub fn watched_bands(&self) -> Option<&[RmstRect]> {
        if self.watched_bands.is_empty() {
            None
        } else {
            Some(&self.watched_bands)
        }
    }

    /// Updates the watched text strips after an OCR pass finishes.
    /// Padding catches newly appearing lines adjacent to existing text while ignoring distant motion.
    pub fn update_text_bands(
        &mut self,
        block_bounds: &[RmstRect],
        frame_width: f32,
        frame_height: f32,
        latest_luma: Option<&LumaFrame>,
    ) {
        self.watched_bands.clear();
        for rect in block_bounds {
            if !rect.is_valid() {
                continue;
            }
            let pad_x = (rect.height * 0.6).clamp(10.0, 48.0);
            let pad_y = (rect.height * 0.45).clamp(8.0, 36.0);
            let left = (rect.left() - pad_x).max(0.0);
            let top = (rect.top() - pad_y).max(0.0);
            let right = (rect.right() + pad_x).min(frame_width);
            let bottom = (rect.bottom() + pad_y).min(frame_height);
            if right > left && bottom > top {
                self.watched_bands
                    .push(RmstRect::new(left, top, right - left, bottom - top));
            }
        }

        self.pending_fp = None;
        self.unsettled_polls = 0;
        self.quiet_polls_since_read = 0;
        self.has_ever_read = true;

        // Re-baseline fingerprint against the new text bands immediately so the very next
        // quiet frame does not fire a redundant second OCR pass.
        if let Some(luma) = latest_luma {
            self.last_read_fp = Some(FrameFingerprint::capture_luma(luma, self.watched_bands()));
        } else {
            self.last_read_fp = None;
        }
    }

    pub fn evaluate(&mut self, current: FrameFingerprint) -> StateDecision {
        let watching_bands = !self.watched_bands.is_empty();

        if !self.has_ever_read || self.last_read_fp.is_none() {
            self.last_read_fp = Some(current);
            self.has_ever_read = true;
            self.quiet_polls_since_read = 0;
            return StateDecision {
                changed: true,
                changed_percent: 100,
                should_ocr: true,
                watching_bands,
                reason: RmstReadReason::Initial,
            };
        }

        let (differs_from_read, pct) = self.last_read_fp.as_ref().unwrap().differs(&current);

        if !differs_from_read {
            self.pending_fp = None;
            self.unsettled_polls = 0;
            self.quiet_polls_since_read += 1;

            // Periodic full rescan while watching bands catches text appearing outside current strips.
            if watching_bands && self.quiet_polls_since_read >= FULL_RESCAN_POLLS {
                self.quiet_polls_since_read = 0;
                return StateDecision {
                    changed: false,
                    changed_percent: pct,
                    should_ocr: true,
                    watching_bands,
                    reason: RmstReadReason::FullRescan,
                };
            }

            if !watching_bands && self.quiet_polls_since_read >= IDLE_SCAN_POLLS {
                self.quiet_polls_since_read = 0;
                return StateDecision {
                    changed: false,
                    changed_percent: pct,
                    should_ocr: true,
                    watching_bands,
                    reason: RmstReadReason::IdleScan,
                };
            }

            return StateDecision {
                changed: false,
                changed_percent: pct,
                should_ocr: false,
                watching_bands,
                reason: RmstReadReason::None,
            };
        }

        // Frame differs from last read: wait briefly for fade-in/scroll to settle,
        // but cap the wait so continuously moving video never starves recognition.
        let max_unsettled = if watching_bands {
            MAX_TEXT_UNSETTLED_POLLS
        } else {
            MAX_SEARCH_UNSETTLED_POLLS
        };

        if let Some(pending) = &self.pending_fp {
            let (still_moving, _) = pending.differs(&current);
            if !still_moving {
                // Two consecutive changed polls agree -> picture has settled!
                self.last_read_fp = Some(current);
                self.pending_fp = None;
                self.unsettled_polls = 0;
                self.quiet_polls_since_read = 0;
                return StateDecision {
                    changed: true,
                    changed_percent: pct,
                    should_ocr: true,
                    watching_bands,
                    reason: RmstReadReason::Settled,
                };
            }
        }

        self.unsettled_polls += 1;
        if self.unsettled_polls > max_unsettled {
            self.last_read_fp = Some(current);
            self.pending_fp = None;
            self.unsettled_polls = 0;
            self.quiet_polls_since_read = 0;
            return StateDecision {
                changed: true,
                changed_percent: pct,
                should_ocr: true,
                watching_bands,
                reason: RmstReadReason::UnsettledTimeout,
            };
        }

        self.pending_fp = Some(current);
        StateDecision {
            changed: true,
            changed_percent: pct,
            should_ocr: false,
            watching_bands,
            reason: RmstReadReason::None,
        }
    }
}

impl Default for RegionStateMachine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_fp(val: u8) -> FrameFingerprint {
        let pixels = vec![val; 64 * 32 * 4];
        FrameFingerprint::capture(&pixels, 64, 32, 64 * 4, None)
    }

    #[test]
    fn settles_before_triggering_ocr_and_skips_quiet_frames() {
        let mut sm = RegionStateMachine::new();
        let d1 = sm.evaluate(make_fp(20));
        assert!(d1.should_ocr);
        assert_eq!(d1.reason, RmstReadReason::Initial);

        // Same frame -> skipped.
        let d2 = sm.evaluate(make_fp(20));
        assert!(!d2.should_ocr);

        // New frame appears -> waits 1 poll to settle.
        let d3 = sm.evaluate(make_fp(200));
        assert!(d3.changed);
        assert!(!d3.should_ocr);

        // Next poll matches -> settled -> OCR fires!
        let d4 = sm.evaluate(make_fp(200));
        assert!(d4.should_ocr);
        assert_eq!(d4.reason, RmstReadReason::Settled);
    }
}
