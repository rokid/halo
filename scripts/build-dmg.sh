#!/usr/bin/env bash
# 一键完整打包：Android APK -> 复制到内置资源 -> Tauri App -> DMG
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

# 1. Android APK + 复制到 pc/src-tauri/resources
bash scripts/build-android.sh

# 2. Tauri 前端 + Rust 编译 + .app
cd "$ROOT/pc"
npm run tauri:build

# 3. 重签名 .app 并生成 DMG
bash scripts/package-dmg.sh

echo "打包完成：$ROOT/pc/release/halo_aarch64.dmg"
