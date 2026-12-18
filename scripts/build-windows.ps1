# 在 Windows 上一键构建 Alien Remote Control 的 NSIS 安装包
# 前置条件：Node.js 18+、Rust 工具链、Visual Studio Build Tools（"使用 C++ 的桌面开发"工作负载）
# 用法：在 PowerShell 中执行  .\scripts\build-windows.ps1
# 产物：构建完成后自动复制到 pc\release\（与 macOS DMG 输出目录一致）
$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$PcDir = Join-Path $Root "pc"

Write-Host "==> 检查构建环境" -ForegroundColor Green

if (-not (Get-Command node -ErrorAction SilentlyContinue)) {
    throw "未找到 Node.js，请先安装 Node.js 18+：https://nodejs.org/"
}
if (-not (Get-Command npm -ErrorAction SilentlyContinue)) {
    throw "未找到 npm，请先安装 Node.js 18+：https://nodejs.org/"
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "未找到 Rust，请先安装 Rust 工具链：https://rustup.rs/"
}
if (-not (Get-Command rustup -ErrorAction SilentlyContinue)) {
    throw "未找到 rustup，请先安装 Rust 工具链：https://rustup.rs/"
}

Write-Host "提示：请确保已安装 Visual Studio Build Tools 的 '使用 C++ 的桌面开发' 工作负载。" -ForegroundColor Yellow
Write-Host "提示：Windows 11 自带 WebView2；Windows 10 请确保已安装 WebView2 运行时。" -ForegroundColor Yellow

Write-Host "==> 安装 Rust Windows MSVC target" -ForegroundColor Green
rustup target add x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) { throw "rustup target add 失败" }

Write-Host "==> 安装前端依赖" -ForegroundColor Green
Push-Location $PcDir
try {
    npm install
    if ($LASTEXITCODE -ne 0) { throw "npm install 失败" }

    Write-Host "==> 构建 NSIS 安装包" -ForegroundColor Green
    npm run tauri:build:win
    if ($LASTEXITCODE -ne 0) { throw "npm run tauri:build:win 失败" }
}
finally {
    Pop-Location
}

$BundleDir = Join-Path $PcDir "src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis"
$OutDir = Join-Path $PcDir "release"

Write-Host "==> 拷贝安装包到 pc/release" -ForegroundColor Green
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$installers = @(Get-ChildItem -Path $BundleDir -Filter "*.exe" -ErrorAction SilentlyContinue)
if ($installers.Count -eq 0) {
    throw "未在 $BundleDir 找到 NSIS 安装包"
}
$target = Join-Path $OutDir "halo_x64-setup.exe"
Copy-Item -Path $installers[0].FullName -Destination $target -Force
Write-Host "  $target"
Write-Host "==> 构建完成，安装包位于 $OutDir" -ForegroundColor Green
