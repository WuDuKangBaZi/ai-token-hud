use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use serde_json::{Map, Value};

use super::{
    atomic_write_file, backup_file_once, is_cli_installed, is_local_proxy_url, LiveConfigSnapshot,
    ProviderProfile, SwitchTool, ToolSwitcher,
};

pub struct GeminiSwitcher;

const GEMINI_MANAGED_ENV_KEYS: [&str; 3] = [
    "GOOGLE_GEMINI_BASE_URL",
    "GEMINI_API_KEY",
    "GEMINI_MODEL",
];

impl GeminiSwitcher {
    fn env_path(home: &Path) -> PathBuf {
        home.join(".gemini").join(".env")
    }

    fn settings_path(home: &Path) -> PathBuf {
        home.join(".gemini").join("settings.json")
    }

    fn parse_env(path: &Path) -> HashMap<String, String> {
        let mut map = HashMap::new();
        let Ok(raw) = fs::read_to_string(path) else {
            return map;
        };
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let body = trimmed.strip_prefix("export ").unwrap_or(trimmed);
            if let Some((k, v)) = body.split_once('=') {
                let key = k.trim();
                let mut val = v.trim();
                if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
                    || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
                {
                    val = &val[1..val.len() - 1];
                }
                if !key.is_empty() {
                    map.insert(key.to_string(), val.to_string());
                }
            }
        }
        map
    }

    fn format_env_value(val: &str) -> String {
        if val.contains(' ') || val.contains('#') || val.contains('"') {
            format!("\"{}\"", val.replace('"', "\\\""))
        } else {
            val.to_string()
        }
    }

    fn update_env_lines(existing: &str, updates: &[(&str, Option<&str>)]) -> String {
        let mut handled = HashMap::new();
        let mut out_lines: Vec<String> = Vec::new();

        for line in existing.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                out_lines.push(line.to_string());
                continue;
            }
            let body = trimmed.strip_prefix("export ").unwrap_or(trimmed);
            if let Some((k, _)) = body.split_once('=') {
                let key = k.trim();
                if let Some((_, new_val_opt)) = updates.iter().find(|(uk, _)| *uk == key) {
                    handled.insert(key.to_string(), true);
                    if let Some(new_val) = new_val_opt {
                        out_lines.push(format!("{}={}", key, Self::format_env_value(new_val)));
                    }
                    continue;
                }
            }
            out_lines.push(line.to_string());
        }

        for (k, v_opt) in updates {
            if !handled.contains_key(*k) {
                if let Some(v) = v_opt {
                    out_lines.push(format!("{}={}", k, Self::format_env_value(v)));
                }
            }
        }

        let mut joined = out_lines.join("\n");
        if !joined.is_empty() && !joined.ends_with('\n') {
            joined.push('\n');
        }
        joined
    }
    pub(crate) fn has_gemini_cli_auth_settings(path: &Path) -> bool {
        let Ok(raw) = fs::read_to_string(path) else {
            return false;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            return false;
        };
        val.get("security")
            .and_then(|s| s.get("auth"))
            .and_then(|a| a.get("selectedType"))
            .and_then(|t| t.as_str())
            .is_some_and(|s| !s.trim().is_empty())
    }
}

impl ToolSwitcher for GeminiSwitcher {
    fn config_paths(&self, home: &Path) -> Vec<PathBuf> {
        vec![Self::env_path(home), Self::settings_path(home)]
    }

    fn is_installed(&self, home: &Path) -> bool {
        is_cli_installed(home, &["gemini"])
            || Self::env_path(home).is_file()
            || Self::has_gemini_cli_auth_settings(&Self::settings_path(home))
    }

    fn read_live(&self, home: &Path) -> LiveConfigSnapshot {
        let installed = self.is_installed(home);
        let paths = self.config_paths(home);
        let mut snap = LiveConfigSnapshot::empty(SwitchTool::Gemini, installed, paths.clone());

        let env = Self::parse_env(&paths[0]);
        let base_url = env
            .get("GOOGLE_GEMINI_BASE_URL")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let api_key = env
            .get("GEMINI_API_KEY")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let model = env
            .get("GEMINI_MODEL")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let selected_type = fs::read_to_string(&paths[1])
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| {
                v.get("security")?
                    .get("auth")?
                    .get("selectedType")?
                    .as_str()
                    .map(|s| s.to_string())
            });

        snap.has_api_key = api_key.is_some();
        snap.base_url = base_url;
        snap.model = model;
        snap.local_proxy_detected = snap
            .base_url
            .as_deref()
            .is_some_and(is_local_proxy_url);
        snap.is_official = snap.base_url.is_none()
            && (!snap.has_api_key || selected_type.as_deref() == Some("oauth-personal"));

        snap.summary = match (&snap.base_url, &snap.model) {
            (Some(u), Some(m)) => format!("{} · {}", u, m),
            (Some(u), None) => u.clone(),
            (None, Some(m)) => format!(
                "{} · {}",
                selected_type.as_deref().unwrap_or("Official"),
                m
            ),
            (None, None) => selected_type.unwrap_or_else(|| "Google Official".to_string()),
        };
        snap
    }

    fn capture_live_profile(&self, home: &Path) -> Option<ProviderProfile> {
        let env_p = Self::env_path(home);
        let set_p = Self::settings_path(home);
        if !env_p.exists() && !set_p.exists() {
            return None;
        }
        let env = Self::parse_env(&env_p);
        let base_url = env
            .get("GOOGLE_GEMINI_BASE_URL")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let api_key = env
            .get("GEMINI_API_KEY")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let model = env
            .get("GEMINI_MODEL")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        let is_official = base_url.is_empty() && api_key.is_empty();
        let name = if is_official {
            "Google Official".to_string()
        } else if !base_url.is_empty() {
            format!("Live ({})", base_url)
        } else {
            "Live Gemini".to_string()
        };

        let mut profile = ProviderProfile::new(SwitchTool::Gemini, name);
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
        let env_path = Self::env_path(home);
        let settings_path = Self::settings_path(home);
        backup_file_once(&env_path, backup_root, SwitchTool::Gemini.id())?;
        backup_file_once(&settings_path, backup_root, SwitchTool::Gemini.id())?;

        let existing_env = fs::read_to_string(&env_path).unwrap_or_default();
        let new_env = if profile.is_official {
            Self::update_env_lines(
                &existing_env,
                &[
                    (GEMINI_MANAGED_ENV_KEYS[0], None),
                    (GEMINI_MANAGED_ENV_KEYS[1], None),
                    (GEMINI_MANAGED_ENV_KEYS[2], None),
                ],
            )
        } else {
            let bu = profile.base_url.trim();
            let ak = profile.api_key.trim();
            let md = profile.model.trim();
            Self::update_env_lines(
                &existing_env,
                &[
                    (GEMINI_MANAGED_ENV_KEYS[0], if bu.is_empty() { None } else { Some(bu) }),
                    (GEMINI_MANAGED_ENV_KEYS[1], if ak.is_empty() { None } else { Some(ak) }),
                    (GEMINI_MANAGED_ENV_KEYS[2], if md.is_empty() { None } else { Some(md) }),
                ],
            )
        };
        atomic_write_file(&env_path, &new_env, true)?;

        // 同步更新 settings.json 中的 security.auth.selectedType，保留其他字段
        let mut root = if settings_path.exists() {
            let raw = fs::read_to_string(&settings_path).unwrap_or_default();
            serde_json::from_str::<Value>(&raw)
                .ok()
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default()
        } else {
            Map::new()
        };

        let mut sec = match root.remove("security") {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };
        let mut auth = match sec.remove("auth") {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };
        let selected_type = if profile.is_official {
            "oauth-personal"
        } else {
            "gemini-api-key"
        };
        auth.insert(
            "selectedType".to_string(),
            Value::String(selected_type.to_string()),
        );
        sec.insert("auth".to_string(), Value::Object(auth));
        root.insert("security".to_string(), Value::Object(sec));

        let settings_json = serde_json::to_string_pretty(&Value::Object(root))
            .map_err(|e| format!("序列化 Gemini settings.json 失败: {}", e))?;
        atomic_write_file(&settings_path, &settings_json, false)?;

        Ok(vec![env_path, settings_path])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_gemini_test_{}_{}",
            tag,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".gemini")).unwrap();
        dir
    }

    #[test]
    fn test_gemini_env_and_settings_merge_and_official() {
        let home = temp_home("merge");
        let backup = home.join("_backup");
        let env_p = home.join(".gemini").join(".env");
        let set_p = home.join(".gemini").join("settings.json");

        fs::write(&env_p, "# Keep comment\nCUSTOM_FLAG=true\nGEMINI_API_KEY=old\n").unwrap();
        fs::write(&set_p, r#"{ "theme": "dark", "security": { "auth": { "selectedType": "oauth-personal" } } }"#).unwrap();

        let sw = GeminiSwitcher;
        let mut p = ProviderProfile::new(SwitchTool::Gemini, "Gemini Proxy");
        p.base_url = "https://gemini.proxy.dev".to_string();
        p.api_key = "AIzaTestKey12345".to_string();
        p.model = "gemini-2.5-pro".to_string();
        sw.apply_profile(&home, &backup, &p).unwrap();

        let env_after = fs::read_to_string(&env_p).unwrap();
        assert!(env_after.contains("# Keep comment"));
        assert!(env_after.contains("CUSTOM_FLAG=true"));
        assert!(env_after.contains("GOOGLE_GEMINI_BASE_URL=https://gemini.proxy.dev"));
        assert!(env_after.contains("GEMINI_API_KEY=AIzaTestKey12345"));
        assert!(env_after.contains("GEMINI_MODEL=gemini-2.5-pro"));

        let set_after: Value = serde_json::from_str(&fs::read_to_string(&set_p).unwrap()).unwrap();
        assert_eq!(set_after["theme"], "dark");
        assert_eq!(set_after["security"]["auth"]["selectedType"], "gemini-api-key");

        let mut official = ProviderProfile::new(SwitchTool::Gemini, "Google Official");
        official.is_official = true;
        sw.apply_profile(&home, &backup, &official).unwrap();

        let env_off = fs::read_to_string(&env_p).unwrap();
        assert!(env_off.contains("CUSTOM_FLAG=true"));
        assert!(!env_off.contains("GOOGLE_GEMINI_BASE_URL"));
        assert!(!env_off.contains("GEMINI_API_KEY"));
        let set_off: Value = serde_json::from_str(&fs::read_to_string(&set_p).unwrap()).unwrap();
        assert_eq!(set_off["security"]["auth"]["selectedType"], "oauth-personal");

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn test_gemini_ignores_antigravity_only_directory() {
        let home = temp_home("agy_only");
        fs::create_dir_all(home.join(".gemini").join("antigravity")).unwrap();
        let sw = GeminiSwitcher;
        assert!(
            !sw.is_installed(&home),
            "Antigravity 产生的 .gemini/antigravity 不应误判为已安装 Gemini CLI"
        );
        fs::write(home.join(".gemini").join(".env"), "GEMINI_API_KEY=abc\n").unwrap();
        assert!(sw.is_installed(&home));
        let _ = fs::remove_dir_all(&home);
    }
}
