#![cfg(windows)]

use crate::capture::{CaptureController, CaptureEvent, OcrPassSnapshot, ScreenRegion};
use crate::control_bar::{ControlBarAction, FloatingControlBar};
use crate::framing;
use crate::i18n;
use crate::overlay::{OverlayRenderState, TranslationOverlay};
use crate::settings::{SettingsStore, TranslationSettings};
use crate::settings_window;
use crate::translator::{TranslatedTextBlock, TranslationBatchResult, TranslatorService};
use rmst_core::session::Session;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY_ICON: u32 = WM_APP + 1;
const WM_APP_WAKE: u32 = WM_APP + 2;

const TRAY_UID: u32 = 1;
const IDM_SELECT: usize = 3001;
const IDM_STOP: usize = 3002;
const IDM_SETTINGS: usize = 3003;
const IDM_QUIT: usize = 3004;

const HK_SELECT: i32 = 1;
const HK_PAUSE: i32 = 2;
const HK_HIDE: i32 = 3;
const HK_ORIG: i32 = 4;

enum AppMessage {
    Capture(CaptureEvent),
    TranslationDone {
        generation: u64,
        snapshot: OcrPassSnapshot,
        result: TranslationBatchResult,
    },
    ControlBar(ControlBarAction),
    SettingsSaved(TranslationSettings),
    RegionPicked(Option<ScreenRegion>),
}

static MSG_QUEUE: Mutex<VecDeque<AppMessage>> = Mutex::new(VecDeque::new());
static HOST_HWND_RAW: AtomicU64 = AtomicU64::new(0);

fn post_app_message(msg: AppMessage) {
    MSG_QUEUE.lock().unwrap().push_back(msg);
    let raw = HOST_HWND_RAW.load(Ordering::Relaxed);
    if raw != 0 {
        unsafe {
            let _ = PostMessageW(
                HWND(raw as usize as *mut core::ffi::c_void),
                WM_APP_WAKE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

struct AppState {
    host_hwnd: HWND,
    tray_icon: HICON,
    settings_store: SettingsStore,
    core_session: Arc<Mutex<Session>>,
    capture: Option<CaptureController>,
    overlay: Option<TranslationOverlay>,
    control_bar: Option<FloatingControlBar>,
    overlay_hidden: bool,
    showing_original: bool,
    last_ocr_snapshot: Option<OcrPassSnapshot>,
    last_render_state: Option<OverlayRenderState>,
    translation_gen: Arc<AtomicU64>,
    current_status: String,
}

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

pub fn run() {
    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else { return };
        let class_name = w!("RMSTAppHostWindow");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(host_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("RMST"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            hinst,
            None,
        ) else {
            return;
        };

        HOST_HWND_RAW.store(hwnd.0 as usize as u64, Ordering::Relaxed);

        let store = SettingsStore::load();
        let tray_icon = load_tray_icon(hinst.into());
        add_tray_icon(hwnd, tray_icon);
        register_hotkeys(hwnd);

        let state = AppState {
            host_hwnd: hwnd,
            tray_icon,
            settings_store: store,
            core_session: Arc::new(Mutex::new(Session::new())),
            capture: None,
            overlay: None,
            control_bar: None,
            overlay_hidden: false,
            showing_original: false,
            last_ocr_snapshot: None,
            last_render_state: None,
            translation_gen: Arc::new(AtomicU64::new(0)),
            current_status: i18n::status_ready().to_string(),
        };

        APP.with(|cell| {
            *cell.borrow_mut() = Some(state);
        });

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        APP.with(|cell| {
            if let Some(mut st) = cell.borrow_mut().take() {
                st.stop_session();
                unregister_hotkeys(st.host_hwnd);
                remove_tray_icon(st.host_hwnd);
                if !st.tray_icon.is_invalid() {
                    let _ = DestroyIcon(st.tray_icon);
                }
            }
        });
    }
}

impl AppState {
    fn start_framing(&mut self) {
        self.stop_session();
        framing::begin_framing(|region| {
            post_app_message(AppMessage::RegionPicked(region));
        });
    }

    fn start_session(&mut self, region: ScreenRegion) {
        self.stop_session();
        self.overlay_hidden = false;
        self.showing_original = false;
        self.last_ocr_snapshot = None;
        self.last_render_state = None;
        self.current_status = i18n::status_watching().to_string();
        self.core_session.lock().unwrap().reset();

        let settings = self.settings_store.current();

        if let Ok(overlay) = TranslationOverlay::create(region) {
            self.overlay = Some(overlay);
        }
        if let Ok(bar) = FloatingControlBar::show(region, &settings, |action| {
            post_app_message(AppMessage::ControlBar(action));
        }) {
            bar.sync_settings(&settings);
            self.control_bar = Some(bar);
        }

        let ctrl = CaptureController::start(
            region,
            self.core_session.clone(),
            self.settings_store.clone(),
            |ev| post_app_message(AppMessage::Capture(ev)),
        );
        self.capture = Some(ctrl);
        self.refresh_control_bar();
    }

    fn stop_session(&mut self) {
        self.translation_gen.fetch_add(1, Ordering::SeqCst);
        if let Some(mut cap) = self.capture.take() {
            cap.stop();
        }
        if let Some(mut ov) = self.overlay.take() {
            ov.destroy();
        }
        self.control_bar = None;
        FloatingControlBar::close_active();
        self.last_ocr_snapshot = None;
        self.last_render_state = None;
        self.overlay_hidden = false;
        self.showing_original = false;
        self.current_status = i18n::status_ready().to_string();
    }

    fn open_settings(&self) {
        let store = self.settings_store.clone();
        settings_window::open_settings(store, |saved| {
            post_app_message(AppMessage::SettingsSaved(saved));
        });
    }

    fn toggle_pause(&mut self) {
        if let Some(cap) = &self.capture {
            let next = !cap.is_paused();
            cap.set_paused(next);
            if let Some(ov) = &mut self.overlay {
                ov.set_paused(next);
            }
            self.current_status = if next {
                i18n::status_paused().to_string()
            } else {
                i18n::status_watching().to_string()
            };
            self.refresh_control_bar();
        }
    }

    fn toggle_hide(&mut self) {
        if self.overlay.is_some() {
            self.overlay_hidden = !self.overlay_hidden;
            if let Some(ov) = &mut self.overlay {
                ov.set_hidden(self.overlay_hidden);
            }
            self.refresh_control_bar();
        }
    }

    fn toggle_original(&mut self) {
        if self.overlay.is_some() {
            self.showing_original = !self.showing_original;
            if let Some(mut state) = self.last_render_state.clone() {
                state.showing_original = self.showing_original;
                self.last_render_state = Some(state.clone());
                if let Some(ov) = &mut self.overlay {
                    ov.update_state(state);
                }
            }
            self.refresh_control_bar();
        }
    }

    fn handle_capture_event(&mut self, ev: CaptureEvent) {
        match ev {
            CaptureEvent::FrameStats(stats) => {
                let paused = self.capture.as_ref().map(|c| c.is_paused()).unwrap_or(false);
                if let Some(ov) = &mut self.overlay {
                    ov.update_frame_stats(&stats, paused);
                }
            }
            CaptureEvent::OcrSnapshot(snapshot) => {
                self.handle_ocr_snapshot(snapshot);
            }
            CaptureEvent::Error(err) => {
                self.current_status = i18n::status_failed().to_string();
                let state = OverlayRenderState {
                    blocks: self
                        .last_render_state
                        .as_ref()
                        .map(|s| s.blocks.clone())
                        .unwrap_or_default(),
                    frame_width: self.last_render_state.as_ref().map(|s| s.frame_width).unwrap_or(1),
                    frame_height: self.last_render_state.as_ref().map(|s| s.frame_height).unwrap_or(1),
                    showing_original: self.showing_original,
                    natural_background: self.settings_store.current().natural_background,
                    error_banner: Some(err),
                    status_hint: None,
                };
                self.last_render_state = Some(state.clone());
                if let Some(ov) = &mut self.overlay {
                    ov.update_state(state);
                }
                self.refresh_control_bar();
            }
        }
    }

    fn handle_ocr_snapshot(&mut self, snapshot: OcrPassSnapshot) {
        let had_text = self
            .last_ocr_snapshot
            .as_ref()
            .map(|s| !s.blocks.is_empty())
            .unwrap_or(false);
        self.last_ocr_snapshot = Some(snapshot.clone());

        if snapshot.blocks.is_empty() {
            self.translation_gen.fetch_add(1, Ordering::SeqCst);
            let state = OverlayRenderState {
                blocks: Vec::new(),
                frame_width: snapshot.frame_width,
                frame_height: snapshot.frame_height,
                showing_original: self.showing_original,
                natural_background: self.settings_store.current().natural_background,
                error_banner: None,
                status_hint: None,
            };
            self.last_render_state = Some(state.clone());
            if let Some(ov) = &mut self.overlay {
                ov.update_state(state);
            }
            self.current_status = i18n::status_no_text().to_string();
            self.refresh_control_bar();
            return;
        }

        if !snapshot.text_changed && had_text && self.last_render_state.is_some() {
            return;
        }

        self.launch_translation(snapshot);
    }

    fn launch_translation(&mut self, snapshot: OcrPassSnapshot) {
        let gen = self.translation_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let settings = self.settings_store.current();
        let core_session = self.core_session.clone();
        let gen_ref = self.translation_gen.clone();

        self.current_status = i18n::status_translating().to_string();
        self.refresh_control_bar();

        thread::spawn(move || {
            let service = TranslatorService::new(core_session);
            let result = service.translate_blocks(&snapshot.blocks, &settings);
            if gen_ref.load(Ordering::SeqCst) == gen {
                post_app_message(AppMessage::TranslationDone {
                    generation: gen,
                    snapshot,
                    result,
                });
            }
        });
    }

    fn handle_translation_done(
        &mut self,
        generation: u64,
        snapshot: OcrPassSnapshot,
        result: TranslationBatchResult,
    ) {
        if generation != self.translation_gen.load(Ordering::SeqCst) {
            return;
        }
        let settings = self.settings_store.current();
        let banner = result.error_message.as_deref().map(i18n::banner_error);
        let blocks: Vec<TranslatedTextBlock> = result.blocks;
        let render = OverlayRenderState {
            blocks,
            frame_width: snapshot.frame_width,
            frame_height: snapshot.frame_height,
            showing_original: self.showing_original,
            natural_background: settings.natural_background,
            error_banner: banner,
            status_hint: None,
        };
        self.last_render_state = Some(render.clone());
        if let Some(ov) = &mut self.overlay {
            ov.update_state(render);
        }

        if result.error_message.is_some() {
            self.current_status = i18n::status_failed().to_string();
        } else {
            let total_ms = snapshot.ocr_ms + result.elapsed_ms;
            self.current_status = format!("{} {}ms", result.engine_label, total_ms);
        }
        self.refresh_control_bar();
    }

    fn handle_control_bar_action(&mut self, action: ControlBarAction) {
        match action {
            ControlBarAction::ChangeOrientation(ori) => {
                let updated = self.settings_store.update(|s| s.orientation = ori);
                self.apply_settings_change(updated, true);
            }
            ControlBarAction::ChangeSourceLanguage(src) => {
                let updated = self.settings_store.update(|s| s.source_language = src);
                self.apply_settings_change(updated, true);
            }
            ControlBarAction::ChangeTargetLanguage(tgt) => {
                let updated = self.settings_store.update(|s| s.target_language = tgt);
                self.apply_settings_change(updated, false);
            }
            ControlBarAction::ChangeProvider(prv) => {
                let updated = self.settings_store.update(|s| s.provider = prv);
                self.apply_settings_change(updated, false);
            }
            ControlBarAction::ToggleNaturalBg => {
                let updated = self
                    .settings_store
                    .update(|s| s.natural_background = !s.natural_background);
                if let Some(mut render) = self.last_render_state.clone() {
                    render.natural_background = updated.natural_background;
                    self.last_render_state = Some(render.clone());
                    if let Some(ov) = &mut self.overlay {
                        ov.update_state(render);
                    }
                }
                if updated.natural_background {
                    if let Some(cap) = &self.capture {
                        cap.trigger_immediate_ocr();
                    }
                }
                self.refresh_control_bar();
            }
            ControlBarAction::ToggleOriginal => self.toggle_original(),
            ControlBarAction::TogglePause => self.toggle_pause(),
            ControlBarAction::ToggleHide => self.toggle_hide(),
            ControlBarAction::OpenSettings => self.open_settings(),
            ControlBarAction::Stop => self.stop_session(),
        }
    }

    fn apply_settings_change(&mut self, updated: TranslationSettings, needs_re_ocr: bool) {
        unsafe {
            update_tray_tooltip(self.host_hwnd);
        }
        if let Some(bar) = &self.control_bar {
            bar.sync_settings(&updated);
        }
        if let Some(mut render) = self.last_render_state.clone() {
            render.natural_background = updated.natural_background;
            self.last_render_state = Some(render.clone());
            if let Some(ov) = &mut self.overlay {
                ov.update_state(render);
            }
        }
        if needs_re_ocr {
            if let Some(cap) = &self.capture {
                self.current_status = i18n::status_rereading().to_string();
                cap.trigger_immediate_ocr();
            }
        } else if let Some(snap) = self.last_ocr_snapshot.clone() {
            if !snap.blocks.is_empty() {
                self.launch_translation(snap);
            }
        }
        self.refresh_control_bar();
    }

    fn refresh_control_bar(&self) {
        let settings = self.settings_store.current();
        let paused = self.capture.as_ref().map(|c| c.is_paused()).unwrap_or(false);
        if let Some(bar) = &self.control_bar {
            bar.update_state(
                paused,
                self.overlay_hidden,
                self.showing_original,
                settings.natural_background,
                &self.current_status,
            );
        }
    }

    fn show_tray_menu(&self) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            let active = self.overlay.is_some();

            append_menu_str(menu, IDM_SELECT, i18n::menu_select_region(), true);
            append_menu_str(menu, IDM_STOP, i18n::menu_stop_session(), active);
            append_menu_str(menu, 0, i18n::menu_hotkey_hint(), false);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            append_menu_str(menu, IDM_SETTINGS, i18n::menu_settings(), true);
            let ver = format!("Core: {}", rmst_core::core_version());
            append_menu_str(menu, 0, &ver, false);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            append_menu_str(menu, IDM_QUIT, i18n::menu_quit(), true);

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.host_hwnd);
            let _ = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_LEFTALIGN,
                pt.x,
                pt.y,
                0,
                self.host_hwnd,
                None,
            );
            let _ = PostMessageW(self.host_hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
        }
    }
}

unsafe fn append_menu_str(menu: HMENU, id: usize, text: &str, enabled: bool) {
    let w = HSTRING::from(text);
    let flags = if enabled {
        MF_STRING
    } else {
        MF_STRING | MF_GRAYED | MF_DISABLED
    };
    let _ = AppendMenuW(menu, flags, id, PCWSTR(w.as_ptr()));
}

unsafe fn load_tray_icon(hinst: windows::Win32::Foundation::HINSTANCE) -> HICON {
    // Load our embedded pure-white TrayIcon.ico (resource ID 2), fallback to AppIcon (ID 1) or stock icon.
    if let Ok(h) = LoadImageW(
        hinst,
        PCWSTR(2usize as *const u16),
        IMAGE_ICON,
        GetSystemMetrics(SM_CXSMICON),
        GetSystemMetrics(SM_CYSMICON),
        LR_DEFAULTCOLOR,
    ) {
        return HICON(h.0);
    }
    if let Ok(h) = LoadImageW(
        hinst,
        PCWSTR(1usize as *const u16),
        IMAGE_ICON,
        GetSystemMetrics(SM_CXSMICON),
        GetSystemMetrics(SM_CYSMICON),
        LR_DEFAULTCOLOR,
    ) {
        return HICON(h.0);
    }
    LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
}

unsafe fn add_tray_icon(hwnd: HWND, icon: HICON) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY_ICON,
        hIcon: icon,
        ..Default::default()
    };
    write_tip(&mut nid.szTip, i18n::menu_tooltip());
    let _ = Shell_NotifyIconW(NIM_ADD, &nid);
}

unsafe fn update_tray_tooltip(hwnd: HWND) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_TIP,
        ..Default::default()
    };
    write_tip(&mut nid.szTip, i18n::menu_tooltip());
    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        ..Default::default()
    };
    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
}

fn write_tip(dst: &mut [u16; 128], text: &str) {
    dst.fill(0);
    for (i, ch) in text.encode_utf16().take(127).enumerate() {
        dst[i] = ch;
    }
}

unsafe fn register_hotkeys(hwnd: HWND) {
    let mods = HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0 | MOD_NOREPEAT.0);
    let _ = RegisterHotKey(hwnd, HK_SELECT, mods, b'S' as u32);
    let _ = RegisterHotKey(hwnd, HK_PAUSE, mods, b'P' as u32);
    let _ = RegisterHotKey(hwnd, HK_HIDE, mods, b'H' as u32);
    let _ = RegisterHotKey(hwnd, HK_ORIG, mods, b'O' as u32);
}

unsafe fn unregister_hotkeys(hwnd: HWND) {
    let _ = UnregisterHotKey(hwnd, HK_SELECT);
    let _ = UnregisterHotKey(hwnd, HK_PAUSE);
    let _ = UnregisterHotKey(hwnd, HK_HIDE);
    let _ = UnregisterHotKey(hwnd, HK_ORIG);
}

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAY_ICON => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP || ev == WM_CONTEXTMENU {
                APP.with(|cell| {
                    if let Some(st) = cell.borrow().as_ref() {
                        st.show_tray_menu();
                    }
                });
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            APP.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    match id {
                        IDM_SELECT => st.start_framing(),
                        IDM_STOP => st.stop_session(),
                        IDM_SETTINGS => st.open_settings(),
                        IDM_QUIT => PostQuitMessage(0),
                        _ => {}
                    }
                }
            });
            LRESULT(0)
        }
        WM_HOTKEY => {
            APP.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    match wparam.0 as i32 {
                        HK_SELECT => st.start_framing(),
                        HK_PAUSE => st.toggle_pause(),
                        HK_HIDE => st.toggle_hide(),
                        HK_ORIG => st.toggle_original(),
                        _ => {}
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_WAKE => {
            let drained: Vec<AppMessage> = {
                let mut q = MSG_QUEUE.lock().unwrap();
                q.drain(..).collect()
            };
            APP.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    for item in drained {
                        match item {
                            AppMessage::Capture(ev) => st.handle_capture_event(ev),
                            AppMessage::TranslationDone {
                                generation,
                                snapshot,
                                result,
                            } => st.handle_translation_done(generation, snapshot, result),
                            AppMessage::ControlBar(act) => st.handle_control_bar_action(act),
                            AppMessage::SettingsSaved(saved) => st.apply_settings_change(saved, true),
                            AppMessage::RegionPicked(Some(region)) => st.start_session(region),
                            AppMessage::RegionPicked(None) => {}
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
