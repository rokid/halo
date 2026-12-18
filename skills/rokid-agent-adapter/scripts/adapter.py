#!/usr/bin/env python3
"""Generate / probe / verify a Alien Remote Control native agent adapter.

Zero third-party dependencies: Python 3.8+ stdlib only (including a minimal
CDP WebSocket client). The JS template is shared with the Tauri host via
pc/agent-contract/adapter.template.js, so generated scripts never drift.
"""
import argparse
import base64
import json
import os
import re
import socket
import struct
import sys
import urllib.request
from pathlib import Path
from urllib.parse import urlparse

ROOT = Path(__file__).resolve().parents[3]
SKILL_ROOT = Path(__file__).resolve().parents[1]
# A downloaded skill bundle carries its own copy of the shared template, so it
# works outside the repo. In-repo the one canonical template is used instead.
LOCAL_TEMPLATE = SKILL_ROOT / 'agent-contract' / 'adapter.template.js'
TEMPLATE = LOCAL_TEMPLATE if LOCAL_TEMPLATE.exists() else ROOT / 'pc' / 'agent-contract' / 'adapter.template.js'
MAX_SCRIPT_BYTES = 64 * 1024
BANNED = ['import(', 'require(', 'fetch(', 'XMLHttpRequest', 'WebSocket(',
          'eval', 'Function(', 'process.', 'child_process', 'setTimeout(']
REQUIRED = ['globalThis.RokidAgents', 'schema', 'probe', 'waitReady', 'readReply']
UI_AGENTS = ('llm', 'qoder', 'workbuddy')
INPUT_MODES = ('dom', 'key_events', 'hybrid')


def data_dir():
    if sys.platform == 'darwin':
        return Path.home() / 'Library' / 'Application Support'
    if os.name == 'nt':
        return Path(os.environ.get('APPDATA', Path.home() / 'AppData' / 'Roaming'))
    return Path(os.environ.get('XDG_DATA_HOME', Path.home() / '.local' / 'share'))


def agents_dir(override=None):
    return Path(override) if override else data_dir() / 'rokid-halo' / 'agents'


def js_lit(value):
    return json.dumps(value, ensure_ascii=False)


def fnv_hash(text):
    h = 0xcbf29ce484222325
    for b in text.encode():
        h = ((h ^ b) * 0x100000001b3) & 0xffffffffffffffff
    return '%016x' % h


def validate_id(value):
    if not value or len(value) > 48 or not re.fullmatch(r'[A-Za-z0-9_-]+', value):
        raise ValueError('Agent ID 只允许字母、数字、-、_，且长度不超过 48')
    if value == 'llm':
        raise ValueError('llm 是语言模型后端，不能作为 Agent ID')


def validate_profile(p):
    validate_id(p.get('id', ''))
    if p.get('ui_agent') not in UI_AGENTS:
        raise ValueError('ui_agent 只能是 llm / qoder / workbuddy')
    if p.get('input_mode') not in INPUT_MODES:
        raise ValueError('input_mode 只能是 dom / key_events / hybrid')
    if p.get('input_mode') == 'hybrid':
        raise ValueError('hybrid 输入模式运行时尚未实现')
    if not (p.get('launch') or {}).get('cdp_port'):
        raise ValueError('CDP 端口不能为 0')
    s = p.get('selectors') or {}
    missing = []
    if not s.get('ready', '').strip():
        missing.append('Ready 选择器')
    if not s.get('reply', '').strip():
        missing.append('回复内容选择器')
    if p['input_mode'] == 'key_events':
        if not s.get('focus', '').strip():
            missing.append('Composer/Focus 选择器')
    else:
        if not s.get('composer', '').strip():
            missing.append('Composer 选择器')
        if not s.get('send_button', '').strip():
            missing.append('发送按钮选择器')
    if missing:
        raise ValueError('缺少必需选择器：' + '、'.join(missing))


def render(p):
    s = p.get('selectors') or {}
    scope = 'document'
    if s.get('agent', '').strip():
        scope = ("Array.from(document.querySelectorAll(%s))"
                 ".filter(e => !e.closest('[role=\"textbox\"]')).pop()" % js_lit(s['agent']))
    placeholder = ('new RegExp(%s)' % js_lit(s['placeholder_regex'])) \
        if s.get('placeholder_regex', '').strip() else 'null'
    completion = 'true' if s.get('completion_marker', '').strip() else 'false'
    pairs = [('__ID__', js_lit(p['id'])),
             ('__PLACEHOLDER__', placeholder),
             ('__READY__', js_lit(s.get('ready', ''))),
             ('__SCOPE__', scope),
             ('__COMPLETION__', completion),
             ('__COMPLETION_MARKER__', js_lit(s.get('completion_marker', ''))),
             ('__REPLY__', js_lit(s.get('reply', ''))),
             ('__FOCUS__', js_lit(s.get('focus', ''))),
             ('__COMPOSER__', js_lit(s.get('composer', ''))),
             ('__SEND_BUTTON__', js_lit(s.get('send_button', '')))]
    out = TEMPLATE.read_text()
    for key, value in pairs:
        out = out.replace(key, value)
    return out


def validate_script(script, p):
    if len(script.encode()) > MAX_SCRIPT_BYTES:
        raise ValueError('JS 适配脚本超过 64 KB')
    for token in BANNED:
        if token in script:
            raise ValueError('JS 适配脚本包含禁用调用: ' + token)
    for token in REQUIRED:
        if token not in script:
            raise ValueError('JS 适配脚本缺少 ' + token)
    required_fn = 'focus' if p['input_mode'] == 'key_events' else 'send'
    if required_fn not in script:
        raise ValueError('JS 适配脚本缺少 ' + required_fn)


def normalize(p):
    out = {
        'id': p.get('id', ''), 'display_name': p.get('display_name', ''),
        'enabled': p.get('enabled', True), 'ui_agent': p.get('ui_agent', 'llm'),
        'input_mode': p.get('input_mode', 'key_events'),
        'launch': {'app_path': '', 'cdp_port': 9224,
                   'args': ['--remote-debugging-port={port}'],
                   'target_url_contains': '', 'process_marker': '',
                   'managed_launch': True},
        'selectors': {}, 'poll': {'interval_ms': 500, 'stable_ticks': 4,
                                 'timeout_ms': 120000},
        'script': '', 'script_hash': ''
    }
    for section in ('launch', 'selectors', 'poll'):
        out[section].update(p.get(section) or {})
    keys = ('ready', 'composer', 'send_button', 'reply', 'focus', 'agent',
            'completion_marker', 'placeholder_regex')
    out['selectors'] = {k: out['selectors'].get(k, '') or '' for k in keys}
    return out


class Cdp:
    def __init__(self, ws_url, timeout=20):
        u = urlparse(ws_url)
        path = u.path or '/'
        if u.query:
            path += '?' + u.query
        self.sock = socket.create_connection((u.hostname, u.port or 80), timeout=timeout)
        self.sock.settimeout(timeout)
        key = base64.b64encode(os.urandom(16)).decode()
        req = ('GET %s HTTP/1.1\r\nHost: %s:%s\r\nUpgrade: websocket\r\n'
               'Connection: Upgrade\r\nSec-WebSocket-Key: %s\r\n'
               'Sec-WebSocket-Version: 13\r\n\r\n' % (path, u.hostname, u.port or 80, key))
        self.sock.sendall(req.encode())
        self.buf = b''
        while b'\r\n\r\n' not in self.buf:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise RuntimeError('CDP WebSocket 握手失败')
            self.buf += chunk
        head, self.buf = self.buf.split(b'\r\n\r\n', 1)
        if b'101' not in head.split(b'\r\n')[0]:
            raise RuntimeError('CDP WebSocket 握手被拒绝: ' + head.decode('utf-8', 'replace')[:200])
        self.id = 0

    def _read(self, n):
        while len(self.buf) < n:
            chunk = self.sock.recv(65536)
            if not chunk:
                raise RuntimeError('CDP WebSocket 已关闭')
            self.buf += chunk
        out, self.buf = self.buf[:n], self.buf[n:]
        return out

    def _frame(self, opcode, payload):
        mask = os.urandom(4)
        n = len(payload)
        head = bytes([0x80 | opcode])
        if n < 126:
            head += bytes([0x80 | n])
        elif n < 65536:
            head += bytes([0x80 | 126]) + struct.pack('>H', n)
        else:
            head += bytes([0x80 | 127]) + struct.pack('>Q', n)
        return head + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(payload))

    def _send_frame(self, opcode, payload):
        self.sock.sendall(self._frame(opcode, payload))

    def recv(self):
        parts = b''
        while True:
            b1, b2 = self._read(2)
            fin, opcode = b1 & 0x80, b1 & 0x0f
            n = b2 & 0x7f
            if n == 126:
                n = struct.unpack('>H', self._read(2))[0]
            elif n == 127:
                n = struct.unpack('>Q', self._read(8))[0]
            mask = self._read(4) if b2 & 0x80 else None
            data = self._read(n)
            if mask:
                data = bytes(b ^ mask[i % 4] for i, b in enumerate(data))
            if opcode == 8:
                raise RuntimeError('CDP WebSocket 已关闭')
            if opcode == 9:
                self._send_frame(10, data)
                continue
            if opcode == 10:
                continue
            parts += data
            if fin:
                return parts.decode('utf-8', 'replace')

    def call(self, method, params):
        self.id += 1
        mid = self.id
        self._send_frame(1, json.dumps({'id': mid, 'method': method,
                                        'params': params}, ensure_ascii=False).encode())
        while True:
            msg = json.loads(self.recv())
            if msg.get('id') != mid:
                continue
            if 'error' in msg:
                raise RuntimeError(json.dumps(msg['error'], ensure_ascii=False))
            return msg.get('result', {})

    def evaluate(self, expression):
        r = self.call('Runtime.evaluate', {'expression': expression,
                                           'returnByValue': True, 'awaitPromise': False})
        detail = r.get('exceptionDetails')
        if detail:
            text = detail.get('text', 'JavaScript 执行失败')
            exc = detail.get('exception') or {}
            desc = exc.get('description') or exc.get('value') or ''
            raise RuntimeError('%s: %s' % (text, desc) if desc else text)
        return r.get('result', {}).get('value')


def page_target(port, url_contains=''):
    url = 'http://127.0.0.1:%s/json' % port
    with urllib.request.urlopen(url, timeout=5) as resp:
        targets = json.load(resp)
    pages = [t for t in targets if t.get('type') == 'page']
    if url_contains:
        pages = [t for t in pages if url_contains in (t.get('url') or '')]
    if not pages:
        raise RuntimeError('未找到匹配的 CDP page target（端口 %s，特征 %s）'
                           % (port, url_contains or '任意'))
    return pages[0]


def connect(port, url_contains=''):
    target = page_target(port, url_contains)
    if not target.get('webSocketDebuggerUrl'):
        raise RuntimeError('CDP target 缺少 webSocketDebuggerUrl')
    return Cdp(target['webSocketDebuggerUrl']), target


REPLY_REGRESSION_EXPR = r"""(() => {
  const cases = [
    ['direct', '<div data-markdown-content="true">短回复</div>', '短回复'],
    ['wrapped', '<div class="cr-text-block"><div data-markdown-content="true">长回复</div></div>', '长回复'],
    ['mixed', '<section class="cr-process-row"><div data-markdown-content="true">过程输出</div></section><div data-markdown-content="true">第一段</div><div class="cr-text-block"><div data-markdown-content="true">第二段</div></div>', '第一段\\n\\n第二段']
  ];
  return cases.map(([name, html, expected]) => {
    const root = document.createElement('div');
    root.innerHTML = html;
    const nodes = Array.from(root.querySelectorAll(
      ':scope > [data-markdown-content="true"], :scope > .cr-text-block > [data-markdown-content="true"]'
    ));
    const actual = nodes.map(e => (e.innerText || e.textContent || '').trim()).filter(Boolean).join('\\n\\n');
    return {name, pass: actual === expected};
  });
})()"""


PROBE_EXPR = r"""(() => {
  const pick = e => e.getAttribute('aria-label') || e.getAttribute('role') || String(e.className || '').split(' ')[0];
  const editables = Array.from(document.querySelectorAll('[contenteditable="true"]'))
    .map(e => ({tag: e.tagName, label: e.getAttribute('aria-label'), role: e.getAttribute('role'), cls: String(e.className).slice(0, 100)}));
  const buttons = Array.from(document.querySelectorAll('button[aria-label]'))
    .map(b => b.getAttribute('aria-label'))
    .filter(a => /发送|提交|send|submit|stop/i.test(a));
  const replyNodes = Array.from(document.querySelectorAll('[class*="markdown"],[class*="MarkdownRoot"],[data-markdown-text-style],[class*="response"],[class*="message-content"],article'))
    .map(e => ({tag: e.tagName, cls: String(e.className).slice(0, 120),
                style: e.getAttribute('data-markdown-text-style') || '',
                text: (e.innerText || '').trim().slice(0, 100)}))
    .slice(-20);
  return {url: location.href, editables, buttons, replyNodes,
          bodyTail: document.body.innerText.slice(-500)};
})()"""


def probe_result(port, url_contains):
    cdp, target = connect(port, url_contains)
    return target, cdp.evaluate(PROBE_EXPR)


def suggestions(info):
    buttons = info.get('buttons') or []
    ready = '[role="textbox"][contenteditable="true"], [contenteditable="true"]'
    reply = '[class*="markdown"], [class*="message-content"], article'
    nodes = info.get('replyNodes') or []
    # ChatGPT / Codex desktop: both user and assistant bubbles are MarkdownRoot,
    # but only assistant bubbles carry data-markdown-text-style="assistant-message".
    # The generic [class*="markdown"] selector matches user bubbles only, so
    # readReply() would never see a new reply and chat would time out.
    if any(n.get('style') == 'assistant-message' for n in nodes):
        reply = '[data-markdown-text-style="assistant-message"]'
    elif any('markdown-presentation' in n.get('cls', '') for n in nodes):
        reply = 'article[class*="response"] .markdown-presentation'
    elif any('response' in n.get('cls', '') for n in nodes):
        reply = 'article[class*="response"] [class*="markdown"]'
    send = next((x for x in ('发送消息', '发送', '提交', 'send') if x in buttons), '')
    if not send:
        send = next((b for b in buttons
                     if re.search(r'(?<!重新)发送|submit', b) and '编辑' not in b), '')
    return {
        'ready': ready, 'composer': ready, 'focus': ready,
        'reply': reply, 'send_button': ('button[aria-label="%s"]' % send) if send else '',
        'input_mode': 'dom' if send else 'key_events'
    }


def cmd_probe(args):
    target, info = probe_result(args.port, args.url_contains)
    out = {
        'target_url': target.get('url'),
        'observed': info,
        'suggested': suggestions(info),
        'note': '回复选择器需在会话页（已有回复）观察；首页通常没有回复节点。'
    }
    print(json.dumps(out, ensure_ascii=False, indent=2))


def cmd_generate(args):
    raw = json.loads(Path(args.descriptor).read_text())
    p = normalize(raw)
    validate_profile(p)
    script = render(p)
    validate_script(script, p)
    p['script'] = 'agents/%s.js' % p['id']
    p['script_hash'] = fnv_hash(script)
    if args.dry_run:
        print(script)
        return
    d = agents_dir(args.config_dir)
    d.mkdir(parents=True, exist_ok=True)
    (d / ('%s.js' % p['id'])).write_text(script)
    (d / ('%s.json' % p['id'])).write_text(json.dumps(p, ensure_ascii=False, indent=2))
    print(json.dumps({'written': [str(d / ('%s.js' % p['id'])), str(d / ('%s.json' % p['id']))],
                      'script_hash': p['script_hash'], 'bytes': len(script.encode())},
                     ensure_ascii=False, indent=2))


def existing_id_for_port(d, port):
    """The console may have created the Agent already; reuse its id so a short
    prompt ("给端口 XXXX 生成适配器") updates it instead of creating agent-XXXX.
    """
    for path in sorted(d.glob('*.json')):
        try:
            p = json.loads(path.read_text())
        except (OSError, json.JSONDecodeError):
            continue
        if (p.get('launch') or {}).get('cdp_port') == port and p.get('id'):
            return p['id']
    return ''


def default_id(args, existing=''):
    if args.id:
        return args.id
    if existing:
        return existing
    app = (args.app_path or '').strip().rstrip('/')
    name = Path(app).name if app else ''
    name = re.sub(r'\.app$', '', name, flags=re.I)
    slug = re.sub(r'[^A-Za-z0-9_-]+', '-', name).strip('-').lower()
    return slug[:40] or ('agent-%d' % args.port)


def guess_ui_agent(name):
    low = (name or '').lower()
    if 'qoder' in low:
        return 'qoder'
    if 'workbuddy' in low or 'codebuddy' in low:
        return 'workbuddy'
    return 'llm'


def cmd_quick(args):
    """One read-only CDP probe, then write <id>.js + <id>.json.

    This is what the short console prompt ("用 rokid-agent-adapter skill 给端口
    XXXX 生成适配器") boils down to: no descriptor to hand-write, no selectors
    to expose in the UI, no message sent to the target app.
    """
    d = agents_dir(args.config_dir)
    target, info = probe_result(args.port, args.url_contains)
    suggested = suggestions(info)
    app_path = (args.app_path or '').strip()
    existing = existing_id_for_port(d, args.port)
    resolved_id = default_id(args, existing)
    name = (args.name or '').strip() or (Path(app_path).stem if app_path else resolved_id)
    descriptor = {
        'id': resolved_id,
        'display_name': name,
        'enabled': True,
        'ui_agent': args.ui_agent or guess_ui_agent(name),
        'input_mode': args.input_mode or suggested['input_mode'],
        'launch': {
            'app_path': app_path,
            'cdp_port': args.port,
            'target_url_contains': args.url_contains,
            'process_marker': args.process_marker,
            'managed_launch': True
        },
        'selectors': {
            'ready': suggested['ready'],
            'composer': suggested['composer'],
            'focus': suggested['focus'],
            'reply': suggested['reply'],
            'send_button': suggested['send_button'],
            'agent': args.agent,
            'completion_marker': args.completion_marker,
            'placeholder_regex': args.placeholder_regex
        }
    }
    p = normalize(descriptor)
    # The console owns the basic fields; the skill only refreshes selectors,
    # the JS adapter and its hash. Never wipe an app path the user already set.
    prev_path = d / ('%s.json' % p['id'])
    if prev_path.exists():
        prev = normalize(json.loads(prev_path.read_text()))
        p['display_name'] = prev['display_name'] or p['display_name']
        p['enabled'] = prev['enabled']
        p['ui_agent'] = prev['ui_agent']
        p['input_mode'] = prev['input_mode']
        p['poll'] = prev['poll']
        for key in ('app_path', 'args', 'target_url_contains', 'process_marker'):
            if prev['launch'].get(key):
                p['launch'][key] = prev['launch'][key]
    validate_profile(p)
    script = render(p)
    validate_script(script, p)
    p['script'] = 'agents/%s.js' % p['id']
    p['script_hash'] = fnv_hash(script)
    d.mkdir(parents=True, exist_ok=True)
    (d / ('%s.js' % p['id'])).write_text(script)
    (d / ('%s.json' % p['id'])).write_text(json.dumps(p, ensure_ascii=False, indent=2))
    out = {
        'id': p['id'],
        'target_url': target.get('url'),
        'written': [str(d / ('%s.js' % p['id'])), str(d / ('%s.json' % p['id']))],
        'script_hash': p['script_hash'],
        'selectors': p['selectors'],
        'input_mode': p['input_mode'],
        'app_path': p['launch']['app_path'],
        'next': '回到 Alien Remote Control 控制台刷新 Agent 列表；若 app_path 为空请补填应用路径。'
    }
    print(json.dumps(out, ensure_ascii=False, indent=2))


def cmd_verify(args):
    d = agents_dir(args.config_dir)
    p = json.loads((d / ('%s.json' % args.id)).read_text())
    script = (d / ('%s.js' % args.id)).read_text()
    validate_profile(p)
    validate_script(script, p)
    port = args.port or p['launch']['cdp_port']
    cdp, target = connect(port, p['launch'].get('target_url_contains', ''))
    injected = cdp.evaluate(script)
    if not isinstance(injected, dict) or injected.get('id') != args.id:
        raise RuntimeError('JS 适配脚本注入后身份不一致')
    expr = lambda method: 'globalThis.RokidAgents[%s].%s()' % (js_lit(args.id), method)
    out = {'target_url': target.get('url'), 'injected': injected,
           'probe': cdp.evaluate(expr('probe')),
           'waitReady': cdp.evaluate(expr('waitReady')),
           'focus': cdp.evaluate(expr('focus')),
           'readReply': cdp.evaluate(expr('readReply'))}
    if args.capability_check:
        out['replyStructureRegression'] = cdp.evaluate(REPLY_REGRESSION_EXPR)
    if args.send_probe:
        cdp.evaluate(expr('focus'))
        for ch in args.text:
            vk = ord(ch.upper()) if ch.isascii() and ch.isalnum() else (32 if ch == ' ' else 0)
            code = ('Key%s' % ch.upper()) if ch.isascii() and ch.isalnum() else ('Space' if ch == ' ' else 'Unidentified')
            base = {'key': ch, 'code': code, 'windowsVirtualKeyCode': vk, 'nativeVirtualKeyCode': vk}
            cdp.call('Input.dispatchKeyEvent', dict(base, type='keyDown', text=ch, unmodifiedText=ch))
            cdp.call('Input.dispatchKeyEvent', dict(base, type='keyUp'))
        for t in ('keyDown', 'keyUp'):
            cdp.call('Input.dispatchKeyEvent', {'type': t, 'key': 'Enter', 'code': 'Enter',
                                                'windowsVirtualKeyCode': 13,
                                                'nativeVirtualKeyCode': 13,
                                                'text': '\r'} if t == 'keyDown' else
                     {'type': t, 'key': 'Enter', 'code': 'Enter',
                      'windowsVirtualKeyCode': 13, 'nativeVirtualKeyCode': 13})
        out['sent_probe_text'] = args.text
    print(json.dumps(out, ensure_ascii=False, indent=2))
    if not (out['probe'] or {}).get('available'):
        raise RuntimeError('probe 不可用: %s' % (out['probe'] or {}).get('reason', 'unknown'))
    if args.strict_reply and not str(out.get('readReply') or '').strip():
        raise RuntimeError('只读验证未读到回复；请打开已有回复的会话页，或提供 --send-probe 验证新回复')
    if args.capability_check and not all(
            case.get('pass') for case in out.get('replyStructureRegression') or []):
        raise RuntimeError('回复结构回归失败：适配器未覆盖短回复、包装回复或过程输出排除')


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--config-dir', help='覆盖 agents/ 目录（默认按平台解析）')
    sub = ap.add_subparsers(dest='command', required=True)
    pr = sub.add_parser('probe', help='CDP 探测目标应用 DOM 并给出选择器建议')
    pr.add_argument('--port', type=int, required=True)
    pr.add_argument('--url-contains', default='')
    pr.set_defaults(func=cmd_probe)
    ge = sub.add_parser('generate', help='由 descriptor 生成 <id>.json 与 <id>.js')
    ge.add_argument('--descriptor', required=True)
    ge.add_argument('--dry-run', action='store_true', help='只打印生成的 JS')
    ge.set_defaults(func=cmd_generate)
    qk = sub.add_parser('quick', help='只读探测 CDP 并直接生成 <id>.js 与 <id>.json（短提示词用这条命令）')
    qk.add_argument('--port', type=int, required=True, help='目标应用的 CDP 调试端口')
    qk.add_argument('--url-contains', default='')
    qk.add_argument('--id', help='默认由应用名/端口推导')
    qk.add_argument('--name', help='显示名称，默认取应用名')
    qk.add_argument('--app-path', default='', help='macOS .app 路径，可留空后在控制台补填')
    qk.add_argument('--ui-agent', choices=UI_AGENTS, help='Android 显示类别，默认按应用名推断')
    qk.add_argument('--input-mode', choices=('dom', 'key_events'), help='默认按探测到的发送按钮决定')
    qk.add_argument('--process-marker', default='')
    qk.add_argument('--agent', default='', help='会话容器选择器')
    qk.add_argument('--completion-marker', default='')
    qk.add_argument('--placeholder-regex', default='')
    qk.set_defaults(func=cmd_quick)
    ve = sub.add_parser('verify', help='注入适配器并运行 probe/waitReady/focus/readReply')
    ve.add_argument('--id', required=True)
    ve.add_argument('--port', type=int)
    ve.add_argument('--strict-reply', action='store_true', help='readReply 为空时以非零码失败')
    ve.add_argument('--capability-check', action='store_true', help='检查短回复/包装回复/排除过程输出')
    ve.add_argument('--send-probe', action='store_true', help='显式发送一条真实测试消息')
    ve.add_argument('--text', default='请只回复：连接正常')
    ve.set_defaults(func=cmd_verify)
    args = ap.parse_args()
    try:
        args.func(args)
    except (ValueError, RuntimeError, OSError, json.JSONDecodeError) as e:
        print('ERROR: %s' % e, file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
