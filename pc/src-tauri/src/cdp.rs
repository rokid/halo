use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message};

pub(crate) struct Cdp {
    ws: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    id: u64,
}

impl Cdp {
    pub(crate) async fn connect_matching(port: u16, url_match: &str) -> Result<Self, String> {
        let targets: Value = reqwest::get(format!("http://127.0.0.1:{}/json", port))
            .await
            .map_err(|e| format!("读取 CDP targets 失败: {}", e))?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        let list = targets.as_array().ok_or("CDP targets 格式错误")?;
        let page = |t: &Value| t["type"].as_str() == Some("page");
        let matches = |t: &Value| {
            url_match.is_empty() || t["url"].as_str().unwrap_or("").contains(url_match)
        };
        let target = list
            .iter()
            .find(|t| page(t) && matches(t))
            .or_else(|| {
                if url_match.is_empty() {
                    list.iter().find(|t| page(t))
                } else {
                    None
                }
            })
            .ok_or("未找到匹配的 CDP page target")?;
        Self::connect_target(target).await
    }

    async fn connect_target(target: &Value) -> Result<Self, String> {
        let ws_url = target["webSocketDebuggerUrl"]
            .as_str()
            .ok_or("CDP target 缺少 webSocketDebuggerUrl")?;
        let (ws, _) = connect_async(ws_url)
            .await
            .map_err(|e| format!("连接 CDP WebSocket 失败: {}", e))?;
        Ok(Self { ws, id: 0 })
    }

    pub(crate) async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.id += 1;
        let id = self.id;
        let payload = json!({ "id": id, "method": method, "params": params });
        self.ws
            .send(Message::Text(payload.to_string()))
            .await
            .map_err(|e| e.to_string())?;
        loop {
            let incoming = tokio::time::timeout(Duration::from_secs(20), self.ws.next())
                .await
                .map_err(|_| "CDP 响应超时".to_string())?;
            match incoming {
                Some(Ok(Message::Text(text))) => {
                    let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
                    if value["id"].as_u64() != Some(id) {
                        continue;
                    }
                    if let Some(error) = value.get("error") {
                        return Err(error.to_string());
                    }
                    return Ok(value.get("result").cloned().unwrap_or(Value::Null));
                }
                Some(Ok(_)) => continue,
                Some(Err(err)) => return Err(err.to_string()),
                None => return Err("CDP WebSocket 已关闭".into()),
            }
        }
    }

    pub(crate) async fn evaluate(&mut self, expression: &str) -> Result<Value, String> {
        let result = self
            .call(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "returnByValue": true,
                    "awaitPromise": false
                }),
            )
            .await?;
        if let Some(detail) = result["exceptionDetails"].as_object() {
            let text = detail["text"].as_str().unwrap_or("JavaScript 执行失败");
            // CDP sets text to the unhelpful "Uncaught"; the real message
            // lives in exception.description (e.g. an invalid selector).
            let desc = detail
                .get("exception")
                .and_then(|e| e["description"].as_str().or_else(|| e["value"].as_str()))
                .unwrap_or("");
            return Err(if desc.is_empty() {
                text.to_string()
            } else {
                format!("{}: {}", text, desc)
            });
        }
        Ok(result["result"]["value"].clone())
    }
}
