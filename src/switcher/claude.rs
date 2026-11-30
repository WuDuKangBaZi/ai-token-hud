use std::fs;
use std::path::{Path, PathBuf};
use serde_json::{Map, Value};

use super::{
    atomic_write_file, backup_file_once, is_cli_installed, is_local_proxy_url, LiveConfigSnapshot,
    ProviderProfile, SwitchTool, ToolSwitcher,
};

pub struct ClaudeSwitcher;

const CLAUDE_MANAGED_ENV_KEYS: [&str; 7] = [
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
];

impl ClaudeSwitcher {
    fn settings_path(home: &Path) -> PathBuf {
        home.join(".claude").join("settings.json")
    }

    fn read_json_object(path: &Path) -> Result<Map<String, Value>, String> {
        if !path.exists() {
            return Ok(Map::new());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("读取 Claude 配置失败 ({}): {}", path.display(), e))?;
        if raw.trim().is_empty() {
            return Ok(Map::new());
        }
        let val: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("解析 Claude settings.json 失败: {}", e))?;
        match val {
            Value::Object(map) => Ok(map),
            _ => Err("Claude settings.json 根节点不是 JSON 对象".to_string()),
        }
    }

    fn get_env_str(env: &Map<String, Value>, key: &str) -> String {
        env.get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }
}

impl ToolSwitcher for ClaudeSwitcher {
    fn config_paths(&self, home: &Path) -> Vec<PathBuf> {
        vec![Self::settings_path(home)]
    }

    fn is_installed(&self, home: &Path) -> bool {
        is_cli_installed(home, &["claude"])
            || Self::settings_path(home).is_file()
            || home.join(".claude.json").is_file()
    }

    fn read_live(&self, home: &Path) -> LiveConfigSnapshot {
        let installed = self.is_installed(home);
        let paths = self.config_paths(home);
        let mut snap = LiveConfigSnapshot::empty(SwitchTool::Claude, installed, paths.clone());

        let Ok(root) = Self::read_json_object(&paths[0]) else {
            snap.summary = "settings.json 解析失败".to_string();
            return snap;
        };

        let env = root
            .get("env")
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();

        let base_url = Self::get_env_str(&env, "ANTHROPIC_BASE_URL");
        let token = {
            let t = Self::get_env_str(&env, "ANTHROPIC_AUTH_TOKEN");
            if t.is_empty() {
                Self::get_env_str(&env, "ANTHROPIC_API_KEY")
            } else {
                t
            }
        };
        let model = Self::get_env_str(&env, "ANTHROPIC_MODEL");

        snap.has_api_key = !token.is_empty();
        snap.local_proxy_detected = is_local_proxy_url(&base_url);
        snap.base_url = if base_url.is_empty() {
            None
        } else {
            Some(base_url)
        };
        snap.model = if model.is_empty() { None } else { Some(model) };
        snap.is_official = snap.base_url.is_none() && !snap.has_api_key;
        snap.summary = match (&snap.base_url, &snap.model) {
            (Some(u), Some(m)) => format!("{} · {}", u, m),
            (Some(u), None) => u.clone(),
            (None, Some(m)) => format!("Official / OAuth · {}", m),
            (None, None) => "Official / OAuth".to_string(),
        };
        snap
    }

    fn capture_live_profile(&self, home: &Path) -> Option<ProviderProfile> {
        let path = Self::settings_path(home);
        if !path.exists() {
            return None;
        }
        let root = Self::read_json_object(&path).ok()?;
        let env = root
            .get("env")
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();

        let base_url = Self::get_env_str(&env, "ANTHROPIC_BASE_URL");
        let auth_token = Self::get_env_str(&env, "ANTHROPIC_AUTH_TOKEN");
        let api_key_alt = Self::get_env_str(&env, "ANTHROPIC_API_KEY");
        let api_key = if !auth_token.is_empty() {
            auth_token
        } else {
            api_key_alt
        };
        let model = Self::get_env_str(&env, "ANTHROPIC_MODEL");

        let is_official = base_url.is_empty() && api_key.is_empty();
        let name = if is_official {
            "Claude Official".to_string()
        } else if !base_url.is_empty() {
            format!("Live ({})", base_url)
        } else {
            "Live Claude".to_string()
        };

        let mut profile = ProviderProfile::new(SwitchTool::Claude, name);
        profile.base_url = base_url;
        profile.api_key = api_key;
        profile.model = model;
        profile.is_official = is_official;
        profile.source = "live".to_string();
        profile.claude_opus_model = Self::get_env_str(&env, "ANTHROPIC_DEFAULT_OPUS_MODEL");
        profile.claude_sonnet_model = Self::get_env_str(&env, "ANTHROPIC_DEFAULT_SONNET_MODEL");
        profile.claude_haiku_model = Self::get_env_str(&env, "ANTHROPIC_DEFAULT_HAIKU_MODEL");
        Some(profile)
    }

    fn apply_profile(
        &self,
        home: &Path,
        backup_root: &Path,
        profile: &ProviderProfile,
    ) -> Result<Vec<PathBuf>, String> {
        let path = Self::settings_path(home);
        backup_file_once(&path, backup_root, SwitchTool::Claude.id())?;

        let mut root = Self::read_json_object(&path)?;
        let mut env = match root.remove("env") {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };

        if profile.is_official {
            for k in CLAUDE_MANAGED_ENV_KEYS {
                env.remove(k);
            }
        } else {
            let set_or_remove = |m: &mut Map<String, Value>, k: &str, v: &str| {
                let trimmed = v.trim();
                if trimmed.is_empty() {
                    m.remove(k);
                } else {
                    m.insert(k.to_string(), Value::String(trimmed.to_string()));
                }
            };
            set_or_remove(&mut env, "ANTHROPIC_BASE_URL", &profile.base_url);
            set_or_remove(&mut env, "ANTHROPIC_AUTH_TOKEN", &profile.api_key);
            // 防止 ANTHROPIC_API_KEY 与 ANTHROPIC_AUTH_TOKEN 并存引发 Claude Code 冲突提示
            if !profile.api_key.trim().is_empty() {
                env.remove("ANTHROPIC_API_KEY");
            }
            set_or_remove(&mut env, "ANTHROPIC_MODEL", &profile.model);
            set_or_remove(
                &mut env,
                "ANTHROPIC_DEFAULT_OPUS_MODEL",
                &profile.claude_opus_model,
            );
            set_or_remove(
                &mut env,
                "ANTHROPIC_DEFAULT_SONNET_MODEL",
                &profile.claude_sonnet_model,
            );
            set_or_remove(
                &mut env,
                "ANTHROPIC_DEFAULT_HAIKU_MODEL",
                &profile.claude_haiku_model,
            );
        }

        if !env.is_empty() {
            root.insert("env".to_string(), Value::Object(env));
        }

        let formatted = serde_json::to_string_pretty(&Value::Object(root))
            .map_err(|e| format!("序列化 Claude settings.json 失败: {}", e))?;
        atomic_write_file(&path, &formatted, true)?;
        Ok(vec![path])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_claude_test_{}_{}",
            tag,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".claude")).unwrap();
        dir
    }

    #[test]
    fn test_claude_merge_preserves_unrelated_fields_and_switches_official() {
        let home = temp_home("merge");
        let backup = home.join("_backup");
        let settings = home.join(".claude").join("settings.json");

        fs::write(
            &settings,
            r#"{
  "autoCompactEnabled": true,
  "permissions": { "allow": ["Bash(git status)"] },
  "env": {
    "CLAUDE_AUTOCOMPACT_PCT_OVERRIDE": "40",
    "ANTHROPIC_BASE_URL": "http://127.0.0.1:3425",
    "ANTHROPIC_API_KEY": "old-key"
  }
}"#,
        )
        .unwrap();

        let sw = ClaudeSwitcher;
        let live_before = sw.read_live(&home);
        assert!(live_before.local_proxy_detected);

        let mut custom = ProviderProfile::new(SwitchTool::Claude, "Relay A");
        custom.base_url = "https://api.example.com".to_string();
        custom.api_key = "sk-ant-test-12345".to_string();
        custom.model = "claude-sonnet-4-6".to_string();
        custom.claude_haiku_model = "claude-haiku-4-5".to_string();
        sw.apply_profile(&home, &backup, &custom).unwrap();

        // 首次备份必须已生成
        assert!(backup.join("claude").join("settings.json.initial.bak").exists());

        let parsed: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(parsed["autoCompactEnabled"], true);
        assert_eq!(parsed["permissions"]["allow"][0], "Bash(git status)");
        assert_eq!(parsed["env"]["CLAUDE_AUTOCOMPACT_PCT_OVERRIDE"], "40");
        assert_eq!(parsed["env"]["ANTHROPIC_BASE_URL"], "https://api.example.com");
        assert_eq!(parsed["env"]["ANTHROPIC_AUTH_TOKEN"], "sk-ant-test-12345");
        assert!(parsed["env"].get("ANTHROPIC_API_KEY").is_none());
        assert_eq!(parsed["env"]["ANTHROPIC_MODEL"], "claude-sonnet-4-6");
        assert_eq!(parsed["env"]["ANTHROPIC_DEFAULT_HAIKU_MODEL"], "claude-haiku-4-5");

        // 切回官方模式：清除渠道 env，保留无关 env 与权限配置
        let mut official = ProviderProfile::new(SwitchTool::Claude, "Claude Official");
        official.is_official = true;
        sw.apply_profile(&home, &backup, &official).unwrap();

        let parsed2: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(parsed2["env"]["CLAUDE_AUTOCOMPACT_PCT_OVERRIDE"], "40");
        assert!(parsed2["env"].get("ANTHROPIC_BASE_URL").is_none());
        assert!(parsed2["env"].get("ANTHROPIC_AUTH_TOKEN").is_none());
        assert_eq!(parsed2["permissions"]["allow"][0], "Bash(git status)");

        let _ = fs::remove_dir_all(&home);
    }
}
