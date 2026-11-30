use std::fs;
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table};

use super::{
    atomic_write_file, backup_file_once, is_cli_installed, is_local_proxy_url, sanitize_toml_key,
    LiveConfigSnapshot, ProviderProfile, SwitchTool, ToolSwitcher,
};

pub struct KimiSwitcher;

impl KimiSwitcher {
    fn config_path(home: &Path) -> PathBuf {
        if !cfg!(test) {
            if let Ok(custom) = std::env::var("KIMI_CODE_HOME") {
                let trimmed = custom.trim();
                if !trimmed.is_empty() {
                    return PathBuf::from(trimmed).join("config.toml");
                }
            }
        }
        let modern = home.join(".kimi-code").join("config.toml");
        let legacy = home.join(".kimi").join("config.toml");
        if modern.is_file() {
            modern
        } else if legacy.is_file() {
            legacy
        } else {
            modern
        }
    }

    fn read_toml_doc(path: &Path) -> Result<DocumentMut, String> {
        if !path.exists() {
            return Ok(DocumentMut::new());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("读取 Kimi Code 配置失败 ({}): {}", path.display(), e))?;
        if raw.trim().is_empty() {
            return Ok(DocumentMut::new());
        }
        raw.parse::<DocumentMut>()
            .map_err(|e| format!("解析 Kimi config.toml 失败: {}", e))
    }
}

impl ToolSwitcher for KimiSwitcher {
    fn config_paths(&self, home: &Path) -> Vec<PathBuf> {
        vec![Self::config_path(home)]
    }

    fn is_installed(&self, home: &Path) -> bool {
        is_cli_installed(home, &["kimi"])
            || home.join(".kimi-code").join("config.toml").is_file()
            || home.join(".kimi").join("config.toml").is_file()
    }

    fn read_live(&self, home: &Path) -> LiveConfigSnapshot {
        let installed = self.is_installed(home);
        let paths = self.config_paths(home);
        let mut snap = LiveConfigSnapshot::empty(SwitchTool::Kimi, installed, paths.clone());

        let Ok(doc) = Self::read_toml_doc(&paths[0]) else {
            snap.summary = "config.toml 解析失败".to_string();
            return snap;
        };

        let default_model_alias = doc
            .get("default_model")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let mut active_provider: Option<String> = None;
        let mut real_model = default_model_alias.clone();

        if let Some(alias) = &default_model_alias {
            if let Some(tbl) = doc
                .get("models")
                .and_then(|m| m.get(alias))
                .and_then(|t| t.as_table_like())
            {
                if let Some(pk) = tbl.get("provider").and_then(|v| v.as_str()) {
                    active_provider = Some(pk.trim().to_string());
                }
                if let Some(m) = tbl.get("model").and_then(|v| v.as_str()) {
                    real_model = Some(m.trim().to_string());
                }
            }
        }

        if active_provider.is_none() {
            active_provider = doc
                .get("providers")
                .and_then(|p| p.as_table_like())
                .and_then(|t| t.iter().next().map(|(k, _)| k.to_string()));
        }

        let mut base_url = None;
        let mut has_key = false;
        if let Some(pk) = &active_provider {
            if let Some(tbl) = doc
                .get("providers")
                .and_then(|p| p.get(pk))
                .and_then(|t| t.as_table_like())
            {
                base_url = tbl
                    .get("base_url")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                has_key = tbl
                    .get("api_key")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| !s.trim().is_empty());
            }
        }

        snap.base_url = base_url;
        snap.model = real_model;
        snap.has_api_key = has_key;
        snap.local_proxy_detected = snap.base_url.as_deref().is_some_and(is_local_proxy_url);
        snap.is_official = snap
            .base_url
            .as_deref()
            .is_some_and(|u| u.contains("kimi.com") || u.contains("moonshot.cn"))
            || (snap.base_url.is_none() && !snap.has_api_key);

        snap.summary = match (&snap.base_url, &snap.model, &active_provider) {
            (Some(u), Some(m), _) => format!("{} · {}", u, m),
            (Some(u), None, _) => u.clone(),
            (None, Some(m), Some(pk)) => format!("{} · {}", pk, m),
            (None, Some(m), None) => m.clone(),
            (None, None, Some(pk)) => pk.clone(),
            (None, None, None) => "Kimi Default".to_string(),
        };
        snap
    }

    fn capture_live_profile(&self, home: &Path) -> Option<ProviderProfile> {
        let path = Self::config_path(home);
        if !path.is_file() {
            return None;
        }
        let doc = Self::read_toml_doc(&path).ok()?;
        let default_alias = doc
            .get("default_model")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        let mut provider_key = String::new();
        let mut model_name = default_alias.clone();
        if !default_alias.is_empty() {
            if let Some(tbl) = doc
                .get("models")
                .and_then(|m| m.get(&default_alias))
                .and_then(|t| t.as_table_like())
            {
                if let Some(pk) = tbl.get("provider").and_then(|v| v.as_str()) {
                    provider_key = pk.trim().to_string();
                }
                if let Some(m) = tbl.get("model").and_then(|v| v.as_str()) {
                    model_name = m.trim().to_string();
                }
            }
        }
        if provider_key.is_empty() {
            provider_key = doc
                .get("providers")
                .and_then(|p| p.as_table_like())
                .and_then(|t| t.iter().next().map(|(k, _)| k.to_string()))
                .unwrap_or_else(|| "custom".to_string());
        }

        let p_tbl = doc
            .get("providers")
            .and_then(|p| p.get(&provider_key))
            .and_then(|t| t.as_table_like());
        let base_url = p_tbl
            .and_then(|t| t.get("base_url")?.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let api_key = p_tbl
            .and_then(|t| t.get("api_key")?.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let kimi_type = p_tbl
            .and_then(|t| t.get("type")?.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| "openai_legacy".to_string());

        let mut profile = ProviderProfile::new(
            SwitchTool::Kimi,
            if base_url.is_empty() {
                format!("Live ({})", provider_key)
            } else {
                format!("Live ({})", base_url)
            },
        );
        profile.base_url = base_url;
        profile.api_key = api_key;
        profile.model = model_name;
        profile.source = "live".to_string();
        profile.extra_provider_key = provider_key;
        profile.kimi_provider_type = kimi_type;
        Some(profile)
    }

    fn apply_profile(
        &self,
        home: &Path,
        backup_root: &Path,
        profile: &ProviderProfile,
    ) -> Result<Vec<PathBuf>, String> {
        let path = Self::config_path(home);
        backup_file_once(&path, backup_root, SwitchTool::Kimi.id())?;
        let mut doc = Self::read_toml_doc(&path)?;

        if profile.is_official {
            if !profile.model.trim().is_empty() {
                doc["default_model"] = toml_edit::value(profile.model.trim());
            }
            if !profile.api_key.trim().is_empty() {
                if !doc.as_table().contains_key("providers") || !doc["providers"].is_table() {
                    let mut tbl = Table::new();
                    tbl.set_implicit(true);
                    doc["providers"] = Item::Table(tbl);
                }
                if let Some(providers_tbl) = doc["providers"].as_table_mut() {
                    let item = providers_tbl
                        .entry("kimi-coding")
                        .or_insert_with(|| Item::Table(Table::new()));
                    if !item.is_table() {
                        *item = Item::Table(Table::new());
                    }
                    if let Some(t) = item.as_table_mut() {
                        t["type"] = toml_edit::value("kimi");
                        t["base_url"] = toml_edit::value("https://api.kimi.com/coding/v1");
                        t["api_key"] = toml_edit::value(profile.api_key.trim());
                    }
                }
            }
        } else {
            let pk = sanitize_toml_key(if profile.extra_provider_key.trim().is_empty() {
                &profile.name
            } else {
                &profile.extra_provider_key
            });
            let ptype = if profile.kimi_provider_type.trim().is_empty() {
                "openai_legacy"
            } else {
                profile.kimi_provider_type.trim()
            };

            if !doc.as_table().contains_key("providers") || !doc["providers"].is_table() {
                let mut tbl = Table::new();
                tbl.set_implicit(true);
                doc["providers"] = Item::Table(tbl);
            }
            if let Some(providers_tbl) = doc["providers"].as_table_mut() {
                let item = providers_tbl
                    .entry(&pk)
                    .or_insert_with(|| Item::Table(Table::new()));
                if !item.is_table() {
                    *item = Item::Table(Table::new());
                }
                if let Some(t) = item.as_table_mut() {
                    t["type"] = toml_edit::value(ptype);
                    if !profile.base_url.trim().is_empty() {
                        t["base_url"] = toml_edit::value(profile.base_url.trim());
                    }
                    if !profile.api_key.trim().is_empty() {
                        t["api_key"] = toml_edit::value(profile.api_key.trim());
                    }
                }
            }

            let model_name = profile.model.trim();
            if !model_name.is_empty() {
                let alias = sanitize_toml_key(&format!("{}_{}", pk, model_name));
                if !doc.as_table().contains_key("models") || !doc["models"].is_table() {
                    let mut tbl = Table::new();
                    tbl.set_implicit(true);
                    doc["models"] = Item::Table(tbl);
                }
                if let Some(models_tbl) = doc["models"].as_table_mut() {
                    let item = models_tbl
                        .entry(&alias)
                        .or_insert_with(|| Item::Table(Table::new()));
                    if !item.is_table() {
                        *item = Item::Table(Table::new());
                    }
                    if let Some(mt) = item.as_table_mut() {
                        mt["provider"] = toml_edit::value(pk.as_str());
                        mt["model"] = toml_edit::value(model_name);
                    }
                }
                doc["default_model"] = toml_edit::value(alias);
            }
        }

        atomic_write_file(&path, &doc.to_string(), true)?;
        Ok(vec![path])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_kimi_preserves_toml_comments_and_writes_provider() {
        let home = std::env::temp_dir().join(format!(
            "ai_token_hud_kimi_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join(".kimi-code")).unwrap();
        let backup = home.join("_backup");
        let cfg = home.join(".kimi-code").join("config.toml");

        fs::write(&cfg, "# Kimi user comment\n[loop_control]\nmax_steps_per_turn = 100\n").unwrap();

        let sw = KimiSwitcher;
        assert!(sw.is_installed(&home));

        let mut p = ProviderProfile::new(SwitchTool::Kimi, "DeepSeek");
        p.extra_provider_key = "deepseek".to_string();
        p.kimi_provider_type = "openai_legacy".to_string();
        p.base_url = "https://api.deepseek.com/v1".to_string();
        p.api_key = "sk-kimi-ds".to_string();
        p.model = "deepseek-chat".to_string();
        sw.apply_profile(&home, &backup, &p).unwrap();

        let out = fs::read_to_string(&cfg).unwrap();
        assert!(out.contains("# Kimi user comment"));
        assert!(out.contains("max_steps_per_turn = 100"));
        assert!(out.contains("[providers.deepseek]"));
        assert!(out.contains(r#"base_url = "https://api.deepseek.com/v1""#));
        assert!(out.contains(r#"default_model = "deepseek_deepseek-chat""#));

        let _ = fs::remove_dir_all(&home);
    }
}
