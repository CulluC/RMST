use crate::i18n;
use crate::ocr_winrt;
use crate::settings::{SettingsStore, SourceLanguage, TextOrientation};
use rmst_core::session::Session;
use rmst_core::types::{OcrTextBlock, RmstFrameStats};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub struct ScreenRegion {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone)]
pub struct OcrPassSnapshot {
    pub blocks: Vec<OcrTextBlock>,
    pub text_changed: bool,
    pub frame_width: u32,
    pub frame_height: u32,
    pub ocr_ms: u64,
}

pub enum CaptureEvent {
    FrameStats(RmstFrameStats),
    OcrSnapshot(OcrPassSnapshot),
    Error(String),
}

pub struct CaptureController {
    running: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    force_ocr: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl CaptureController {
    pub fn start<F>(
        region: ScreenRegion,
        core_session: Arc<Mutex<Session>>,
        settings_store: SettingsStore,
        on_event: F,
    ) -> Self
    where
        F: Fn(CaptureEvent) + Send + Sync + 'static,
    {
        let running = Arc::new(AtomicBool::new(true));
        let paused = Arc::new(AtomicBool::new(false));
        let force_ocr = Arc::new(AtomicBool::new(true));

        let r_flag = running.clone();
        let p_flag = paused.clone();
        let f_flag = force_ocr.clone();
        let cb = Arc::new(on_event);

        let handle = thread::Builder::new()
            .name("rmst-capture".to_string())
            .spawn(move || {
                capture_loop(region, core_session, settings_store, r_flag, p_flag, f_flag, cb);
            })
            .ok();

        Self {
            running,
            paused,
            force_ocr,
            handle,
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn trigger_immediate_ocr(&self) {
        self.force_ocr.store(true, Ordering::Relaxed);
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for CaptureController {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
fn capture_loop(
    region: ScreenRegion,
    core_session: Arc<Mutex<Session>>,
    settings_store: SettingsStore,
    running: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    force_ocr: Arc<AtomicBool>,
    on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
) {
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };

    // Try hardware WGC monitor capture first; gracefully fall back to GDI BitBlt
    // (both respect SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) on Windows 10 2004+ / 11).
    let mut capturer = match WgcMonitorCapturer::new(region) {
        Ok(wgc) => ActiveCapturer::Wgc(wgc),
        Err(_) => ActiveCapturer::Gdi(GdiRegionCapturer::new(region)),
    };

    let mut manga_initialized = false;
    let mut last_frame: Option<(Vec<u8>, u32, u32)> = None;
    let poll_interval = Duration::from_millis(150);

    while running.load(Ordering::Relaxed) {
        let tick_start = Instant::now();

        if paused.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(80));
            continue;
        }

        let captured = match capturer.grab() {
            Ok(Some(frame)) => Some(frame),
            Ok(None) => last_frame.clone(),
            Err(_) => {
                // If WGC device lost or monitor changed, transparently switch to GDI fallback.
                if matches!(capturer, ActiveCapturer::Wgc(_)) {
                    capturer = ActiveCapturer::Gdi(GdiRegionCapturer::new(region));
                }
                capturer.grab().ok().flatten().or_else(|| last_frame.clone())
            }
        };

        if let Some((bgra, w, h)) = captured {
            let bytes_per_row = w * 4;
            let forced = force_ocr.swap(false, Ordering::Relaxed);
            let stats = {
                let mut sess = core_session.lock().unwrap();
                if forced {
                    sess.reset();
                }
                sess.ingest_bgra(&bgra, w, h, bytes_per_row)
            };

            on_event(CaptureEvent::FrameStats(stats));

            if stats.should_ocr || forced {
                let settings = settings_store.current();
                let t0 = Instant::now();
                let result = run_ocr_pass(
                    &core_session,
                    &bgra,
                    w,
                    h,
                    settings.orientation,
                    settings.source_language,
                    settings.natural_background,
                    &mut manga_initialized,
                );
                let ocr_ms = t0.elapsed().as_millis() as u64;

                match result {
                    Ok((blocks, text_changed, _combined_text)) => {
                        on_event(CaptureEvent::OcrSnapshot(OcrPassSnapshot {
                            blocks,
                            text_changed: text_changed || forced,
                            frame_width: w,
                            frame_height: h,
                            ocr_ms,
                        }));
                    }
                    Err(msg) => {
                        on_event(CaptureEvent::Error(msg));
                    }
                }
            }

            last_frame = Some((bgra, w, h));
        }

        let elapsed = tick_start.elapsed();
        if elapsed < poll_interval {
            thread::sleep(poll_interval - elapsed);
        }
    }

    unsafe {
        RoUninitialize();
    }
}

#[cfg(not(windows))]
fn capture_loop(
    _region: ScreenRegion,
    _core_session: Arc<Mutex<Session>>,
    _settings_store: SettingsStore,
    _running: Arc<AtomicBool>,
    _paused: Arc<AtomicBool>,
    _force_ocr: Arc<AtomicBool>,
    _on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
) {
}

fn run_ocr_pass(
    core_session: &Arc<Mutex<Session>>,
    bgra: &[u8],
    w: u32,
    h: u32,
    orientation: TextOrientation,
    source_lang: SourceLanguage,
    enable_inpaint: bool,
    manga_initialized: &mut bool,
) -> Result<(Vec<OcrTextBlock>, bool, String), String> {
    if orientation.is_vertical() {
        if !*manga_initialized {
            let assets = ocr_winrt::locate_manga_assets().ok_or_else(|| {
                i18n::manga_load_failed("onnxruntime.dll or models/manga-vertical/ not found")
            })?;
            let threads = (thread::available_parallelism().map(|n| n.get()).unwrap_or(4) / 2)
                .clamp(2, 8) as i32;
            rmst_core::manga::initialize(
                &assets.dll_path.to_string_lossy(),
                &assets.model_dir.to_string_lossy(),
                threads,
            )
            .map_err(|e| i18n::manga_load_failed(&e))?;
            *manga_initialized = true;
        }
        let mut sess = core_session.lock().unwrap();
        let committed = sess.recognize_manga(enable_inpaint)?;
        return Ok((committed.blocks, committed.text_changed, committed.combined_text));
    }

    let lines = ocr_winrt::recognize_winrt(bgra, w, h, source_lang)?;
    let mut sess = core_session.lock().unwrap();
    let committed = sess.commit_ocr(&lines, w, h, false, enable_inpaint);
    Ok((committed.blocks, committed.text_changed, committed.combined_text))
}

#[cfg(windows)]
enum ActiveCapturer {
    Wgc(WgcMonitorCapturer),
    Gdi(GdiRegionCapturer),
}

#[cfg(windows)]
impl ActiveCapturer {
    fn grab(&mut self) -> Result<Option<(Vec<u8>, u32, u32)>, String> {
        match self {
            ActiveCapturer::Wgc(w) => w.grab(),
            ActiveCapturer::Gdi(g) => g.grab(),
        }
    }
}

/// Hardware-accelerated Windows.Graphics.Capture (WGC) monitor capturer with sub-region crop.
#[cfg(windows)]
struct WgcMonitorCapturer {
    _session: windows::Graphics::Capture::GraphicsCaptureSession,
    frame_pool: windows::Graphics::Capture::Direct3D11CaptureFramePool,
    _item: windows::Graphics::Capture::GraphicsCaptureItem,
    _d3d_device: windows::Win32::Graphics::Direct3D11::ID3D11Device,
    d3d_context: windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    staging: windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
    crop_x: u32,
    crop_y: u32,
    crop_w: u32,
    crop_h: u32,
}

#[cfg(windows)]
impl WgcMonitorCapturer {
    fn new(region: ScreenRegion) -> Result<Self, String> {
        use windows::core::Interface;
        use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
        use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
        use windows::Graphics::DirectX::DirectXPixelFormat;
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
        use windows::Win32::Graphics::Direct3D11::*;
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
        use windows::Win32::Graphics::Dxgi::IDXGIDevice;
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        };
        use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
        use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

        unsafe {
            let rect = RECT {
                left: region.x,
                top: region.y,
                right: region.x + region.width,
                bottom: region.y + region.height,
            };
            let hmon = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
            if hmon.is_invalid() {
                return Err("MonitorFromRect failed".to_string());
            }
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
                return Err("GetMonitorInfoW failed".to_string());
            }
            let mon_w = (mi.rcMonitor.right - mi.rcMonitor.left).max(1);
            let mon_h = (mi.rcMonitor.bottom - mi.rcMonitor.top).max(1);

            let rel_x = (region.x - mi.rcMonitor.left).clamp(0, mon_w - 1);
            let rel_y = (region.y - mi.rcMonitor.top).clamp(0, mon_h - 1);
            let crop_w = region.width.clamp(1, mon_w - rel_x) as u32;
            let crop_h = region.height.clamp(1, mon_h - rel_y) as u32;

            // If the region spans multiple monitors, let GDI virtual-desktop capturer handle it.
            if region.x < mi.rcMonitor.left
                || region.y < mi.rcMonitor.top
                || region.x + region.width > mi.rcMonitor.right
                || region.y + region.height > mi.rcMonitor.bottom
            {
                return Err("Region spans multiple monitors; falling back to GDI".to_string());
            }

            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .map_err(|e| format!("D3D11CreateDevice: {e}"))?;

            let d3d_device = device.ok_or("null D3D11 device")?;
            let d3d_context = context.ok_or("null D3D11 context")?;
            let dxgi_device: IDXGIDevice = d3d_device.cast().map_err(|e| e.to_string())?;
            let inspectable =
                CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device).map_err(|e| e.to_string())?;
            let winrt_device: IDirect3DDevice = inspectable.cast().map_err(|e| e.to_string())?;

            let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                .map_err(|e| format!("IGraphicsCaptureItemInterop: {e}"))?;
            let item: GraphicsCaptureItem = interop
                .CreateForMonitor(hmon)
                .map_err(|e| format!("CreateForMonitor: {e}"))?;

            let item_size = item.Size().map_err(|e| e.to_string())?;
            let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                item_size,
            )
            .map_err(|e| format!("CreateFreeThreaded: {e}"))?;

            let session = frame_pool
                .CreateCaptureSession(&item)
                .map_err(|e| format!("CreateCaptureSession: {e}"))?;
            let _ = session.SetIsCursorCaptureEnabled(false);
            let _ = session.SetIsBorderRequired(false);
            session
                .StartCapture()
                .map_err(|e| format!("StartCapture: {e}"))?;

            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: crop_w,
                Height: crop_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging = None;
            d3d_device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                .map_err(|e| format!("CreateTexture2D staging: {e}"))?;

            Ok(Self {
                _session: session,
                frame_pool,
                _item: item,
                _d3d_device: d3d_device,
                d3d_context,
                staging: staging.ok_or("null staging texture")?,
                crop_x: rel_x as u32,
                crop_y: rel_y as u32,
                crop_w,
                crop_h,
            })
        }
    }

    fn grab(&mut self) -> Result<Option<(Vec<u8>, u32, u32)>, String> {
        use windows::core::Interface;
        use windows::Win32::Graphics::Direct3D11::*;
        use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;

        // Drain queued frames and keep the freshest one.
        let mut latest = None;
        while let Ok(frame) = self.frame_pool.TryGetNextFrame() {
            latest = Some(frame);
        }
        let Some(frame) = latest else {
            return Ok(None);
        };

        let surface = frame.Surface().map_err(|e| e.to_string())?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast().map_err(|e| e.to_string())?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface().map_err(|e| e.to_string())? };

        let src_box = D3D11_BOX {
            left: self.crop_x,
            top: self.crop_y,
            front: 0,
            right: self.crop_x + self.crop_w,
            bottom: self.crop_y + self.crop_h,
            back: 1,
        };

        unsafe {
            self.d3d_context.CopySubresourceRegion(
                &self.staging,
                0,
                0,
                0,
                0,
                &texture,
                0,
                Some(&src_box),
            );

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.d3d_context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| format!("Map staging texture: {e}"))?;

            let row_bytes = (self.crop_w * 4) as usize;
            let pitch = mapped.RowPitch as usize;
            let mut out = vec![0u8; row_bytes * self.crop_h as usize];
            let src_base = mapped.pData as *const u8;
            for y in 0..self.crop_h as usize {
                std::ptr::copy_nonoverlapping(
                    src_base.add(y * pitch),
                    out.as_mut_ptr().add(y * row_bytes),
                    row_bytes,
                );
            }
            self.d3d_context.Unmap(&self.staging, 0);
            Ok(Some((out, self.crop_w, self.crop_h)))
        }
    }
}

/// Reliable GDI BitBlt fallback (supports multi-monitor spanning & RDP; respects WDA_EXCLUDEFROMCAPTURE).
#[cfg(windows)]
struct GdiRegionCapturer {
    region: ScreenRegion,
}

#[cfg(windows)]
impl GdiRegionCapturer {
    fn new(region: ScreenRegion) -> Self {
        Self { region }
    }

    fn grab(&mut self) -> Result<Option<(Vec<u8>, u32, u32)>, String> {
        use windows::Win32::Graphics::Gdi::*;

        let w = self.region.width.max(1);
        let h = self.region.height.max(1);
        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                return Err("GetDC(NULL) failed".to_string());
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down BGRA
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let hbmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| {
                    let _ = DeleteDC(mem_dc);
                    ReleaseDC(None, screen_dc);
                    format!("CreateDIBSection: {e}")
                })?;

            let old = SelectObject(mem_dc, hbmp);
            let ok = BitBlt(
                mem_dc,
                0,
                0,
                w,
                h,
                screen_dc,
                self.region.x,
                self.region.y,
                SRCCOPY | CAPTUREBLT,
            );

            let mut out = vec![0u8; (w * h * 4) as usize];
            if ok.is_ok() && !bits.is_null() {
                std::ptr::copy_nonoverlapping(bits as *const u8, out.as_mut_ptr(), out.len());
                // Ensure alpha byte is 255 for opaque desktop pixels
                for px in out.chunks_exact_mut(4) {
                    px[3] = 255;
                }
            }

            SelectObject(mem_dc, old);
            let _ = DeleteObject(hbmp);
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);

            if ok.is_err() {
                return Err("BitBlt failed".to_string());
            }
            Ok(Some((out, w as u32, h as u32)))
        }
    }
}
