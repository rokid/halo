//! Distribution of the `rokid-agent-adapter` skill.
//!
//! The skill files are embedded at compile time, so the packaged App can hand
//! out a self-contained skill folder without shipping a separate installer or
//! requiring the source checkout to be present.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const SKILL_NAME: &str = "rokid-agent-adapter";
const SKILL_MD: &str = include_str!("../../../skills/rokid-agent-adapter/SKILL.md");
const ADAPTER_PY: &str = include_str!("../../../skills/rokid-agent-adapter/scripts/adapter.py");
const TEMPLATE_JS: &str = include_str!("../../agent-contract/adapter.template.js");
const PROMPT_TXT: &str = include_str!("../../../skills/rokid-agent-adapter/PROMPT.txt");

/// The very short prompt the user pastes into a native agent. The App fills in
/// the CDP port so the skill can go straight to `adapter.py quick`.

/// Skill roots of desktop native agents that read local skill folders.
const SKILL_ROOTS: [&str; 4] = [
    ".codebuddy/skills",
    ".workbuddy/skills",
    ".qoder/skills",
    ".claude/skills",
];

pub fn prompt(port: u16) -> String {
    // A trailing newline would act as Enter when inserted into a composer.
    PROMPT_TXT.trim().replace("{port}", &port.to_string())
}

fn bundle(dir: &Path) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(dir.join("scripts")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir.join("agent-contract")).map_err(|e| e.to_string())?;
    let files = [
        ("SKILL.md", SKILL_MD),
        ("PROMPT.txt", PROMPT_TXT),
        ("scripts/adapter.py", ADAPTER_PY),
        ("agent-contract/adapter.template.js", TEMPLATE_JS),
    ];
    let mut written = Vec::new();
    for (rel, content) in files {
        let path = dir.join(rel);
        std::fs::write(&path, content)
            .map_err(|e| format!("写入 {} 失败: {}", path.display(), e))?;
        written.push(path.to_string_lossy().to_string());
    }
    Ok(written)
}

fn downloads_dir() -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or("无法定位用户目录")?;
    Ok(home.join("Downloads").join(SKILL_NAME))
}

/// Write the skill folder to `destination/<skill name>` (default Downloads).
pub fn export(destination: Option<String>) -> Result<Value, String> {
    let dir = match destination.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        Some(parent) => PathBuf::from(parent).join(SKILL_NAME),
        None => downloads_dir()?,
    };
    let files = bundle(&dir)?;
    Ok(json!({ "path": dir.to_string_lossy(), "files": files }))
}

/// Install into every native agent skill root that already exists on this Mac.
/// Apps that do not expose a skill folder are skipped; the bundle is dropped
/// into Downloads in that case so it can still be installed by hand.
pub fn install() -> Result<Value, String> {
    let home = dirs::home_dir().ok_or("无法定位用户目录")?;
    let mut installed: Vec<String> = Vec::new();
    for root in SKILL_ROOTS {
        let parent = home.join(root);
        if !parent.is_dir() {
            continue;
        }
        let dir = parent.join(SKILL_NAME);
        bundle(&dir)?;
        installed.push(dir.to_string_lossy().to_string());
    }
    let downloaded = if installed.is_empty() {
        let dir = downloads_dir()?;
        bundle(&dir)?;
        Some(dir.to_string_lossy().to_string())
    } else {
        None
    };
    Ok(json!({ "installed": installed, "downloaded": downloaded }))
}
