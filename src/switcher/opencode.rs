use std::fs;
use std::path::{Path, PathBuf};
use serde_json::{Map, Value};

use super::{
    atomic_write_file, backup_file_once, is_cli_installed, is_local_proxy_url, sanitize_toml_key,
    strip_jsonc_comments, LiveConfigSnapshot, ProviderProfile, SwitchTool, ToolSwitcher,
};

pub struct OpenCodeSwitcher;

impl OpenCodeSwitcher {
    fn config_opencode_json(home: &Path) -> PathBuf {
        home.join(".config").join("opencode").join("opencode.json")
    }

    fn config_opencode_jsonc(home: &Path) -> PathBuf {
        home.join(".config").join("opencode").join("opencode.jsonc")
    }

    fn legacy_opencode_json(home: &Path) -> PathBuf {
        home.join(".opencode").join("opencode.json")
    }

    fn auth_json_path(home: &Path) -> PathBuf {
        home.join(".local")
            .join("share")
            .join("opencode")
            .join("auth.json")
    }

    fn read_target_path(home: &Path) -> PathBuf {
        let p_json = Self::config_opencode_json(home);
        if p_json.exists() {
            return p_json;
        }
        let p_jsonc = Self::config_opencode_jsonc(home);
        if p_jsonc.exists() {
            return p_jsonc;
        }
        let p_legacy = Self::legacy_opencode_json(home);
        if p_legacy.exists() {
            return p_legacy;
        }
        p_json
    }

    /// 写入目标绝不覆写带注释的 `.jsonc`；若用户仅有 `opencode.jsonc`，则写入同目录 `opencode.json`
    fn write_target_path(home: &Path) -> PathBuf {
        let p_json = Self::config_opencode_json(home);
        if p_json.exists() {
            return p_json;
        }
        let p_jsonc = Self::config_opencode_jsonc(home);
        let p_legacy = Self::legacy_opencode_json(home);
        if p_legacy.exists() && !p_jsonc.exists() {
            return p_legacy;
        }
        p_json
    }

    fn read_json_map(path: &Path) -> Result<Map<String, Value>, String> {
        if !path.exists() {
            return Ok(Map::new());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("读取 OpenCode 配置失败 ({}): {}", path.display(), e))?;
        if raw.trim().is_empty() {
            return Ok(Map::new());
        }
        let cleaned = strip_jsonc_comments(&raw);
        let val: Value = serde_json::from_str(&cleaned)
            .map_err(|e| format!("解析 OpenCode 配置失败 ({}): {}", path.display(), e))?;
        match val {
            Value::Object(m) => Ok(m),
            _ => Err(format!("{} 根节点不是 JSON 对象", path.display())),
        }
    }

    fn resolve_provider_key(profile: &ProviderProfile) -> String {
        if !profile.opencode_provider_key.trim().is_empty() {
            sanitize_toml_key(&profile.opencode_provider_key)
        } else {
            sanitize_toml_key(&profile.name)
        }
    }
}

impl ToolSwitcher for OpenCodeSwitcher {
    fn config_paths(&self, home: &Path) -> Vec<PathBuf> {
        vec![Self::write_target_path(home), Self::auth_json_path(home)]
    }

    fn is_installed(&self, home: &Path) -> bool {
        is_cli_installed(home, &["opencode"])
            || Self::config_opencode_json(home).is_file()
            || Self::config_opencode_jsonc(home).is_file()
            || Self::legacy_opencode_json(home).is_file()
            || Self::auth_json_path(home).is_file()
            || home
                .join("AppData")
                .join("Roaming")
                .join("ai.opencode.desktop")
                .exists()
    }

    fn read_live(&self, home: &Path) -> LiveConfigSnapshot {
        let installed = self.is_installed(home);
        let read_cfg = Self::read_target_path(home);
        let auth_p = Self::auth_json_path(home);
        let mut snap = LiveConfigSnapshot::empty(
            SwitchTool::OpenCode,
            installed,
            vec![read_cfg.clone(), auth_p.clone()],
        );

        let cfg = Self::read_json_map(&read_cfg).unwrap_or_default();
        let auth = Self::read_json_map(&auth_p).unwrap_or_default();

        let model_str = cfg
            .get("model")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let active_provider_key = model_str
            .as_deref()
            .and_then(|m| m.split_once('/').map(|(p, _)| p.to_string()))
            .or_else(|| {
                cfg.get("provider")
                    .and_then(|v| v.as_object())
                    .and_then(|m| m.keys().next().cloned())
            })
            .or_else(|| auth.keys().next().cloned());

        let mut base_url = None;
        let mut has_key = false;

        if let Some(pk) = &active_provider_key {
            if let Some(p_obj) = cfg
                .get("provider")
                .and_then(|v| v.as_object())
                .and_then(|m| m.get(pk))
                .and_then(|v| v.as_object())
            {
                if let Some(bu) = p_obj
                    .get("options")
                    .and_then(|o| o.get("baseURL"))
                    .and_then(|v| v.as_str())
                {
                    let b = bu.trim().to_string();
                    if !b.is_empty() {
                        base_url = Some(b);
                    }
                }
                if let Some(ak) = p_obj
                    .get("options")
                    .and_then(|o| o.get("apiKey"))
                    .and_then(|v| v.as_str())
                {
                    if !ak.trim().is_empty() {
                        has_key = true;
                    }
                }
            }
            if let Some(ak) = auth
                .get(pk)
                .and_then(|v| v.get("key"))
                .and_then(|v| v.as_str())
            {
                if !ak.trim().is_empty() {
                    has_key = true;
                }
            }
        } else {
            has_key = auth.values().any(|v| {
                v.get("key")
                    .and_then(|k| k.as_str())
                    .is_some_and(|s| !s.trim().is_empty())
            });
        }

        snap.base_url = base_url;
        snap.model = model_str;
        snap.has_api_key = has_key;
        snap.local_proxy_detected = snap
            .base_url
            .as_deref()
            .is_some_and(is_local_proxy_url);
        snap.summary = match (&snap.base_url, &snap.model, &active_provider_key) {
            (Some(u), Some(m), _) => format!("{} · {}", u, m),
            (Some(u), None, _) => u.clone(),
            (None, Some(m), _) => m.clone(),
            (None, None, Some(pk)) => format!("provider: {}", pk),
            (None, None, None) => "Default / Unconfigured".to_string(),
        };
        snap
    }

    fn capture_live_profile(&self, home: &Path) -> Option<ProviderProfile> {
        let read_cfg = Self::read_target_path(home);
        let auth_p = Self::auth_json_path(home);
        if !read_cfg.exists() && !auth_p.exists() {
            return None;
        }
        let cfg = Self::read_json_map(&read_cfg).unwrap_or_default();
        let auth = Self::read_json_map(&auth_p).unwrap_or_default();

        let model_full = cfg
            .get("model")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let (pk_from_model, model_short) = match model_full.split_once('/') {
            Some((p, m)) => (Some(p.to_string()), m.to_string()),
            None => (None, model_full),
        };

        let pk = pk_from_model
            .or_else(|| {
                cfg.get("provider")
                    .and_then(|v| v.as_object())
                    .and_then(|m| m.keys().next().cloned())
            })
            .or_else(|| auth.keys().next().cloned())?;

        let p_obj = cfg
            .get("provider")
            .and_then(|v| v.as_object())
            .and_then(|m| m.get(&pk))
            .and_then(|v| v.as_object());

        let base_url = p_obj
            .and_then(|o| o.get("options")?.get("baseURL")?.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let npm = p_obj
            .and_then(|o| o.get("npm")?.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| "@ai-sdk/openai-compatible".to_string());
        let name = p_obj
            .and_then(|o| o.get("name")?.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Live ({})", pk));

        let api_key = auth
            .get(&pk)
            .and_then(|v| v.get("key"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .or_else(|| {
                p_obj
                    .and_then(|o| o.get("options")?.get("apiKey")?.as_str())
                    .map(|s| s.trim().to_string())
            })
            .unwrap_or_default();

        let mut extra_models: Vec<String> = p_obj
            .and_then(|o| o.get("models")?.as_object())
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        let primary_model = if !model_short.is_empty() {
            model_short
        } else {
            extra_models.first().cloned().unwrap_or_default()
        };
        extra_models.retain(|m| m != &primary_model);

        let mut profile = ProviderProfile::new(SwitchTool::OpenCode, name);
        profile.base_url = base_url;
        profile.api_key = api_key;
        profile.model = primary_model;
        profile.source = "live".to_string();
        profile.opencode_provider_key = pk;
        profile.opencode_npm = npm;
        profile.extra_models = extra_models;
        Some(profile)
    }

    fn apply_profile(
        &self,
        home: &Path,
        backup_root: &Path,
        profile: &ProviderProfile,
    ) -> Result<Vec<PathBuf>, String> {
        let write_cfg = Self::write_target_path(home);
        let auth_p = Self::auth_json_path(home);
        backup_file_once(&write_cfg, backup_root, SwitchTool::OpenCode.id())?;
        backup_file_once(&auth_p, backup_root, SwitchTool::OpenCode.id())?;

        // 如果目标是新文件，且同目录存在 .jsonc，则从 .jsonc 读取初始结构（不改动原 .jsonc）
        let mut cfg = if write_cfg.exists() {
            Self::read_json_map(&write_cfg)?
        } else {
            let jsonc = Self::config_opencode_jsonc(home);
            if jsonc.exists() {
                Self::read_json_map(&jsonc)?
            } else {
                Map::new()
            }
        };

        if !cfg.contains_key("$schema") {
            cfg.insert(
                "$schema".to_string(),
                Value::String("https://opencode.ai/config.json".to_string()),
            );
        }

        let mut modified = Vec::new();
        if profile.is_official {
            if !profile.model.trim().is_empty() {
                cfg.insert(
                    "model".to_string(),
                    Value::String(profile.model.trim().to_string()),
                );
            } else {
                cfg.remove("model");
            }
        } else {
            let pk = Self::resolve_provider_key(profile);
            if let Some(Value::Array(disabled)) = cfg.get_mut("disabled_providers") {
                disabled.retain(|v| v.as_str().map(str::trim) != Some(pk.as_str()));
            }
            let mut providers = match cfg.remove("provider") {
                Some(Value::Object(m)) => m,
                _ => Map::new(),
            };
            let mut p_entry = match providers.remove(&pk) {
                Some(Value::Object(m)) => m,
                _ => Map::new(),
            };

            let display = if profile.name.trim().is_empty() {
                pk.clone()
            } else {
                profile.name.trim().to_string()
            };
            p_entry.insert("name".to_string(), Value::String(display));
            let npm = if profile.opencode_npm.trim().is_empty() {
                "@ai-sdk/openai-compatible"
            } else {
                profile.opencode_npm.trim()
            };
            p_entry.insert("npm".to_string(), Value::String(npm.to_string()));

            let mut options = match p_entry.remove("options") {
                Some(Value::Object(m)) => m,
                _ => Map::new(),
            };
            if !profile.base_url.trim().is_empty() {
                options.insert(
                    "baseURL".to_string(),
                    Value::String(profile.base_url.trim().to_string()),
                );
            }
            if !options.is_empty() {
                p_entry.insert("options".to_string(), Value::Object(options));
            }

            let mut models_map = match p_entry.remove("models") {
                Some(Value::Object(m)) => m,
                _ => Map::new(),
            };
            let primary_model = profile.model.trim();
            if !primary_model.is_empty() {
                models_map
                    .entry(primary_model.to_string())
                    .or_insert_with(|| serde_json::json!({ "name": primary_model }));
                cfg.insert(
                    "model".to_string(),
                    Value::String(format!("{}/{}", pk, primary_model)),
                );
            }
            for m in &profile.extra_models {
                let mt = m.trim();
                if !mt.is_empty() {
                    models_map
                        .entry(mt.to_string())
                        .or_insert_with(|| serde_json::json!({ "name": mt }));
                }
            }
            if !models_map.is_empty() {
                p_entry.insert("models".to_string(), Value::Object(models_map));
            }

            providers.insert(pk.clone(), Value::Object(p_entry));
            cfg.insert("provider".to_string(), Value::Object(providers));

            if !profile.api_key.trim().is_empty() {
                let mut auth_map = Self::read_json_map(&auth_p)?;
                auth_map.insert(
                    pk,
                    serde_json::json!({
                        "type": "api",
                        "key": profile.api_key.trim(),
                    }),
                );
                let auth_str = serde_json::to_string_pretty(&Value::Object(auth_map))
                    .map_err(|e| format!("序列化 OpenCode auth.json 失败: {}", e))?;
                atomic_write_file(&auth_p, &auth_str, true)?;
                modified.push(auth_p);
            }
        }

        let cfg_str = serde_json::to_string_pretty(&Value::Object(cfg))
            .map_err(|e| format!("序列化 OpenCode config 失败: {}", e))?;
        atomic_write_file(&write_cfg, &cfg_str, false)?;
        modified.insert(0, write_cfg);
        Ok(modified)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_opencode_test_{}_{}",
            tag,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".config").join("opencode")).unwrap();
        fs::create_dir_all(dir.join(".local").join("share").join("opencode")).unwrap();
        dir
    }

    #[test]
    fn test_opencode_preserves_jsonc_and_merges_auth() {
        let home = temp_home("merge");
        let backup = home.join("_backup");
        let jsonc = home.join(".config").join("opencode").join("opencode.jsonc");
        let auth = home.join(".local").join("share").join("opencode").join("auth.json");

        fs::write(
            &jsonc,
            r#"{
  // keep this jsonc untouched
  "$schema": "https://opencode.ai/config.json",
  "plugin": ["@tarquinen/opencode-dcp"]
}"#,
        )
        .unwrap();
        fs::write(&auth, r#"{ "existing_p": { "type": "api", "key": "sk-keep" } }"#).unwrap();

        let sw = OpenCodeSwitcher;
        let mut p = ProviderProfile::new(SwitchTool::OpenCode, "tflow");
        p.opencode_provider_key = "tflow".to_string();
        p.base_url = "https://tflow.ai-links.com/v1".to_string();
        p.api_key = "sk-tflow-123".to_string();
        p.model = "deepseek-v4.1-flash".to_string();
        p.extra_models = vec!["qwen3.6-plus".to_string()];
        sw.apply_profile(&home, &backup, &p).unwrap();

        // 原 .jsonc 必须保持原样
        assert!(fs::read_to_string(&jsonc).unwrap().contains("// keep this jsonc untouched"));

        let written_json = home.join(".config").join("opencode").join("opencode.json");
        let cfg: Value = serde_json::from_str(&fs::read_to_string(&written_json).unwrap()).unwrap();
        assert_eq!(cfg["plugin"][0], "@tarquinen/opencode-dcp");
        assert_eq!(cfg["model"], "tflow/deepseek-v4.1-flash");
        assert_eq!(
            cfg["provider"]["tflow"]["options"]["baseURL"],
            "https://tflow.ai-links.com/v1"
        );
        assert!(cfg["provider"]["tflow"]["models"].get("qwen3.6-plus").is_some());

        let auth_after: Value = serde_json::from_str(&fs::read_to_string(&auth).unwrap()).unwrap();
        assert_eq!(auth_after["existing_p"]["key"], "sk-keep");
        assert_eq!(auth_after["tflow"]["key"], "sk-tflow-123");

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn test_opencode_jsonc_trailing_commas_and_disabled_providers() {
        let home = temp_home("trailing_commas");
        let backup = home.join("_backup");
        let jsonc = home.join(".config").join("opencode").join("opencode.jsonc");

        fs::write(
            &jsonc,
            r#"{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "servers": {
      "pg-local": {
        "command": [
          "bash",
          "-lc",
          "echo hi",
        ],
      },
    },
  },
  "disabled_providers": [
    "tflow",
    "other-disabled",
  ],
  "provider": {
    "tflow": {
      "name": "tflow",
      "npm": "@ai-sdk/openai-compatible",
      "options": {
        "baseURL": "https://tflow.example/v1",
      },
      "models": {
        "deepseek-v4.1-flash": {
          "name": "deepseek-v4.1-flash",
        },
      },
    },
  },
}"#,
        )
        .unwrap();

        let sw = OpenCodeSwitcher;
        let snap = sw.read_live(&home);
        assert!(snap.installed);
        assert_eq!(snap.base_url.as_deref(), Some("https://tflow.example/v1"));

        let captured = sw.capture_live_profile(&home).expect("capture should succeed with trailing commas");
        assert_eq!(captured.opencode_provider_key, "tflow");
        assert_eq!(captured.model, "deepseek-v4.1-flash");

        let mut p = ProviderProfile::new(SwitchTool::OpenCode, "tflow");
        p.opencode_provider_key = "tflow".to_string();
        p.base_url = "https://tflow.example/v1".to_string();
        p.api_key = "sk-test-ok".to_string();
        p.model = "deepseek-v4.1-flash".to_string();
        sw.apply_profile(&home, &backup, &p).unwrap();

        let written_json = home.join(".config").join("opencode").join("opencode.json");
        let cfg: Value = serde_json::from_str(&fs::read_to_string(&written_json).unwrap()).unwrap();
        let disabled = cfg["disabled_providers"].as_array().unwrap();
        assert!(!disabled.iter().any(|v| v.as_str() == Some("tflow")));
        assert!(disabled.iter().any(|v| v.as_str() == Some("other-disabled")));
        assert!(fs::read_to_string(&jsonc).unwrap().contains("\"echo hi\","));

        let _ = fs::remove_dir_all(&home);
    }
}
