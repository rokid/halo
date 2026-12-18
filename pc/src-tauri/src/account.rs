use crate::config::AccountConfig;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, ACCEPT_LANGUAGE, CONTENT_TYPE, ORIGIN, REFERER, USER_AGENT};
use reqwest::Client;
use serde_json::{json, Value};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SMS_URL: &str = "https://account-center.rokid.com/sms/token/mobile.do";
const LOGIN_URL: &str = "https://account-center.rokid.com/tokenLogin.do";
const USER_INFO_URL: &str = "https://account-center.rokid.com/v3/accountsNoVoiceAuthed.do";
const DEVICE_IP_URL: &str = "https://device-info-service.rokid.com/devices/netInfo";
const DEVICE_TYPE_ID: &str = "BEC65FC0F5CA4B22A7A1E38860714C33";
const WHITELIST_ADD_URL: &str = "https://device-center.rokid.com/device/alienDeviceWhiteList/add";
const WHITELIST_REMOVE_URL: &str = "https://device-center.rokid.com/device/alienDeviceWhiteList/remove";
const ACCESS_KEY: &str = "8327a209-e658-11e8-98d1-fa163e755d08";
const USER_AGENT_VALUE: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36";

fn timetag() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn headers(token: Option<&str>) -> Result<HeaderMap, String> {
    let mut map = HeaderMap::new();
    map.insert(ACCEPT, HeaderValue::from_static("application/json, text/plain, */*"));
    map.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("zh-CN,zh;q=0.9"));
    map.insert(CONTENT_TYPE, HeaderValue::from_static("application/json;charset=UTF-8"));
    map.insert(ORIGIN, HeaderValue::from_static("https://account-web.rokid.com"));
    map.insert(REFERER, HeaderValue::from_static("https://account-web.rokid.com/"));
    map.insert(USER_AGENT, HeaderValue::from_static(USER_AGENT_VALUE));
    map.insert("deviceType", HeaderValue::from_static("web-n"));
    map.insert("type", HeaderValue::from_static("web-n"));
    map.insert("Sec-Fetch-Dest", HeaderValue::from_static("empty"));
    map.insert("Sec-Fetch-Mode", HeaderValue::from_static("cors"));
    map.insert("Sec-Fetch-Site", HeaderValue::from_static("same-site"));
    map.insert(
        "timetag",
        HeaderValue::from_str(&timetag().to_string()).map_err(|e| e.to_string())?,
    );
    map.insert(
        "access_token",
        HeaderValue::from_str(token.unwrap_or("undefined")).map_err(|e| e.to_string())?,
    );
    Ok(map)
}

fn client() -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())
}

async fn response_value(response: reqwest::Response) -> Result<Value, String> {
    let status = response.status();
    let text = response.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("账号接口返回 {}: {}", status, &text[..text.len().min(400)]));
    }
    let value: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text }));
    if let Some(message) = error_message(&value) {
        return Err(message);
    }
    Ok(value)
}

fn is_success_code(value: &str) -> bool {
    matches!(
        value.trim(),
        "0" | "00" | "200" | "success" | "SUCCESS" | "Success" | "ok" | "OK" | "Ok" | "成功" | "true"
    )
}

fn is_error_code(value: &str) -> bool {
    let lower = value.trim().to_ascii_lowercase();
    lower.contains("fail")
        || lower.contains("error")
        || lower.contains("invalid")
        || lower.contains("unauthor")
        || lower.contains("expire")
        || lower.contains("forbid")
        || lower.contains("失败")
        || lower.contains("异常")
}

fn error_message(value: &Value) -> Option<String> {
    let success = value.get("success").and_then(Value::as_bool);
    let code = value.get("code").or_else(|| value.get("ret"));
    let failed = if success == Some(false) {
        true
    } else {
        match code {
            Some(Value::Number(number)) => number
                .as_i64()
                .map(|v| v != 0 && v != 200)
                .unwrap_or(false),
            Some(Value::String(text)) => {
                let text = text.trim();
                if text.is_empty() || is_success_code(text) {
                    false
                } else if text.chars().all(|c| c.is_ascii_digit()) {
                    text != "0" && text != "200"
                } else {
                    is_error_code(text)
                }
            }
            Some(Value::Bool(flag)) => !*flag,
            _ => false,
        }
    };
    if !failed {
        return None;
    }
    for key in ["message", "msg", "errorMsg", "error"] {
        if let Some(text) = value.get(key).and_then(Value::as_str) {
            if !text.is_empty() {
                return Some(text.to_string());
            }
        }
    }
    Some("账号接口返回失败".into())
}

fn find_string(value: &Value, keys: &[&str], depth: usize) -> Option<String> {
    if depth > 5 {
        return None;
    }
    if let Some(object) = value.as_object() {
        for key in keys {
            if let Some(text) = object.get(*key).and_then(Value::as_str) {
                if !text.is_empty() && text != "undefined" && text != "null" {
                    return Some(text.to_string());
                }
            }
        }
        for nested in object.values() {
            if let Some(found) = find_string(nested, keys, depth + 1) {
                return Some(found);
            }
        }
    }
    None
}

pub async fn send_code(mobile: &str) -> Result<Value, String> {
    let mobile = mobile.trim();
    if mobile.is_empty() {
        return Err("请输入手机号".into());
    }
    let body = json!({
        "mobile": mobile,
        "sceneType": "login",
        "regionCode": "+86",
        "sourceId": "rokid-air",
        "accessKey": ACCESS_KEY,
        "timeOut": 5
    });
    let response = client()?
        .post(SMS_URL)
        .headers(headers(None)?)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("发送验证码失败: {}", e))?;
    response_value(response).await
}

pub async fn login(mobile: &str, code: &str) -> Result<AccountConfig, String> {
    let mobile = mobile.trim();
    let code = code.trim();
    if mobile.is_empty() || code.is_empty() {
        return Err("请输入手机号和验证码".into());
    }
    let body = json!({
        "deviceOs": "Mac OS 10.15.7",
        "deviceType": "PC",
        "deviceSolution": "Chrome 158.0.0.0",
        "userName": mobile,
        "token": code,
        "loginType": 2
    });
    let response = client()?
        .post(LOGIN_URL)
        .headers(headers(None)?)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("登录失败: {}", e))?;
    let value = response_value(response).await?;

    let token = find_string(
        &value,
        &["access_token", "accessToken", "token", "sessionToken"],
        0,
    )
    .ok_or_else(|| format!("登录响应未找到 access_token: {}", value))?;
    let user_id = find_string(
        &value,
        &["accountId", "userId", "user_id", "account_id", "uid"],
        0,
    )
    .unwrap_or_default();
    let nickname = find_string(
        &value,
        &["nickName", "nickname", "userName", "name"],
        0,
    )
    .unwrap_or_default();

    let mut account = AccountConfig {
        user_id,
        token,
        mobile: mobile.to_string(),
        nickname,
    };
    if account.user_id.is_empty() || account.nickname.is_empty() {
        if let Ok(info) = user_info(&account).await {
            if account.user_id.is_empty() {
                account.user_id = find_string(
                    &info,
                    &["userId", "accountId", "user_id", "account_id", "uid"],
                    0,
                ).unwrap_or_default();
            }
            if account.nickname.is_empty() {
                account.nickname = find_string(
                    &info,
                    &["userName", "nickName", "nickname", "name"],
                    0,
                ).unwrap_or_default();
            }
        }
    }
    Ok(account)
}

pub async fn user_info(account: &AccountConfig) -> Result<Value, String> {
    if account.token.trim().is_empty() {
        return Err("尚未登录，token 为空".into());
    }
    let response = client()?
        .get(USER_INFO_URL)
        .headers(headers(Some(account.token.trim()))?)
        .send()
        .await
        .map_err(|e| format!("获取用户信息失败: {}", e))?;
    response_value(response).await
}

pub async fn device_ips(account: &AccountConfig) -> Result<Vec<Value>, String> {
    let mut user_id = account.user_id.trim().to_string();
    if user_id.is_empty() {
        let info = user_info(account).await?;
        user_id = find_string(&info, &["userId", "accountId", "user_id", "account_id", "uid"], 0)
            .ok_or_else(|| "接口未返回 userId，请重新登录".to_string())?;
    }
    let url = format!(
        "{}?userId={}&deviceTypeId={}",
        DEVICE_IP_URL, user_id, DEVICE_TYPE_ID
    );
    let response = client()?
        .get(&url)
        .headers(headers(Some(account.token.trim()))?)
        .send()
        .await
        .map_err(|e| format!("获取设备列表失败: {}", e))?;
    let value = response_value(response).await?;
    let items = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "设备列表接口未返回 data 数组".to_string())?;
    let mut result = Vec::new();
    for item in items {
        let ip = item.get("ip").and_then(Value::as_str).unwrap_or("").trim();
        if ip.is_empty() {
            continue;
        }
        result.push(json!({
            "ip": ip,
            "deviceId": item.get("deviceId").and_then(Value::as_str).unwrap_or(""),
            "wifi": item.get("wifi").and_then(Value::as_str).unwrap_or(""),
            "updatedAt": item.get("updated_at").and_then(Value::as_i64).unwrap_or(0),
        }));
    }
    Ok(result)
}

async fn whitelist(url: &str, sn: &str, token: &str) -> Result<(), String> {
    if sn.trim().is_empty() {
        return Ok(());
    }
    if token.trim().is_empty() {
        return Err("白名单接口需要 access_token".into());
    }
    let mut map = HeaderMap::new();
    map.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    map.insert(
        "access_token",
        HeaderValue::from_str(token.trim()).map_err(|e| e.to_string())?,
    );
    let response = client()?
        .post(url)
        .headers(map)
        .json(&json!({ "deviceSn": sn.trim() }))
        .send()
        .await
        .map_err(|e| format!("白名单请求失败: {}", e))?;
    response_value(response).await.map(|_| ())
}

pub async fn add_whitelist(sn: &str, token: &str) -> Result<(), String> {
    whitelist(WHITELIST_ADD_URL, sn, token).await
}

pub async fn remove_whitelist(sn: &str, token: &str) -> Result<(), String> {
    whitelist(WHITELIST_REMOVE_URL, sn, token).await
}

/// TODO: report_device_sn was the old placeholder; whitelist add/remove now
/// covers device binding. Keep this hook for the richer token/user_id/sn API.
#[allow(dead_code)]
pub fn report_device_sn(_sn: &str, _account: &AccountConfig) {
    // Placeholder: no network call until the richer endpoint is confirmed.
}

#[cfg(test)]
mod tests {
    use super::error_message;
    use serde_json::json;

    #[test]
    fn success_text_code_is_not_an_error() {
        assert_eq!(error_message(&json!({ "code": "成功", "message": "成功" })), None);
        assert_eq!(error_message(&json!({ "ret": "SUCCESS", "msg": "ok" })), None);
        assert_eq!(error_message(&json!({ "code": 200, "message": "成功" })), None);
    }

    #[test]
    fn real_error_codes_are_reported() {
        assert_eq!(
            error_message(&json!({ "code": 401, "message": "token 无效" })),
            Some("token 无效".into())
        );
        assert_eq!(
            error_message(&json!({ "success": false, "msg": "参数错误" })),
            Some("参数错误".into())
        );
    }
}
