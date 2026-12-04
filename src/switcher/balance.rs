use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::http_client::{get_response_no_redirect, is_loopback_host, parse_http_url, HttpRawResponse};

/// 中转站与余额查询响应上限（1 MB，兼容 Sub2API `/v1/usage` 附带的统计字段）
pub const MAX_BALANCE_RESPONSE_BYTES: usize = 1024 * 1024;
const BALANCE_TIMEOUT_SECS: u32 = 8;

/// 官方订阅 / OAuth / 无公开 Key 余额接口的主机拒绝名单（严格按精确或后缀匹配）
const DENIED_HOST_SUFFIXES: &[&str] = &[
    "openai.com",
    "anthropic.com",
    "googleapis.com",
    "githubcopilot.com",
    "openai.azure.com",
    "api.kimi.com",
    "bigmodel.cn",
    "minimaxi.com",
    "minimax.io",
    "dashscope.aliyuncs.com",
    "groq.com",
    "x.ai",
    "mistral.ai",
    "cohere.com",
    "perplexity.ai",
    "together.xyz",
];

const KNOWN_ENDPOINT_SUFFIXES: &[&str] = &[
    "/v1",
    "/v1beta",
    "/v4",
    "/anthropic",
    "/coding",
    "/compatible-mode",
    "/api/paas",
];

/// 渠道余额查询策略（持久化至 providers.json）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BalanceQueryMode {
    /// 默认仅自动查询已知公开余额 API 的 4 家平台，未知域名绝不盲探
    #[default]
    Auto,
    /// 用户显式声明为兼容中转站（Sub2API / New API / One API）
    Relay,
    /// 禁用余额查询
    Disabled,
}

impl BalanceQueryMode {
    pub const ALL: [BalanceQueryMode; 3] = [
        BalanceQueryMode::Auto,
        BalanceQueryMode::Relay,
        BalanceQueryMode::Disabled,
    ];

    pub fn label(self, is_en: bool) -> &'static str {
        match self {
            BalanceQueryMode::Auto => {
                if is_en {
                    "Auto (Known APIs)"
                } else {
                    "自动（已知平台）"
                }
            }
            BalanceQueryMode::Relay => {
                if is_en {
                    "Relay (Sub2API / New API)"
                } else {
                    "中转站 (Sub2API / New API)"
                }
            }
            BalanceQueryMode::Disabled => {
                if is_en {
                    "Disabled"
                } else {
                    "关闭"
                }
            }
        }
    }
}

/// 探测成功后的中转站协议记忆（仅存站点类型与 host，不含凭证）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelaySiteKind {
    Sub2Api,
    NewApiToken,
    Billing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BalanceProvider {
    Denied,
    DeepSeek,
    SiliconFlow { is_intl: bool },
    Moonshot { is_intl: bool },
    OpenRouter,
    CustomRelay { base_prefix: String, host: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct BalanceWindow {
    pub label: String,
    pub used: f64,
    pub limit: f64,
    pub reset_at: Option<String>,
}

impl BalanceWindow {
    pub fn ratio(&self) -> f64 {
        if self.limit <= 0.0 {
            1.0
        } else {
            (self.used / self.limit).clamp(0.0, 2.0)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum BalanceDisplayKind {
    Wallet {
        remaining: f64,
        currency: String,
        detail_lines: Vec<String>,
    },
    Quota {
        remaining: Option<f64>,
        used: Option<f64>,
        limit: Option<f64>,
        unit_label: String,
        is_unlimited: bool,
        detail_lines: Vec<String>,
    },
    Subscription {
        plan_name: String,
        windows: Vec<BalanceWindow>,
        is_unlimited: bool,
        expires_at: Option<String>,
        detail_lines: Vec<String>,
    },
    RateLimits {
        windows: Vec<BalanceWindow>,
        detail_lines: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum BalanceOutcome {
    Available {
        display: BalanceDisplayKind,
        warning_status: Option<String>,
        fetched_at: i64,
        detected_relay: Option<(String, RelaySiteKind)>,
    },
    Unsupported(String),
    AuthFailed(String),
    PermissionDenied(String),
    RateLimited(String),
    NetworkError(String),
}

fn host_matches_domain(host: &str, domain: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    let d = domain.trim().to_ascii_lowercase();
    h == d || h.ends_with(&format!(".{}", d))
}

pub fn is_denied_host(host: &str) -> bool {
    let h = host.trim().trim_start_matches('[').trim_end_matches(']');
    DENIED_HOST_SUFFIXES
        .iter()
        .any(|d| host_matches_domain(h, d))
}

fn format_authority(is_https: bool, host: &str, port: u16) -> String {
    let host_part = if host.contains(':') && !host.starts_with('[') {
        format!("[{}]", host)
    } else {
        host.to_string()
    };
    let is_default = (is_https && port == 443) || (!is_https && port == 80);
    if is_default {
        host_part
    } else {
        format!("{}:{}", host_part, port)
    }
}

/// 剥离已知推理后缀（`/v1`、`/v1beta`、`/v4`、`/anthropic`、`/coding` 等），保留网关子路径前缀与端口
pub fn strip_relay_endpoint_suffixes(base_url: &str) -> Option<(String, String)> {
    let parsed = parse_http_url(base_url).ok()?;
    let scheme = if parsed.is_https { "https" } else { "http" };
    let authority = format_authority(parsed.is_https, &parsed.host, parsed.port);
    let raw_path = parsed
        .path_and_query
        .split('?')
        .next()
        .unwrap_or("/")
        .trim_end_matches('/')
        .to_string();

    let mut path = raw_path;
    loop {
        let lower = path.to_ascii_lowercase();
        let mut stripped = false;
        for suf in KNOWN_ENDPOINT_SUFFIXES {
            if lower.ends_with(suf) {
                let new_len = path.len() - suf.len();
                path.truncate(new_len);
                path = path.trim_end_matches('/').to_string();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }

    let prefix = format!("{}://{}{}", scheme, authority, path);
    Some((prefix, parsed.host.to_ascii_lowercase()))
}

pub fn classify(base_url: &str) -> BalanceProvider {
    let Ok(parsed) = parse_http_url(base_url) else {
        return BalanceProvider::Denied;
    };
    let host = parsed.host.to_ascii_lowercase();
    if is_denied_host(&host) {
        return BalanceProvider::Denied;
    }

    match host.as_str() {
        "api.deepseek.com" => BalanceProvider::DeepSeek,
        "api.siliconflow.cn" => BalanceProvider::SiliconFlow { is_intl: false },
        "api.siliconflow.com" => BalanceProvider::SiliconFlow { is_intl: true },
        "api.moonshot.cn" => BalanceProvider::Moonshot { is_intl: false },
        "api.moonshot.ai" => BalanceProvider::Moonshot { is_intl: true },
        "openrouter.ai" | "api.openrouter.ai" => BalanceProvider::OpenRouter,
        _ => {
            if let Some((base_prefix, clean_host)) = strip_relay_endpoint_suffixes(base_url) {
                BalanceProvider::CustomRelay {
                    base_prefix,
                    host: clean_host,
                }
            } else {
                BalanceProvider::Denied
            }
        }
    }
}

/// 判定卡片上是否允许显示余额查询按钮（官方直连、黑名单主机、未知 Auto 模式均静默隐藏）
pub fn can_query_balance(
    base_url: &str,
    api_key: &str,
    is_official: bool,
    mode: BalanceQueryMode,
) -> bool {
    if is_official || mode == BalanceQueryMode::Disabled || api_key.trim().is_empty() {
        return false;
    }
    let Ok(parsed) = parse_http_url(base_url) else {
        return false;
    };
    if !parsed.is_https && !is_loopback_host(&parsed.host) {
        return false;
    }
    match classify(base_url) {
        BalanceProvider::Denied => false,
        BalanceProvider::CustomRelay { .. } => mode == BalanceQueryMode::Relay,
        BalanceProvider::DeepSeek
        | BalanceProvider::SiliconFlow { .. }
        | BalanceProvider::Moonshot { .. }
        | BalanceProvider::OpenRouter => true,
    }
}

/// 生成与 profile/endpoint 解耦的内存缓存键（norm_root + mode + key FNV-1a 哈希，不含明文 Key）
pub fn balance_cache_key(base_url: &str, api_key: &str, mode: BalanceQueryMode) -> String {
    let root = match classify(base_url) {
        BalanceProvider::DeepSeek => "https://api.deepseek.com".to_string(),
        BalanceProvider::SiliconFlow { is_intl } => {
            if is_intl {
                "https://api.siliconflow.com".to_string()
            } else {
                "https://api.siliconflow.cn".to_string()
            }
        }
        BalanceProvider::Moonshot { is_intl } => {
            if is_intl {
                "https://api.moonshot.ai".to_string()
            } else {
                "https://api.moonshot.cn".to_string()
            }
        }
        BalanceProvider::OpenRouter => "https://openrouter.ai".to_string(),
        BalanceProvider::CustomRelay { base_prefix, .. } => base_prefix,
        BalanceProvider::Denied => base_url.trim().to_ascii_lowercase(),
    };
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in api_key.trim().as_bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let mode_tag = match mode {
        BalanceQueryMode::Auto => "auto",
        BalanceQueryMode::Relay => "relay",
        BalanceQueryMode::Disabled => "off",
    };
    format!("{}|{}|{:016x}", root, mode_tag, hash)
}

pub fn extract_host_key(base_url: &str) -> String {
    parse_http_url(base_url)
        .map(|p| p.host.to_ascii_lowercase())
        .unwrap_or_else(|_| "unknown".to_string())
}

fn json_f64(val: Option<&Value>) -> Option<f64> {
    let v = val?;
    if let Some(n) = v.as_f64() {
        Some(n)
    } else if let Some(s) = v.as_str() {
        s.trim().parse::<f64>().ok()
    } else {
        None
    }
}

fn json_i64(val: Option<&Value>) -> Option<i64> {
    let v = val?;
    if let Some(n) = v.as_i64() {
        Some(n)
    } else if let Some(n) = v.as_f64() {
        Some(n as i64)
    } else if let Some(s) = v.as_str() {
        s.trim().parse::<i64>().ok()
    } else {
        None
    }
}

fn is_likely_html(resp: &HttpRawResponse) -> bool {
    let ct = resp.content_type.to_ascii_lowercase();
    if ct.contains("text/html") || ct.contains("application/xhtml") {
        return true;
    }
    let s = String::from_utf8_lossy(&resp.body);
    let trimmed = s.trim_start();
    trimmed.starts_with("<!DOCTYPE")
        || trimmed.starts_with("<!doctype")
        || trimmed.starts_with("<html")
        || trimmed.starts_with("<HTML")
}

fn parse_json_object(resp: &HttpRawResponse) -> Option<Value> {
    if is_likely_html(resp) {
        return None;
    }
    let v: Value = serde_json::from_slice(&resp.body).ok()?;
    if v.is_object() { Some(v) } else { None }
}

/// 从可识别的 JSON 错误码中判断认证/权限/限流分类
fn classify_json_error(resp: &HttpRawResponse) -> Option<BalanceOutcome> {
    let v = parse_json_object(resp)?;
    let err_obj = v.get("error").unwrap_or(&v);
    let code_str = err_obj
        .get("code")
        .and_then(|c| c.as_str())
        .or_else(|| v.get("code").and_then(|c| c.as_str()))
        .or_else(|| err_obj.get("type").and_then(|c| c.as_str()))
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();

    match code_str.as_str() {
        "INVALID_API_KEY" | "API_KEY_DISABLED" | "USER_INACTIVE" | "USER_NOT_FOUND"
        | "AUTHENTICATION_ERROR" | "INVALID_TOKEN" => {
            return Some(BalanceOutcome::AuthFailed(format!("鉴权失败 ({})", code_str)));
        }
        "ACCESS_DENIED" | "GROUP_NOT_ALLOWED" | "IP_NOT_ALLOWED" => {
            return Some(BalanceOutcome::PermissionDenied(format!(
                "权限受限 ({})",
                code_str
            )));
        }
        "INVALID_AUTH_RATE_LIMITED" | "RATE_LIMIT_EXCEEDED" => {
            return Some(BalanceOutcome::RateLimited(format!("请求过于频繁 ({})", code_str)));
        }
        _ => {}
    }

    if resp.status == 401
        && (v.get("error").is_some() || v.get("message").is_some() || v.get("detail").is_some())
    {
        return Some(BalanceOutcome::AuthFailed("API Key 认证失败 (401)".to_string()));
    }
    if resp.status == 403 && (v.get("error").is_some() || v.get("code").is_some()) {
        return Some(BalanceOutcome::PermissionDenied(
            "权限不足或分组受限 (403)".to_string(),
        ));
    }
    None
}

pub fn parse_deepseek_balance(body: &[u8], now_ts: i64) -> Result<BalanceOutcome, String> {
    let v: Value = serde_json::from_slice(body).map_err(|_| "DeepSeek 响应非有效 JSON".to_string())?;
    let is_avail = v.get("is_available").and_then(|b| b.as_bool()).unwrap_or(true);
    let infos = v
        .get("balance_infos")
        .and_then(|a| a.as_array())
        .ok_or_else(|| "缺少 balance_infos 字段".to_string())?;
    if infos.is_empty() {
        return Ok(BalanceOutcome::Available {
            display: BalanceDisplayKind::Wallet {
                remaining: 0.0,
                currency: "CNY".to_string(),
                detail_lines: vec!["账户无可用余额明细".to_string()],
            },
            warning_status: if is_avail { None } else { Some("不可用".to_string()) },
            fetched_at: now_ts,
            detected_relay: None,
        });
    }

    let primary = infos
        .iter()
        .find(|item| item.get("currency").and_then(|c| c.as_str()) == Some("CNY"))
        .unwrap_or(&infos[0]);
    let currency = primary
        .get("currency")
        .and_then(|c| c.as_str())
        .unwrap_or("CNY")
        .to_string();
    let total = json_f64(primary.get("total_balance")).unwrap_or(0.0);

    let mut details = Vec::new();
    for info in infos {
        let cur = info.get("currency").and_then(|c| c.as_str()).unwrap_or("CNY");
        let tot = json_f64(info.get("total_balance")).unwrap_or(0.0);
        let granted = json_f64(info.get("granted_balance")).unwrap_or(0.0);
        let topped = json_f64(info.get("topped_up_balance")).unwrap_or(0.0);
        details.push(format!(
            "{}: {:.2} (充值 {:.2} / 赠送 {:.2})",
            cur, tot, topped, granted
        ));
    }

    Ok(BalanceOutcome::Available {
        display: BalanceDisplayKind::Wallet {
            remaining: total,
            currency,
            detail_lines: details,
        },
        warning_status: if is_avail {
            None
        } else {
            Some("余额不足".to_string())
        },
        fetched_at: now_ts,
        detected_relay: None,
    })
}

pub fn parse_siliconflow_balance(
    body: &[u8],
    is_intl: bool,
    now_ts: i64,
) -> Result<BalanceOutcome, String> {
    let v: Value =
        serde_json::from_slice(body).map_err(|_| "SiliconFlow 响应非有效 JSON".to_string())?;
    let data = v
        .get("data")
        .and_then(|d| d.as_object())
        .ok_or_else(|| "SiliconFlow 响应缺少 data 对象".to_string())?;
    let total = json_f64(data.get("totalBalance"))
        .or_else(|| json_f64(data.get("balance")))
        .ok_or_else(|| "SiliconFlow 响应缺少 totalBalance 字段".to_string())?;
    let charge = json_f64(data.get("chargeBalance")).unwrap_or(0.0);
    let gift = json_f64(data.get("balance")).unwrap_or(0.0);
    let currency = if is_intl { "USD" } else { "CNY" }.to_string();
    let status_warn = data
        .get("status")
        .and_then(|s| s.as_str())
        .filter(|s| !s.eq_ignore_ascii_case("normal"))
        .map(|s| format!("状态: {}", s));

    Ok(BalanceOutcome::Available {
        display: BalanceDisplayKind::Wallet {
            remaining: total,
            currency: currency.clone(),
            detail_lines: vec![
                format!("总余额: {:.2} {}", total, currency),
                format!("充值余额: {:.2} / 赠送余额: {:.2}", charge, gift),
            ],
        },
        warning_status: status_warn,
        fetched_at: now_ts,
        detected_relay: None,
    })
}

pub fn parse_moonshot_balance(
    body: &[u8],
    is_intl: bool,
    now_ts: i64,
) -> Result<BalanceOutcome, String> {
    let v: Value = serde_json::from_slice(body).map_err(|_| "Moonshot 响应非有效 JSON".to_string())?;
    let data = v
        .get("data")
        .and_then(|d| d.as_object())
        .ok_or_else(|| "Moonshot 响应缺少 data 对象".to_string())?;
    let avail = json_f64(data.get("available_balance"))
        .ok_or_else(|| "Moonshot 响应缺少 available_balance".to_string())?;
    let cash = json_f64(data.get("cash_balance")).unwrap_or(0.0);
    let voucher = json_f64(data.get("voucher_balance")).unwrap_or(0.0);
    let currency = if is_intl { "USD" } else { "CNY" }.to_string();

    Ok(BalanceOutcome::Available {
        display: BalanceDisplayKind::Wallet {
            remaining: avail,
            currency: currency.clone(),
            detail_lines: vec![
                format!("可用余额: {:.2} {}", avail, currency),
                format!("现金: {:.2} / 代金券: {:.2}", cash, voucher),
            ],
        },
        warning_status: if avail <= 0.0 {
            Some("已欠费或耗尽".to_string())
        } else {
            None
        },
        fetched_at: now_ts,
        detected_relay: None,
    })
}

pub fn parse_openrouter_key(body: &[u8], now_ts: i64) -> Result<BalanceOutcome, String> {
    let v: Value =
        serde_json::from_slice(body).map_err(|_| "OpenRouter 响应非有效 JSON".to_string())?;
    let data = v
        .get("data")
        .and_then(|d| d.as_object())
        .ok_or_else(|| "OpenRouter 响应缺少 data 对象".to_string())?;
    let limit = json_f64(data.get("limit"));
    let remaining = json_f64(data.get("limit_remaining"));
    let used = json_f64(data.get("usage"));
    let disabled = data.get("disabled").and_then(|b| b.as_bool()).unwrap_or(false);
    let reset = data
        .get("limit_reset")
        .and_then(|s| s.as_str())
        .map(str::to_string);

    let mut details = Vec::new();
    if let Some(u) = used {
        details.push(format!("累计已用: ${:.4}", u));
    }
    if let Some(d) = json_f64(data.get("usage_daily")) {
        details.push(format!(
            "今日: ${:.4} | 本周: ${:.4} | 本月: ${:.4}",
            d,
            json_f64(data.get("usage_weekly")).unwrap_or(0.0),
            json_f64(data.get("usage_monthly")).unwrap_or(0.0)
        ));
    }
    if let Some(r) = &reset {
        details.push(format!("限额周期: {}", r));
    }

    let is_unlimited = limit.is_none();
    Ok(BalanceOutcome::Available {
        display: BalanceDisplayKind::Quota {
            remaining,
            used,
            limit,
            unit_label: "USD".to_string(),
            is_unlimited,
            detail_lines: details,
        },
        warning_status: if disabled {
            Some("Key 已停用".to_string())
        } else {
            None
        },
        fetched_at: now_ts,
        detected_relay: None,
    })
}

fn format_unix_ts(ts: i64) -> String {
    use chrono::{Local, TimeZone};
    let secs = if ts > 10_000_000_000 { ts / 1000 } else { ts };
    Local
        .timestamp_opt(secs, 0)
        .single()
        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| secs.to_string())
}

fn check_iso_or_unix_expired(val: Option<&Value>, now_ts: i64) -> (bool, Option<String>) {
    let Some(v) = val.filter(|x| !x.is_null()) else {
        return (false, None);
    };
    if let Some(n) = v.as_i64() {
        if n <= 0 {
            return (false, None);
        }
        let secs = if n > 10_000_000_000 { n / 1000 } else { n };
        return (secs <= now_ts, Some(format_unix_ts(secs)));
    }
    if let Some(s) = v.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return (false, None);
        }
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
            let secs = dt.timestamp();
            return (
                secs <= now_ts,
                Some(
                    dt.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M")
                        .to_string(),
                ),
            );
        }
        return (false, Some(trimmed.to_string()));
    }
    (false, None)
}

/// 解析 Sub2API `/v1/usage` 响应（按 mode / 字段形态区分为钱包、限额、订阅分组、仅速率限制）
pub fn parse_sub2api_usage(
    resp: &HttpRawResponse,
    host: &str,
    now_ts: i64,
) -> Option<BalanceOutcome> {
    let v = parse_json_object(resp)?;
    let has_fingerprint = v.get("isValid").is_some()
        && (v.get("mode").is_some()
            || v.get("subscription").is_some()
            || v.get("quota").is_some()
            || v.get("balance").is_some()
            || v.get("rate_limits").is_some());
    if !has_fingerprint {
        return None;
    }

    let is_valid = v.get("isValid").and_then(|b| b.as_bool()).unwrap_or(true);
    let status_str = v
        .get("status")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .unwrap_or("");
    let (expired, expires_disp) = check_iso_or_unix_expired(
        v.get("expires_at").or_else(|| v.get("expiresAt")),
        now_ts,
    );
    let mut warn = if !is_valid {
        Some("Key 无效".to_string())
    } else if expired {
        Some("已过期".to_string())
    } else if !status_str.is_empty()
        && !status_str.eq_ignore_ascii_case("active")
        && !status_str.eq_ignore_ascii_case("normal")
        && !status_str.eq_ignore_ascii_case("valid")
    {
        Some(format!("状态: {}", status_str))
    } else {
        None
    };

    let relay_mark = Some((host.to_string(), RelaySiteKind::Sub2Api));
    let plan_name = v
        .get("planName")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Sub2API")
        .to_string();
    let unit = v
        .get("unit")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("USD")
        .to_string();
    let remaining_top = json_f64(v.get("remaining"));
    let is_unlimited = remaining_top.is_some_and(|r| (r + 1.0).abs() < 1e-6);

    // 1) 订阅分组形态 (有 subscription 块或 mode == "subscription")
    let mode_str = v.get("mode").and_then(|s| s.as_str()).unwrap_or("");
    if v.get("subscription").is_some() || mode_str.eq_ignore_ascii_case("subscription") {
        let mut windows = Vec::new();
        let mut details = vec![format!("套餐: {}", plan_name)];
        if let Some(sub) = v.get("subscription").and_then(|s| s.as_object()) {
            for (lbl, used_k, lim_k) in [
                ("日", "daily_usage_usd", "daily_limit_usd"),
                ("周", "weekly_usage_usd", "weekly_limit_usd"),
                ("月", "monthly_usage_usd", "monthly_limit_usd"),
            ] {
                if let Some(lim) = json_f64(sub.get(lim_k)).filter(|&x| x > 0.0) {
                    let used = json_f64(sub.get(used_k)).unwrap_or(0.0).max(0.0);
                    details.push(format!("{}: ${:.2} / ${:.2}", lbl, used, lim));
                    windows.push(BalanceWindow {
                        label: lbl.to_string(),
                        used,
                        limit: lim,
                        reset_at: None,
                    });
                }
            }
            if warn.is_none()
                && windows.iter().any(|w| w.used >= w.limit)
            {
                warn = Some("窗口额度已用尽".to_string());
            }
        }
        if let Some(exp) = &expires_disp {
            details.push(format!("到期时间: {}", exp));
        }
        return Some(BalanceOutcome::Available {
            display: BalanceDisplayKind::Subscription {
                plan_name,
                windows,
                is_unlimited,
                expires_at: expires_disp,
                detail_lines: details,
            },
            warning_status: warn,
            fetched_at: now_ts,
            detected_relay: relay_mark,
        });
    }

    // 2) 钱包余额形态 (有 balance 字段)
    if let Some(bal) = json_f64(v.get("balance")) {
        let mut details = vec![format!("钱包余额: {:.2} {}", bal, unit)];
        if let Some(exp) = &expires_disp {
            details.push(format!("到期时间: {}", exp));
        }
        return Some(BalanceOutcome::Available {
            display: BalanceDisplayKind::Wallet {
                remaining: bal,
                currency: unit,
                detail_lines: details,
            },
            warning_status: warn,
            fetched_at: now_ts,
            detected_relay: relay_mark,
        });
    }

    // 3) Key 总额度形态 (有 quota 对象)
    if let Some(quota) = v.get("quota").and_then(|q| q.as_object()) {
        let used = json_f64(quota.get("used"));
        let limit = json_f64(quota.get("limit"));
        let rem = match (limit, used) {
            (Some(l), Some(u)) => Some((l - u).max(0.0)),
            _ => remaining_top.filter(|&r| r >= 0.0),
        };
        let mut details = Vec::new();
        if let (Some(u), Some(l)) = (used, limit) {
            details.push(format!("Key 额度: ${:.2} / ${:.2}", u, l));
        } else if is_unlimited {
            details.push("Key 额度: 无限制".to_string());
        }
        if let Some(exp) = &expires_disp {
            details.push(format!("到期时间: {}", exp));
        }
        return Some(BalanceOutcome::Available {
            display: BalanceDisplayKind::Quota {
                remaining: rem,
                used,
                limit,
                unit_label: unit,
                is_unlimited,
                detail_lines: details,
            },
            warning_status: warn,
            fetched_at: now_ts,
            detected_relay: relay_mark,
        });
    }

    // 4) 仅速率限制形态 (有 rate_limits 数组)
    if let Some(rls) = v.get("rate_limits").and_then(|a| a.as_array())
        && !rls.is_empty()
    {
        let mut windows = Vec::new();
        let mut details = Vec::new();
        for rl in rls {
            let lbl = rl
                .get("window")
                .or_else(|| rl.get("label"))
                .and_then(|s| s.as_str())
                .unwrap_or("限流")
                .to_string();
            let used = json_f64(rl.get("used").or_else(|| rl.get("usage"))).unwrap_or(0.0);
            let limit = json_f64(rl.get("limit")).unwrap_or(0.0);
            let reset_at = rl
                .get("reset_at")
                .and_then(|s| s.as_str())
                .map(str::to_string);
            if limit > 0.0 {
                let mut line = format!("{}: {:.2} / {:.2}", lbl, used, limit);
                if let Some(rs) = &reset_at {
                    line.push_str(&format!(" (重置: {})", rs));
                }
                details.push(line);
                windows.push(BalanceWindow {
                    label: lbl,
                    used,
                    limit,
                    reset_at,
                });
            }
        }
        return Some(BalanceOutcome::Available {
            display: BalanceDisplayKind::RateLimits {
                windows,
                detail_lines: details,
            },
            warning_status: warn,
            fetched_at: now_ts,
            detected_relay: relay_mark,
        });
    }

    // 兜底：有 remaining 数字
    if let Some(rem) = remaining_top {
        return Some(BalanceOutcome::Available {
            display: BalanceDisplayKind::Quota {
                remaining: if is_unlimited { None } else { Some(rem) },
                used: None,
                limit: None,
                unit_label: unit,
                is_unlimited,
                detail_lines: vec![format!("套餐: {}", plan_name)],
            },
            warning_status: warn,
            fetched_at: now_ts,
            detected_relay: relay_mark,
        });
    }
    None
}

/// 解析 New API `GET /api/usage/token`
pub fn parse_newapi_token_usage(
    resp: &HttpRawResponse,
    host: &str,
    now_ts: i64,
) -> Option<BalanceOutcome> {
    let v = parse_json_object(resp)?;
    let data = v.get("data").and_then(|d| d.as_object())?;
    let obj_type = data.get("object").and_then(|o| o.as_str()).unwrap_or("");
    if obj_type != "token_usage" {
        return None;
    }

    let unlimited = data
        .get("unlimited_quota")
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    let avail = json_f64(data.get("total_available")).unwrap_or(0.0).max(0.0);
    let used = json_f64(data.get("total_used")).unwrap_or(0.0).max(0.0);
    let granted = json_f64(data.get("total_granted")).unwrap_or(avail + used);
    let (expired, exp_disp) = check_iso_or_unix_expired(data.get("expires_at"), now_ts);

    let mut details = vec![
        format!("原始额度可用: {:.0} / 已用: {:.0}", avail, used),
        format!("按 500,000=$1 默认倍率参考: 约 ${:.2}", avail / 500_000.0),
    ];
    if let Some(exp) = exp_disp {
        details.push(format!("过期时间: {}", exp));
    }

    Some(BalanceOutcome::Available {
        display: BalanceDisplayKind::Quota {
            remaining: if unlimited { None } else { Some(avail) },
            used: Some(used),
            limit: if unlimited { None } else { Some(granted) },
            unit_label: "Quota".to_string(),
            is_unlimited: unlimited,
            detail_lines: details,
        },
        warning_status: if expired {
            Some("令牌已过期".to_string())
        } else {
            None
        },
        fetched_at: now_ts,
        detected_relay: Some((host.to_string(), RelaySiteKind::NewApiToken)),
    })
}

/// 解析 Billing `subscription`：检查 HTTP 200 下 `error` 键、`object` 指纹与 `100000000` 无限哨兵值
pub fn parse_billing_subscription(resp: &HttpRawResponse) -> Result<(f64, bool, bool), ()> {
    let Some(v) = parse_json_object(resp) else {
        return Err(());
    };
    if v.get("error").is_some_and(|e| !e.is_null()) {
        return Err(());
    }
    let has_sub_obj = v
        .get("object")
        .and_then(|s| s.as_str())
        .is_some_and(|s| s == "billing_subscription");
    let Some(hard_limit) = json_f64(v.get("hard_limit_usd")) else {
        return Err(());
    };
    if !has_sub_obj && v.get("has_payment_method").is_none() && v.get("access_until").is_none() {
        return Err(());
    }
    let is_unlimited = hard_limit >= 99_999_999.0;
    let access_until = json_i64(v.get("access_until")).unwrap_or(0);
    let expired = access_until > 0 && access_until <= chrono::Utc::now().timestamp();
    Ok((hard_limit, is_unlimited, expired))
}

pub fn parse_billing_usage(resp: &HttpRawResponse) -> Option<f64> {
    let v = parse_json_object(resp)?;
    if v.get("error").is_some_and(|e| !e.is_null()) {
        return None;
    }
    json_f64(v.get("total_usage")).map(|cents| cents / 100.0)
}

fn check_stop_error(resp: &HttpRawResponse) -> Option<BalanceOutcome> {
    if resp.status == 429 {
        return Some(BalanceOutcome::RateLimited("请求过于频繁 (429)".to_string()));
    }
    if resp.status == 401 || resp.status == 403 {
        return classify_json_error(resp);
    }
    None
}

/// 按规范执行余额查询（绝不追踪重定向、绝不向黑名单或非本机明文 HTTP 发请求）
pub fn fetch_balance(
    base_url: &str,
    api_key: &str,
    is_official: bool,
    mode: BalanceQueryMode,
    known_relay: Option<RelaySiteKind>,
) -> BalanceOutcome {
    let now_ts = chrono::Utc::now().timestamp();
    if is_official || mode == BalanceQueryMode::Disabled || api_key.trim().is_empty() {
        return BalanceOutcome::Unsupported("当前渠道未开启或不支持余额查询".to_string());
    }
    let Ok(parsed) = parse_http_url(base_url) else {
        return BalanceOutcome::Unsupported("无效的 Base URL".to_string());
    };
    if !parsed.is_https && !is_loopback_host(&parsed.host) {
        return BalanceOutcome::Unsupported("拒绝向非本机明文 HTTP 发送凭证".to_string());
    }

    let provider = classify(base_url);
    let auth_val = format!("Bearer {}", api_key.trim());
    let headers = [("Authorization", auth_val.as_str()), ("Accept", "application/json")];

    match provider {
        BalanceProvider::Denied => {
            BalanceOutcome::Unsupported("官方直连或黑名单主机不支持公开余额查询".to_string())
        }
        BalanceProvider::DeepSeek => {
            match get_response_no_redirect(
                "https://api.deepseek.com/user/balance",
                &headers,
                BALANCE_TIMEOUT_SECS,
                MAX_BALANCE_RESPONSE_BYTES,
            ) {
                Ok(resp) => {
                    if let Some(err) = check_stop_error(&resp) {
                        return err;
                    }
                    if !(200..300).contains(&resp.status) {
                        return BalanceOutcome::Unsupported(format!("HTTP {}", resp.status));
                    }
                    parse_deepseek_balance(&resp.body, now_ts)
                        .unwrap_or_else(BalanceOutcome::Unsupported)
                }
                Err(e) => BalanceOutcome::NetworkError(e),
            }
        }
        BalanceProvider::SiliconFlow { is_intl } => {
            let url = if is_intl {
                "https://api.siliconflow.com/v1/user/info"
            } else {
                "https://api.siliconflow.cn/v1/user/info"
            };
            match get_response_no_redirect(
                url,
                &headers,
                BALANCE_TIMEOUT_SECS,
                MAX_BALANCE_RESPONSE_BYTES,
            ) {
                Ok(resp) => {
                    if let Some(err) = check_stop_error(&resp) {
                        return err;
                    }
                    if !(200..300).contains(&resp.status) {
                        return BalanceOutcome::Unsupported(format!("HTTP {}", resp.status));
                    }
                    parse_siliconflow_balance(&resp.body, is_intl, now_ts)
                        .unwrap_or_else(BalanceOutcome::Unsupported)
                }
                Err(e) => BalanceOutcome::NetworkError(e),
            }
        }
        BalanceProvider::Moonshot { is_intl } => {
            let url = if is_intl {
                "https://api.moonshot.ai/v1/users/me/balance"
            } else {
                "https://api.moonshot.cn/v1/users/me/balance"
            };
            match get_response_no_redirect(
                url,
                &headers,
                BALANCE_TIMEOUT_SECS,
                MAX_BALANCE_RESPONSE_BYTES,
            ) {
                Ok(resp) => {
                    if let Some(err) = check_stop_error(&resp) {
                        return err;
                    }
                    if !(200..300).contains(&resp.status) {
                        return BalanceOutcome::Unsupported(format!("HTTP {}", resp.status));
                    }
                    parse_moonshot_balance(&resp.body, is_intl, now_ts)
                        .unwrap_or_else(BalanceOutcome::Unsupported)
                }
                Err(e) => BalanceOutcome::NetworkError(e),
            }
        }
        BalanceProvider::OpenRouter => {
            match get_response_no_redirect(
                "https://openrouter.ai/api/v1/key",
                &headers,
                BALANCE_TIMEOUT_SECS,
                MAX_BALANCE_RESPONSE_BYTES,
            ) {
                Ok(resp) => {
                    if let Some(err) = check_stop_error(&resp) {
                        return err;
                    }
                    if !(200..300).contains(&resp.status) {
                        return BalanceOutcome::Unsupported(format!("HTTP {}", resp.status));
                    }
                    parse_openrouter_key(&resp.body, now_ts)
                        .unwrap_or_else(BalanceOutcome::Unsupported)
                }
                Err(e) => BalanceOutcome::NetworkError(e),
            }
        }
        BalanceProvider::CustomRelay { base_prefix, host } => {
            if mode != BalanceQueryMode::Relay {
                return BalanceOutcome::Unsupported(
                    "未知域名默认不自动探测，请将余额模式设为「中转站」".to_string(),
                );
            }
            fetch_custom_relay(&base_prefix, &host, &headers, known_relay, now_ts)
        }
    }
}

fn fetch_custom_relay(
    base_prefix: &str,
    host: &str,
    headers: &[(&str, &str)],
    known_relay: Option<RelaySiteKind>,
    now_ts: i64,
) -> BalanceOutcome {
    let mut order = match known_relay {
        Some(RelaySiteKind::Sub2Api) => {
            vec![RelaySiteKind::Sub2Api, RelaySiteKind::NewApiToken, RelaySiteKind::Billing]
        }
        Some(RelaySiteKind::NewApiToken) => {
            vec![RelaySiteKind::NewApiToken, RelaySiteKind::Sub2Api, RelaySiteKind::Billing]
        }
        Some(RelaySiteKind::Billing) => {
            vec![RelaySiteKind::Billing, RelaySiteKind::Sub2Api, RelaySiteKind::NewApiToken]
        }
        None => {
            vec![RelaySiteKind::Sub2Api, RelaySiteKind::NewApiToken, RelaySiteKind::Billing]
        }
    };
    if known_relay.is_some() {
        // 已记住站点类型时只发对应协议，除非失败需要回退，这里保持最多尝试其余两种（总计 <=4 请求）
        order.truncate(3);
    }

    let mut auth_statuses = 0usize;
    let mut tried = 0usize;

    for kind in order {
        match kind {
            RelaySiteKind::Sub2Api => {
                tried += 1;
                let url = format!("{}/v1/usage", base_prefix);
                match get_response_no_redirect(
                    &url,
                    headers,
                    BALANCE_TIMEOUT_SECS,
                    MAX_BALANCE_RESPONSE_BYTES,
                ) {
                    Ok(resp) => {
                        if let Some(stop) = check_stop_error(&resp) {
                            return stop;
                        }
                        if resp.status == 401 || resp.status == 403 {
                            auth_statuses += 1;
                            continue;
                        }
                        if (200..300).contains(&resp.status)
                            && let Some(out) = parse_sub2api_usage(&resp, host, now_ts)
                        {
                            return out;
                        }
                    }
                    Err(e) => return BalanceOutcome::NetworkError(e),
                }
            }
            RelaySiteKind::NewApiToken => {
                tried += 1;
                let url = format!("{}/api/usage/token", base_prefix);
                match get_response_no_redirect(
                    &url,
                    headers,
                    BALANCE_TIMEOUT_SECS,
                    MAX_BALANCE_RESPONSE_BYTES,
                ) {
                    Ok(resp) => {
                        if let Some(stop) = check_stop_error(&resp) {
                            return stop;
                        }
                        if resp.status == 401 || resp.status == 403 {
                            auth_statuses += 1;
                            continue;
                        }
                        if (200..300).contains(&resp.status)
                            && let Some(out) = parse_newapi_token_usage(&resp, host, now_ts)
                        {
                            return out;
                        }
                    }
                    Err(e) => return BalanceOutcome::NetworkError(e),
                }
            }
            RelaySiteKind::Billing => {
                tried += 1;
                let sub_url = format!("{}/v1/dashboard/billing/subscription", base_prefix);
                match get_response_no_redirect(
                    &sub_url,
                    headers,
                    BALANCE_TIMEOUT_SECS,
                    MAX_BALANCE_RESPONSE_BYTES,
                ) {
                    Ok(resp) => {
                        if let Some(stop) = check_stop_error(&resp) {
                            return stop;
                        }
                        if resp.status == 401 || resp.status == 403 {
                            auth_statuses += 1;
                            continue;
                        }
                        if (200..300).contains(&resp.status)
                            && let Ok((hard_limit, is_unlimited, expired)) =
                                parse_billing_subscription(&resp)
                        {
                            if is_unlimited {
                                return BalanceOutcome::Available {
                                    display: BalanceDisplayKind::Quota {
                                        remaining: None,
                                        used: None,
                                        limit: None,
                                        unit_label: "额度".to_string(),
                                        is_unlimited: true,
                                        detail_lines: vec!["无限额度令牌".to_string()],
                                    },
                                    warning_status: if expired {
                                        Some("令牌已过期".to_string())
                                    } else {
                                        None
                                    },
                                    fetched_at: now_ts,
                                    detected_relay: Some((
                                        host.to_string(),
                                        RelaySiteKind::Billing,
                                    )),
                                };
                            }
                            let usage_url = format!("{}/v1/dashboard/billing/usage", base_prefix);
                            let used_opt = get_response_no_redirect(
                                &usage_url,
                                headers,
                                BALANCE_TIMEOUT_SECS,
                                MAX_BALANCE_RESPONSE_BYTES,
                            )
                            .ok()
                            .filter(|u_resp| (200..300).contains(&u_resp.status))
                            .and_then(|u_resp| parse_billing_usage(&u_resp));
                            let remaining = used_opt.map(|u| (hard_limit - u).max(0.0));
                            let mut details = vec![format!("总额度: {:.2}", hard_limit)];
                            if let Some(u) = used_opt {
                                details.push(format!("已用额度: {:.2}", u));
                            }
                            return BalanceOutcome::Available {
                                display: BalanceDisplayKind::Quota {
                                    remaining,
                                    used: used_opt,
                                    limit: Some(hard_limit),
                                    unit_label: "额度".to_string(),
                                    is_unlimited: false,
                                    detail_lines: details,
                                },
                                warning_status: if expired {
                                    Some("令牌已过期".to_string())
                                } else {
                                    None
                                },
                                fetched_at: now_ts,
                                detected_relay: Some((host.to_string(), RelaySiteKind::Billing)),
                            };
                        }
                    }
                    Err(e) => return BalanceOutcome::NetworkError(e),
                }
            }
        }
    }

    if tried > 0 && auth_statuses == tried {
        BalanceOutcome::AuthFailed("API Key 认证失败或无余额查询权限".to_string())
    } else {
        BalanceOutcome::Unsupported("站点未公开兼容的余额接口".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_resp(status: u16, ct: &str, body: &str) -> HttpRawResponse {
        HttpRawResponse {
            status,
            content_type: ct.to_string(),
            body: body.as_bytes().to_vec(),
        }
    }

    #[test]
    fn test_classify_denylist_known_and_relay_prefix() {
        // 拒绝名单精确与后缀匹配，且不误杀含子串的自建中转
        assert_eq!(classify("https://api.openai.com/v1"), BalanceProvider::Denied);
        assert_eq!(classify("https://myres.openai.azure.com/openai"), BalanceProvider::Denied);
        assert_eq!(classify("https://api.anthropic.com"), BalanceProvider::Denied);
        assert_eq!(classify("https://api.kimi.com/coding/v1"), BalanceProvider::Denied);
        assert_eq!(classify("https://open.bigmodel.cn/api/paas/v4"), BalanceProvider::Denied);
        assert_eq!(classify("https://dashscope.aliyuncs.com/compatible-mode/v1"), BalanceProvider::Denied);

        assert_eq!(classify("https://api.deepseek.com/anthropic"), BalanceProvider::DeepSeek);
        assert_eq!(
            classify("https://api.siliconflow.cn/v1"),
            BalanceProvider::SiliconFlow { is_intl: false }
        );
        assert_eq!(
            classify("https://api.moonshot.ai/v1"),
            BalanceProvider::Moonshot { is_intl: true }
        );
        assert_eq!(classify("https://openrouter.ai/api/v1"), BalanceProvider::OpenRouter);

        // 自定义子路径保留前缀与端口，不误杀含 openai 子串的域名
        assert_eq!(
            classify("https://my-openai-relay.example.com:8443/oneapi/v1/"),
            BalanceProvider::CustomRelay {
                base_prefix: "https://my-openai-relay.example.com:8443/oneapi".to_string(),
                host: "my-openai-relay.example.com".to_string(),
            }
        );

        // 未知域名在 Auto 模式下不可查询，Relay 模式下可查询；非本机 HTTP 拒绝
        assert!(!can_query_balance("https://relay.example.com/v1", "sk-1", false, BalanceQueryMode::Auto));
        assert!(can_query_balance("https://relay.example.com/v1", "sk-1", false, BalanceQueryMode::Relay));
        assert!(!can_query_balance("http://relay.example.com/v1", "sk-1", false, BalanceQueryMode::Relay));
        assert!(can_query_balance("http://127.0.0.1:3000/v1", "sk-1", false, BalanceQueryMode::Relay));
        assert!(!can_query_balance("https://api.deepseek.com/v1", "sk-1", true, BalanceQueryMode::Auto));
    }

    #[test]
    fn test_parse_official_platforms() {
        let now = 1_760_000_000i64;
        // DeepSeek
        let ds_body = br#"{"is_available":true,"balance_infos":[{"currency":"USD","total_balance":"1.50","granted_balance":"0","topped_up_balance":"1.50"},{"currency":"CNY","total_balance":"110.00","granted_balance":"10.00","topped_up_balance":"100.00"}]}"#;
        let ds = parse_deepseek_balance(ds_body, now).unwrap();
        match ds {
            BalanceOutcome::Available {
                display: BalanceDisplayKind::Wallet { remaining, currency, .. },
                ..
            } => {
                assert_eq!(currency, "CNY");
                assert!((remaining - 110.0).abs() < 1e-6);
            }
            other => panic!("unexpected: {:?}", other),
        }

        // SiliconFlow
        let sf_body = br#"{"code":20000,"data":{"balance":"0.88","chargeBalance":"88.00","totalBalance":"88.88","status":"normal"}}"#;
        let sf = parse_siliconflow_balance(sf_body, false, now).unwrap();
        match sf {
            BalanceOutcome::Available {
                display: BalanceDisplayKind::Wallet { remaining, currency, .. },
                ..
            } => {
                assert_eq!(currency, "CNY");
                assert!((remaining - 88.88).abs() < 1e-6);
            }
            other => panic!("unexpected: {:?}", other),
        }

        // Moonshot <= 0
        let ms_body = br#"{"data":{"available_balance":-1.25,"cash_balance":-1.25,"voucher_balance":0}}"#;
        let ms = parse_moonshot_balance(ms_body, false, now).unwrap();
        match ms {
            BalanceOutcome::Available { warning_status, .. } => {
                assert!(warning_status.is_some());
            }
            other => panic!("unexpected: {:?}", other),
        }

        // OpenRouter limit=null vs finite
        let or_unlim = br#"{"data":{"limit":null,"limit_remaining":null,"usage":12.34,"disabled":true}}"#;
        let or_res = parse_openrouter_key(or_unlim, now).unwrap();
        match or_res {
            BalanceOutcome::Available {
                display: BalanceDisplayKind::Quota { is_unlimited, used, .. },
                warning_status,
                ..
            } => {
                assert!(is_unlimited);
                assert!((used.unwrap() - 12.34).abs() < 1e-6);
                assert!(warning_status.is_some());
            }
            other => panic!("unexpected: {:?}", other),
        }
    }

    #[test]
    fn test_parse_sub2api_four_shapes_and_expiry() {
        let now = 1_760_000_000i64;
        // 1) 订阅模式（日/周有上限、月为 null 跳过；且 isValid=true 但已过期应告警）
        let sub_resp = mk_resp(
            200,
            "application/json",
            r#"{"isValid":true,"mode":"subscription","planName":"Pro","expires_at":1750000000,"remaining":5.0,"subscription":{"daily_usage_usd":6.8,"daily_limit_usd":10.0,"weekly_usage_usd":10.0,"weekly_limit_usd":50.0,"monthly_limit_usd":null}}"#,
        );
        match parse_sub2api_usage(&sub_resp, "sub.example.com", now).unwrap() {
            BalanceOutcome::Available {
                display: BalanceDisplayKind::Subscription { plan_name, windows, .. },
                warning_status,
                ..
            } => {
                assert_eq!(plan_name, "Pro");
                assert_eq!(windows.len(), 2);
                assert_eq!(windows[0].label, "日");
                assert_eq!(warning_status.as_deref(), Some("已过期"));
            }
            other => panic!("unexpected: {:?}", other),
        }

        // 2) remaining == -1 无限额度
        let unlim_resp = mk_resp(
            200,
            "application/json",
            r#"{"isValid":true,"mode":"quota","remaining":-1,"quota":{"used":2.5}}"#,
        );
        match parse_sub2api_usage(&unlim_resp, "sub.example.com", now).unwrap() {
            BalanceOutcome::Available {
                display: BalanceDisplayKind::Quota { is_unlimited, .. },
                ..
            } => assert!(is_unlimited),
            other => panic!("unexpected: {:?}", other),
        }

        // 3) 钱包与速率限制
        let wal_resp = mk_resp(
            200,
            "application/json",
            r#"{"isValid":true,"mode":"wallet","balance":18.4,"unit":"USD"}"#,
        );
        assert!(matches!(
            parse_sub2api_usage(&wal_resp, "sub.example.com", now),
            Some(BalanceOutcome::Available {
                display: BalanceDisplayKind::Wallet { .. },
                ..
            })
        ));
    }

    #[test]
    fn test_parse_newapi_billing_and_error_classification() {
        let now = 1_760_000_000i64;
        // New API HTML fallback 必须拒绝
        let html_resp = mk_resp(200, "text/html", "<!doctype html><html></html>");
        assert!(parse_newapi_token_usage(&html_resp, "relay.test", now).is_none());

        let newapi_resp = mk_resp(
            200,
            "application/json",
            r#"{"code":true,"data":{"object":"token_usage","total_granted":1000000,"total_used":250000,"total_available":750000,"unlimited_quota":false,"expires_at":0}}"#,
        );
        match parse_newapi_token_usage(&newapi_resp, "relay.test", now).unwrap() {
            BalanceOutcome::Available {
                display: BalanceDisplayKind::Quota { remaining, limit, unit_label, .. },
                detected_relay,
                ..
            } => {
                assert_eq!(unit_label, "Quota");
                assert_eq!(remaining, Some(750000.0));
                assert_eq!(limit, Some(1000000.0));
                assert_eq!(detected_relay, Some(("relay.test".to_string(), RelaySiteKind::NewApiToken)));
            }
            other => panic!("unexpected: {:?}", other),
        }

        // Billing 哨兵 100000000 与 HTTP 200 error 键
        let sentinel = mk_resp(
            200,
            "application/json",
            r#"{"object":"billing_subscription","hard_limit_usd":100000000}"#,
        );
        assert_eq!(parse_billing_subscription(&sentinel), Ok((100000000.0, true, false)));
        let err_200 = mk_resp(200, "application/json", r#"{"error":{"message":"bad"}}"#);
        assert!(parse_billing_subscription(&err_200).is_err());

        // 错误码分类表：INVALID_API_KEY / ACCESS_DENIED / 403 HTML
        let inv_key = mk_resp(401, "application/json", r#"{"error":{"code":"INVALID_API_KEY"}}"#);
        assert!(matches!(check_stop_error(&inv_key), Some(BalanceOutcome::AuthFailed(_))));
        let denied = mk_resp(403, "application/json", r#"{"error":{"code":"ACCESS_DENIED"}}"#);
        assert!(matches!(check_stop_error(&denied), Some(BalanceOutcome::PermissionDenied(_))));
        let waf_html = mk_resp(403, "text/html", "<html>Cloudflare</html>");
        assert!(check_stop_error(&waf_html).is_none());

        // 缓存键与旧版 ProviderStore JSON 反序列化兼容
        let k1 = balance_cache_key("https://api.deepseek.com/anthropic", "sk-abc", BalanceQueryMode::Auto);
        let k2 = balance_cache_key("https://api.deepseek.com/v1/", "sk-abc", BalanceQueryMode::Auto);
        assert_eq!(k1, k2);
        assert!(!k1.contains("sk-abc"));

        let legacy_store_json = r#"{"profiles":[{"id":"p1","tool":"claude","name":"DS"}],"active_ids":{}}"#;
        let store: crate::switcher::ProviderStore = serde_json::from_str(legacy_store_json).unwrap();
        assert_eq!(store.profiles[0].balance_mode, BalanceQueryMode::Auto);
        assert!(store.relay_hosts.is_empty());
    }
}
