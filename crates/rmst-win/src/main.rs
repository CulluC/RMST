#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
mod capture;
#[cfg(windows)]
mod control_bar;
#[cfg(windows)]
mod framing;
mod i18n;
mod ocr_winrt;
#[cfg(windows)]
mod overlay;
mod settings;
#[cfg(windows)]
mod settings_window;
mod translator;

fn main() {
    #[cfg(windows)]
    {
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
        use windows::Win32::UI::Controls::{
            InitCommonControlsEx, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
        };
        use windows::Win32::UI::HiDpi::{
            SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        };

        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let icc = INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_STANDARD_CLASSES,
            };
            let _ = InitCommonControlsEx(&icc);
        }

        app::run();

        unsafe {
            CoUninitialize();
        }
    }

    #[cfg(not(windows))]
    {
        eprintln!("RMST Windows shell can only run on Windows.");
    }
}
