use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use serde::{Deserialize, Serialize};

use super::{sanitize_toml_key, BalanceQueryMode, ProviderProfile, ProviderStore, SwitchTool};

static ENDPOINT_SEQ: AtomicU64 = AtomicU64::new(1);

/// 共享 API 接口支持的协议家族
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ApiProtocol {
    #[default]
    OpenAi,
    #[serde(rename = "openai-responses", alias = "openai_responses", alias = "responses")]
    OpenAiResponses,
    Anthropic,
    Gemini,
}

pub fn normalize_qwen_wire_api(raw: &str) -> &'static str {
    if raw.trim().eq_ignore_ascii_case("responses") {
        "responses"
    } else {
        ""
    }
}

impl ApiProtocol {
    pub const ALL: [ApiProtocol; 4] = [
        ApiProtocol::OpenAi,
        ApiProtocol::OpenAiResponses,
        ApiProtocol::Anthropic,
        ApiProtocol::Gemini,
    ];

    pub fn label(self, _is_en: bool) -> &'static str {
        match self {
            ApiProtocol::OpenAi => "OpenAI Chat",
            ApiProtocol::OpenAiResponses => "OpenAI Responses",
            ApiProtocol::Anthropic => "Anthropic",
            ApiProtocol::Gemini => "Gemini",
        }
    }

    pub fn description(self, is_en: bool) -> &'static str {
        match self {
            ApiProtocol::OpenAi => {
                if is_en {
                    "Standard OpenAI Chat Completions (/v1/chat/completions)"
                } else {
                    "标准 OpenAI Chat Completions 接口 (/v1/chat/completions)"
                }
            }
            ApiProtocol::OpenAiResponses => {
                if is_en {
                    "OpenAI Responses API (/v1/responses) — for relays or Codex-only endpoints that disabled /v1/chat/completions"
                } else {
                    "OpenAI Responses API (/v1/responses) — 适用于已停用 /v1/chat/completions 的站点或 Codex 专属接口"
                }
            }
            ApiProtocol::Anthropic => {
                if is_en {
                    "Anthropic Messages API (/v1/messages)"
                } else {
                    "Anthropic Messages 接口 (/v1/messages)"
                }
            }
            ApiProtocol::Gemini => {
                if is_en {
                    "Google Gemini Native API (/v1beta)"
                } else {
                    "Google Gemini 原生接口 (/v1beta)"
                }
            }
        }
    }

    pub fn recommended_tools(self) -> &'static [SwitchTool] {
        match self {
            ApiProtocol::OpenAi => &[
                SwitchTool::Codex,
                SwitchTool::OpenCode,
                SwitchTool::Qwen,
                SwitchTool::Kimi,
                SwitchTool::IFlow,
                SwitchTool::CodeBuddy,
                SwitchTool::OpenClaw,
            ],
            ApiProtocol::OpenAiResponses => &[
                SwitchTool::Codex,
                SwitchTool::OpenCode,
                SwitchTool::Qwen,
                SwitchTool::Kimi,
                SwitchTool::OpenClaw,
            ],
            ApiProtocol::Anthropic => &[
                SwitchTool::Claude,
                SwitchTool::OpenCode,
                SwitchTool::Kimi,
                SwitchTool::OpenClaw,
            ],
            ApiProtocol::Gemini => &[
                SwitchTool::Gemini,
                SwitchTool::OpenCode,
                SwitchTool::OpenClaw,
            ],
        }
    }

    pub fn is_recommended(self, tool: SwitchTool) -> bool {
        self.recommended_tools().contains(&tool)
    }

    pub fn fetch_tool_hint(self) -> SwitchTool {
        match self {
            ApiProtocol::OpenAi | ApiProtocol::OpenAiResponses => SwitchTool::Codex,
            ApiProtocol::Anthropic => SwitchTool::Claude,
            ApiProtocol::Gemini => SwitchTool::Gemini,
        }
    }

    pub fn preset_tool_hint(self) -> SwitchTool {
        match self {
            ApiProtocol::OpenAi | ApiProtocol::OpenAiResponses => SwitchTool::Codex,
            ApiProtocol::Anthropic => SwitchTool::Claude,
            ApiProtocol::Gemini => SwitchTool::Gemini,
        }
    }

    pub fn default_opencode_npm(self) -> &'static str {
        match self {
            ApiProtocol::OpenAi => "@ai-sdk/openai-compatible",
            ApiProtocol::OpenAiResponses => "@ai-sdk/openai",
            ApiProtocol::Anthropic => "@ai-sdk/anthropic",
            ApiProtocol::Gemini => "@ai-sdk/google",
        }
    }

    pub fn default_kimi_type(self) -> &'static str {
        match self {
            ApiProtocol::OpenAiResponses => "openai_responses",
            ApiProtocol::Anthropic => "anthropic",
            ApiProtocol::OpenAi | ApiProtocol::Gemini => "openai_legacy",
        }
    }

    pub fn default_openclaw_api(self) -> &'static str {
        match self {
            ApiProtocol::OpenAi => "openai-completions",
            ApiProtocol::OpenAiResponses => "openai-responses",
            ApiProtocol::Anthropic => "anthropic-messages",
            ApiProtocol::Gemini => "google-generative-ai",
        }
    }

    pub fn default_qwen_wire_api(self) -> &'static str {
        match self {
            ApiProtocol::OpenAiResponses => "responses",
            ApiProtocol::OpenAi | ApiProtocol::Anthropic | ApiProtocol::Gemini => "",
        }
    }

    pub fn infer_from_tool_and_url(tool: SwitchTool, base_url: &str) -> Self {
        let lower = base_url.trim().to_ascii_lowercase();
        if lower.contains("anthropic") || tool == SwitchTool::Claude {
            ApiProtocol::Anthropic
        } else if lower.contains("generativelanguage.googleapis.com")
            || lower.contains("/v1beta")
            || tool == SwitchTool::Gemini
        {
            ApiProtocol::Gemini
        } else {
            ApiProtocol::OpenAi
        }
    }

    pub fn infer_from_profile(profile: &ProviderProfile) -> Self {
        let is_responses = match profile.tool {
            SwitchTool::OpenCode => profile.opencode_npm.trim() == "@ai-sdk/openai",
            SwitchTool::OpenClaw => profile.openclaw_api_type.trim() == "openai-responses",
            SwitchTool::Kimi => profile.kimi_provider_type.trim() == "openai_responses",
            SwitchTool::Qwen => normalize_qwen_wire_api(&profile.qwen_wire_api) == "responses",
            _ => false,
        };
        if is_responses {
            ApiProtocol::OpenAiResponses
        } else {
            Self::infer_from_tool_and_url(profile.tool, &profile.base_url)
        }
    }
}

/// 单个工具在共享接口下的可选差异化覆写参数
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolDeploymentOverride {
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub claude_opus_model: String,
    #[serde(default)]
    pub claude_sonnet_model: String,
    #[serde(default)]
    pub claude_haiku_model: String,
    #[serde(default)]
    pub codex_provider_key: String,
    #[serde(default)]
    pub codex_wire_api: String,
    #[serde(default)]
    pub codex_use_bearer_token: Option<bool>,
    #[serde(default)]
    pub opencode_provider_key: String,
    #[serde(default)]
    pub opencode_npm: String,
    #[serde(default)]
    pub extra_provider_key: String,
    #[serde(default)]
    pub kimi_provider_type: String,
    #[serde(default)]
    pub openclaw_api_type: String,
    #[serde(default)]
    pub qwen_wire_api: String,
}

impl ToolDeploymentOverride {
    pub fn is_empty(&self) -> bool {
        self.model.trim().is_empty()
            && self.claude_opus_model.trim().is_empty()
            && self.claude_sonnet_model.trim().is_empty()
            && self.claude_haiku_model.trim().is_empty()
            && self.codex_provider_key.trim().is_empty()
            && self.codex_wire_api.trim().is_empty()
            && self.codex_use_bearer_token.is_none()
            && self.opencode_provider_key.trim().is_empty()
            && self.opencode_npm.trim().is_empty()
            && self.extra_provider_key.trim().is_empty()
            && self.kimi_provider_type.trim().is_empty()
            && self.openclaw_api_type.trim().is_empty()
            && self.qwen_wire_api.trim().is_empty()
    }

    pub fn trimmed(&self) -> Self {
        Self {
            model: self.model.trim().to_string(),
            claude_opus_model: self.claude_opus_model.trim().to_string(),
            claude_sonnet_model: self.claude_sonnet_model.trim().to_string(),
            claude_haiku_model: self.claude_haiku_model.trim().to_string(),
            codex_provider_key: self.codex_provider_key.trim().to_string(),
            codex_wire_api: self.codex_wire_api.trim().to_string(),
            codex_use_bearer_token: self.codex_use_bearer_token,
            opencode_provider_key: self.opencode_provider_key.trim().to_string(),
            opencode_npm: self.opencode_npm.trim().to_string(),
            extra_provider_key: self.extra_provider_key.trim().to_string(),
            kimi_provider_type: self.kimi_provider_type.trim().to_string(),
            openclaw_api_type: self.openclaw_api_type.trim().to_string(),
            qwen_wire_api: self.qwen_wire_api.trim().to_string(),
        }
    }
}

/// 以 API Key 为主体的共享接口定义，可一对多部署到多个目标工具
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKeyEndpoint {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub protocol: ApiProtocol,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub default_model: String,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub target_tools: Vec<SwitchTool>,
    #[serde(default)]
    pub tool_overrides: HashMap<String, ToolDeploymentOverride>,
    #[serde(default)]
    pub balance_mode: BalanceQueryMode,
}

impl ApiKeyEndpoint {
    pub fn generate_endpoint_id() -> String {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let seq = ENDPOINT_SEQ.fetch_add(1, Ordering::Relaxed);
        format!("ep-{}-{}", ts, seq)
    }

    pub fn new(name: impl Into<String>, protocol: ApiProtocol) -> Self {
        Self {
            id: Self::generate_endpoint_id(),
            name: name.into(),
            protocol,
            base_url: String::new(),
            api_key: String::new(),
            default_model: String::new(),
            models: Vec::new(),
            notes: String::new(),
            target_tools: Vec::new(),
            tool_overrides: HashMap::new(),
            balance_mode: BalanceQueryMode::Auto,
        }
    }

    pub fn normalize_base_url(url: &str) -> String {
        url.trim().trim_end_matches('/').to_ascii_lowercase()
    }

    pub fn normalize_target_tools(tools: &[SwitchTool]) -> Vec<SwitchTool> {
        let set: HashSet<SwitchTool> = tools.iter().copied().collect();
        SwitchTool::ALL
            .iter()
            .copied()
            .filter(|t| set.contains(t))
            .collect()
    }

    pub fn normalize_models(models: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for raw in models {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if seen.insert(trimmed.to_ascii_lowercase()) {
                out.push(trimmed.to_string());
            }
        }
        out
    }

    pub fn override_for(&self, tool: SwitchTool) -> Option<&ToolDeploymentOverride> {
        self.tool_overrides.get(tool.id())
    }

    pub fn resolved_model(&self, tool: SwitchTool) -> String {
        if let Some(ov) = self.override_for(tool) {
            let m = ov.model.trim();
            if !m.is_empty() {
                return m.to_string();
            }
        }
        self.default_model.trim().to_string()
    }

    /// 将当前共享接口物化为指定工具可直接写入磁盘的 `ProviderProfile`
    pub fn materialize_profile(&self, tool: SwitchTool, profile_id: String) -> ProviderProfile {
        let ov = self
            .override_for(tool)
            .cloned()
            .unwrap_or_default()
            .trimmed();
        let resolved_model = self.resolved_model(tool);
        let default_name = self.name.trim().to_string();
        let sanitized_name = sanitize_toml_key(&default_name);

        let mut extra_models = Vec::new();
        let mut seen = HashSet::new();
        if !resolved_model.is_empty() {
            seen.insert(resolved_model.to_ascii_lowercase());
        }
        let shared_default = self.default_model.trim();
        if !shared_default.is_empty() && seen.insert(shared_default.to_ascii_lowercase()) {
            extra_models.push(shared_default.to_string());
        }
        for raw in &self.models {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_ascii_lowercase()) {
                extra_models.push(trimmed.to_string());
            }
        }

        let mut profile = ProviderProfile::new(tool, default_name.clone());
        profile.id = profile_id;
        profile.base_url = self.base_url.trim().to_string();
        profile.api_key = self.api_key.trim().to_string();
        profile.model = resolved_model;
        profile.is_official = false;
        profile.notes = self.notes.trim().to_string();
        profile.source = "shared".to_string();
        profile.source_id = None;
        profile.endpoint_id = Some(self.id.clone());
        profile.balance_mode = self.balance_mode;
        profile.extra_models = extra_models;

        profile.claude_opus_model = ov.claude_opus_model;
        profile.claude_sonnet_model = ov.claude_sonnet_model;
        profile.claude_haiku_model = ov.claude_haiku_model;

        profile.codex_provider_key = if ov.codex_provider_key.is_empty() {
            sanitized_name.clone()
        } else {
            ov.codex_provider_key
        };
        profile.codex_wire_api = if ov.codex_wire_api.is_empty() {
            "responses".to_string()
        } else {
            ov.codex_wire_api
        };
        profile.codex_use_bearer_token = ov.codex_use_bearer_token.unwrap_or(true);

        profile.opencode_provider_key = if ov.opencode_provider_key.is_empty() {
            sanitized_name.clone()
        } else {
            ov.opencode_provider_key
        };
        profile.opencode_npm = if ov.opencode_npm.is_empty() {
            self.protocol.default_opencode_npm().to_string()
        } else {
            ov.opencode_npm
        };

        profile.extra_provider_key = if ov.extra_provider_key.is_empty() {
            if tool == SwitchTool::CodeBuddy {
                default_name
            } else {
                sanitized_name
            }
        } else {
            ov.extra_provider_key
        };
        profile.kimi_provider_type = if ov.kimi_provider_type.is_empty() {
            self.protocol.default_kimi_type().to_string()
        } else {
            ov.kimi_provider_type
        };
        profile.openclaw_api_type = if ov.openclaw_api_type.is_empty() {
            self.protocol.default_openclaw_api().to_string()
        } else {
            ov.openclaw_api_type
        };
        profile.qwen_wire_api = if ov.qwen_wire_api.is_empty() {
            self.protocol.default_qwen_wire_api().to_string()
        } else {
            normalize_qwen_wire_api(&ov.qwen_wire_api).to_string()
        };

        profile
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ConsolidateReport {
    pub endpoints_created: usize,
    pub profiles_linked: usize,
}

pub fn extract_override_from_profile(
    profile: &ProviderProfile,
    default_model: &str,
    protocol: ApiProtocol,
    endpoint_name: &str,
) -> ToolDeploymentOverride {
    let mut ov = ToolDeploymentOverride::default();
    let trimmed_model = profile.model.trim();
    if !trimmed_model.is_empty()
        && !default_model.trim().is_empty()
        && !trimmed_model.eq_ignore_ascii_case(default_model.trim())
    {
        ov.model = trimmed_model.to_string();
    }

    let sanitized_ep_name = sanitize_toml_key(endpoint_name);
    match profile.tool {
        SwitchTool::Claude => {
            ov.claude_opus_model = profile.claude_opus_model.trim().to_string();
            ov.claude_sonnet_model = profile.claude_sonnet_model.trim().to_string();
            ov.claude_haiku_model = profile.claude_haiku_model.trim().to_string();
        }
        SwitchTool::Codex => {
            let pk = profile.codex_provider_key.trim();
            if !pk.is_empty() && pk != "custom" && pk != sanitized_ep_name {
                ov.codex_provider_key = pk.to_string();
            }
            let wire = profile.codex_wire_api.trim();
            if !wire.is_empty() && wire != "responses" {
                ov.codex_wire_api = wire.to_string();
            }
            if !profile.codex_use_bearer_token {
                ov.codex_use_bearer_token = Some(false);
            }
        }
        SwitchTool::OpenCode => {
            let pk = profile.opencode_provider_key.trim();
            if !pk.is_empty() && pk != sanitized_ep_name {
                ov.opencode_provider_key = pk.to_string();
            }
            let npm = profile.opencode_npm.trim();
            if !npm.is_empty() && npm != protocol.default_opencode_npm() {
                ov.opencode_npm = npm.to_string();
            }
        }
        SwitchTool::Kimi => {
            let pk = profile.extra_provider_key.trim();
            if !pk.is_empty() && pk != sanitized_ep_name {
                ov.extra_provider_key = pk.to_string();
            }
            let kt = profile.kimi_provider_type.trim();
            if !kt.is_empty() && kt != protocol.default_kimi_type() {
                ov.kimi_provider_type = kt.to_string();
            }
        }
        SwitchTool::OpenClaw => {
            let pk = profile.extra_provider_key.trim();
            if !pk.is_empty() && pk != sanitized_ep_name {
                ov.extra_provider_key = pk.to_string();
            }
            let api = profile.openclaw_api_type.trim();
            if !api.is_empty() && api != protocol.default_openclaw_api() {
                ov.openclaw_api_type = api.to_string();
            }
        }
        SwitchTool::CodeBuddy => {
            let pk = profile.extra_provider_key.trim();
            if !pk.is_empty() && pk != endpoint_name.trim() {
                ov.extra_provider_key = pk.to_string();
            }
        }
        SwitchTool::Qwen => {
            let qw = normalize_qwen_wire_api(&profile.qwen_wire_api);
            if qw != protocol.default_qwen_wire_api() {
                ov.qwen_wire_api = if qw == "responses" {
                    "responses".to_string()
                } else {
                    "chat".to_string()
                };
            }
        }
        SwitchTool::Gemini | SwitchTool::IFlow => {}
    }

    ov.trimmed()
}

fn collect_profile_models(profile: &ProviderProfile) -> Vec<String> {
    let mut raw = Vec::new();
    if !profile.model.trim().is_empty() {
        raw.push(profile.model.trim().to_string());
    }
    for m in &profile.extra_models {
        if !m.trim().is_empty() {
            raw.push(m.trim().to_string());
        }
    }
    ApiKeyEndpoint::normalize_models(&raw)
}

impl ProviderStore {
    pub fn find_endpoint(&self, id: &str) -> Option<&ApiKeyEndpoint> {
        self.endpoints.iter().find(|e| e.id == id)
    }

    pub fn linked_profile(&self, endpoint_id: &str, tool: SwitchTool) -> Option<&ProviderProfile> {
        self.profiles
            .iter()
            .find(|p| p.endpoint_id.as_deref() == Some(endpoint_id) && p.tool == tool)
    }

    pub fn linked_profile_id(&self, endpoint_id: &str, tool: SwitchTool) -> Option<&str> {
        self.linked_profile(endpoint_id, tool)
            .map(|p| p.id.as_str())
    }

    pub fn is_endpoint_active_on(&self, endpoint_id: &str, tool: SwitchTool) -> bool {
        match (self.active_id(tool), self.linked_profile_id(endpoint_id, tool)) {
            (Some(active), Some(linked)) => active == linked,
            _ => false,
        }
    }

    /// 同步共享接口及其绑定的各工具 `ProviderProfile`（保留已有 Profile ID 与 active_ids），
    /// 返回当前在本地处于启用状态且受此接口管理的 `(tool, profile_id)` 列表。
    pub fn sync_endpoint(&mut self, mut endpoint: ApiKeyEndpoint) -> Vec<(SwitchTool, String)> {
        endpoint.name = endpoint.name.trim().to_string();
        endpoint.base_url = endpoint.base_url.trim().to_string();
        endpoint.api_key = endpoint.api_key.trim().to_string();
        endpoint.default_model = endpoint.default_model.trim().to_string();
        endpoint.notes = endpoint.notes.trim().to_string();
        endpoint.models = ApiKeyEndpoint::normalize_models(&endpoint.models);
        endpoint.target_tools = ApiKeyEndpoint::normalize_target_tools(&endpoint.target_tools);

        let selected_set: HashSet<SwitchTool> = endpoint.target_tools.iter().copied().collect();
        endpoint.tool_overrides.retain(|tool_id, ov| {
            let valid_tool = SwitchTool::from_id(tool_id).is_some_and(|t| selected_set.contains(&t));
            valid_tool && !ov.is_empty()
        });
        for ov in endpoint.tool_overrides.values_mut() {
            *ov = ov.trimmed();
        }

        let endpoint_id = endpoint.id.clone();

        // 移除已取消勾选的工具对应的派生 profile（同步清理 active_ids）
        let removed_ids: Vec<String> = self
            .profiles
            .iter()
            .filter(|p| {
                p.endpoint_id.as_deref() == Some(endpoint_id.as_str())
                    && !selected_set.contains(&p.tool)
            })
            .map(|p| p.id.clone())
            .collect();
        if !removed_ids.is_empty() {
            let removed_set: HashSet<&str> = removed_ids.iter().map(|s| s.as_str()).collect();
            self.profiles
                .retain(|p| !removed_set.contains(p.id.as_str()));
            self.active_ids
                .retain(|_, v| !removed_set.contains(v.as_str()));
        }

        // 为每个选中的工具更新或创建绑定 profile，保留原 ID 与 source_id（从而保留 active_ids 与外部导入去重）
        let mut active_linked = Vec::new();
        for &tool in &endpoint.target_tools {
            let (pid, preserved_source_id) = match self.linked_profile(&endpoint_id, tool) {
                Some(existing) => (existing.id.clone(), existing.source_id.clone()),
                None => (format!("ep:{}:{}", endpoint_id, tool.id()), None),
            };
            let mut materialized = endpoint.materialize_profile(tool, pid.clone());
            materialized.source_id = preserved_source_id;
            self.upsert(materialized);
            if self.active_id(tool) == Some(pid.as_str()) {
                active_linked.push((tool, pid));
            }
        }

        if let Some(existing) = self.endpoints.iter_mut().find(|e| e.id == endpoint_id) {
            *existing = endpoint;
        } else {
            self.endpoints.push(endpoint);
        }

        active_linked
    }

    /// 删除共享接口及其所有派生工具渠道
    pub fn delete_endpoint(&mut self, endpoint_id: &str) -> bool {
        let before = self.endpoints.len();
        self.endpoints.retain(|e| e.id != endpoint_id);
        let removed_ids: Vec<String> = self
            .profiles
            .iter()
            .filter(|p| p.endpoint_id.as_deref() == Some(endpoint_id))
            .map(|p| p.id.clone())
            .collect();
        if !removed_ids.is_empty() {
            let removed_set: HashSet<&str> = removed_ids.iter().map(|s| s.as_str()).collect();
            self.profiles
                .retain(|p| !removed_set.contains(p.id.as_str()));
            self.active_ids
                .retain(|_, v| !removed_set.contains(v.as_str()));
        }
        self.endpoints.len() != before || !removed_ids.is_empty()
    }

    /// 将单个独立渠道升级/关联到共享接口（如已存在相同 URL+Key 的共享接口则自动并入），返回共享接口 ID
    pub fn promote_profile_to_endpoint(&mut self, profile_id: &str) -> Option<String> {
        let idx = self.profiles.iter().position(|p| p.id == profile_id)?;
        if let Some(existing_ep) = self.profiles[idx].endpoint_id.clone() {
            return Some(existing_ep);
        }
        if self.profiles[idx].is_official {
            return None;
        }

        let profile = self.profiles[idx].clone();
        let norm_url = ApiKeyEndpoint::normalize_base_url(&profile.base_url);
        let trimmed_key = profile.api_key.trim().to_string();

        // 若已有相同 URL+Key 的共享接口且尚未绑定此工具，直接并入
        if !norm_url.is_empty()
            && !trimmed_key.is_empty()
            && let Some(ep_idx) = self.endpoints.iter().position(|ep| {
                ApiKeyEndpoint::normalize_base_url(&ep.base_url) == norm_url
                    && ep.api_key.trim() == trimmed_key
                    && !ep.target_tools.contains(&profile.tool)
            })
        {
            let mut ep = self.endpoints[ep_idx].clone();
            self.profiles[idx].endpoint_id = Some(ep.id.clone());
            ep.target_tools.push(profile.tool);
            let mut combined_models = ep.models.clone();
            combined_models.extend(collect_profile_models(&profile));
            ep.models = ApiKeyEndpoint::normalize_models(&combined_models);
            if ep.default_model.trim().is_empty() && !profile.model.trim().is_empty() {
                ep.default_model = profile.model.trim().to_string();
            }
            let ov = extract_override_from_profile(
                &profile,
                &ep.default_model,
                ep.protocol,
                &ep.name,
            );
            if !ov.is_empty() {
                ep.tool_overrides.insert(profile.tool.id().to_string(), ov);
            }
            let ep_id = ep.id.clone();
            self.sync_endpoint(ep);
            return Some(ep_id);
        }

        let protocol = ApiProtocol::infer_from_profile(&profile);
        let name = if profile.name.trim().is_empty() {
            "Shared API Key".to_string()
        } else {
            profile.name.trim().to_string()
        };
        let mut ep = ApiKeyEndpoint::new(name.clone(), protocol);
        ep.base_url = profile.base_url.trim().to_string();
        ep.api_key = trimmed_key;
        ep.default_model = profile.model.trim().to_string();
        ep.models = collect_profile_models(&profile);
        ep.notes = profile.notes.trim().to_string();
        ep.balance_mode = profile.balance_mode;
        ep.target_tools = vec![profile.tool];

        let ov = extract_override_from_profile(&profile, &ep.default_model, protocol, &name);
        if !ov.is_empty() {
            ep.tool_overrides.insert(profile.tool.id().to_string(), ov);
        }

        let ep_id = ep.id.clone();
        self.profiles[idx].endpoint_id = Some(ep_id.clone());
        self.sync_endpoint(ep);
        Some(ep_id)
    }

    /// 统计当前可合并为共享接口的独立重复渠道条数（只读估算）
    #[cfg(test)]
    pub fn count_consolidatable_profiles(&self) -> usize {
        let mut count = 0usize;
        let mut existing_match_tools: HashMap<(String, String), HashSet<SwitchTool>> =
            HashMap::new();
        for ep in &self.endpoints {
            let nu = ApiKeyEndpoint::normalize_base_url(&ep.base_url);
            let nk = ep.api_key.trim().to_string();
            if nu.is_empty() || nk.is_empty() {
                continue;
            }
            existing_match_tools
                .entry((nu, nk))
                .or_default()
                .extend(ep.target_tools.iter().copied());
        }

        let mut remaining_groups: HashMap<(String, String), HashSet<SwitchTool>> = HashMap::new();
        for p in &self.profiles {
            if p.endpoint_id.is_some() || p.is_official {
                continue;
            }
            let nu = ApiKeyEndpoint::normalize_base_url(&p.base_url);
            let nk = p.api_key.trim().to_string();
            if nu.is_empty() || nk.is_empty() {
                continue;
            }
            let key = (nu, nk);
            if let Some(bound_tools) = existing_match_tools.get_mut(&key)
                && bound_tools.insert(p.tool)
            {
                count += 1;
                continue;
            }
            remaining_groups.entry(key).or_default().insert(p.tool);
        }

        for tools in remaining_groups.values() {
            if tools.len() >= 2 {
                count += tools.len();
            }
        }
        count
    }

    /// 一键将相同 Base URL + API Key 的跨工具重复渠道合并为共享接口（保留原 Profile ID 与激活状态）
    pub fn consolidate_profiles_to_endpoints(&mut self) -> ConsolidateReport {
        let mut report = ConsolidateReport::default();

        // Pass 1: 若独立渠道的 (URL, Key) 匹配现有共享接口且该工具未绑定，则直接并入
        let candidate_indices: Vec<usize> = self
            .profiles
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                if p.endpoint_id.is_none()
                    && !p.is_official
                    && !ApiKeyEndpoint::normalize_base_url(&p.base_url).is_empty()
                    && !p.api_key.trim().is_empty()
                {
                    Some(i)
                } else {
                    None
                }
            })
            .collect();

        for idx in candidate_indices {
            if self.profiles[idx].endpoint_id.is_some() {
                continue;
            }
            let p = self.profiles[idx].clone();
            let nu = ApiKeyEndpoint::normalize_base_url(&p.base_url);
            let nk = p.api_key.trim();
            if let Some(ep_idx) = self.endpoints.iter().position(|ep| {
                ApiKeyEndpoint::normalize_base_url(&ep.base_url) == nu
                    && ep.api_key.trim() == nk
                    && !ep.target_tools.contains(&p.tool)
            }) {
                let mut ep = self.endpoints[ep_idx].clone();
                self.profiles[idx].endpoint_id = Some(ep.id.clone());
                ep.target_tools.push(p.tool);
                let mut merged_models = ep.models.clone();
                merged_models.extend(collect_profile_models(&p));
                ep.models = ApiKeyEndpoint::normalize_models(&merged_models);
                if ep.default_model.trim().is_empty() && !p.model.trim().is_empty() {
                    ep.default_model = p.model.trim().to_string();
                }
                let ov = extract_override_from_profile(&p, &ep.default_model, ep.protocol, &ep.name);
                if !ov.is_empty() {
                    ep.tool_overrides.insert(p.tool.id().to_string(), ov);
                }
                self.sync_endpoint(ep);
                report.profiles_linked += 1;
            }
        }

        // Pass 2: 将剩余独立渠道按 (规范化 URL, API Key) 分组，跨 >=2 个工具则合并为新共享接口
        let mut groups: HashMap<(String, String), Vec<usize>> = HashMap::new();
        let mut group_order: Vec<(String, String)> = Vec::new();

        for (idx, p) in self.profiles.iter().enumerate() {
            if p.endpoint_id.is_some() || p.is_official {
                continue;
            }
            let nu = ApiKeyEndpoint::normalize_base_url(&p.base_url);
            let nk = p.api_key.trim().to_string();
            if nu.is_empty() || nk.is_empty() {
                continue;
            }
            let key = (nu, nk);
            if !groups.contains_key(&key) {
                group_order.push(key.clone());
            }
            groups.entry(key).or_default().push(idx);
        }

        for key in group_order {
            let Some(indices) = groups.get(&key) else {
                continue;
            };
            // 每个工具仅选一条代表渠道（优先保留当前激活的渠道）
            let mut chosen_by_tool: Vec<(SwitchTool, usize)> = Vec::new();
            for &tool in &SwitchTool::ALL {
                let active_for_tool = self.active_id(tool).map(|s| s.to_string());
                let picked = indices
                    .iter()
                    .copied()
                    .find(|&i| {
                        self.profiles[i].tool == tool
                            && active_for_tool.as_deref() == Some(self.profiles[i].id.as_str())
                    })
                    .or_else(|| {
                        indices
                            .iter()
                            .copied()
                            .find(|&i| self.profiles[i].tool == tool)
                    });
                if let Some(i) = picked {
                    chosen_by_tool.push((tool, i));
                }
            }

            if chosen_by_tool.len() < 2 {
                continue;
            }

            let chosen_profiles: Vec<ProviderProfile> = chosen_by_tool
                .iter()
                .map(|(_, i)| self.profiles[*i].clone())
                .collect();

            let first = &chosen_profiles[0];
            let has_responses = chosen_profiles
                .iter()
                .any(|p| ApiProtocol::infer_from_profile(p) == ApiProtocol::OpenAiResponses);
            let has_non_codex_chat = chosen_profiles.iter().any(|p| {
                p.tool != SwitchTool::Codex
                    && ApiProtocol::infer_from_profile(p) == ApiProtocol::OpenAi
            });
            let protocol = if has_responses && !has_non_codex_chat {
                ApiProtocol::OpenAiResponses
            } else if chosen_profiles
                .iter()
                .any(|p| ApiProtocol::infer_from_profile(p) == ApiProtocol::OpenAi)
            {
                ApiProtocol::OpenAi
            } else {
                ApiProtocol::infer_from_profile(first)
            };

            let name = chosen_profiles
                .iter()
                .find(|p| !p.name.trim().is_empty())
                .map(|p| p.name.trim().to_string())
                .unwrap_or_else(|| "Shared API Key".to_string());

            let default_model = chosen_profiles
                .iter()
                .find(|p| !p.model.trim().is_empty())
                .map(|p| p.model.trim().to_string())
                .unwrap_or_default();

            let mut all_models = Vec::new();
            for p in &chosen_profiles {
                all_models.extend(collect_profile_models(p));
            }

            let notes = chosen_profiles
                .iter()
                .find(|p| !p.notes.trim().is_empty())
                .map(|p| p.notes.trim().to_string())
                .unwrap_or_default();

            let mut ep = ApiKeyEndpoint::new(name.clone(), protocol);
            ep.base_url = first.base_url.trim().to_string();
            ep.api_key = first.api_key.trim().to_string();
            ep.default_model = default_model.clone();
            ep.models = ApiKeyEndpoint::normalize_models(&all_models);
            ep.notes = notes;
            ep.target_tools = chosen_profiles.iter().map(|p| p.tool).collect();

            for p in &chosen_profiles {
                let ov = extract_override_from_profile(p, &default_model, protocol, &name);
                if !ov.is_empty() {
                    ep.tool_overrides.insert(p.tool.id().to_string(), ov);
                }
            }

            let ep_id = ep.id.clone();
            for &(_, idx) in &chosen_by_tool {
                self.profiles[idx].endpoint_id = Some(ep_id.clone());
            }

            self.sync_endpoint(ep);
            report.endpoints_created += 1;
            report.profiles_linked += chosen_by_tool.len();
        }

        report
    }

    /// 统计尚未关联到共享接口的非官方独立渠道数量
    pub fn count_unsynced_standalone_profiles(&self) -> usize {
        self.profiles
            .iter()
            .filter(|p| {
                p.endpoint_id.is_none()
                    && !p.is_official
                    && (!p.base_url.trim().is_empty() || !p.api_key.trim().is_empty())
            })
            .count()
    }

    /// 扫描已安装工具的本机当前配置，将尚未记录的非官方配置捕获到本地渠道库（幂等去重）
    pub fn capture_missing_live_profiles(
        &mut self,
        home: &std::path::Path,
        tools: &[SwitchTool],
    ) -> usize {
        let mut captured_count = 0usize;
        for &tool in tools {
            let Some(captured) = super::adapter(tool).capture_live_profile(home) else {
                continue;
            };
            if captured.is_official
                || (captured.base_url.trim().is_empty() && captured.api_key.trim().is_empty())
            {
                continue;
            }
            let cap_url = ApiKeyEndpoint::normalize_base_url(&captured.base_url);
            let cap_key = captured.api_key.trim();
            let already_exists = self.profiles.iter().any(|p| {
                p.tool == tool
                    && !p.is_official
                    && ApiKeyEndpoint::normalize_base_url(&p.base_url) == cap_url
                    && p.api_key.trim() == cap_key
            });
            if already_exists {
                continue;
            }
            let pid = captured.id.clone();
            self.upsert(captured);
            if self.active_id(tool).is_none() {
                self.set_active(tool, &pid);
            }
            captured_count += 1;
        }
        captured_count
    }

    /// 将自身全部尚未关联的独立渠道（先合并跨工具重复项，再逐条升级单工具渠道）同步为共享接口
    pub fn sync_all_standalone_to_endpoints(&mut self) -> ConsolidateReport {
        let mut report = self.consolidate_profiles_to_endpoints();

        // 优先处理当前激活的独立渠道，确保同工具若有多条同 URL+Key 时激活条优先并入主共享接口
        let mut remaining_ids: Vec<(bool, String)> = self
            .profiles
            .iter()
            .filter(|p| {
                p.endpoint_id.is_none()
                    && !p.is_official
                    && (!p.base_url.trim().is_empty() || !p.api_key.trim().is_empty())
            })
            .map(|p| (self.active_id(p.tool) == Some(p.id.as_str()), p.id.clone()))
            .collect();
        remaining_ids.sort_by(|a, b| b.0.cmp(&a.0));

        for (_, pid) in remaining_ids {
            let before_eps = self.endpoints.len();
            if self.promote_profile_to_endpoint(&pid).is_some() {
                report.profiles_linked += 1;
                if self.endpoints.len() > before_eps {
                    report.endpoints_created += 1;
                }
            }
        }

        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::switcher::adapter;
    use serde_json::Value;
    use std::fs;
    use std::path::PathBuf;

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_hub_test_{}_{}",
            tag,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".codex")).unwrap();
        fs::create_dir_all(dir.join(".config").join("opencode")).unwrap();
        fs::create_dir_all(dir.join(".local").join("share").join("opencode")).unwrap();
        dir
    }

    #[test]
    fn test_endpoint_materialize_codex_and_opencode_with_overrides() {
        let home = temp_home("materialize");
        let backup = home.join("_backup");

        let mut ep = ApiKeyEndpoint::new("YunQiao Relay", ApiProtocol::OpenAi);
        ep.base_url = "https://relay.example.com/v1".to_string();
        ep.api_key = "sk-shared-secret-999".to_string();
        ep.default_model = "gpt-5.4".to_string();
        ep.models = vec![
            "gpt-5.4".to_string(),
            "deepseek-v4".to_string(),
            "qwen3.6-plus".to_string(),
        ];
        ep.target_tools = vec![SwitchTool::Codex, SwitchTool::OpenCode];
        ep.tool_overrides.insert(
            "opencode".to_string(),
            ToolDeploymentOverride {
                model: "deepseek-v4".to_string(),
                opencode_provider_key: "yunqiao".to_string(),
                ..Default::default()
            },
        );
        ep.tool_overrides.insert(
            "codex".to_string(),
            ToolDeploymentOverride {
                codex_wire_api: "responses".to_string(),
                codex_use_bearer_token: Some(true),
                ..Default::default()
            },
        );

        let mut store = ProviderStore::default();
        store.sync_endpoint(ep.clone());

        let codex_p = store.linked_profile(&ep.id, SwitchTool::Codex).unwrap().clone();
        let oc_p = store.linked_profile(&ep.id, SwitchTool::OpenCode).unwrap().clone();
        assert_eq!(codex_p.model, "gpt-5.4");
        assert_eq!(codex_p.codex_provider_key, "YunQiao_Relay");
        assert!(codex_p.codex_use_bearer_token);
        assert_eq!(codex_p.extra_models, vec!["deepseek-v4", "qwen3.6-plus"]);

        assert_eq!(oc_p.model, "deepseek-v4");
        assert_eq!(oc_p.opencode_provider_key, "yunqiao");
        assert_eq!(oc_p.opencode_npm, "@ai-sdk/openai-compatible");
        assert!(oc_p.extra_models.contains(&"gpt-5.4".to_string()));
        assert!(oc_p.extra_models.contains(&"qwen3.6-plus".to_string()));

        adapter(SwitchTool::Codex)
            .apply_profile(&home, &backup, &codex_p)
            .unwrap();
        adapter(SwitchTool::OpenCode)
            .apply_profile(&home, &backup, &oc_p)
            .unwrap();

        let codex_toml = fs::read_to_string(home.join(".codex").join("config.toml")).unwrap();
        assert!(codex_toml.contains("https://relay.example.com/v1"));
        assert!(codex_toml.contains("sk-shared-secret-999"));
        assert!(codex_toml.contains("gpt-5.4"));

        let oc_json: Value = serde_json::from_str(
            &fs::read_to_string(home.join(".config").join("opencode").join("opencode.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(oc_json["model"], "yunqiao/deepseek-v4");
        assert_eq!(
            oc_json["provider"]["yunqiao"]["options"]["baseURL"],
            "https://relay.example.com/v1"
        );
        let oc_auth: Value = serde_json::from_str(
            &fs::read_to_string(home.join(".local").join("share").join("opencode").join("auth.json"))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(oc_auth["yunqiao"]["key"], "sk-shared-secret-999");

        let mut store_default = ProviderStore::default();
        let mut ep_default = ApiKeyEndpoint::new("Default Bearer", ApiProtocol::OpenAi);
        ep_default.base_url = "https://relay.example.com/v1".to_string();
        ep_default.api_key = "sk-default-bearer".to_string();
        ep_default.target_tools = vec![SwitchTool::Codex];
        store_default.sync_endpoint(ep_default.clone());
        let codex_default = store_default.linked_profile(&ep_default.id, SwitchTool::Codex).unwrap();
        assert!(codex_default.codex_use_bearer_token);
        let ov_default = extract_override_from_profile(
            codex_default,
            &ep_default.default_model,
            ep_default.protocol,
            &ep_default.name,
        );
        assert!(ov_default.codex_use_bearer_token.is_none());

        let mut codex_legacy = codex_default.clone();
        codex_legacy.codex_use_bearer_token = false;
        let ov_legacy = extract_override_from_profile(
            &codex_legacy,
            &ep_default.default_model,
            ep_default.protocol,
            &ep_default.name,
        );
        assert_eq!(ov_legacy.codex_use_bearer_token, Some(false));
        assert!(!ov_legacy.is_empty());

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn test_endpoint_sync_preserves_active_ids_and_deletes_cleanly() {
        let mut store = ProviderStore::default();
        let mut ep = ApiKeyEndpoint::new("MainRelay", ApiProtocol::OpenAi);
        ep.base_url = "https://api.relay.test/v1".to_string();
        ep.api_key = "sk-old-111".to_string();
        ep.default_model = "gpt-5.4".to_string();
        ep.target_tools = vec![SwitchTool::Codex, SwitchTool::OpenCode];
        let ep_id = ep.id.clone();

        store.sync_endpoint(ep.clone());
        let codex_id = store.linked_profile_id(&ep_id, SwitchTool::Codex).unwrap().to_string();
        let oc_id = store.linked_profile_id(&ep_id, SwitchTool::OpenCode).unwrap().to_string();
        store.set_active(SwitchTool::Codex, &codex_id);

        assert!(store.is_endpoint_active_on(&ep_id, SwitchTool::Codex));
        assert!(!store.is_endpoint_active_on(&ep_id, SwitchTool::OpenCode));

        // 轮换 Key 并移除 OpenCode，新增 Qwen
        ep.api_key = "sk-new-222".to_string();
        ep.target_tools = vec![SwitchTool::Codex, SwitchTool::Qwen];
        let active_linked = store.sync_endpoint(ep);

        assert_eq!(active_linked, vec![(SwitchTool::Codex, codex_id.clone())]);
        assert!(store.is_endpoint_active_on(&ep_id, SwitchTool::Codex));
        assert_eq!(
            store.linked_profile(&ep_id, SwitchTool::Codex).unwrap().api_key,
            "sk-new-222"
        );
        assert!(store.find_by_id(&oc_id).is_none());
        assert!(store.linked_profile(&ep_id, SwitchTool::Qwen).is_some());

        // 从单工具删除时同步清理 endpoint 的 target_tools
        let qwen_id = store.linked_profile_id(&ep_id, SwitchTool::Qwen).unwrap().to_string();
        assert!(store.delete(&qwen_id));
        assert_eq!(
            store.find_endpoint(&ep_id).unwrap().target_tools,
            vec![SwitchTool::Codex]
        );

        assert!(store.delete_endpoint(&ep_id));
        assert!(store.endpoints.is_empty());
        assert!(store.profiles.is_empty());
        assert!(store.active_id(SwitchTool::Codex).is_none());
    }

    #[test]
    fn test_consolidate_duplicate_profiles_and_promote() {
        let mut store = ProviderStore::default();

        let mut p_codex = ProviderProfile::new(SwitchTool::Codex, "Relay A");
        p_codex.base_url = "https://relay.example.com/v1/".to_string();
        p_codex.api_key = "sk-same-key".to_string();
        p_codex.model = "gpt-5.4".to_string();
        p_codex.codex_wire_api = "chat".to_string();
        let codex_id = p_codex.id.clone();

        let mut p_oc = ProviderProfile::new(SwitchTool::OpenCode, "Relay A OC");
        p_oc.base_url = "https://relay.example.com/v1".to_string();
        p_oc.api_key = "sk-same-key".to_string();
        p_oc.model = "deepseek-v4".to_string();
        p_oc.extra_models = vec!["qwen3.6-plus".to_string()];
        let oc_id = p_oc.id.clone();

        let mut p_official = ProviderProfile::new(SwitchTool::Codex, "Official");
        p_official.is_official = true;
        let off_id = p_official.id.clone();

        let mut p_solo = ProviderProfile::new(SwitchTool::Claude, "Solo Anthropic");
        p_solo.base_url = "https://claude.relay.test".to_string();
        p_solo.api_key = "sk-ant-solo".to_string();
        p_solo.model = "claude-sonnet-4-6".to_string();
        let solo_id = p_solo.id.clone();

        store.upsert(p_codex);
        store.upsert(p_oc);
        store.upsert(p_official);
        store.upsert(p_solo);
        store.set_active(SwitchTool::Codex, &codex_id);
        store.set_active(SwitchTool::Claude, &solo_id);

        assert_eq!(store.count_consolidatable_profiles(), 2);
        let report = store.consolidate_profiles_to_endpoints();
        assert_eq!(report.endpoints_created, 1);
        assert_eq!(report.profiles_linked, 2);
        assert_eq!(store.count_consolidatable_profiles(), 0);

        let ep = &store.endpoints[0];
        assert_eq!(ep.target_tools, vec![SwitchTool::Codex, SwitchTool::OpenCode]);
        assert_eq!(store.active_id(SwitchTool::Codex), Some(codex_id.as_str()));
        assert_eq!(
            store.linked_profile_id(&ep.id, SwitchTool::OpenCode),
            Some(oc_id.as_str())
        );
        assert_eq!(
            store.linked_profile(&ep.id, SwitchTool::Codex).unwrap().codex_wire_api,
            "chat"
        );
        assert_eq!(
            store.linked_profile(&ep.id, SwitchTool::OpenCode).unwrap().model,
            "deepseek-v4"
        );

        // 官方模式与单渠道未被误合并
        assert!(store.find_by_id(&off_id).unwrap().endpoint_id.is_none());
        assert!(store.find_by_id(&solo_id).unwrap().endpoint_id.is_none());

        // 单条渠道升级为共享接口并保持 active_id 不变
        let promoted_id = store.promote_profile_to_endpoint(&solo_id).unwrap();
        assert_eq!(store.active_id(SwitchTool::Claude), Some(solo_id.as_str()));
        assert_eq!(
            store.find_by_id(&solo_id).unwrap().endpoint_id.as_deref(),
            Some(promoted_id.as_str())
        );
        assert_eq!(
            store.find_endpoint(&promoted_id).unwrap().protocol,
            ApiProtocol::Anthropic
        );
    }

    #[test]
    fn test_legacy_provider_store_json_compat() {
        let legacy = r#"{
          "profiles": [
            { "id": "p1", "tool": "codex", "name": "Old Codex", "base_url": "https://a.test/v1", "api_key": "sk-1" }
          ],
          "active_ids": { "codex": "p1" }
        }"#;
        let store: ProviderStore = serde_json::from_str(legacy).unwrap();
        assert!(store.endpoints.is_empty());
        assert_eq!(store.profiles.len(), 1);
        assert!(store.profiles[0].endpoint_id.is_none());
    }

    #[test]
    fn test_sync_all_standalone_and_live_capture_idempotent() {
        let home = temp_home("sync_own");
        fs::write(
            home.join(".codex").join("config.toml"),
            r#"
model_provider = "relay"
model = "gpt-5.4"

[model_providers.relay]
name = "relay"
base_url = "https://own.relay.test/v1/"
wire_api = "responses"
requires_openai_auth = true
"#,
        )
        .unwrap();
        fs::write(
            home.join(".codex").join("auth.json"),
            r#"{ "OPENAI_API_KEY": "sk-own-shared", "auth_mode": "apikey" }"#,
        )
        .unwrap();
        fs::write(
            home.join(".config").join("opencode").join("opencode.json"),
            r#"{
  "$schema": "https://opencode.ai/config.json",
  "model": "relay/deepseek-v4",
  "provider": {
    "relay": {
      "name": "Relay OC",
      "npm": "@ai-sdk/openai-compatible",
      "options": { "baseURL": "https://own.relay.test/v1" },
      "models": { "deepseek-v4": { "name": "deepseek-v4" } }
    }
  }
}"#,
        )
        .unwrap();
        fs::write(
            home.join(".local").join("share").join("opencode").join("auth.json"),
            r#"{ "relay": { "type": "api", "key": "sk-own-shared" } }"#,
        )
        .unwrap();

        let mut store = ProviderStore::default();
        // 另有一条已在软件内配置好的单工具 Claude 渠道 + 一条官方配置
        let mut solo_claude = ProviderProfile::new(SwitchTool::Claude, "My Claude");
        solo_claude.base_url = "https://claude.own.test".to_string();
        solo_claude.api_key = "sk-ant-own".to_string();
        solo_claude.model = "claude-sonnet-4-6".to_string();
        let claude_id = solo_claude.id.clone();
        store.upsert(solo_claude);
        store.set_active(SwitchTool::Claude, &claude_id);

        let mut official = ProviderProfile::new(SwitchTool::Gemini, "Official");
        official.is_official = true;
        store.upsert(official);

        assert_eq!(store.count_unsynced_standalone_profiles(), 1);
        let live_captured = store.capture_missing_live_profiles(
            &home,
            &[SwitchTool::Codex, SwitchTool::OpenCode],
        );
        assert_eq!(live_captured, 2);
        assert_eq!(store.count_unsynced_standalone_profiles(), 3);

        let report = store.sync_all_standalone_to_endpoints();
        assert_eq!(report.endpoints_created, 2);
        assert_eq!(report.profiles_linked, 3);
        assert_eq!(store.count_unsynced_standalone_profiles(), 0);
        assert_eq!(store.active_id(SwitchTool::Claude), Some(claude_id.as_str()));

        let shared_ep = store
            .endpoints
            .iter()
            .find(|e| e.api_key == "sk-own-shared")
            .unwrap();
        assert_eq!(
            shared_ep.target_tools,
            vec![SwitchTool::Codex, SwitchTool::OpenCode]
        );

        // 再次同步必须保持完全幂等
        let live_again = store.capture_missing_live_profiles(
            &home,
            &[SwitchTool::Codex, SwitchTool::OpenCode],
        );
        let report_again = store.sync_all_standalone_to_endpoints();
        assert_eq!(live_again, 0);
        assert_eq!(report_again.endpoints_created, 0);
        assert_eq!(report_again.profiles_linked, 0);

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn test_openai_responses_protocol_materialization_serde_and_inference() {
        let mut ep = ApiKeyEndpoint::new("Responses Relay", ApiProtocol::OpenAiResponses);
        ep.base_url = "https://resp.example.com/v1".to_string();
        ep.api_key = "sk-resp-1".to_string();
        ep.default_model = "gpt-5.4".to_string();
        ep.target_tools = vec![
            SwitchTool::Codex,
            SwitchTool::OpenCode,
            SwitchTool::Qwen,
            SwitchTool::Kimi,
            SwitchTool::OpenClaw,
        ];

        let mut store = ProviderStore::default();
        store.sync_endpoint(ep.clone());

        assert_eq!(
            store.linked_profile(&ep.id, SwitchTool::Codex).unwrap().codex_wire_api,
            "responses"
        );
        assert_eq!(
            store.linked_profile(&ep.id, SwitchTool::OpenCode).unwrap().opencode_npm,
            "@ai-sdk/openai"
        );
        assert_eq!(
            store.linked_profile(&ep.id, SwitchTool::Qwen).unwrap().qwen_wire_api,
            "responses"
        );
        assert_eq!(
            store.linked_profile(&ep.id, SwitchTool::Kimi).unwrap().kimi_provider_type,
            "openai_responses"
        );
        assert_eq!(
            store.linked_profile(&ep.id, SwitchTool::OpenClaw).unwrap().openclaw_api_type,
            "openai-responses"
        );

        let json = serde_json::to_string(&ep).unwrap();
        assert!(json.contains(r#""protocol":"openai-responses""#));
        let roundtrip: ApiKeyEndpoint = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip.protocol, ApiProtocol::OpenAiResponses);

        let legacy: ApiProtocol = serde_json::from_str(r#""openai""#).unwrap();
        assert_eq!(legacy, ApiProtocol::OpenAi);

        for (tool, setup) in [
            (SwitchTool::OpenCode, "oc"),
            (SwitchTool::Qwen, "qwen"),
            (SwitchTool::Kimi, "kimi"),
            (SwitchTool::OpenClaw, "claw"),
        ] {
            let mut s2 = ProviderStore::default();
            let mut p = ProviderProfile::new(tool, format!("Resp {}", setup));
            p.base_url = "https://resp-only.test/v1".to_string();
            p.api_key = "sk-1".to_string();
            p.model = "gpt-5.4".to_string();
            match tool {
                SwitchTool::OpenCode => p.opencode_npm = "@ai-sdk/openai".to_string(),
                SwitchTool::Qwen => p.qwen_wire_api = "responses".to_string(),
                SwitchTool::Kimi => p.kimi_provider_type = "openai_responses".to_string(),
                SwitchTool::OpenClaw => p.openclaw_api_type = "openai-responses".to_string(),
                _ => {}
            }
            let pid = p.id.clone();
            s2.upsert(p);
            let promoted = s2.promote_profile_to_endpoint(&pid).unwrap();
            assert_eq!(
                s2.find_endpoint(&promoted).unwrap().protocol,
                ApiProtocol::OpenAiResponses
            );
        }
    }
}
