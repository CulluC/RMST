use crate::inpaint::RepairedPatch;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RmstColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl RmstColor {
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const DARK_BG: Self = Self::rgba(20, 24, 32, 235);
    pub const LIGHT_TEXT: Self = Self::rgba(248, 250, 252, 255);
    pub const DARK_TEXT: Self = Self::rgba(18, 20, 24, 255);
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RmstRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl RmstRect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width: width.max(0.0),
            height: height.max(0.0),
        }
    }

    pub fn left(&self) -> f32 {
        self.x
    }

    pub fn top(&self) -> f32 {
        self.y
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn center_x(&self) -> f32 {
        self.x + self.width * 0.5
    }

    pub fn center_y(&self) -> f32 {
        self.y + self.height * 0.5
    }

    pub fn union(&self, other: &RmstRect) -> RmstRect {
        let left = self.left().min(other.left());
        let top = self.top().min(other.top());
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        RmstRect::new(left, top, right - left, bottom - top)
    }

    pub fn is_valid(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RmstReadReason {
    None = 0,
    Initial = 1,
    Settled = 2,
    UnsettledTimeout = 3,
    FullRescan = 4,
    IdleScan = 5,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RmstFrameStats {
    pub frame_index: u64,
    pub width: u32,
    pub height: u32,
    pub mean_luma: u8,
    pub changed: bool,
    pub changed_percent: u8,
    pub should_ocr: bool,
    pub watching_bands: bool,
    pub reason: RmstReadReason,
}

#[derive(Debug, Clone)]
pub struct RawOcrLine {
    pub text: String,
    pub bounds: RmstRect,
    pub confidence: f32,
}

#[derive(Debug, Clone)]
pub struct OcrTextBlock {
    pub text: String,
    pub bounds: RmstRect,
    pub line_count: u32,
    pub glyph_height: f32,
    pub confidence: f32,
    pub bg_color: RmstColor,
    pub text_color: RmstColor,
    pub patch: Option<RepairedPatch>,
}
