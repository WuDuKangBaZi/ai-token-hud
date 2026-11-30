use std::collections::HashSet;
use serde_json::Value;

use super::SwitchTool;
use crate::http_client;

/// 官方直连模式的默认 API 根地址（用于获取官方可用模型列表）
pub fn default_official_base_url(tool: SwitchTool) -> Option<&'static str> {
    match tool {
        SwitchTool::Claude => Some("https://api.anthropic.com"),
        SwitchTool::Codex => Some("https://api.openai.com"),
        SwitchTool::Gemini => Some("https://generativelanguage.googleapis.com"),
        SwitchTool::Qwen => Some("https://dashscope.aliyuncs.com/compatible-mode/v1"),
        SwitchTool::Kimi => Some("https://api.moonshot.cn/v1"),
        SwitchTool::IFlow => Some("https://apis.iflow.cn/v1"),
        SwitchTool::OpenCode | SwitchTool::CodeBuddy | SwitchTool::OpenClaw => None,
    }
}

/// 根据工具类型与 Base URL 生成候选模型列表端点：`(url, is_gemini_native)`
pub fn build_model_endpoints(tool: SwitchTool, base_url: &str) -> Vec<(String, bool)> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut out: Vec<(String, bool)> = Vec::new();
    let mut push_unique = |url: String, is_gemini_native: bool| {
        if !out.iter().any(|(u, _)| u == &url) {
            out.push((url, is_gemini_native));
        }
    };

    match tool {
        SwitchTool::Gemini => {
            if trimmed.ends_with("/v1beta") || trimmed.ends_with("/v1") {
                push_unique(format!("{}/models", trimmed), true);
            } else {
                push_unique(format!("{}/v1beta/models", trimmed), true);
            }
            if trimmed.ends_with("/v1") {
                push_unique(format!("{}/models", trimmed), false);
            } else {
                push_unique(format!("{}/v1/models", trimmed), false);
            }
        }
        SwitchTool::Claude
        | SwitchTool::Codex
        | SwitchTool::OpenCode
        | SwitchTool::Qwen
        | SwitchTool::Kimi
        | SwitchTool::IFlow
        | SwitchTool::CodeBuddy
        | SwitchTool::OpenClaw => {
            if trimmed.ends_with("/v1") || trimmed.ends_with("/v4") {
                push_unique(format!("{}/models", trimmed), false);
            } else {
                push_unique(format!("{}/v1/models", trimmed), false);
                push_unique(format!("{}/models", trimmed), false);
            }
        }
    }

    out
}

/// 解析常见的模型列表 JSON 响应（兼容 OpenAI `/v1/models`、Anthropic `/v1/models`、Gemini `/v1beta/models` 及数组格式）
pub fn parse_models_response(bytes: &[u8]) -> Result<Vec<String>, String> {
    let val: Value = serde_json::from_slice(bytes)
        .map_err(|e| format!("模型列表 JSON 解析失败: {}", e))?;

    let mut raw_ids: Vec<String> = Vec::new();
    let mut push_item = |item: &Value, strip_models_prefix: bool| {
        let candidate = match item {
            Value::String(s) => Some(s.as_str()),
            Value::Object(map) => map
                .get("id")
                .and_then(|v| v.as_str())
                .or_else(|| map.get("name").and_then(|v| v.as_str()))
                .or_else(|| map.get("model").and_then(|v| v.as_str())),
            _ => None,
        };
        if let Some(raw) = candidate {
            let mut s = raw.trim();
            if strip_models_prefix {
                s = s.strip_prefix("models/").unwrap_or(s);
            }
            if !s.is_empty() {
                raw_ids.push(s.to_string());
            }
        }
    };

    if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
        for item in arr {
            push_item(item, false);
        }
    } else if let Some(arr) = val.get("models").and_then(|v| v.as_array()) {
        for item in arr {
            push_item(item, true);
        }
    } else if let Some(arr) = val.as_array() {
        for item in arr {
            push_item(item, false);
        }
    }

    let mut seen = HashSet::new();
    let mut deduped = Vec::new();
    for id in raw_ids {
        let key = id.to_ascii_lowercase();
        if seen.insert(key) {
            deduped.push(id);
        }
    }

    deduped.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));

    if deduped.is_empty() {
        return Err("服务端返回的模型列表为空或格式不支持".to_string());
    }
    Ok(deduped)
}

/// 从渠道地址实时拉取模型列表
pub fn fetch_provider_models(
    tool: SwitchTool,
    base_url: &str,
    api_key: &str,
) -> Result<Vec<String>, String> {
    http_client::parse_http_url(base_url)?;
    let endpoints = build_model_endpoints(tool, base_url);
    if endpoints.is_empty() {
        return Err("Base URL 为空".to_string());
    }

    let trimmed_key = api_key.trim();
    let bearer = if trimmed_key.is_empty() {
        None
    } else {
        Some(format!("Bearer {}", trimmed_key))
    };

    let mut last_err = String::new();
    for (url, is_gemini_native) in endpoints {
        let mut headers: Vec<(&str, &str)> = vec![("Accept", "application/json")];
        if !trimmed_key.is_empty() {
            match tool {
                SwitchTool::Claude => {
                    headers.push(("x-api-key", trimmed_key));
                    if let Some(b) = bearer.as_deref() {
                        headers.push(("Authorization", b));
                    }
                    headers.push(("anthropic-version", "2023-06-01"));
                }
                SwitchTool::Gemini if is_gemini_native => {
                    headers.push(("x-goog-api-key", trimmed_key));
                    if let Some(b) = bearer.as_deref() {
                        headers.push(("Authorization", b));
                    }
                }
                _ => {
                    if let Some(b) = bearer.as_deref() {
                        headers.push(("Authorization", b));
                    }
                }
            }
        } else if tool == SwitchTool::Claude {
            headers.push(("anthropic-version", "2023-06-01"));
        }

        match http_client::get_bytes_with_headers(&url, &headers, 8) {
            Ok(bytes) => match parse_models_response(&bytes) {
                Ok(models) => return Ok(models),
                Err(e) => last_err = e,
            },
            Err(e) => last_err = e,
        }
    }

    Err(if last_err.is_empty() {
        "未能获取渠道模型列表".to_string()
    } else {
        last_err
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_model_endpoints_variants() {
        assert_eq!(
            build_model_endpoints(SwitchTool::Codex, "https://api.example.com/"),
            vec![
                ("https://api.example.com/v1/models".to_string(), false),
                ("https://api.example.com/models".to_string(), false),
            ]
        );
        assert_eq!(
            build_model_endpoints(SwitchTool::Claude, "https://relay.test/v1/"),
            vec![("https://relay.test/v1/models".to_string(), false)]
        );
        assert_eq!(
            build_model_endpoints(SwitchTool::Gemini, "https://generativelanguage.googleapis.com"),
            vec![
                ("https://generativelanguage.googleapis.com/v1beta/models".to_string(), true),
                ("https://generativelanguage.googleapis.com/v1/models".to_string(), false),
            ]
        );
        assert_eq!(
            build_model_endpoints(SwitchTool::Gemini, "https://proxy.test/v1"),
            vec![("https://proxy.test/v1/models".to_string(), true)]
        );
    }

    #[test]
    fn test_parse_models_response_formats() {
        let openai = br#"{
          "object": "list",
          "data": [
            { "id": "gpt-5.4" },
            { "id": "claude-sonnet-4-6" },
            { "id": "GPT-5.4" }
          ]
        }"#;
        assert_eq!(
            parse_models_response(openai).unwrap(),
            vec!["claude-sonnet-4-6".to_string(), "gpt-5.4".to_string()]
        );

        let gemini = br#"{
          "models": [
            { "name": "models/gemini-2.5-pro", "displayName": "Gemini 2.5 Pro" },
            { "name": "models/gemini-2.5-flash" }
          ]
        }"#;
        assert_eq!(
            parse_models_response(gemini).unwrap(),
            vec!["gemini-2.5-flash".to_string(), "gemini-2.5-pro".to_string()]
        );

        let bare = br#"["deepseek-v4", { "id": "qwen3.6-plus" }]"#;
        assert_eq!(
            parse_models_response(bare).unwrap(),
            vec!["deepseek-v4".to_string(), "qwen3.6-plus".to_string()]
        );

        assert!(parse_models_response(br#"{"data": []}"#).is_err());
    }
}
