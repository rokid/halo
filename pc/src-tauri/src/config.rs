use rand::distributions::Alphanumeric;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceConfig {
    pub ip: String,
    pub sn: String,
    pub package_name: String,
    pub launch_activity: String,
    pub adb_port: u16,
}
impl Default for DeviceConfig {
    fn default() -> Self {
        Self {
            ip: String::new(),
            sn: String::new(),
            package_name: "cn.rokid.bridge".into(),
            launch_activity: ".MainActivity".into(),
            adb_port: 5555,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WsConfig {
    pub host: String,
    pub port: u16,
    pub account_token: String,
    /// Device serial number from `adb shell getprop ro.serialno`.
    /// Replaces the token as the WS identity.
    pub device_sn: String,
    pub auth_timeout_ms: u64,
    pub ping_interval_ms: u64,
}
impl Default for WsConfig {
    fn default() -> Self {
        Self {
            host: "0.0.0.0".into(),
            port: 18766,
            account_token: String::new(),
            device_sn: String::new(),
            auth_timeout_ms: 5000,
            ping_interval_ms: 10000,
        }
    }
}

/// Pre-filled in the console's tool editor; users can add or change tools.
pub const DEFAULT_TOOLS_JSON: &str = r#"[
  {
    "type": "function",
    "function": {
      "name": "set_volume",
      "description": "调整音箱音量。action 为 up/down/mute/unmute/set，set 时用 value 指定 0-100 的百分比。",
      "parameters": {
        "type": "object",
        "properties": {
          "action": { "type": "string", "enum": ["up", "down", "mute", "unmute", "set"] },
          "value": { "type": "integer", "minimum": 0, "maximum": 100 }
        },
        "required": ["action"]
      }
    }
  },
  {
    "type": "function",
    "function": {
      "name": "take_photo",
      "description": "使用音箱摄像头拍照。action 为 start/stop，start 时 continuous 控制是否连续取帧。",
      "parameters": {
        "type": "object",
        "properties": {
          "action": { "type": "string", "enum": ["start", "stop"] },
          "continuous": { "type": "boolean" }
        },
        "required": ["action"]
      }
    }
  }
]"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub temperature: f64,
    pub max_tokens: u32,
    pub system_prompt: String,
    pub timeout_ms: u64,
    pub default_backend: String,
    /// User-editable OpenAI `tools` array. Empty or invalid means no tools.
    /// The function name is used as the device command `type` over WebSocket.
    pub tools_json: String,
    /// Maximum model round-trips in one harness turn, including tool results.
    pub max_tool_rounds: u32,
    /// Accept base64 image frames and attach them to the next chat request.
    pub vision_enabled: bool,
    /// Timeout for a `command` frame waiting for its `command_result`.
    pub command_timeout_ms: u64,
}
impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.deepseek.com/v1".into(),
            api_key: String::new(),
            model: "deepseek-chat".into(),
            temperature: 0.7,
            max_tokens: 2048,
            system_prompt: "你是 Rokid语音助手，请用简洁自然的中文回答。".into(),
            timeout_ms: 60000,
            default_backend: "llm".into(),
            tools_json: DEFAULT_TOOLS_JSON.trim().into(),
            max_tool_rounds: 4,
            vision_enabled: true,
            command_timeout_ms: 8000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AccountConfig {
    pub user_id: String,
    pub token: String,
    pub mobile: String,
    pub nickname: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AppConfig {
    pub device: DeviceConfig,
    pub ws: WsConfig,
    pub llm: LlmConfig,
    pub account: AccountConfig,
}

/// 实际选中的处理后端：llm 或某个动态 native agent id。
/// Android 侧仍由 `agent::ui_backend` 映射成 llm / qoder / workbuddy。
pub fn active_backend(cfg: &AppConfig) -> String {
    let backend = cfg.llm.default_backend.trim();
    if backend.is_empty() { "llm".into() } else { backend.into() }
}

pub fn config_dir() -> PathBuf {
    let base = dirs::data_dir()
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")));
    let dir = base.join("rokid-halo");
    // One-time migration from the previous project name so existing device
    // settings and the WS token survive the rename.
    let legacy = base.join("rokid-alien").join("config.json");
    let current = dir.join("config.json");
    if !current.exists() && legacy.exists() {
        let _ = std::fs::create_dir_all(&dir);
        // Copy instead of move: the parent app and the ws-worker can both
        // start before either migration finishes, and the old file stays as
        // a backup.
        let _ = std::fs::copy(&legacy, &current);
    }
    dir
}

pub fn config_file() -> PathBuf {
    config_dir().join("config.json")
}

pub fn gen_token() -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect()
}

pub fn load() -> AppConfig {
    let file = config_file();
    if let Ok(text) = std::fs::read_to_string(&file) {
        if let Ok(cfg) = serde_json::from_str::<AppConfig>(&text) {
            return cfg;
        }
    }
    let cfg = AppConfig::default();
    let _ = save(&cfg);
    cfg
}

pub fn save(cfg: &AppConfig) -> Result<(), String> {
    let dir = config_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tmp = dir.join("config.json.tmp");
    let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, config_file()).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(config_file(), std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}
