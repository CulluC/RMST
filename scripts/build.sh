#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
CONFIG="${1:-debug}"

export PATH="$HOME/.cargo/bin:$PATH"
if [[ -z "${DEVELOPER_DIR:-}" ]] && ! xcrun --find swift >/dev/null 2>&1; then
    if [[ -d /Library/Developer/CommandLineTools ]]; then
        export DEVELOPER_DIR=/Library/Developer/CommandLineTools
    fi
fi
if [[ -z "${SDKROOT:-}" ]]; then
    if xcrun --show-sdk-path >/dev/null 2>&1; then
        export SDKROOT="$(xcrun --show-sdk-path)"
    elif [[ -d /Library/Developer/CommandLineTools/SDKs/MacOSX.sdk ]]; then
        export SDKROOT=/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk
    fi
fi

if [[ -n "${DEVELOPER_DIR:-}" && -x "$DEVELOPER_DIR/usr/bin/swift" ]]; then
    SWIFT_BIN="$DEVELOPER_DIR/usr/bin/swift"
else
    SWIFT_BIN="swift"
fi

echo "==> [1/3] Building rmst-core ($CONFIG)..."
if [[ "$CONFIG" == "universal" ]]; then
    cargo build --manifest-path "$ROOT_DIR/Cargo.toml" --release --target aarch64-apple-darwin
    cargo build --manifest-path "$ROOT_DIR/Cargo.toml" --release --target x86_64-apple-darwin
    mkdir -p "$ROOT_DIR/target/universal-release"
    lipo -create \
        "$ROOT_DIR/target/aarch64-apple-darwin/release/librmst_core.a" \
        "$ROOT_DIR/target/x86_64-apple-darwin/release/librmst_core.a" \
        -output "$ROOT_DIR/target/universal-release/librmst_core.a"
    RUST_LIB_DIR="$ROOT_DIR/target/universal-release"
elif [[ "$CONFIG" == "release" ]]; then
    cargo build --manifest-path "$ROOT_DIR/Cargo.toml" --release
    RUST_LIB_DIR="$ROOT_DIR/target/release"
else
    cargo build --manifest-path "$ROOT_DIR/Cargo.toml"
    RUST_LIB_DIR="$ROOT_DIR/target/debug"
fi

echo "==> [2/3] Building macOS Swift shell RMST ($CONFIG)..."
SWIFT_FLAGS=()
if [[ "${RMST_SWIFTPM_DISABLE_SANDBOX:-0}" == "1" ]]; then
    SWIFT_FLAGS+=(--disable-sandbox)
fi

if [[ "$CONFIG" == "universal" ]]; then
    ARM_BIN="$ROOT_DIR/macos/.build/arm64-apple-macosx/release/RMST"
    X64_BIN="$ROOT_DIR/macos/.build/x86_64-apple-macosx/release/RMST"
    rm -f "$ARM_BIN" "$X64_BIN"
    "$SWIFT_BIN" build \
        "${SWIFT_FLAGS[@]}" \
        --package-path "$ROOT_DIR/macos" \
        -c release \
        --triple arm64-apple-macosx \
        -Xlinker "-L$ROOT_DIR/target/aarch64-apple-darwin/release" \
        -Xlinker "-lrmst_core"
    "$SWIFT_BIN" build \
        "${SWIFT_FLAGS[@]}" \
        --package-path "$ROOT_DIR/macos" \
        -c release \
        --triple x86_64-apple-macosx \
        -Xlinker "-L$ROOT_DIR/target/x86_64-apple-darwin/release" \
        -Xlinker "-lrmst_core"
    mkdir -p "$ROOT_DIR/macos/.build/universal-release"
    BIN_PATH="$ROOT_DIR/macos/.build/universal-release/RMST"
    lipo -create "$ARM_BIN" "$X64_BIN" -output "$BIN_PATH"
else
    BIN_PATH="$ROOT_DIR/macos/.build/$CONFIG/RMST"
    # SwiftPM does not track external -Xlinker static libraries; remove the linked binary so
    # changes in librmst_core.a are always linked into the fresh executable.
    rm -f "$BIN_PATH"
    "$SWIFT_BIN" build \
        "${SWIFT_FLAGS[@]}" \
        --package-path "$ROOT_DIR/macos" \
        -c "$CONFIG" \
        -Xlinker "-L$RUST_LIB_DIR" \
        -Xlinker "-lrmst_core"
fi

APP_DIR="$ROOT_DIR/dist/RMST.app"

echo "==> [3/3] Packaging $APP_DIR..."
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources" "$APP_DIR/Contents/Frameworks"
cp "$BIN_PATH" "$APP_DIR/Contents/MacOS/RMST"

ORT_DYLIB="$ROOT_DIR/runtime/onnxruntime/lib/libonnxruntime.1.19.2.dylib"
if [[ -f "$ORT_DYLIB" ]]; then
    cp "$ORT_DYLIB" "$APP_DIR/Contents/Frameworks/libonnxruntime.1.19.2.dylib"
fi

APP_ICON="$ROOT_DIR/macos/Resources/AppIcon.icns"
if [[ -f "$APP_ICON" ]]; then
    cp "$APP_ICON" "$APP_DIR/Contents/Resources/AppIcon.icns"
fi

for TRAY_ICON in MenuBarIcon.png MenuBarIcon@2x.png MenuBarIcon@3x.png; do
    if [[ -f "$ROOT_DIR/macos/Resources/$TRAY_ICON" ]]; then
        cp "$ROOT_DIR/macos/Resources/$TRAY_ICON" "$APP_DIR/Contents/Resources/$TRAY_ICON"
    fi
done

cat > "$APP_DIR/Contents/Info.plist" << 'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleExecutable</key>
    <string>RMST</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleIdentifier</key>
    <string>com.rmst.app</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>RMST</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>0.1.0</string>
    <key>CFBundleVersion</key>
    <string>1</string>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <key>LSUIElement</key>
    <true/>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSScreenCaptureUsageDescription</key>
    <string>RMST requires Screen Recording permission to read text inside your selected region locally.</string>
</dict>
</plist>
PLIST

if command -v codesign >/dev/null 2>&1; then
    SIGN_ID="${RMST_SIGN_IDENTITY:-}"
    if [[ -z "$SIGN_ID" ]] && security find-identity -v -p codesigning 2>/dev/null | grep -q '"RMST Dev"'; then
        SIGN_ID="RMST Dev"
    fi
    if [[ -n "$SIGN_ID" ]]; then
        echo "==> Signing with identity: $SIGN_ID"
        codesign --force --deep --sign "$SIGN_ID" "$APP_DIR"
    else
        codesign --force --deep --sign - "$APP_DIR" >/dev/null 2>&1 || true
    fi
fi

echo "==> Build complete: $APP_DIR"
