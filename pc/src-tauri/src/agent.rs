use crate::cdp::Cdp;
use crate::config;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tokio::time::sleep;

const MAX_SCRIPT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSelectors {
    pub ready: String,
    pub composer: String,
    pub send_button: String,
    pub reply: String,
    pub focus: String,
    pub agent: String,
    pub completion_marker: String,
    pub placeholder_regex: String,
}
impl Default for AgentSelectors {
    fn default() -> Self {
        Self {
            ready: String::new(),
            composer: String::new(),
            send_button: String::new(),
            reply: String::new(),
            focus: String::new(),
            agent: String::new(),
            completion_marker: String::new(),
            placeholder_regex: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentLaunch {
    pub app_path: String,
    pub cdp_port: u16,
    pub args: Vec<String>,
    pub target_url_contains: String,
    pub process_marker: String,
    pub managed_launch: bool,
}
impl Default for AgentLaunch {
    fn default() -> Self {
        Self {
            app_path: String::new(),
            cdp_port: 9222,
            args: vec!["--remote-debugging-port={port}".into()],
            target_url_contains: String::new(),
            process_marker: String::new(),
            managed_launch: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentPoll {
    pub interval_ms: u64,
    pub stable_ticks: u32,
    pub timeout_ms: u64,
}
impl Default for AgentPoll {
    fn default() -> Self {
        Self { interval_ms: 500, stable_ticks: 4, timeout_ms: 120_000 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentProfile {
    pub id: String,
    pub display_name: String,
    pub enabled: bool,
    pub ui_agent: String,
    pub input_mode: String,
    pub launch: AgentLaunch,
    pub selectors: AgentSelectors,
    pub poll: AgentPoll,
    pub script: String,
    pub script_hash: String,
}
impl Default for AgentProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            display_name: String::new(),
            enabled: true,
            ui_agent: "llm".into(),
            input_mode: "dom".into(),
            launch: AgentLaunch::default(),
            selectors: AgentSelectors::default(),
            poll: AgentPoll::default(),
            script: String::new(),
            script_hash: String::new(),
        }
    }
}

struct Registry {
    profiles: Vec<AgentProfile>,
}

/// Built-in descriptors ship with macOS `/Applications/...` app paths and a
/// macOS-style `process_marker`. Those are meaningless on Windows, where the
/// desktop apps install to per-user locations; blank them so the console asks
/// the user to pick the actual `.exe`. Keep the descriptor files untouched so
/// the embedded `script_hash` stays valid.
fn normalize_for_platform(profile: &mut AgentProfile) {
    if cfg!(target_os = "windows") {
        if profile.launch.app_path.starts_with("/Applications/") {
            profile.launch.app_path.clear();
        }
        profile.launch.process_marker.clear();
    }
}

impl Registry {
    fn load() -> Result<Self, String> {
        // Fresh install: drop the shipped Qoder CN / WorkBuddy adapters into
        // the config dir. A missing/failed install must not break chat.
        let _ = install_builtin_agents();
        let mut map: HashMap<String, AgentProfile> = HashMap::new();
        let dir = agents_dir();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                if path.file_name().and_then(|s| s.to_str()).unwrap_or("").starts_with('.') {
                    continue;
                }
                let text = match std::fs::read_to_string(&path) {
                    Ok(text) => text,
                    Err(_) => continue,
                };
                let mut profile: AgentProfile = match serde_json::from_str(&text) {
                    Ok(profile) => profile,
                    Err(_) => continue,
                };
                normalize_for_platform(&mut profile);
                if validate_id(&profile.id).is_err() || profile.id == "llm" {
                    continue;
                }
                if !profile.enabled {
                    continue;
                }
                if let Ok(script) = read_script(&profile) {
                    profile.script_hash = script_hash(&script);
                } else {
                    continue;
                }
                map.insert(profile.id.clone(), profile);
            }
        }
        let mut profiles: Vec<AgentProfile> = map.into_values().collect();
        profiles.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(Self { profiles })
    }

    fn get(&self, id: &str) -> Option<&AgentProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }
}

fn agents_dir() -> PathBuf {
    config::config_dir().join("agents")
}

/// Verified Qoder CN / WorkBuddy / Codex adapters shipped inside the App, so a
/// fresh install works without downloading the skill or creating an Agent by hand.
/// CDP ports must stay distinct: Qoder CN 9223, WorkBuddy 9224, ChatGPT 9226.
const BUILTIN_AGENTS: [(&str, &str, &str); 3] = [
    (
        "qoder",
        include_str!("../resources/agents/qoder.json"),
        include_str!("../resources/agents/qoder.js"),
    ),
    (
        "workbuddy",
        include_str!("../resources/agents/workbuddy.json"),
        include_str!("../resources/agents/workbuddy.js"),
    ),
    (
        "codex",
        include_str!("../resources/agents/codex.json"),
        include_str!("../resources/agents/codex.js"),
    ),
];
const BUILTIN_MARKER: &str = ".builtin-v2";

pub fn is_builtin(id: &str) -> bool {
    BUILTIN_AGENTS.iter().any(|(builtin, _, _)| *builtin == id)
}

/// Atomic write (temp file + rename) so the App and the ws-worker process can
/// both install without ever observing a half-written descriptor/script.
fn install_file(path: &Path, content: &str, force: bool) -> Result<bool, String> {
    if path.exists() && !force {
        return Ok(false);
    }
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("builtin");
    let tmp = path.with_file_name(format!(".{}.tmp-{}", name, std::process::id()));
    std::fs::write(&tmp, content).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Runs once per install (marker file). Never overwrites files the user or the
/// skill changed; deleting a built-in Agent therefore stays permanent.
pub fn install_builtin_agents() -> Result<(), String> {
    let dir = agents_dir();
    if dir.join(BUILTIN_MARKER).exists() {
        return Ok(());
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for (id, descriptor, script) in BUILTIN_AGENTS {
        install_file(&dir.join(format!("{}.json", id)), descriptor, false)?;
        install_file(&dir.join(format!("{}.js", id)), script, false)?;
    }
    std::fs::write(dir.join(BUILTIN_MARKER), "1").map_err(|e| e.to_string())?;
    Ok(())
}

/// Explicit user action from the console: restore the shipped adapters and
/// overwrite any same-named local configuration.
pub fn restore_builtin_agents() -> Result<Value, String> {
    let dir = agents_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut restored = Vec::new();
    for (id, descriptor, script) in BUILTIN_AGENTS {
        install_file(&dir.join(format!("{}.json", id)), descriptor, true)?;
        install_file(&dir.join(format!("{}.js", id)), script, true)?;
        restored.push(id);
    }
    std::fs::write(dir.join(BUILTIN_MARKER), "1").map_err(|e| e.to_string())?;
    Ok(json!({ "restored": restored }))
}

fn js_lit(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into())
}

fn script_hash(text: &str) -> String {
    // Local trust fingerprint, not a cryptographic signature.
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", hash)
}

fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 48
        || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("Agent ID 只允许字母、数字、-、_，且长度不超过 48".into());
    }
    Ok(())
}

fn resolve_script_path(profile: &AgentProfile) -> Result<PathBuf, String> {
    let rel = if profile.script.trim().is_empty() {
        format!("agents/{}.js", profile.id)
    } else {
        profile.script.trim().to_string()
    };
    let root = agents_dir();
    let path = config::config_dir().join(&rel);
    if !path.starts_with(&root) {
        return Err("脚本路径必须位于 agents/ 目录内".into());
    }
    Ok(path)
}

fn read_script(profile: &AgentProfile) -> Result<String, String> {
    let path = resolve_script_path(profile)?;
    std::fs::read_to_string(&path).map_err(|e| format!("读取 JS 适配脚本失败: {}", e))
}

const AGENT_TEMPLATE: &str = include_str!("../../agent-contract/adapter.template.js");

/// Empty selectors would become `document.querySelector("")` in the generated
/// script and throw in the target page. Reject them here with an actionable
/// message instead of letting CDP report a bare "Uncaught".
/// Advanced DOM/poll settings are no longer exposed in the console: they are
/// discovered by the skill and baked into its generated JS/descriptor. These
/// defaults are only used for an Agent created before the skill has run.
fn default_selectors() -> AgentSelectors {
    let editable = "[role=\"textbox\"][contenteditable=\"true\"], [contenteditable=\"true\"]";
    AgentSelectors {
        ready: editable.into(),
        composer: editable.into(),
        focus: editable.into(),
        send_button: "button[aria-label*=\"发送\"], button[type=\"submit\"]".into(),
        reply: "[class*=\"markdown\"], [class*=\"message-content\"], article".into(),
        ..AgentSelectors::default()
    }
}

fn validate_selectors(profile: &AgentProfile) -> Result<(), String> {
    let s = &profile.selectors;
    let mut missing = Vec::new();
    if s.ready.trim().is_empty() {
        missing.push("Ready 选择器");
    }
    if s.reply.trim().is_empty() {
        missing.push("回复内容选择器");
    }
    if profile.input_mode == "key_events" {
        if s.focus.trim().is_empty() {
            missing.push("Composer/Focus 选择器");
        }
    } else {
        if s.composer.trim().is_empty() {
            missing.push("Composer 选择器");
        }
        if s.send_button.trim().is_empty() {
            missing.push("发送按钮选择器");
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("缺少必需选择器：{}，请用 skill 重新生成 JS", missing.join("、")))
    }
}

fn generate_js_for(profile: &AgentProfile) -> Result<String, String> {
    validate_id(&profile.id)?;
    validate_selectors(profile)?;
    let s = &profile.selectors;
    let scope = if s.agent.trim().is_empty() {
        "document".to_string()
    } else {
        format!(
            "Array.from(document.querySelectorAll({})).filter(e => !e.closest('[role=\"textbox\"]')).pop()",
            js_lit(&s.agent)
        )
    };
    let placeholder = if s.placeholder_regex.trim().is_empty() {
        "null".to_string()
    } else {
        format!("new RegExp({})", js_lit(&s.placeholder_regex))
    };
    let completion = if s.completion_marker.trim().is_empty() { "false" } else { "true" };
    let script = AGENT_TEMPLATE
        .replace("__ID__", &js_lit(&profile.id))
        .replace("__PLACEHOLDER__", &placeholder)
        .replace("__READY__", &js_lit(&s.ready))
        .replace("__SCOPE__", &scope)
        .replace("__COMPLETION__", completion)
        .replace("__COMPLETION_MARKER__", &js_lit(&s.completion_marker))
        .replace("__REPLY__", &js_lit(&s.reply))
        .replace("__FOCUS__", &js_lit(&s.focus))
        .replace("__COMPOSER__", &js_lit(&s.composer))
        .replace("__SEND_BUTTON__", &js_lit(&s.send_button));
    validate_script(&script, profile)?;
    Ok(script)
}

fn validate_script(script: &str, profile: &AgentProfile) -> Result<(), String> {
    if script.len() > MAX_SCRIPT_BYTES {
        return Err("JS 适配脚本超过 64 KB".into());
    }
    // Static denylist tokens only. No eval is executed here; CDP Runtime.evaluate
    // is the intentional, local adapter channel for the generated page script.
    for banned in [
        "import(", "require(", "fetch(", "XMLHttpRequest", "WebSocket(",
        "eval", "Function(", "process.", "child_process", "setTimeout(",
    ] {
        if script.contains(banned) {
            return Err(format!("JS 适配脚本包含禁用调用: {}", banned));
        }
    }
    for required in ["globalThis.RokidAgents", "schema", "probe", "waitReady", "readReply"] {
        if !script.contains(required) {
            return Err(format!("JS 适配脚本缺少 {}", required));
        }
    }
    let required_fn = if profile.input_mode == "key_events" { "focus" } else { "send" };
    if !script.contains(required_fn) {
        return Err(format!("JS 适配脚本缺少 {}", required_fn));
    }
    Ok(())
}

pub fn generate_agent_js(payload: &Value) -> Result<String, String> {
    let profile: AgentProfile = serde_json::from_value(payload.clone()).map_err(|e| e.to_string())?;
    generate_js_for(&profile)
}

/// The console only submits basic fields. Advanced selectors, polling and the
/// JS adapter itself belong to the skill, so saving an Agent must preserve
/// whatever the skill already wrote instead of overwriting it with defaults.
pub fn save_agent(payload: &Value) -> Result<Value, String> {
    let id = payload["id"].as_str().unwrap_or("").trim().to_string();
    validate_id(&id)?;
    let dir = agents_dir();
    let js_path = dir.join(format!("{}.js", id));
    let json_path = dir.join(format!("{}.json", id));
    let mut profile: AgentProfile = std::fs::read_to_string(&json_path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| {
            let mut p = AgentProfile::default();
            p.selectors = default_selectors();
            p
        });
    profile.id = id.clone();

    // Only fields explicitly present are applied; absent advanced sections
    // stay exactly as the skill generated them.
    if let Some(v) = payload.get("display_name").and_then(Value::as_str) {
        profile.display_name = v.to_string();
    }
    if let Some(v) = payload.get("ui_agent").and_then(Value::as_str) {
        profile.ui_agent = v.to_string();
    }
    if let Some(v) = payload.get("input_mode").and_then(Value::as_str) {
        profile.input_mode = v.to_string();
    }
    if let Some(v) = payload.get("enabled").and_then(Value::as_bool) {
        profile.enabled = v;
    }
    if let Some(launch) = payload.get("launch") {
        if let Some(v) = launch.get("app_path").and_then(Value::as_str) {
            profile.launch.app_path = v.to_string();
        }
        if let Some(v) = launch.get("cdp_port").and_then(Value::as_u64) {
            if v > 0 && v <= u16::MAX as u64 {
                profile.launch.cdp_port = v as u16;
            }
        }
        if let Some(v) = launch.get("target_url_contains").and_then(Value::as_str) {
            profile.launch.target_url_contains = v.to_string();
        }
        if let Some(v) = launch.get("process_marker").and_then(Value::as_str) {
            profile.launch.process_marker = v.to_string();
        }
        if let Some(v) = launch.get("managed_launch").and_then(Value::as_bool) {
            profile.launch.managed_launch = v;
        }
        if let Some(v) = launch.get("args").and_then(Value::as_array) {
            profile.launch.args = v.iter().filter_map(Value::as_str).map(str::to_string).collect();
        }
    }
    if let Some(section) = payload.get("selectors") {
        profile.selectors = serde_json::from_value(section.clone()).map_err(|e| e.to_string())?;
    }
    if let Some(section) = payload.get("poll") {
        profile.poll = serde_json::from_value(section.clone()).map_err(|e| e.to_string())?;
    }
    if !matches!(profile.ui_agent.as_str(), "llm" | "qoder" | "workbuddy") {
        return Err("ui_agent 只能是 llm / qoder / workbuddy".into());
    }
    if !matches!(profile.input_mode.as_str(), "dom" | "key_events" | "hybrid") {
        return Err("input_mode 只能是 dom / key_events / hybrid".into());
    }
    if profile.launch.cdp_port == 0 {
        return Err("CDP 端口不能为 0".into());
    }

    let pasted = payload
        .get("script_text")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_string);
    let existing_js = std::fs::read_to_string(&js_path).ok().filter(|text| !text.trim().is_empty());
    let script = match pasted.or(existing_js) {
        Some(text) => text,
        None => generate_js_for(&profile)?,
    };
    validate_script(&script, &profile)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(&js_path, &script).map_err(|e| e.to_string())?;
    profile.script = format!("agents/{}.js", id);
    profile.script_hash = script_hash(&script);
    let text = serde_json::to_string_pretty(&profile).map_err(|e| e.to_string())?;
    std::fs::write(&json_path, text).map_err(|e| e.to_string())?;
    Ok(serde_json::to_value(&profile).unwrap_or(Value::Null))
}

pub fn delete_agent(id: &str) -> Result<Value, String> {
    validate_id(id)?;
    if id == "llm" {
        return Err("llm 是语言模型后端，不能作为 Agent 删除".into());
    }
    let dir = agents_dir();
    let _ = std::fs::remove_file(dir.join(format!("{}.json", id)));
    let _ = std::fs::remove_file(dir.join(format!("{}.js", id)));
    Ok(json!({ "deleted": id }))
}

pub fn list_agents() -> Vec<Value> {
    let registry = match Registry::load() {
        Ok(registry) => registry,
        Err(_) => return Vec::new(),
    };
    registry
        .profiles
        .iter()
        .filter_map(|p| {
            let mut value = serde_json::to_value(p).ok()?;
            let path = resolve_script_path(p).ok();
            let script = path.as_ref().and_then(|path| std::fs::read_to_string(path).ok());
            value["builtin"] = json!(is_builtin(&p.id));
            value["script_path"] = json!(path.as_ref().map(|p| p.to_string_lossy().to_string()));
            value["script_exists"] = json!(script.is_some());
            value["script_text"] = json!(script.unwrap_or_default());
            Some(value)
        })
        .collect()
}

fn launch_state(app_path: &str, ready: bool, running: bool) -> &'static str {
    if app_path.is_empty() {
        "need_app_path"
    } else if ready && running {
        "cdp_ready"
    } else if ready {
        // Another app owns this CDP port; must not be mistaken for ours.
        "port_occupied"
    } else if running {
        "app_running_no_cdp"
    } else {
        "not_running"
    }
}

/// Wire-compatible backend value for Android `backend_changed`.
pub async fn launch_status(payload: &Value) -> Result<Value, String> {
    let profile = profile_from_payload(payload)?;
    let ready = cdp_ready(profile.launch.cdp_port).await;
    let running = process_running(&profile.launch.process_marker)
        || process_running(&app_process_marker(&profile.launch.app_path));
    let app_path = profile.launch.app_path.trim();
    let status = launch_state(app_path, ready, running);
    Ok(json!({
        "status": status,
        "cdp_ready": ready,
        "app_running": running,
        "port": profile.launch.cdp_port,
        "app_path": app_path,
        "message": match status {
            "cdp_ready" => "调试端口已就绪",
            "need_app_path" => "请先选择或填写应用路径",
            "port_occupied" => "该端口已被其他程序占用，目标应用未运行；建议更换 CDP 端口",
            "app_running_no_cdp" => "应用正在运行，但未开启调试端口；需要退出后以调试模式重启",
            _ => "应用未运行，可直接以调试模式启动"
        }
    }))
}

fn profile_from_payload(payload: &Value) -> Result<AgentProfile, String> {
    serde_json::from_value(payload.clone()).map_err(|e| format!("Agent 配置无效: {}", e))
}

fn app_process_marker(app_path: &str) -> String {
    let trimmed = app_path.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() { return String::new(); }
    Path::new(trimmed)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(trimmed)
        .to_string()
}

/// Windows `tasklist` reports the executable name (e.g. `WorkBuddy.exe`). Use
/// the marker's file name, and append `.exe` when the configured marker has no
/// extension so a bare `WorkBuddy` still matches.
fn windows_image_name(marker: &str) -> String {
    let base = app_process_marker(marker);
    if base.is_empty() { return String::new(); }
    if base.to_ascii_lowercase().ends_with(".exe") { base } else { format!("{}.exe", base) }
}

/// Parse the PID column from `tasklist /FO CSV /NH` output. The first CSV
/// field is the quoted image name, the second the quoted PID.
fn tasklist_pids(output: &std::process::Output, image: &str) -> Vec<String> {
    let mut pids = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let line = line.trim();
        let name = line.split(',').next().unwrap_or("").trim().trim_matches('"');
        if !name.eq_ignore_ascii_case(image) { continue; }
        let pid = line.split(',').nth(1).unwrap_or("").trim().trim_matches('"');
        if !pid.is_empty() { pids.push(pid.to_string()); }
    }
    pids
}

fn terminate_processes(marker: &str) -> Vec<String> {
    if marker.trim().is_empty() { return Vec::new(); }
    let self_pid = std::process::id().to_string();

    if cfg!(target_os = "windows") {
        let image = windows_image_name(marker);
        if image.is_empty() { return Vec::new(); }
        let Ok(output) = Command::new("tasklist")
            .args(["/FI", &format!("IMAGENAME eq {}", image), "/FO", "CSV", "/NH"])
            .output()
        else { return Vec::new(); };
        let pids: Vec<String> = tasklist_pids(&output, &image)
            .into_iter().filter(|pid| pid != &self_pid).collect();
        for pid in &pids {
            let _ = Command::new("taskkill").args(["/PID", pid, "/F", "/T"]).status();
        }
        return pids;
    }

    if !cfg!(target_os = "macos") { return Vec::new(); }
    let output = Command::new("pgrep").args(["-fl", marker]).output();
    let Ok(output) = output else { return Vec::new(); };
    let mut pids = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let pid = line.split_whitespace().next().unwrap_or("");
        if pid.is_empty() || pid == &self_pid { continue; }
        pids.push(pid.to_string());
    }
    for pid in &pids {
        let _ = Command::new("kill").arg(pid).status();
    }
    if !pids.is_empty() {
        std::thread::sleep(Duration::from_millis(800));
        for pid in &pids {
            let still = Command::new("kill").arg("-0").arg(pid).status()
                .map(|s| s.success()).unwrap_or(false);
            if still {
                let _ = Command::new("kill").arg("-9").arg(pid).status();
            }
        }
    }
    pids
}

pub async fn launch_agent(payload: &Value, restart: bool, prompt: Option<&str>) -> Result<Value, String> {
    let profile = profile_from_payload(payload)?;
    let port = profile.launch.cdp_port;
    let app = profile.launch.app_path.trim();
    if app.is_empty() {
        return Err("请先选择或填写应用路径".into());
    }
    let marker = if profile.launch.process_marker.trim().is_empty() {
        app_process_marker(app)
    } else {
        profile.launch.process_marker.clone()
    };
    let running = process_running(&profile.launch.process_marker) || process_running(&marker);
    let ready = cdp_ready(port).await;
    // A CDP port belonging to another app is NOT a reason to skip launching.
    if running && ready {
        let delivered = deliver_prompt(port, prompt).await;
        return Ok(json!({
            "status": "cdp_ready", "port": port,
            "prompt_delivered": delivered,
            "message": if delivered { "调试端口已就绪，提示词已填入输入框" } else { "调试端口已就绪" }
        }));
    }
    let port_conflict = !running && ready;
    if running {
        if !restart {
            return Err("应用已运行但未开启调试端口；请确认后重启".into());
        }
        terminate_processes(&marker);
    }
    let port_ready = launch_app(&profile).await?;
    // Never inject the prompt into a foreign app that happens to own the port.
    let delivered = if port_conflict { false } else { deliver_prompt(port_ready, prompt).await };
    Ok(json!({
        "status": "cdp_ready",
        "port": port_ready,
        "restarted": running,
        "port_conflict": port_conflict,
        "prompt_delivered": delivered,
        "message": if port_conflict {
            format!("已启动应用，但端口 {} 原先已被其他程序占用，请确认 CDP 归属或更换端口", port)
        } else if running { "已重启应用并开启调试端口".into() } else { "已启动应用并开启调试端口".into() }
    }))
}

/// Always launch the target app (unlike `ensure_running`, which may reuse an
/// already-reachable CDP port without checking who owns it).
async fn launch_app(profile: &AgentProfile) -> Result<u16, String> {
    let port = profile.launch.cdp_port;
    if !profile.launch.managed_launch {
        return Err(format!("{} 未启用托管启动，请手动带调试端口启动", profile.display_name));
    }
    let app = profile.launch.app_path.trim();
    if cfg!(target_os = "macos") {
        let mut cmd = Command::new("open");
        cmd.arg("-a").arg(app).arg("--args");
        for arg in &profile.launch.args {
            cmd.arg(arg.replace("{port}", &port.to_string()));
        }
        let output = cmd.output().map_err(|e| format!("启动 {} 失败: {}", profile.display_name, e))?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(format!(
                "启动 {} 失败: {}",
                profile.display_name,
                if detail.is_empty() { "系统拒绝启动应用".into() } else { detail }
            ));
        }
    } else if cfg!(target_os = "windows") {
        // On Windows `app_path` is the full path to the .exe (the file picker
        // collects it). Launch it directly with the CDP args. Detach the child
        // so it keeps running after this command returns; drop the handle to
        // avoid leaking a zombie. Detect early spawn failure via stderr drain
        // below; a GUI app that stays alive is the success path.
        let mut cmd = Command::new(app);
        for arg in &profile.launch.args {
            cmd.arg(arg.replace("{port}", &port.to_string()));
        }
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
            cmd.creation_flags(0x0000_0008 | 0x0000_0200);
        }
        cmd.spawn()
            .map_err(|e| format!("启动 {} 失败: {}", profile.display_name, e))?;
    } else {
        return Err("当前平台暂不支持自动启动，请手动带 --remote-debugging-port 启动".into());
    }
    for _ in 0..40 {
        sleep(Duration::from_millis(500)).await;
        if cdp_ready(port).await {
            return Ok(port);
        }
    }
    Err(format!(
        "{} 已启动，但 20 秒内未暴露 CDP 端口 {}；若该端口被其他应用占用请换一个端口",
        profile.display_name, port
    ))
}

/// Best effort: put the short prompt into whatever input currently has focus
/// via CDP `Input.insertText`, without pressing Enter (no message is sent).
/// It works for Electron apps whose composer is focused on launch, but cannot
/// target an arbitrary app's skill folder or force it to run the skill.
async fn deliver_prompt(port: u16, prompt: Option<&str>) -> bool {
    let Some(text) = prompt.map(str::trim).filter(|text| !text.is_empty()) else {
        return false;
    };
    let Ok(mut cdp) = Cdp::connect_matching(port, "").await else {
        return false;
    };
    let _ = cdp.call("Page.bringToFront", json!({})).await;
    cdp.call("Input.insertText", json!({ "text": text })).await.is_ok()
}

pub fn ui_backend(selected: &str) -> String {
    if selected.is_empty() || selected == "llm" {
        return "llm".into();
    }
    match Registry::load().ok().and_then(|r| r.get(selected).map(|p| p.ui_agent.clone())) {
        Some(v) if matches!(v.as_str(), "llm" | "qoder" | "workbuddy") => v,
        _ => "llm".into(),
    }
}

async fn cdp_ready(port: u16) -> bool {
    match reqwest::get(format!("http://127.0.0.1:{}/json/version", port)).await {
        Ok(response) => response.status().is_success(),
        Err(_) => false,
    }
}

fn process_running(marker: &str) -> bool {
    if marker.trim().is_empty() { return false; }

    if cfg!(target_os = "windows") {
        let image = windows_image_name(marker);
        if image.is_empty() { return false; }
        return Command::new("tasklist")
            .args(["/FI", &format!("IMAGENAME eq {}", image), "/FO", "CSV", "/NH"])
            .output()
            .map(|out| !tasklist_pids(&out, &image).is_empty())
            .unwrap_or(false);
    }

    if !cfg!(target_os = "macos") { return false; }
    Command::new("pgrep")
        .args(["-fl", marker])
        .output()
        .map(|out| out.status.success() && !out.stdout.is_empty())
        .unwrap_or(false)
}

async fn ensure_running(profile: &AgentProfile) -> Result<u16, String> {
    let port = profile.launch.cdp_port;
    if cdp_ready(port).await {
        return Ok(port);
    }
    if process_running(&profile.launch.process_marker) {
        return Err(format!(
            "{} 已运行但没有 CDP 端口 {}。请先退出应用，PC 会用调试端口重新拉起它。",
            profile.display_name, port
        ));
    }
    if profile.launch.app_path.trim().is_empty() {
        return Err(format!("请配置 {} 应用路径", profile.display_name));
    }
    launch_app(profile).await
}

fn agent_expr(id: &str, method: &str, arg: Option<&str>) -> String {
    let arg = arg.map(js_lit).unwrap_or_default();
    format!("globalThis.RokidAgents[{}].{}({})", js_lit(id), method, arg)
}

async fn call_agent(cdp: &mut Cdp, id: &str, method: &str, arg: Option<&str>) -> Result<Value, String> {
    cdp.evaluate(&agent_expr(id, method, arg)).await
}

async fn read_reply(cdp: &mut Cdp, id: &str) -> Result<String, String> {
    Ok(call_agent(cdp, id, "readReply", None)
        .await?
        .as_str()
        .unwrap_or("")
        .to_string())
}

async fn inject(cdp: &mut Cdp, profile: &AgentProfile) -> Result<(), String> {
    // Selectors only constrain generated scripts; a pasted JS adapter may
    // implement its own DOM logic. Static script validation still applies.
    let script = read_script(profile)?;
    validate_script(&script, profile)?;
    let result = cdp.evaluate(&script).await?;
    if result["id"].as_str() != Some(profile.id.as_str()) {
        return Err("JS 适配脚本注入后身份不一致".into());
    }
    Ok(())
}

async fn connect(profile: &AgentProfile) -> Result<Cdp, String> {
    let port = ensure_running(profile).await?;
    let mut cdp = Cdp::connect_matching(port, &profile.launch.target_url_contains).await?;
    let _ = cdp.call("Page.bringToFront", json!({})).await;
    inject(&mut cdp, profile).await?;
    let probe = call_agent(&mut cdp, &profile.id, "probe", None).await?;
    if probe["available"].as_bool() != Some(true) {
        let reason = probe["reason"].as_str().unwrap_or("agent_unavailable");
        return Err(format!("{} 不可用: {}", profile.display_name, reason));
    }
    Ok(cdp)
}

async fn select_all(cdp: &mut Cdp) -> Result<(), String> {
    let modifier = if cfg!(target_os = "macos") { 4 } else { 2 };
    cdp.call("Input.dispatchKeyEvent", json!({
        "type": "keyDown", "modifiers": modifier, "key": "a", "code": "KeyA",
        "windowsVirtualKeyCode": 65, "nativeVirtualKeyCode": 65, "text": "a"
    })).await?;
    cdp.call("Input.dispatchKeyEvent", json!({
        "type": "keyUp", "modifiers": modifier, "key": "a", "code": "KeyA",
        "windowsVirtualKeyCode": 65, "nativeVirtualKeyCode": 65
    })).await?;
    Ok(())
}

async fn type_text(cdp: &mut Cdp, text: &str) -> Result<(), String> {
    for ch in text.chars() {
        if ch == '\n' {
            cdp.call("Input.dispatchKeyEvent", json!({
                "type": "keyDown", "modifiers": 8, "key": "Enter", "code": "Enter",
                "windowsVirtualKeyCode": 13, "nativeVirtualKeyCode": 13, "text": "\r"
            })).await?;
            cdp.call("Input.dispatchKeyEvent", json!({
                "type": "keyUp", "modifiers": 8, "key": "Enter", "code": "Enter",
                "windowsVirtualKeyCode": 13, "nativeVirtualKeyCode": 13
            })).await?;
            continue;
        }
        let key = ch.to_string();
        let (vk, code) = if ch.is_ascii_alphanumeric() {
            let upper = ch.to_ascii_uppercase();
            (upper as u32, format!("Key{}", upper))
        } else if ch == ' ' {
            (32, "Space".to_string())
        } else {
            (0, "Unidentified".to_string())
        };
        cdp.call("Input.dispatchKeyEvent", json!({
            "type": "keyDown", "key": &key, "code": &code,
            "windowsVirtualKeyCode": vk, "nativeVirtualKeyCode": vk,
            "text": &key, "unmodifiedText": &key
        })).await?;
        cdp.call("Input.dispatchKeyEvent", json!({
            "type": "keyUp", "key": &key, "code": &code,
            "windowsVirtualKeyCode": vk, "nativeVirtualKeyCode": vk
        })).await?;
    }
    Ok(())
}

async fn submit(cdp: &mut Cdp) -> Result<(), String> {
    cdp.call("Input.dispatchKeyEvent", json!({
        "type": "keyDown", "key": "Enter", "code": "Enter",
        "windowsVirtualKeyCode": 13, "nativeVirtualKeyCode": 13, "text": "\r"
    })).await?;
    cdp.call("Input.dispatchKeyEvent", json!({
        "type": "keyUp", "key": "Enter", "code": "Enter",
        "windowsVirtualKeyCode": 13, "nativeVirtualKeyCode": 13
    })).await?;
    Ok(())
}

pub async fn chat<F>(id: &str, text: &str, mut on_delta: F) -> Result<String, String>
where
    F: FnMut(&str),
{
    let registry = Registry::load()?;
    let profile = registry.get(id).ok_or_else(|| format!("未找到 Agent: {}", id))?.clone();
    let mut cdp = connect(&profile).await?;
    let interval = profile.poll.interval_ms.max(100);
    let ticks = (profile.poll.timeout_ms / interval).max(1);

    for _ in 0..20 {
        if call_agent(&mut cdp, id, "waitReady", None).await?.as_bool() == Some(true) {
            break;
        }
        sleep(Duration::from_millis(interval)).await;
    }
    let before = read_reply(&mut cdp, id).await?;

    match profile.input_mode.as_str() {
        "key_events" => {
            if call_agent(&mut cdp, id, "focus", None).await?.as_bool() != Some(true) {
                return Err(format!("{} 未找到输入框", profile.display_name));
            }
            select_all(&mut cdp).await?;
            type_text(&mut cdp, text).await?;
            sleep(Duration::from_millis(100)).await;
            submit(&mut cdp).await?;
        }
        "hybrid" => return Err("hybrid 输入模式尚未实现".into()),
        _ => {
            let mut status = String::new();
            for _ in 0..20 {
                status = call_agent(&mut cdp, id, "send", Some(text))
                    .await?
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                if status != "SEND_DISABLED" {
                    break;
                }
                sleep(Duration::from_millis(250)).await;
            }
            if status != "OK" {
                return Err(format!("无法向 {} 提交消息: {}", profile.display_name, status));
            }
        }
    }

    let mut full = String::new();
    let mut seen_new = false;
    let mut stable = 0;
    let stable_needed = profile.poll.stable_ticks.max(1);
    for _ in 0..ticks {
        sleep(Duration::from_millis(interval)).await;
        let current = read_reply(&mut cdp, id).await?;
        if !seen_new {
            if !current.is_empty() && current != before {
                seen_new = true;
                full = current;
                on_delta(&full);
                stable = 0;
            }
            continue;
        }
        if current == full {
            stable += 1;
            if stable >= stable_needed {
                break;
            }
        } else if current.starts_with(&full) {
            let delta = &current[full.len()..];
            if !delta.is_empty() {
                on_delta(delta);
            }
            full = current;
            stable = 0;
        } else if !current.is_empty() {
            full = current;
            stable = 0;
        }
    }
    if full.is_empty() {
        let check = call_agent(&mut cdp, id, "waitReady", None).await?;
        let detail = match check.as_bool() {
            Some(false) => "页面仍在生成或 Agent 暂不可用",
            Some(true) => "页面已空闲但 readReply() 未读到新回复",
            None => "适配器未返回可识别的 waitReady 状态",
        };
        return Err(format!(
            "{} 未在超时时间内返回新回复：{}。请用 skill 的 verify --strict-reply --capability-check 检查回复提取规则",
            profile.display_name, detail
        ));
    }
    Ok(full)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe_profile(input_mode: &str) -> AgentProfile {
        let mut profile = AgentProfile::default();
        profile.id = "cursor".into();
        profile.input_mode = input_mode.into();
        profile.selectors.ready = "[role=\"textbox\"][contenteditable=\"true\"]".into();
        profile.selectors.composer = profile.selectors.ready.clone();
        profile.selectors.focus = profile.selectors.ready.clone();
        profile.selectors.send_button = "button[aria-label=\"发送消息\"]".into();
        profile.selectors.reply = "[class*=\"markdown\"]".into();
        profile
    }

    #[test]
    fn builtin_agents_are_complete_and_valid() {
        let mut ports = std::collections::HashSet::new();
        for (id, descriptor, script) in BUILTIN_AGENTS {
            let p: AgentProfile = serde_json::from_str(descriptor).expect("内置 descriptor 无法解析");
            assert_eq!(p.id, id);
            assert!(p.enabled);
            assert!(ports.insert(p.launch.cdp_port), "内置 Agent 的 CDP 端口不能重复");
            assert_eq!(p.script, format!("agents/{}.js", id));
            assert_eq!(p.script_hash, script_hash(script));
            validate_script(script, &p).expect("内置 JS 未通过静态校验");
            assert!(script.contains(&format!("const id = \"{}\";", id)));
        }
        assert_eq!(BUILTIN_AGENTS.len(), 3);
        assert_eq!(ports, [9223u16, 9224, 9226].into_iter().collect());
    }

    #[test]
    fn foreign_cdp_port_is_not_treated_as_ready() {
        let app = "/Applications/WorkBuddy.app";
        assert_eq!(launch_state(app, true, false), "port_occupied");
        assert_eq!(launch_state(app, true, true), "cdp_ready");
        assert_eq!(launch_state(app, false, false), "not_running");
        assert_eq!(launch_state(app, false, true), "app_running_no_cdp");
        assert_eq!(launch_state("", true, false), "need_app_path");
    }

    #[test]
    fn generated_scripts_pass_validation() {
        for input_mode in ["dom", "key_events"] {
            let profile = probe_profile(input_mode);
            let script = generate_js_for(&profile).expect("生成 JS 失败");
            validate_script(&script, &profile).expect("JS 校验失败");
            assert!(script.contains("globalThis.RokidAgents"));
        }
    }

    #[test]
    fn generated_reply_selector_covers_wrapped_and_direct_nodes() {
        let script = generate_js_for(&probe_profile("key_events")).expect("生成 JS 失败");
        assert!(script.contains(".closest('[role=\"textbox\"]')"));
        assert!(script.contains("const nodes = qa("));
    }

    #[test]
    fn empty_selectors_are_rejected_with_hint() {
        let mut profile = probe_profile("dom");
        profile.selectors.ready.clear();
        profile.selectors.reply.clear();
        let err = generate_js_for(&profile).expect_err("空选择器应当被拒绝");
        assert!(err.contains("缺少必需选择器"));
        assert!(err.contains("Ready 选择器"));
        assert!(err.contains("回复内容选择器"));
    }

    #[test]
    fn pasted_script_can_skip_selector_metadata() {
        let generated = generate_js_for(&probe_profile("key_events")).expect("生成测试脚本失败");
        let mut profile = AgentProfile::default();
        profile.id = "custom".into();
        profile.input_mode = "key_events".into();
        profile.selectors = AgentSelectors::default();
        validate_script(&generated, &profile).expect("粘贴脚本不应依赖选择器元数据");
    }
}

pub async fn test_agent(payload: &Value) -> Result<String, String> {
    if payload.get("launch").is_some() || payload.get("selectors").is_some() {
        save_agent(payload)?;
    }
    let id = payload["id"].as_str().unwrap_or("").trim();
    if id.is_empty() {
        return Err("请先填写 Agent ID".into());
    }
    let text = payload["text"].as_str().unwrap_or("请只回复：连接正常");
    let reply = chat(id, text, |_| {}).await?;
    let preview: String = reply.chars().take(80).collect();
    Ok(format!("{} 测试成功：{}", id, preview))
}
