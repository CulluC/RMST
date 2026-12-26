#![cfg(windows)]

use crate::capture::ScreenRegion;
use crate::i18n;
use crate::settings::{
    SourceLanguage, TargetLanguage, TextOrientation, TranslationProviderKind, TranslationSettings,
};
use std::cell::RefCell;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum ControlBarAction {
    ChangeOrientation(TextOrientation),
    ChangeSourceLanguage(SourceLanguage),
    ChangeTargetLanguage(TargetLanguage),
    ChangeProvider(TranslationProviderKind),
    ToggleNaturalBg,
    ToggleOriginal,
    TogglePause,
    ToggleHide,
    OpenSettings,
    Stop,
}

const ID_CMB_ORIENT: i32 = 1001;
const ID_CMB_SOURCE: i32 = 1002;
const ID_CMB_TARGET: i32 = 1003;
const ID_CMB_PROVIDER: i32 = 1004;
const ID_BTN_BLEND: i32 = 1005;
const ID_BTN_ORIG: i32 = 1006;
const ID_BTN_PAUSE: i32 = 1007;
const ID_BTN_HIDE: i32 = 1008;
const ID_BTN_SETTINGS: i32 = 1009;
const ID_BTN_STOP: i32 = 1010;
const ID_LBL_STATUS: i32 = 1011;

struct BarControls {
    hwnd: HWND,
    font: HFONT,
    bg_brush: HBRUSH,
    cmb_orient: HWND,
    cmb_source: HWND,
    cmb_target: HWND,
    cmb_provider: HWND,
    lbl_status: HWND,
    btn_blend: HWND,
    btn_orig: HWND,
    btn_pause: HWND,
    btn_hide: HWND,
    btn_settings: HWND,
    btn_stop: HWND,
    on_action: Box<dyn Fn(ControlBarAction)>,
}

thread_local! {
    static BAR_STATE: RefCell<Option<BarControls>> = const { RefCell::new(None) };
    static BAR_CLASS_REGISTERED: RefCell<bool> = const { RefCell::new(false) };
}

pub struct FloatingControlBar;

impl FloatingControlBar {
    pub fn show<F: Fn(ControlBarAction) + 'static>(
        region: ScreenRegion,
        settings: &TranslationSettings,
        on_action: F,
    ) -> Result<Self, String> {
        Self::close_active();

        unsafe {
            let hinst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let class_name = w!("RMSTFloatingControlBar");
            BAR_CLASS_REGISTERED.with(|reg| {
                if !*reg.borrow() {
                    let wc = WNDCLASSEXW {
                        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                        style: CS_HREDRAW | CS_VREDRAW,
                        lpfnWndProc: Some(bar_wnd_proc),
                        hInstance: hinst.into(),
                        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                        lpszClassName: class_name,
                        ..Default::default()
                    };
                    RegisterClassExW(&wc);
                    *reg.borrow_mut() = true;
                }
            });

            let bar_w = 796;
            let bar_h = 38;
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(800);
            let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(600);

            let bar_x = region.x.clamp(vx + 8, vx + vw - bar_w - 8);
            let bar_y = if region.y - bar_h - 8 >= vy + 8 {
                region.y - bar_h - 8
            } else {
                (region.y + region.height + 8).min(vy + vh - bar_h - 8)
            };

            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name,
                w!("RMST Controls"),
                WS_POPUP | WS_BORDER | WS_CLIPCHILDREN,
                bar_x,
                bar_y,
                bar_w,
                bar_h,
                None,
                None,
                hinst,
                None,
            )
            .map_err(|e| format!("CreateWindowExW control bar: {e}"))?;

            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);

            let font = CreateFontW(
                -13,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                OUT_DEFAULT_PRECIS.0 as u32,
                CLIP_DEFAULT_PRECIS.0 as u32,
                CLEARTYPE_QUALITY.0 as u32,
                FF_DONTCARE.0 as u32,
                w!("Segoe UI"),
            );
            let bg_brush = CreateSolidBrush(COLORREF(0x00241F1B)); // dark slate RGB(27,31,36)

            let mut x = 8;
            let cmb_orient = make_combo(hwnd, hinst.into(), font, ID_CMB_ORIENT, x, 6, 68, 120);
            x += 72;
            let cmb_source = make_combo(hwnd, hinst.into(), font, ID_CMB_SOURCE, x, 6, 68, 180);
            x += 71;
            let _arrow = make_static(hwnd, hinst.into(), font, 0, "→", x, 9, 16, 20);
            x += 18;
            let cmb_target = make_combo(hwnd, hinst.into(), font, ID_CMB_TARGET, x, 6, 68, 180);
            x += 72;
            let cmb_provider = make_combo(hwnd, hinst.into(), font, ID_CMB_PROVIDER, x, 6, 86, 140);
            x += 92;
            let lbl_status = make_static(hwnd, hinst.into(), font, ID_LBL_STATUS, i18n::status_ready(), x, 9, 128, 20);
            x += 132;
            let btn_blend = make_button(hwnd, hinst.into(), font, ID_BTN_BLEND, i18n::btn_blend(), x, 6, 54, 24);
            x += 58;
            let btn_orig = make_button(hwnd, hinst.into(), font, ID_BTN_ORIG, i18n::btn_original(), x, 6, 50, 24);
            x += 54;
            let btn_pause = make_button(hwnd, hinst.into(), font, ID_BTN_PAUSE, i18n::btn_pause(), x, 6, 56, 24);
            x += 60;
            let btn_hide = make_button(hwnd, hinst.into(), font, ID_BTN_HIDE, i18n::btn_hide(), x, 6, 50, 24);
            x += 54;
            let btn_settings = make_button(hwnd, hinst.into(), font, ID_BTN_SETTINGS, i18n::btn_settings(), x, 6, 58, 24);
            x += 62;
            let btn_stop = make_button(hwnd, hinst.into(), font, ID_BTN_STOP, i18n::btn_stop(), x, 6, 46, 24);

            let controls = BarControls {
                hwnd,
                font,
                bg_brush,
                cmb_orient,
                cmb_source,
                cmb_target,
                cmb_provider,
                lbl_status,
                btn_blend,
                btn_orig,
                btn_pause,
                btn_hide,
                btn_settings,
                btn_stop,
                on_action: Box::new(on_action),
            };

            populate_combos(&controls, settings);
            BAR_STATE.with(|cell| {
                *cell.borrow_mut() = Some(controls);
            });

            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(Self)
        }
    }

    pub fn sync_settings(&self, settings: &TranslationSettings) {
        BAR_STATE.with(|cell| {
            if let Some(c) = cell.borrow().as_ref() {
                unsafe {
                    populate_combos(c, settings);
                    let blend_txt = if settings.natural_background {
                        format!("✓ {}", i18n::btn_blend())
                    } else {
                        i18n::btn_blend().to_string()
                    };
                    set_wnd_text(c.btn_blend, &blend_txt);
                    set_wnd_text(c.btn_settings, i18n::btn_settings());
                    set_wnd_text(c.btn_stop, i18n::btn_stop());
                }
            }
        });
    }

    pub fn update_state(
        &self,
        paused: bool,
        hidden: bool,
        showing_original: bool,
        natural_bg: bool,
        status: &str,
    ) {
        BAR_STATE.with(|cell| {
            if let Some(c) = cell.borrow().as_ref() {
                unsafe {
                    let blend_txt = if natural_bg {
                        format!("✓ {}", i18n::btn_blend())
                    } else {
                        i18n::btn_blend().to_string()
                    };
                    set_wnd_text(c.btn_blend, &blend_txt);
                    set_wnd_text(
                        c.btn_orig,
                        if showing_original {
                            i18n::btn_translated()
                        } else {
                            i18n::btn_original()
                        },
                    );
                    set_wnd_text(
                        c.btn_pause,
                        if paused {
                            i18n::btn_resume()
                        } else {
                            i18n::btn_pause()
                        },
                    );
                    set_wnd_text(
                        c.btn_hide,
                        if hidden {
                            i18n::btn_show()
                        } else {
                            i18n::btn_hide()
                        },
                    );
                    set_wnd_text(c.lbl_status, status);
                    let _ = InvalidateRect(c.lbl_status, None, true);
                }
            }
        });
    }

    pub fn close_active() {
        BAR_STATE.with(|cell| {
            if let Some(c) = cell.borrow_mut().take() {
                unsafe {
                    let _ = DestroyWindow(c.hwnd);
                    let _ = DeleteObject(c.font);
                    let _ = DeleteObject(c.bg_brush);
                }
            }
        });
    }
}

impl Drop for FloatingControlBar {
    fn drop(&mut self) {
        Self::close_active();
    }
}

unsafe fn populate_combos(c: &BarControls, settings: &TranslationSettings) {
    refill_combo(
        c.cmb_orient,
        &TextOrientation::ALL.map(|o| o.short_name()),
        TextOrientation::ALL
            .iter()
            .position(|&o| o == settings.orientation)
            .unwrap_or(0),
    );
    refill_combo(
        c.cmb_source,
        &SourceLanguage::ALL.map(|s| s.short_name()),
        SourceLanguage::ALL
            .iter()
            .position(|&s| s == settings.source_language)
            .unwrap_or(0),
    );
    refill_combo(
        c.cmb_target,
        &TargetLanguage::ALL.map(|t| t.short_name()),
        TargetLanguage::ALL
            .iter()
            .position(|&t| t == settings.target_language)
            .unwrap_or(0),
    );
    refill_combo(
        c.cmb_provider,
        &TranslationProviderKind::ALL.map(|p| p.short_name()),
        TranslationProviderKind::ALL
            .iter()
            .position(|&p| p == settings.provider)
            .unwrap_or(0),
    );
}

unsafe fn refill_combo(hwnd: HWND, items: &[&str], selected: usize) {
    SendMessageW(hwnd, CB_RESETCONTENT, WPARAM(0), LPARAM(0));
    for item in items {
        let w = HSTRING::from(*item);
        SendMessageW(hwnd, CB_ADDSTRING, WPARAM(0), LPARAM(w.as_ptr() as isize));
    }
    SendMessageW(hwnd, CB_SETCURSEL, WPARAM(selected), LPARAM(0));
}

unsafe fn set_wnd_text(hwnd: HWND, text: &str) {
    let w = HSTRING::from(text);
    let _ = SetWindowTextW(hwnd, PCWSTR(w.as_ptr()));
}

unsafe fn make_combo(
    parent: HWND,
    hinst: windows::Win32::Foundation::HINSTANCE,
    font: HFONT,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> HWND {
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("COMBOBOX"),
        PCWSTR::null(),
        WS_CHILD | WS_VISIBLE | WINDOW_STYLE(CBS_DROPDOWNLIST as u32 | WS_VSCROLL.0),
        x,
        y,
        w,
        h,
        parent,
        HMENU(id as isize as *mut core::ffi::c_void),
        hinst,
        None,
    )
    .unwrap_or_default();
    SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
    hwnd
}

unsafe fn make_button(
    parent: HWND,
    hinst: windows::Win32::Foundation::HINSTANCE,
    font: HFONT,
    id: i32,
    title: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> HWND {
    let txt = HSTRING::from(title);
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("BUTTON"),
        PCWSTR(txt.as_ptr()),
        WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32),
        x,
        y,
        w,
        h,
        parent,
        HMENU(id as isize as *mut core::ffi::c_void),
        hinst,
        None,
    )
    .unwrap_or_default();
    SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
    hwnd
}

unsafe fn make_static(
    parent: HWND,
    hinst: windows::Win32::Foundation::HINSTANCE,
    font: HFONT,
    id: i32,
    title: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> HWND {
    let txt = HSTRING::from(title);
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("STATIC"),
        PCWSTR(txt.as_ptr()),
        WS_CHILD | WS_VISIBLE,
        x,
        y,
        w,
        h,
        parent,
        HMENU(id as isize as *mut core::ffi::c_void),
        hinst,
        None,
    )
    .unwrap_or_default();
    SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
    hwnd
}

unsafe extern "system" fn bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            // Allow dragging the floating bar by grabbing any empty area
            LRESULT(HTCAPTION as isize)
        }
        WM_ERASEBKGND => {
            let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
            let mut rc = windows::Win32::Foundation::RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            BAR_STATE.with(|cell| {
                if let Some(c) = cell.borrow().as_ref() {
                    FillRect(hdc, &rc, c.bg_brush);
                }
            });
            LRESULT(1)
        }
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
            SetTextColor(hdc, COLORREF(0x00EAEAEA));
            SetBkMode(hdc, TRANSPARENT);
            let brush = BAR_STATE.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|c| c.bg_brush.0 as isize)
                    .unwrap_or(0)
            });
            LRESULT(brush)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let action = match (id, code) {
                (ID_CMB_ORIENT, c) if c == CBN_SELCHANGE => BAR_STATE.with(|cell| {
                    cell.borrow().as_ref().and_then(|b| {
                        let idx = SendMessageW(b.cmb_orient, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
                        TextOrientation::ALL.get(idx).copied().map(ControlBarAction::ChangeOrientation)
                    })
                }),
                (ID_CMB_SOURCE, c) if c == CBN_SELCHANGE => BAR_STATE.with(|cell| {
                    cell.borrow().as_ref().and_then(|b| {
                        let idx = SendMessageW(b.cmb_source, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
                        SourceLanguage::ALL.get(idx).copied().map(ControlBarAction::ChangeSourceLanguage)
                    })
                }),
                (ID_CMB_TARGET, c) if c == CBN_SELCHANGE => BAR_STATE.with(|cell| {
                    cell.borrow().as_ref().and_then(|b| {
                        let idx = SendMessageW(b.cmb_target, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
                        TargetLanguage::ALL.get(idx).copied().map(ControlBarAction::ChangeTargetLanguage)
                    })
                }),
                (ID_CMB_PROVIDER, c) if c == CBN_SELCHANGE => BAR_STATE.with(|cell| {
                    cell.borrow().as_ref().and_then(|b| {
                        let idx = SendMessageW(b.cmb_provider, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
                        TranslationProviderKind::ALL.get(idx).copied().map(ControlBarAction::ChangeProvider)
                    })
                }),
                (ID_BTN_BLEND, c) if c == BN_CLICKED => Some(ControlBarAction::ToggleNaturalBg),
                (ID_BTN_ORIG, c) if c == BN_CLICKED => Some(ControlBarAction::ToggleOriginal),
                (ID_BTN_PAUSE, c) if c == BN_CLICKED => Some(ControlBarAction::TogglePause),
                (ID_BTN_HIDE, c) if c == BN_CLICKED => Some(ControlBarAction::ToggleHide),
                (ID_BTN_SETTINGS, c) if c == BN_CLICKED => Some(ControlBarAction::OpenSettings),
                (ID_BTN_STOP, c) if c == BN_CLICKED => Some(ControlBarAction::Stop),
                _ => None,
            };
            if let Some(act) = action {
                BAR_STATE.with(|cell| {
                    if let Some(c) = cell.borrow().as_ref() {
                        (c.on_action)(act);
                    }
                });
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
