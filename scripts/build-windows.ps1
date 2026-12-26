param(
    [ValidateSet("debug", "release")]
    [string]$Config = "release"
)

$ErrorActionPreference = "Stop"
$RootDir = Split-Path -Parent $PSScriptRoot

Write-Host "==> [1/2] Building RMST for Windows ($Config)..."
if ($Config -eq "release") {
    cargo build --manifest-path "$RootDir\Cargo.toml" -p rmst-win --release
    $BinPath = "$RootDir\target\release\RMST.exe"
} else {
    cargo build --manifest-path "$RootDir\Cargo.toml" -p rmst-win
    $BinPath = "$RootDir\target\debug\RMST.exe"
}

$OutDir = "$RootDir\dist\RMST-windows-x64"
Write-Host "==> [2/2] Packaging $OutDir..."
if (Test-Path $OutDir) { Remove-Item -Recurse -Force $OutDir }
New-Item -ItemType Directory -Path $OutDir | Out-Null
Copy-Item $BinPath "$OutDir\RMST.exe"

$OrtDll = "$RootDir\runtime\onnxruntime-win-x64\onnxruntime.dll"
if (Test-Path $OrtDll) {
    Copy-Item $OrtDll "$OutDir\onnxruntime.dll"
} else {
    Write-Host "Note: runtime\onnxruntime-win-x64\onnxruntime.dll not found (optional; needed for vertical manga OCR)."
}

$MangaDir = "$RootDir\models\manga-vertical"
if (Test-Path $MangaDir) {
    New-Item -ItemType Directory -Path "$OutDir\models" -Force | Out-Null
    Copy-Item -Recurse $MangaDir "$OutDir\models\manga-vertical"
}

Write-Host "==> Build complete: $OutDir\RMST.exe"
