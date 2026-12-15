use std::fs;
use std::path::{Path, PathBuf};
use serde_json::{Map, Value};

use super::{
    atomic_write_file, backup_file_once, is_cli_installed, is_local_proxy_url,
    LiveConfigSnapshot, ProviderProfile, SwitchTool, ToolSwitcher,
};

pub struct QwenSwitcher;

impl QwenSwitcher {
    fn settings_path(home: &Path) -> PathBuf {
        home.join(".qwen").join("settings.json")
    }

    fn read_json_object(path: &Path) -> Result<Map<String, Value>, String> {
        if !path.exists() {
            return Ok(Map::new());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("读取 Qwen Code 配置失败 ({}): {}", path.display(), e))?;
        if raw.trim().is_empty() {
            return Ok(Map::new());
        }
        let val: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("解析 Qwen settings.json 失败: {}", e))?;
        match val {
            Value::Object(m) => Ok(m),
            _ => Err("Qwen settings.json 根节点不是 JSON 对象".to_string()),
        }
    }
}

impl ToolSwitcher for QwenSwitcher {
    fn config_paths(&self, home: &Path) -> Vec<PathBuf> {
        vec![Self::settings_path(home)]
    }

    fn is_installed(&self, home: &Path) -> bool {
        is_cli_installed(home, &["qwen"])
            || Self::settings_path(home).is_file()
            || home.join(".qwen").join(".env").is_file()
    }

    fn read_live(&self, home: &Path) -> LiveConfigSnapshot {
        let installed = self.is_installed(home);
        let paths = self.config_paths(home);
        let mut snap = LiveConfigSnapshot::empty(SwitchTool::Qwen, installed, paths.clone());

        let Ok(root) = Self::read_json_object(&paths[0]) else {
            snap.summary = "settings.json 解析失败".to_string();
            return snap;
        };

        let env = root.get("env").and_then(|v| v.as_object());
        let env_url = env
            .and_then(|m| m.get("OPENAI_BASE_URL"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let env_key = env
            .and_then(|m| m.get("OPENAI_API_KEY"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let env_model = env
            .and_then(|m| m.get("OPENAI_MODEL"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let provider_url = root
            .get("modelProviders")
            .and_then(|mp| mp.get("openai"))
            .and_then(|arr| arr.as_array())
            .and_then(|arr| arr.first())
            .and_then(|item| item.get("baseUrl"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let model_name = root
            .get("model")
            .and_then(|m| m.get("name"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or(env_model);

        let auth_type = root
            .get("security")
            .and_then(|s| s.get("auth"))
            .and_then(|a| a.get("selectedType"))
            .and_then(|v| v.as_str())
            .unwrap_or("");

        snap.base_url = env_url.or(provider_url);
        snap.model = model_name;
        snap.has_api_key = env_key.is_some();
        snap.local_proxy_detected = snap.base_url.as_deref().is_some_and(is_local_proxy_url);
        snap.is_official = auth_type == "qwen-oauth" || (snap.base_url.is_none() && !snap.has_api_key);
        snap.summary = match (&snap.base_url, &snap.model) {
            (Some(u), Some(m)) => format!("{} · {}", u, m),
            (Some(u), None) => u.clone(),
            (None, Some(m)) => format!("Qwen OAuth · {}", m),
            (None, None) => {
                if auth_type.is_empty() {
                    "Qwen OAuth / Default".to_string()
                } else {
                    auth_type.to_string()
                }
            }
        };
        snap
    }

    fn capture_live_profile(&self, home: &Path) -> Option<ProviderProfile> {
        let path = Self::settings_path(home);
        if !path.is_file() {
            return None;
        }
        let root = Self::read_json_object(&path).ok()?;
        let env = root.get("env").and_then(|v| v.as_object());
        let first_provider = root
            .get("modelProviders")
            .and_then(|mp| mp.get("openai"))
            .and_then(|arr| arr.as_array())
            .and_then(|arr| arr.first());

        let base_url = env
            .and_then(|m| m.get("OPENAI_BASE_URL"))
            .and_then(|v| v.as_str())
            .or_else(|| first_provider.and_then(|p| p.get("baseUrl")?.as_str()))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let api_key = env
            .and_then(|m| m.get("OPENAI_API_KEY"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let model = root
            .get("model")
            .and_then(|m| m.get("name"))
            .and_then(|v| v.as_str())
            .or_else(|| env.and_then(|m| m.get("OPENAI_MODEL")?.as_str()))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let qwen_wire_api = first_provider
            .and_then(|p| p.get("wireApi")?.as_str())
            .filter(|s| s.trim().eq_ignore_ascii_case("responses"))
            .map(|_| "responses".to_string())
            .unwrap_or_default();

        let is_official = base_url.is_empty() && api_key.is_empty();
        let name = if is_official {
            "Qwen OAuth (Official)".to_string()
        } else {
            format!("Live ({})", base_url)
        };
        let mut profile = ProviderProfile::new(SwitchTool::Qwen, name);
        profile.base_url = base_url;
        profile.api_key = api_key;
        profile.model = model;
        profile.is_official = is_official;
        profile.source = "live".to_string();
        profile.qwen_wire_api = qwen_wire_api;
        Some(profile)
    }

    fn apply_profile(
        &self,
        home: &Path,
        backup_root: &Path,
        profile: &ProviderProfile,
    ) -> Result<Vec<PathBuf>, String> {
        let path = Self::settings_path(home);
        backup_file_once(&path, backup_root, SwitchTool::Qwen.id())?;

        let mut root = Self::read_json_object(&path)?;
        let mut env = match root.remove("env") {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };

        let mut sec = match root.remove("security") {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };
        let mut auth = match sec.remove("auth") {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };

        if profile.is_official {
            env.remove("OPENAI_BASE_URL");
            env.remove("OPENAI_API_KEY");
            env.remove("OPENAI_MODEL");
            auth.insert("selectedType".to_string(), Value::String("qwen-oauth".to_string()));
        } else {
            auth.insert("selectedType".to_string(), Value::String("openai".to_string()));
            if !profile.base_url.trim().is_empty() {
                env.insert(
                    "OPENAI_BASE_URL".to_string(),
                    Value::String(profile.base_url.trim().to_string()),
                );
            } else {
                env.remove("OPENAI_BASE_URL");
            }
            if !profile.api_key.trim().is_empty() {
                env.insert(
                    "OPENAI_API_KEY".to_string(),
                    Value::String(profile.api_key.trim().to_string()),
                );
            } else {
                env.remove("OPENAI_API_KEY");
            }
            if !profile.model.trim().is_empty() {
                let m_str = profile.model.trim().to_string();
                env.insert("OPENAI_MODEL".to_string(), Value::String(m_str.clone()));
                let mut model_obj = match root.remove("model") {
                    Some(Value::Object(m)) => m,
                    _ => Map::new(),
                };
                model_obj.insert("name".to_string(), Value::String(m_str));
                root.insert("model".to_string(), Value::Object(model_obj));
            } else {
                env.remove("OPENAI_MODEL");
            }

            if !profile.base_url.trim().is_empty() {
                let mut mp = match root.remove("modelProviders") {
                    Some(Value::Object(m)) => m,
                    _ => Map::new(),
                };
                let entry_id = if profile.model.trim().is_empty() {
                    profile.name.trim().to_string()
                } else {
                    profile.model.trim().to_string()
                };
                let mut provider_map = Map::new();
                provider_map.insert("id".to_string(), Value::String(entry_id.clone()));
                provider_map.insert("name".to_string(), Value::String(profile.name.trim().to_string()));
                provider_map.insert(
                    "baseUrl".to_string(),
                    Value::String(profile.base_url.trim().to_string()),
                );
                provider_map.insert(
                    "envKey".to_string(),
                    Value::String("OPENAI_API_KEY".to_string()),
                );
                if profile.qwen_wire_api.trim().eq_ignore_ascii_case("responses") {
                    provider_map.insert("wireApi".to_string(), Value::String("responses".to_string()));
                }
                let provider_entry = Value::Object(provider_map);
                let mut arr = match mp.remove("openai") {
                    Some(Value::Array(v)) => v,
                    _ => Vec::new(),
                };
                arr.retain(|item| {
                    item.get("id").and_then(|v| v.as_str())
                        != provider_entry.get("id").and_then(|v| v.as_str())
                });
                arr.insert(0, provider_entry);
                mp.insert("openai".to_string(), Value::Array(arr));
                root.insert("modelProviders".to_string(), Value::Object(mp));
            }
        }

        sec.insert("auth".to_string(), Value::Object(auth));
        root.insert("security".to_string(), Value::Object(sec));
        if !env.is_empty() {
            root.insert("env".to_string(), Value::Object(env));
        }

        let formatted = serde_json::to_string_pretty(&Value::Object(root))
            .map_err(|e| format!("序列化 Qwen settings.json 失败: {}", e))?;
        atomic_write_file(&path, &formatted, true)?;
        Ok(vec![path])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_qwen_merge_and_official_switch() {
        let home = std::env::temp_dir().join(format!(
            "ai_token_hud_qwen_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join(".qwen")).unwrap();
        let backup = home.join("_backup");
        let settings = home.join(".qwen").join("settings.json");

        fs::write(&settings, r#"{ "theme": "dark", "mcpServers": { "fs": {} } }"#).unwrap();

        let sw = QwenSwitcher;
        assert!(sw.is_installed(&home));

        let mut p = ProviderProfile::new(SwitchTool::Qwen, "DeepSeek");
        p.base_url = "https://api.deepseek.com/v1".to_string();
        p.api_key = "sk-qwen-test".to_string();
        p.model = "deepseek-chat".to_string();
        sw.apply_profile(&home, &backup, &p).unwrap();

        let parsed: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(parsed["theme"], "dark");
        assert!(parsed["mcpServers"]["fs"].is_object());
        assert_eq!(parsed["security"]["auth"]["selectedType"], "openai");
        assert_eq!(parsed["env"]["OPENAI_BASE_URL"], "https://api.deepseek.com/v1");
        assert_eq!(parsed["env"]["OPENAI_API_KEY"], "sk-qwen-test");
        assert_eq!(parsed["model"]["name"], "deepseek-chat");
        assert_eq!(
            parsed["modelProviders"]["openai"][0]["baseUrl"],
            "https://api.deepseek.com/v1"
        );

        let mut off = ProviderProfile::new(SwitchTool::Qwen, "Qwen OAuth");
        off.is_official = true;
        sw.apply_profile(&home, &backup, &off).unwrap();
        let parsed2: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(parsed2["security"]["auth"]["selectedType"], "qwen-oauth");
        assert!(parsed2.get("env").is_none());

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn test_qwen_responses_wire_api_roundtrip() {
        let home = std::env::temp_dir().join(format!(
            "ai_token_hud_qwen_resp_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join(".qwen")).unwrap();
        let backup = home.join("_backup");
        let settings = home.join(".qwen").join("settings.json");

        let sw = QwenSwitcher;
        let mut p_resp = ProviderProfile::new(SwitchTool::Qwen, "Resp Relay");
        p_resp.base_url = "https://resp.example.com/v1".to_string();
        p_resp.api_key = "sk-resp".to_string();
        p_resp.model = "gpt-5.4".to_string();
        p_resp.qwen_wire_api = "responses".to_string();
        sw.apply_profile(&home, &backup, &p_resp).unwrap();

        let parsed: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(parsed["modelProviders"]["openai"][0]["wireApi"], "responses");

        let captured = sw.capture_live_profile(&home).unwrap();
        assert_eq!(captured.qwen_wire_api, "responses");

        let mut p_chat = p_resp;
        p_chat.qwen_wire_api.clear();
        sw.apply_profile(&home, &backup, &p_chat).unwrap();

        let parsed_chat: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert!(parsed_chat["modelProviders"]["openai"][0].get("wireApi").is_none());

        let captured_chat = sw.capture_live_profile(&home).unwrap();
        assert_eq!(captured_chat.qwen_wire_api, "");

        let _ = fs::remove_dir_all(&home);
    }
}
