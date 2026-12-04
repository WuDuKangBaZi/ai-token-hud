use eframe::egui;
use egui::{Color32, RichText};

use crate::app::TokenHudApp;
use crate::i18n::{format_ago, Lang};
use crate::switcher::balance::{
    balance_cache_key, can_query_balance, classify, BalanceDisplayKind, BalanceOutcome,
    BalanceProvider, BalanceQueryMode,
};
use crate::theme::ThemeTokens;
use crate::ui::icons::{self, Icon};
use crate::ui::{pill_badge, pill_tab};

fn format_currency_val(val: f64, currency: &str) -> String {
    match currency {
        "CNY" => format!("¥{:.2}", val),
        "USD" => format!("${:.2}", val),
        _ => format!("{:.2} {}", val, currency),
    }
}

fn wallet_color(remaining: f64, currency: &str, has_warn: bool, t: &ThemeTokens) -> Color32 {
    if has_warn || remaining <= 0.0 {
        return t.danger;
    }
    match currency {
        "CNY" => {
            if remaining < 2.0 {
                t.danger
            } else if remaining < 10.0 {
                t.warning
            } else {
                t.success
            }
        }
        "USD" => {
            if remaining < 0.5 {
                t.danger
            } else if remaining < 2.0 {
                t.warning
            } else {
                t.success
            }
        }
        _ => t.success,
    }
}

fn ratio_color(ratio: f64, has_warn: bool, t: &ThemeTokens) -> Color32 {
    if has_warn || ratio >= 0.95 {
        t.danger
    } else if ratio >= 0.80 {
        t.warning
    } else {
        t.success
    }
}

fn format_compact_quota(v: f64) -> String {
    if v >= 1_000_000.0 {
        format!("{:.2}M", v / 1_000_000.0)
    } else if v >= 10_000.0 {
        format!("{:.1}K", v / 1_000.0)
    } else if (v - v.round()).abs() < 1e-4 {
        format!("{:.0}", v)
    } else {
        format!("{:.2}", v)
    }
}

fn format_display(
    display: &BalanceDisplayKind,
    warning_status: Option<&str>,
    lang: Lang,
    t: &ThemeTokens,
) -> (String, Color32, Vec<String>) {
    let has_warn = warning_status.is_some();
    match display {
        BalanceDisplayKind::Wallet {
            remaining,
            currency,
            detail_lines,
        } => {
            let txt = if let Some(w) = warning_status {
                format!("{} · {}", format_currency_val(*remaining, currency), w)
            } else {
                format_currency_val(*remaining, currency)
            };
            let col = wallet_color(*remaining, currency, has_warn, t);
            (txt, col, detail_lines.clone())
        }
        BalanceDisplayKind::Quota {
            remaining,
            used,
            limit,
            unit_label,
            is_unlimited,
            detail_lines,
        } => {
            let is_usd = unit_label == "USD";
            if *is_unlimited {
                let txt = if is_usd && let Some(u) = used {
                    if lang.is_en() {
                        format!("Used ${:.2} · ∞", u)
                    } else {
                        format!("已用 ${:.2} · ∞", u)
                    }
                } else if let Some(w) = warning_status {
                    format!("∞ · {}", w)
                } else {
                    "∞".to_string()
                };
                let col = if has_warn { t.danger } else { t.accent };
                return (txt, col, detail_lines.clone());
            }

            let ratio = match (used, limit, remaining) {
                (Some(u), Some(l), _) if *l > 0.0 => u / l,
                (_, Some(l), Some(r)) if *l > 0.0 => (l - r).max(0.0) / l,
                _ => 0.0,
            };
            let txt = match (remaining, limit) {
                (Some(r), Some(l)) if is_usd => {
                    format!("${:.2} / ${:.2}", r, l)
                }
                (Some(r), Some(l)) if *l > 0.0 => {
                    let rem_pct = ((r / l) * 100.0).clamp(0.0, 100.0);
                    format!(
                        "{} {} ({:.0}%)",
                        lang.tr("剩余", "Left"),
                        format_compact_quota(*r),
                        rem_pct
                    )
                }
                (Some(r), _) if is_usd => format!("${:.2}", r),
                (Some(r), _) => format!("{} {}", unit_label, format_compact_quota(*r)),
                _ => lang.tr("额度可用", "Quota OK").to_string(),
            };
            let col = if is_usd && let Some(r) = remaining {
                let base_col = wallet_color(*r, "USD", has_warn, t);
                if base_col == t.success && ratio >= 0.80 {
                    ratio_color(ratio, has_warn, t)
                } else {
                    base_col
                }
            } else {
                ratio_color(ratio, has_warn, t)
            };
            (txt, col, detail_lines.clone())
        }
        BalanceDisplayKind::Subscription {
            plan_name,
            windows,
            is_unlimited,
            detail_lines,
            ..
        } => {
            if let Some(tightest) = windows.iter().max_by(|a, b| {
                a.ratio()
                    .partial_cmp(&b.ratio())
                    .unwrap_or(std::cmp::Ordering::Equal)
            }) {
                let ratio = tightest.ratio();
                let pct = (ratio * 100.0).clamp(0.0, 999.0);
                let mut txt = format!("{} · {} {:.0}%", plan_name, tightest.label, pct);
                if let Some(w) = warning_status {
                    txt.push_str(&format!(" ({})", w));
                }
                let col = ratio_color(ratio, has_warn, t);
                (txt, col, detail_lines.clone())
            } else {
                let mut txt = if *is_unlimited {
                    format!("{} · ∞", plan_name)
                } else {
                    plan_name.clone()
                };
                if let Some(w) = warning_status {
                    txt.push_str(&format!(" · {}", w));
                }
                let col = if has_warn { t.danger } else { t.accent };
                (txt, col, detail_lines.clone())
            }
        }
        BalanceDisplayKind::RateLimits {
            windows,
            detail_lines,
        } => {
            if let Some(tightest) = windows.iter().max_by(|a, b| {
                a.ratio()
                    .partial_cmp(&b.ratio())
                    .unwrap_or(std::cmp::Ordering::Equal)
            }) {
                let ratio = tightest.ratio();
                let pct = (ratio * 100.0).clamp(0.0, 999.0);
                let txt = format!("{} {:.0}%", tightest.label, pct);
                let col = ratio_color(ratio, has_warn, t);
                (txt, col, detail_lines.clone())
            } else {
                let txt = warning_status
                    .unwrap_or_else(|| lang.tr("限流正常", "Limits OK"))
                    .to_string();
                let col = if has_warn { t.danger } else { t.success };
                (txt, col, detail_lines.clone())
            }
        }
    }
}

/// 在卡片中渲染余额查询胶囊与手动刷新按钮（不支持的官方平台静默隐藏）
#[allow(clippy::too_many_arguments)]
pub fn render_balance_badge(
    ui: &mut egui::Ui,
    app: &mut TokenHudApp,
    root_ctx: &egui::Context,
    base_url: &str,
    api_key: &str,
    is_official: bool,
    mode: BalanceQueryMode,
    t: &ThemeTokens,
) {
    if !can_query_balance(base_url, api_key, is_official, mode) {
        return;
    }

    let lang = app.config.lang();
    let cache_key = balance_cache_key(base_url, api_key, mode);
    let loading = app.switcher_balance_loading.contains(&cache_key);
    let cached = app.switcher_balance_cache.get(&cache_key).cloned();

    if loading {
        pill_badge(ui, lang.tr("查余额中...", "Checking..."), t.accent, t);
        return;
    }

    let mut trigger_now = false;
    match cached {
        None => {
            if icons::action_button(
                ui,
                Icon::Refresh,
                lang.tr("查余额", "Balance"),
                t.accent,
                t.input_bg,
                t.row_hover,
                t.border_subtle,
                t.control_rounding,
            )
            .on_hover_text(lang.tr(
                "仅按需查询当前 API Key 的公开余额/额度，绝不后台静默轮询",
                "Manually query public API balance/quota for this key (no background polling)",
            ))
            .clicked()
            {
                trigger_now = true;
            }
        }
        Some(outcome) => {
            let now_ts = chrono::Utc::now().timestamp();
            let (badge_txt, badge_col, mut tooltip_lines) = match &outcome {
                BalanceOutcome::Available {
                    display,
                    warning_status,
                    fetched_at,
                    ..
                } => {
                    let (txt, col, mut lines) =
                        format_display(display, warning_status.as_deref(), lang, t);
                    if let Some(w) = warning_status {
                        lines.insert(0, format!("⚠ {}", w));
                    }
                    let ago = format_ago(lang, (now_ts - fetched_at).max(0) as f64);
                    lines.push(format!("{}: {}", lang.tr("更新于", "Updated"), ago));
                    (txt, col, lines)
                }
                BalanceOutcome::Unsupported(msg) => (
                    lang.tr("不支持余额", "No Balance API").to_string(),
                    t.text_muted,
                    vec![msg.clone()],
                ),
                BalanceOutcome::AuthFailed(msg) => (
                    lang.tr("Key 无效", "Auth Failed").to_string(),
                    t.danger,
                    vec![msg.clone()],
                ),
                BalanceOutcome::PermissionDenied(msg) => (
                    lang.tr("权限受限", "Denied").to_string(),
                    t.danger,
                    vec![msg.clone()],
                ),
                BalanceOutcome::RateLimited(msg) => (
                    lang.tr("请求限流", "Rate Limited").to_string(),
                    t.warning,
                    vec![msg.clone()],
                ),
                BalanceOutcome::NetworkError(msg) => (
                    lang.tr("查询失败", "Query Err").to_string(),
                    t.warning,
                    vec![msg.clone()],
                ),
            };
            if tooltip_lines.is_empty() {
                tooltip_lines.push(badge_txt.clone());
            }
            pill_badge(ui, &badge_txt, badge_col, t)
                .on_hover_text(tooltip_lines.join("\n"));

            if icons::action_button(
                ui,
                Icon::Refresh,
                "",
                t.text_secondary,
                t.input_bg,
                t.row_hover,
                t.border_subtle,
                t.control_rounding,
            )
            .on_hover_text(lang.tr("重新查询余额", "Refresh balance"))
            .clicked()
            {
                trigger_now = true;
            }
        }
    }

    if trigger_now {
        app.trigger_balance_query(
            base_url.to_string(),
            api_key.to_string(),
            is_official,
            mode,
            root_ctx,
        );
    }
}

/// 编辑表单中的「余额查询模式」三档选择器
pub fn render_balance_mode_selector(
    ui: &mut egui::Ui,
    mode: &mut BalanceQueryMode,
    base_url: &str,
    lang: Lang,
    t: &ThemeTokens,
) {
    let provider = classify(base_url);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for opt in BalanceQueryMode::ALL {
            if pill_tab(ui, *mode == opt, opt.label(lang.is_en()), t).clicked() {
                *mode = opt;
            }
        }
        let hint = match provider {
            BalanceProvider::Denied if !base_url.trim().is_empty() => lang.tr(
                "当前域名为官方直连或无公开余额接口，已合规屏蔽查询",
                "Official/non-public host: balance queries disabled",
            ),
            BalanceProvider::DeepSeek
            | BalanceProvider::SiliconFlow { .. }
            | BalanceProvider::Moonshot { .. }
            | BalanceProvider::OpenRouter => lang.tr(
                "已识别公开余额 API，自动模式即可直接查询",
                "Recognized public balance API",
            ),
            _ => lang.tr(
                "自定义中转站请选中「中转站」以启用 Sub2API / New API 兼容",
                "Select Relay for Sub2API / New API gateways",
            ),
        };
        ui.label(RichText::new(hint).size(10.5).color(t.text_dim));
    });
}
