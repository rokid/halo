![HALO - Alien Remote Control](images/banner.png)
# Alien Remote Control

中文 | [English](README.en.md)

<p align="center">
  把若琪外星人音箱，从“只会说官方那套”，变成一台可以自由接入 LLM 与桌面智能体的开放语音终端。
</p>

<p align="center">
  <img alt="version" src="https://img.shields.io/badge/version-0.1.0-blue">
  <img alt="platform" src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows-lightgrey">
  <img alt="stack" src="https://img.shields.io/badge/stack-Tauri%20v2%20%7C%20Rust%20%7C%20Android-orange">
  <img alt="license" src="https://img.shields.io/badge/license-Apache--2.0-blue">
  <img alt="status" src="https://img.shields.io/badge/status-early%20stage-yellow">
</p>

---

## 🔵 写在前面：HALO，重新问好

**HALO - Alien Remote Control** 不只是一次开源，也是一场跨越十年的重新问好。

2015 年，Rokid 发布了它的第一款产品——**Rokid Alien（若琪·外星人）**。它用一圈柔和的灯光、一个唤醒词和一声回应，让很多人第一次看到：原来机器也可以成为家中有温度的伙伴。

我们之所以这么做，是想让这款 ROKID 在 2015 年发布的第一款产品，在新的 AI 时代重新焕发生机；也期望这款融入 ROKID 创始人初心的产品，能在 Agent 的助力下重获新生。

故事的开头，其实只有一张手绘图。2014 年，祝铭明（Misa）离开阿里巴巴，在杭州西溪湿地创办 Rokid。IDG 的楼军回忆，当时连原型机都没有，只有 Misa 画下的一张图——“大概是一个蛋的形状，这里是音响。”几个月后，代号 Alien 的第一台原型机诞生。它有着自然圆润的曲面和一道标志性的白色弧线；连藏在机身里的背光电路板，也被工程师们做到了极简。

| **极简，连电路板也不例外** | **白色弧线，从手中开始** | **2015，向世界问好** |
| :---: | :---: | :---: |
| ![Alien 的背光电路板](images/alien-led-board-2015.jpg) | ![早期工程师正在组装验证版 Alien](images/alien-assembly.jpg) | ![2015 年，Rokid 创始人 Misa 在公司发布 Alien](images/alien-wake-test.jpg) |
| Alien 的背光电路板 | 早期工程师正在组装验证版 Alien，白色弧线已清晰可见 | Rokid 创始人 Misa 在公司发布这款经典产品 |

从一块电路板、一道曲线，到 2015 年 Misa 在台上将它介绍给世界，Alien 留下的是一代工程师最朴素的坚持：把复杂藏起来，把光留给用户。今天，我们让它重新接入 LLM 与桌面 Agent，不是为了复刻过去，而是希望它能继续听懂、回应，并陪伴新的人。

**HALO**，是 Alien 身上的那圈光，也是一句重新向大家说出的问候。愿这款承载着 ROKID 创始人初心的产品，在 Agent 的助力下，在新的 AI 时代重获新生。

---

## Alien Remote Control 由两部分组成：

- **桌面端**（macOS / Windows）：一个基于 Tauri v2 的控制台，负责设备连接、应用安装、WebSocket 服务、智能体配置与消息日志。
- **音箱端**（Android APK）：运行在音箱上的桥接应用，负责唤醒识别、发起 `chat` 请求、执行端侧命令，并用固件 TTS 朗读回复。

配对时桌面端通过一次性无线 ADB 把服务地址、端口和设备 SN 写入 APK 私有配置；此后音箱通过 WebSocket 与桌面端通信，不再依赖 ADB 常连。

> **适用对象**：已 root 并开启无线 ADB 的若琪外星人音箱。本项目用于个人设备上的研究与二次开发，请在你有权管理的设备上使用。

## ✨ 核心特性

- **唤醒即说**：保留音箱原生唤醒词与固件 TTS，说话自然，无额外硬件。
- **多后端智能体，随时切换**：OpenAI 兼容 LLM、Qoder CN、WorkBuddy、Codex / ChatGPT 均内置适配器；切换后立即推送到音箱，当前对话不中断。
- **工具调用直达设备**：在 LLM 的 `tools` 里定义函数，函数名即端侧命令 `type`。内置 `set_volume`（音量）与 `take_photo`（摄像头拍照）示例，模型可自主调用并拿到执行结果。
- **视觉理解闭环**：摄像头采集的图像以 base64 回传给模型，支持“拍一张看看这是什么”这类多轮视觉任务。
- **原生 Agent 零编译接入**：附带 `rokid-agent-adapter` Skill，桌面应用只需以调试端口启动，复制一句提示词即可自动生成 JS 适配器与配置。
- **设备管理一体化**：账号登录自动拉取设备 IP、设备 SN 作为 WS 身份、白名单上报关闭系统 NLP、自带应用一键安装、三方 APK 上传/打开/关闭/卸载。
- **ADB 内置**：macOS 与 Windows 安装包均内置 `adb`，用户无需自行安装或配置环境变量。
- **用完即断**：无线 ADB 仅在需要时连接，操作完成后主动断开，降低音箱侧 adb 进程假死概率。

## 🚀 快速开始

### 前置条件

- 一台已 root、可开启无线 ADB（默认 `5555`）的若琪外星人音箱；
- 音箱与电脑处于同一可信局域网；
- macOS 或 Windows 桌面系统；
- 一个 OpenAI 兼容的模型 API（默认填的是 DeepSeek），或一台可通过 CDP 调试端口启动的桌面 Agent。

### 1. 安装桌面端

从仓库 Releases 下载对应平台的安装包：

- macOS：`halo_aarch64.dmg`
- Windows：NSIS 安装包（构建方式见[从源码构建](#-从源码构建)）

也可以直接克隆仓库自行[构建](#build-from-source)。

### 若琪手机 App

若琪外星人音箱的原配手机应用，是旧版「若琪」/ Rokid 音箱 App（Android 包名 `com.rokid.mobile`）。它用于注册或登录 Rokid 账号，以及绑定、配网音箱。

官方下载页目前仅支持 Android：

- 下载页：[https://s.rokidcdn.com/app/m_index.html](https://s.rokidcdn.com/app/m_index.html)
- 直接下载 APK：[https://s.rokidcdn.com/mobile-app/install_package/rokid.apk](https://s.rokidcdn.com/mobile-app/install_package/rokid.apk)

该 App 的 iOS 版本已无法从 App Store 下载。如果在微信或其他应用内浏览器中无法下载，请按官方页提示，改用系统浏览器打开后再下载。

Rokid AI、Hi Rokid、Rokid AR 以及其它眼镜配套 App 面向 Rokid 眼镜等其他产品，不是若琪外星人的配套应用，请勿当作本音箱的手机端安装。

HALO 桌面控制台也可以用短信验证码登录 Rokid 账号，并通过展示 Wi-Fi 二维码让音箱扫码绑定。手机 App 是原厂配套的账号与配网入口；若已能在控制台完成登录和绑定，后续 HALO 步骤不必再依赖手机 App。

### 扫码登录与配网

不安装原厂手机 App 时，可用手机扫描下方二维码，或[点此打开 HALO 音箱配网页面](https://basecloud.rokidcdn.com/basecloud/prod/alien_wifi_qr.html)：

<p align="center">
  <img alt="HALO 音箱配网二维码" src="images/alien_wifi_qr.png" width="240">
</p>

页面支持手机号 + 短信验证码登录 Rokid 账号，登录后生成 Wi-Fi 配网二维码，用音箱扫码即可完成绑定与联网；完成登录后，后续的桌面端步骤不再依赖手机 App。

### 2. 选择设备

打开控制台，登录账号后从设备列表中选择你的音箱（也可手动填写音箱 IP）。

### 3. 一键初始化设备

控制台首页是一个四步引导流程，按顺序依次完成：

1. **连接设备**：通过无线 ADB 连接到上一步选择的音箱；
2. **安装自带应用**：安装内置 APK，自动读取设备 SN、写入 WebSocket 配置并启动 WS 服务；
3. **打开应用**：在音箱上启动刚安装的桥接应用；
4. **关闭系统 NLP**：上报白名单，避免音箱原厂语音与助手抢答（依赖上一步写入的设备 SN）。

点击绿色「开始步骤」按钮可依次自动执行全部四步；也可点每一步上方的圆圈单独执行某一步。执行中按钮显示「进行中…」，某步失败后变为「重试步骤」，全部完成后变为「重新执行」。

### 4. 配置智能体

进入「智能体配置」：

- **LLM 语言模型**：填写 BaseUrl、API Key、模型名，必要时编辑 System Prompt 与工具定义，点「测试」验证连通。
- **Qoder CN / WorkBuddy / Codex**：选中对应标签页，点「以调试模式启动」拉起应用，再点「设为默认后端」。
- 自定义 Agent 见[接入自己的 Native Agent](#接入自己的-native-agent)。

### 5. 开始对话

对音箱说话即可。控制台右下角的消息日志会实时显示 `chat`、`delta`、`reply` 以及设备命令与结果，便于排查问题。

## 🧠 工作原理

```mermaid
flowchart LR
    A["若琪外星人<br/>唤醒词 · ASR"] -->|chat / WS| B["Alien Remote Control<br/>WS Server :18766"]
    B --> C{处理后端}
    C --> D["LLM<br/>OpenAI 兼容 · 流式"]
    C --> E["Native Agent<br/>CDP · 桌面应用"]
    D -->|delta / reply| B
    E -->|reply| B
    B -->|reply / command| A
    A -->|command_result · image| B
    A -->|固件 TTS| U["用户听到回答"]
```

1. 音箱唤醒后把 ASR 文本封装成 `chat` 帧发到桌面端；
2. 桌面端按当前默认后端选择 LLM 或桌面 Agent，流式生成回复；
3. 如需调用设备能力，模型返回 tool call，桌面端转换成 `command` 帧下发并等待 `command_result`；
4. 回复经 `delta` / `reply` 帧回到音箱，由固件 TTS 朗读。

## 🤖 智能体后端

### LLM 与端侧命令

LLM 使用 OpenAI Chat Completions 兼容协议，支持流式输出、最大工具轮数和视觉输入。工具定义是标准 OpenAI `tools` JSON 数组，**函数名就是 WebSocket 命令的 `type`**，参数会被平铺进命令帧：

```json
[
  {
    "type": "function",
    "function": {
      "name": "set_volume",
      "description": "调整音箱音量，action 为 up/down/mute/unmute/set",
      "parameters": {
        "type": "object",
        "properties": {
          "action": { "type": "string" },
          "value": { "type": "integer" }
        },
        "required": ["action"]
      }
    }
  }
]
```

默认内置 `set_volume` 与 `take_photo`。清空工具定义即关闭工具调用。命令执行结果（含图片）会作为 tool result 回灌给模型，形成完整的多轮 harness。

### 内置 Native Agent

开箱即用的适配器：

| 后端 | 默认 CDP 端口 | 说明 |
| --- | --- | --- |
| Qoder CN | 9223 | 内置 JS 适配器 |
| WorkBuddy | 9224 | 内置 JS 适配器 |
| Codex / ChatGPT | 9226 | 内置 JS 适配器 |

在对应标签页点「以调试模式启动」即可用预设端口拉起应用。误删配置或端口被占用导致不匹配时，点「恢复内置」刷回内置值。

### 接入自己的 Native Agent

1. 在「智能体配置 → ＋ 新增 Agent」中填写 Agent ID、显示名称、应用路径和 CDP 端口并保存；
2. 点「下载 Skill」，把整包放进目标应用的 skills 目录；或点「以调试模式启动」自动安装到本机已有 skills 目录；
3. 复制页面生成的短提示词，粘贴到目标应用，例如：

   ```text
   用 rokid-agent-adapter skill，给调试端口 9224 的应用生成 Alien Remote Control 适配器 JS。
   ```

4. Skill 会只读探测页面 DOM、推断选择器与输入方式，写出 `agents/<id>.js` 与 `.json`；回到控制台点「刷新列表」即可看到新 Agent，点「设为默认后端」生效。

选择器、轮询参数等高级字段由 Skill 生成并固化在 JS 中，无需手工填写。详细说明见 [`skills/rokid-agent-adapter/SKILL.md`](skills/rokid-agent-adapter/SKILL.md)。

## 🔌 WebSocket 协议

连接地址（设备 SN 即身份，写入配置后由 APK 自动使用）：

```text
ws://<PC-IP>:18766/?sn=<设备SN>&account=<设备SN>
```

主要消息类型：

| 方向 | type | 说明 |
| --- | --- | --- |
| APK → PC | `auth` | 未带 query 时可用首帧上报 `sn` / `account` 认证 |
| PC → APK | `welcome` | 认证成功，携带 `clientId` 与当前 `backend` |
| PC → APK | `error` | 如 `code: unauthorized` |
| APK → PC | `chat` | `request_id` / `text` / `backend` |
| PC → APK | `delta` | 流式文本片段 |
| PC → APK | `reply` | 完整回复，`done: true` |
| PC → APK | `backend_changed` | 默认后端被切换，携带 `backend`、`previous_backend`、`ts` |
| PC ↔ APK | `command` / `command_result` | 端侧命令与执行结果，按 `command_id` 配对 |
| APK → PC | `image` / `image_frame` / `camera_frame` | base64 图像，关联 `command_id` |

`backend_changed` 只用于同步音箱侧显示；实际聊天始终由桌面端按当前配置选择后端。切换时若无连接不会补发，下次连接可从 `welcome.backend` 获取当前后端。

## 📁 目录结构

```text
.
├── android/                     # 音箱端 APK 源码（cn.rokid.bridge, API 19）
│   ├── AndroidManifest.xml
│   └── src/cn/rokid/bridge/     # Wake 识别、WS 客户端、TTS、摄像头、音量、UI
├── pc/                          # 桌面端 Tauri v2 工程
│   ├── src/                     # 控制台前端（Vite + 原生 JS）
│   ├── src-tauri/               # Rust 后端
│   │   ├── src/                 # adb / ws_worker / llm / agent / cdp / account / config / skill
│   │   ├── resources/agents/    # 内置 Qoder / WorkBuddy / Codex 适配器
│   │   ├── binaries/            # 内置 adb / adb.exe
│   │   └── resources/           # 内置 rokid-bridge.apk
│   └── scripts/package-dmg.sh   # macOS DMG 打包
├── skills/rokid-agent-adapter/  # 可下载的 Native Agent Skill
├── scripts/                     # APK → 复制 → Tauri → DMG 一键构建脚本
├── prompt                       # 内部开发记录（不参与构建）
├── images/                      # README 中的研发老照片与配网二维码
└── README.md
```

<a id="build-from-source"></a>

## 🛠 从源码构建

### 桌面端开发模式

需要 Node.js、npm 与 Rust 1.77.2+：

```bash
cd pc
npm install
npm run tauri:dev
```

### macOS 完整包（APK → App → DMG）

构建 Android APK 还需要 JDK 17+ 与 Android SDK（API 19 + build-tools 35.0.0）：

```bash
export ANDROID_HOME=/path/to/Android/sdk
export ANDROID_BUILD_TOOLS="$ANDROID_HOME/build-tools/35.0.0"
export ANDROID_JAR="$ANDROID_HOME/platforms/android-19/android.jar"

# 一键：APK → 复制到内置资源 → Tauri App → DMG
npm run build:all
```

常用 npm 脚本：

| 命令 | 作用 |
| --- | --- |
| `npm run build:apk` | 仅构建音箱 APK |
| `npm run copy:apk` | 把 APK 复制到桌面端内置资源目录 |
| `npm run tauri:build` | 构建 `.app` |
| `npm run build:dmg` | 把 `.app` 打成 DMG |
| `npm run build:all` | 从 APK 到 DMG 的完整流水线 |

产物：

- `.app`：`pc/src-tauri/target/release/bundle/macos/Alien Remote Control.app`
- DMG：`pc/release/halo_aarch64.dmg`

### Windows 安装包

内置 `adb.exe`，使用 NSIS 打包。请在 Windows 机器或 Windows CI runner 上执行：

```bash
cd pc
npm install
npm run tauri:build:win
```

`scripts/build-windows.ps1` 会在构建后把安装包复制到 `pc/release/halo_x64-setup.exe`（直接执行 `npm run tauri:build:win` 则产物仍在 `pc/src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/`）。首次运行时 Windows 防火墙可能提示 `adb.exe` 联网，请允许局域网访问；WS 服务监听 `18766` 端口时同样请放行。

Windows 上的智能体配置与 macOS 有一处差异：内置 Native Agent（Qoder CN / WorkBuddy / Codex）的应用路径留空，需在该标签页点「选择应用」手动选中已安装应用的 `.exe` 文件，再点「以调试模式启动」。配置会保存在本机，下次打开自动读回。启动、进程检测与重启在 Windows 上通过 `tasklist`/`taskkill` 完成。

## ⚙️ 配置与隐私

- 配置目录由系统数据目录决定：macOS `~/Library/Application Support/rokid-halo/`、Windows `%APPDATA%/rokid-halo/`、Linux `$XDG_DATA_HOME/rokid-halo/`（默认 `~/.local/share`）；
- `config.json` 保存设备、WS、LLM、账号等配置，API Key 落盘权限为 `0600`，再次打开时会读回展示；
- Agent 配置与 JS 适配器位于配置目录下的 `agents/`；
- 仅在可信局域网使用，不要把 WS 端口 `18766` 或 ADB 端口 `5555` 暴露到公网。

## ❓ 常见问题

**Q：DMG 打开提示“已损坏，无法打开”？**  
A：构建脚本会对 `.app` 做完整 ad-hoc 重签名，但下载后仍可能被 Gatekeeper 拦截。在系统设置 → 隐私与安全性中点「仍要打开」，或右键选择「打开」。

**Q：无线 ADB 连不上音箱？**  
A：确认音箱已 root、无线 ADB 已开启且 IP 正确。本项目的操作方式是连接完成后立即断开，避免音箱侧 adb 进程长期挂起；下次操作会重新连接。

**Q：音箱连上了但没有回复？**  
A：先看控制台消息日志：是否收到 `chat`、后端是否返回 `delta` / `reply`、是否报错 `unauthorized`。常见原因是写入 WS 配置时未读到设备 SN，或默认后端未设为期望的后端。

**Q：想恢复内置的 Qoder / WorkBuddy / Codex 怎么办？**  
A：在「＋ 新增 Agent」面板点「恢复内置」，会覆盖同名配置。

## 🤝 贡献

欢迎通过 Issue 反馈问题，或通过 Pull Request 贡献代码：

1. Fork 本仓库并创建分支；
2. 保持改动聚焦，补充必要的说明或测试；
3. 提交 PR 并描述改动动机与验证方式。

提交前请确认没有把 API Key、账号 token、设备 SN 等敏感信息写进代码或文档。

## 📄 许可证

本项目采用 [Apache License 2.0](LICENSE) 开源。你可以自由使用、修改与再分发（包括商用），但需保留版权与许可声明、附带许可证副本、标注修改过的文件，并遵守其中的专利授权与免责条款。完整条款见 [`LICENSE`](LICENSE)。

## 🙏 致谢

本项目参考了社区中已有的桌面 Agent 接入方案。感谢所有为音箱开放生态做过探索的人。
