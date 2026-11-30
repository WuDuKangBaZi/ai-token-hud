use std::fs;
use std::path::{Path, PathBuf};
use serde_json::{Map, Value};
use toml_edit::{DocumentMut, Item, Table};

use super::{
    atomic_write_file, backup_file_once, is_cli_installed, is_local_proxy_url, sanitize_toml_key,
    LiveConfigSnapshot, ProviderProfile, SwitchTool, ToolSwitcher,
};

pub struct CodexSwitcher;

impl CodexSwitcher {
    fn config_toml_path(home: &Path) -> PathBuf {
        home.join(".codex").join("config.toml")
    }

    fn auth_json_path(home: &Path) -> PathBuf {
        home.join(".codex").join("auth.json")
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

        let mut profile = ProviderProfile::new(SwitchTool::Codex, name);
        profile.base_url = base_url;
        profile.api_key = api_key;
        profile.model = model;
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
            if !profile.model.trim().is_empty() {
                doc["model"] = toml_edit::value(profile.model.trim());
            }

            // 官方模式保留已有 OAuth tokens，仅当提供明确 api_key 时写入，或清理旧 key 保留 OAuth
            if auth_path.exists() || !profile.api_key.trim().is_empty() {
                let mut auth_map = Self::read_auth_object(&auth_path)?;
                if !profile.api_key.trim().is_empty() {
                    auth_map.insert(
                        "OPENAI_API_KEY".to_string(),
                        Value::String(profile.api_key.trim().to_string()),
                    );
                } else if auth_map.contains_key("tokens") {
                    auth_map.insert("OPENAI_API_KEY".to_string(), Value::Null);
                }
                let formatted = serde_json::to_string_pretty(&Value::Object(auth_map))
                    .map_err(|e| format!("序列化 Codex auth.json 失败: {}", e))?;
                atomic_write_file(&auth_path, &formatted, true)?;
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
            if !mp_item[&provider_key].is_table() {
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
                auth_map.insert(
                    "OPENAI_API_KEY".to_string(),
                    Value::String(profile.api_key.trim().to_string()),
                );
                let formatted = serde_json::to_string_pretty(&Value::Object(auth_map))
                    .map_err(|e| format!("序列化 Codex auth.json 失败: {}", e))?;
                atomic_write_file(&auth_path, &formatted, true)?;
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
        assert_eq!(auth_after_2["OPENAI_API_KEY"], "sk-openai-key-999");
        assert_eq!(auth_after_2["tokens"]["access_token"], "oauth-access-123");

        // 3. 切回官方模式：移除 model_provider，保留 OAuth tokens
        let mut official = ProviderProfile::new(SwitchTool::Codex, "Codex Official");
        official.is_official = true;
        sw.apply_profile(&home, &backup, &official).unwrap();

        let doc_final: DocumentMut = fs::read_to_string(&toml_path).unwrap().parse().unwrap();
        assert!(doc_final.get("model_provider").is_none());
        let auth_final: Value = serde_json::from_str(&fs::read_to_string(&auth_path).unwrap()).unwrap();
        assert_eq!(auth_final["tokens"]["access_token"], "oauth-access-123");
        assert!(auth_final["OPENAI_API_KEY"].is_null());

        let _ = fs::remove_dir_all(&home);
    }
}
