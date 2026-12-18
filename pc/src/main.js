import './styles.css';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';
import QRCode from 'qrcode';
import speaker from './assets/speaker.png';
import haloLogo from './assets/image.png';

const ICONS = {
  user: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><circle cx="12" cy="7.5" r="3.4"/><path d="M4.7 20c.8-3.7 3.2-5.4 7.3-5.4s6.5 1.7 7.3 5.4" stroke-linecap="round"/></svg>',
  apps: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6"><rect x="4" y="4" width="6" height="6" rx="1"/><rect x="14" y="4" width="6" height="6" rx="1"/><rect x="4" y="14" width="6" height="6" rx="1"/><rect x="14" y="14" width="6" height="6" rx="1"/></svg>',
  sliders: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><path d="M4 6h16M4 12h16M4 18h16"/><circle cx="9" cy="6" r="2" fill="currentColor" stroke="none"/><circle cx="15" cy="12" r="2" fill="currentColor" stroke="none"/><circle cx="11" cy="18" r="2" fill="currentColor" stroke="none"/></svg>',
  chat: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><path d="M19.3 15.5c1.1-1.1 1.7-2.6 1.7-4.2 0-3.8-4-6.8-9-6.8s-9 3-9 6.8 4 6.8 9 6.8c.9 0 1.8-.1 2.6-.3l3.8 2.1-.4-3.6c.5-.3.9-.5 1.3-.8Z"/><circle cx="8" cy="11.4" r=".8" fill="currentColor" stroke="none"/><circle cx="12" cy="11.4" r=".8" fill="currentColor" stroke="none"/><circle cx="16" cy="11.4" r=".8" fill="currentColor" stroke="none"/></svg>',
  download: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3v11m-4-4 4 4 4-4M4 16v4h16v-4"/></svg>',
  stop: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><rect x="5.5" y="5.5" width="13" height="13" rx="1.8"/></svg>',
  link: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="m9.2 14.8 5.6-5.6M7.1 17a3.2 3.2 0 0 1 0-4.5l2.1-2.1a3.2 3.2 0 0 1 4.5 0M16.9 7a3.2 3.2 0 0 1 0 4.5l-2.1 2.1a3.2 3.2 0 0 1-4.5 0"/></svg>',
  network: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><circle cx="12" cy="12" r="2"/><circle cx="12" cy="12" r="6"/><path d="M12 3v2M12 19v2M3 12h2M19 12h2"/></svg>',
  play: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><path d="m9 6 9 6-9 6V6Z"/></svg>',
  terminal: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="3"/><path d="m7 9 3 3-3 3m5 0h5"/></svg>',
  chevron: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m9 5 7 7-7 7"/></svg>',
  close: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="m6 6 12 12M18 6 6 18"/></svg>'
};
const CHECK = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m5 12 4 4L19 6"/></svg>';
const HALO_LOGO = `<img class="halo-logo" src="${haloLogo}" alt="Halo">`;

const root = document.querySelector('#app');
const modal = document.querySelector('dialog');
const $ = id => document.getElementById(id);
// Tauri WebView user agents carry the host OS; used only to pick the right
// app path convention (.app bundle on macOS vs .exe on Windows).
const IS_WINDOWS = /Windows/i.test(navigator.userAgent);
const esc = value => String(value ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
const button = (label, attributes = '', classes = 'btn') => `<button class="${classes}" type="button" ${attributes}>${label}</button>`;
const timeOf = ts => new Date(ts).toLocaleTimeString('zh-CN', { hour12: false });
const TAGS = { in: '收到', out: '回复', err: '错误', sys: '系统' };

const PROVIDERS = { llm: 'LLM 语言模型', workbuddy: 'WorkBuddy 桌面应用', qoder: 'Qoder CN 桌面应用' };
const AGENT_ORDER = { workbuddy: 0, qoder: 1, codex: 2 };
// list_agents returns ids in alphabetical order; keep the built-in three in
// the order shown in the design and put custom agents after them.
function sortedAgents() {
  return agents.slice().sort((a, b) => (AGENT_ORDER[a.id] ?? 99) - (AGENT_ORDER[b.id] ?? 99));
}
// All configured agents become tabs; the last one is the management entry.
function configTabs() {
  return [
    ['llm', 'LLM 语言模型'],
    ...sortedAgents().map(a => [a.id, a.display_name || a.id]),
    ['more', '＋ 新增 Agent']
  ];
}
const LLM_FIELDS = [
  ['baseUrl', 'BaseUrl', 'url', 'https://api.example.com/v1'],
  ['apiKey', 'API Key', 'password', '输入 API Key'],
  ['model', '模型名', 'text', 'gpt-4.1-mini'],
  ['temperature', '温度', 'number', '0.7', 'min="0" max="2" step="any"'],
  ['tokens', '最多 Tokens', 'number', '4096', 'min="1" step="1"'],
  ['prompt', 'System Prompt', 'textarea', '输入智能体指令'],
  ['tools', '工具定义 / 端侧命令（OpenAI tools JSON 数组）', 'textarea', '留空即不启用工具'],
  ['rounds', '最大工具轮数', 'number', '4', 'min="1" max="8" step="1"'],
  ['commandTimeout', '命令超时(ms)', 'number', '8000', 'min="500" step="1"'],
  ['vision', '视觉输入（base64）', 'select']
];
const SELECT_OPTIONS = { vision: [['true', '启用'], ['false', '停用']] };

let config = null;
let agents = [];
let wsState = { running: false, desired: false, clients: [] };
let logs = [];
let chatSending = false;
let chatImageData = null;
let adbBusy = false;
let agentPrompt = '';
let appsList = [];
let epoch = 0;
const state = {
  phone: '', codeRequest: null, timer: null,
  page: 'home', provider: 'llm',
  deviceId: '', devices: [], drafts: {},
  flows: {}, chats: {},
  qr: ''
};

/* ---------- shared helpers ---------- */

function toast(message, error = false) {
  const el = $('toast');
  el.textContent = message;
  el.className = `toast show${error ? ' error' : ''}`;
  clearTimeout(toast._timer);
  toast._timer = setTimeout(() => { el.className = 'toast'; }, 2800);
}

async function call(name, args = {}) {
  readForms();
  try {
    return await invoke(name, args);
  } catch (e) {
    toast(String(e), true);
    throw e;
  }
}

function tell(id, text, error = false) {
  const el = $(id);
  if (!el) return;
  el.textContent = text;
  el.classList.toggle('error', error);
}

function setStatus(id, text, kind = '') {
  const el = $(id);
  if (!el) return;
  el.textContent = text;
  el.className = `status-line ${kind}`.trim();
}

function addLog(type, text) {
  logs.push({ type, text, at: Date.now() });
  if (logs.length > 400) logs.shift();
  refreshLog();
}

function refreshLog() {
  const el = $('log-line');
  if (el) {
    const latest = logs[logs.length - 1];
    el.textContent = latest ? `${timeOf(latest.at)}  ${latest.text}` : '等待开始';
  }
  if (modal.open && $('all-logs')) $('all-logs').innerHTML = logItems();
  if (modal.open && $('ws-clients')) $('ws-clients').innerHTML = clientRows();
}

function logItems() {
  return logs.slice().reverse().map(e => `<div class="log-item"><time>${timeOf(e.at)}</time><span><span class="tag ${e.type}">${TAGS[e.type] || e.type}</span> ${esc(e.text)}</span></div>`).join('')
    || '<div class="empty">暂无日志</div>';
}

function clientRows() {
  const clients = wsState.clients || [];
  if (!clients.length) return '<tr><td colspan="5" class="empty">暂无连接</td></tr>';
  return clients.map(c => `<tr>
    <td>${esc(c.id)}</td><td>${esc(c.ip)}</td><td>${esc(c.account || '-')}</td>
    <td><span class="dot ${c.authed ? 'on' : 'off'}"></span>${c.authed ? '已认证' : '待认证'}</td>
    <td>${c.lastActivity ? timeOf(c.lastActivity) : '-'}</td>
  </tr>`).join('');
}

function openModal(title, body, wide = false) {
  if (modal.open) modal.close();
  modal.className = wide ? 'modal wide' : 'modal';
  modal.innerHTML = `<div class="modal-head"><h3 id="modal-title">${esc(title)}</h3>${button(ICONS.close, 'aria-label="关闭弹窗" data-dismiss', 'icon-btn')}</div>${body}`;
  modal.querySelectorAll('[data-dismiss]').forEach(el => el.onclick = () => modal.close());
  modal.showModal();
}

function deviceName(id = state.deviceId) {
  return id ? `Alien ${id}` : '未选择设备';
}

function currentDevice() {
  return state.devices.find(d => d.id === state.deviceId) || null;
}

function currentFlow() {
  const key = state.deviceId || '_';
  if (!state.flows[key]) state.flows[key] = { running: false, step: 0, failed: -1, detail: '', activeStep: -1 };
  return state.flows[key];
}

function currentChat() {
  const key = state.deviceId || '_';
  if (!state.chats[key]) state.chats[key] = [];
  return state.chats[key];
}

function maskedPhone(phone) {
  return phone && phone.length >= 7 ? `${phone.slice(0, 3)}****${phone.slice(-4)}` : (phone || '—');
}

function accountLabel() {
  const a = config?.account || {};
  return a.nickname || (a.mobile ? maskedPhone(a.mobile) : '未登录');
}

function requireDevice() {
  if (!config.device.ip) {
    toast('请先在「切换设备」中选择账号下的设备', true);
    return false;
  }
  return true;
}

function setAdbBusy(busy) {
  adbBusy = busy;
  document.querySelectorAll('[data-adb]').forEach(el => { el.disabled = busy; });
}

function guardAdb() {
  if (adbBusy) { toast('正在执行设备操作，请稍候', true); return false; }
  return true;
}

/* ---------- config / form state ---------- */

function readForms() {
  if (!config) return;
  config.device.adb_port = 5555;
  config.device.package_name = 'cn.rokid.bridge';
  config.device.launch_activity = '.MainActivity';
  if ($('cfg-baseUrl')) applyLlmDraft(captureDraft());
  // A closed <dialog> keeps its subtree in the DOM; only read its fields while
  // the modal is actually open, or stale values leak into every later invoke.
  if (modal.open && $('advanced-form')) applyAdvancedDraft();
  if (modal.open && $('wsHost')) {
    config.ws.host = $('wsHost').value.trim() || '0.0.0.0';
    config.ws.port = Number($('wsPort').value) || 18766;
  }
}

function llmDraft() {
  const l = config.llm || {};
  return {
    baseUrl: l.base_url || '', apiKey: l.api_key || '', model: l.model || '',
    temperature: String(l.temperature ?? 0.7), tokens: String(l.max_tokens ?? 2048),
    prompt: l.system_prompt || '', tools: l.tools_json || '',
    rounds: String(l.max_tool_rounds ?? 4), commandTimeout: String(l.command_timeout_ms ?? 8000),
    vision: String(l.vision_enabled !== false)
  };
}

function agentProfile(id) {
  return agents.find(a => a.id === id) || null;
}

function nativeDefault(id) {
  const p = agentProfile(id);
  const fallbackPath = IS_WINDOWS ? '' : `/Applications/${p?.display_name || id}.app`;
  return {
    path: p?.launch?.app_path || fallbackPath,
    port: String(p?.launch?.cdp_port || 9227)
  };
}

function nativeDraft(id) {
  return { ...nativeDefault(id), ...(state.drafts[id] || {}) };
}

function nativeFields(id) {
  const fallback = nativeDefault(id);
  return [
    ['path', '应用路径', 'text', fallback.path],
    ['port', 'CDP 端口', 'number', fallback.port, 'min="1" max="65535" step="1"']
  ];
}

function fields(id = state.provider) {
  return id === 'llm' ? LLM_FIELDS : nativeFields(id);
}

function draftFor(id = state.provider) {
  return id === 'llm' ? (state.drafts[id] || llmDraft()) : nativeDraft(id);
}

function captureDraft() {
  const form = $('config-form');
  if (!form) return {};
  const draft = Object.fromEntries(new FormData(form));
  state.drafts[state.provider] = draft;
  return draft;
}

function validatedConfig() {
  const draft = captureDraft();
  const values = Object.fromEntries(Object.entries(draft).map(([key, value]) => [key, String(value).trim()]));
  for (const [name, label, type] of fields()) {
    const input = $('cfg-' + name);
    if (type === 'textarea' || !input) continue;
    if (values[name] && input.validity.valid && (type !== 'url' || /^https?:\/\//i.test(values[name]))) continue;
    tell('config-status', '请检查「' + label + '」的填写内容', true);
    input.focus();
    return null;
  }
  return values;
}

function applyLlmDraft(draft) {
  if (!draft) return;
  const l = config.llm;
  if ('baseUrl' in draft) l.base_url = String(draft.baseUrl).trim();
  if ('apiKey' in draft) l.api_key = String(draft.apiKey).trim();
  if ('model' in draft) l.model = String(draft.model).trim();
  if ('prompt' in draft) l.system_prompt = String(draft.prompt);
  if ('tools' in draft) l.tools_json = String(draft.tools);
  if (draft.temperature !== undefined && draft.temperature !== '') l.temperature = Number(draft.temperature) || 0;
  if (draft.tokens !== undefined && draft.tokens !== '') l.max_tokens = Number(draft.tokens) || 2048;
  if (draft.rounds !== undefined && draft.rounds !== '') l.max_tool_rounds = Number(draft.rounds) || 4;
  if (draft.commandTimeout !== undefined && draft.commandTimeout !== '') l.command_timeout_ms = Number(draft.commandTimeout) || 8000;
  if (draft.vision !== undefined) l.vision_enabled = String(draft.vision) === 'true';
}

function applyAdvancedDraft() {
  const l = config.llm;
  if ($('adv-timeout')) l.timeout_ms = Number($('adv-timeout').value) || 60000;
  if ($('adv-backend')) l.default_backend = $('adv-backend').value || 'llm';
}

function agentDescriptor(id = null, values = null) {
  const target = id || $('agentId')?.value.trim() || '';
  const profile = agentProfile(target) || {};
  const port = values ? Number(values.port) : (Number($('agentCdpPort')?.value) || 9227);
  return {
    id: target,
    display_name: values ? (profile.display_name || PROVIDERS[target] || target) : ($('agentName')?.value.trim() || ''),
    enabled: true,
    ui_agent: $('agentUiAgent')?.value || profile.ui_agent || 'llm',
    input_mode: $('agentInputMode')?.value || profile.input_mode || 'key_events',
    launch: {
      app_path: values ? values.path : ($('agentAppPath')?.value.trim() || ''),
      cdp_port: port
    }
  };
}

function backendOptions() {
  return [{ id: 'llm', name: 'LLM 语言模型' }, ...sortedAgents().map(a => ({ id: a.id, name: a.display_name || a.id }))];
}

function renderBackendOptions() {
  const options = backendOptions();
  ['chatBackend', 'adv-backend'].forEach(id => {
    const select = $(id);
    if (!select) return;
    const current = select.value || config.llm.default_backend || 'llm';
    select.innerHTML = options.map(o => `<option value="${esc(o.id)}">${esc(o.name)}</option>`).join('');
    select.value = options.some(o => o.id === current) ? current : 'llm';
  });
  const count = $('agentCount');
  if (count) count.textContent = `${agents.length} 个`;
}

function backendLabel() {
  const id = config.llm.default_backend || 'llm';
  const found = backendOptions().find(o => o.id === id);
  return `${found ? found.name : id}${id === 'llm' && config.llm.model ? ' / ' + config.llm.model : ''}`;
}

function isDefaultProvider(id = state.provider) {
  return (config.llm.default_backend || 'llm') === id;
}

function refreshDefaultButton() {
  const btn = $('set-default');
  if (!btn) return;
  const active = isDefaultProvider();
  btn.textContent = active ? '已设为默认后端' : '设为默认后端';
  btn.disabled = active;
  btn.className = active ? 'btn btn-small btn-primary' : 'btn btn-small';
  btn.setAttribute('aria-pressed', String(active));
}

/* ---------- login & pairing ---------- */

function loginView() {
  root.innerHTML = `<main class="login-view"><section class="login-card">
    <img class="brand-mark" src="${speaker}" alt=""><h1>Alien</h1>
    <p>登录 Rokid 账号后，即可连接并管理你的 Alien 音箱。</p>
    <form id="login-form" novalidate>
      <div class="field"><label for="phone">手机号</label><input id="phone" name="phone" class="input" type="tel" autocomplete="tel-national" inputmode="numeric" maxlength="11" placeholder="请输入 11 位手机号"></div>
      <div class="field"><label for="code">短信验证码</label><div class="code-row"><input id="code" name="code" class="input" inputmode="numeric" autocomplete="one-time-code" maxlength="6" placeholder="请输入 6 位验证码">${button('获取验证码', 'id="get-code"')}</div></div>
      <button class="btn btn-primary" type="submit" style="width:100%;margin-top:10px">登录</button>
      <div id="login-status" class="status" role="status"></div>
    </form><div class="hint">登录后会自动获取账号下的设备 IP 列表。</div>
    </section></main>`;
  $('get-code').onclick = sendCode;
  $('login-form').onsubmit = login;
}

function stopCountdown() {
  clearInterval(state.timer);
  state.timer = null;
}

async function sendCode() {
  const phone = $('phone').value.trim();
  if (!/^1\d{10}$/.test(phone)) {
    tell('login-status', '请输入正确的 11 位手机号', true);
    $('phone').focus();
    return;
  }
  if (state.timer) return;
  state.codeRequest = { phone, until: Date.now() + 300_000 };
  const resend = Date.now() + 30_000;
  const update = () => {
    const left = Math.max(0, Math.ceil((resend - Date.now()) / 1000));
    $('get-code').disabled = !!left;
    $('get-code').textContent = left ? left + ' 秒后重发' : '获取验证码';
    if (!left) stopCountdown();
  };
  state.timer = setInterval(update, 250);
  update();
  tell('login-status', '正在发送验证码…');
  try {
    await call('account_send_code', { mobile: phone });
    tell('login-status', '验证码已发送，5 分钟内有效');
    $('code').focus();
  } catch (err) {
    stopCountdown();
    state.codeRequest = null;
    $('get-code').disabled = false;
    $('get-code').textContent = '获取验证码';
    tell('login-status', `验证码发送失败：${String(err)}`, true);
  }
}

async function login(event) {
  event.preventDefault();
  const phone = $('phone').value.trim();
  const code = $('code').value.trim();
  if (state.codeRequest?.phone !== phone || state.codeRequest.until <= Date.now()) {
    tell('login-status', '请先为当前手机号获取有效验证码', true);
    return;
  }
  if (!/^\d{6}$/.test(code)) {
    tell('login-status', '请输入 6 位短信验证码', true);
    $('code').focus();
    return;
  }
  const btn = $('login-form').querySelector('[type=submit]');
  btn.disabled = true;
  tell('login-status', '正在登录…');
  try {
    await call('account_login', { value: config, mobile: phone, code });
    stopCountdown();
    state.codeRequest = null;
    state.phone = phone;
    epoch++;
    state.drafts = {}; state.flows = {}; state.chats = {};
    state.devices = []; state.deviceId = '';
    config = await call('get_config');
    renderAccount();
    await loadDeviceIps(true);
    showPairing();
  } catch (err) {
    tell('login-status', `登录失败：${String(err)}`, true);
    btn.disabled = false;
    $('code').focus();
  }
}

function showPairing() {
  root.innerHTML = `<main class="login-view"><section class="login-card pair-card" aria-labelledby="pair-title">
    <h1 id="pair-title" tabindex="-1">绑定音箱</h1>
    <p>手动填写音箱要连接的 WiFi，生成二维码后用 Alien 音箱扫码。扫码完成后可手动关闭。</p>
    <div class="pair-fields">
      <div class="field"><label for="netSsid">WiFi 名称（S）</label><input id="netSsid" class="input" type="text" autocomplete="off" placeholder="例如 RM2100_2.4G"></div>
      <div class="field"><label for="netPassword">WiFi 密码（P）</label><input id="netPassword" class="input" type="text" autocomplete="off" placeholder="例如 Rokid@1234"></div>
    </div>
    <div class="pair-actions">${button('生成二维码', 'id="btn-generate-qr"', 'btn btn-primary')}</div>
    <div id="pair-qr-slot"><div class="pair-qr-placeholder">填写 WiFi 后生成二维码</div></div>
    <p class="pair-status" id="pair-status" role="status">等待音箱扫码…</p>
    <div class="pair-actions">
      ${button('完成 / 关闭', 'id="pair-close"', 'btn btn-primary')}
      ${button('切换账号', 'id="switch-account"')}
    </div>
  </section></main>`;
  $('pair-title').focus();
  $('switch-account').onclick = signOut;
  $('btn-generate-qr').onclick = generateNetworkQr;
  ['netSsid', 'netPassword'].forEach(id => $(id).addEventListener('input', resetNetworkQr));
  $('pair-close').onclick = async () => {
    const myEpoch = epoch;
    await loadDeviceIps(true);
    if (epoch !== myEpoch) return;
    navigate('home');
    addLog('sys', state.deviceId ? `已选择设备 ${deviceName()}` : '未发现设备，可在「切换设备」中刷新');
    $('device-select')?.focus();
  };
}

function resetNetworkQr() {
  state.qr = '';
  const slot = $('pair-qr-slot');
  if (slot) slot.innerHTML = '<div class="pair-qr-placeholder">填写 WiFi 后生成二维码</div>';
  const status = $('pair-status');
  if (status) { status.textContent = '等待音箱扫码…'; status.classList.remove('error'); }
}

async function generateNetworkQr() {
  const userId = config.account?.user_id || '';
  const ssid = $('netSsid').value.trim();
  const password = $('netPassword').value;
  if (!userId) { tell('pair-status', '请先登录 Rokid 账号，用户 ID 为空', true); return; }
  if (!ssid || !password.trim()) { tell('pair-status', '请填写 WiFi 名称和密码', true); return; }
  const payload = { U: userId, S: ssid, P: password, TYPE: 'WIFI', B: '', FILD: 'SYS' };
  try {
    state.qr = await QRCode.toDataURL(JSON.stringify(payload), {
      width: 440, margin: 2, errorCorrectionLevel: 'M',
      color: { dark: '#000000', light: '#ffffff' }
    });
    $('pair-qr-slot').innerHTML = `<img class="pair-qr" src="${state.qr}" width="198" height="198" alt="Alien 配网二维码">`;
    const status = $('pair-status');
    status.textContent = '二维码已生成，请用音箱扫码；完成后手动关闭';
    status.classList.remove('error');
    addLog('sys', '已生成设备配网二维码');
  } catch (err) {
    tell('pair-status', `二维码生成失败：${String(err)}`, true);
  }
}

function signOut() {
  if (modal.open) modal.close();
  stopCountdown();
  epoch++;
  (async () => {
    try {
      config.account = { user_id: '', token: '', mobile: '', nickname: '' };
      config.device = { ...config.device, ip: '', sn: '' };
      config = await call('save_config', { value: config });
    } catch (_) { /* keep local state consistent */ }
    state.phone = ''; state.codeRequest = null; state.deviceId = ''; state.devices = [];
    state.drafts = {}; state.flows = {}; state.chats = {};
    loginView();
    $('phone')?.focus();
  })();
}

function renderAccount() {
  const badge = $('accountBadge');
  if (badge) {
    const logged = !!config.account?.token;
    badge.textContent = logged ? '已登录' : '未登录';
    badge.className = logged ? 'badge' : 'badge off';
  }
  const name = $('account-name');
  if (name) name.textContent = accountLabel();
  refreshDevicePicker();
}

async function loadDeviceIps(silent = false) {
  if (!config.account?.token) {
    if (!silent) toast('请先登录账号', true);
    return;
  }
  try {
    const list = await call('account_device_ips', { value: config });
    state.devices = (list || []).map(item => {
      const ip = typeof item === 'string' ? item : (item.ip || '');
      const deviceId = typeof item === 'string' ? '' : (item.deviceId || '');
      return { id: deviceId || ip, ip, wifi: typeof item === 'string' ? '' : (item.wifi || '') };
    }).filter(d => d.ip);
    if (!state.devices.some(d => d.id === state.deviceId)) {
      const first = state.devices[0];
      state.deviceId = first?.id || '';
      if (first) {
        config.device.ip = first.ip;
        config.device.sn = first.id === first.ip ? '' : first.id;
      }
    }
    if (!silent) toast(`找到 ${state.devices.length} 个设备`);
    refreshDevicePicker();
    refreshWsModal();
  } catch (err) {
    if (!silent) toast(String(err), true);
  }
}

function refreshDevicePicker() {
  const el = $('device-select');
  if (!el) return;
  el.innerHTML = `${esc(deviceName())}<span class="chevron">${ICONS.chevron}</span>`;
  el.setAttribute('aria-label', `切换设备，当前 ${deviceName()}`);
  refreshDeviceMeta();
}

function refreshDeviceMeta() {
  const el = $('device-ws');
  if (!el) return;
  const clients = (wsState.clients || []).length;
  const sn = config.ws.device_sn || config.device.sn || '';
  const connected = wsState.running;
  const text = connected
    ? (clients ? `WS 已连接 · ${clients} 个应用在线` : 'WS 服务运行中 · 等待应用连接')
    : 'WS 未连接';
  el.className = `device-ws ${connected ? 'connected' : ''}`;
  el.title = `${sn ? `设备 SN：${sn} · ` : ''}点击查看 WS 服务设置`;
  el.innerHTML = `<span class="dot ${connected ? 'on' : 'off'}"></span><span>${esc(text)}</span>`;
}

/* ---------- shell & navigation ---------- */

function navigate(page = state.page, provider = state.provider) {
  if ($('config-form')) captureDraft();
  if (modal.open) modal.close();
  state.page = page;
  state.provider = provider;
  const home = page === 'home';
  root.innerHTML = `<main class="shell">
    <header class="topbar"><div class="title-wrap">${HALO_LOGO}<h1>Alien Remote Control</h1><div class="device-picker">
      <span class="device-thumb-wrap"><img class="device-thumb" src="${speaker}" alt=""></span><span class="device-divider"></span>
      <div class="device-info">
        ${button(esc(deviceName()) + '<span class="chevron">' + ICONS.chevron + '</span>', 'id="device-select" aria-haspopup="dialog" aria-label="切换设备，当前 ' + esc(deviceName()) + '"', 'device-select')}
        <button class="device-ws" id="device-ws" type="button" aria-label="WS 状态，点击打开服务设置"></button>
      </div>
    </div></div>${button(ICONS.user + '<span class="account-name" id="account-name">' + esc(accountLabel()) + '</span>', 'id="account" aria-haspopup="dialog"', 'account')}</header>
    <div class="main-layout ${home ? '' : 'secondary'}"><div class="content">${pageView()}</div>${home ? rail() : ''}</div>
    <footer class="footer"><div class="log-line">${ICONS.terminal}<span id="log-line" role="status" tabindex="0"></span></div>${button('查看全部 ' + ICONS.chevron, 'id="view-logs" aria-haspopup="dialog"', 'view-logs')}</footer>
  </main>`;
  root.querySelectorAll('[data-page]').forEach(el => el.onclick = () => navigate(el.dataset.page));
  $('device-select').onclick = pickDevice;
  $('device-ws').onclick = showWsModal;
  $('account').onclick = showAccount;
  $('view-logs').onclick = showLogs;
  refreshLog();
  renderAccount();
  refreshDeviceMeta();
  if (home) refreshFlow();
  if (page === 'config') bindConfig();
  if (page === 'chat') bindChat();
  if (page === 'apps') bindApps();
  $('page-title')?.focus();
}

function rail() {
  return '<nav class="action-rail" aria-label="设备功能">' + [
    ['config', 'sliders', '智能体配置'], ['chat', 'chat', '智能体会话'], ['apps', 'apps', '应用管理']
  ].map(([page, icon, label]) => button(ICONS[icon] + '<span>' + label + '</span>', 'data-page="' + page + '"', 'rail-action')).join('') + '</nav>';
}

function pageView() {
  const titles = { config: '智能体配置', chat: '智能体会话', apps: '应用管理' };
  if (state.page === 'home') return '<section class="page active control-page" aria-label="远程控制流程"><div class="workflow" id="workflow"></div></section>';
  const body = { config: configView, chat: chatView, apps: appsView }[state.page]();
  return `<section class="page active subpage" aria-labelledby="page-title">
    <header class="subpage-heading"><h2 id="page-title" tabindex="-1">${titles[state.page]}</h2>${button('返回控制台 ' + ICONS.chevron, 'data-page="home"', 'back-btn')}</header>${body}</section>`;
}

/* ---------- home flow ---------- */

const ACTIONS = [
  { name: '连接设备', icon: 'link', success: '设备已连接', run: () => call('adb_connect', { value: config }) },
  { name: '安装自带应用', icon: 'download', success: '自带应用已安装', run: installBundledWithWs },
  { name: '打开应用', icon: 'play', success: '自带应用已打开', run: () => call('adb_open', { value: config }) },
  {
    name: '关闭系统NLP', icon: 'stop', success: '系统 NLP 已关闭（白名单已上报）',
    run: async () => {
      if (!config.ws.device_sn) throw new Error('未读取到设备 SN，请先安装自带应用写入 WS 配置');
      return call('nlp_disable', { value: config });
    }
  }
];
const AUTO_STEPS = ACTIONS.length;

// Installing the bundled app still writes the WS config (reads the device SN)
// and makes sure the WS service is up, even though it is no longer a step.
async function installBundledWithWs() {
  await call('adb_install', { value: config, path: '' });
  await call('adb_pair_ws', { value: config });
  config = await call('get_config');
  const status = await call('ws_status');
  wsState = { ...wsState, ...status };
  if (!status.running) wsState = { ...wsState, ...(await call('ws_start')) };
  refreshWsModal();
}

function refreshFlow() {
  const el = $('workflow');
  if (!el) return;
  const flow = currentFlow();
  const { running, step, failed, detail, activeStep = -1 } = flow;
  const steps = ACTIONS.map((action, index) => {
    const done = index < step;
    const active = running && (activeStep >= 0 ? index === activeStep : index === step);
    const failedStep = !running && failed === index;
    const node = `<button class="step-node" type="button" data-step="${index}" aria-label="执行${esc(action.name)}" ${running ? 'disabled' : ''}>${done ? CHECK : ICONS[action.icon]}</button>`;
    return `<li class="step ${done ? 'done' : active ? 'active' : failedStep ? 'failed' : ''}" ${active ? 'aria-current="step"' : ''} data-step="${index}">${node}<span class="step-label">${action.name}${done ? '<span class="sr-only">，已完成</span>' : ''}</span></li>`;
  }).join('');
  const complete = step >= AUTO_STEPS;
  const trackProgress = 75 * Math.min(step, ACTIONS.length - 1) / (ACTIONS.length - 1);
  const label = running ? '<span class="flow-spinner" aria-hidden="true"></span>进行中...' : complete ? '重新执行' : failed >= 0 ? '重试步骤' : '开始步骤';
  const progress = running
    ? (activeStep >= 0
      ? `<p class="flow-progress">正在执行 · ${ACTIONS[activeStep].name}</p>`
      : `<p class="flow-progress">第 ${Math.min(step + 1, AUTO_STEPS)} / ${AUTO_STEPS} 步 · ${ACTIONS[step]?.name || ''}</p>`)
    : '';
  const detailLine = running && detail ? `<p class="flow-detail" title="${esc(detail)}">${esc(detail)}</p>` : '';
  el.innerHTML = `<ol class="steps" style="--track-progress:${trackProgress}%">${steps}</ol><div class="flow-action">${button(label, 'id="start-flow" ' + (running ? 'disabled' : ''), 'btn btn-primary start-btn')}${progress}${detailLine}</div>`;
  $('start-flow').onclick = runFlow;
  el.onclick = event => {
    const target = event.target.closest('[data-step]');
    if (target) runSingleStep(Number(target.dataset.step));
  };
}

async function runSingleStep(index) {
  const action = ACTIONS[index];
  if (!action || !guardAdb() || !requireDevice()) return;
  const flow = currentFlow();
  const myEpoch = epoch;
  const deviceId = state.deviceId;
  flow.running = true; flow.activeStep = index; flow.failed = -1; flow.detail = '';
  setAdbBusy(true);
  addLog('sys', `正在${action.name}…`);
  refreshFlow();
  try {
    await action.run();
    if (epoch !== myEpoch || state.deviceId !== deviceId) return;
    addLog('sys', action.success);
    toast(`${action.name}完成`);
  } catch (err) {
    if (epoch !== myEpoch || state.deviceId !== deviceId) return;
    flow.failed = index;
    addLog('err', `${action.name}失败：${String(err)}`);
  } finally {
    flow.running = false; flow.activeStep = -1; flow.detail = '';
    setAdbBusy(false);
    refreshFlow();
  }
}

async function runFlow() {
  const flow = currentFlow();
  if (flow.running || !guardAdb() || !requireDevice()) return;
  const myEpoch = epoch;
  const deviceId = state.deviceId;
  if (flow.step >= AUTO_STEPS) { flow.step = 0; flow.failed = -1; }
  flow.running = true; flow.failed = -1; flow.detail = ''; flow.activeStep = -1;
  setAdbBusy(true);
  try {
    for (let i = flow.step; i < AUTO_STEPS; i++) {
      const action = ACTIONS[i];
      addLog('sys', `正在${action.name}…`);
      flow.detail = '';
      refreshFlow();
      try {
        await action.run();
      } catch (err) {
        if (epoch !== myEpoch || state.deviceId !== deviceId) return;
        flow.failed = i; flow.detail = '';
        addLog('err', `${action.name}失败：${String(err)}`);
        return;
      }
      if (epoch !== myEpoch || state.deviceId !== deviceId) return;
      flow.step = i + 1;
      addLog('sys', action.success);
      refreshFlow();
    }
    addLog('sys', '全部步骤已完成');
  } finally {
    flow.running = false;
    flow.activeStep = -1;
    setAdbBusy(false);
    refreshFlow();
  }
}

/* ---------- config page ---------- */

function configView() {
  return configPanel();
}

function tabsHtml() {
  return `<nav class="config-tabs" id="config-tabs" aria-label="智能体类型">${configTabs().map(([id, label]) =>
    button(esc(label), 'data-provider="' + esc(id) + '" aria-pressed="' + (id === state.provider) + '"', 'config-tab ' + (id === state.provider ? 'active' : ''))
  ).join('')}</nav>`;
}

function bindTabs() {
  root.querySelectorAll('[data-provider]').forEach(el => el.onclick = () => {
    navigate('config', el.dataset.provider);
    root.querySelector('[aria-pressed="true"]')?.focus();
  });
}

function revealActiveTab() {
  const nav = $('config-tabs');
  const el = nav?.querySelector('.config-tab.active');
  if (!nav || !el) return;
  const a = el.getBoundingClientRect(), b = nav.getBoundingClientRect();
  if (a.left < b.left - 1 || a.right > b.right + 1) {
    nav.scrollLeft = Math.max(0, el.offsetLeft - nav.offsetLeft - 8);
  }
}

function refreshConfigTabs() {
  const nav = $('config-tabs');
  if (!nav) return;
  const left = nav.scrollLeft;
  nav.outerHTML = tabsHtml();
  bindTabs();
  $('config-tabs').scrollLeft = left;
  revealActiveTab();
}

function configPanel() {
  const provider = state.provider;
  const body = provider === 'more' ? `<div class="config-body" id="agent-panel">${agentPanel()}</div>` : providerForm(provider);
  return `<div class="glass-panel config-panel">${tabsHtml()}${body}</div>`;
}

function providerForm(provider) {
  const draft = draftFor(provider);
  const formFields = fields(provider).map(([name, label, type, placeholder, limits = '']) => {
    const attrs = `id="cfg-${name}" name="${name}" placeholder="${esc(placeholder)}"`;
    const control = type === 'textarea'
      ? `<textarea class="textarea" ${attrs} ${name === 'tools' ? 'rows="10" spellcheck="false"' : ''}>${esc(draft[name] ?? '')}</textarea>`
      : type === 'select'
        ? `<select class="select" ${attrs} required>${(SELECT_OPTIONS[name] || []).map(([value, text]) => `<option value="${esc(value)}" ${String(draft[name] ?? '') === value ? 'selected' : ''}>${esc(text)}</option>`).join('')}</select>`
        : name === 'path'
          ? `<div class="inline-input"><input class="input" ${attrs} type="${type}" value="${esc(draft[name] ?? '')}" ${limits} required>${button('选择应用', 'id="choose-provider-app"', 'btn btn-small')}</div>`
          : `<input class="input" ${attrs} type="${type}" value="${esc(draft[name] ?? '')}" ${limits} required ${type === 'password' ? 'autocomplete="new-password"' : ''}>`;
    return `<div class="field ${['path', 'baseUrl', 'prompt', 'tools'].includes(name) ? 'full' : ''}"><label for="cfg-${name}">${label}</label>${control}</div>`;
  }).join('');
  const isDefault = isDefaultProvider(provider);
  return `<form class="config-body" id="config-form" novalidate>
    <div class="form-grid">${formFields}</div>
    <div class="config-actions">${button('测试连接', 'id="test-config"')}<button class="btn btn-primary" type="submit">保存配置</button>
      ${button(isDefault ? '已设为默认后端' : '设为默认后端', 'id="set-default" aria-pressed="' + isDefault + '"' + (isDefault ? ' disabled' : ''), 'btn btn-small' + (isDefault ? ' btn-primary' : ''))}
      ${provider === 'llm' ? button('恢复默认工具', 'id="restore-tools"', 'btn btn-small') : button('以调试模式启动', 'id="start-provider-app"', 'btn btn-primary btn-small')}
      ${button('高级设置', 'id="open-advanced"', 'btn btn-small')}</div>
    ${provider === 'llm' ? '<div class="hint">工具定义里的函数名即端侧命令 type；模型返回工具调用时，PC 会通过 WebSocket 下发 command 并等待 command_result。清空工具定义即不启用工具。API Key 落盘到本机配置（0600）并在下次打开时读回展示。</div>' : '<div class="hint">点「选择应用」可修改应用路径；「以调试模式启动」会用当前 CDP 端口拉起应用并复制适配器提示词。选择器、轮询与 JS 适配器由 Skill 生成，在「＋ 新增 Agent」里管理；需要启用该后端请点「设为默认后端」。</div>'}
    <div class="status" id="config-status" role="status"></div>
  </form>`;
}

function agentPanel() {
  const options = sortedAgents().map(a => `<option value="${esc(a.id)}">${esc(a.display_name || a.id)}${a.builtin ? '（内置）' : ''}</option>`).join('');
  return `<div class="form-grid">
    <div class="field"><label for="agentList">已配置 Agent <span id="agentCount" class="badge off">${agents.length} 个</span></label>
      <div class="inline-input"><select id="agentList" class="select"><option value="">＋ 新增 Agent…</option>${options}</select>${button('新增', 'id="newAgent"', 'btn btn-small')}</div></div>
    <div class="field"><label for="agentId">Agent ID</label><input id="agentId" class="input" placeholder="cursor"></div>
    <div class="field"><label for="agentName">显示名称</label><input id="agentName" class="input" placeholder="Cursor"></div>
    <div class="field"><label for="agentCdpPort">CDP 端口</label><input id="agentCdpPort" class="input" type="number" min="1" max="65535" value="9227"></div>
    <div class="field"><label for="agentUiAgent">Android 显示类别</label><select id="agentUiAgent" class="select">
      <option value="llm">LLM</option><option value="qoder">Qoder</option><option value="workbuddy">WorkBuddy</option>
    </select></div>
    <div class="field"><label for="agentInputMode">输入方式</label><select id="agentInputMode" class="select">
      <option value="dom">DOM 输入 + 点击发送</option><option value="key_events">CDP 键盘事件（推荐）</option><option value="hybrid">混合</option>
    </select></div>
    <div class="field full"><label for="agentAppPath">应用路径</label>
      <div class="inline-input"><input id="agentAppPath" class="input" placeholder="${IS_WINDOWS ? 'C:\\Program Files\\Cursor\\Cursor.exe' : '/Applications/Cursor.app'}">${button('选择应用', 'id="chooseAgentApp"', 'btn btn-small')}</div></div>
    <div class="field full"><label>以调试模式启动</label>
      <div class="config-actions">${button('以调试模式启动', 'id="startAgentApp"', 'btn btn-primary btn-small')}${button('复制提示词', 'id="copyAgentPrompt"', 'btn btn-small')}${button('下载 Skill', 'id="downloadAgentSkill"', 'btn btn-small')}</div>
      <p class="prompt-text" id="agentPromptText">提示词将在填写 CDP 端口后生成</p></div>
  </div>
  <div class="config-actions">
    ${button('保存 Agent', 'id="saveAgent"', 'btn btn-primary')}
    ${button('测试 Agent', 'id="testAgentBtn"', 'btn btn-small')}
    ${button('刷新列表', 'id="refreshAgents"', 'btn btn-small')}
    ${button('恢复内置', 'id="restoreBuiltinAgents"', 'btn btn-small')}
    ${button('粘贴 JS', 'id="toggleAgentJs"', 'btn btn-small')}
    ${button('删除 Agent', 'id="deleteAgent"', 'btn btn-small btn-danger')}
  </div>
  <div id="agentJsPaste" class="hidden"><div class="field full"><label for="agentJsText">把 native agent 生成的 JS 全文粘贴到这里</label><textarea id="agentJsText" class="textarea" rows="8" spellcheck="false" placeholder="粘贴完整 JS 适配器，然后点「保存 JS」"></textarea></div>
    <div class="config-actions">${button('保存 JS', 'id="saveAgentJs"', 'btn btn-primary btn-small')}</div></div>
  <div class="status-line" id="agentJsStatus">JS 适配器：—</div>
  <div class="status" id="config-status" role="status"></div>`;
}

function bindConfig() {
  bindTabs();
  revealActiveTab();
  if (state.provider === 'more') { bindAgentPanel(); return; }
  $('test-config').onclick = testConfig;
  $('config-form').onsubmit = saveConfigTab;
  $('open-advanced').onclick = openAdvanced;
  $('set-default').onclick = setDefaultBackend;
  if ($('restore-tools')) $('restore-tools').onclick = restoreDefaultTools;
  if ($('choose-provider-app')) $('choose-provider-app').onclick = chooseProviderApp;
  if ($('start-provider-app')) $('start-provider-app').onclick = startProviderApp;
  refreshDefaultButton();
}

async function setDefaultBackend() {
  const provider = state.provider;
  if (provider === 'more' || isDefaultProvider(provider)) return;
  try {
    config.llm.default_backend = provider;
    config = await call('save_config', { value: config });
    tell('config-status', `已设为默认后端：${backendLabel()}`);
    toast(`已设为默认后端：${backendLabel()}`);
    renderBackendOptions();
    refreshChatDetail();
    refreshDefaultButton();
  } catch (err) {
    tell('config-status', `设置失败：${String(err)}`, true);
  }
}

async function restoreDefaultTools() {
  try {
    $('cfg-tools').value = await call('default_tools_json');
    tell('config-status', '已恢复默认工具定义，点「保存配置」后生效');
    toast('已恢复默认工具定义，点「保存配置」后生效');
  } catch (err) {
    tell('config-status', `恢复失败：${String(err)}`, true);
  }
}

async function testConfig() {
  const provider = state.provider;
  const values = validatedConfig();
  if (!values) return;
  const btn = $('test-config');
  btn.disabled = true;
  tell('config-status', '正在测试连接…');
  try {
    let detail = '';
    if (provider === 'llm') {
      applyLlmDraft(values);
      const out = await call('llm_test', { value: config });
      detail = `连接成功 · ${esc(config.llm.model)} · ${String(out).slice(0, 40)}`;
    } else {
      const status = await call('agent_launch_status', { payload: agentDescriptor(provider, values) });
      detail = `${status.message} · CDP ${status.port}`;
      tell('config-status', detail, status.status === 'need_app_path' || status.status === 'port_occupied');
    }
    if (!btn.isConnected) return;
    const changed = $('config-form') && Object.entries(captureDraft()).some(([key, value]) => String(value).trim() !== values[key]);
    tell('config-status', changed ? '配置已修改，请重新测试' : detail);
  } catch (err) {
    tell('config-status', `测试失败：${String(err)}`, true);
  } finally {
    if (btn.isConnected) btn.disabled = false;
  }
}

async function saveConfigTab(event) {
  event.preventDefault();
  const provider = state.provider;
  const values = validatedConfig();
  if (!values) return;
  try {
    if (provider === 'llm') {
      applyLlmDraft(values);
      config = await call('save_config', { value: config });
    } else {
      const profile = agentProfile(provider) || {};
      await call('save_agent', { payload: {
        id: provider,
        display_name: profile.display_name || provider,
        enabled: true,
        ui_agent: profile.ui_agent || 'llm',
        input_mode: profile.input_mode || 'key_events',
        launch: { app_path: values.path, cdp_port: Number(values.port) || 9227 }
      } });
      await loadAgents();
    }
    delete state.drafts[provider];
    tell('config-status', '配置已保存');
    toast('配置已保存');
    renderBackendOptions();
    refreshChatDetail();
    refreshDefaultButton();
  } catch (err) {
    tell('config-status', `保存失败：${String(err)}`, true);
  }
}

/* ---------- dynamic agent management (更多 Agent) ---------- */

async function loadAgents() {
  agents = await call('list_agents');
  renderBackendOptions();
  renderAgentList();
  refreshConfigTabs();
}

function renderAgentList() {
  const select = $('agentList');
  if (!select) return;
  const current = select.value;
  select.innerHTML = '<option value="">＋ 新增 Agent…</option>' + sortedAgents().map(a =>
    `<option value="${esc(a.id)}">${esc(a.display_name || a.id)}${a.builtin ? '（内置）' : ''}</option>`).join('');
  select.value = current;
  const count = $('agentCount');
  if (count) count.textContent = `${agents.length} 个`;
  updateAgentJsStatus();
}

function updateAgentJsStatus() {
  const el = $('agentJsStatus');
  if (!el) return;
  const id = $('agentId')?.value.trim() || '';
  const found = agentProfile(id);
  if (!id) el.textContent = 'JS 适配器：填写 Agent ID 并保存后自动生成';
  else if (found?.script_exists) el.textContent = `JS 适配器：${found.script_path}`;
  else el.textContent = `JS 适配器：尚未生成；点「保存 Agent」会用默认选择器生成 agents/${id}.js，或让 skill 用短提示词直接生成`;
}

async function generateAgentPrompt(port) {
  agentPrompt = await call('agent_prompt', { port });
  const el = $('agentPromptText');
  if (el) el.textContent = agentPrompt;
  return agentPrompt;
}

async function updateAgentPrompt() {
  return generateAgentPrompt(Number($('agentCdpPort')?.value) || 9227);
}

function fillAgentForm(p) {
  if (!$('agentId')) return;
  $('agentId').value = p?.id || '';
  $('agentName').value = p?.display_name || '';
  $('agentAppPath').value = p?.launch?.app_path || '';
  $('agentCdpPort').value = p?.launch?.cdp_port || 9227;
  $('agentUiAgent').value = p?.ui_agent || 'llm';
  $('agentInputMode').value = p?.input_mode || 'key_events';
  $('agentJsText').value = p?.script_text || '';
  updateAgentJsStatus();
  updateAgentPrompt().catch(() => {});
}

async function copyToClipboard(text) {
  try {
    await navigator.clipboard.writeText(text);
  } catch (_) {
    const box = document.createElement('textarea');
    box.value = text;
    document.body.appendChild(box);
    box.select();
    document.execCommand('copy');
    box.remove();
  }
}

// macOS .app bundles are directories; Windows apps are plain .exe files.
async function pickAgentApp() {
  const selected = IS_WINDOWS
    ? await open({ multiple: false, filters: [{ name: '应用程序', extensions: ['exe'] }], title: '选择 Native Agent 应用（.exe）' })
    : await open({ multiple: false, directory: true, title: '选择 Native Agent 应用（.app）' });
  if (typeof selected !== 'string' || !selected.trim()) return null;
  const suffix = IS_WINDOWS ? '.exe' : '.app';
  if (!selected.trim().toLowerCase().endsWith(suffix)) { toast(`请选择 ${suffix} 应用程序`, true); return null; }
  return selected.trim();
}

async function chooseAgentApp() {
  const selected = await pickAgentApp();
  if (selected) $('agentAppPath').value = selected;
}

async function chooseProviderApp() {
  const selected = await pickAgentApp();
  if (!selected) return;
  $('cfg-path').value = selected;
  captureDraft();
}

async function startProviderApp() {
  const values = validatedConfig();
  if (!values) return;
  await startAgentApp(agentDescriptor(state.provider, values));
}

async function startAgentApp(descriptor = null) {
  const payload = descriptor || agentDescriptor();
  if (!payload.launch.app_path) { toast('请先选择或填写应用路径', true); return; }
  tell('config-status', '正在以调试模式启动…');
  try {
    const prompt = await generateAgentPrompt(payload.launch.cdp_port);
    try {
      const info = await call('install_agent_skill');
      if (!(info?.installed?.length) && info?.downloaded) toast(`本机未发现 native agent skills 目录，Skill 已下载到 ${info.downloaded}，请手动放入`, true);
    } catch (err) { toast(`Skill 安装失败：${err}`, true); }
    await copyToClipboard(prompt);
    const status = await call('agent_launch_status', { payload });
    if (status.status === 'app_running_no_cdp') {
      const appName = payload.display_name || payload.id || '该应用';
      if (!confirm(`${appName} 正在运行但未开启调试端口。需要退出并以调试模式重启，是否继续？`)) return;
    }
    const result = await call('agent_launch', { payload, restart: true, prompt });
    if (result.port_conflict) toast(result.message, true);
    tell('config-status', `已以调试模式启动 · 端口 ${result.port ?? payload.launch.cdp_port}${result.prompt_delivered ? '' : '；提示词已复制'}`);
  } catch (err) {
    tell('config-status', '启动失败', true);
    toast(String(err), true);
  }
}

async function saveAgent() {
  try {
    const payload = agentDescriptor();
    const saved = await call('save_agent', { payload });
    await loadAgents();
    if (saved?.id) $('agentList').value = saved.id;
    tell('config-status', `Agent ${payload.id} 已保存`);
    toast(`Agent ${payload.id} 已保存`);
  } catch (err) { tell('config-status', `保存失败：${String(err)}`, true); }
}

async function saveAgentJs() {
  const text = $('agentJsText').value.trim();
  if (!text) { toast('请先粘贴 JS', true); return; }
  try {
    const payload = agentDescriptor();
    payload.script_text = text;
    await call('save_agent', { payload });
    await loadAgents();
    updateAgentJsStatus();
    tell('config-status', `JS 已保存到 agents/${payload.id}.js`);
  } catch (err) { tell('config-status', `保存 JS 失败：${String(err)}`, true); }
}

function bindAgentPanel() {
  $('agentList').onchange = () => fillAgentForm(agentProfile($('agentList').value) || {});
  $('newAgent').onclick = () => { $('agentList').value = ''; fillAgentForm({}); };
  $('chooseAgentApp').onclick = chooseAgentApp;
  $('agentCdpPort').oninput = () => updateAgentPrompt().catch(() => {});
  $('agentId').oninput = updateAgentJsStatus;
  $('startAgentApp').onclick = startAgentApp;
  $('copyAgentPrompt').onclick = async () => { await copyToClipboard(await updateAgentPrompt()); toast('提示词已复制，粘贴到 native agent 即可'); };
  $('downloadAgentSkill').onclick = async () => { const out = await call('export_agent_skill'); toast(`Skill 已下载到 ${out.path}`); };
  $('saveAgent').onclick = saveAgent;
  $('saveAgentJs').onclick = saveAgentJs;
  $('refreshAgents').onclick = async () => { await loadAgents(); toast('Agent 列表已刷新'); };
  $('restoreBuiltinAgents').onclick = async () => {
    if (!confirm('恢复内置的 Qoder CN / WorkBuddy / Codex 会覆盖同名配置，是否继续？')) return;
    const out = await call('restore_builtin_agents');
    await loadAgents();
    toast(`已恢复内置 Agent：${(out?.restored || []).join('、')}`);
  };
  $('testAgentBtn').onclick = async () => {
    try {
      const payload = agentDescriptor();
      payload.text = '请只回复：连接正常';
      const out = await call('test_agent', { payload });
      tell('config-status', out);
    } catch (err) { tell('config-status', `测试失败：${String(err)}`, true); }
  };
  $('toggleAgentJs').onclick = () => {
    const el = $('agentJsPaste');
    el.classList.toggle('hidden');
    if (!el.classList.contains('hidden')) {
      const p = agentProfile($('agentId').value.trim());
      if (p?.script_text) $('agentJsText').value = p.script_text;
    }
  };
  $('deleteAgent').onclick = async () => {
    const id = $('agentList').value || $('agentId').value.trim();
    if (!id || !confirm(`确定删除 Agent ${id}？`)) return;
    try {
      await call('delete_agent', { id });
      await loadAgents();
      $('agentList').value = '';
      fillAgentForm({});
      tell('config-status', `Agent ${id} 已删除`);
    } catch (err) { tell('config-status', `删除失败：${String(err)}`, true); }
  };
  fillAgentForm({});
}

/* ---------- advanced settings (default hidden) ---------- */

function openAdvanced() {
  const l = config.llm;
  openModal('高级设置', `<p class="hint">工具定义、视觉输入与命令超时已回到「LLM 语言模型」表单；这里保留不常用的全局参数。选择默认处理后端也可直接在各配置页点「设为默认后端」。</p>
    <div class="form-grid" id="advanced-form">
      <div class="field"><label for="adv-timeout">LLM 请求超时(ms)</label><input id="adv-timeout" class="input" type="number" min="1000" value="${esc(l.timeout_ms ?? 60000)}"></div>
      <div class="field"><label for="adv-backend">默认处理后端</label><select id="adv-backend" class="select"></select></div>
    </div>
    <div class="dialog-actions">${button('测试 LLM', 'id="testLlm"', 'btn btn-small')}${button('保存高级设置', 'id="saveAdvanced"', 'btn btn-primary')}</div>
    <div class="status" id="advanced-status" role="status"></div>`, true);
  renderBackendOptions();
  $('adv-backend').value = config.llm.default_backend || 'llm';
  $('testLlm').onclick = async () => {
    applyAdvancedDraft();
    try { const out = await call('llm_test', { value: config }); tell('advanced-status', `LLM 测试返回：${String(out).slice(0, 40)}`); }
    catch (err) { tell('advanced-status', `测试失败：${String(err)}`, true); }
  };
  $('saveAdvanced').onclick = async () => {
    applyAdvancedDraft();
    try {
      config = await call('save_config', { value: config });
      tell('advanced-status', '高级设置已保存');
      toast('高级设置已保存');
      renderBackendOptions();
      refreshChatDetail();
      refreshDefaultButton();
    } catch (err) { tell('advanced-status', `保存失败：${String(err)}`, true); }
  };
}

/* ---------- 智能体会话 ---------- */

function chatView() {
  return `<div class="subpage-heading heading-detail"><p id="chat-detail">当前后端：${esc(backendLabel())} · 对话测试</p>
    <div class="heading-actions"><select id="chatBackend" class="select" style="width:auto" aria-label="对话后端"></select>${button('智能体配置 ' + ICONS.chevron, 'data-page="config"', 'back-btn')}${button('清空', 'id="chatClear"', 'btn btn-small')}</div></div>
    <div class="glass-panel chat-panel"><div class="chat-history" id="chat-history" role="log" aria-label="会话消息"></div>
      <form class="chat-compose" id="chat-form"><label class="sr-only" for="message">输入消息</label>
        <textarea id="message" class="textarea" rows="1" maxlength="1000" placeholder="输入消息，Enter 发送，Shift+Enter 换行"></textarea><button type="submit" class="btn btn-primary">发送</button></form>
      <div class="chat-tools">${button('附加图片', 'id="chatImagePick"', 'btn btn-small')}${button('清除图片', 'id="chatImageClear"', 'btn btn-small')}<span class="hint" id="chatImageName">未选择图片</span><input id="chatImage" type="file" accept="image/*" class="hidden"></div>
    </div>`;
}

function refreshChatDetail() {
  const el = $('chat-detail');
  if (el) el.textContent = `当前后端：${backendLabel()} · 对话测试`;
}

function refreshChat() {
  const list = $('chat-history');
  if (!list) return;
  const thread = currentChat();
  list.innerHTML = thread.length
    ? thread.map(({ mine, text, error }) => `<div class="chat-message ${mine ? 'mine' : error ? 'error' : ''}">${esc(text)}</div>`).join('')
    : '<div class="chat-empty">输入一句话开始测试</div>';
  list.scrollTop = list.scrollHeight;
}

function clearChatImage() {
  chatImageData = null;
  $('chatImage').value = '';
  $('chatImageName').textContent = '未选择图片';
}

function loadChatImage(file) {
  if (!file) return;
  const reader = new FileReader();
  reader.onload = () => {
    chatImageData = typeof reader.result === 'string' ? reader.result : null;
    $('chatImageName').textContent = chatImageData ? `${file.name}（base64 已就绪）` : '图片读取失败';
  };
  reader.readAsDataURL(file);
}

function formatChatReply(reply) {
  try {
    const parsed = JSON.parse(reply);
    if (parsed && parsed.type === 'tool_calls' && Array.isArray(parsed.commands)) {
      return `端侧命令（仅展示，不执行）\n${parsed.commands.map(c => JSON.stringify(c)).join('\n')}`;
    }
  } catch (_) { /* 普通文本回复 */ }
  return reply || '(空回复)';
}

async function sendChat() {
  if (chatSending) return;
  const text = $('message').value.trim();
  if (!text) return;
  const backend = $('chatBackend').value;
  const thread = currentChat();
  const myEpoch = epoch;
  chatSending = true;
  $('chat-form').querySelector('[type=submit]').disabled = true;
  thread.push({ mine: true, text });
  $('message').value = '';
  $('message').focus();
  refreshChat();
  const history = thread.slice(0, -1).map(m => ({ role: m.mine ? 'user' : 'assistant', content: m.text }));
  const image = chatImageData;
  clearChatImage();
  try {
    const reply = await call('chat_test', { value: config, backend, text, history, image });
    if (epoch !== myEpoch) return;
    const display = formatChatReply(reply);
    thread.push({ text: display });
    refreshChat();
  } catch (err) {
    if (epoch !== myEpoch) return;
    thread.push({ text: String(err), error: true });
    refreshChat();
  } finally {
    chatSending = false;
    const btn = $('chat-form')?.querySelector('[type=submit]');
    if (btn) btn.disabled = false;
  }
}

function bindChat() {
  renderBackendOptions();
  refreshChat();
  $('message').onkeydown = event => {
    if (event.key === 'Enter' && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      $('chat-form').requestSubmit();
    }
  };
  $('chat-form').onsubmit = event => { event.preventDefault(); sendChat(); };
  $('chatClear').onclick = () => { state.chats[state.deviceId || '_'] = []; refreshChat(); };
  $('chatImagePick').onclick = () => $('chatImage').click();
  $('chatImage').onchange = event => loadChatImage(event.target.files?.[0]);
  $('chatImageClear').onclick = clearChatImage;
}

/* ---------- app management ---------- */

function appsView() {
  return `<div class="glass-panel app-panel">
    <h3 class="section-label">安装三方应用</h3>
    <div class="package-picker">${button('选择本地安装包', 'id="pick-package" aria-describedby="package-hint"', 'btn btn-primary')}${button('刷新列表', 'id="refresh-apps" data-adb', 'btn btn-small')}<p class="hint" id="package-hint">选择 APK 文件后安装到音箱</p></div>
    <div class="status" id="app-status" role="status"></div>
    <div class="app-list"><h3 class="section-label">已安装应用 <span id="appsCount" class="badge off">0 个</span></h3><div id="installed-apps"><div class="empty">正在读取应用列表…</div></div></div>
  </div>`;
}

function refreshApps(focusAction = null) {
  const list = $('installed-apps');
  if (!list) return;
  list.innerHTML = appsList.map((app, index) => `<div class="app-row">
    <div class="app-main"><div class="app-name">${esc(app.name)}</div><div class="app-path" title="${esc(app.path || '')}">${esc(app.path || '—')}</div></div>
    <span class="app-status idle">已安装</span>
    <div class="app-row-actions">${button('打开', 'data-open="' + index + '" data-adb', 'btn btn-small')}${button('关闭', 'data-close="' + index + '" data-adb', 'btn btn-small')}${button('卸载', 'data-remove="' + index + '" data-adb', 'btn btn-small btn-danger')}</div>
  </div>`).join('') || '<div class="empty">暂无已安装应用</div>';
  const count = $('appsCount');
  if (count) { count.textContent = `${appsList.length} 个`; count.className = 'badge'; }
  list.querySelectorAll('[data-open]').forEach(el => el.onclick = () => appAction('adb_open_app', Number(el.dataset.open), '打开'));
  list.querySelectorAll('[data-close]').forEach(el => el.onclick = () => appAction('adb_close_app', Number(el.dataset.close), '关闭'));
  list.querySelectorAll('[data-remove]').forEach(el => el.onclick = () => uninstallApp(Number(el.dataset.remove)));
  if (focusAction) list.querySelector(`[data-${focusAction[0]}="${focusAction[1]}"]`)?.focus();
}

async function loadApps(silent = false) {
  if (!guardAdb() || !requireDevice()) {
    const list = $('installed-apps');
    if (list && !list.querySelector('.app-row') && !silent) list.innerHTML = '<div class="empty">暂未读取应用列表，请先在「切换设备」中选择设备后点「刷新列表」</div>';
    return;
  }
  setAdbBusy(true);
  if (!silent) tell('app-status', '正在读取应用列表…');
  try {
    const packages = await call('adb_list_packages', { value: config, third_party_only: true }) || [];
    appsList = packages.filter(app => app.name === 'cn.rokid.bridge' || !app.name.startsWith('com.rokid'));
    refreshApps();
    tell('app-status', `已加载 ${appsList.length} 个应用`);
  } catch (err) {
    if (!silent) tell('app-status', `读取失败：${String(err)}`, true);
  } finally { setAdbBusy(false); }
}

async function appAction(command, index, label) {
  if (!guardAdb() || !requireDevice()) return;
  const app = appsList[index];
  if (!app) return;
  setAdbBusy(true);
  tell('app-status', `正在${label} ${app.name}…`);
  try {
    const out = await call(command, { value: config, package: app.name });
    const text = String(out || '').trim();
    tell('app-status', `已${label} ${app.name}${text ? `：${text}` : ''}`);
    toast(`已${label} ${app.name}`);
    addLog('sys', `已${label} ${app.name}`);
  } catch (err) {
    tell('app-status', `${label}失败 ${app.name}：${String(err)}`, true);
  } finally {
    setAdbBusy(false);
    refreshApps([command === 'adb_open_app' ? 'open' : 'close', index]);
  }
}

function uninstallApp(index) {
  const app = appsList[index];
  if (!app) return;
  openModal('卸载应用', `<p>确定卸载「${esc(app.name)}」？</p><div class="dialog-actions">${button('取消', 'data-dismiss')}${button('确认卸载', 'id="confirm-remove"', 'btn btn-danger')}</div>`);
  $('confirm-remove').onclick = async () => {
    if (!guardAdb() || !requireDevice()) return;
    modal.close();
    setAdbBusy(true);
    tell('app-status', `正在卸载 ${app.name}…`);
    try {
      const out = await call('adb_uninstall_app', { value: config, package: app.name });
      tell('app-status', `已卸载 ${app.name}：${out || 'Success'}`);
      toast(`已卸载 ${app.name}`);
      addLog('sys', `${app.name} 已卸载`);
    } catch (err) {
      tell('app-status', `卸载失败：${String(err)}`, true);
    } finally { setAdbBusy(false); }
    await loadApps(true);
    $('pick-package')?.focus();
  };
}

async function uploadAndInstall() {
  if (!guardAdb() || !requireDevice()) return;
  try {
    const selected = await open({ multiple: false, filters: [{ name: 'Android 应用', extensions: ['apk'] }], title: '选择要安装的 APK' });
    if (!selected || typeof selected !== 'string') return;
    setAdbBusy(true);
    tell('app-status', `正在安装 ${selected}…`);
    try {
      const out = await call('adb_install_app', { value: config, path: selected });
      tell('app-status', `安装完成：${out || 'Success'}`);
      toast('应用安装完成');
      addLog('sys', `已安装 ${selected}`);
    } catch (err) {
      tell('app-status', `安装失败：${String(err)}`, true);
    } finally { setAdbBusy(false); }
    await loadApps(true);
  } catch (err) {
    tell('app-status', `选择文件失败：${String(err)}`, true);
  }
}

function bindApps() {
  $('pick-package').onclick = uploadAndInstall;
  $('refresh-apps').onclick = () => loadApps();
  // Paint the page (and its loading state) before any ADB call starts.
  // setTimeout also fires when the window is hidden; rAF would be paused.
  setTimeout(() => loadApps(), 0);
}

/* ---------- modals ---------- */

function pickDevice() {
  const list = state.devices;
  openModal('切换设备', `<div class="detail-row"><span>当前设备 <strong>${esc(deviceName())}</strong></span><span>IP <strong>${esc(config.device.ip || '—')}</strong></span><span>WS <strong>${wsState.running ? '运行中' : '未运行'}</strong></span></div>
    ${list.length ? list.map(d => button(`<span>${esc(deviceName(d.id))}</span><span class="app-status">${d.id === state.deviceId ? '当前设备' : '切换'}</span>`, 'data-device="' + esc(d.id) + '" aria-current="' + (d.id === state.deviceId) + '"', 'app-row device-option')).join('') : '<div class="empty">账号下未查到设备，可点「绑定音箱」配置网络</div>'}
    <div class="modal-section"><h4 class="section-label">设备操作 <span id="device-ws-badge" class="badge ${wsState.running ? '' : 'off'}">${wsState.running ? 'WS 运行中' : 'WS 未运行'}</span></h4>
      <div class="config-actions">
        ${button('刷新设备列表', 'id="refresh-devices" data-adb', 'btn btn-small')}
        ${button('恢复系统NLP', 'id="dev-nlp-restore"', 'btn btn-small')}
        ${button('绑定音箱', 'id="dev-pair"', 'btn btn-small')}
      </div><div class="status-line" id="device-status">就绪</div></div>`, true);
  modal.querySelectorAll('[data-device]').forEach(el => el.onclick = async () => {
    if (el.dataset.device === state.deviceId) { modal.close(); return; }
    const d = state.devices.find(item => item.id === el.dataset.device);
    modal.close();
    state.deviceId = el.dataset.device;
    config.device.ip = d?.ip || '';
    config.device.sn = d && d.id !== d.ip ? d.id : '';
    try { config = await call('save_config', { value: config }); } catch (_) { /* keep in-memory selection */ }
    navigate('home');
    addLog('sys', `已选择设备 ${deviceName()}`);
    $('device-select')?.focus();
  });
  $('refresh-devices').onclick = async () => { await loadDeviceIps(); pickDevice(); };
  $('dev-pair').onclick = () => { modal.close(); showPairing(); };
  $('dev-nlp-restore').onclick = restoreSystemNlp;
}

async function runDeviceAdb(name, label) {
  if (!guardAdb() || !requireDevice()) return;
  setAdbBusy(true);
  setStatus('device-status', `正在${label}…`, 'busy');
  try {
    await call(name, { value: config });
    setStatus('device-status', `${label}完成`, 'ok');
    toast(`${label}完成`);
  } catch (err) {
    setStatus('device-status', `${label}失败：${String(err)}`, 'error');
  } finally { setAdbBusy(false); }
}

async function restoreSystemNlp() {
  if (!config.ws.device_sn) {
    setStatus('device-status', '未读取到设备 SN，请先安装自带应用写入 WS 配置', 'error');
    return;
  }
  setStatus('device-status', '正在恢复系统 NLP…', 'busy');
  try {
    await call('nlp_restore', { value: config });
    setStatus('device-status', '系统 NLP 已恢复（白名单已移除）', 'ok');
    toast('系统 NLP 已恢复');
    addLog('sys', `白名单已移除: SN ${config.ws.device_sn}`);
  } catch (err) {
    setStatus('device-status', `恢复系统 NLP 失败：${String(err)}`, 'error');
  }
}

async function installApp() {
  if (!guardAdb() || !requireDevice()) return;
  setAdbBusy(true);
  const steps = [
    ['adb_install', { path: '' }, '安装内置应用'],
    ['adb_pair_ws', {}, '写入 WS 配置'],
    ['adb_open', {}, '打开应用']
  ];
  let ok = false;
  try {
    for (const [name, args, label] of steps) {
      setStatus('device-status', `正在${label}…`, 'busy');
      await call(name, { value: config, ...args });
      if (name === 'adb_pair_ws') config = await call('get_config');
    }
    ok = true;
    setStatus('device-status', '安装应用完成', 'ok');
    toast('安装应用完成');
    addLog('sys', '安装应用完成');
  } catch (err) {
    setStatus('device-status', `安装应用失败：${String(err)}`, 'error');
  } finally { setAdbBusy(false); }
  return ok;
}

function showAccount() {
  const a = config.account || {};
  openModal('账号', `<div class="app-name">${esc(a.nickname || '未登录')}</div><p class="signed-in-phone">${esc(maskedPhone(a.mobile))}</p>
    <div class="detail-row"><span>用户 ID <strong>${esc(a.user_id || '—')}</strong></span><span>账号状态 <strong id="accountBadge" class="badge ${a.token ? '' : 'off'}">${a.token ? '已登录' : '未登录'}</strong></span></div>
    <div class="dialog-actions">${button('退出登录', 'id="sign-out"', 'btn btn-danger')}</div>`);
  $('sign-out').onclick = signOut;
}

function showWsModal() {
  openModal('WS 服务', `<p class="hint">服务以后台子进程运行；意外退出会自动重启，关闭本软件时自动结束服务。</p>
    <div class="form-grid">
      <div class="field"><label for="wsHost">监听地址</label><input id="wsHost" class="input" value="${esc(config.ws.host || '0.0.0.0')}"></div>
      <div class="field"><label for="wsPort">监听端口</label><input id="wsPort" class="input" type="number" value="${esc(config.ws.port || 18766)}"></div>
    </div>
    <div class="config-actions">${button('保存监听配置', 'id="saveWs"', 'btn btn-primary btn-small')}${button('启动', 'id="wsStart"', 'btn btn-small')}${button('停止', 'id="wsStop"', 'btn btn-small')}${button('重启', 'id="wsRestart"', 'btn btn-small')}<span id="ws-badge" class="badge ${wsState.running ? '' : 'off'}">${wsState.running ? '运行中' : '未运行'}</span></div>
    <div class="modal-section"><h4 class="section-label">设备 SN <span class="badge">WS 身份</span></h4>
      <div class="token-row"><input id="wsSn" class="input" readonly value="${esc(config.ws.device_sn || config.device.sn || '')}">${button('复制', 'id="copySn"', 'btn btn-small')}</div></div>
    <div class="modal-section"><h4 class="section-label">已连接应用 <span id="clientCount" class="badge">${(wsState.clients || []).length}</span></h4>
      <table class="table"><thead><tr><th>客户端 ID</th><th>IP</th><th>账号</th><th>状态</th><th>最后活动</th></tr></thead><tbody id="ws-clients">${clientRows()}</tbody></table></div>`, true);
  $('saveWs').onclick = async () => {
    config.ws.host = $('wsHost').value.trim() || '0.0.0.0';
    config.ws.port = Number($('wsPort').value) || 18766;
    config = await call('save_config', { value: config });
    wsState = { ...wsState, ...(await call('ws_status')) };
    refreshWsModal();
    toast('监听配置已保存');
  };
  ['wsStart', 'wsStop', 'wsRestart'].forEach(id => $(id).onclick = async () => {
    const name = { wsStart: 'ws_start', wsStop: 'ws_stop', wsRestart: 'ws_restart' }[id];
    wsState = { ...wsState, ...(await call(name)) };
    refreshWsModal();
  });
  $('copySn').onclick = async () => { await copyToClipboard($('wsSn').value); toast('设备 SN 已复制'); };
}

function refreshWsModal() {
  const badge = $('ws-badge');
  if (badge) { badge.textContent = wsState.running ? '运行中' : '未运行'; badge.className = `badge ${wsState.running ? '' : 'off'}`; }
  const count = $('clientCount');
  if (count) count.textContent = String((wsState.clients || []).length);
  const clients = $('ws-clients');
  if (clients) clients.innerHTML = clientRows();
  const deviceBadge = $('device-ws-badge');
  if (deviceBadge) { deviceBadge.textContent = wsState.running ? 'WS 运行中' : 'WS 未运行'; deviceBadge.className = `badge ${wsState.running ? '' : 'off'}`; }
  const sn = $('wsSn');
  if (sn && sn.readOnly) sn.value = config.ws.device_sn || config.device.sn || '';
  refreshDeviceMeta();
}

function showLogs() {
  openModal('完整日志', `<div id="all-logs" class="log-list">${logItems()}</div><div class="dialog-actions">${button('清空', 'id="clearLogs"', 'btn btn-small')}</div>`, true);
  $('clearLogs').onclick = () => { logs = []; refreshLog(); };
}

/* ---------- events ---------- */

function handleWsEvent(payload) {
  switch (payload.type) {
    case 'status':
      wsState.running = payload.status === 'running';
      wsState.clients = payload.clients || [];
      refreshWsModal();
      break;
    case 'client':
      if (payload.event === 'connected') addLog('sys', `客户端 ${payload.client.id} 连接自 ${payload.client.ip}`);
      if (payload.event === 'authenticated') addLog('sys', `客户端 ${payload.client.id} 认证成功${payload.client.account ? `，账号 ${payload.client.account}` : ''}`);
      if (payload.event === 'disconnected') addLog('sys', `客户端 ${payload.client.id} 已断开`);
      refreshWsModal();
      break;
    case 'message': {
      if (typeof payload.raw === 'string') {
        addLog(payload.direction === 'in' ? 'in' : 'out', `[${payload.clientId}] ${payload.direction === 'in' ? '应用 → PC' : 'PC → 应用'} ${payload.raw}`);
        break;
      }
      const p = payload.payload || {};
      addLog(payload.direction === 'in' ? 'in' : 'out', `[${payload.clientId}] ${payload.direction === 'in' ? '收到' : '回复'} ${p.backend || ''} ${p.request_id || ''}: ${p.text || ''}`);
      break;
    }
    case 'log':
      addLog(payload.level === 'error' ? 'err' : 'sys', payload.text);
      break;
    case 'supervisor':
      addLog('sys', `[守护] ${payload.text}`);
      break;
    default:
      break;
  }
}

async function init() {
  config = await call('get_config');
  config.account = config.account || { user_id: '', token: '', mobile: '', nickname: '' };
  await loadAgents();
  wsState = await call('ws_status');
  await listen('ws-event', ({ payload }) => handleWsEvent(payload));
  await listen('adb-progress', ({ payload }) => {
    const text = String(payload);
    addLog(text.includes('[错误]') || text.includes('[失败]') ? 'err' : 'sys', text);
    const flow = currentFlow();
    if (flow.running && state.page === 'home') { flow.detail = text; refreshFlow(); }
  });
  addLog('sys', 'Alien 已启动，WS 服务由守护进程管理');
  if (!config.account?.token) {
    loginView();
    $('phone')?.focus();
  } else {
    await loadDeviceIps(true);
    navigate('home');
  }
}

init();
