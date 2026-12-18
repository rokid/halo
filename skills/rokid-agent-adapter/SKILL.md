---
name: rokid-agent-adapter
description: 为 Alien Remote Control 生成并验证动态 Native Agent 的 JS 适配器与配置。Use when 用户说 用 rokid-agent-adapter 给端口 XXXX 生成适配器、给某桌面应用接入 Alien Remote Control、生成 native agent 适配器/JS、探测 CDP 选择器、修复或验证 agents/<id>.json 与 .js；通过 CDP 读取目标应用 DOM，产出可直接被控制台加载的配置。
metadata:
  category: integration
  requires:
    bins:
      - python3
---

# Alien Remote Control Native Agent Adapter

让 native agent（WorkBuddy、Qoder CN、Cursor 等）自己生成 Alien Remote Control 需要的适配器，**不需要编译 App、不需要 Tauri IPC**。

## 适用场景与前提

- 目标桌面应用已用 `--remote-debugging-port=<port>` 启动，且 `http://127.0.0.1:<port>/json/version` 可访问。
- 本机有 Python 3.8+；`scripts/adapter.py` 只用标准库（自带最小 CDP WebSocket 客户端），不装依赖。
- 生成 JS 的模板与 Tauri 宿主共用 [`pc/agent-contract/adapter.template.js`](../../pc/agent-contract/adapter.template.js)，`adapter.py` 与 `pc/src-tauri/src/agent.rs` 的 `include_str!` 读同一文件，不会分叉。
- 配置目录按平台解析：macOS `~/Library/Application Support/rokid-halo/agents`、Linux `$XDG_DATA_HOME/rokid-halo/agents`（默认 `~/.local/share`）、Windows `%APPDATA%/rokid-halo/agents`。可用全局参数 `--config-dir` 覆盖（必须放在子命令之前）。

脚本路径：`skills/rokid-agent-adapter/scripts/adapter.py`，下文记作 `ADAPTER`。从控制台「下载 Skill」得到的目录自带 `agent-contract/adapter.template.js`，可以整包放进 native agent 的 skills 目录使用，不依赖本仓库；仓库内则继续读 `pc/agent-contract/adapter.template.js` 这一份共享模板。

## 一句话生成 JS（推荐）

PC 控制台会给出一句提示词，形如：

```text
用 rokid-agent-adapter skill，给调试端口 9224 的应用生成 Alien Remote Control 适配器 JS。
```

看到这句提示词时，只需执行一条命令（把端口换成提示词里的端口，应用路径已知时带上 `--app-path`）：

```bash
python3 $ADAPTER quick --port 9224
```

`quick` 会只读探测 CDP 页面 DOM、推断选择器与输入方式，然后直接写出 `<配置目录>/<id>.js` 与 `<id>.json`，并打印 id、选择器和写入路径。不发消息、不写 descriptor、不需要用户填高级设置：选择器这些高级字段全部由 skill 生成并固化在 JS 里，控制台不再展示它们。

id 的确定顺序：`--id` → 按端口在 `<配置目录>/*.json` 里找 `launch.cdp_port` 相同的已有 Agent（控制台新增过的那个）→ 由 `--app-path` 应用名推导 → `agent-<port>`。因此只带端口也能精确更新控制台里刚新增的 Agent，`quick` 只刷新 selectors 与 JS，保留控制台维护的应用路径、显示名称、Android 显示类别、输入方式与轮询参数。回到控制台点「刷新列表」即可看到 JS 路径；若 `app_path` 为空，补填应用路径再保存即可。

可选参数：`--app-path "/Applications/Qoder CN.app"`、`--id qoder`（跳过按端口匹配）、`--name "Qoder CN"`、`--url-contains qoder-cn-app://`、`--config-dir /tmp/agents`（必须放在子命令前面）。

需要人工核对选择器、自定义回复读取规则或做分级验证时，再走下面的完整流程。

## 执行流程

1. **探测 DOM**（只读，不会发消息）：

```bash
python3 $ADAPTER probe --port 9224 --url-contains qoder-cn-app://
```

返回 `target_url`、`observed`（可编辑元素、带 aria-label 的按钮、回复候选节点、页面文本尾部）和 `suggested`（`ready` / `composer` / `focus` / `reply` / `send_button` / `input_mode`）。没有发送按钮时建议 `key_events`（Rust 用 CDP 键盘事件输入并回车），有发送按钮时可 `dom`。

2. **写 descriptor JSON**：把 `suggested` 填进下面结构，保存为 `<id>.descriptor.json`（工作目录任意）：

```json
{
  "id": "qoder",
  "display_name": "Qoder CN 桌面应用",
  "enabled": true,
  "ui_agent": "qoder",
  "input_mode": "key_events",
  "launch": {
    "app_path": "/Applications/Qoder CN.app",
    "cdp_port": 9224,
    "args": ["--remote-debugging-port={port}"],
    "target_url_contains": "qoder-cn-app://",
    "process_marker": "Qoder CN.app/Contents/MacOS/Qoder CN",
    "managed_launch": true
  },
  "selectors": {
    "ready": "[role=\"textbox\"][contenteditable=\"true\"]",
    "composer": "[role=\"textbox\"][contenteditable=\"true\"]",
    "focus": "[role=\"textbox\"][contenteditable=\"true\"]",
    "send_button": "button[aria-label=\"发送消息\"]",
    "reply": "article[class*=\"response\"] .markdown-presentation"
  }
}
```

缺省字段由脚本补默认值（`poll` 500/4/120000、`args`、`managed_launch` 等）。

3. **生成并校验**（先 dry-run 看脚本，再落盘）：

```bash
python3 $ADAPTER generate --descriptor qoder.descriptor.json --dry-run
python3 $ADAPTER generate --descriptor qoder.descriptor.json
```

会写入 `<配置目录>/<id>.js` 与 `<id>.json`，并计算 FNV-1a `script_hash`（App 加载时会重算，仅作本地指纹）。也可用 `python3 $ADAPTER --config-dir /tmp/agents generate ...` 做隔离测试。

4. **分级验证**（只读；显式加 `--send-probe` 才会真的发消息）：

```bash
python3 $ADAPTER verify --id qoder --strict-reply --capability-check
```

验证分三级，必须报告实际达到的级别：

- **L1 连接通过**：CDP 可连接、页面身份正确、`probe.available=true`；此时不能宣称适配器已验证。
- **L2 回复读取通过**：在已有回复的会话页执行 `--strict-reply`，`readReply()` 能返回完整正文，且不包含思考、工具调用或上一条回复。
- **L3 收发通过**：经用户明确同意后执行 `--send-probe`，发送真实消息并读取对应的新回复。

`--capability-check` 在目标页面内检查回复结构覆盖：直接 Markdown、包装 Markdown、多段回答、排除过程/思考区域。目标应用版本变化后必须重跑。`probe.available=false`、`readReply()` 为空或结构回归失败都以非零码退出。不要默认发送探测消息——它会在目标应用创建真实任务、可能消耗额度。

5. 回到 Alien Remote Control 控制台：「已配置 Agent」下拉会出现该 Agent（必要时刷新/重开页面），选中它可修改基础字段，也可在「直接对话」里选它或在「处理后端」设为默认后端。

**只粘贴 SKILL.md 的用法**：当目标 native agent 无法访问本仓库脚本时，要求它严格按本文件的契约和验证规则自行操作 CDP，并输出一份完整 JS。它必须声明已达到 L1/L2/L3 中哪一级；未达到 L2 时不得声称“已验证可用”，也不得把示例选择器套用到新应用。输出必须包含 `probe/waitReady/readReply/focus/send/interrupt` 全部方法，不得输出伪代码。

**JS 的落点**：优先由本 skill 通过 `quick` / `generate` 直接写入 `<配置目录>/agents/<id>.js` 与 `<id>.json`。若当前 native agent 无法访问该目录、只能把 JS 打印出来，就把 JS 全文交给用户，由用户贴进 Alien Remote Control 控制台「Native Agent 配置 → 粘贴 JS」文本框并点「保存 JS」；控制台不再有「高级设置」，不要在控制台编辑选择器。需要手改 DOM 规则时改 `selectors` 后重新 `generate`，或在 `verify` 里验证。

## 契约与硬约束（脚本已强制校验）

- JS 是 IIFE，执行后挂到 `globalThis.RokidAgents[id]`，返回 `{schema:1,id,available}`；实现同步方法 `probe()` / `waitReady()` / `readReply()` / `focus()` / `send(text)` / `interrupt()`，返回可 JSON 序列化值。
- 静态 denylist：`import(`、`require(`、`fetch(`、`XMLHttpRequest`、`WebSocket(`、`eval`、`Function(`、`process.`、`child_process`、`setTimeout(`；脚本不超过 64KB；必须含 `globalThis.RokidAgents`、`schema`、`probe`、`waitReady`、`readReply`；`dom` 需 `send`，`key_events` 需 `focus`。
- 回复读取必须覆盖同一会话中的多种 DOM 形态（例如 WorkBuddy 既有直接 Markdown，也有 `.cr-text-block` 包装 Markdown），并排除思考、工具调用、过程输出与输入框；只返回最后一条完整助手正文。缺失会报「缺少必需选择器：…」。
- 生成脚本时必填选择器：`ready`、`reply`；`key_events` 需 `focus`，`dom` 需 `composer` + `send_button`。这些高级字段由 skill 探测并写进 descriptor 与生成的 JS，控制台不展示也不要求用户填写。
- `id` 只允许字母、数字、`-`、`_`，最长 48，且不能是 `llm`；`ui_agent` 只能 `llm` / `qoder` / `workbuddy`（Android 显示类别，线协议限制）；`input_mode` 只能 `dom` / `key_events`（`hybrid` 配置允许但运行时未实现，脚本会拒绝）；`cdp_port` 不能为 0。
- `script` 必须是 `agents/<id>.js` 且位于配置目录内；Rust 侧 `resolve_script_path` 会拒绝越界路径。
- 用户消息由 Rust 以 JSON literal 传入 `send(text)`，不拼进 JS 源码；Rust 负责 sleep/重试/超时/delta，JS 不得自行做异步或定时器。

## 排查

| 现象 | 处理 |
| --- | --- |
| `未找到匹配的 CDP page target` | 端口没起来或 `--url-contains` 太严格；`curl http://127.0.0.1:<port>/json` 看实际 url |
| `probe.available=false` | `ready` 选择器与当前页面不符；重跑 `probe`，注意首页与会话页 DOM 不同 |
| `缺少必需选择器：…` | descriptor 缺必需选择器；用 `probe` 重看 DOM 或用 `quick` 自动推断 |
| `JS 适配脚本包含禁用调用` | 手工改过的脚本用了 denylist 能力；用 `generate` 重新生成 |
| `Uncaught: SyntaxError: …` | 注入的脚本在目标页面抛异常；CDP 现在带 `exception.description`，据此修选择器 |
| `未在超时时间内返回新回复` | `reply` / `agent` 容器 / `completion_marker` / `placeholder_regex` 不匹配；在有回复的会话页重跑 `probe` |
| `readReply()` 一直是上一条用户消息，应用里明明有回复 | ChatGPT / Codex 桌面版的用户与助手气泡都是 `MarkdownRoot`，通用 `[class*="markdown"]` 只命中用户气泡；`probe` 会识别 `data-markdown-text-style="assistant-message"` 并给出正确的 `suggested.reply`，用 `quick` 重新生成即可 |

完整背景见 [`docs/NATIVE_AGENTS.md`](../../docs/NATIVE_AGENTS.md)。
