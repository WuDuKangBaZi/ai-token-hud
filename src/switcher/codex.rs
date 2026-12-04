use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use serde_json::{json, Map, Value};
use toml_edit::{DocumentMut, Item, Table};

use super::{
    atomic_write_file, backup_file_once, is_cli_installed, is_local_proxy_url, sanitize_toml_key,
    LiveConfigSnapshot, ProviderProfile, SwitchTool, ToolSwitcher,
};

pub struct CodexSwitcher;

impl CodexSwitcher {
    const MANAGED_CATALOG_FILENAME: &str = "ai-token-hud-model-catalog.json";

    fn config_toml_path(home: &Path) -> PathBuf {
        home.join(".codex").join("config.toml")
    }

    fn auth_json_path(home: &Path) -> PathBuf {
        home.join(".codex").join("auth.json")
    }

    fn managed_catalog_path(home: &Path) -> PathBuf {
        home.join(".codex").join(Self::MANAGED_CATALOG_FILENAME)
    }

    fn is_managed_model_catalog(path_str: &str) -> bool {
        let lower = path_str.to_ascii_lowercase();
        lower.contains("cc-switch-model-catalog") || lower.contains("ai-token-hud-model-catalog")
    }

    fn collect_catalog_models(profile: &ProviderProfile) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut push_unique = |raw: &str| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return;
            }
            if seen.insert(trimmed.to_ascii_lowercase()) {
                out.push(trimmed.to_string());
            }
        };
        push_unique(&profile.model);
        for extra in &profile.extra_models {
            push_unique(extra);
        }
        out
    }

    fn build_model_catalog_json(models: &[String]) -> Result<String, String> {
        let entries: Vec<Value> = models
            .iter()
            .enumerate()
            .map(|(idx, id)| {
                json!({
                    "additional_speed_tiers": [],
                    "auto_compact_token_limit": 244800,
                    "availability_nux": Value::Null,
                    "base_instructions": "You are Codex, a coding agent. You and the user share the same workspace and collaborate to achieve the user's goals.",
                    "context_window": 272000,
                    "default_reasoning_level": "high",
                    "default_reasoning_summary": "none",
                    "description": id,
                    "display_name": id,
                    "effective_context_window_percent": 95,
                    "experimental_supported_tools": [],
                    "input_modalities": ["text", "image"],
                    "max_context_window": 272000,
                    "priority": (idx + 1) as u64,
                    "service_tiers": [],
                    "shell_type": "shell_command",
                    "slug": id,
                    "support_verbosity": false,
                    "supported_in_api": true,
                    "supported_reasoning_levels": [
                        {
                            "description": "Fast responses with lighter reasoning",
                            "effort": "low"
                        },
                        {
                            "description": "Balances speed and reasoning depth for everyday tasks",
                            "effort": "medium"
                        },
                        {
                            "description": "Greater reasoning depth for complex problems",
                            "effort": "high"
                        },
                        {
                            "description": "Extra high reasoning depth for complex problems",
                            "effort": "xhigh"
                        },
                        {
                            "description": "Maximum reasoning depth for the hardest problems",
                            "effort": "max"
                        }
                    ],
                    "supports_image_detail_original": false,
                    "supports_parallel_tool_calls": false,
                    "supports_reasoning_summaries": true,
                    "supports_search_tool": false,
                    "truncation_policy": {
                        "limit": 10000,
                        "mode": "bytes"
                    },
                    "upgrade": Value::Null,
                    "visibility": "list"
                })
            })
            .collect();
        serde_json::to_string_pretty(&json!({ "models": entries }))
            .map_err(|e| format!("序列化 Codex 模型目录失败: {}", e))
    }

    fn read_catalog_model_slugs(path: &Path) -> Vec<String> {
        let Ok(raw) = fs::read_to_string(path) else {
            return Vec::new();
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            return Vec::new();
        };
        let Some(arr) = val.get("models").and_then(|v| v.as_array()) else {
            return Vec::new();
        };
        arr.iter()
            .filter_map(|item| {
                item.get("slug")
                    .and_then(|v| v.as_str())
                    .or_else(|| item.get("display_name").and_then(|v| v.as_str()))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .collect()
    }

    fn read_toml_doc(path: &Path) -> Result<DocumentMut, String> {
        if !path.exists() {
            return Ok(DocumentMut::new());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("读取 Codex config.toml 失败 ({}): {}", path.display(), e))?;
        if raw.trim().is_empty() {
            return Ok(DocumentMut::new());
        }
        raw.parse::<DocumentMut>()
            .map_err(|e| format!("解析 Codex config.toml 失败: {}", e))
    }

    fn read_auth_object(path: &Path) -> Result<Map<String, Value>, String> {
        if !path.exists() {
            return Ok(Map::new());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("读取 Codex auth.json 失败 ({}): {}", path.display(), e))?;
        if raw.trim().is_empty() {
            return Ok(Map::new());
        }
        let val: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("解析 Codex auth.json 失败: {}", e))?;
        match val {
            Value::Object(map) => Ok(map),
            _ => Err("Codex auth.json 根节点不是 JSON 对象".to_string()),
        }
    }
    fn write_auth_object(path: &Path, auth_map: &Map<String, Value>) -> Result<(), String> {
        let formatted = serde_json::to_string_pretty(auth_map)
            .map_err(|e| format!("序列化 Codex auth.json 失败: {}", e))?;
        atomic_write_file(path, &formatted, true)
    }

    fn set_auth_api_key(auth_map: &mut Map<String, Value>, api_key: &str) {
        auth_map.insert(
            "OPENAI_API_KEY".to_string(),
            Value::String(api_key.trim().to_string()),
        );
        auth_map.insert("auth_mode".to_string(), Value::String("apikey".to_string()));
    }

    fn sync_model_catalog(
        doc: &mut DocumentMut,
        home: &Path,
        profile: &ProviderProfile,
    ) -> Result<Option<PathBuf>, String> {
        let managed_path = Self::managed_catalog_path(home);
        if profile.is_official {
            doc.remove("model_catalog_json");
            let _ = fs::remove_file(&managed_path);
            return Ok(None);
        }

        if let Some(existing) = doc.get("model_catalog_json").and_then(|v| v.as_str()) {
            if !Self::is_managed_model_catalog(existing) {
                return Ok(None);
            }
        }

        let catalog_models = Self::collect_catalog_models(profile);
        if catalog_models.is_empty() {
            doc.remove("model_catalog_json");
            return Ok(None);
        }

        let catalog_json = Self::build_model_catalog_json(&catalog_models)?;
        atomic_write_file(&managed_path, &catalog_json, false)?;
        doc["model_catalog_json"] = toml_edit::value(managed_path.to_string_lossy().as_ref());
        Ok(Some(managed_path))
    }
}

impl ToolSwitcher for CodexSwitcher {
    fn config_paths(&self, home: &Path) -> Vec<PathBuf> {
        vec![Self::config_toml_path(home), Self::auth_json_path(home)]
    }

    fn is_installed(&self, home: &Path) -> bool {
        is_cli_installed(home, &["codex"])
            || Self::config_toml_path(home).is_file()
            || Self::auth_json_path(home).is_file()
    }

    fn read_live(&self, home: &Path) -> LiveConfigSnapshot {
        let installed = self.is_installed(home);
        let paths = self.config_paths(home);
        let mut snap = LiveConfigSnapshot::empty(SwitchTool::Codex, installed, paths.clone());

        let doc = match Self::read_toml_doc(&paths[0]) {
            Ok(d) => d,
            Err(e) => {
                snap.summary = e;
                return snap;
            }
        };

        let model = doc
            .get("model")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let provider_key = doc
            .get("model_provider")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let mut base_url = doc
            .get("openai_base_url")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let mut bearer_token = String::new();

        if let Some(pk) = &provider_key {
            if let Some(tbl) = doc
                .get("model_providers")
                .and_then(|m| m.get(pk))
                .and_then(|t| t.as_table_like())
            {
                if let Some(bu) = tbl.get("base_url").and_then(|v| v.as_str()) {
                    let b = bu.trim().to_string();
                    if !b.is_empty() {
                        base_url = Some(b);
                    }
                }
                if let Some(bt) = tbl.get("experimental_bearer_token").and_then(|v| v.as_str()) {
                    bearer_token = bt.trim().to_string();
                }
            }
        }

        let auth_key = Self::read_auth_object(&paths[1])
            .ok()
            .and_then(|m| {
                m.get("OPENAI_API_KEY")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
            })
            .unwrap_or_default();

        snap.has_api_key = !bearer_token.is_empty() || !auth_key.is_empty();
        snap.base_url = base_url;
        snap.model = model;
        snap.local_proxy_detected = snap
            .base_url
            .as_deref()
            .is_some_and(is_local_proxy_url);
        snap.is_official = snap.base_url.is_none()
            && provider_key.as_deref().is_none_or(|p| p == "openai");

        snap.summary = match (&snap.base_url, &snap.model, &provider_key) {
            (Some(u), Some(m), _) => format!("{} · {}", u, m),
            (Some(u), None, _) => u.clone(),
            (None, Some(m), Some(pk)) => format!("{} · {}", pk, m),
            (None, Some(m), None) => format!("Official · {}", m),
            (None, None, Some(pk)) => pk.clone(),
            (None, None, None) => "Official / Default".to_string(),
        };
        snap
    }

    fn capture_live_profile(&self, home: &Path) -> Option<ProviderProfile> {
        let toml_path = Self::config_toml_path(home);
        let auth_path = Self::auth_json_path(home);
        if !toml_path.exists() && !auth_path.exists() {
            return None;
        }

        let doc = Self::read_toml_doc(&toml_path).ok()?;
        let model = doc
            .get("model")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let provider_key = doc
            .get("model_provider")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        let mut base_url = doc
            .get("openai_base_url")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let mut wire_api = "responses".to_string();
        let mut bearer_token = String::new();

        if !provider_key.is_empty() {
            if let Some(tbl) = doc
                .get("model_providers")
                .and_then(|m| m.get(&provider_key))
                .and_then(|t| t.as_table_like())
            {
                if let Some(bu) = tbl.get("base_url").and_then(|v| v.as_str()) {
                    if !bu.trim().is_empty() {
                        base_url = bu.trim().to_string();
                    }
                }
                if let Some(wa) = tbl.get("wire_api").and_then(|v| v.as_str()) {
                    if !wa.trim().is_empty() {
                        wire_api = wa.trim().to_string();
                    }
                }
                if let Some(bt) = tbl.get("experimental_bearer_token").and_then(|v| v.as_str()) {
                    bearer_token = bt.trim().to_string();
                }
            }
        }

        let auth_key = Self::read_auth_object(&auth_path)
            .ok()
            .and_then(|m| {
                m.get("OPENAI_API_KEY")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
            })
            .unwrap_or_default();

        let use_bearer = !bearer_token.is_empty();
        let api_key = if use_bearer { bearer_token } else { auth_key };
        let is_official = base_url.is_empty() && (provider_key.is_empty() || provider_key == "openai");

        let name = if is_official {
            "Codex Official".to_string()
        } else if !base_url.is_empty() {
            format!("Live ({})", base_url)
        } else {
            format!("Live ({})", provider_key)
        };

        let mut extra_models = Vec::new();
        if let Some(catalog_path) = doc
            .get("model_catalog_json")
            .and_then(|v| v.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            let mut seen = HashSet::new();
            if !model.is_empty() {
                seen.insert(model.to_ascii_lowercase());
            }
            for slug in Self::read_catalog_model_slugs(Path::new(catalog_path)) {
                if seen.insert(slug.to_ascii_lowercase()) {
                    extra_models.push(slug);
                }
            }
        }

        let mut profile = ProviderProfile::new(SwitchTool::Codex, name);
        profile.base_url = base_url;
        profile.api_key = api_key;
        profile.model = model;
        profile.extra_models = extra_models;
        profile.is_official = is_official;
        profile.source = "live".to_string();
        profile.codex_provider_key = if provider_key.is_empty() {
            "custom".to_string()
        } else {
            provider_key
        };
        profile.codex_wire_api = wire_api;
        profile.codex_use_bearer_token = use_bearer;
        Some(profile)
    }

    fn apply_profile(
        &self,
        home: &Path,
        backup_root: &Path,
        profile: &ProviderProfile,
    ) -> Result<Vec<PathBuf>, String> {
        let toml_path = Self::config_toml_path(home);
        let auth_path = Self::auth_json_path(home);
        backup_file_once(&toml_path, backup_root, SwitchTool::Codex.id())?;
        backup_file_once(&auth_path, backup_root, SwitchTool::Codex.id())?;

        let mut doc = Self::read_toml_doc(&toml_path)?;
        let mut modified = Vec::new();

        if profile.is_official {
            doc.remove("model_provider");
            doc.remove("openai_base_url");
            Self::sync_model_catalog(&mut doc, home, profile)?;
            if !profile.model.trim().is_empty() {
                doc["model"] = toml_edit::value(profile.model.trim());
            }

            // 官方模式保留已有 OAuth tokens，仅当提供明确 api_key 时写入，或清理旧 key 保留 OAuth
            if auth_path.exists() || !profile.api_key.trim().is_empty() {
                let mut auth_map = Self::read_auth_object(&auth_path)?;
                if !profile.api_key.trim().is_empty() {
                    Self::set_auth_api_key(&mut auth_map, &profile.api_key);
                } else if auth_map.get("tokens").is_some_and(|v| !v.is_null()) {
                    auth_map.insert("OPENAI_API_KEY".to_string(), Value::Null);
                    auth_map.insert("auth_mode".to_string(), Value::String("chatgpt".to_string()));
                }
                Self::write_auth_object(&auth_path, &auth_map)?;
                modified.push(auth_path);
            }
        } else {
            let raw_key = if profile.codex_provider_key.trim().is_empty() {
                "custom"
            } else {
                profile.codex_provider_key.trim()
            };
            let provider_key = sanitize_toml_key(raw_key);

            doc["model_provider"] = toml_edit::value(provider_key.as_str());
            doc.remove("openai_base_url");
            if let Some(catalog_path) = Self::sync_model_catalog(&mut doc, home, profile)? {
                modified.push(catalog_path);
            }
            if !profile.model.trim().is_empty() {
                doc["model"] = toml_edit::value(profile.model.trim());
            }

            if !doc.as_table().contains_key("model_providers")
                || !doc["model_providers"].is_table()
            {
                let mut mp_table = Table::new();
                mp_table.set_implicit(true);
                doc["model_providers"] = Item::Table(mp_table);
            }
            let mp_item = &mut doc["model_providers"];
            if !mp_item.get(&provider_key).is_some_and(|v| v.is_table()) {
                mp_item[&provider_key] = Item::Table(Table::new());
            }

            let wire_api = if profile.codex_wire_api.trim().is_empty() {
                "responses"
            } else {
                profile.codex_wire_api.trim()
            };

            if let Some(tbl) = mp_item[&provider_key].as_table_mut() {
                tbl["name"] = toml_edit::value(provider_key.as_str());
                tbl["wire_api"] = toml_edit::value(wire_api);
                tbl["requires_openai_auth"] = toml_edit::value(true);
                if !profile.base_url.trim().is_empty() {
                    tbl["base_url"] = toml_edit::value(profile.base_url.trim());
                } else {
                    tbl.remove("base_url");
                }
                if profile.codex_use_bearer_token {
                    if !profile.api_key.trim().is_empty() {
                        tbl["experimental_bearer_token"] =
                            toml_edit::value(profile.api_key.trim());
                    }
                } else {
                    tbl.remove("experimental_bearer_token");
                }
            }

            if !profile.codex_use_bearer_token && !profile.api_key.trim().is_empty() {
                let mut auth_map = Self::read_auth_object(&auth_path)?;
                Self::set_auth_api_key(&mut auth_map, &profile.api_key);
                Self::write_auth_object(&auth_path, &auth_map)?;
                modified.push(auth_path);
            }
        }

        atomic_write_file(&toml_path, &doc.to_string(), true)?;
        modified.insert(0, toml_path);
        Ok(modified)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_codex_test_{}_{}",
            tag,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".codex")).unwrap();
        dir
    }

    #[test]
    fn test_codex_preserves_comments_plugins_and_oauth_tokens() {
        let home = temp_home("preserve");
        let backup = home.join("_backup");
        let toml_path = home.join(".codex").join("config.toml");
        let auth_path = home.join(".codex").join("auth.json");

        fs::write(
            &toml_path,
            r#"# User top comment
sandbox_mode = "workspace-write"
model = "gpt-5.4"
model_provider = "custom"

[model_providers.custom]
name = "custom"
base_url = "https://old.example.com"
wire_api = "responses"

[plugins."chrome@openai-bundled"]
enabled = true

[projects.'d:\code\demo']
trust_level = "trusted"
"#,
        )
        .unwrap();

        fs::write(
            &auth_path,
            r#"{
  "auth_mode": "chatgpt",
  "OPENAI_API_KEY": null,
  "tokens": { "access_token": "oauth-access-123" }
}"#,
        )
        .unwrap();

        let sw = CodexSwitcher;

        // 1. 测试 experimental_bearer_token 模式：不应破坏 auth.json 中的 OAuth tokens
        let mut p_bearer = ProviderProfile::new(SwitchTool::Codex, "Bearer Relay");
        p_bearer.base_url = "https://freeapi.site".to_string();
        p_bearer.api_key = "sk-bearer-xyz".to_string();
        p_bearer.model = "gpt-6.2-astra".to_string();
        p_bearer.codex_provider_key = "custom".to_string();
        p_bearer.codex_wire_api = "responses".to_string();
        p_bearer.codex_use_bearer_token = true;
        sw.apply_profile(&home, &backup, &p_bearer).unwrap();

        let toml_after = fs::read_to_string(&toml_path).unwrap();
        assert!(toml_after.contains("# User top comment"));
        assert!(toml_after.contains(r#"sandbox_mode = "workspace-write""#));
        assert!(toml_after.contains(r#"[plugins."chrome@openai-bundled"]"#));
        assert!(toml_after.contains(r#"[projects.'d:\code\demo']"#));
        assert!(toml_after.contains(r#"experimental_bearer_token = "sk-bearer-xyz""#));
        assert!(toml_after.contains(r#"base_url = "https://freeapi.site""#));

        let auth_after: Value = serde_json::from_str(&fs::read_to_string(&auth_path).unwrap()).unwrap();
        assert_eq!(auth_after["tokens"]["access_token"], "oauth-access-123");
        assert!(auth_after["OPENAI_API_KEY"].is_null());

        // 2. 测试 OPENAI_API_KEY 模式：写入 auth.json 同时保留 tokens，并清理 bearer token
        let mut p_key = ProviderProfile::new(SwitchTool::Codex, "API Key Relay");
        p_key.base_url = "https://api.quya.org".to_string();
        p_key.api_key = "sk-openai-key-999".to_string();
        p_key.model = "gpt-5.5".to_string();
        p_key.codex_use_bearer_token = false;
        sw.apply_profile(&home, &backup, &p_key).unwrap();

        let toml_after_2 = fs::read_to_string(&toml_path).unwrap();
        assert!(!toml_after_2.contains("experimental_bearer_token"));
        let auth_after_2: Value = serde_json::from_str(&fs::read_to_string(&auth_path).unwrap()).unwrap();
        assert_eq!(auth_after_2["auth_mode"], "apikey");
        assert_eq!(auth_after_2["OPENAI_API_KEY"], "sk-openai-key-999");
        assert_eq!(auth_after_2["tokens"]["access_token"], "oauth-access-123");

        // 3. 切回官方模式：移除 model_provider，恢复 chatgpt auth_mode 并保留 OAuth tokens
        let mut official = ProviderProfile::new(SwitchTool::Codex, "Codex Official");
        official.is_official = true;
        sw.apply_profile(&home, &backup, &official).unwrap();

        let doc_final: DocumentMut = fs::read_to_string(&toml_path).unwrap().parse().unwrap();
        assert!(doc_final.get("model_provider").is_none());
        let auth_final: Value = serde_json::from_str(&fs::read_to_string(&auth_path).unwrap()).unwrap();
        assert_eq!(auth_final["auth_mode"], "chatgpt");
        assert_eq!(auth_final["tokens"]["access_token"], "oauth-access-123");
        assert!(auth_final["OPENAI_API_KEY"].is_null());

        // 4. 官方模式显式传入 api_key 时：写入 OPENAI_API_KEY 并切换 auth_mode 为 apikey，同时保留 tokens
        let mut official_with_key = ProviderProfile::new(SwitchTool::Codex, "Codex Official API Key");
        official_with_key.is_official = true;
        official_with_key.api_key = "sk-official-123".to_string();
        sw.apply_profile(&home, &backup, &official_with_key).unwrap();

        let auth_official_key: Value =
            serde_json::from_str(&fs::read_to_string(&auth_path).unwrap()).unwrap();
        assert_eq!(auth_official_key["auth_mode"], "apikey");
        assert_eq!(auth_official_key["OPENAI_API_KEY"], "sk-official-123");
        assert_eq!(auth_official_key["tokens"]["access_token"], "oauth-access-123");

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn test_codex_manages_model_catalog_json() {
        let home = temp_home("catalog");
        let backup = home.join("_backup");
        let toml_path = home.join(".codex").join("config.toml");
        let managed_catalog_path = home
            .join(".codex")
            .join(CodexSwitcher::MANAGED_CATALOG_FILENAME);

        // 1. CC Switch 遗留目录应在切换自定义渠道时替换为 ai-token-hud 托管目录并去重排序
        fs::write(
            &toml_path,
            r#"model = "gpt-6.2-astra"
model_catalog_json = 'C:\Users\Admin\.codex\cc-switch-model-catalog.json'
model_provider = "custom"
"#,
        )
        .unwrap();

        let sw = CodexSwitcher;
        let mut p_custom = ProviderProfile::new(SwitchTool::Codex, "Custom Relay");
        p_custom.base_url = "https://relay.example.com".to_string();
        p_custom.api_key = "sk-test".to_string();
        p_custom.model = "deepseek-v4.1-flash".to_string();
        p_custom.extra_models = vec![
            "DEEPSEEK-V4.1-FLASH".to_string(),
            "claude-sonnet-4-6".to_string(),
            "gpt-5.4".to_string(),
            "GPT-5.4".to_string(),
        ];
        p_custom.codex_provider_key = "custom".to_string();
        sw.apply_profile(&home, &backup, &p_custom).unwrap();

        let doc_after_custom: DocumentMut =
            fs::read_to_string(&toml_path).unwrap().parse().unwrap();
        assert_eq!(
            doc_after_custom
                .get("model_catalog_json")
                .and_then(|v| v.as_str()),
            Some(managed_catalog_path.to_string_lossy().as_ref())
        );

        let catalog_val: Value =
            serde_json::from_str(&fs::read_to_string(&managed_catalog_path).unwrap()).unwrap();
        let models = catalog_val["models"].as_array().unwrap();
        assert_eq!(models.len(), 3);
        assert_eq!(models[0]["slug"], "deepseek-v4.1-flash");
        assert_eq!(models[0]["priority"], 1);
        assert_eq!(models[0]["visibility"], "list");
        assert_eq!(models[1]["slug"], "claude-sonnet-4-6");
        assert_eq!(models[1]["priority"], 2);
        assert_eq!(models[2]["slug"], "gpt-5.4");
        assert_eq!(models[2]["priority"], 3);

        // capture_live_profile 应从托管目录回填 extra_models（排除主模型）
        let captured = sw.capture_live_profile(&home).unwrap();
        assert_eq!(captured.model, "deepseek-v4.1-flash");
        assert_eq!(
            captured.extra_models,
            vec!["claude-sonnet-4-6".to_string(), "gpt-5.4".to_string()]
        );

        // 2. 空模型配置切换自定义渠道时，清理托管的 model_catalog_json
        let mut p_empty_model = ProviderProfile::new(SwitchTool::Codex, "Empty Model Relay");
        p_empty_model.base_url = "https://relay.example.com".to_string();
        p_empty_model.api_key = "sk-test".to_string();
        p_empty_model.codex_provider_key = "custom".to_string();
        sw.apply_profile(&home, &backup, &p_empty_model).unwrap();

        let doc_after_empty: DocumentMut =
            fs::read_to_string(&toml_path).unwrap().parse().unwrap();
        assert!(doc_after_empty.get("model_catalog_json").is_none());

        // 3. 用户自定义的 model_catalog_json 在自定义渠道下保留，切回官方模式时清理
        fs::write(
            &toml_path,
            r#"model = "gpt-5.4"
model_catalog_json = 'C:\Users\Admin\.codex\my-custom-catalog.json'
model_provider = "custom"
"#,
        )
        .unwrap();

        sw.apply_profile(&home, &backup, &p_custom).unwrap();
        let doc_keep_custom: DocumentMut =
            fs::read_to_string(&toml_path).unwrap().parse().unwrap();
        assert_eq!(
            doc_keep_custom
                .get("model_catalog_json")
                .and_then(|v| v.as_str()),
            Some(r"C:\Users\Admin\.codex\my-custom-catalog.json")
        );

        let mut official = ProviderProfile::new(SwitchTool::Codex, "Codex Official");
        official.is_official = true;
        sw.apply_profile(&home, &backup, &official).unwrap();
        let doc_official: DocumentMut = fs::read_to_string(&toml_path).unwrap().parse().unwrap();
        assert!(doc_official.get("model_catalog_json").is_none());
        assert!(!managed_catalog_path.exists());

        let _ = fs::remove_dir_all(&home);
    }
}
