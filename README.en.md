![HALO - Alien Remote Control](images/banner.png)
# Alien Remote Control

[中文](README.md) | English

<p align="center">
  Turn your Rokid Alien speaker — stuck with the stock voice — into an open voice terminal that can freely hook up LLMs and desktop agents.
</p>

<p align="center">
  <img alt="version" src="https://img.shields.io/badge/version-0.1.0-blue">
  <img alt="platform" src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows-lightgrey">
  <img alt="stack" src="https://img.shields.io/badge/stack-Tauri%20v2%20%7C%20Rust%20%7C%20Android-orange">
  <img alt="license" src="https://img.shields.io/badge/license-Apache--2.0-blue">
  <img alt="status" src="https://img.shields.io/badge/status-early%20stage-yellow">
</p>

---

## 🔵 Before We Begin: HALO, a New Hello

**HALO - Alien Remote Control** is not just an open-source release — it is a reintroduction more than a decade in the making.

In 2015, Rokid launched its first product, **Rokid Alien**. With a soft ring of light, a wake word, and a response, it showed many people for the first time that a machine could become a warm companion in the home.

Our goal is to breathe new life into Rokid's first product, released in 2015, and help a device that embodies the company's founding vision find renewed purpose with the help of agents.

The story began with a single hand-drawn sketch. In 2014, Misa Zhu (祝铭明) left Alibaba and founded Rokid in Hangzhou's Xixi Wetland. Lou Jun of IDG recalls that there was not even a prototype then — only a drawing by Misa: "roughly an egg shape, with the speaker here." A few months later, the first prototype, codenamed Alien, was born. It had naturally rounded curves and a signature white arc; even the backlit circuit board hidden inside was pared down to the essentials.

| **Minimalism, down to the circuit board** | **The white arc starts in your hands** | **2015: Hello, world** |
| :---: | :---: | :---: |
| ![Alien's backlit circuit board](images/alien-led-board-2015.jpg) | ![Early engineers assembling a validation prototype of Alien](images/alien-assembly.jpg) | ![Rokid founder Misa unveiling Alien at the company in 2015](images/alien-wake-test.jpg) |
| Alien's backlit circuit board | Early engineers assembling a validation prototype; the signature white arc is already clearly visible | Rokid founder Misa unveiling this classic product at the company in 2015 |

From a circuit board and a curve to Misa introducing Alien to the world in 2015, the device embodied the simple conviction of a generation of engineers: hide the complexity and leave the light to the user. Today, we're reconnecting it to LLMs and desktop agents — not to recreate the past, but so it can keep understanding, responding, and keeping new people company.

**HALO** is the ring of light on Alien, and a fresh greeting to everyone. May this product, carrying Rokid's founding vision, find new life in the new AI era with the help of agents.

---

## Alien Remote Control consists of two parts:

- **Desktop app** (macOS / Windows): a Tauri v2-based console for device connection, app installation, the WebSocket service, agent configuration, and message logs.
- **Speaker app** (Android APK): a bridge app running on the speaker that handles wake-word recognition, issues `chat` requests, executes on-device commands, and speaks replies through the firmware TTS.

During pairing, the desktop app writes the service address, port, and device SN into the APK's private config over a one-time wireless ADB connection. After that, the speaker talks to the desktop app over WebSocket — no persistent ADB connection is needed.

> **Intended for**: rooted Rokid Alien speakers with wireless ADB enabled. This project is for research and tinkering on your own devices — use it only on devices you are authorized to manage.

## ✨ Features

- **Speak to interact**: keeps the speaker's native wake word and firmware TTS — natural speech, no extra hardware.
- **Multiple agent backends, switch anytime**: built-in adapters for OpenAI-compatible LLMs, Qoder CN, WorkBuddy, and Codex / ChatGPT. Switching pushes the change to the speaker instantly, without interrupting the current conversation.
- **Tool calls reach the device**: define functions in the LLM's `tools`; the function name is the on-device command `type`. Built-in examples `set_volume` (volume) and `take_photo` (camera capture) let the model call device capabilities on its own and get the results back.
- **Visual understanding loop**: camera frames are sent back to the model as base64, enabling multi-turn visual tasks such as "take a photo and tell me what this is".
- **Zero-compile native agent onboarding**: ships with the `rokid-agent-adapter` Skill — just start the desktop app with a debug port and paste one prompt to auto-generate the JS adapter and config.
- **All-in-one device management**: account login auto-fetches device IPs, uses the device SN as the WS identity, reports the whitelist to disable system NLP, one-click installs the bundled app, and uploads/opens/stops/uninstalls third-party APKs.
- **ADB bundled**: both macOS and Windows installers include `adb` — no manual installation or PATH setup required.
- **Connect only when needed**: wireless ADB is connected only on demand and actively disconnected after each operation, reducing the chance of a stuck adb process on the speaker.

## 🚀 Quick Start

### Prerequisites

- A rooted Rokid Alien speaker with wireless ADB enabled (port `5555` by default);
- The speaker and computer on the same trusted LAN;
- A macOS or Windows desktop system;
- An OpenAI-compatible model API (DeepSeek is filled in by default), or a desktop agent that can be started with a CDP debug port.

### 1. Install the desktop app

Download the installer for your platform from the repository's Releases:

- macOS: `halo_aarch64.dmg`
- Windows: NSIS installer (see [Build from Source](#-build-from-source))

You can also clone the repository and [build it yourself](#build-from-source).

### Rokid phone app

The original companion phone app for the Rokid Alien speaker is the older Rokid / 若琪 speaker app (Android package `com.rokid.mobile`). It is used to register or sign in to a Rokid account and to bind / set up the speaker.

The official download page currently supports Android only:

- Download page: [https://s.rokidcdn.com/app/m_index.html](https://s.rokidcdn.com/app/m_index.html)
- Direct APK: [https://s.rokidcdn.com/mobile-app/install_package/rokid.apk](https://s.rokidcdn.com/mobile-app/install_package/rokid.apk)

The iOS listing is no longer available on the App Store. If WeChat or another in-app browser blocks the APK download, follow the official page and open it in the system browser.

Rokid AI, Hi Rokid, Rokid AR, and other glasses companion apps are for different Rokid products. They are not the Alien speaker companion.

The HALO desktop console can also sign in to a Rokid account with an SMS code and bind the speaker by showing a Wi-Fi QR code. The phone app is the original companion for account setup and speaker binding. If you can already log in and bind from the console, later HALO steps do not depend on the phone app.

### Sign in and set up by QR code

Without installing the original phone app, scan the QR code below with your phone, or [open the HALO Wi-Fi setup page](https://basecloud.rokidcdn.com/basecloud/prod/alien_wifi_qr.html) directly:

<p align="center">
  <img alt="HALO Wi-Fi setup QR code" src="images/alien_wifi_qr.png" width="240">
</p>

The page supports signing in to a Rokid account with a phone number and SMS code. After signing in, it generates a Wi-Fi QR code for the speaker to scan and complete binding and setup. Once signed in, the later desktop steps no longer depend on the phone app.

### 2. Select a device

Open the console, log in, and choose your speaker from the device list (or enter its IP manually).

### 3. One-click device setup

The console home page has a four-step guided flow, completed in order:

1. **Connect device**: connect to the speaker selected in the previous step over wireless ADB;
2. **Install bundled app**: install the included APK, read the device SN, write the WebSocket config, and start the WS service;
3. **Open app**: launch the freshly installed bridge app on the speaker;
4. **Disable system NLP**: report the whitelist to stop the speaker's stock voice from talking over the assistant (requires the device SN written in the previous step).

Click the green **Start Steps** button to run all four steps automatically, or click the circle above any single step to run just that one. The button reads "Running…" while in progress, "Retry Step" after a failure, and "Run Again" once everything is done.

### 4. Configure the agent

Open **Agent Configuration**:

- **LLM language model**: fill in BaseUrl, API Key, and model name; edit the System Prompt and tool definitions if needed; click **Test** to verify connectivity.
- **Qoder CN / WorkBuddy / Codex**: select the matching tab, click **Launch in debug mode** to start the app, then **Set as default backend**.
- For custom agents, see [Bring Your Own Native Agent](#bring-your-own-native-agent).

### 5. Start talking

Just speak to the speaker. The message log in the lower-right corner of the console shows `chat`, `delta`, `reply`, plus device commands and their results in real time for troubleshooting.

## 🧠 How It Works

```mermaid
flowchart LR
    A["Rokid Alien speaker<br/>wake word · ASR"] -->|chat / WS| B["Alien Remote Control<br/>WS Server :18766"]
    B --> C{backend}
    C --> D["LLM<br/>OpenAI-compatible · streaming"]
    C --> E["Native Agent<br/>CDP · desktop app"]
    D -->|delta / reply| B
    E -->|reply| B
    B -->|reply / command| A
    A -->|command_result · image| B
    A -->|firmware TTS| U["user hears the reply"]
```

1. On wake, the speaker packs the ASR text into a `chat` frame and sends it to the desktop app;
2. The desktop app picks the LLM or desktop agent according to the current default backend and streams the reply;
3. If a device capability is needed, the model returns a tool call, which the desktop app converts into a `command` frame and waits for `command_result`;
4. The reply comes back through `delta` / `reply` frames and is spoken by the speaker's firmware TTS.

## 🤖 Agent Backends

### LLM and on-device commands

The LLM speaks the OpenAI Chat Completions protocol, with streaming output, a configurable maximum number of tool rounds, and vision input. Tool definitions are a standard OpenAI `tools` JSON array — **the function name is the WebSocket command `type`**, and its parameters are flattened into the command frame:

```json
[
  {
    "type": "function",
    "function": {
      "name": "set_volume",
      "description": "Adjust the speaker volume; action is up/down/mute/unmute/set",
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

`set_volume` and `take_photo` are built in by default. Clearing the tool definitions disables tool calls. Command results (including images) are fed back to the model as tool results, forming a complete multi-turn harness.

### Built-in Native Agents

Ready-to-use adapters:

| Backend | Default CDP port | Notes |
| --- | --- | --- |
| Qoder CN | 9223 | built-in JS adapter |
| WorkBuddy | 9224 | built-in JS adapter |
| Codex / ChatGPT | 9226 | built-in JS adapter |

Click **Launch in debug mode** on the matching tab to start the app on the preset port. If you delete a config by mistake or a port conflict causes a mismatch, click **Restore built-in** to reset to the built-in values.

### Bring Your Own Native Agent

1. In **Agent Configuration → + Add Agent**, fill in the Agent ID, display name, app path, and CDP port, then save;
2. Click **Download Skill** and drop the whole package into the target app's skills directory — or click **Launch in debug mode** to install it into the existing local skills directory;
3. Copy the short prompt generated on the page and paste it into the target app, for example:

   ```text
   Use the rokid-agent-adapter skill to generate an Alien Remote Control adapter JS for the app on debug port 9224.
   ```

4. The Skill reads the page DOM read-only, infers selectors and input methods, and writes `agents/<id>.js` and `.json`. Back in the console, click **Refresh List** to see the new Agent, then **Set as default backend** to activate it.

Advanced fields such as selectors and polling parameters are generated by the Skill and baked into the JS — no manual entry needed. See [`skills/rokid-agent-adapter/SKILL.md`](skills/rokid-agent-adapter/SKILL.md) for details.

## 🔌 WebSocket Protocol

Connection URL (the device SN is the identity; once written to the config, the APK uses it automatically):

```text
ws://<PC-IP>:18766/?sn=<deviceSN>&account=<deviceSN>
```

Main message types:

| Direction | type | Notes |
| --- | --- | --- |
| APK → PC | `auth` | when there is no query string, the first frame can report `sn` / `account` to authenticate |
| PC → APK | `welcome` | authentication succeeded; carries `clientId` and the current `backend` |
| PC → APK | `error` | e.g. `code: unauthorized` |
| APK → PC | `chat` | `request_id` / `text` / `backend` |
| PC → APK | `delta` | streamed text fragment |
| PC → APK | `reply` | complete reply, `done: true` |
| PC → APK | `backend_changed` | default backend was switched; carries `backend`, `previous_backend`, `ts` |
| PC ↔ APK | `command` / `command_result` | on-device command and its result, paired by `command_id` |
| APK → PC | `image` / `image_frame` / `camera_frame` | base64 image, associated with `command_id` |

`backend_changed` only syncs what the speaker displays; actual chatting always uses the backend chosen by the desktop app according to the current config. It is not replayed if there is no active connection at switch time — on the next connection, read `welcome.backend` for the current backend.

## 📁 Project Layout

```text
.
├── android/                     # speaker APK source (cn.rokid.bridge, API 19)
│   ├── AndroidManifest.xml
│   └── src/cn/rokid/bridge/     # wake detection, WS client, TTS, camera, volume, UI
├── pc/                          # desktop Tauri v2 project
│   ├── src/                     # console frontend (Vite + vanilla JS)
│   ├── src-tauri/               # Rust backend
│   │   ├── src/                 # adb / ws_worker / llm / agent / cdp / account / config / skill
│   │   ├── resources/agents/    # built-in Qoder / WorkBuddy / Codex adapters
│   │   ├── binaries/            # bundled adb / adb.exe
│   │   └── resources/           # bundled rokid-bridge.apk
│   └── scripts/package-dmg.sh   # macOS DMG packaging
├── skills/rokid-agent-adapter/  # downloadable Native Agent Skill
├── scripts/                     # one-click APK → copy → Tauri → DMG build
├── prompt                       # internal dev notes (not part of the build)
├── images/                      # old R&D photos and the Wi-Fi setup QR code used in these READMEs
├── README.md                    # Chinese docs
└── README.en.md                 # English docs
```

<a id="build-from-source"></a>

## 🛠 Build from Source

### Desktop dev mode

Requires Node.js, npm, and Rust 1.77.2+:

```bash
cd pc
npm install
npm run tauri:dev
```

### Full macOS package (APK → App → DMG)

Building the Android APK also requires JDK 17+ and the Android SDK (API 19 + build-tools 35.0.0):

```bash
export ANDROID_HOME=/path/to/Android/sdk
export ANDROID_BUILD_TOOLS="$ANDROID_HOME/build-tools/35.0.0"
export ANDROID_JAR="$ANDROID_HOME/platforms/android-19/android.jar"

# one-click: APK → copy into bundled resources → Tauri App → DMG
npm run build:all
```

Common npm scripts:

| Command | Purpose |
| --- | --- |
| `npm run build:apk` | build only the speaker APK |
| `npm run copy:apk` | copy the APK into the desktop app's bundled resources |
| `npm run tauri:build` | build the `.app` |
| `npm run build:dmg` | package the `.app` into a DMG |
| `npm run build:all` | full pipeline from APK to DMG |

Artifacts:

- `.app`: `pc/src-tauri/target/release/bundle/macos/Alien Remote Control.app` (the real bundle name still uses the unchanged `productName`)
- DMG: `pc/release/halo_aarch64.dmg`

### Windows installer

Bundles `adb.exe` and uses NSIS for packaging. Run this on a Windows machine or Windows CI runner:

```bash
cd pc
npm install
npm run tauri:build:win
```

`scripts/build-windows.ps1` copies the installer to `pc/release/halo_x64-setup.exe` after the build (running `npm run tauri:build:win` directly leaves the artifact in `pc/src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/`). On first run, Windows Firewall may prompt that `adb.exe` wants network access — please allow LAN access. The WS service also listens on port `18766`; allow it through the firewall as well.

Agent configuration differs from macOS in one respect: the built-in Native Agents (Qoder CN / WorkBuddy / Codex) ship with an empty app path on Windows. On each agent's tab, click **Choose App** to select the installed application's `.exe`, then click **Launch in debug mode**. The path is saved locally and read back on next launch. Launching, process detection, and restart on Windows use `tasklist` / `taskkill`.

## ⚙️ Configuration & Privacy

- The config directory is determined by the OS data directory: macOS `~/Library/Application Support/rokid-halo/`, Windows `%APPDATA%/rokid-halo/`, Linux `$XDG_DATA_HOME/rokid-halo/` (default `~/.local/share`);
- `config.json` stores device, WS, LLM, and account settings; API Keys are written with `0600` permissions and shown again when reopened;
- Agent configs and JS adapters live in `agents/` under the config directory;
- Use only on a trusted LAN — do not expose WS port `18766` or ADB port `5555` to the public internet.

## ❓ FAQ

**Q: The DMG says "damaged, can't be opened"?**  
A: The build script fully re-signs the `.app` ad-hoc, but Gatekeeper may still block it after download. Go to System Settings → Privacy & Security and click **Open Anyway**, or right-click it and choose **Open**.

**Q: Wireless ADB won't connect to the speaker?**  
A: Make sure the speaker is rooted, wireless ADB is enabled, and the IP is correct. This project connects and then immediately disconnects to avoid a stuck adb process on the speaker; each operation reconnects.

**Q: The speaker connects but doesn't reply?**  
A: Check the console message log: did it receive `chat`, did the backend return `delta` / `reply`, was there an `unauthorized` error? Common causes are that the device SN wasn't read when writing the WS config, or the default backend isn't the one you expect.

**Q: How do I restore the built-in Qoder / WorkBuddy / Codex?**  
A: Click **Restore built-in** in the **+ Add Agent** panel — it overwrites configs with the same names.

## 🤝 Contributing

Bug reports via Issues and code contributions via Pull Requests are welcome:

1. Fork the repository and create a branch;
2. Keep changes focused and add necessary docs or tests;
3. Submit a PR describing the motivation and how you verified it.

Before submitting, make sure you haven't written API Keys, account tokens, device SNs, or other sensitive information into code or docs.

## 📄 License

This project is open-sourced under the [Apache License 2.0](LICENSE). You may freely use, modify, and redistribute it (including commercially), provided you keep the copyright and license notices, include a copy of the license, mark modified files, and follow its patent grant and disclaimer terms. See [`LICENSE`](LICENSE) for the full text.

## 🙏 Acknowledgments

This project draws on existing desktop-agent integration approaches in the community. Thanks to everyone who has explored opening up the speaker ecosystem.
