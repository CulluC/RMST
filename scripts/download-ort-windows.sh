#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="1.19.2"
DEST_DIR="$ROOT_DIR/runtime/onnxruntime-win-x64"
ZIP_URL="https://github.com/microsoft/onnxruntime/releases/download/v${VERSION}/onnxruntime-win-x64-${VERSION}.zip"
TMP_DIR="$(mktemp -d)"

trap 'rm -rf "$TMP_DIR"' EXIT

echo "==> Downloading ONNX Runtime v${VERSION} (Windows x64)..."
curl -fL "$ZIP_URL" -o "$TMP_DIR/ort.zip"
unzip -q "$TMP_DIR/ort.zip" -d "$TMP_DIR"

mkdir -p "$DEST_DIR"
cp "$TMP_DIR/onnxruntime-win-x64-${VERSION}/lib/onnxruntime.dll" "$DEST_DIR/onnxruntime.dll"
echo "==> Saved $DEST_DIR/onnxruntime.dll"
