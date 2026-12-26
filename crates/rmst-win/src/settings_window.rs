#![cfg(windows)]

use crate::i18n::{self, AppLanguage};
use crate::settings::{
    OpenAiConfig, SettingsStore, SourceLanguage, TargetLanguage, TextOrientation,
    TranslationProviderKind, TranslationSettings,
};
use crate::translator::TranslatorService;
use std::cell::RefCell;
use std::sync::Mutex;
use std::thread;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TEST_DONE: u32 = WM_APP + 21;

const ID_CMB_APPLANG: i32 = 2001;
const ID_CMB_ORIENT: i32 = 2002;
const ID_CMB_SOURCE: i32 = 2003;
const ID_CMB_TARGET: i32 = 2004;
const ID_CMB_PROVIDER: i32 = 2005;
const ID_CHK_NATURAL: i32 = 2006;
const ID_BTN_OLLAMA: i32 = 2007;
const ID_BTN_BILI: i32 = 2008;
const ID_EDT_URL: i32 = 2009;
const ID_EDT_KEY: i32 = 2010;
const ID_EDT_MODEL: i32 = 2011;
const ID_EDT_PROMPT: i32 = 2012;
const ID_BTN_TEST: i32 = 2013;
const ID_BTN_SAVE: i32 = 2014;

static PENDING_TEST_STATUS: Mutex<Option<String>> = Mutex::new(None);

struct SettingsControls {
    hwnd: HWND,
    font: HFONT,
    bold_font: HFONT,
    store: SettingsStore,
    on_saved: Box<dyn Fn(TranslationSettings)>,

    lbl_app_lang: HWND,
    lbl_orient: HWND,
    lbl_source: HWND,
    lbl_target: HWND,
    lbl_provider: HWND,
    lbl_hotkeys: HWND,
    lbl_ai_header: HWND,
    lbl_url: HWND,
    lbl_key: HWND,
    lbl_model: HWND,
    lbl_prompt: HWND,
    lbl_status: HWND,

    cmb_app_lang: HWND,
    cmb_orient: HWND,
    cmb_source: HWND,
    cmb_target: HWND,
    cmb_provider: HWND,
    chk_natural: HWND,
    btn_ollama: HWND,
    btn_bili: HWND,
    edt_url: HWND,
    edt_key: HWND,
    edt_model: HWND,
    edt_prompt: HWND,
    btn_test: HWND,
    btn_save: HWND,
}

thread_local! {
    static SETTINGS_WND: RefCell<Option<SettingsControls>> = const { RefCell::new(None) };
    static SETTINGS_CLASS_REGISTERED: RefCell<bool> = const { RefCell::new(false) };
}

pub fn open_settings<F: Fn(TranslationSettings) + 'static>(store: SettingsStore, on_saved: F) {
    let existing = SETTINGS_WND.with(|cell| cell.borrow().as_ref().map(|c| c.hwnd));
    if let Some(hwnd) = existing {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }

    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else { return };
        let class_name = w!("RMSTSettingsWindow");
        SETTINGS_CLASS_REGISTERED.with(|reg| {
            if !*reg.borrow() {
                let icon = LoadImageW(hinst, PCWSTR(1usize as *const u16), IMAGE_ICON, 32, 32, LR_DEFAULTCOLOR)
                    .ok()
                    .map(|h| HICON(h.0))
                    .unwrap_or_default();
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(settings_wnd_proc),
                    hInstance: hinst.into(),
                    hIcon: icon,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as isize as *mut core::ffi::c_void),
                    lpszClassName: class_name,
                    ..Default::default()
                };
                RegisterClassExW(&wc);
                *reg.borrow_mut() = true;
            }
        });

        let w_win = 580;
        let h_win = 570;
        let sx = (GetSystemMetrics(SM_CXSCREEN) - w_win) / 2;
        let sy = (GetSystemMetrics(SM_CYSCREEN) - h_win) / 2;
        let title_w = HSTRING::from(i18n::settings_title());

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_APPWINDOW,
            class_name,
            PCWSTR(title_w.as_ptr()),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            sx.max(40),
            sy.max(40),
            w_win,
            h_win,
            None,
            None,
            hinst,
            None,
        ) else {
            return;
        };

        let font = make_font(-14, FW_NORMAL.0 as i32);
        let bold_font = make_font(-14, FW_SEMIBOLD.0 as i32);

        let cur = store.current();
        let mut y = 16;
        let lbl_x = 20;
        let lbl_w = 150;
        let ctl_x = 178;
        let ctl_w = 368;

        let lbl_app_lang = make_label(hwnd, hinst.into(), font, i18n::settings_app_language(), lbl_x, y + 3, lbl_w, 22);
        let cmb_app_lang = make_combo(hwnd, hinst.into(), font, ID_CMB_APPLANG, ctl_x, y, ctl_w, 120);
        y += 34;

        let lbl_orient = make_label(hwnd, hinst.into(), font, i18n::settings_orientation(), lbl_x, y + 3, lbl_w, 22);
        let cmb_orient = make_combo(hwnd, hinst.into(), font, ID_CMB_ORIENT, ctl_x, y, ctl_w, 120);
        y += 34;

        let lbl_source = make_label(hwnd, hinst.into(), font, i18n::settings_source_lang(), lbl_x, y + 3, lbl_w, 22);
        let cmb_source = make_combo(hwnd, hinst.into(), font, ID_CMB_SOURCE, ctl_x, y, ctl_w, 180);
        y += 34;

        let lbl_target = make_label(hwnd, hinst.into(), font, i18n::settings_target_lang(), lbl_x, y + 3, lbl_w, 22);
        let cmb_target = make_combo(hwnd, hinst.into(), font, ID_CMB_TARGET, ctl_x, y, ctl_w, 180);
        y += 34;

        let lbl_provider = make_label(hwnd, hinst.into(), font, i18n::settings_provider(), lbl_x, y + 3, lbl_w, 22);
        let cmb_provider = make_combo(hwnd, hinst.into(), font, ID_CMB_PROVIDER, ctl_x, y, ctl_w, 140);
        y += 36;

        let chk_natural = make_checkbox(hwnd, hinst.into(), font, ID_CHK_NATURAL, i18n::settings_natural_bg(), lbl_x, y, 526, 22);
        SendMessageW(
            chk_natural,
            BM_SETCHECK,
            WPARAM(if cur.natural_background { 1 } else { 0 }),
            LPARAM(0),
        );
        y += 28;

        let lbl_hotkeys = make_label(hwnd, hinst.into(), font, i18n::settings_hotkey_hint(), lbl_x, y, 526, 20);
        y += 30;

        let lbl_ai_header = make_label(hwnd, hinst.into(), bold_font, i18n::settings_openai_header(), lbl_x, y + 4, 175, 22);
        let btn_ollama = make_button(hwnd, hinst.into(), font, ID_BTN_OLLAMA, i18n::settings_preset_ollama(), 202, y, 162, 26);
        let btn_bili = make_button(hwnd, hinst.into(), font, ID_BTN_BILI, i18n::settings_preset_bilibili(), 372, y, 174, 26);
        y += 36;

        let lbl_url = make_label(hwnd, hinst.into(), font, i18n::settings_base_url(), lbl_x, y + 3, lbl_w, 22);
        let edt_url = make_edit(hwnd, hinst.into(), font, ID_EDT_URL, &cur.open_ai.base_url, ctl_x, y, ctl_w, 24, false, false);
        y += 32;

        let lbl_key = make_label(hwnd, hinst.into(), font, i18n::settings_api_key(), lbl_x, y + 3, lbl_w, 22);
        let edt_key = make_edit(hwnd, hinst.into(), font, ID_EDT_KEY, &cur.open_ai.api_key, ctl_x, y, ctl_w, 24, true, false);
        y += 32;

        let lbl_model = make_label(hwnd, hinst.into(), font, i18n::settings_model(), lbl_x, y + 3, lbl_w, 22);
        let edt_model = make_edit(hwnd, hinst.into(), font, ID_EDT_MODEL, &cur.open_ai.model, ctl_x, y, ctl_w, 24, false, false);
        y += 32;

        let lbl_prompt = make_label(hwnd, hinst.into(), font, i18n::settings_prompt(), lbl_x, y, 526, 20);
        y += 22;
        let edt_prompt = make_edit(hwnd, hinst.into(), font, ID_EDT_PROMPT, &cur.open_ai.system_prompt, lbl_x, y, 526, 68, false, true);
        y += 78;

        let lbl_status = make_label(hwnd, hinst.into(), font, "", lbl_x, y + 5, 290, 24);
        let btn_test = make_button(hwnd, hinst.into(), font, ID_BTN_TEST, i18n::settings_test_btn(), 318, y, 114, 28);
        let btn_save = make_button(hwnd, hinst.into(), bold_font, ID_BTN_SAVE, i18n::settings_save_btn(), 440, y, 106, 28);

        let ctrls = SettingsControls {
            hwnd,
            font,
            bold_font,
            store,
            on_saved: Box::new(on_saved),
            lbl_app_lang,
            lbl_orient,
            lbl_source,
            lbl_target,
            lbl_provider,
            lbl_hotkeys,
            lbl_ai_header,
            lbl_url,
            lbl_key,
            lbl_model,
            lbl_prompt,
            lbl_status,
            cmb_app_lang,
            cmb_orient,
            cmb_source,
            cmb_target,
            cmb_provider,
            chk_natural,
            btn_ollama,
            btn_bili,
            edt_url,
            edt_key,
            edt_model,
            edt_prompt,
            btn_test,
            btn_save,
        };

        populate_dropdowns(&ctrls, &cur);
        SETTINGS_WND.with(|cell| {
            *cell.borrow_mut() = Some(ctrls);
        });

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

unsafe fn populate_dropdowns(c: &SettingsControls, cur: &TranslationSettings) {
    refill_combo(
        c.cmb_app_lang,
        &AppLanguage::ALL.map(|l| l.display_name()),
        AppLanguage::ALL.iter().position(|&l| l == cur.app_language).unwrap_or(0),
    );
    refill_combo(
        c.cmb_orient,
        &TextOrientation::ALL.map(|o| o.display_name()),
        TextOrientation::ALL.iter().position(|&o| o == cur.orientation).unwrap_or(0),
    );
    refill_combo(
        c.cmb_source,
        &SourceLanguage::ALL.map(|s| s.display_name()),
        SourceLanguage::ALL.iter().position(|&s| s == cur.source_language).unwrap_or(0),
    );
    refill_combo(
        c.cmb_target,
        &TargetLanguage::ALL.map(|t| t.display_name()),
        TargetLanguage::ALL.iter().position(|&t| t == cur.target_language).unwrap_or(0),
    );
    refill_combo(
        c.cmb_provider,
        &TranslationProviderKind::ALL.map(|p| p.display_name()),
        TranslationProviderKind::ALL.iter().position(|&p| p == cur.provider).unwrap_or(0),
    );
}

unsafe fn refresh_localization(c: &SettingsControls) {
    let draft = read_draft(c);
    set_text(c.hwnd, i18n::settings_title());
    set_text(c.lbl_app_lang, i18n::settings_app_language());
    set_text(c.lbl_orient, i18n::settings_orientation());
    set_text(c.lbl_source, i18n::settings_source_lang());
    set_text(c.lbl_target, i18n::settings_target_lang());
    set_text(c.lbl_provider, i18n::settings_provider());
    set_text(c.chk_natural, i18n::settings_natural_bg());
    set_text(c.lbl_hotkeys, i18n::settings_hotkey_hint());
    set_text(c.lbl_ai_header, i18n::settings_openai_header());
    set_text(c.btn_ollama, i18n::settings_preset_ollama());
    set_text(c.btn_bili, i18n::settings_preset_bilibili());
    set_text(c.lbl_url, i18n::settings_base_url());
    set_text(c.lbl_key, i18n::settings_api_key());
    set_text(c.lbl_model, i18n::settings_model());
    set_text(c.lbl_prompt, i18n::settings_prompt());
    set_text(c.btn_test, i18n::settings_test_btn());
    set_text(c.btn_save, i18n::settings_save_btn());
    populate_dropdowns(c, &draft);
}

unsafe fn read_draft(c: &SettingsControls) -> TranslationSettings {
    let app_idx = SendMessageW(c.cmb_app_lang, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
    let ori_idx = SendMessageW(c.cmb_orient, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
    let src_idx = SendMessageW(c.cmb_source, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
    let tgt_idx = SendMessageW(c.cmb_target, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
    let prv_idx = SendMessageW(c.cmb_provider, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
    let checked = SendMessageW(c.chk_natural, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == 1;

    let url = get_text(c.edt_url);
    let key = get_text(c.edt_key);
    let model = get_text(c.edt_model);
    let prompt = get_text(c.edt_prompt);

    TranslationSettings {
        app_language: AppLanguage::ALL.get(app_idx).copied().unwrap_or(AppLanguage::En),
        orientation: TextOrientation::ALL.get(ori_idx).copied().unwrap_or(TextOrientation::Horizontal),
        source_language: SourceLanguage::ALL.get(src_idx).copied().unwrap_or(SourceLanguage::Auto),
        target_language: TargetLanguage::ALL.get(tgt_idx).copied().unwrap_or(TargetLanguage::ZhHans),
        provider: TranslationProviderKind::ALL.get(prv_idx).copied().unwrap_or(TranslationProviderKind::Microsoft),
        natural_background: checked,
        open_ai: OpenAiConfig {
            base_url: if url.trim().is_empty() {
                OpenAiConfig::ollama_preset().base_url
            } else {
                url.trim().to_string()
            },
            api_key: key.trim().to_string(),
            model: if model.trim().is_empty() {
                OpenAiConfig::ollama_preset().model
            } else {
                model.trim().to_string()
            },
            system_prompt: if prompt.trim().is_empty() {
                OpenAiConfig::DEFAULT_PROMPT.to_string()
            } else {
                prompt.trim().to_string()
            },
        },
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;

            match (id, code) {
                (ID_CMB_APPLANG, c) if c == CBN_SELCHANGE => {
                    SETTINGS_WND.with(|cell| {
                        if let Some(ctrl) = cell.borrow().as_ref() {
                            let idx = SendMessageW(ctrl.cmb_app_lang, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
                            if let Some(&lang) = AppLanguage::ALL.get(idx) {
                                i18n::set_language(lang);
                                refresh_localization(ctrl);
                            }
                        }
                    });
                }
                (ID_BTN_OLLAMA, c) if c == BN_CLICKED => {
                    SETTINGS_WND.with(|cell| {
                        if let Some(ctrl) = cell.borrow().as_ref() {
                            let preset = OpenAiConfig::ollama_preset();
                            SendMessageW(ctrl.cmb_provider, CB_SETCURSEL, WPARAM(2), LPARAM(0));
                            set_text(ctrl.edt_url, &preset.base_url);
                            set_text(ctrl.edt_key, &preset.api_key);
                            set_text(ctrl.edt_model, &preset.model);
                            set_text(ctrl.lbl_status, i18n::settings_ollama_applied());
                        }
                    });
                }
                (ID_BTN_BILI, c) if c == BN_CLICKED => {
                    SETTINGS_WND.with(|cell| {
                        if let Some(ctrl) = cell.borrow().as_ref() {
                            let preset = OpenAiConfig::bilibili_preset();
                            SendMessageW(ctrl.cmb_provider, CB_SETCURSEL, WPARAM(2), LPARAM(0));
                            set_text(ctrl.edt_url, &preset.base_url);
                            set_text(ctrl.edt_key, &preset.api_key);
                            set_text(ctrl.edt_model, &preset.model);
                            set_text(ctrl.lbl_status, i18n::settings_bilibili_applied());
                        }
                    });
                }
                (ID_BTN_TEST, c) if c == BN_CLICKED => {
                    let draft = SETTINGS_WND.with(|cell| {
                        cell.borrow().as_ref().map(|ctrl| {
                            let d = read_draft(ctrl);
                            set_text(ctrl.lbl_status, &i18n::settings_testing(d.provider.short_name()));
                            d
                        })
                    });
                    if let Some(draft) = draft {
                        let hwnd_raw = hwnd.0 as usize;
                        thread::spawn(move || {
                            let status = match TranslatorService::test_connection(&draft) {
                                Ok((eng, ms, text)) => i18n::settings_test_ok(&eng, ms, &text),
                                Err(err) => i18n::settings_test_failed(&err),
                            };
                            *PENDING_TEST_STATUS.lock().unwrap() = Some(status);
                            let _ = PostMessageW(
                                HWND(hwnd_raw as *mut core::ffi::c_void),
                                WM_TEST_DONE,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        });
                    }
                }
                (ID_BTN_SAVE, c) if c == BN_CLICKED => {
                    SETTINGS_WND.with(|cell| {
                        if let Some(ctrl) = cell.borrow().as_ref() {
                            let draft = read_draft(ctrl);
                            let saved = ctrl.store.update(|s| *s = draft.clone());
                            set_text(
                                ctrl.lbl_status,
                                &i18n::settings_saved(
                                    saved.provider.short_name(),
                                    saved.target_language.short_name(),
                                ),
                            );
                            (ctrl.on_saved)(saved);
                        }
                    });
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_TEST_DONE => {
            if let Some(msg_text) = PENDING_TEST_STATUS.lock().unwrap().take() {
                SETTINGS_WND.with(|cell| {
                    if let Some(ctrl) = cell.borrow().as_ref() {
                        set_text(ctrl.lbl_status, &msg_text);
                    }
                });
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            SETTINGS_WND.with(|cell| {
                if let Some(c) = cell.borrow_mut().take() {
                    let _ = DeleteObject(c.font);
                    let _ = DeleteObject(c.bold_font);
                }
            });
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn make_font(height: i32, weight: i32) -> HFONT {
    CreateFontW(
        height,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET.0 as u32,
        OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32,
        CLEARTYPE_QUALITY.0 as u32,
        FF_DONTCARE.0 as u32,
        w!("Segoe UI"),
    )
}

unsafe fn refill_combo(hwnd: HWND, items: &[&str], selected: usize) {
    SendMessageW(hwnd, CB_RESETCONTENT, WPARAM(0), LPARAM(0));
    for item in items {
        let w = HSTRING::from(*item);
        SendMessageW(hwnd, CB_ADDSTRING, WPARAM(0), LPARAM(w.as_ptr() as isize));
    }
    SendMessageW(hwnd, CB_SETCURSEL, WPARAM(selected), LPARAM(0));
}

unsafe fn set_text(hwnd: HWND, text: &str) {
    let w = HSTRING::from(text);
    let _ = SetWindowTextW(hwnd, PCWSTR(w.as_ptr()));
}

unsafe fn get_text(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut buf);
    String::from_utf16_lossy(&buf[..copied as usize])
}

unsafe fn make_label(
    parent: HWND,
    hinst: windows::Win32::Foundation::HINSTANCE,
    font: HFONT,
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
        None,
        hinst,
        None,
    )
    .unwrap_or_default();
    SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
    hwnd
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
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(CBS_DROPDOWNLIST as u32 | WS_VSCROLL.0),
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

unsafe fn make_checkbox(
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
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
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
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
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

unsafe fn make_edit(
    parent: HWND,
    hinst: windows::Win32::Foundation::HINSTANCE,
    font: HFONT,
    id: i32,
    initial: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    password: bool,
    multiline: bool,
) -> HWND {
    let txt = HSTRING::from(initial);
    let mut style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
    if password {
        style |= WINDOW_STYLE(ES_PASSWORD as u32);
    }
    if multiline {
        style = WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_VSCROLL
            | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32);
    }
    let hwnd = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        w!("EDIT"),
        PCWSTR(txt.as_ptr()),
        style,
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
