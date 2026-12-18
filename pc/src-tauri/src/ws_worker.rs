use crate::{agent, config, llm, strip_wake_word};
use crate::llm::{ToolCall, ToolOutput};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncBufReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio_tungstenite::{
    accept_hdr_async,
    tungstenite::handshake::server::{ErrorResponse, Request, Response},
    tungstenite::Message,
    WebSocketStream,
};

type Tx = mpsc::UnboundedSender<Message>;
type Clients = Arc<Mutex<HashMap<String, ClientInfo>>>;
/// Outstanding `command` frames waiting for the device's `command_result`.
type Pending = Arc<Mutex<HashMap<String, oneshot::Sender<Value>>>>;
/// Images captured by the device while an in-flight `command_id` is executing.
type PendingImages = Arc<Mutex<HashMap<String, Vec<String>>>>;

#[derive(Clone)]
struct ClientInfo {
    id: String,
    ip: String,
    account: String,
    authed: bool,
    connected_at: u64,
    last_activity: u64,
    misses: u8,
    history: Vec<Value>,
    /// Base64 images reported by the device, attached to the next chat turn.
    images: Vec<String>,
    tx: Tx,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn emit(value: Value) {
    println!("{}", value);
}

fn public(info: &ClientInfo) -> Value {
    json!({
        "id": info.id,
        "ip": info.ip,
        "authed": info.authed,
        "account": info.account,
        "connectedAt": info.connected_at,
        "lastActivity": info.last_activity
    })
}

async fn report_status(clients: &Clients, status: &str) {
    let map = clients.lock().await;
    let list: Vec<Value> = map.values().map(public).collect();
    let cfg = config::load();
    emit(json!({
        "type": "status",
        "status": status,
        "host": cfg.ws.host,
        "port": cfg.ws.port,
        "clients": list
    }));
}

async fn remove_client(clients: &Clients, id: &str) -> bool {
    let removed = clients.lock().await.remove(id);
    let info = match removed {
        Some(info) => info,
        None => return false,
    };
    let _ = info.tx.send(Message::Close(None));
    emit(json!({
        "type": "client", "event": "disconnected",
        "client": json!({ "id": info.id, "ip": info.ip, "account": info.account })
    }));
    // Whitelist is now explicit (首页「关闭系统NLP」/设备页「恢复系统NLP」),
    // never driven by WS connection state.
    report_status(clients, "running").await;
    true
}

async fn shutdown_clients(clients: &Clients) {
    let ids: Vec<String> = clients.lock().await.keys().cloned().collect();
    for id in ids {
        remove_client(clients, &id).await;
    }
}

fn send_text(tx: &Tx, value: Value) {
    let _ = tx.send(Message::Text(value.to_string()));
}

/// Log every frame in full, except image payloads whose base64 would flood
/// the console; those are logged as a size summary.
fn frame_for_log(value: &Value) -> String {
    if matches!(value["type"].as_str(), Some("image") | Some("image_frame") | Some("camera_frame")) {
        let mut copy = value.clone();
        for key in ["data", "image", "b64"] {
            if let Some(text) = value[key].as_str() {
                copy[key] = json!(format!("<base64 {} 字符>", text.len()));
            }
        }
        return copy.to_string();
    }
    value.to_string()
}

async fn authenticate(clients: &Clients, id: &str, sn: &str, account: &str) {
    let cfg = config::load();
    let (tx, ok) = {
        let mut map = clients.lock().await;
        match map.get_mut(id) {
            Some(info) if !info.authed => {
                let ok = !cfg.ws.device_sn.is_empty() && sn == cfg.ws.device_sn;
                if ok {
                    info.authed = true;
                    info.account = if account.is_empty() { sn.to_string() } else { account.to_string() };
                }
                (info.tx.clone(), ok)
            }
            Some(info) => (info.tx.clone(), true),
            None => return,
        }
    };
    if !ok {
        send_text(&tx, json!({ "type": "error", "code": "unauthorized", "message": "设备 SN 未授权" }));
        let _ = tx.send(Message::Close(None));
        emit(json!({ "type": "log", "level": "warn", "text": format!("客户端 {} SN 认证失败", id) }));
        return;
    }
    send_text(&tx, json!({
        "type": "welcome",
        "clientId": id,
        "message": "认证成功",
        "backend": config::active_backend(&cfg)
    }));
    if let Some(info) = clients.lock().await.get(id) {
        emit(json!({ "type": "client", "event": "authenticated", "client": public(info) }));
    }

    // One speaker should own one authenticated session. If a stale socket from
    // the same host/account is still open, retire it so the UI never shows two
    // "connected APK" rows for the same device.
    let own_ip = {
        let map = clients.lock().await;
        map.get(id)
            .map(|info| info.ip.split(':').next().unwrap_or("").to_string())
            .unwrap_or_default()
    };
    let stale: Vec<String> = {
        let map = clients.lock().await;
        map.iter()
            .filter(|(other, info)| {
                *other != id
                    && info.authed
                    && info.account == account
                    && info.ip.split(':').next().unwrap_or("") == own_ip
                    && !own_ip.is_empty()
            })
            .map(|(other, _)| other.clone())
            .collect()
    };
    for stale_id in stale {
        if let Some(info) = clients.lock().await.get(&stale_id) {
            let _ = info.tx.send(Message::Close(None));
            emit(json!({ "type": "log", "level": "warn",
                "text": format!("客户端 {} 已被同账号新连接替换", stale_id) }));
        }
    }

    report_status(clients, "running").await;
}

async fn handle_connection(stream: TcpStream, clients: Clients, pending: Pending, pending_images: PendingImages) {
    let ip = stream.peer_addr().map(|a| a.to_string()).unwrap_or_default();
    let raw_query = Arc::new(std::sync::Mutex::new(String::new()));
    let captured = raw_query.clone();
    let ws: WebSocketStream<TcpStream> = match accept_hdr_async(stream, move |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        *captured.lock().unwrap() = req.uri().query().unwrap_or("").to_string();
        Ok(resp)
    }).await {
        Ok(ws) => ws,
        Err(e) => {
            let text = e.to_string();
            // The supervisor probes the port with a short TCP connect. It
            // never sends a WebSocket upgrade, so treat that as a health
            // check instead of a failed client handshake.
            if text.contains("Handshake not finished")
                || text.contains("connection closed")
                || text.contains("Unexpected EOF")
                || text.contains("Connection reset")
            {
                return;
            }
            emit(json!({ "type": "log", "level": "error", "text": format!("WebSocket 握手失败: {}", text) }));
            return;
        }
    };

    let id = format!("{:016x}", rand::random::<u64>());
    let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
    let info = ClientInfo {
        id: id.clone(),
        ip,
        account: String::new(),
        authed: false,
        connected_at: now(),
        last_activity: now(),
        misses: 0,
        history: Vec::new(),
        images: Vec::new(),
        tx: tx.clone(),
    };

    let mut query = HashMap::new();
    let raw = raw_query.lock().unwrap().clone();
    for (k, v) in url::form_urlencoded::parse(raw.as_bytes()) {
        query.insert(k.to_string(), v.to_string());
    }
    let sn = query.get("sn").cloned().unwrap_or_default();
    let account = query.get("account").cloned().unwrap_or_default();

    {
        let mut map = clients.lock().await;
        map.insert(id.clone(), info.clone());
        emit(json!({ "type": "client", "event": "connected", "client": public(&info) }));
    }
    report_status(&clients, "running").await;

    if !sn.is_empty() {
        authenticate(&clients, &id, &sn, &account).await;
    } else {
        let c = clients.clone();
        let i = id.clone();
        tokio::spawn(async move {
            let timeout = config::load().ws.auth_timeout_ms;
            tokio::time::sleep(Duration::from_millis(timeout)).await;
            let authed = c.lock().await.get(&i).map(|v| v.authed).unwrap_or(true);
            if !authed {
                if let Some(info) = c.lock().await.get(&i) {
                    send_text(&info.tx, json!({ "type": "error", "code": "unauthorized", "message": "认证超时" }));
                    let _ = info.tx.send(Message::Close(None));
                }
            }
        });
    }

    let (mut sink, mut stream) = ws.split();
    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if sink.send(msg).await.is_err() { break; }
        }
    });

    while let Some(result) = stream.next().await {
        let msg = match result {
            Ok(m) => m,
            Err(e) => {
                emit(json!({ "type": "log", "level": "error", "text": format!("客户端 {} 消息错误: {}", id, e) }));
                break;
            }
        };
        match msg {
            Message::Text(text) => {
                let value: Value = match serde_json::from_str(&text) {
                    Ok(v) => v,
                    Err(_) => {
                        send_text(&tx, json!({ "type": "error", "code": "invalid_json", "message": "消息必须是 JSON" }));
                        continue;
                    }
                };
                let kind = value["type"].as_str().unwrap_or("").to_string();
                {
                    let mut map = clients.lock().await;
                    if let Some(info) = map.get_mut(&id) {
                        info.last_activity = now();
                        info.misses = 0;
                    }
                }
                // Log every frame the APK sends, in full (image payloads are
                // summarized so the console is not flooded with base64).
                emit(json!({
                    "type": "message", "direction": "in", "clientId": id,
                    "raw": frame_for_log(&value)
                }));
                if kind == "auth" {
                    authenticate(&clients, &id, value["sn"].as_str().unwrap_or(""), value["account"].as_str().unwrap_or("")).await;
                    continue;
                }
                if kind == "ping" {
                    send_text(&tx, json!({ "type": "pong", "t": value.get("t").cloned().unwrap_or(Value::Null) }));
                    continue;
                }
                if kind == "shutdown_ack" {
                    emit(json!({
                        "type": "client", "event": "shutdown_ack",
                        "client": json!({ "id": id })
                    }));
                    continue;
                }
                let authed = clients.lock().await.get(&id).map(|v| v.authed).unwrap_or(false);
                if !authed {
                    send_text(&tx, json!({ "type": "error", "code": "unauthorized", "message": "请先认证" }));
                    continue;
                }
                if kind == "command_result" {
                    let command_id = value["command_id"].as_str().unwrap_or("");
                    if let Some(sender) = pending.lock().await.remove(command_id) {
                        let _ = sender.send(value.clone());
                    }
                    continue;
                }
                if matches!(kind.as_str(), "image" | "image_frame" | "camera_frame") {
                    let data = value["data"].as_str()
                        .or_else(|| value["image"].as_str())
                        .or_else(|| value["b64"].as_str())
                        .unwrap_or("");
                    if !config::load().llm.vision_enabled {
                        emit(json!({ "type": "log", "level": "warn", "text": "视觉输入已关闭，忽略端侧图片" }));
                        continue;
                    }
                    if let Some(url) = llm::image_url(data) {
                        let cmd_id = value["command_id"].as_str().unwrap_or("");
                        let attached_to_cmd = !cmd_id.is_empty()
                            && pending.lock().await.contains_key(cmd_id);
                        if attached_to_cmd {
                            let mut map = pending_images.lock().await;
                            let entry = map.entry(cmd_id.to_string()).or_default();
                            entry.push(url);
                            if entry.len() > 4 { entry.drain(..entry.len() - 4); }
                        } else {
                            let mut map = clients.lock().await;
                            if let Some(info) = map.get_mut(&id) {
                                info.images.push(url);
                                if info.images.len() > 4 { info.images.drain(..info.images.len() - 4); }
                            }
                        }
                        emit(json!({
                            "type": "log", "level": "info",
                            "text": format!("客户端 {} 上报图片 {} 字符", id, data.len())
                        }));
                    } else {
                        emit(json!({
                            "type": "log", "level": "warn",
                            "text": format!("客户端 {} 上报的图片为空、格式错误或过大", id)
                        }));
                    }
                    continue;
                }
                // Events are already visible through the frame logger above.
                if kind == "event" || kind.ends_with("_state") { continue; }
                if kind == "chat" {
                    let request_id = value["request_id"].as_str().unwrap_or("").to_string();
                    let content = value["text"].as_str().or_else(|| value["content"].as_str()).unwrap_or("").to_string();
                    let content = strip_wake_word(&content);
                    let cfg_now = config::load();
                    let selected = config::active_backend(&cfg_now);
                    let backend = agent::ui_backend(&selected);
                    let (history, images) = {
                        let mut map = clients.lock().await;
                        let info = map.get_mut(&id).unwrap();
                        let images = if cfg_now.llm.vision_enabled {
                            std::mem::take(&mut info.images)
                        } else {
                            Vec::new()
                        };
                        (info.history.clone(), images)
                    };
                    let c = clients.clone();
                    let p = pending.clone();
                    let pi = pending_images.clone();
                    let i = id.clone();
                    let tx2 = tx.clone();
                    let rid = request_id.clone();
                    let backend2 = backend.clone();
                    let agent_id = selected.clone();
                    tokio::spawn(async move {
                        let cfg = config::load();
                        let mut reply = String::new();
                        let result = if agent_id == "llm" || agent_id.is_empty() {
                            let mut messages = llm::build_messages(&cfg, &content, &history);
                            llm::attach_images(&mut messages, &images);
                            if !images.is_empty() {
                                emit(json!({
                                    "type": "log", "level": "info",
                                    "text": format!("请求附带 {} 张端侧图片", images.len())
                                }));
                            }
                            {
                                let exec_cfg = cfg.clone();
                                let exec_pending = p.clone();
                                let exec_pending_images = pi.clone();
                                let exec_tx = tx2.clone();
                                let exec_client = i.clone();
                                let execute = move |call: ToolCall| {
                                    let cfg = exec_cfg.clone();
                                    let pending = exec_pending.clone();
                                    let pending_images = exec_pending_images.clone();
                                    let tx = exec_tx.clone();
                                    let client = exec_client.clone();
                                    async move {
                                        let mut frame = match llm::command_from_call(&call) {
                                            Ok(value) => value,
                                            Err(err) => return ToolOutput {
                                                result: json!({ "ok": false, "error": err }).to_string(),
                                                images: Vec::new(),
                                            },
                                        };
                                        let command_id = format!("{:016x}", rand::random::<u64>());
                                        frame["command_id"] = json!(command_id);
                                        let (sender, receiver) = oneshot::channel();
                                        pending.lock().await.insert(command_id.clone(), sender);
                                        send_text(&tx, frame.clone());
                                        emit(json!({
                                            "type": "message", "direction": "out", "clientId": client,
                                            "raw": frame.to_string()
                                        }));
                                        let mut timeout_ms = cfg.llm.command_timeout_ms.max(500);
                                        if matches!(frame["type"].as_str(), Some("take_photo") | Some("capture_photo")) {
                                            // Interactive photo capture shows a 3-2-1 countdown + autofocus + upload.
                                            timeout_ms = timeout_ms.max(15000);
                                        }
                                        match tokio::time::timeout(
                                            Duration::from_millis(timeout_ms),
                                            receiver,
                                        ).await {
                                            Ok(Ok(result)) => {
                                                let images = pending_images.lock().await.remove(&command_id).unwrap_or_default();
                                                ToolOutput { result: result.to_string(), images }
                                            }
                                            _ => {
                                                pending.lock().await.remove(&command_id);
                                                pending_images.lock().await.remove(&command_id);
                                                ToolOutput {
                                                    result: json!({
                                                        "ok": false,
                                                        "error": "端侧命令未响应或超时",
                                                        "command_id": command_id
                                                    }).to_string(),
                                                    images: Vec::new(),
                                                }
                                            }
                                        }
                                    }
                                };
                                // One-shot reply: no delta frames for the LLM backend.
                                llm::chat_with(&cfg, messages, |_| {}, execute).await
                            }
                        } else {
                            agent::chat(&agent_id, &content, |delta| {
                                reply.push_str(delta);
                                send_text(&tx2, json!({ "type": "delta", "request_id": rid, "text": delta }));
                            }).await
                        };
                        match result {
                            Ok(full) => {
                                if reply.is_empty() { reply = full; }
                                let mut map = c.lock().await;
                                if let Some(info) = map.get_mut(&i) {
                                    info.history.push(json!({ "role": "user", "content": content }));
                                    info.history.push(json!({ "role": "assistant", "content": reply }));
                                    if info.history.len() > 20 { info.history.drain(..info.history.len() - 20); }
                                }
                                drop(map);
                                send_text(&tx2, json!({
                                    "type": "reply", "request_id": request_id,
                                    "text": reply, "backend": backend2.clone(), "done": true
                                }));
                                emit(json!({
                                    "type": "message", "direction": "out", "clientId": i,
                                    "payload": { "request_id": request_id, "text": reply, "backend": backend2 }
                                }));
                            }
                            Err(e) => {
                                send_text(&tx2, json!({ "type": "error", "request_id": request_id, "message": e }));
                                emit(json!({ "type": "log", "level": "error", "text": format!("消息处理失败: {}", e) }));
                            }
                        }
                    });
                } else {
                    send_text(&tx, json!({ "type": "error", "code": "unknown_type", "message": format!("未知消息类型: {}", kind) }));
                }
            }
            Message::Ping(data) => { let _ = tx.send(Message::Pong(data)); }
            Message::Pong(_) => {
                if let Some(info) = clients.lock().await.get_mut(&id) {
                    info.misses = 0;
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    // Refresh the UI before waiting on the writer: a reset socket can keep
    // the writer task pending and would otherwise leave a ghost row.
    remove_client(&clients, &id).await;
    drop(tx);
    let mut writer = writer;
    if tokio::time::timeout(Duration::from_secs(1), &mut writer).await.is_err() {
        writer.abort();
    }
}

fn kill_port_owner(port: u16) -> Result<Vec<String>, String> {
    let self_pid = std::process::id().to_string();
    #[cfg(windows)]
    {
        let output = Command::new("netstat")
            .args(["-ano", "-p", "tcp"])
            .output()
            .map_err(|e| format!("netstat 执行失败: {}", e))?;
        let text = String::from_utf8_lossy(&output.stdout);
        let suffix = format!(":{}", port);
        let mut killed = Vec::new();
        for line in text.lines() {
            if !line.contains(&suffix) || !line.to_ascii_uppercase().contains("LISTENING") {
                continue;
            }
            if let Some(pid) = line.split_whitespace().last() {
                if pid == self_pid || killed.iter().any(|p| p == pid) {
                    continue;
                }
                let _ = Command::new("taskkill").args(["/PID", pid, "/F", "/T"]).output();
                killed.push(pid.to_string());
            }
        }
        Ok(killed)
    }
    #[cfg(not(windows))]
    {
        let output = Command::new("lsof")
            .args(["-ti", &format!("tcp:{}", port)])
            .output()
            .map_err(|e| format!("lsof 执行失败: {}", e))?;
        let mut killed = Vec::new();
        for pid in String::from_utf8_lossy(&output.stdout).lines() {
            let pid = pid.trim();
            if pid.is_empty() || pid == self_pid {
                continue;
            }
            let _ = Command::new("kill").args(["-9", pid]).output();
            killed.push(pid.to_string());
        }
        Ok(killed)
    }
}

async fn bind_with_cleanup(addr: &str, port: u16) -> Result<TcpListener, std::io::Error> {
    match TcpListener::bind(addr).await {
        Ok(listener) => Ok(listener),
        Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
            emit(json!({
                "type": "log",
                "level": "warn",
                "text": format!("WS 端口 {} 被占用，正在强制清理", port)
            }));
            match kill_port_owner(port) {
                Ok(pids) if !pids.is_empty() => emit(json!({
                    "type": "log",
                    "level": "warn",
                    "text": format!("已结束占用进程: {}", pids.join(", "))
                })),
                Ok(_) => emit(json!({
                    "type": "log",
                    "level": "warn",
                    "text": format!("未找到占用端口 {} 的进程", port)
                })),
                Err(e) => emit(json!({
                    "type": "log",
                    "level": "error",
                    "text": format!("清理端口 {} 失败: {}", port, e)
                })),
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            let result = TcpListener::bind(addr).await;
            if let Err(e) = &result {
                emit(json!({
                    "type": "log",
                    "level": "error",
                    "text": format!("端口清理后仍无法监听 {}: {}", addr, e)
                }));
            }
            result
        }
        Err(err) => Err(err),
    }
}

pub async fn run_worker() {
    let cfg = config::load();
    let addr = format!("{}:{}", cfg.ws.host, cfg.ws.port);
    let listener = match bind_with_cleanup(&addr, cfg.ws.port).await {
        Ok(l) => l,
        Err(e) => {
            emit(json!({ "type": "log", "level": "error", "text": format!("WS 服务启动失败 {}: {}", addr, e) }));
            std::process::exit(1);
        }
    };
    emit(json!({ "type": "log", "level": "info", "text": format!("WS 服务已监听 {}", addr) }));

    let clients: Clients = Arc::new(Mutex::new(HashMap::new()));
    let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
    let pending_images: PendingImages = Arc::new(Mutex::new(HashMap::new()));
    report_status(&clients, "running").await;

    let hb_clients = clients.clone();
    let interval_ms = cfg.ws.ping_interval_ms;
    tokio::spawn(async move {
        // Two missed pongs means the peer is gone: drop it from the table
        // immediately instead of waiting for the read loop to notice.
        const MAX_MISSES: u8 = 2;
        let mut ticker = tokio::time::interval(Duration::from_millis(interval_ms.max(1000)));
        loop {
            ticker.tick().await;
            let mut dead = Vec::new();
            {
                let mut map = hb_clients.lock().await;
                for (id, info) in map.iter_mut() {
                    info.misses += 1;
                    if info.misses >= MAX_MISSES {
                        dead.push(id.clone());
                        let _ = info.tx.send(Message::Close(None));
                    } else {
                        let _ = info.tx.send(Message::Ping(Vec::new()));
                    }
                }
            }
            for id in &dead {
                remove_client(&hb_clients, id).await;
            }
        }
    });

    let stop_clients = clients.clone();
    tokio::spawn(async move {
        let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
        loop {
            let line = match lines.next_line().await {
                Ok(Some(line)) => line,
                // stdin closes when the parent app dies: never leave an
                // orphaned worker holding port 18766.
                Ok(None) | Err(_) => {
                    emit(json!({ "type": "status", "status": "stopped", "clients": [] }));
                    shutdown_clients(&stop_clients).await;
                    std::process::exit(0);
                }
            };
            let value: Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(_) => continue,
            };
            match value["type"].as_str().unwrap_or("") {
                "shutdown" => {
                    emit(json!({ "type": "status", "status": "stopped", "clients": [] }));
                    shutdown_clients(&stop_clients).await;
                    std::process::exit(0);
                }
                "broadcast" => {
                    let payload = value.get("payload").cloned().unwrap_or(json!({}));
                    let map = stop_clients.lock().await;
                    for info in map.values() {
                        let _ = info.tx.send(Message::Text(payload.to_string()));
                    }
                }
                _ => {}
            }
        }
    });

    while let Ok((stream, _)) = listener.accept().await {
        let c = clients.clone();
        let p = pending.clone();
        let pi = pending_images.clone();
        tokio::spawn(handle_connection(stream, c, p, pi));
    }
}
