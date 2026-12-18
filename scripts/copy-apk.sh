#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SRC="$ROOT/android/build/rokid-bridge.apk"
DST="$ROOT/pc/src-tauri/resources/rokid-bridge.apk"

if [ ! -f "$SRC" ]; then
  echo "未找到 $SRC，请先构建 APK" >&2
  exit 1
fi

mkdir -p "$(dirname "$DST")"
cp "$SRC" "$DST"
echo "已复制内置 APK: $DST"
