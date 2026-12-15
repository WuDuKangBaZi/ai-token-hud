pub mod api_test;
pub mod balance;
pub mod claude;
pub mod codebuddy;
pub mod codex;
pub mod gemini;
pub mod hub;
pub mod iflow;
pub mod importers;
pub mod kimi;
pub mod models;
pub mod openclaw;
pub mod opencode;
pub mod presets;
pub mod qwen;

pub use api_test::{ApiTestOutcome, ApiTestProtocol, ApiTestRequest, DEFAULT_API_TEST_PROMPT};
pub use balance::{BalanceOutcome, BalanceQueryMode, RelaySiteKind};
pub use hub::{ApiKeyEndpoint, ApiProtocol, ToolDeploymentOverride};

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use serde::{Deserialize, Serialize};

use crate::config::HudConfig;

static ID_SEQ: AtomicU64 = AtomicU64::new(1);

/// 支持本地配置文件切换的 9 个主流 AI 工具（覆盖 CLI 与共享本地配置的桌面端）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SwitchTool {
    Claude,
    Codex,
    Gemini,
    OpenCode,
    Qwen,
    Kimi,
    IFlow,
    CodeBuddy,
    OpenClaw,
}

impl SwitchTool {
    pub const ALL: [SwitchTool; 9] = [
        SwitchTool::Claude,
        SwitchTool::Codex,
        SwitchTool::Gemini,
        SwitchTool::OpenCode,
        SwitchTool::Qwen,
        SwitchTool::Kimi,
        SwitchTool::IFlow,
        SwitchTool::CodeBuddy,
        SwitchTool::OpenClaw,
    ];

    pub fn id(self) -> &'static str {
        match self {
            SwitchTool::Claude => "claude",
            SwitchTool::Codex => "codex",
            SwitchTool::Gemini => "gemini",
            SwitchTool::OpenCode => "opencode",
            SwitchTool::Qwen => "qwen",
            SwitchTool::Kimi => "kimi",
            SwitchTool::IFlow => "iflow",
            SwitchTool::CodeBuddy => "codebuddy",
            SwitchTool::OpenClaw => "openclaw",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "claude" | "claude-code" | "claude_code" => Some(SwitchTool::Claude),
            "codex" | "openai-codex" => Some(SwitchTool::Codex),
            "gemini" | "gemini-cli" => Some(SwitchTool::Gemini),
            "opencode" | "open-code" => Some(SwitchTool::OpenCode),
            "qwen" | "qwen-code" | "qwen_code" => Some(SwitchTool::Qwen),
            "kimi" | "kimi-code" | "kimi-cli" | "kimi_code" => Some(SwitchTool::Kimi),
            "iflow" | "iflow-cli" => Some(SwitchTool::IFlow),
            "codebuddy" | "workbuddy" | "code-buddy" => Some(SwitchTool::CodeBuddy),
            "openclaw" | "open-claw" => Some(SwitchTool::OpenClaw),
            _ => None,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            SwitchTool::Claude => "Claude Code",
            SwitchTool::Codex => "OpenAI Codex",
            SwitchTool::Gemini => "Gemini CLI",
            SwitchTool::OpenCode => "OpenCode",
            SwitchTool::Qwen => "Qwen Code",
            SwitchTool::Kimi => "Kimi Code",
            SwitchTool::IFlow => "iFlow CLI",
            SwitchTool::CodeBuddy => "CodeBuddy / WorkBuddy",
            SwitchTool::OpenClaw => "OpenClaw",
        }
    }
}

fn default_source() -> String {
    "manual".to_string()
}

fn default_codex_provider_key() -> String {
    "custom".to_string()
}

fn default_codex_wire_api() -> String {
    "responses".to_string()
}

fn default_codex_use_bearer_token() -> bool {
    true
}

fn default_opencode_npm() -> String {
    "@ai-sdk/openai-compatible".to_string()
}

fn default_kimi_provider_type() -> String {
    "openai_legacy".to_string()
}

fn default_openclaw_api_type() -> String {
    "openai-completions".to_string()
}

/// 单条渠道预设配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderProfile {
    pub id: String,
    pub tool: SwitchTool,
    pub name: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub is_official: bool,
    #[serde(default)]
    pub notes: String,
    #[serde(default = "default_source")]
    pub source: String,
    #[serde(default)]
    pub source_id: Option<String>,
    #[serde(default)]
    pub endpoint_id: Option<String>,
    #[serde(default)]
    pub balance_mode: BalanceQueryMode,

    // Claude Code 专属可选模型覆盖
    #[serde(default)]
    pub claude_opus_model: String,
    #[serde(default)]
    pub claude_sonnet_model: String,
    #[serde(default)]
    pub claude_haiku_model: String,

    // Codex 专属配置字段
    #[serde(default = "default_codex_provider_key")]
    pub codex_provider_key: String,
    #[serde(default = "default_codex_wire_api")]
    pub codex_wire_api: String,
    #[serde(default = "default_codex_use_bearer_token")]
    pub codex_use_bearer_token: bool,

    // OpenCode 专属配置字段
    #[serde(default)]
    pub opencode_provider_key: String,
    #[serde(default = "default_opencode_npm")]
    pub opencode_npm: String,
    #[serde(default)]
    pub extra_models: Vec<String>,

    // 国产 CLI / OpenClaw 扩展配置字段
    #[serde(default)]
    pub extra_provider_key: String,
    #[serde(default = "default_kimi_provider_type")]
    pub kimi_provider_type: String,
    #[serde(default = "default_openclaw_api_type")]
    pub openclaw_api_type: String,
    #[serde(default)]
    pub qwen_wire_api: String,
}

impl ProviderProfile {
    pub fn new(tool: SwitchTool, name: impl Into<String>) -> Self {
        Self {
            id: generate_profile_id(tool),
            tool,
            name: name.into(),
            base_url: String::new(),
            api_key: String::new(),
            model: String::new(),
            is_official: false,
            notes: String::new(),
            source: default_source(),
            source_id: None,
            endpoint_id: None,
            balance_mode: BalanceQueryMode::Auto,
            claude_opus_model: String::new(),
            claude_sonnet_model: String::new(),
            claude_haiku_model: String::new(),
            codex_provider_key: default_codex_provider_key(),
            codex_wire_api: default_codex_wire_api(),
            codex_use_bearer_token: default_codex_use_bearer_token(),
            opencode_provider_key: String::new(),
            opencode_npm: default_opencode_npm(),
            extra_models: Vec::new(),
            extra_provider_key: String::new(),
            kimi_provider_type: default_kimi_provider_type(),
            openclaw_api_type: default_openclaw_api_type(),
            qwen_wire_api: String::new(),
        }
    }
}

/// 所有工具的本地渠道仓库（落盘至 `~/.ai-token-hud/providers.json`）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProviderStore {
    #[serde(default)]
    pub profiles: Vec<ProviderProfile>,
    #[serde(default)]
    pub active_ids: HashMap<String, String>,
    #[serde(default)]
    pub endpoints: Vec<ApiKeyEndpoint>,
    #[serde(default)]
    pub relay_hosts: HashMap<String, RelaySiteKind>,
}

impl ProviderStore {
    pub fn store_path() -> PathBuf {
        HudConfig::app_dir().join("providers.json")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::store_path())
    }

    pub fn load_from(path: &Path) -> Self {
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(store) = serde_json::from_str::<Self>(&raw) {
                return store;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&Self::store_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("序列化 providers.json 失败: {}", e))?;
        atomic_write_file(path, &json, true)
    }

    pub fn profiles_for(&self, tool: SwitchTool) -> Vec<&ProviderProfile> {
        self.profiles.iter().filter(|p| p.tool == tool).collect()
    }

    pub fn active_id(&self, tool: SwitchTool) -> Option<&str> {
        self.active_ids.get(tool.id()).map(|s| s.as_str())
    }

    pub fn find_by_id(&self, id: &str) -> Option<&ProviderProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn upsert(&mut self, profile: ProviderProfile) {
        if let Some(existing) = self.profiles.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile;
        } else {
            self.profiles.push(profile);
        }
    }

    pub fn delete(&mut self, id: &str) -> bool {
        let linked = self
            .profiles
            .iter()
            .find(|p| p.id == id)
            .and_then(|p| p.endpoint_id.clone().map(|ep_id| (p.tool, ep_id)));
        let before = self.profiles.len();
        self.profiles.retain(|p| p.id != id);
        self.active_ids.retain(|_, v| v != id);
        if let Some((tool, ep_id)) = linked
            && let Some(ep) = self.endpoints.iter_mut().find(|e| e.id == ep_id)
        {
            ep.target_tools.retain(|t| *t != tool);
            ep.tool_overrides.remove(tool.id());
        }
        self.profiles.len() != before
    }

    pub fn set_active(&mut self, tool: SwitchTool, id: &str) {
        self.active_ids
            .insert(tool.id().to_string(), id.to_string());
    }
}

/// 当前磁盘配置文件的实时快照
#[derive(Debug, Clone)]
pub struct LiveConfigSnapshot {
    pub installed: bool,
    pub config_paths: Vec<PathBuf>,
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub has_api_key: bool,
    pub is_official: bool,
    pub has_official_oauth: bool,
    pub local_proxy_detected: bool,
    pub summary: String,
}

impl LiveConfigSnapshot {
    pub fn empty(_tool: SwitchTool, installed: bool, config_paths: Vec<PathBuf>) -> Self {
        Self {
            installed,
            config_paths,
            base_url: None,
            model: None,
            has_api_key: false,
            is_official: false,
            has_official_oauth: false,
            local_proxy_detected: false,
            summary: String::new(),
        }
    }
}

/// 统一的工具本地配置适配器接口
pub trait ToolSwitcher {
    fn config_paths(&self, home: &Path) -> Vec<PathBuf>;
    fn is_installed(&self, home: &Path) -> bool;
    fn read_live(&self, home: &Path) -> LiveConfigSnapshot;
    fn capture_live_profile(&self, home: &Path) -> Option<ProviderProfile>;
    fn apply_profile(
        &self,
        home: &Path,
        backup_root: &Path,
        profile: &ProviderProfile,
    ) -> Result<Vec<PathBuf>, String>;
}

pub fn adapter(tool: SwitchTool) -> Box<dyn ToolSwitcher> {
    match tool {
        SwitchTool::Claude => Box::new(claude::ClaudeSwitcher),
        SwitchTool::Codex => Box::new(codex::CodexSwitcher),
        SwitchTool::Gemini => Box::new(gemini::GeminiSwitcher),
        SwitchTool::OpenCode => Box::new(opencode::OpenCodeSwitcher),
        SwitchTool::Qwen => Box::new(qwen::QwenSwitcher),
        SwitchTool::Kimi => Box::new(kimi::KimiSwitcher),
        SwitchTool::IFlow => Box::new(iflow::IFlowSwitcher),
        SwitchTool::CodeBuddy => Box::new(codebuddy::CodeBuddySwitcher),
        SwitchTool::OpenClaw => Box::new(openclaw::OpenClawSwitcher),
    }
}

/// 零子进程检查目录列表中是否存在给定命令的可执行文件
pub fn find_executable_in_dirs(names: &[&str], search_dirs: &[PathBuf]) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    const EXTS: &[&str] = &["", ".exe", ".cmd", ".bat"];
    #[cfg(not(target_os = "windows"))]
    const EXTS: &[&str] = &[""];

    for dir in search_dirs {
        if !dir.is_dir() {
            continue;
        }
        for name in names {
            for ext in EXTS {
                let candidate = dir.join(format!("{}{}", name, ext));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// 返回待扫描的可执行文件目录列表（`cfg!(test)` 下不读取宿主 `PATH`，保证单测隔离）
pub fn default_executable_search_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if !cfg!(test) {
        if let Some(path_var) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&path_var));
        }
    }
    #[cfg(target_os = "windows")]
    {
        dirs.push(home.join("AppData").join("Roaming").join("npm"));
        dirs.push(home.join("AppData").join("Local").join("Programs"));
        dirs.push(home.join("scoop").join("shims"));
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".cargo").join("bin"));
    }
    #[cfg(not(target_os = "windows"))]
    {
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".npm-global").join("bin"));
        dirs.push(home.join(".cargo").join("bin"));
        dirs.push(home.join(".bun").join("bin"));
    }
    dirs
}

pub fn is_cli_installed(home: &Path, bin_names: &[&str]) -> bool {
    let search_dirs = default_executable_search_dirs(home);
    find_executable_in_dirs(bin_names, &search_dirs).is_some()
}

pub fn default_home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

pub fn default_backup_root() -> PathBuf {
    HudConfig::app_dir().join("switcher_backups")
}

pub fn generate_profile_id(tool: SwitchTool) -> String {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{}-{}-{}", tool.id(), ts, seq)
}

pub use crate::fs_util::atomic_write_file;

/// 首次修改前自动将原配置备份至 `<backup_root>/<tool_id>/<filename>.initial.bak`
pub fn backup_file_once(src: &Path, backup_root: &Path, tool_id: &str) -> Result<(), String> {
    if !src.exists() {
        return Ok(());
    }
    let file_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");
    let dir = backup_root.join(tool_id);
    let dest = dir.join(format!("{}.initial.bak", file_name));
    if dest.exists() {
        return Ok(());
    }
    fs::create_dir_all(&dir)
        .map_err(|e| format!("创建备份目录失败 ({}): {}", dir.display(), e))?;
    fs::copy(src, &dest).map_err(|e| {
        format!(
            "备份初始配置失败 ({} -> {}): {}",
            src.display(),
            dest.display(),
            e
        )
    })?;
    Ok(())
}

/// 判断地址是否指向本机代理/网关（例如 CC Switch 本地代理端口）
pub fn is_local_proxy_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
    }
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let authority = without_scheme.split('/').next().unwrap_or(without_scheme);
    let host = if let Some(rest) = authority.strip_prefix('[') {
        rest.split(']').next().unwrap_or(rest)
    } else {
        authority.split(':').next().unwrap_or(authority)
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "0.0.0.0" | "::1"
    )
}

/// API Key 脱敏展示
pub fn mask_secret(secret: &str) -> String {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let prefix: String = chars[..4].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{}••••{}", prefix, suffix)
}

/// 将任意名称清洗为安全的 TOML / JSON provider key（仅保留 ASCII 字母数字与 `_`/`-`）
pub fn sanitize_toml_key(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else if (ch.is_whitespace() || ch == '.') && !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        "custom".to_string()
    } else {
        out
    }
}

/// 移除 JSONC 中的可选 UTF-8 BOM、`//` 与 `/* ... */` 注释以及对象/数组尾随逗号（严格保留字符串字面量内部内容）
pub fn strip_jsonc_comments(input: &str) -> String {
    let trimmed_bom = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut no_comments = String::with_capacity(trimmed_bom.len());
    let mut chars = trimmed_bom.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;

    while let Some(c) = chars.next() {
        if in_string {
            no_comments.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }

        if c == '"' {
            in_string = true;
            no_comments.push(c);
        } else if c == '/' {
            match chars.peek() {
                Some('/') => {
                    chars.next();
                    while let Some(&nc) = chars.peek() {
                        if nc == '\n' {
                            break;
                        }
                        chars.next();
                    }
                }
                Some('*') => {
                    chars.next();
                    while let Some(nc) = chars.next() {
                        if nc == '*' && chars.peek() == Some(&'/') {
                            chars.next();
                            break;
                        }
                        if nc == '\n' {
                            no_comments.push('\n');
                        }
                    }
                }
                _ => no_comments.push(c),
            }
        } else {
            no_comments.push(c);
        }
    }

    let mut out = String::with_capacity(no_comments.len());
    let bytes = no_comments.as_bytes();
    let mut i = 0;
    in_string = false;
    escaped = false;
    while i < bytes.len() {
        let ch = no_comments[i..].chars().next().unwrap();
        let ch_len = ch.len_utf8();
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += ch_len;
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            i += ch_len;
            continue;
        }
        if ch == ',' {
            let mut j = i + ch_len;
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\t' | b'\r' | b'\n') {
                j += 1;
            }
            if j < bytes.len() && matches!(bytes[j], b'}' | b']') {
                i += ch_len;
                continue;
            }
        }
        out.push(ch);
        i += ch_len;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_local_proxy_detection_and_masking() {
        assert!(is_local_proxy_url("http://127.0.0.1:3425"));
        assert!(is_local_proxy_url("http://localhost:57321/v1"));
        assert!(is_local_proxy_url("http://[::1]:8080"));
        assert!(!is_local_proxy_url("https://api.yunqiao.me"));
        assert!(!is_local_proxy_url(""));

        assert_eq!(mask_secret(""), "");
        assert_eq!(mask_secret("short"), "••••••••");
        assert_eq!(mask_secret("sk-1234567890abcd"), "sk-1••••abcd");
    }

    #[test]
    fn test_strip_jsonc_preserves_urls_in_strings() {
        let src = r#"{
  // top comment
  "url": "https://opencode.ai/config.json", /* inline */
  "note": "keep // inside string"
}"#;
        let cleaned = strip_jsonc_comments(src);
        let parsed: serde_json::Value = serde_json::from_str(&cleaned).unwrap();
        assert_eq!(parsed["url"], "https://opencode.ai/config.json");
        assert_eq!(parsed["note"], "keep // inside string");

        let jsonc_trailing = "\u{feff}{\n  \"arr\": [\"a\", \"b\", // cmt\n  ],\n  \"obj\": { \"literal\": \"keep , } and , ]\", /* end */ },\n}";
        let cleaned2 = strip_jsonc_comments(jsonc_trailing);
        let parsed2: serde_json::Value = serde_json::from_str(&cleaned2).unwrap();
        assert_eq!(parsed2["arr"], serde_json::json!(["a", "b"]));
        assert_eq!(parsed2["obj"]["literal"], "keep , } and , ]");
    }

    #[test]
    fn test_sanitize_toml_key() {
        assert_eq!(sanitize_toml_key("custom"), "custom");
        assert_eq!(sanitize_toml_key("My Provider.v1"), "My_Provider_v1");
        assert_eq!(sanitize_toml_key("中文名"), "custom");
        assert_eq!(sanitize_toml_key("  "), "custom");
    }

    #[test]
    fn test_find_executable_in_dirs_and_profile_compat() {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_mod_exec_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let bin_dir = dir.join(".local").join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        #[cfg(target_os = "windows")]
        let bin_file = bin_dir.join("qwen.cmd");
        #[cfg(not(target_os = "windows"))]
        let bin_file = bin_dir.join("qwen");
        fs::write(&bin_file, b"echo qwen").unwrap();

        assert!(is_cli_installed(&dir, &["qwen"]));
        assert!(!is_cli_installed(&dir, &["nonexistent_tool_xyz"]));

        // 旧版 ProviderProfile JSON（无国产扩展字段）反序列化兼容
        let legacy = r#"{"id":"p1","tool":"claude","name":"Old"}"#;
        let parsed: ProviderProfile = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.kimi_provider_type, "openai_legacy");
        assert_eq!(parsed.openclaw_api_type, "openai-completions");
        assert!(parsed.extra_provider_key.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
