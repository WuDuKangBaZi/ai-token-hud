use std::fs;
use std::path::{Path, PathBuf};
use serde_json::{Map, Value};

use super::{
    atomic_write_file, backup_file_once, is_cli_installed, is_local_proxy_url,
    LiveConfigSnapshot, ProviderProfile, SwitchTool, ToolSwitcher,
};

pub struct IFlowSwitcher;

impl IFlowSwitcher {
    fn settings_path(home: &Path) -> PathBuf {
        home.join(".iflow").join("settings.json")
    }

    fn read_json_object(path: &Path) -> Result<Map<String, Value>, String> {
        if !path.exists() {
            return Ok(Map::new());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("读取 iFlow 配置失败 ({}): {}", path.display(), e))?;
        if raw.trim().is_empty() {
            return Ok(Map::new());
        }
        let val: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("解析 iFlow settings.json 失败: {}", e))?;
        match val {
            Value::Object(m) => Ok(m),
            _ => Err("iFlow settings.json 根节点不是 JSON 对象".to_string()),
        }
    }
}

impl ToolSwitcher for IFlowSwitcher {
    fn config_paths(&self, home: &Path) -> Vec<PathBuf> {
        vec![Self::settings_path(home)]
    }

    fn is_installed(&self, home: &Path) -> bool {
        is_cli_installed(home, &["iflow"]) || Self::settings_path(home).is_file()
    }

    fn read_live(&self, home: &Path) -> LiveConfigSnapshot {
        let installed = self.is_installed(home);
        let paths = self.config_paths(home);
        let mut snap = LiveConfigSnapshot::empty(SwitchTool::IFlow, installed, paths.clone());

        let Ok(root) = Self::read_json_object(&paths[0]) else {
            snap.summary = "settings.json 解析失败".to_string();
            return snap;
        };

        let base_url = root
            .get("baseUrl")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let api_key = root
            .get("apiKey")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let model = root
            .get("modelName")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let auth_type = root
            .get("selectedAuthType")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        snap.base_url = base_url;
        snap.model = model;
        snap.has_api_key = api_key.is_some();
        snap.local_proxy_detected = snap.base_url.as_deref().is_some_and(is_local_proxy_url);
        snap.is_official = auth_type == "iflow" || (snap.base_url.is_none() && !snap.has_api_key);
        snap.summary = match (&snap.base_url, &snap.model) {
            (Some(u), Some(m)) => format!("{} · {}", u, m),
            (Some(u), None) => u.clone(),
            (None, Some(m)) => format!("iFlow Official · {}", m),
            (None, None) => {
                if auth_type.is_empty() {
                    "iFlow Official".to_string()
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
        let base_url = root
            .get("baseUrl")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let api_key = root
            .get("apiKey")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let model = root
            .get("modelName")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        let is_official = base_url.is_empty() && api_key.is_empty();
        let name = if is_official {
            "iFlow Official".to_string()
        } else {
            format!("Live ({})", base_url)
        };
        let mut profile = ProviderProfile::new(SwitchTool::IFlow, name);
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
        let path = Self::settings_path(home);
        backup_file_once(&path, backup_root, SwitchTool::IFlow.id())?;
        let mut root = Self::read_json_object(&path)?;

        if profile.is_official {
            root.insert("selectedAuthType".to_string(), Value::String("iflow".to_string()));
            root.remove("baseUrl");
            root.remove("apiKey");
            if !profile.model.trim().is_empty() {
                root.insert("modelName".to_string(), Value::String(profile.model.trim().to_string()));
            }
        } else {
            root.insert(
                "selectedAuthType".to_string(),
                Value::String("openai-compatible".to_string()),
            );
            if !profile.base_url.trim().is_empty() {
                root.insert("baseUrl".to_string(), Value::String(profile.base_url.trim().to_string()));
            } else {
                root.remove("baseUrl");
            }
            if !profile.api_key.trim().is_empty() {
                root.insert("apiKey".to_string(), Value::String(profile.api_key.trim().to_string()));
            } else {
                root.remove("apiKey");
            }
            if !profile.model.trim().is_empty() {
                root.insert("modelName".to_string(), Value::String(profile.model.trim().to_string()));
            }
        }

        let formatted = serde_json::to_string_pretty(&Value::Object(root))
            .map_err(|e| format!("序列化 iFlow settings.json 失败: {}", e))?;
        atomic_write_file(&path, &formatted, true)?;
        Ok(vec![path])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_iflow_merge_and_official_switch() {
        let home = std::env::temp_dir().join(format!(
            "ai_token_hud_iflow_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join(".iflow")).unwrap();
        let backup = home.join("_backup");
        let settings = home.join(".iflow").join("settings.json");

        fs::write(&settings, r#"{ "theme": "Default", "mcpServers": { "gh": {} } }"#).unwrap();

        let sw = IFlowSwitcher;
        assert!(sw.is_installed(&home));

        let mut p = ProviderProfile::new(SwitchTool::IFlow, "Bailian");
        p.base_url = "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string();
        p.api_key = "sk-iflow-test".to_string();
        p.model = "qwen3-coder-plus".to_string();
        sw.apply_profile(&home, &backup, &p).unwrap();

        let parsed: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(parsed["theme"], "Default");
        assert!(parsed["mcpServers"]["gh"].is_object());
        assert_eq!(parsed["selectedAuthType"], "openai-compatible");
        assert_eq!(parsed["modelName"], "qwen3-coder-plus");

        let mut off = ProviderProfile::new(SwitchTool::IFlow, "iFlow Official");
        off.is_official = true;
        sw.apply_profile(&home, &backup, &off).unwrap();
        let parsed2: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(parsed2["selectedAuthType"], "iflow");
        assert!(parsed2.get("baseUrl").is_none());

        let _ = fs::remove_dir_all(&home);
    }
}
