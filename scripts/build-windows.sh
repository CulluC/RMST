#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
CONFIG="${1:-release}"
TARGET="x86_64-pc-windows-gnu"

export PATH="$HOME/.cargo/bin:/usr/local/bin:/opt/homebrew/bin:$PATH"

if ! command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1; then
    echo "Error: x86_64-w64-mingw32-gcc not found."
    echo "Install MinGW-w64 on macOS via: brew install mingw-w64"
    exit 1
fi

echo "==> [1/2] Cross-compiling RMST.exe ($TARGET, $CONFIG)..."
if [[ "$CONFIG" == "release" ]]; then
    cargo build --manifest-path "$ROOT_DIR/Cargo.toml" -p rmst-win --target "$TARGET" --release
    BIN_PATH="$ROOT_DIR/target/$TARGET/release/RMST.exe"
else
    cargo build --manifest-path "$ROOT_DIR/Cargo.toml" -p rmst-win --target "$TARGET"
    BIN_PATH="$ROOT_DIR/target/$TARGET/debug/RMST.exe"
fi

OUT_DIR="$ROOT_DIR/dist/RMST-windows-x64"
echo "==> [2/2] Packaging $OUT_DIR..."
rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR"
cp "$BIN_PATH" "$OUT_DIR/RMST.exe"

ORT_DLL="$ROOT_DIR/runtime/onnxruntime-win-x64/onnxruntime.dll"
if [[ -f "$ORT_DLL" ]]; then
    cp "$ORT_DLL" "$OUT_DIR/onnxruntime.dll"
else
    echo "Note: $ORT_DLL not found. Run ./scripts/download-ort-windows.sh to bundle vertical manga OCR runtime."
fi

MANGA_DIR="$ROOT_DIR/models/manga-vertical"
if [[ -d "$MANGA_DIR" ]]; then
    mkdir -p "$OUT_DIR/models"
    cp -R "$MANGA_DIR" "$OUT_DIR/models/manga-vertical"
fi

echo "==> Build complete: $OUT_DIR/RMST.exe"
