#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
MODEL_DIR="$ROOT_DIR/models/manga-vertical"
mkdir -p "$MODEL_DIR"

BASE_GH="https://github.com/Hon-Lu/OverTranslate-assets/releases/download/manga-vertical-v2"
BASE_MS="https://www.modelscope.cn/models/honlu0921/OverTranslate-assets/resolve/master/manga-vertical-v2"

if [[ ! -f "$MODEL_DIR/detector.onnx" ]]; then
    echo "==> Downloading detector.onnx (FP32)..."
    curl -fSL --retry 3 -o "$MODEL_DIR/detector.onnx.part" \
        "https://huggingface.co/ogkalu/comic-text-and-bubble-detector/resolve/main/detector.onnx"
    mv "$MODEL_DIR/detector.onnx.part" "$MODEL_DIR/detector.onnx"
else
    echo "==> [OK] detector.onnx already present."
fi

FILES=(
    "ocr-encoder.fp16.onnx:f86a0455d63f87d955fe56be1380762ad621ce0dc34d0e4f3e6c512e2562b418"
    "ocr-decoder-cross.fp16.onnx:f96b76dc239d49978d9167b55c58bf65fc786aa9bf3b3792f18c60aa264047ca"
    "ocr-decoder-step.fp16.onnx:3c5e51e18c4f96c0c71cc1ba0122c75067092a1ce269f703c143d3211352b4d5"
    "vocab.txt:a380ec969e2d73858cd84f43cdadb78b8527b12194ea4f797368ac21a24fa98c"
)

for entry in "${FILES[@]}"; do
    name="${entry%%:*}"
    expected="${entry##*:}"
    dest="$MODEL_DIR/$name"

    if [[ -f "$dest" ]]; then
        actual="$(shasum -a 256 "$dest" | awk '{print $1}')"
        if [[ "$actual" == "$expected" ]]; then
            echo "==> [OK] $name already verified."
            continue
        fi
        rm -f "$dest"
    fi

    echo "==> Downloading $name..."
    tmp="$dest.part"
    if ! curl -fSL --retry 3 -o "$tmp" "$BASE_GH/$name"; then
        echo "    GitHub failed, trying ModelScope mirror..."
        curl -fSL --retry 3 -o "$tmp" "$BASE_MS/$name"
    fi

    actual="$(shasum -a 256 "$tmp" | awk '{print $1}')"
    if [[ "$actual" != "$expected" ]]; then
        echo "ERROR: SHA-256 mismatch for $name (got $actual, expected $expected)" >&2
        rm -f "$tmp"
        exit 1
    fi
    mv "$tmp" "$dest"
    echo "    Verified $name"
done

ls -lh "$MODEL_DIR"
