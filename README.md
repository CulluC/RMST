# RMST

Real-time screen translation app powered by a **shared Rust core (`rmst-core`)** with native thin shells for **macOS (Swift / AppKit)** and **Windows (Rust / Win32 + WinRT)**.

## Architecture

- `crates/rmst-core` — Shared cross-platform Rust engine: brightness-grid fingerprinting, region state machine, horizontal & vertical RTL text grouping, Levenshtein jitter suppression, adaptive background color + WCAG contrast sampling, pure-Rust FMM background inpainting & edge alpha feathering, bounded session translation cache, and offline ONNX manga vertical OCR (`comic-text-and-bubble-detector` + `manga-ocr-base-CPT-flex`).
- `macos/` — Native macOS Swift/AppKit shell (`RMST.app`): MenuBar app, multi-monitor framing, click-through `NSPanel` overlay, `ScreenCaptureKit` self-excluded capture, Apple `Vision.framework` horizontal OCR, Carbon global hotkeys (`⌥⌘S/P/H/O`), and Settings window.
- `crates/rmst-win` — Native Windows Win32 + WinRT shell (`RMST.exe`): System tray app, PerMonitorV2 DPI support, `Windows.Graphics.Capture` + GDI fallback with `WDA_EXCLUDEFROMCAPTURE`, built-in `Windows.Media.Ocr` horizontal OCR, Direct2D/DirectWrite click-through overlay, WinHTTP multi-engine translator, and global hotkeys (`Ctrl+Alt+S/P/H/O`).

## Build & Run

### Shared Core Tests
```bash
cargo test
```

### macOS
```bash
# Optional: download offline vertical manga OCR models (~380 MB)
./scripts/download-manga-models.sh

# Build & package dist/RMST.app
./scripts/build.sh release
open ./dist/RMST.app
```

### Windows (PowerShell)
```powershell
# Build & package dist\RMST-windows-x64\RMST.exe
.\scripts\build-windows.ps1 -Config release
```
