mod account;
mod adb;
mod agent;
mod cdp;
mod config;
mod llm;
mod skill;
mod ws_worker;

use config::AppConfig;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, State};
use wait_timeout::ChildExt;

struct WsState {
    child: Option<Child>,
    desired: bool,
    attempts: u32,
    last_spawn_at: Option<Instant>,
}

pub struct WsManager {
    app: tauri::AppHandle,
    state: Arc<Mutex<WsState>>,
    monitoring: Arc<AtomicBool>,
}

impl WsManager {
    fn new(app: tauri::AppHandle) -> Self {
        Self {
            app,
            state: Arc::new(Mutex::new(WsState { child: None, desired: false, attempts: 0, last_spawn_at: None })),
            monitoring: Arc::new(AtomicBool::new(false)),
        }
    }

    fn emit(&self, value: Value) {
        let _ = self.app.emit("ws-event", value);
    }

    fn spawn_child(app: &tauri::AppHandle) -> Result<Child, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut child = Command::new(exe)
            .arg("--ws-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;

        if let Some(out) = child.stdout.take() {
            let a = app.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if let Ok(value) = serde_json::from_str::<Value>(&line) {
                        let _ = a.emit("ws-event", value);
                    }
                }
            });
        }
        if let Some(err) = child.stderr.take() {
            let a = app.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    let _ = a.emit("ws-event", json!({ "type": "log", "level": "error", "text": line }));
                }
            });
        }
        Ok(child)
    }

    pub fn start(&self) {
        {
            let mut st = self.state.lock().unwrap();
            st.desired = true;
        }
        self.spawn_if_needed();
        self.ensure_monitor();
    }

    fn spawn_if_needed(&self) {
        let mut st = self.state.lock().unwrap();
        if st.child.is_some() || !st.desired { return; }
        match Self::spawn_child(&self.app) {
            Ok(child) => {
                st.child = Some(child);
                st.attempts = 0;
                st.last_spawn_at = Some(Instant::now());
                self.emit(json!({ "type": "supervisor", "text": "WS 服务已启动" }));
            }
            Err(e) => self.emit(json!({ "type": "log", "level": "error", "text": format!("启动 WS 服务失败: {}", e) })),
        }
    }

    fn ensure_monitor(&self) {
        if self.monitoring.swap(true, Ordering::SeqCst) { return; }
        let state = self.state.clone();
        let app = self.app.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(2));
            let mut restart = false;
            {
                let mut st = state.lock().unwrap();
                if !st.desired { continue; }
                let exited = match st.child.as_mut() {
                    Some(child) => matches!(child.try_wait(), Ok(Some(_)) | Err(_)),
                    None => true,
                };
                if exited {
                    st.child = None;
                    let _ = app.emit("ws-event", json!({ "type": "supervisor", "text": "WS 服务进程退出，准备自动重启" }));
                    let _ = app.emit("ws-event", json!({ "type": "status", "status": "stopped", "clients": [] }));
                    restart = true;
                }
            }
            // Restart only when the child process has actually exited. A TCP
            // connect check can fail while the worker is still binding after a
            // network switch; treating that as unhealthy caused repeated
            // kill/restart loops and eventual UI stalls.
            if restart {
                let delay = {
                    let st = state.lock().unwrap();
                    Duration::from_millis((1000u64 * 2u64.pow(st.attempts.min(5))).min(30000))
                };
                {
                    let mut st = state.lock().unwrap();
                    st.attempts += 1;
                }
                std::thread::sleep(delay);
                let mut st = state.lock().unwrap();
                if !st.desired || st.child.is_some() { continue; }
                match WsManager::spawn_child(&app) {
                    Ok(child) => {
                        st.child = Some(child);
                        st.last_spawn_at = Some(Instant::now());
                        let _ = app.emit("ws-event", json!({ "type": "supervisor", "text": "WS 服务已自动重启" }));
                    }
                    Err(e) => {
                        let _ = app.emit("ws-event", json!({ "type": "log", "level": "error", "text": format!("重启 WS 服务失败: {}", e) }));
                    }
                }
            }
        });
    }

    pub fn broadcast(&self, value: &Value) {
        if let Some(child) = self.state.lock().unwrap().child.as_mut() {
            if let Some(stdin) = child.stdin.as_mut() {
                let _ = stdin.write_all(format!("{}\n", value).as_bytes());
                let _ = stdin.flush();
            }
        }
    }

    pub fn stop(&self) {
        {
            let mut st = self.state.lock().unwrap();
            st.desired = false;
        }
        let child = self.state.lock().unwrap().child.take();
        if let Some(mut child) = child {
            if let Some(stdin) = child.stdin.as_mut() {
                let _ = stdin.write_all(b"{\"type\":\"shutdown\"}\n");
                let _ = stdin.flush();
            }
            if child.wait_timeout(Duration::from_secs(3)).ok().flatten().is_none() {
                self.emit(json!({ "type": "log", "level": "warn", "text": "WS 服务 3 秒内未退出，强制结束" }));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        self.emit(json!({ "type": "status", "status": "stopped", "clients": [] }));
    }

    pub fn restart(&self) {
        self.stop();
        self.start();
    }

    fn status(&self) -> Value {
        let st = self.state.lock().unwrap();
        json!({ "running": st.child.is_some(), "desired": st.desired, "attempts": st.attempts })
    }
}

fn parse_cfg(value: Value) -> Result<AppConfig, String> {
    serde_json::from_value(value).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_config() -> Value {
    serde_json::to_value(config::load()).unwrap_or(Value::Null)
}

#[tauri::command]
fn save_config(value: Value, manager: State<'_, Arc<WsManager>>) -> Result<Value, String> {
    let old = config::load();
    let cfg = parse_cfg(value.clone())?;
    let changed = old.ws.host != cfg.ws.host || old.ws.port != cfg.ws.port;
    config::save(&cfg)?;
    let previous_backend = agent::ui_backend(&config::active_backend(&old));
    let backend = agent::ui_backend(&config::active_backend(&cfg));
    if backend != previous_backend {
        let payload = json!({
            "type": "backend_changed",
            "backend": backend,
            "previous_backend": previous_backend,
            "ts": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
        });
        manager.broadcast(&json!({ "type": "broadcast", "payload": payload }));
        manager.emit(json!({
            "type": "message", "direction": "out", "clientId": "broadcast",
            "raw": payload.to_string()
        }));
    }
    if changed { manager.restart(); }
    Ok(serde_json::to_value(cfg).unwrap_or(Value::Null))
}

#[tauri::command]
fn generate_token() -> String {
    config::gen_token()
}

#[tauri::command]
fn default_tools_json() -> String {
    config::DEFAULT_TOOLS_JSON.trim().into()
}

fn adb_progress(app: &tauri::AppHandle, text: &str) {
    let _ = app.emit("adb-progress", text.to_string());
}

fn adb_finish(app: &tauri::AppHandle, label: &str, result: &Result<String, String>) {
    match result {
        Ok(text) => adb_progress(app, &format!("[完成] {}: {}", label, text)),
        Err(text) => adb_progress(app, &format!("[失败] {}: {}", label, text)),
    }
}

#[tauri::command]
fn adb_connect(value: Value, app: tauri::AppHandle) -> Result<String, String> {
    adb_progress(&app, "[开始] 连接音箱 ADB（验证后立即断开）");
    let cfg = parse_cfg(value)?;
    let result = adb::connect(&cfg);
    let _ = adb::disconnect(&cfg);
    adb_finish(&app, "连接音箱", &result);
    result
}

#[tauri::command]
fn adb_devices(value: Value, app: tauri::AppHandle) -> Result<String, String> {
    adb_progress(&app, "[开始] 扫描 ADB 设备");
    let cfg = parse_cfg(value)?;
    let result = adb::devices(&cfg);
    let _ = adb::disconnect(&cfg);
    adb_finish(&app, "扫描设备", &result);
    result
}

#[tauri::command]
fn adb_install(value: Value, path: String, app: tauri::AppHandle) -> Result<String, String> {
    let apk = if path.trim().is_empty() {
        match adb::bundled_apk() {
            Ok(apk) => {
                adb_progress(&app, &format!("[开始] 安装内置应用: {}", apk));
                apk
            }
            Err(err) => {
                adb_progress(&app, &format!("[错误] {}", err));
                return Err(err);
            }
        }
    } else {
        adb_progress(&app, &format!("[开始] 安装应用: {}", path));
        path
    };
    let cfg = parse_cfg(value)?;
    let result = adb::install(&cfg, &apk);
    let _ = adb::disconnect(&cfg);
    adb_finish(&app, "安装应用", &result);
    result
}

#[tauri::command]
fn adb_open(value: Value, app: tauri::AppHandle) -> Result<String, String> {
    adb_progress(&app, "[开始] 打开应用");
    let cfg = parse_cfg(value)?;
    let result = adb::open(&cfg);
    let _ = adb::disconnect(&cfg);
    adb_finish(&app, "打开应用", &result);
    result
}

#[tauri::command]
fn adb_close(value: Value, app: tauri::AppHandle) -> Result<String, String> {
    adb_progress(&app, "[1/2] 通知应用主动关闭 WS 连接");
    app.state::<Arc<WsManager>>().broadcast(&json!({
        "type": "broadcast",
        "payload": { "type": "shutdown" }
    }));
    std::thread::sleep(Duration::from_millis(600));
    adb_progress(&app, "[2/2] 停止 APK 进程");
    let cfg = parse_cfg(value)?;
    let result = adb::close(&cfg);
    let _ = adb::disconnect(&cfg);
    adb_finish(&app, "关闭应用", &result);
    result
}

#[tauri::command]
fn adb_uninstall(value: Value, app: tauri::AppHandle) -> Result<String, String> {
    adb_progress(&app, "[开始] 卸载应用");
    let cfg = parse_cfg(value)?;
    let result = adb::uninstall(&cfg);
    let _ = adb::disconnect(&cfg);
    adb_finish(&app, "卸载应用", &result);
    result
}

#[tauri::command]
async fn adb_list_packages(value: Value, third_party_only: Option<bool>, app: tauri::AppHandle) -> Result<Vec<adb::AppPackage>, String> {
    adb_progress(&app, "[开始] 读取已安装应用列表");
    let cfg = parse_cfg(value)?;
    let only_third_party = third_party_only.unwrap_or(true);
    // ADB shell calls can take seconds; keep them off the main thread so the
    // window stays responsive while the apps page loads its list.
    let result = tauri::async_runtime::spawn_blocking(move || {
        let out = adb::list_packages(&cfg, only_third_party);
        let _ = adb::disconnect(&cfg);
        out
    })
    .await
    .map_err(|err| err.to_string())?;
    match &result {
        Ok(items) => adb_progress(&app, &format!("[完成] 读取应用列表: {} 个应用", items.len())),
        Err(err) => adb_progress(&app, &format!("[失败] 读取应用列表: {}", err)),
    }
    result
}

#[tauri::command]
fn adb_install_app(value: Value, path: String, app: tauri::AppHandle) -> Result<String, String> {
    adb_progress(&app, &format!("[开始] 安装三方应用: {}", path));
    let cfg = parse_cfg(value)?;
    let result = adb::install_third_party(&cfg, &path);
    let _ = adb::disconnect(&cfg);
    adb_finish(&app, "安装三方应用", &result);
    result
}

#[tauri::command]
fn adb_uninstall_app(value: Value, package: String, app: tauri::AppHandle) -> Result<String, String> {
    adb_progress(&app, &format!("[开始] 卸载应用: {}", package));
    let cfg = parse_cfg(value)?;
    let result = adb::uninstall_package(&cfg, &package);
    let _ = adb::disconnect(&cfg);
    adb_finish(&app, "卸载应用", &result);
    result
}

#[tauri::command]
fn adb_open_app(value: Value, package: String, app: tauri::AppHandle) -> Result<String, String> {
    adb_progress(&app, &format!("[开始] 打开三方应用: {}", package));
    let cfg = parse_cfg(value)?;
    let result = adb::open_package(&cfg, &package);
    let _ = adb::disconnect(&cfg);
    adb_finish(&app, "打开应用", &result);
    result
}

#[tauri::command]
fn adb_close_app(value: Value, package: String, app: tauri::AppHandle) -> Result<String, String> {
    adb_progress(&app, &format!("[开始] 关闭三方应用: {}", package));
    let cfg = parse_cfg(value)?;
    let result = adb::close_package(&cfg, &package);
    let _ = adb::disconnect(&cfg);
    adb_finish(&app, "关闭应用", &result);
    result
}

#[tauri::command]
fn adb_pair_ws(value: Value, app: tauri::AppHandle) -> Result<String, String> {
    let mut cfg = match parse_cfg(value) {
        Ok(cfg) => cfg,
        Err(err) => {
            adb_progress(&app, &format!("[错误] 配置解析失败: {}", err));
            return Err(err);
        }
    };
    let result = (|| -> Result<String, String> {
        adb_progress(&app, "[0/6] 读取设备 SN: adb shell getprop ro.serialno");
        match adb::device_sn(&cfg) {
            Ok(sn) => {
                adb_progress(&app, &format!("      设备 SN {}", sn));
                cfg.ws.device_sn = sn;
                if let Err(err) = config::save(&cfg) {
                    adb_progress(&app, &format!("[错误] 保存设备 SN 失败: {}", err));
                }
            }
            Err(err) => {
                adb_progress(&app, &format!("[错误] 获取设备 SN 失败: {}", err));
                return Err(err);
            }
        }
        adb::pair_ws(&cfg, |line| adb_progress(&app, line))
    })();
    let _ = adb::disconnect(&cfg);
    result
}

#[tauri::command]
fn ws_start(manager: State<'_, Arc<WsManager>>) -> Value {
    manager.start();
    manager.status()
}

#[tauri::command]
fn ws_stop(manager: State<'_, Arc<WsManager>>) -> Value {
    manager.stop();
    manager.status()
}

#[tauri::command]
fn ws_restart(manager: State<'_, Arc<WsManager>>) -> Value {
    manager.restart();
    manager.status()
}

#[tauri::command]
fn ws_status(manager: State<'_, Arc<WsManager>>) -> Value {
    manager.status()
}

#[tauri::command]
fn app_quit(app: AppHandle) {
    app.state::<Arc<WsManager>>().stop();
    app.exit(0);
}

#[tauri::command]
async fn account_send_code(mobile: String) -> Result<String, String> {
    account::send_code(&mobile).await.map(|v| v.to_string())
}

#[tauri::command]
async fn account_login(value: Value, mobile: String, code: String) -> Result<Value, String> {
    let mut cfg = parse_cfg(value)?;
    let session = account::login(&mobile, &code).await?;
    cfg.account = session.clone();
    config::save(&cfg)?;
    Ok(json!({
        "user_id": session.user_id,
        "token": session.token,
        "mobile": session.mobile,
        "nickname": session.nickname
    }))
}

#[tauri::command]
async fn account_user_info(value: Value) -> Result<Value, String> {
    let cfg = parse_cfg(value)?;
    account::user_info(&cfg.account).await
}

#[tauri::command]
async fn account_device_ips(value: Value) -> Result<Value, String> {
    let cfg = parse_cfg(value)?;
    Ok(json!(account::device_ips(&cfg.account).await?))
}

#[tauri::command]
fn account_force_login(value: Value) -> Result<Value, String> {
    let mut cfg = parse_cfg(value)?;
    cfg.account = Default::default();
    config::save(&cfg)?;
    Ok(json!({ "cleared": true }))
}

// UI calls these "关闭系统NLP" / "恢复系统NLP"; the device whitelist is what
// actually suppresses/restores the speaker's built-in NLP.
#[tauri::command]
async fn nlp_disable(value: Value) -> Result<Value, String> {
    let cfg = parse_cfg(value)?;
    account::add_whitelist(&cfg.ws.device_sn, &cfg.account.token).await?;
    Ok(json!({ "sn": cfg.ws.device_sn }))
}

#[tauri::command]
async fn nlp_restore(value: Value, manager: State<'_, Arc<WsManager>>) -> Result<Value, String> {
    let cfg = parse_cfg(value)?;
    account::remove_whitelist(&cfg.ws.device_sn, &cfg.account.token).await?;
    let payload = json!({ "type": "close_bridge_app", "action": "set" });
    manager.broadcast(&json!({ "type": "broadcast", "payload": payload }));
    manager.emit(json!({
        "type": "message", "direction": "out", "clientId": "broadcast",
        "raw": payload.to_string()
    }));
    Ok(json!({ "sn": cfg.ws.device_sn }))
}

pub(crate) fn strip_wake_word(text: &str) -> String {
    let cleaned = text.replace("若琪", "");
    cleaned
        .trim()
        .trim_start_matches(|c: char| {
            matches!(c, '，' | ',' | '。' | '.' | '！' | '!' | '？' | '?' | '、' | ' ' | '\t' | '\n' | '\r')
        })
        .trim()
        .to_string()
}

#[tauri::command]
async fn chat_test(
    value: Value,
    backend: String,
    text: String,
    history: Vec<Value>,
    image: Option<String>,
    app: tauri::AppHandle,
) -> Result<String, String> {
    let cfg = parse_cfg(value)?;
    let text = strip_wake_word(&text);
    if backend == "llm" || backend.is_empty() {
        let mut messages = llm::build_messages(&cfg, &text, &history);
        if cfg.llm.vision_enabled {
            if let Some(image) = image.as_deref() {
                llm::attach_images(&mut messages, &[image.to_string()]);
            }
        }
        // Console test asks the model directly over HTTP using the user's tool
        // definitions. It only shows the resulting command, never executes it
        // or touches WebSocket, so it is independent of the speaker connection.
        let tools = llm::tools_from_config(&cfg);
        let turn = llm::turn(&cfg, &messages, tools.as_ref()).await?;
        if turn.tool_calls.is_empty() { return Ok(turn.content); }
        let commands: Vec<Value> = turn.tool_calls.iter()
            .filter_map(|call| llm::command_from_call(call).ok())
            .collect();
        let _ = app.emit("ws-event", json!({
            "type": "log", "level": "info",
            "text": format!("[直接对话] 模型返回端侧命令 {}", json!(commands))
        }));
        Ok(json!({
            "type": "tool_calls",
            "commands": commands,
            "text": turn.content
        }).to_string())
    } else {
        agent::chat(&backend, &text, |_| {}).await
    }
}

#[tauri::command]
fn list_agents() -> Vec<Value> {
    agent::list_agents()
}

#[tauri::command]
fn generate_agent_js(payload: Value) -> Result<String, String> {
    agent::generate_agent_js(&payload)
}

#[tauri::command]
fn save_agent(payload: Value) -> Result<Value, String> {
    agent::save_agent(&payload)
}

#[tauri::command]
fn delete_agent(id: String) -> Result<Value, String> {
    agent::delete_agent(&id)
}

#[tauri::command]
async fn agent_launch_status(payload: Value) -> Result<Value, String> {
    agent::launch_status(&payload).await
}

#[tauri::command]
async fn agent_launch(payload: Value, restart: Option<bool>, prompt: Option<String>) -> Result<Value, String> {
    agent::launch_agent(&payload, restart.unwrap_or(false), prompt.as_deref()).await
}

#[tauri::command]
fn agent_prompt(port: u16) -> String {
    skill::prompt(port)
}

#[tauri::command]
fn export_agent_skill(destination: Option<String>) -> Result<Value, String> {
    skill::export(destination)
}

#[tauri::command]
fn install_agent_skill() -> Result<Value, String> {
    skill::install()
}

#[tauri::command]
fn restore_builtin_agents() -> Result<Value, String> {
    agent::restore_builtin_agents()
}

#[tauri::command]
async fn test_agent(payload: Value) -> Result<String, String> {
    agent::test_agent(&payload).await
}

#[tauri::command]
async fn llm_test(value: Value) -> Result<String, String> {
    let cfg = parse_cfg(value)?;
    let messages = llm::build_messages(&cfg, "请只回复：连接正常", &[]);
    // Pure connectivity check: no tools, no device commands.
    llm::turn(&cfg, &messages, None).await.map(|turn| {
        if turn.content.is_empty() { "接口已连通，但未返回内容".into() } else { turn.content }
    })
}

pub fn run_ws_worker() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("无法创建 tokio 运行时");
    rt.block_on(ws_worker::run_worker());
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let manager = Arc::new(WsManager::new(app.handle().clone()));
            app.manage(manager);
            app.state::<Arc<WsManager>>().start();
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_config, save_config, generate_token, default_tools_json,
            adb_connect, adb_devices, adb_install, adb_open, adb_close, adb_uninstall, adb_pair_ws,
            adb_list_packages, adb_install_app, adb_uninstall_app, adb_open_app, adb_close_app,
            ws_start, ws_stop, ws_restart, ws_status, app_quit,
            account_send_code, account_login, account_user_info, account_device_ips, account_force_login,
            nlp_disable, nlp_restore,
            llm_test, chat_test,
            list_agents, generate_agent_js, save_agent, delete_agent, test_agent, agent_launch_status, agent_launch,
            agent_prompt, export_agent_skill, install_agent_skill, restore_builtin_agents
        ])
        .build(tauri::generate_context!())
        .expect("构建 Alien Remote Control 失败")
        .run(|app: &tauri::AppHandle, event| {
            if let tauri::RunEvent::Exit = event {
                app.state::<Arc<WsManager>>().stop();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::strip_wake_word;

    #[test]
    fn strips_wake_word_and_leading_punctuation() {
        assert_eq!(strip_wake_word("若琪，几点了"), "几点了");
        assert_eq!(strip_wake_word("  若琪 你好  "), "你好");
        assert_eq!(strip_wake_word("你好若琪"), "你好");
    }
}
