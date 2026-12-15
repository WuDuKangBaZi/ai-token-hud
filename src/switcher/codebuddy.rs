use std::fs;
use std::path::{Path, PathBuf};
use serde_json::{Map, Value};

use super::{
    atomic_write_file, backup_file_once, is_cli_installed, is_local_proxy_url,
    LiveConfigSnapshot, ProviderProfile, SwitchTool, ToolSwitcher,
};

pub struct CodeBuddySwitcher;

impl CodeBuddySwitcher {
    fn settings_path(home: &Path) -> PathBuf {
        home.join(".codebuddy").join("settings.json")
    }

    fn models_path(home: &Path) -> PathBuf {
        home.join(".codebuddy").join("models.json")
    }

    fn read_json_object(path: &Path) -> Result<Map<String, Value>, String> {
        if !path.exists() {
            return Ok(Map::new());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("读取 CodeBuddy 配置失败 ({}): {}", path.display(), e))?;
        if raw.trim().is_empty() {
            return Ok(Map::new());
        }
        let val: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("解析 CodeBuddy JSON 失败 ({}): {}", path.display(), e))?;
        match val {
            Value::Object(m) => Ok(m),
            _ => Err("CodeBuddy 配置根节点不是 JSON 对象".to_string()),
        }
    }

    fn normalize_chat_completions_url(base_url: &str) -> String {
        let trimmed = base_url.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            return String::new();
        }
        if trimmed.ends_with("/chat/completions") || trimmed.ends_with("/responses") {
            trimmed.to_string()
        } else if trimmed.ends_with("/v1") || trimmed.ends_with("/v4") {
            format!("{}/chat/completions", trimmed)
        } else {
            format!("{}/v1/chat/completions", trimmed)
        }
    }
}

impl ToolSwitcher for CodeBuddySwitcher {
    fn config_paths(&self, home: &Path) -> Vec<PathBuf> {
        vec![Self::settings_path(home), Self::models_path(home)]
    }

    fn is_installed(&self, home: &Path) -> bool {
        is_cli_installed(home, &["codebuddy"])
            || Self::settings_path(home).is_file()
            || Self::models_path(home).is_file()
            || home.join("AppData").join("Roaming").join("WorkBuddy").exists()
    }

    fn read_live(&self, home: &Path) -> LiveConfigSnapshot {
        let installed = self.is_installed(home);
        let paths = self.config_paths(home);
        let mut snap = LiveConfigSnapshot::empty(SwitchTool::CodeBuddy, installed, paths.clone());

        let settings = Self::read_json_object(&paths[0]).unwrap_or_default();
        let env = settings.get("env").and_then(|v| v.as_object());

        let env_url = env
            .and_then(|m| m.get("CODEBUDDY_BASE_URL"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let env_key = env
            .and_then(|m| m.get("CODEBUDDY_API_KEY"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let env_model = env
            .and_then(|m| m.get("CODEBUDDY_MODEL"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let models_doc = Self::read_json_object(&paths[1]).unwrap_or_default();
        let first_custom = models_doc
            .get("models")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first());

        let custom_url = first_custom
            .and_then(|m| m.get("url"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let custom_model = first_custom
            .and_then(|m| m.get("id"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        snap.base_url = env_url.or(custom_url);
        snap.model = env_model.or(custom_model);
        snap.has_api_key = env_key.is_some()
            || first_custom
                .and_then(|m| m.get("apiKey"))
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty());
        snap.local_proxy_detected = snap.base_url.as_deref().is_some_and(is_local_proxy_url);
        snap.is_official = snap.base_url.is_none() && !snap.has_api_key;
        snap.summary = match (&snap.base_url, &snap.model) {
            (Some(u), Some(m)) => format!("{} · {}", u, m),
            (Some(u), None) => u.clone(),
            (None, Some(m)) => format!("CodeBuddy Official · {}", m),
            (None, None) => "CodeBuddy Official".to_string(),
        };
        snap
    }

    fn capture_live_profile(&self, home: &Path) -> Option<ProviderProfile> {
        let sp = Self::settings_path(home);
        let mp = Self::models_path(home);
        if !sp.is_file() && !mp.is_file() {
            return None;
        }
        let settings = Self::read_json_object(&sp).unwrap_or_default();
        let env = settings.get("env").and_then(|v| v.as_object());
        let models_doc = Self::read_json_object(&mp).unwrap_or_default();
        let first_custom = models_doc
            .get("models")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first());

        let base_url = env
            .and_then(|m| m.get("CODEBUDDY_BASE_URL"))
            .and_then(|v| v.as_str())
            .or_else(|| first_custom.and_then(|m| m.get("url")?.as_str()))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let api_key = env
            .and_then(|m| m.get("CODEBUDDY_API_KEY"))
            .and_then(|v| v.as_str())
            .or_else(|| first_custom.and_then(|m| m.get("apiKey")?.as_str()))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let model = env
            .and_then(|m| m.get("CODEBUDDY_MODEL"))
            .and_then(|v| v.as_str())
            .or_else(|| first_custom.and_then(|m| m.get("id")?.as_str()))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        let is_official = base_url.is_empty() && api_key.is_empty();
        let mut profile = ProviderProfile::new(
            SwitchTool::CodeBuddy,
            if is_official {
                "CodeBuddy Official".to_string()
            } else {
                format!("Live ({})", base_url)
            },
        );
        profile.base_url = base_url;
        profile.api_key = api_key;
        profile.model = model;
        profile.is_official = is_official;
        profile.source = "live".to_string();
        Some(profile)
    }

    fn apply_profile(
        &self,
        home: &Path,
        backup_root: &Path,
        profile: &ProviderProfile,
    ) -> Result<Vec<PathBuf>, String> {
        let sp = Self::settings_path(home);
        let mp = Self::models_path(home);
        backup_file_once(&sp, backup_root, SwitchTool::CodeBuddy.id())?;
        backup_file_once(&mp, backup_root, SwitchTool::CodeBuddy.id())?;

        let mut root = Self::read_json_object(&sp)?;
        let mut env = match root.remove("env") {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };

        if profile.is_official {
            env.remove("CODEBUDDY_BASE_URL");
            env.remove("CODEBUDDY_API_KEY");
            env.remove("CODEBUDDY_MODEL");
        } else {
            if !profile.base_url.trim().is_empty() {
                env.insert(
                    "CODEBUDDY_BASE_URL".to_string(),
                    Value::String(profile.base_url.trim().to_string()),
                );
            } else {
                env.remove("CODEBUDDY_BASE_URL");
            }
            if !profile.api_key.trim().is_empty() {
                env.insert(
                    "CODEBUDDY_API_KEY".to_string(),
                    Value::String(profile.api_key.trim().to_string()),
                );
            } else {
                env.remove("CODEBUDDY_API_KEY");
            }
            if !profile.model.trim().is_empty() {
                env.insert(
                    "CODEBUDDY_MODEL".to_string(),
                    Value::String(profile.model.trim().to_string()),
                );
            } else {
                env.remove("CODEBUDDY_MODEL");
            }
        }
        if !env.is_empty() {
            root.insert("env".to_string(), Value::Object(env));
        }

        let settings_str = serde_json::to_string_pretty(&Value::Object(root))
            .map_err(|e| format!("序列化 CodeBuddy settings.json 失败: {}", e))?;
        atomic_write_file(&sp, &settings_str, true)?;

        let mut modified = vec![sp];
        if !profile.is_official && !profile.model.trim().is_empty() && !profile.base_url.trim().is_empty() {
            let mut models_doc = Self::read_json_object(&mp)?;
            let mut arr = match models_doc.remove("models") {
                Some(Value::Array(v)) => v,
                _ => Vec::new(),
            };
            let model_id = profile.model.trim().to_string();
            let entry = serde_json::json!({
                "id": model_id,
                "name": format!("{} ({})", model_id, profile.name.trim()),
                "vendor": if profile.extra_provider_key.trim().is_empty() {
                    profile.name.trim()
                } else {
                    profile.extra_provider_key.trim()
                },
                "apiKey": profile.api_key.trim(),
                "url": Self::normalize_chat_completions_url(&profile.base_url),
                "supportsToolCall": true,
                "supportsImages": true
            });
            arr.retain(|m| m.get("id").and_then(|v| v.as_str()) != Some(model_id.as_str()));
            arr.insert(0, entry);
            models_doc.insert("models".to_string(), Value::Array(arr));

            let mut avail = match models_doc.remove("availableModels") {
                Some(Value::Array(v)) => v,
                _ => Vec::new(),
            };
            if !avail.iter().any(|v| v.as_str() == Some(model_id.as_str())) {
                avail.insert(0, Value::String(model_id));
            }
            models_doc.insert("availableModels".to_string(), Value::Array(avail));

            let models_str = serde_json::to_string_pretty(&Value::Object(models_doc))
                .map_err(|e| format!("序列化 CodeBuddy models.json 失败: {}", e))?;
            atomic_write_file(&mp, &models_str, true)?;
            modified.push(mp);
        }

        Ok(modified)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_codebuddy_settings_and_models_chat_completions_url() {
        let home = std::env::temp_dir().join(format!(
            "ai_token_hud_codebuddy_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join(".codebuddy")).unwrap();
        let backup = home.join("_backup");
        let sp = home.join(".codebuddy").join("settings.json");
        let mp = home.join(".codebuddy").join("models.json");

        fs::write(&sp, r#"{ "keepMe": true }"#).unwrap();

        let sw = CodeBuddySwitcher;
        let mut p = ProviderProfile::new(SwitchTool::CodeBuddy, "GLM");
        p.base_url = "https://open.bigmodel.cn/api/paas/v4".to_string();
        p.api_key = "sk-cb-123".to_string();
        p.model = "glm-4.7".to_string();
        sw.apply_profile(&home, &backup, &p).unwrap();

        let s_after: Value = serde_json::from_str(&fs::read_to_string(&sp).unwrap()).unwrap();
        assert_eq!(s_after["keepMe"], true);
        assert_eq!(s_after["env"]["CODEBUDDY_MODEL"], "glm-4.7");

        let m_after: Value = serde_json::from_str(&fs::read_to_string(&mp).unwrap()).unwrap();
        assert_eq!(
            m_after["models"][0]["url"],
            "https://open.bigmodel.cn/api/paas/v4/chat/completions"
        );
        assert_eq!(m_after["availableModels"][0], "glm-4.7");
        assert_eq!(
            CodeBuddySwitcher::normalize_chat_completions_url("https://relay.test/v1/responses"),
            "https://relay.test/v1/responses"
        );

        let _ = fs::remove_dir_all(&home);
    }
}
