#![cfg(windows)]

use crate::capture::ScreenRegion;
use crate::i18n;
use crate::translator::TranslatedTextBlock;
use rmst_core::types::{RmstColor, RmstFrameStats};
use std::cell::RefCell;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone)]
pub struct OverlayRenderState {
    pub blocks: Vec<TranslatedTextBlock>,
    pub frame_width: u32,
    pub frame_height: u32,
    pub showing_original: bool,
    pub natural_background: bool,
    pub error_banner: Option<String>,
    pub status_hint: Option<String>,
}

impl Default for OverlayRenderState {
    fn default() -> Self {
        Self {
            blocks: Vec::new(),
            frame_width: 1,
            frame_height: 1,
            showing_original: false,
            natural_background: true,
            error_banner: None,
            status_hint: Some(i18n::status_starting_overlay().to_string()),
        }
    }
}

struct D2DResources {
    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
}

thread_local! {
    static D2D_RES: RefCell<Option<D2DResources>> = const { RefCell::new(None) };
    static OVERLAY_CLASS_REGISTERED: RefCell<bool> = const { RefCell::new(false) };
}

fn with_d2d<F, R>(f: F) -> Option<R>
where
    F: FnOnce(&D2DResources) -> Option<R>,
{
    D2D_RES.with(|cell| {
        let mut opt = cell.borrow_mut();
        if opt.is_none() {
            unsafe {
                let d2d: ID2D1Factory =
                    D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
                let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
                *opt = Some(D2DResources {
                    d2d_factory: d2d,
                    dwrite_factory: dwrite,
                });
            }
        }
        opt.as_ref().and_then(f)
    })
}

pub struct TranslationOverlay {
    hwnd: HWND,
    region: ScreenRegion,
    state: OverlayRenderState,
    paused: bool,
    hidden: bool,
    last_changed: bool,
}

impl TranslationOverlay {
    pub fn create(region: ScreenRegion) -> Result<Self, String> {
        unsafe {
            let hinst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let class_name = w!("RMSTTranslationOverlay");
            OVERLAY_CLASS_REGISTERED.with(|reg| {
                if !*reg.borrow() {
                    let wc = WNDCLASSEXW {
                        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                        style: CS_HREDRAW | CS_VREDRAW,
                        lpfnWndProc: Some(overlay_wnd_proc),
                        hInstance: hinst.into(),
                        lpszClassName: class_name,
                        ..Default::default()
                    };
                    RegisterClassExW(&wc);
                    *reg.borrow_mut() = true;
                }
            });

            let ex_style = WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE;

            let hwnd = CreateWindowExW(
                ex_style,
                class_name,
                w!("RMST Overlay"),
                WS_POPUP,
                region.x,
                region.y,
                region.width.max(1),
                region.height.max(1),
                None,
                None,
                hinst,
                None,
            )
            .map_err(|e| format!("CreateWindowExW overlay: {e}"))?;

            // Exclude our own translation overlay from WGC & GDI screen capture!
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

            let overlay = Self {
                hwnd,
                region,
                state: OverlayRenderState::default(),
                paused: false,
                hidden: false,
                last_changed: false,
            };
            overlay.redraw();
            Ok(overlay)
        }
    }

    pub fn update_state(&mut self, state: OverlayRenderState) {
        self.state = state;
        self.redraw();
    }

    pub fn update_frame_stats(&mut self, stats: &RmstFrameStats, paused: bool) {
        if self.paused != paused || self.last_changed != stats.changed {
            self.paused = paused;
            self.last_changed = stats.changed;
            self.redraw();
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused != paused {
            self.paused = paused;
            self.redraw();
        }
    }

    pub fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
        unsafe {
            let _ = ShowWindow(
                self.hwnd,
                if hidden { SW_HIDE } else { SW_SHOWNOACTIVATE },
            );
        }
        if !hidden {
            self.redraw();
        }
    }

    pub fn redraw(&self) {
        if self.hidden || self.hwnd.0.is_null() {
            return;
        }
        let w = self.region.width.max(1);
        let h = self.region.height.max(1);

        unsafe {
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let Ok(hbmp) = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(mem_dc);
                ReleaseDC(None, screen_dc);
                return;
            };
            let old = SelectObject(mem_dc, hbmp);
            if !bits.is_null() {
                std::ptr::write_bytes(bits as *mut u8, 0, (w * h * 4) as usize);
            }

            self.render_into_dc(mem_dc, w, h);

            let pt_src = POINT { x: 0, y: 0 };
            let pt_dst = POINT {
                x: self.region.x,
                y: self.region.y,
            };
            let sz = SIZE { cx: w, cy: h };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };

            let _ = UpdateLayeredWindow(
                self.hwnd,
                screen_dc,
                Some(&pt_dst),
                Some(&sz),
                mem_dc,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );

            SelectObject(mem_dc, old);
            let _ = DeleteObject(hbmp);
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
        }
    }

    fn render_into_dc(&self, hdc: HDC, w: i32, h: i32) {
        let _ = with_d2d(|res| unsafe {
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt: ID2D1DCRenderTarget = res.d2d_factory.CreateDCRenderTarget(&props).ok()?;
            let subrect = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            rt.BindDC(hdc, &subrect).ok()?;

            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            let scale_x = w as f32 / (self.state.frame_width.max(1) as f32);
            let scale_y = h as f32 / (self.state.frame_height.max(1) as f32);

            // 1. Draw each translated text block
            for tb in &self.state.blocks {
                let b = &tb.original;
                let rx = b.bounds.x * scale_x;
                let ry = b.bounds.y * scale_y;
                let rw = (b.bounds.width * scale_x).max(20.0);
                let rh = (b.bounds.height * scale_y).max(16.0);

                // Background plate: Rust feathered inpainted patch OR adaptive rounded color plate
                let mut drew_patch = false;
                if self.state.natural_background {
                    if let Some(patch) = &b.patch {
                        if patch.width > 0 && patch.height > 0 {
                            let bgra = rgba_to_bgra(&patch.rgba);
                            let bmp_props = D2D1_BITMAP_PROPERTIES {
                                pixelFormat: D2D1_PIXEL_FORMAT {
                                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                                },
                                dpiX: 96.0,
                                dpiY: 96.0,
                            };
                            let bmp_size = D2D_SIZE_U {
                                width: patch.width,
                                height: patch.height,
                            };
                            if let Ok(bitmap) = rt.CreateBitmap(
                                bmp_size,
                                Some(bgra.as_ptr() as *const core::ffi::c_void),
                                patch.width * 4,
                                &bmp_props,
                            ) {
                                let dst = D2D_RECT_F {
                                    left: patch.bounds.x * scale_x,
                                    top: patch.bounds.y * scale_y,
                                    right: (patch.bounds.x + patch.bounds.width) * scale_x,
                                    bottom: (patch.bounds.y + patch.bounds.height) * scale_y,
                                };
                                rt.DrawBitmap(
                                    &bitmap,
                                    Some(&dst),
                                    1.0,
                                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                                    None,
                                );
                                drew_patch = true;
                            }
                        }
                    }
                }

                if !drew_patch {
                    let pad = 4.0f32;
                    let plate_rect = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: (rx - pad).max(0.0),
                            top: (ry - pad).max(0.0),
                            right: (rx + rw + pad).min(w as f32),
                            bottom: (ry + rh + pad).min(h as f32),
                        },
                        radiusX: 6.0,
                        radiusY: 6.0,
                    };
                    let bg_col = color_f(b.bg_color, 0.94);
                    if let Ok(brush) = rt.CreateSolidColorBrush(&bg_col, None) {
                        rt.FillRoundedRectangle(&plate_rect, &brush);
                    }
                }

                // Draw auto-fitted text
                let display_text = if self.state.showing_original {
                    tb.original.text.as_str()
                } else {
                    tb.translated_text.as_str()
                };
                if !display_text.trim().is_empty() {
                    let fg_col = if tb.untranslated {
                        D2D1_COLOR_F {
                            r: 0.96,
                            g: 0.72,
                            b: 0.30,
                            a: 1.0,
                        }
                    } else {
                        color_f(b.text_color, 1.0)
                    };
                    let text_rect = D2D_RECT_F {
                        left: rx,
                        top: ry,
                        right: rx + rw,
                        bottom: ry + rh,
                    };
                    let base_font = (b.glyph_height * scale_y * 0.88).clamp(11.0, 44.0);
                    draw_fitted_text(
                        &rt,
                        &res.dwrite_factory,
                        display_text,
                        text_rect,
                        base_font,
                        fg_col,
                    );
                }
            }

            // 2. Subtle status hint pill if no blocks yet
            if self.state.blocks.is_empty() {
                if let Some(hint) = &self.state.status_hint {
                    draw_pill(
                        &rt,
                        &res.dwrite_factory,
                        hint,
                        w as f32,
                        10.0,
                        D2D1_COLOR_F { r: 0.08, g: 0.10, b: 0.14, a: 0.84 },
                        D2D1_COLOR_F { r: 0.92, g: 0.95, b: 1.0, a: 1.0 },
                    );
                }
            }

            // 3. Error banner at top if translation failed
            if let Some(err) = &self.state.error_banner {
                draw_pill(
                    &rt,
                    &res.dwrite_factory,
                    err,
                    w as f32,
                    8.0,
                    D2D1_COLOR_F { r: 0.78, g: 0.14, b: 0.18, a: 0.92 },
                    D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
                );
            }

            // 4. Subtle region frame border
            let border_color = if self.paused {
                D2D1_COLOR_F { r: 0.95, g: 0.68, b: 0.18, a: 0.85 }
            } else if self.last_changed {
                D2D1_COLOR_F { r: 0.25, g: 0.90, b: 0.55, a: 0.85 }
            } else {
                D2D1_COLOR_F { r: 0.22, g: 0.78, b: 0.98, a: 0.70 }
            };
            if let Ok(border_brush) = rt.CreateSolidColorBrush(&border_color, None) {
                let border_rect = D2D_RECT_F {
                    left: 1.0,
                    top: 1.0,
                    right: (w as f32 - 1.0).max(2.0),
                    bottom: (h as f32 - 1.0).max(2.0),
                };
                rt.DrawRectangle(&border_rect, &border_brush, 2.0, None);
            }

            let _ = rt.EndDraw(None, None);
            Some(())
        });
    }

    pub fn destroy(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND(std::ptr::null_mut());
        }
    }
}

impl Drop for TranslationOverlay {
    fn drop(&mut self) {
        self.destroy();
    }
}

fn rgba_to_bgra(rgba: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; rgba.len()];
    for (src, dst) in rgba.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = src[3];
    }
    out
}

fn color_f(c: RmstColor, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r as f32 / 255.0,
        g: c.g as f32 / 255.0,
        b: c.b as f32 / 255.0,
        a: alpha,
    }
}

unsafe fn draw_fitted_text(
    rt: &ID2D1DCRenderTarget,
    dwrite: &IDWriteFactory,
    text: &str,
    rect: D2D_RECT_F,
    start_size: f32,
    color: D2D1_COLOR_F,
) {
    let box_w = (rect.right - rect.left).max(16.0);
    let box_h = (rect.bottom - rect.top).max(14.0);
    let wide: Vec<u16> = text.encode_utf16().collect();
    let font_name = HSTRING::from("Microsoft YaHei UI");
    let locale = HSTRING::from("en-US");

    let mut chosen_layout: Option<IDWriteTextLayout> = None;
    let mut size = start_size.clamp(11.0, 44.0);

    for _ in 0..8 {
        let Ok(format) = dwrite.CreateTextFormat(
            PCWSTR(font_name.as_ptr()),
            None,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            PCWSTR(locale.as_ptr()),
        ) else {
            break;
        };
        let _ = format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);

        if let Ok(layout) = dwrite.CreateTextLayout(&wide, &format, box_w, box_h) {
            let mut metrics = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut metrics).is_ok() {
                if metrics.height <= box_h * 1.05 || size <= 10.5 {
                    chosen_layout = Some(layout);
                    break;
                }
            }
            chosen_layout = Some(layout);
        }
        size = (size * 0.85).max(10.0);
    }

    if let (Some(layout), Ok(brush)) = (chosen_layout, rt.CreateSolidColorBrush(&color, None)) {
        rt.PushAxisAlignedClip(&rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        rt.DrawTextLayout(
            D2D_POINT_2F {
                x: rect.left,
                y: rect.top,
            },
            &layout,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
        rt.PopAxisAlignedClip();
    }
}

unsafe fn draw_pill(
    rt: &ID2D1DCRenderTarget,
    dwrite: &IDWriteFactory,
    text: &str,
    canvas_w: f32,
    top_y: f32,
    bg: D2D1_COLOR_F,
    fg: D2D1_COLOR_F,
) {
    let max_w = (canvas_w - 20.0).max(80.0);
    let wide: Vec<u16> = text.encode_utf16().collect();
    let font_name = HSTRING::from("Microsoft YaHei UI");
    let locale = HSTRING::from("en-US");
    let Ok(format) = dwrite.CreateTextFormat(
        PCWSTR(font_name.as_ptr()),
        None,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        13.0,
        PCWSTR(locale.as_ptr()),
    ) else {
        return;
    };
    let _ = format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    let Ok(layout) = dwrite.CreateTextLayout(&wide, &format, max_w - 20.0, 28.0) else {
        return;
    };
    let mut m = DWRITE_TEXT_METRICS::default();
    if layout.GetMetrics(&mut m).is_err() {
        return;
    }
    let pill_w = (m.width + 24.0).clamp(80.0, max_w);
    let pill_h = (m.height + 10.0).clamp(24.0, 48.0);
    let left = ((canvas_w - pill_w) * 0.5).max(8.0);
    let r = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left,
            top: top_y,
            right: left + pill_w,
            bottom: top_y + pill_h,
        },
        radiusX: 8.0,
        radiusY: 8.0,
    };
    if let Ok(bg_brush) = rt.CreateSolidColorBrush(&bg, None) {
        rt.FillRoundedRectangle(&r, &bg_brush);
    }
    if let Ok(fg_brush) = rt.CreateSolidColorBrush(&fg, None) {
        rt.DrawTextLayout(
            D2D_POINT_2F {
                x: left + (pill_w - (max_w - 20.0)) * 0.5,
                y: top_y + (pill_h - 28.0) * 0.5,
            },
            &layout,
            &fg_brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
