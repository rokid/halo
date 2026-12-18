#!/usr/bin/env bash
# 用 hdiutil 直接打包 .app 为 DMG，绕开 Tauri 默认 create-dmg 对 Finder AppleScript 的依赖。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/src-tauri/target/release/bundle/macos/Alien Remote Control.app"
OUT_DIR="$ROOT/release"
DMG="$OUT_DIR/halo_aarch64.dmg"

if [ ! -d "$APP" ]; then
  echo "未找到 $APP，请先运行 npm run tauri:build" >&2
  exit 1
fi

# 若旧 DMG 仍挂载，hdiutil create 会报「资源忙」。先卸载并等待挂载点彻底消失；
# detach 返回后系统释放需要一点时间，固定 sleep 不够可靠，这里轮询确认。
if [ -d "/Volumes/Alien Remote Control" ]; then
  # 该卷可能被从 DMG 直接启动的 App 占用，普通 detach 会失败，需强制卸载
  hdiutil detach -force "/Volumes/Alien Remote Control"
  for _ in $(seq 1 30); do
    [ ! -d "/Volumes/Alien Remote Control" ] && break
    sleep 1
  done
  sleep 2
fi

mkdir -p "$OUT_DIR"
rm -f "$DMG"

# Tauri 默认生成的 ad-hoc 签名未封存 bundle 资源，Gatekeeper 会判定为“已损坏”。
# 这里重新对整个 .app 做一次完整 ad-hoc 签名，使签名结构合法，
# 这样下载后只会提示“无法验证开发者”，用户可在系统设置里点“仍要打开”。
codesign --force --deep --sign - "$APP"
codesign --verify --deep --strict "$APP"

# hdiutil create 会先挂载一个临时映像再拷贝 .app，收尾卸载时偶尔返回
# 49168「资源忙」。常见原因是旧 DMG 挂载着并从中运行了 App（退出该 App 即可）。
# 卸载释放需要一点时间，这里重试而不是让整次打包失败。
for attempt in 1 2 3 4 5; do
  if hdiutil create -volname "Alien Remote Control" -srcfolder "$APP" -ov -format UDZO "$DMG"; then
    echo "DMG 已生成: $DMG"
    exit 0
  fi
  echo "hdiutil create 第 $attempt 次失败（资源忙），等待后重试" >&2
  hdiutil detach -force "/Volumes/Alien Remote Control" 2>/dev/null || true
  sleep 3
done
echo "DMG 生成失败: hdiutil create 重试 5 次仍报资源忙" >&2
exit 1
