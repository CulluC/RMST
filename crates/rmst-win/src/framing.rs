#![cfg(windows)]

use crate::capture::ScreenRegion;
use crate::i18n;
use std::cell::RefCell;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;

struct FramingState {
    hwnd: HWND,
    virt_x: i32,
    virt_y: i32,
    virt_w: i32,
    virt_h: i32,
    dragging: bool,
    start_x: i32,
    start_y: i32,
    cur_x: i32,
    cur_y: i32,
    on_complete: Option<Box<dyn FnOnce(Option<ScreenRegion>)>>,
}

thread_local! {
    static ACTIVE_FRAMING: RefCell<Option<FramingState>> = const { RefCell::new(None) };
    static FRAMING_CLASS_REGISTERED: RefCell<bool> = const { RefCell::new(false) };
}

pub fn begin_framing<F: FnOnce(Option<ScreenRegion>) + 'static>(on_complete: F) {
    // Cancel any existing framing window first.
    cancel_framing();

    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else {
            on_complete(None);
            return;
        };
        let class_name = w!("RMSTFramingScrim");
        FRAMING_CLASS_REGISTERED.with(|reg| {
            if !*reg.borrow() {
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(framing_wnd_proc),
                    hInstance: hinst.into(),
                    hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
                    lpszClassName: class_name,
                    ..Default::default()
                };
                RegisterClassExW(&wc);
                *reg.borrow_mut() = true;
            }
        });

        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name,
            w!("RMST Select Region"),
            WS_POPUP,
            vx,
            vy,
            vw,
            vh,
            None,
            None,
            hinst,
            None,
        ) else {
            on_complete(None);
            return;
        };

        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);

        ACTIVE_FRAMING.with(|cell| {
            *cell.borrow_mut() = Some(FramingState {
                hwnd,
                virt_x: vx,
                virt_y: vy,
                virt_w: vw,
                virt_h: vh,
                dragging: false,
                start_x: 0,
                start_y: 0,
                cur_x: 0,
                cur_y: 0,
                on_complete: Some(Box::new(on_complete)),
            });
        });

        render_framing();
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn cancel_framing() {
    finish_framing(None);
}

fn finish_framing(result: Option<ScreenRegion>) {
    let cb = ACTIVE_FRAMING.with(|cell| {
        if let Some(mut st) = cell.borrow_mut().take() {
            unsafe {
                let _ = ReleaseCapture();
                if !st.hwnd.0.is_null() {
                    let _ = DestroyWindow(st.hwnd);
                }
            }
            st.on_complete.take()
        } else {
            None
        }
    });
    if let Some(cb) = cb {
        cb(result);
    }
}

fn render_framing() {
    ACTIVE_FRAMING.with(|cell| {
        let borrow = cell.borrow();
        let Some(st) = borrow.as_ref() else { return };
        let w = st.virt_w.max(1);
        let h = st.virt_h.max(1);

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

            if let (Ok(d2d), Ok(dwrite)) = (
                D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None),
                DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED),
            ) {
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
                if let Ok(rt) = d2d.CreateDCRenderTarget(&props) {
                    let sub = RECT {
                        left: 0,
                        top: 0,
                        right: w,
                        bottom: h,
                    };
                    if rt.BindDC(mem_dc, &sub).is_ok() {
                        rt.BeginDraw();
                        // Dark scrim across all monitors
                        rt.Clear(Some(&D2D1_COLOR_F {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.42,
                        }));

                        // Selection cutout + cyan border + dimensions badge
                        if st.dragging {
                            let x0 = st.start_x.min(st.cur_x);
                            let y0 = st.start_y.min(st.cur_y);
                            let x1 = st.start_x.max(st.cur_x);
                            let y1 = st.start_y.max(st.cur_y);
                            let sw = (x1 - x0).max(1);
                            let sh = (y1 - y0).max(1);

                            let sel_rect = D2D_RECT_F {
                                left: x0 as f32,
                                top: y0 as f32,
                                right: x1 as f32,
                                bottom: y1 as f32,
                            };

                            // Clear inner region so the user sees the real content clearly
                            rt.PushAxisAlignedClip(&sel_rect, D2D1_ANTIALIAS_MODE_ALIASED);
                            rt.Clear(Some(&D2D1_COLOR_F {
                                r: 0.0,
                                g: 0.0,
                                b: 0.0,
                                a: 0.04,
                            }));
                            rt.PopAxisAlignedClip();

                            if let Ok(cyan) = rt.CreateSolidColorBrush(
                                &D2D1_COLOR_F {
                                    r: 0.20,
                                    g: 0.85,
                                    b: 1.0,
                                    a: 0.96,
                                },
                                None,
                            ) {
                                rt.DrawRectangle(&sel_rect, &cyan, 2.5, None);
                            }

                            let label = format!("{sw} × {sh} px");
                            draw_badge(
                                &rt,
                                &dwrite,
                                &label,
                                (x0 + 6).min(w - 130) as f32,
                                (y0 - 30).max(8) as f32,
                            );
                        }

                        // Top-center hint pill on primary monitor
                        let pri_w = GetSystemMetrics(SM_CXSCREEN).max(640);
                        let hint_x = (-st.virt_x + pri_w / 2) as f32;
                        let hint_y = (-st.virt_y + 28) as f32;
                        draw_centered_hint(&rt, &dwrite, i18n::framing_hint(), hint_x, hint_y);

                        let _ = rt.EndDraw(None, None);
                    }
                }
            }

            let pt_src = POINT { x: 0, y: 0 };
            let pt_dst = POINT {
                x: st.virt_x,
                y: st.virt_y,
            };
            let sz = SIZE { cx: w, cy: h };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                st.hwnd,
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
    });
}

unsafe fn draw_badge(
    rt: &ID2D1DCRenderTarget,
    dwrite: &IDWriteFactory,
    text: &str,
    x: f32,
    y: f32,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let font = HSTRING::from("Segoe UI");
    let loc = HSTRING::from("en-US");
    let Ok(fmt) = dwrite.CreateTextFormat(
        PCWSTR(font.as_ptr()),
        None,
        DWRITE_FONT_WEIGHT_BOLD,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        13.0,
        PCWSTR(loc.as_ptr()),
    ) else {
        return;
    };
    let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    let rect = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x,
            top: y,
            right: x + 116.0,
            bottom: y + 24.0,
        },
        radiusX: 6.0,
        radiusY: 6.0,
    };
    if let Ok(bg) = rt.CreateSolidColorBrush(
        &D2D1_COLOR_F { r: 0.06, g: 0.08, b: 0.12, a: 0.90 },
        None,
    ) {
        rt.FillRoundedRectangle(&rect, &bg);
    }
    if let (Ok(layout), Ok(fg)) = (
        dwrite.CreateTextLayout(&wide, &fmt, 116.0, 24.0),
        rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.25, g: 0.90, b: 1.0, a: 1.0 }, None),
    ) {
        rt.DrawTextLayout(D2D_POINT_2F { x, y }, &layout, &fg, D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }
}

unsafe fn draw_centered_hint(
    rt: &ID2D1DCRenderTarget,
    dwrite: &IDWriteFactory,
    text: &str,
    center_x: f32,
    y: f32,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let font = HSTRING::from("Microsoft YaHei UI");
    let loc = HSTRING::from("en-US");
    let Ok(fmt) = dwrite.CreateTextFormat(
        PCWSTR(font.as_ptr()),
        None,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        15.0,
        PCWSTR(loc.as_ptr()),
    ) else {
        return;
    };
    let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    let box_w = 560.0f32;
    let left = (center_x - box_w * 0.5).max(12.0);
    let rect = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left,
            top: y,
            right: left + box_w,
            bottom: y + 36.0,
        },
        radiusX: 10.0,
        radiusY: 10.0,
    };
    if let Ok(bg) = rt.CreateSolidColorBrush(
        &D2D1_COLOR_F { r: 0.08, g: 0.10, b: 0.14, a: 0.88 },
        None,
    ) {
        rt.FillRoundedRectangle(&rect, &bg);
    }
    if let (Ok(layout), Ok(fg)) = (
        dwrite.CreateTextLayout(&wide, &fmt, box_w, 36.0),
        rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, None),
    ) {
        rt.DrawTextLayout(
            D2D_POINT_2F { x: left, y },
            &layout,
            &fg,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
    }
}

unsafe extern "system" fn framing_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            ACTIVE_FRAMING.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.dragging = true;
                    st.start_x = x;
                    st.start_y = y;
                    st.cur_x = x;
                    st.cur_y = y;
                }
            });
            SetCapture(hwnd);
            render_framing();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut should_redraw = false;
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            ACTIVE_FRAMING.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if st.dragging {
                        st.cur_x = x;
                        st.cur_y = y;
                        should_redraw = true;
                    }
                }
            });
            if should_redraw {
                render_framing();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let region = ACTIVE_FRAMING.with(|cell| {
                let b = cell.borrow();
                b.as_ref().and_then(|st| {
                    if !st.dragging {
                        return None;
                    }
                    let x0 = st.start_x.min(st.cur_x);
                    let y0 = st.start_y.min(st.cur_y);
                    let w = (st.start_x - st.cur_x).abs();
                    let h = (st.start_y - st.cur_y).abs();
                    if w >= 24 && h >= 24 {
                        Some(ScreenRegion {
                            x: st.virt_x + x0,
                            y: st.virt_y + y0,
                            width: w,
                            height: h,
                        })
                    } else {
                        None
                    }
                })
            });
            finish_framing(region);
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            finish_framing(None);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                finish_framing(None);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
