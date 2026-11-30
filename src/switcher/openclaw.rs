use std::fs;
use std::path::{Path, PathBuf};
use serde_json::{Map, Value};

use super::{
    atomic_write_file, backup_file_once, is_cli_installed, is_local_proxy_url, sanitize_toml_key,
    strip_jsonc_comments, LiveConfigSnapshot, ProviderProfile, SwitchTool, ToolSwitcher,
};

pub struct OpenClawSwitcher;

impl OpenClawSwitcher {
    fn config_path(home: &Path) -> PathBuf {
        home.join(".openclaw").join("openclaw.json")
    }

    fn read_json_object(path: &Path) -> Result<Map<String, Value>, String> {
        if !path.exists() {
            return Ok(Map::new());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("读取 OpenClaw 配置失败 ({}): {}", path.display(), e))?;
        if raw.trim().is_empty() {
            return Ok(Map::new());
        }
        let cleaned = strip_jsonc_comments(&raw);
        let val: Value = serde_json::from_str(&cleaned)
            .map_err(|e| format!("解析 OpenClaw openclaw.json 失败: {}", e))?;
        match val {
            Value::Object(m) => Ok(m),
            _ => Err("OpenClaw openclaw.json 根节点不是 JSON 对象".to_string()),
        }
    }

    fn resolve_provider_key(profile: &ProviderProfile) -> String {
        if !profile.extra_provider_key.trim().is_empty() {
            sanitize_toml_key(&profile.extra_provider_key)
        } else {
            sanitize_toml_key(&profile.name)
        }
    }
}

impl ToolSwitcher for OpenClawSwitcher {
    fn config_paths(&self, home: &Path) -> Vec<PathBuf> {
        vec![Self::config_path(home)]
    }

    fn is_installed(&self, home: &Path) -> bool {
        is_cli_installed(home, &["openclaw"]) || Self::config_path(home).is_file()
    }

    fn read_live(&self, home: &Path) -> LiveConfigSnapshot {
        let installed = self.is_installed(home);
        let paths = self.config_paths(home);
        let mut snap = LiveConfigSnapshot::empty(SwitchTool::OpenClaw, installed, paths.clone());

        let Ok(root) = Self::read_json_object(&paths[0]) else {
            snap.summary = "openclaw.json 解析失败".to_string();
            return snap;
        };

        let primary_model = root
            .get("agents")
            .and_then(|a| a.get("defaults"))
            .and_then(|d| d.get("model"))
            .and_then(|m| m.get("primary"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let provider_key = primary_model
            .as_deref()
            .and_then(|m| m.split_once('/').map(|(p, _)| p.to_string()))
            .or_else(|| {
                root.get("models")
                    .and_then(|m| m.get("providers"))
                    .and_then(|p| p.as_object())
                    .and_then(|m| m.keys().next().cloned())
            });

        let mut base_url = None;
        let mut has_key = false;
        if let Some(pk) = &provider_key {
            if let Some(p_obj) = root
                .get("models")
                .and_then(|m| m.get("providers"))
                .and_then(|p| p.get(pk))
                .and_then(|v| v.as_object())
            {
                base_url = p_obj
                    .get("baseUrl")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                has_key = p_obj
                    .get("apiKey")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| !s.trim().is_empty());
            }
        }

        snap.base_url = base_url;
        snap.model = primary_model;
        snap.has_api_key = has_key;
        snap.local_proxy_detected = snap.base_url.as_deref().is_some_and(is_local_proxy_url);
        snap.summary = match (&snap.base_url, &snap.model, &provider_key) {
            (Some(u), Some(m), _) => format!("{} · {}", u, m),
            (Some(u), None, _) => u.clone(),
            (None, Some(m), _) => m.clone(),
            (None, None, Some(pk)) => format!("provider: {}", pk),
            (None, None, None) => "OpenClaw Default".to_string(),
        };
        snap
    }

    fn capture_live_profile(&self, home: &Path) -> Option<ProviderProfile> {
        let path = Self::config_path(home);
        if !path.is_file() {
            return None;
        }
        let root = Self::read_json_object(&path).ok()?;
        let primary_model = root
            .get("agents")
            .and_then(|a| a.get("defaults"))
            .and_then(|d| d.get("model"))
            .and_then(|m| m.get("primary"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        let (pk_from_model, model_short) = match primary_model.split_once('/') {
            Some((p, m)) => (Some(p.to_string()), m.to_string()),
            None => (None, primary_model),
        };
        let pk = pk_from_model.or_else(|| {
            root.get("models")
                .and_then(|m| m.get("providers"))
                .and_then(|p| p.as_object())
                .and_then(|m| m.keys().next().cloned())
        })?;

        let p_obj = root
            .get("models")
            .and_then(|m| m.get("providers"))
            .and_then(|p| p.get(&pk))
            .and_then(|v| v.as_object())?;

        let base_url = p_obj
            .get("baseUrl")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let api_key = p_obj
            .get("apiKey")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let api_type = p_obj
            .get("api")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "openai-completions".to_string());

        let first_model = p_obj
            .get("models")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .and_then(|m| m.get("id"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        let mut profile = ProviderProfile::new(SwitchTool::OpenClaw, format!("Live ({})", pk));
        profile.base_url = base_url;
        profile.api_key = api_key;
        profile.model = if !model_short.is_empty() {
            model_short
        } else {
            first_model
        };
        profile.source = "live".to_string();
        profile.extra_provider_key = pk;
        profile.openclaw_api_type = api_type;
        Some(profile)
    }

    fn apply_profile(
        &self,
        home: &Path,
        backup_root: &Path,
        profile: &ProviderProfile,
    ) -> Result<Vec<PathBuf>, String> {
        let path = Self::config_path(home);
        backup_file_once(&path, backup_root, SwitchTool::OpenClaw.id())?;
        let mut root = Self::read_json_object(&path)?;

        if profile.is_official {
            if !profile.model.trim().is_empty() {
                let mut agents = match root.remove("agents") {
                    Some(Value::Object(m)) => m,
                    _ => Map::new(),
                };
                let mut defaults = match agents.remove("defaults") {
                    Some(Value::Object(m)) => m,
                    _ => Map::new(),
                };
                let mut model_obj = match defaults.remove("model") {
                    Some(Value::Object(m)) => m,
                    _ => Map::new(),
                };
                model_obj.insert(
                    "primary".to_string(),
                    Value::String(profile.model.trim().to_string()),
                );
                defaults.insert("model".to_string(), Value::Object(model_obj));
                agents.insert("defaults".to_string(), Value::Object(defaults));
                root.insert("agents".to_string(), Value::Object(agents));
            }
        } else {
            let pk = Self::resolve_provider_key(profile);
            let mut models_root = match root.remove("models") {
                Some(Value::Object(m)) => m,
                _ => Map::new(),
            };
            let mut providers = match models_root.remove("providers") {
                Some(Value::Object(m)) => m,
                _ => Map::new(),
            };
            let mut p_entry = match providers.remove(&pk) {
                Some(Value::Object(m)) => m,
                _ => Map::new(),
            };

            if !profile.base_url.trim().is_empty() {
                p_entry.insert(
                    "baseUrl".to_string(),
                    Value::String(profile.base_url.trim().to_string()),
                );
            }
            if !profile.api_key.trim().is_empty() {
                p_entry.insert(
                    "apiKey".to_string(),
                    Value::String(profile.api_key.trim().to_string()),
                );
            }
            let api_type = if profile.openclaw_api_type.trim().is_empty() {
                "openai-completions"
            } else {
                profile.openclaw_api_type.trim()
            };
            p_entry.insert("api".to_string(), Value::String(api_type.to_string()));

            let primary_model = profile.model.trim();
            if !primary_model.is_empty() {
                let mut m_arr = match p_entry.remove("models") {
                    Some(Value::Array(v)) => v,
                    _ => Vec::new(),
                };
                if !m_arr
                    .iter()
                    .any(|item| item.get("id").and_then(|v| v.as_str()) == Some(primary_model))
                {
                    m_arr.insert(
                        0,
                        serde_json::json!({
                            "id": primary_model,
                            "name": primary_model
                        }),
                    );
                }
                p_entry.insert("models".to_string(), Value::Array(m_arr));

                let mut agents = match root.remove("agents") {
                    Some(Value::Object(m)) => m,
                    _ => Map::new(),
                };
                let mut defaults = match agents.remove("defaults") {
                    Some(Value::Object(m)) => m,
                    _ => Map::new(),
                };
                let mut model_obj = match defaults.remove("model") {
                    Some(Value::Object(m)) => m,
                    _ => Map::new(),
                };
                model_obj.insert(
                    "primary".to_string(),
                    Value::String(format!("{}/{}", pk, primary_model)),
                );
                defaults.insert("model".to_string(), Value::Object(model_obj));
                agents.insert("defaults".to_string(), Value::Object(defaults));
                root.insert("agents".to_string(), Value::Object(agents));
            }

            providers.insert(pk, Value::Object(p_entry));
            models_root.insert("providers".to_string(), Value::Object(providers));
            root.insert("models".to_string(), Value::Object(models_root));
        }

        let formatted = serde_json::to_string_pretty(&Value::Object(root))
            .map_err(|e| format!("序列化 OpenClaw openclaw.json 失败: {}", e))?;
        atomic_write_file(&path, &formatted, true)?;
        Ok(vec![path])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_openclaw_comment_tolerant_merge_and_primary_model() {
        let home = std::env::temp_dir().join(format!(
            "ai_token_hud_openclaw_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join(".openclaw")).unwrap();
        let backup = home.join("_backup");
        let cfg = home.join(".openclaw").join("openclaw.json");

        fs::write(
            &cfg,
            r#"{
  // OpenClaw JSON5 comment
  "gateway": { "port": 18789 },
  "channels": { "telegram": { "enabled": true } }
}"#,
        )
        .unwrap();

        let sw = OpenClawSwitcher;
        assert!(sw.is_installed(&home));

        let mut p = ProviderProfile::new(SwitchTool::OpenClaw, "DeepSeek");
        p.extra_provider_key = "deepseek".to_string();
        p.openclaw_api_type = "openai-completions".to_string();
        p.base_url = "https://api.deepseek.com/v1".to_string();
        p.api_key = "sk-oc-123".to_string();
        p.model = "deepseek-chat".to_string();
        sw.apply_profile(&home, &backup, &p).unwrap();

        let parsed: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(parsed["gateway"]["port"], 18789);
        assert_eq!(parsed["channels"]["telegram"]["enabled"], true);
        assert_eq!(parsed["agents"]["defaults"]["model"]["primary"], "deepseek/deepseek-chat");
        assert_eq!(
            parsed["models"]["providers"]["deepseek"]["baseUrl"],
            "https://api.deepseek.com/v1"
        );
        assert_eq!(
            parsed["models"]["providers"]["deepseek"]["api"],
            "openai-completions"
        );

        let _ = fs::remove_dir_all(&home);
    }
}
