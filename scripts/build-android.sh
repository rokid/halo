#!/usr/bin/env bash
# 构建 Android Bridge APK，并复制到 PC 内置资源目录
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

python3 scripts/build_android.py
bash scripts/copy-apk.sh
