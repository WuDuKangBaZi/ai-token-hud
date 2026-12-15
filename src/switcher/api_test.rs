use std::time::Instant;
use serde_json::{json, Value};

use super::hub::normalize_qwen_wire_api;
use super::{ApiProtocol, ProviderProfile, SwitchTool};
use crate::http_client;

pub const DEFAULT_API_TEST_PROMPT: &str = "你好";
const MAX_PREVIEW_CHARS: usize = 140;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiTestProtocol {
    OpenAiChat,
    OpenAiResponses,
    Anthropic,
    Gemini,
}

impl ApiTestProtocol {
    pub fn label(self) -> &'static str {
        match self {
            ApiTestProtocol::OpenAiChat => "OpenAI Chat",
            ApiTestProtocol::OpenAiResponses => "OpenAI Responses",
            ApiTestProtocol::Anthropic => "Anthropic",
            ApiTestProtocol::Gemini => "Gemini",
        }
    }

    pub fn from_api_protocol(p: ApiProtocol) -> Self {
        match p {
            ApiProtocol::OpenAi => ApiTestProtocol::OpenAiChat,
            ApiProtocol::OpenAiResponses => ApiTestProtocol::OpenAiResponses,
            ApiProtocol::Anthropic => ApiTestProtocol::Anthropic,
            ApiProtocol::Gemini => ApiTestProtocol::Gemini,
        }
    }

    pub fn from_profile(profile: &ProviderProfile) -> Self {
        match profile.tool {
            SwitchTool::Claude => ApiTestProtocol::Anthropic,
            SwitchTool::Gemini => ApiTestProtocol::Gemini,
            SwitchTool::Codex => {
                if profile.codex_wire_api.trim().eq_ignore_ascii_case("chat") {
                    ApiTestProtocol::OpenAiChat
                } else {
                    ApiTestProtocol::OpenAiResponses
                }
            }
            SwitchTool::OpenCode => match profile.opencode_npm.trim() {
                "@ai-sdk/openai" => ApiTestProtocol::OpenAiResponses,
                "@ai-sdk/anthropic" => ApiTestProtocol::Anthropic,
                "@ai-sdk/google" => ApiTestProtocol::Gemini,
                _ => ApiTestProtocol::OpenAiChat,
            },
            SwitchTool::Qwen => {
                if normalize_qwen_wire_api(&profile.qwen_wire_api) == "responses" {
                    ApiTestProtocol::OpenAiResponses
                } else {
                    ApiTestProtocol::OpenAiChat
                }
            }
            SwitchTool::Kimi => match profile.kimi_provider_type.trim() {
                "openai_responses" => ApiTestProtocol::OpenAiResponses,
                "anthropic" => ApiTestProtocol::Anthropic,
                _ => ApiTestProtocol::OpenAiChat,
            },
            SwitchTool::OpenClaw => match profile.openclaw_api_type.trim() {
                "openai-responses" => ApiTestProtocol::OpenAiResponses,
                "anthropic-messages" => ApiTestProtocol::Anthropic,
                "google-generative-ai" => ApiTestProtocol::Gemini,
                _ => ApiTestProtocol::OpenAiChat,
            },
            SwitchTool::IFlow | SwitchTool::CodeBuddy => {
                let trimmed = profile.base_url.trim().trim_end_matches('/');
                if trimmed.ends_with("/responses") {
                    ApiTestProtocol::OpenAiResponses
                } else {
                    ApiTestProtocol::OpenAiChat
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct ApiTestRequest {
    pub protocol: ApiTestProtocol,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub prompt: String,
}

#[derive(Debug, Clone)]
pub struct ApiTestOutcome {
    pub ok: bool,
    pub status: Option<u16>,
    pub elapsed_ms: u64,
    pub endpoint_url: String,
    pub protocol: ApiTestProtocol,
    pub reply_preview: String,
    pub error: Option<String>,
}

fn truncate_single_line(raw: &str, max_chars: usize) -> String {
    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut iter = collapsed.char_indices();
    if let Some((idx, _)) = iter.nth(max_chars) {
        format!("{}...", &collapsed[..idx])
    } else {
        collapsed
    }
}

pub fn build_test_url(
    protocol: ApiTestProtocol,
    base_url: &str,
    model: &str,
) -> Result<String, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Base URL 为空".to_string());
    }

    match protocol {
        ApiTestProtocol::OpenAiChat => {
            if trimmed.ends_with("/chat/completions") {
                Ok(trimmed.to_string())
            } else if trimmed.ends_with("/v1")
                || trimmed.ends_with("/v4")
                || trimmed.ends_with("/v1beta/openai")
            {
                Ok(format!("{}/chat/completions", trimmed))
            } else {
                Ok(format!("{}/v1/chat/completions", trimmed))
            }
        }
        ApiTestProtocol::OpenAiResponses => {
            if trimmed.ends_with("/responses") {
                Ok(trimmed.to_string())
            } else if trimmed.ends_with("/v1") || trimmed.ends_with("/v4") {
                Ok(format!("{}/responses", trimmed))
            } else {
                Ok(format!("{}/v1/responses", trimmed))
            }
        }
        ApiTestProtocol::Anthropic => {
            if trimmed.ends_with("/messages") {
                Ok(trimmed.to_string())
            } else if trimmed.ends_with("/v1") {
                Ok(format!("{}/messages", trimmed))
            } else {
                Ok(format!("{}/v1/messages", trimmed))
            }
        }
        ApiTestProtocol::Gemini => {
            let clean_model = model.trim().strip_prefix("models/").unwrap_or(model.trim());
            if clean_model.is_empty() {
                return Err("请先填写测试模型名称".to_string());
            }
            if trimmed.contains(":generateContent") {
                Ok(trimmed.to_string())
            } else if trimmed.ends_with("/v1beta") || trimmed.ends_with("/v1") {
                Ok(format!("{}/models/{}:generateContent", trimmed, clean_model))
            } else {
                Ok(format!(
                    "{}/v1beta/models/{}:generateContent",
                    trimmed, clean_model
                ))
            }
        }
    }
}

pub fn build_test_payload(
    protocol: ApiTestProtocol,
    model: &str,
    prompt: &str,
    stream: bool,
) -> Value {
    let effective_prompt = if prompt.trim().is_empty() {
        DEFAULT_API_TEST_PROMPT
    } else {
        prompt.trim()
    };
    let m = model.trim();

    match protocol {
        ApiTestProtocol::OpenAiChat => json!({
            "model": m,
            "messages": [{"role": "user", "content": effective_prompt}],
            "max_tokens": 64,
            "stream": stream
        }),
        ApiTestProtocol::OpenAiResponses => json!({
            "model": m,
            "input": [{
                "role": "user",
                "content": [{"type": "input_text", "text": effective_prompt}]
            }],
            "stream": stream
        }),
        ApiTestProtocol::Anthropic => json!({
            "model": m,
            "max_tokens": 64,
            "messages": [{"role": "user", "content": effective_prompt}]
        }),
        ApiTestProtocol::Gemini => json!({
            "contents": [{"parts": [{"text": effective_prompt}]}],
            "generationConfig": {"maxOutputTokens": 64}
        }),
    }
}

fn extract_openai_chat_text(val: &Value) -> Option<String> {
    let choice = val.get("choices")?.as_array()?.first()?;
    if let Some(msg) = choice.get("message") {
        if let Some(s) = msg.get("content").and_then(|v| v.as_str()) {
            let t = s.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
        if let Some(arr) = msg.get("content").and_then(|v| v.as_array()) {
            let parts: Vec<&str> = arr
                .iter()
                .filter_map(|item| item.get("text").and_then(|v| v.as_str()))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if !parts.is_empty() {
                return Some(parts.join(""));
            }
        }
        if let Some(rc) = msg.get("reasoning_content").and_then(|v| v.as_str()) {
            let t = rc.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    choice
        .get("text")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn extract_responses_text(val: &Value) -> Option<String> {
    if let Some(s) = val.get("output_text").and_then(|v| v.as_str()) {
        let t = s.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    let output_arr = val
        .get("output")
        .or_else(|| val.get("response").and_then(|r| r.get("output")))
        .and_then(|v| v.as_array())?;
    let mut parts = Vec::new();
    for item in output_arr {
        if let Some(content) = item.get("content").and_then(|v| v.as_array()) {
            for block in content {
                let kind = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if matches!(kind, "" | "output_text" | "text")
                    && let Some(txt) = block.get("text").and_then(|v| v.as_str())
                {
                    let t = txt.trim();
                    if !t.is_empty() {
                        parts.push(t.to_string());
                    }
                }
            }
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(""))
    }
}

fn extract_anthropic_text(val: &Value) -> Option<String> {
    let arr = val.get("content")?.as_array()?;
    let parts: Vec<&str> = arr
        .iter()
        .filter_map(|item| item.get("text").and_then(|v| v.as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(""))
    }
}

fn extract_gemini_text(val: &Value) -> Option<String> {
    let parts_arr = val
        .get("candidates")?
        .as_array()?
        .first()?
        .get("content")?
        .get("parts")?
        .as_array()?;
    let parts: Vec<&str> = parts_arr
        .iter()
        .filter_map(|p| p.get("text").and_then(|v| v.as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(""))
    }
}

fn parse_sse_reply(protocol: ApiTestProtocol, raw: &str) -> Option<String> {
    let mut deltas = String::new();
    let mut completed_text: Option<String> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            continue;
        };
        let payload = data.trim();
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(payload) else {
            continue;
        };

        match protocol {
            ApiTestProtocol::OpenAiChat => {
                if let Some(delta) = val
                    .get("choices")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| arr.first())
                    .and_then(|c| c.get("delta"))
                {
                    if let Some(s) = delta.get("content").and_then(|v| v.as_str()) {
                        deltas.push_str(s);
                    } else if let Some(s) = delta.get("reasoning_content").and_then(|v| v.as_str())
                        && deltas.is_empty()
                    {
                        deltas.push_str(s);
                    }
                } else if completed_text.is_none() {
                    completed_text = extract_openai_chat_text(&val);
                }
            }
            ApiTestProtocol::OpenAiResponses => {
                let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if kind == "response.output_text.delta"
                    && let Some(d) = val.get("delta").and_then(|v| v.as_str())
                {
                    deltas.push_str(d);
                } else if kind == "response.completed" || val.get("output").is_some() {
                    if let Some(txt) = extract_responses_text(&val) {
                        completed_text = Some(txt);
                    }
                }
            }
            ApiTestProtocol::Anthropic => {
                let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if kind == "content_block_delta"
                    && let Some(d) = val
                        .get("delta")
                        .and_then(|v| v.get("text"))
                        .and_then(|v| v.as_str())
                {
                    deltas.push_str(d);
                } else if let Some(txt) = extract_anthropic_text(&val) {
                    completed_text = Some(txt);
                }
            }
            ApiTestProtocol::Gemini => {
                if let Some(txt) = extract_gemini_text(&val) {
                    deltas.push_str(&txt);
                }
            }
        }
    }

    let chosen = if !deltas.trim().is_empty() {
        deltas
    } else {
        completed_text?
    };
    let truncated = truncate_single_line(&chosen, MAX_PREVIEW_CHARS);
    if truncated.is_empty() {
        None
    } else {
        Some(truncated)
    }
}

pub fn parse_test_reply(protocol: ApiTestProtocol, bytes: &[u8]) -> Option<String> {
    if let Ok(val) = serde_json::from_slice::<Value>(bytes) {
        let extracted = match protocol {
            ApiTestProtocol::OpenAiChat => extract_openai_chat_text(&val),
            ApiTestProtocol::OpenAiResponses => extract_responses_text(&val),
            ApiTestProtocol::Anthropic => extract_anthropic_text(&val),
            ApiTestProtocol::Gemini => extract_gemini_text(&val),
        };
        if let Some(text) = extracted {
            let truncated = truncate_single_line(&text, MAX_PREVIEW_CHARS);
            if !truncated.is_empty() {
                return Some(truncated);
            }
        }
    }

    let raw = String::from_utf8_lossy(bytes);
    if raw.contains("data:") {
        return parse_sse_reply(protocol, &raw);
    }
    None
}

pub fn extract_error_message(bytes: &[u8]) -> String {
    if let Ok(val) = serde_json::from_slice::<Value>(bytes) {
        let candidates = [
            val.get("error").and_then(|e| e.get("message")).and_then(|v| v.as_str()),
            val.get("error").and_then(|v| v.as_str()),
            val.get("message").and_then(|v| v.as_str()),
            val.get("msg").and_then(|v| v.as_str()),
            val.get("detail").and_then(|v| v.as_str()),
        ];
        if let Some(msg) = candidates
            .into_iter()
            .flatten()
            .map(str::trim)
            .find(|s| !s.is_empty())
        {
            return truncate_single_line(msg, MAX_PREVIEW_CHARS);
        }
    }

    let raw = String::from_utf8_lossy(bytes);
    let preview = truncate_single_line(&raw, MAX_PREVIEW_CHARS);
    if preview.is_empty() {
        "服务端未返回错误详情".to_string()
    } else {
        preview
    }
}

pub fn run_api_test(req: &ApiTestRequest) -> ApiTestOutcome {
    let base_url = req.base_url.trim();
    let model = req.model.trim();
    if base_url.is_empty() {
        return ApiTestOutcome {
            ok: false,
            status: None,
            elapsed_ms: 0,
            endpoint_url: String::new(),
            protocol: req.protocol,
            reply_preview: String::new(),
            error: Some("Base URL 为空".to_string()),
        };
    }
    if model.is_empty() {
        return ApiTestOutcome {
            ok: false,
            status: None,
            elapsed_ms: 0,
            endpoint_url: String::new(),
            protocol: req.protocol,
            reply_preview: String::new(),
            error: Some("请先填写模型名称再测试".to_string()),
        };
    }

    let endpoint_url = match build_test_url(req.protocol, base_url, model) {
        Ok(u) => u,
        Err(e) => {
            return ApiTestOutcome {
                ok: false,
                status: None,
                elapsed_ms: 0,
                endpoint_url: String::new(),
                protocol: req.protocol,
                reply_preview: String::new(),
                error: Some(e),
            };
        }
    };

    let trimmed_key = req.api_key.trim();
    let bearer = if trimmed_key.is_empty() {
        None
    } else {
        Some(format!("Bearer {}", trimmed_key))
    };

    let mut headers: Vec<(&str, &str)> = vec![
        ("Content-Type", "application/json"),
        ("Accept", "application/json"),
    ];
    match req.protocol {
        ApiTestProtocol::OpenAiChat | ApiTestProtocol::OpenAiResponses => {
            if let Some(b) = bearer.as_deref() {
                headers.push(("Authorization", b));
            }
        }
        ApiTestProtocol::Anthropic => {
            headers.push(("anthropic-version", "2023-06-01"));
            if !trimmed_key.is_empty() {
                headers.push(("x-api-key", trimmed_key));
            }
            if let Some(b) = bearer.as_deref() {
                headers.push(("Authorization", b));
            }
        }
        ApiTestProtocol::Gemini => {
            if !trimmed_key.is_empty() {
                headers.push(("x-goog-api-key", trimmed_key));
            }
            if let Some(b) = bearer.as_deref() {
                headers.push(("Authorization", b));
            }
        }
    }

    let send_once = |stream: bool| -> Result<http_client::HttpRawResponse, String> {
        let payload = build_test_payload(req.protocol, model, &req.prompt, stream);
        let body_bytes = serde_json::to_vec(&payload)
            .map_err(|e| format!("序列化测试请求失败: {}", e))?;
        http_client::post_json_no_redirect(&endpoint_url, &headers, &body_bytes, 25, 256 * 1024)
    };

    let started = Instant::now();
    let mut resp = match send_once(false) {
        Ok(r) => r,
        Err(e) => {
            return ApiTestOutcome {
                ok: false,
                status: None,
                elapsed_ms: started.elapsed().as_millis() as u64,
                endpoint_url,
                protocol: req.protocol,
                reply_preview: String::new(),
                error: Some(e),
            };
        }
    };

    if req.protocol == ApiTestProtocol::OpenAiResponses && resp.status == 400 {
        let err_msg = extract_error_message(&resp.body);
        if err_msg.to_ascii_lowercase().contains("stream")
            && let Ok(retry_resp) = send_once(true)
        {
            resp = retry_resp;
        }
    }

    let elapsed_ms = started.elapsed().as_millis() as u64;
    if (200..=299).contains(&resp.status) {
        let reply = parse_test_reply(req.protocol, &resp.body)
            .unwrap_or_else(|| "(空响应)".to_string());
        ApiTestOutcome {
            ok: true,
            status: Some(resp.status),
            elapsed_ms,
            endpoint_url,
            protocol: req.protocol,
            reply_preview: reply,
            error: None,
        }
    } else {
        let err = extract_error_message(&resp.body);
        ApiTestOutcome {
            ok: false,
            status: Some(resp.status),
            elapsed_ms,
            endpoint_url,
            protocol: req.protocol,
            reply_preview: String::new(),
            error: Some(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_test_url_all_protocols() {
        assert_eq!(
            build_test_url(ApiTestProtocol::OpenAiChat, "https://relay.test/", "gpt-5.4").unwrap(),
            "https://relay.test/v1/chat/completions"
        );
        assert_eq!(
            build_test_url(ApiTestProtocol::OpenAiChat, "https://open.bigmodel.cn/api/paas/v4/", "glm-4.7").unwrap(),
            "https://open.bigmodel.cn/api/paas/v4/chat/completions"
        );
        assert_eq!(
            build_test_url(ApiTestProtocol::OpenAiChat, "https://relay.test/v1/chat/completions", "gpt-5.4").unwrap(),
            "https://relay.test/v1/chat/completions"
        );

        assert_eq!(
            build_test_url(ApiTestProtocol::OpenAiResponses, "https://relay.test", "gpt-5.4").unwrap(),
            "https://relay.test/v1/responses"
        );
        assert_eq!(
            build_test_url(ApiTestProtocol::OpenAiResponses, "https://relay.test/v1/", "gpt-5.4").unwrap(),
            "https://relay.test/v1/responses"
        );
        assert_eq!(
            build_test_url(ApiTestProtocol::OpenAiResponses, "https://relay.test/v1/responses", "gpt-5.4").unwrap(),
            "https://relay.test/v1/responses"
        );

        assert_eq!(
            build_test_url(ApiTestProtocol::Anthropic, "https://api.anthropic.com", "claude-sonnet-4-6").unwrap(),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            build_test_url(ApiTestProtocol::Anthropic, "https://relay.test/v1", "claude-sonnet-4-6").unwrap(),
            "https://relay.test/v1/messages"
        );
        assert_eq!(
            build_test_url(ApiTestProtocol::Anthropic, "https://relay.test/v1/messages", "claude-sonnet-4-6").unwrap(),
            "https://relay.test/v1/messages"
        );

        assert_eq!(
            build_test_url(
                ApiTestProtocol::Gemini,
                "https://generativelanguage.googleapis.com",
                "models/gemini-2.5-pro"
            )
            .unwrap(),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-pro:generateContent"
        );
        assert_eq!(
            build_test_url(ApiTestProtocol::Gemini, "https://proxy.test/v1", "gemini-2.5-flash").unwrap(),
            "https://proxy.test/v1/models/gemini-2.5-flash:generateContent"
        );
    }

    #[test]
    fn test_build_test_payload_defaults_to_hello_zh() {
        let chat = build_test_payload(ApiTestProtocol::OpenAiChat, "gpt-5.4", "   ", false);
        assert_eq!(chat["model"], "gpt-5.4");
        assert_eq!(chat["messages"][0]["content"], "你好");
        assert_eq!(chat["stream"], false);

        let resp = build_test_payload(ApiTestProtocol::OpenAiResponses, "gpt-5.4", "", false);
        assert_eq!(resp["model"], "gpt-5.4");
        assert_eq!(resp["input"][0]["role"], "user");
        assert_eq!(resp["input"][0]["content"][0]["type"], "input_text");
        assert_eq!(resp["input"][0]["content"][0]["text"], "你好");
        assert_eq!(resp["stream"], false);

        let ant = build_test_payload(ApiTestProtocol::Anthropic, "claude-sonnet-4-6", "hi", false);
        assert_eq!(ant["messages"][0]["content"], "hi");
        assert_eq!(ant["max_tokens"], 64);

        let gem = build_test_payload(ApiTestProtocol::Gemini, "gemini-2.5-pro", "", false);
        assert_eq!(gem["contents"][0]["parts"][0]["text"], "你好");
    }

    #[test]
    fn test_parse_test_reply_all_protocols_and_sse() {
        let chat_json = r#"{"choices":[{"message":{"content":"你好！有什么我可以帮你的？"}}]}"#.as_bytes();
        assert_eq!(
            parse_test_reply(ApiTestProtocol::OpenAiChat, chat_json).as_deref(),
            Some("你好！有什么我可以帮你的？")
        );

        let reasoning_json = r#"{"choices":[{"message":{"content":"","reasoning_content":"思考中回复"}}]}"#.as_bytes();
        assert_eq!(
            parse_test_reply(ApiTestProtocol::OpenAiChat, reasoning_json).as_deref(),
            Some("思考中回复")
        );

        let resp_json = r#"{"output":[{"type":"message","content":[{"type":"output_text","text":"你好，我是 Codex。"}]}]}"#.as_bytes();
        assert_eq!(
            parse_test_reply(ApiTestProtocol::OpenAiResponses, resp_json).as_deref(),
            Some("你好，我是 Codex。")
        );

        let resp_sse = b"event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"\xE4\xBD\xA0\xE5\xA5\xBD\"}\n\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"\xEF\xBC\x81\"}\n\ndata: [DONE]\n";
        assert_eq!(
            parse_test_reply(ApiTestProtocol::OpenAiResponses, resp_sse).as_deref(),
            Some("你好！")
        );

        let ant_json = r#"{"content":[{"type":"text","text":"你好！这里是 Claude。"}]}"#.as_bytes();
        assert_eq!(
            parse_test_reply(ApiTestProtocol::Anthropic, ant_json).as_deref(),
            Some("你好！这里是 Claude。")
        );

        let gem_json = r#"{"candidates":[{"content":{"parts":[{"text":"你好！这里是 Gemini。"}]}}]}"#.as_bytes();
        assert_eq!(
            parse_test_reply(ApiTestProtocol::Gemini, gem_json).as_deref(),
            Some("你好！这里是 Gemini。")
        );
    }

    #[test]
    fn test_extract_error_message_and_cjk_truncation() {
        let err_json = r#"{"error":{"message":"本站已停用 /v1/chat/completions 接口，请改用 /v1/responses（Responses API）"}}"#.as_bytes();
        assert_eq!(
            extract_error_message(err_json),
            "本站已停用 /v1/chat/completions 接口，请改用 /v1/responses（Responses API）"
        );

        let long_zh = "测试错误信息".repeat(40);
        let truncated = extract_error_message(long_zh.as_bytes());
        assert!(truncated.ends_with("..."));
        assert!(truncated.chars().count() <= MAX_PREVIEW_CHARS + 3);
    }

    #[test]
    fn test_api_test_protocol_from_profile() {
        let mut p_codex = ProviderProfile::new(SwitchTool::Codex, "Codex");
        assert_eq!(ApiTestProtocol::from_profile(&p_codex), ApiTestProtocol::OpenAiResponses);
        p_codex.codex_wire_api = "chat".to_string();
        assert_eq!(ApiTestProtocol::from_profile(&p_codex), ApiTestProtocol::OpenAiChat);

        let mut p_oc = ProviderProfile::new(SwitchTool::OpenCode, "OC");
        assert_eq!(ApiTestProtocol::from_profile(&p_oc), ApiTestProtocol::OpenAiChat);
        p_oc.opencode_npm = "@ai-sdk/openai".to_string();
        assert_eq!(ApiTestProtocol::from_profile(&p_oc), ApiTestProtocol::OpenAiResponses);

        let mut p_qwen = ProviderProfile::new(SwitchTool::Qwen, "Qwen");
        assert_eq!(ApiTestProtocol::from_profile(&p_qwen), ApiTestProtocol::OpenAiChat);
        p_qwen.qwen_wire_api = "responses".to_string();
        assert_eq!(ApiTestProtocol::from_profile(&p_qwen), ApiTestProtocol::OpenAiResponses);

        let mut p_kimi = ProviderProfile::new(SwitchTool::Kimi, "Kimi");
        assert_eq!(ApiTestProtocol::from_profile(&p_kimi), ApiTestProtocol::OpenAiChat);
        p_kimi.kimi_provider_type = "openai_responses".to_string();
        assert_eq!(ApiTestProtocol::from_profile(&p_kimi), ApiTestProtocol::OpenAiResponses);

        let mut p_claw = ProviderProfile::new(SwitchTool::OpenClaw, "Claw");
        assert_eq!(ApiTestProtocol::from_profile(&p_claw), ApiTestProtocol::OpenAiChat);
        p_claw.openclaw_api_type = "openai-responses".to_string();
        assert_eq!(ApiTestProtocol::from_profile(&p_claw), ApiTestProtocol::OpenAiResponses);

        let p_claude = ProviderProfile::new(SwitchTool::Claude, "Claude");
        assert_eq!(ApiTestProtocol::from_profile(&p_claude), ApiTestProtocol::Anthropic);

        let p_gem = ProviderProfile::new(SwitchTool::Gemini, "Gemini");
        assert_eq!(ApiTestProtocol::from_profile(&p_gem), ApiTestProtocol::Gemini);
    }
}
