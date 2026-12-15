use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use toml_edit::DocumentMut;

use super::{sanitize_toml_key, ProviderProfile, ProviderStore, SwitchTool};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
}

pub fn cc_switch_db_path(home: &Path) -> PathBuf {
    home.join(".cc-switch").join("cc-switch.db")
}

pub fn codex_plus_plus_settings_path(home: &Path) -> PathBuf {
    home.join(".codex-session-delete").join("settings.json")
}

/// 从原版 CC Switch (`~/.cc-switch/cc-switch.db`) 只读导入渠道配置
pub fn import_from_cc_switch(db_path: &Path) -> Result<Vec<ProviderProfile>, String> {
    if !db_path.exists() {
        return Err(format!("未找到 CC Switch 数据库: {}", db_path.display()));
    }

    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("打开 CC Switch 数据库失败: {}", e))?;

    let mut stmt = conn
        .prepare(
            "SELECT id, app_type, name, settings_config, category, notes \
             FROM providers ORDER BY COALESCE(sort_index, 999999) ASC, COALESCE(created_at, 0) ASC",
        )
        .map_err(|e| format!("查询 CC Switch providers 表失败: {}", e))?;

    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        })
        .map_err(|e| format!("读取 CC Switch 行数据失败: {}", e))?;

    let mut profiles = Vec::new();
    for row_res in rows {
        let Ok((id, app_type, name, settings_config, category, notes)) = row_res else {
            continue;
        };
        let Some(tool) = SwitchTool::from_id(&app_type) else {
            continue;
        };

        let cfg: Value = serde_json::from_str(&settings_config).unwrap_or(Value::Null);
        let is_cat_official = category
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("official"));

        let mut profile = ProviderProfile::new(tool, name.trim());
        profile.source = "cc-switch".to_string();
        profile.source_id = Some(format!("cc-switch:{}:{}", app_type, id));
        profile.notes = notes.unwrap_or_default();

        match tool {
            SwitchTool::Claude => {
                let env = cfg.get("env").and_then(|v| v.as_object());
                let get_s = |k: &str| -> String {
                    env.and_then(|m| m.get(k))
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default()
                };
                profile.base_url = get_s("ANTHROPIC_BASE_URL");
                let token = get_s("ANTHROPIC_AUTH_TOKEN");
                profile.api_key = if token.is_empty() {
                    get_s("ANTHROPIC_API_KEY")
                } else {
                    token
                };
                profile.model = get_s("ANTHROPIC_MODEL");
                profile.claude_opus_model = get_s("ANTHROPIC_DEFAULT_OPUS_MODEL");
                profile.claude_sonnet_model = get_s("ANTHROPIC_DEFAULT_SONNET_MODEL");
                profile.claude_haiku_model = get_s("ANTHROPIC_DEFAULT_HAIKU_MODEL");
                profile.is_official =
                    is_cat_official || (profile.base_url.is_empty() && profile.api_key.is_empty());
            }
            SwitchTool::Codex => {
                let auth_key = cfg
                    .get("auth")
                    .and_then(|a| a.get("OPENAI_API_KEY"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                let toml_str = cfg.get("config").and_then(|v| v.as_str()).unwrap_or("");
                let mut extracted = extract_codex_toml_fields(toml_str);

                if extracted.base_url.is_empty() {
                    if let Some(u) = cfg
                        .get("baseUrl")
                        .or_else(|| cfg.get("base_url"))
                        .and_then(|v| v.as_str())
                    {
                        extracted.base_url = u.trim().to_string();
                    }
                }
                if extracted.model.is_empty() {
                    if let Some(m) = cfg
                        .get("modelCatalog")
                        .and_then(|c| c.get("models"))
                        .and_then(|arr| arr.as_array())
                        .and_then(|arr| arr.first())
                        .and_then(|item| item.get("model"))
                        .and_then(|v| v.as_str())
                    {
                        extracted.model = m.trim().to_string();
                    }
                }

                profile.base_url = extracted.base_url;
                profile.model = extracted.model;
                profile.codex_provider_key = extracted.provider_key;
                profile.codex_wire_api = extracted.wire_api;

                if !auth_key.is_empty() {
                    profile.api_key = auth_key;
                } else if !extracted.bearer_token.is_empty() {
                    profile.api_key = extracted.bearer_token;
                }
                profile.codex_use_bearer_token = true;

                profile.is_official = is_cat_official && profile.base_url.is_empty();
            }
            SwitchTool::Gemini => {
                let env = cfg.get("env").and_then(|v| v.as_object());
                let get_s = |k: &str| -> String {
                    env.and_then(|m| m.get(k))
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default()
                };
                profile.base_url = get_s("GOOGLE_GEMINI_BASE_URL");
                profile.api_key = get_s("GEMINI_API_KEY");
                profile.model = get_s("GEMINI_MODEL");
                profile.is_official =
                    is_cat_official && profile.base_url.is_empty() && profile.api_key.is_empty();
            }
            SwitchTool::OpenCode => {
                let opt = cfg.get("options").and_then(|v| v.as_object());
                if let Some(n) = cfg
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                {
                    profile.name = n.to_string();
                }
                profile.opencode_provider_key = sanitize_toml_key(&id);
                profile.opencode_npm = cfg
                    .get("npm")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "@ai-sdk/openai-compatible".to_string());
                profile.base_url = opt
                    .and_then(|m| m.get("baseURL"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                profile.api_key = opt
                    .and_then(|m| m.get("apiKey"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();

                let mut models: Vec<String> = cfg
                    .get("models")
                    .and_then(|v| v.as_object())
                    .map(|m| m.keys().cloned().collect())
                    .unwrap_or_default();
                if !models.is_empty() {
                    profile.model = models.remove(0);
                    profile.extra_models = models;
                }
            }
            SwitchTool::OpenClaw => {
                profile.extra_provider_key = sanitize_toml_key(&id);
                profile.base_url = cfg
                    .get("baseUrl")
                    .or_else(|| cfg.get("options").and_then(|o| o.get("baseURL")))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                profile.api_key = cfg
                    .get("apiKey")
                    .or_else(|| cfg.get("options").and_then(|o| o.get("apiKey")))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                profile.openclaw_api_type = cfg
                    .get("api")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "openai-completions".to_string());
                profile.model = cfg
                    .get("models")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| arr.first())
                    .and_then(|m| m.get("id"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
            }
            SwitchTool::Qwen | SwitchTool::Kimi | SwitchTool::IFlow | SwitchTool::CodeBuddy => {
                let env = cfg.get("env").and_then(|v| v.as_object());
                let get_str = |k: &str| -> String {
                    cfg.get(k)
                        .or_else(|| env.and_then(|m| m.get(k)))
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default()
                };
                profile.base_url = ["baseUrl", "base_url", "OPENAI_BASE_URL", "CODEBUDDY_BASE_URL"]
                    .iter()
                    .map(|k| get_str(k))
                    .find(|s| !s.is_empty())
                    .unwrap_or_default();
                profile.api_key = ["apiKey", "api_key", "OPENAI_API_KEY", "CODEBUDDY_API_KEY"]
                    .iter()
                    .map(|k| get_str(k))
                    .find(|s| !s.is_empty())
                    .unwrap_or_default();
                profile.model = ["model", "modelName", "OPENAI_MODEL", "CODEBUDDY_MODEL"]
                    .iter()
                    .map(|k| get_str(k))
                    .find(|s| !s.is_empty())
                    .unwrap_or_default();
                profile.is_official =
                    is_cat_official && profile.base_url.is_empty() && profile.api_key.is_empty();
            }
        }

        profiles.push(profile);
    }

    Ok(profiles)
}

/// 从 Codex Plus Plus (`~/.codex-session-delete/settings.json`) 导入渠道配置
pub fn import_from_codex_plus_plus(settings_path: &Path) -> Result<Vec<ProviderProfile>, String> {
    if !settings_path.exists() {
        return Err(format!(
            "未找到 Codex Plus Plus 配置文件: {}",
            settings_path.display()
        ));
    }
    let raw = fs::read_to_string(settings_path)
        .map_err(|e| format!("读取 Codex Plus Plus 配置失败: {}", e))?;
    let root: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("解析 Codex Plus Plus settings.json 失败: {}", e))?;

    let mut profiles = Vec::new();
    let mut seen_keys: HashSet<(String, String)> = HashSet::new();

    if let Some(tools_obj) = root.get("tools").and_then(|v| v.as_object()) {
        for (tool_key, tool_val) in tools_obj {
            let Some(tool) = SwitchTool::from_id(tool_key) else {
                continue;
            };
            if let Some(arr) = tool_val.get("relayProfiles").and_then(|v| v.as_array()) {
                for item in arr {
                    if let Some(p) = parse_codex_plus_profile(tool, item, &mut seen_keys) {
                        profiles.push(p);
                    }
                }
            }
        }
    }

    // 兼容旧版或顶层 relayProfiles（对应 Codex）
    if let Some(arr) = root.get("relayProfiles").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(p) = parse_codex_plus_profile(SwitchTool::Codex, item, &mut seen_keys) {
                profiles.push(p);
            }
        }
    }

    Ok(profiles)
}

fn parse_codex_plus_profile(
    tool: SwitchTool,
    item: &Value,
    seen_keys: &mut HashSet<(String, String)>,
) -> Option<ProviderProfile> {
    let obj = item.as_object()?;
    let id = obj
        .get("id")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())?;
    let dedup_key = (tool.id().to_string(), id.to_string());
    if !seen_keys.insert(dedup_key) {
        return None;
    }

    let name = obj
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| id.to_string());

    let upstream_url = obj
        .get("upstreamBaseUrl")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let active_key_id = obj
        .get("activeApiKeyId")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let mut api_key = String::new();
    if let Some(keys) = obj.get("apiKeys").and_then(|v| v.as_array()) {
        if !active_key_id.is_empty() {
            if let Some(matched) = keys.iter().find(|k| {
                k.get("id")
                    .and_then(|v| v.as_str())
                    .is_some_and(|kid| kid == active_key_id)
            }) {
                api_key = matched
                    .get("apiKey")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
            }
        }
        if api_key.is_empty() {
            for k in keys {
                if let Some(val) = k
                    .get("apiKey")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                {
                    api_key = val.to_string();
                    break;
                }
            }
        }
    }

    let config_contents = obj
        .get("configContents")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let auth_contents = obj
        .get("authContents")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let extracted = extract_codex_toml_fields(config_contents);

    if api_key.is_empty() && !auth_contents.trim().is_empty() {
        if let Ok(auth_val) = serde_json::from_str::<Value>(auth_contents) {
            for k in ["OPENAI_API_KEY", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY", "GEMINI_API_KEY"] {
                if let Some(v) = auth_val
                    .get(k)
                    .and_then(|s| s.as_str())
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                {
                    api_key = v.to_string();
                    break;
                }
            }
        }
    }
    if api_key.is_empty() && !extracted.bearer_token.is_empty() {
        api_key = extracted.bearer_token.clone();
    }

    let base_url = if !upstream_url.is_empty() {
        upstream_url
    } else {
        extracted.base_url.clone()
    };

    let test_model = obj
        .get("testModel")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let first_list_model = obj
        .get("modelList")
        .and_then(|v| v.as_str())
        .and_then(|list| {
            list.lines()
                .map(|l| l.trim())
                .find(|l| !l.is_empty())
                .map(|s| s.to_string())
        })
        .unwrap_or_default();
    let model = if !extracted.model.is_empty() {
        extracted.model.clone()
    } else if !test_model.is_empty() {
        test_model
    } else {
        first_list_model
    };

    let protocol = obj
        .get("protocol")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| extracted.wire_api.clone());

    let relay_mode = obj
        .get("relayMode")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let official_mix = obj
        .get("officialMixApiKey")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let mut profile = ProviderProfile::new(tool, name);
    profile.base_url = base_url;
    profile.api_key = api_key;
    profile.model = model;
    profile.source = "codex-plus-plus".to_string();
    profile.source_id = Some(format!("codex-plus-plus:{}:{}", tool.id(), id));
    profile.codex_provider_key = extracted.provider_key;
    profile.codex_wire_api = protocol;
    profile.codex_use_bearer_token = true;
    profile.is_official =
        relay_mode.eq_ignore_ascii_case("official") && !official_mix && profile.base_url.is_empty();
    Some(profile)
}

#[derive(Default)]
struct ExtractedCodexToml {
    model: String,
    provider_key: String,
    base_url: String,
    wire_api: String,
    bearer_token: String,
}

fn extract_codex_toml_fields(toml_str: &str) -> ExtractedCodexToml {
    let mut out = ExtractedCodexToml {
        provider_key: "custom".to_string(),
        wire_api: "responses".to_string(),
        ..Default::default()
    };
    if toml_str.trim().is_empty() {
        return out;
    }
    let Ok(doc) = toml_str.parse::<DocumentMut>() else {
        return out;
    };

    if let Some(m) = doc.get("model").and_then(|v| v.as_str()) {
        out.model = m.trim().to_string();
    }
    if let Some(pk) = doc.get("model_provider").and_then(|v| v.as_str()) {
        let p = pk.trim();
        if !p.is_empty() {
            out.provider_key = p.to_string();
        }
    }
    if let Some(u) = doc.get("openai_base_url").and_then(|v| v.as_str()) {
        out.base_url = u.trim().to_string();
    }

    if let Some(tbl) = doc
        .get("model_providers")
        .and_then(|m| m.get(&out.provider_key))
        .and_then(|t| t.as_table_like())
    {
        if let Some(bu) = tbl.get("base_url").and_then(|v| v.as_str()) {
            let b = bu.trim();
            if !b.is_empty() {
                out.base_url = b.to_string();
            }
        }
        if let Some(wa) = tbl.get("wire_api").and_then(|v| v.as_str()) {
            let w = wa.trim();
            if !w.is_empty() {
                out.wire_api = w.to_string();
            }
        }
        if let Some(bt) = tbl.get("experimental_bearer_token").and_then(|v| v.as_str()) {
            out.bearer_token = bt.trim().to_string();
        }
        if out.bearer_token.is_empty()
            && let Some(headers) = tbl.get("http_headers").and_then(|v| v.as_table_like())
            && let Some(raw) = headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .and_then(|(_, v)| v.as_str())
        {
            let trimmed = raw.trim();
            let token = if trimmed
                .as_bytes()
                .get(..7)
                .is_some_and(|p| p.eq_ignore_ascii_case(b"bearer "))
            {
                trimmed[7..].trim()
            } else {
                trimmed
            };
            if !token.is_empty() {
                out.bearer_token = token.to_string();
            }
        }
    }

    out
}

/// 幂等合并导入的渠道列表（按 `source_id` 或 `(tool, name, base_url)` 去重更新）
pub fn merge_imported_profiles(
    store: &mut ProviderStore,
    imported: Vec<ProviderProfile>,
) -> ImportReport {
    let mut report = ImportReport::default();

    for mut item in imported {
        if item.name.trim().is_empty() {
            report.skipped += 1;
            continue;
        }

        let existing_idx = if let Some(ref sid) = item.source_id {
            store
                .profiles
                .iter()
                .position(|p| p.source_id.as_deref() == Some(sid.as_str()))
        } else {
            None
        }
        .or_else(|| {
            store.profiles.iter().position(|p| {
                p.tool == item.tool
                    && p.name.eq_ignore_ascii_case(item.name.trim())
                    && p.base_url.eq_ignore_ascii_case(item.base_url.trim())
            })
        });

        if let Some(idx) = existing_idx {
            let preserved_id = store.profiles[idx].id.clone();
            item.id = preserved_id;
            store.profiles[idx] = item;
            report.updated += 1;
        } else {
            store.profiles.push(item);
            report.added += 1;
        }
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_import_cc_switch_db_and_idempotent_merge() {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_import_ccs_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("cc-switch.db");

        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE providers (
                    id TEXT NOT NULL,
                    app_type TEXT NOT NULL,
                    name TEXT NOT NULL,
                    settings_config TEXT NOT NULL,
                    website_url TEXT,
                    category TEXT,
                    created_at INTEGER,
                    sort_index INTEGER,
                    notes TEXT,
                    is_current BOOLEAN NOT NULL DEFAULT 0,
                    PRIMARY KEY (id, app_type)
                );",
            )
            .unwrap();

            conn.execute(
                "INSERT INTO providers (id, app_type, name, settings_config, category) VALUES (?1, ?2, ?3, ?4, ?5)",
                (
                    "c1",
                    "claude",
                    "Relay Claude",
                    r#"{"env":{"ANTHROPIC_BASE_URL":"https://relay.claude.test","ANTHROPIC_AUTH_TOKEN":"sk-ant-1","ANTHROPIC_MODEL":"claude-sonnet-4-6"}}"#,
                    Option::<String>::None,
                ),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO providers (id, app_type, name, settings_config, category) VALUES (?1, ?2, ?3, ?4, ?5)",
                (
                    "x1",
                    "codex",
                    "Relay Codex",
                    r#"{"auth":{"OPENAI_API_KEY":"sk-oai-1"},"config":"model = \"gpt-6.2-astra\"\nmodel_provider = \"custom\"\n[model_providers.custom]\nbase_url = \"https://codex.test\"\nwire_api = \"responses\""}"#,
                    Option::<String>::None,
                ),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO providers (id, app_type, name, settings_config, category) VALUES (?1, ?2, ?3, ?4, ?5)",
                (
                    "g1",
                    "gemini",
                    "Google Official",
                    r#"{"env":{},"config":{}}"#,
                    Some("official"),
                ),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO providers (id, app_type, name, settings_config, category) VALUES (?1, ?2, ?3, ?4, ?5)",
                (
                    "tflow",
                    "opencode",
                    "tflow",
                    r#"{"name":"tflow","npm":"@ai-sdk/openai-compatible","options":{"baseURL":"https://tflow.test/v1"},"models":{"deepseek-v4":{"name":"deepseek-v4"}}}"#,
                    Option::<String>::None,
                ),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO providers (id, app_type, name, settings_config, category) VALUES (?1, ?2, ?3, ?4, ?5)",
                (
                    "gb1",
                    "grokbuild",
                    "Grok Official",
                    r#"{}"#,
                    Some("official"),
                ),
            )
            .unwrap();
        }

        let imported = import_from_cc_switch(&db_path).unwrap();
        assert_eq!(imported.len(), 4);
        assert_eq!(imported[0].tool, SwitchTool::Claude);
        assert_eq!(imported[0].base_url, "https://relay.claude.test");
        assert_eq!(imported[1].tool, SwitchTool::Codex);
        assert_eq!(imported[1].api_key, "sk-oai-1");
        assert_eq!(imported[1].base_url, "https://codex.test");
        assert!(imported[1].codex_use_bearer_token);
        assert!(imported[2].is_official);
        assert_eq!(imported[3].tool, SwitchTool::OpenCode);
        assert_eq!(imported[3].model, "deepseek-v4");

        let mut store = ProviderStore::default();
        let r1 = merge_imported_profiles(&mut store, imported.clone());
        assert_eq!(r1, ImportReport { added: 4, updated: 0, skipped: 0 });
        let r2 = merge_imported_profiles(&mut store, imported);
        assert_eq!(r2, ImportReport { added: 0, updated: 4, skipped: 0 });
        assert_eq!(store.profiles.len(), 4);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_import_codex_plus_plus_settings() {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_import_cpp_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let json_path = dir.join("settings.json");

        fs::write(
            &json_path,
            r#"{
  "tools": {
    "codex": {
      "relayProfiles": [
        {
          "id": "default",
          "name": "默认中转",
          "upstreamBaseUrl": "https://api.quya.org",
          "apiKeys": [
            { "id": "k1", "name": "备", "apiKey": "sk-unused" },
            { "id": "default", "name": "默认", "apiKey": "sk-quya-active" }
          ],
          "activeApiKeyId": "default",
          "protocol": "responses",
          "relayMode": "official",
          "officialMixApiKey": true,
          "configContents": "model_provider = \"custom\"\nmodel = \"gpt-6-astra\"\n[model_providers.custom]\nbase_url = \"https://api.quya.org\""
        },
        {
          "id": "off1",
          "name": "纯官方",
          "upstreamBaseUrl": "",
          "apiKeys": [],
          "relayMode": "official",
          "officialMixApiKey": false,
          "modelList": "gpt-5.5\ngpt-5.4"
        }
      ]
    }
  }
}"#,
        )
        .unwrap();

        let imported = import_from_codex_plus_plus(&json_path).unwrap();
        assert_eq!(imported.len(), 2);

        let relay = &imported[0];
        assert_eq!(relay.name, "默认中转");
        assert_eq!(relay.api_key, "sk-quya-active");
        assert_eq!(relay.base_url, "https://api.quya.org");
        assert_eq!(relay.model, "gpt-6-astra");
        assert!(relay.codex_use_bearer_token);
        assert!(!relay.is_official);

        let official = &imported[1];
        assert!(official.is_official);
        assert_eq!(official.model, "gpt-5.5");

        let _ = fs::remove_dir_all(&dir);
    }
}
