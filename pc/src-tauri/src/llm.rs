use crate::config::AppConfig;
use reqwest::Client;
use serde_json::{json, Value};
use std::future::Future;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Keep a single base64 image below this size before handing it to the model.
/// The APK's own WS frame ceiling is 4 MiB (`WsClient.MAX_FRAME`).
const MAX_IMAGE_CHARS: usize = 4 * 1024 * 1024;

fn endpoint(cfg: &AppConfig) -> String {
    let base = cfg.llm.base_url.trim_end_matches('/');
    if base.ends_with("/chat/completions") { return base.to_string(); }
    format!("{}/chat/completions", base)
}

fn log(text: String) {
    println!("{}", json!({ "type": "log", "level": "info", "text": text }));
}

#[derive(Clone, Debug)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Clone, Debug)]
pub struct ToolOutput {
    pub result: String,
    pub images: Vec<String>,
}

pub struct Turn {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
}

/// Some vision endpoints return `content` as an array of text parts.
fn content_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str().or_else(|| part["content"].as_str()))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

/// Parse the user-editable `tools` array. Empty or malformed definitions
/// simply disable tool calling instead of breaking the chat.
pub fn tools_from_config(cfg: &AppConfig) -> Option<Value> {
    let text = cfg.llm.tools_json.trim();
    if text.is_empty() { return None; }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Array(items)) if !items.is_empty() => Some(Value::Array(items)),
        Ok(Value::Array(_)) => None,
        Ok(_) => {
            log("工具定义必须是 JSON 数组，本次请求不带工具".into());
            None
        }
        Err(err) => {
            log(format!("工具定义解析失败，本次请求不带工具: {}", err));
            None
        }
    }
}

/// Turn a model tool call into a WebSocket `command` frame. The function name
/// is the device command `type`, and its arguments are flattened into the
/// frame, so user-defined tools work without a hardcoded whitelist.
pub fn command_from_call(call: &ToolCall) -> Result<Value, String> {
    let args: Value = if call.arguments.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&call.arguments)
            .map_err(|e| format!("工具参数不是合法 JSON: {}", e))?
    };
    let mut command = match args {
        Value::Object(map) => Value::Object(map),
        Value::Null => json!({}),
        _ => return Err("工具参数必须是 JSON 对象".into()),
    };
    // Keep aliases used in earlier tool definitions working with the new command.
    let name = match call.name.as_str() {
        "use_camera" | "gesture_camera" => "take_photo",
        other => other,
    };
    if name.is_empty() { return Err("工具名为空".into()); }
    command["type"] = json!(name);
    if name == "take_photo" && command["action"].as_str() == Some("start") {
        // The device drops start commands older than 10 seconds.
        command["timestamp"] = json!(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as f64 / 1000.0);
        if command.get("continuous").is_none() {
            command["continuous"] = json!(true);
        }
    }
    if name == "set_volume" && command["action"].as_str() == Some("set") {
        command["value"] = json!(command["value"].as_i64().unwrap_or(50).clamp(0, 100));
    }
    Ok(command)
}

/// Accept either raw base64 or a `data:<mime>;base64,...` URL.
pub fn image_url(data: &str) -> Option<String> {
    let cleaned: String = data.chars().filter(|c| !c.is_whitespace()).collect();
    if cleaned.is_empty() || cleaned.len() > MAX_IMAGE_CHARS { return None; }
    if cleaned.starts_with("data:") { return Some(cleaned); }
    let valid = cleaned
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='));
    if !valid { return None; }
    Some(format!("data:image/jpeg;base64,{}", cleaned))
}

pub fn build_messages(cfg: &AppConfig, text: &str, history: &[Value]) -> Vec<Value> {
    let mut messages = Vec::new();
    if !cfg.llm.system_prompt.is_empty() {
        messages.push(json!({ "role": "system", "content": cfg.llm.system_prompt }));
    }
    for h in history.iter().rev().take(10).collect::<Vec<_>>().into_iter().rev() {
        messages.push(json!({
            "role": if h["role"].as_str() == Some("assistant") { "assistant" } else { "user" },
            "content": content_text(&h["content"])
        }));
    }
    messages.push(json!({ "role": "user", "content": text }));
    messages
}

/// Attach base64 images to the current user turn (OpenAI vision content parts).
/// History stays plain text so `build_messages` can keep reading it as strings.
pub fn attach_images(messages: &mut Vec<Value>, images: &[String]) {
    if images.is_empty() { return; }
    let Some(last) = messages.last_mut() else { return; };
    if last["role"].as_str() != Some("user") { return; }
    let text = content_text(&last["content"]);
    let mut parts = Vec::new();
    if !text.is_empty() { parts.push(json!({ "type": "text", "text": text })); }
    for image in images.iter().take(4) {
        if let Some(url) = image_url(image) {
            parts.push(json!({ "type": "image_url", "image_url": { "url": url } }));
        }
    }
    if parts.is_empty() { return; }
    last["content"] = Value::Array(parts);
}

fn assistant_message(turn: &Turn) -> Value {
    let calls: Vec<Value> = turn.tool_calls.iter().map(|call| json!({
        "id": call.id,
        "type": "function",
        "function": { "name": call.name, "arguments": call.arguments }
    })).collect();
    json!({ "role": "assistant", "content": turn.content, "tool_calls": calls })
}

fn tool_result_message(id: &str, result: &str) -> Value {
    json!({ "role": "tool", "tool_call_id": id, "content": result })
}

/// One non-streaming `/chat/completions` round. The device receives the whole
/// answer in a single `reply`, so there is no SSE parsing and no delta frames.
pub async fn turn(cfg: &AppConfig, messages: &[Value], tools: Option<&Value>) -> Result<Turn, String> {
    let mut body = json!({
        "model": cfg.llm.model,
        "messages": messages,
        "stream": false,
        "temperature": cfg.llm.temperature,
        "max_tokens": cfg.llm.max_tokens,
    });
    if let Some(tools) = tools { body["tools"] = tools.clone(); }

    let client = Client::builder()
        .timeout(Duration::from_millis(cfg.llm.timeout_ms.max(1000)))
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client.post(endpoint(cfg)).json(&body);
    if !cfg.llm.api_key.is_empty() {
        req = req.bearer_auth(&cfg.llm.api_key);
    }
    let response = req.send().await.map_err(|e| format!("模型请求失败: {}", e))?;
    let status = response.status();
    let text = response.text().await.map_err(|e| format!("读取模型响应失败: {}", e))?;
    if !status.is_success() {
        let brief: String = text.chars().take(500).collect();
        return Err(format!("模型接口返回 {}: {}", status, brief));
    }
    let value: Value = serde_json::from_str(&text)
        .map_err(|e| format!("模型响应解析失败: {}", e))?;
    if let Some(error) = value.get("error") {
        return Err(format!("模型接口错误: {}", error));
    }
    let message = &value["choices"][0]["message"];
    let content = content_text(&message["content"]);
    let mut tool_calls = Vec::new();
    if let Some(calls) = message["tool_calls"].as_array() {
        for call in calls {
            let function = &call["function"];
            let name = function["name"].as_str().unwrap_or("").to_string();
            if name.is_empty() { continue; }
            tool_calls.push(ToolCall {
                id: call["id"].as_str().unwrap_or("").to_string(),
                name,
                arguments: function["arguments"].as_str().unwrap_or("{}").to_string(),
            });
        }
    }
    Ok(Turn { content, tool_calls })
}

async fn run<F, E, Fut>(
    cfg: &AppConfig,
    mut messages: Vec<Value>,
    on_delta: &mut F,
    execute: &E,
) -> Result<String, String>
where
    F: FnMut(&str),
    E: Fn(ToolCall) -> Fut,
    Fut: Future<Output = ToolOutput>,
{
    let tools = tools_from_config(cfg);
    let rounds = cfg.llm.max_tool_rounds.clamp(1, 8) as usize;
    let mut attached_tool_vision = false;
    for _ in 0..rounds {
        let current = match turn(cfg, &messages, tools.as_ref()).await {
            Ok(t) => t,
            Err(err) if attached_tool_vision => {
                log(format!("附带端侧照片调用模型失败，降级为纯文本继续: {}", err));
                messages.pop();
                turn(cfg, &messages, tools.as_ref()).await?
            }
            Err(err) => return Err(err),
        };
        attached_tool_vision = false;
        if current.tool_calls.is_empty() {
            on_delta(&current.content);
            return Ok(current.content);
        }
        messages.push(assistant_message(&current));
        let mut round_images = Vec::new();
        for call in &current.tool_calls {
            log(format!("工具调用 {} 参数 {}", call.name, call.arguments));
            let output = execute(call.clone()).await;
            log(format!("工具结果 {}: {}", call.name, output.result.chars().take(300).collect::<String>()));
            messages.push(tool_result_message(&call.id, &output.result));
            round_images.extend(output.images);
        }
        if !round_images.is_empty() && cfg.llm.vision_enabled {
            log(format!("将工具拍摄的 {} 张图片附带给模型分析", round_images.len()));
            messages.push(json!({
                "role": "user",
                "content": "这是设备刚刚拍摄的照片，请结合照片内容简洁自然地回答用户的问题。"
            }));
            attach_images(&mut messages, &round_images);
            attached_tool_vision = true;
        }
    }
    Err("工具调用轮数超限，未生成最终回复".into())
}

/// Harness with a WS tool executor: tools become `command` frames and their
/// `command_result` frames are fed back as tool results.
pub async fn chat_with<F, E, Fut>(
    cfg: &AppConfig,
    messages: Vec<Value>,
    mut on_delta: F,
    execute: E,
) -> Result<String, String>
where
    F: FnMut(&str),
    E: Fn(ToolCall) -> Fut,
    Fut: Future<Output = ToolOutput>,
{
    run(cfg, messages, &mut on_delta, &execute).await
}
