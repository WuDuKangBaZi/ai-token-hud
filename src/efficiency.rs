use std::collections::{HashMap, HashSet};

use chrono::{Local, TimeZone};
use rusqlite::{Connection, OpenFlags};

use crate::collector::TokenCollector;
use crate::config::{HudConfig, ModelPrice, Usage};
use crate::history_cache::query_rollup_dates;
use crate::pricing_catalog::{is_expensive_model, model_context_window};
use crate::project_stats::SessionProjectIndex;
use crate::range_stats::{RangePreset, RangeStatsCalculator};
use crate::stats::StatsEngine;

#[derive(Debug, Clone, Default)]
pub struct CacheNetSummary {
    pub total_catalog_cost_usd: f64,
    pub cache_read_saved_usd: f64,
    pub cache_write_overhead_usd: f64,
    pub net_cache_saved_usd: f64,
    pub cache_hit_rate_pct: f64,
    pub expensive_model_cost_usd: f64,
    pub expensive_model_share_pct: f64,
    pub total_requests: usize,
    pub avg_cost_per_req_usd: f64,
}

#[derive(Debug, Clone, Default)]
pub struct ModelEfficiencyRow {
    pub model: String,
    pub display_name: String,
    pub is_expensive: bool,
    pub context_window: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub request_count: usize,
    pub catalog_cost_usd: f64,
    pub cache_saved_usd: f64,
    pub cache_write_overhead_usd: f64,
    pub net_cache_saved_usd: f64,
    pub observed_max_prompt_tokens: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SessionWasteTag {
    CacheWriteInverted { overhead_usd: f64, saved_usd: f64 },
    HeavyLowCache {
        prompt_tokens: i64,
        is_peak: bool,
        hit_rate_pct: f64,
    },
    LowCacheHit { hit_rate_pct: f64 },
    HighAvgCost { avg_cost_usd: f64 },
}

#[derive(Debug, Clone)]
pub struct SessionEfficiencyRow {
    pub session_id: String,
    pub app_type: String,
    pub display_model: String,
    pub project_name: String,
    pub session_title: Option<String>,
    pub request_count: usize,
    pub catalog_cost_usd: f64,
    pub avg_cost_per_req_usd: f64,
    pub cache_hit_rate_pct: f64,
    pub net_cache_saved_usd: f64,
    pub prompt_context_tokens: i64,
    pub prompt_is_peak: bool,
    pub waste_score_usd: f64,
    pub tags: Vec<SessionWasteTag>,
}

#[derive(Debug, Clone, Default)]
pub struct EfficiencyReport {
    pub range_text: String,
    pub summary: CacheNetSummary,
    pub models: Vec<ModelEfficiencyRow>,
    pub sessions: Vec<SessionEfficiencyRow>,
    pub session_covered_days: usize,
    pub total_active_days: usize,
    pub has_rollup_only_history: bool,
}

#[derive(Debug, Clone)]
pub struct WhatIfModelBreakdown {
    pub display_name: String,
    pub original_cost_usd: f64,
    pub optimistic_cost_usd: f64,
    pub conservative_cost_usd: f64,
    pub window_too_small: bool,
    pub observed_max_prompt_tokens: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct WhatIfReport {
    pub target_display_name: String,
    pub target_context_window: i64,
    pub total_original_usd: f64,
    pub total_optimistic_usd: f64,
    pub total_conservative_usd: f64,
    pub optimistic_saved_usd: f64,
    pub conservative_saved_usd: f64,
    pub optimistic_saved_pct: f64,
    pub conservative_saved_pct: f64,
    pub any_window_too_small: bool,
    pub items: Vec<WhatIfModelBreakdown>,
}

/// 写缓存额外溢价（与 `session_health.rs` 一致：无写缓存单价时回退 input，溢价为 0；按 5 分钟档估算）
pub fn calc_cache_write_overhead_usd(cache_write_tokens: i64, price: &ModelPrice) -> f64 {
    if cache_write_tokens <= 0 || price.cache_write <= 0.0 {
        return 0.0;
    }
    let premium_per_m = (price.cache_write - price.input).max(0.0);
    (cache_write_tokens as f64 * premium_per_m) / 1_000_000.0
}

/// What-If 目标模型替换费用区间：返回 `(optimistic_保持原命中率, conservative_假设跨模型缓存清零)`
pub fn simulate_target_cost_range(u: Usage, target_price: &ModelPrice) -> (f64, f64) {
    let eff_cw = target_price.cache_write.max(target_price.input);
    let eff_cr = if target_price.cache_read > 0.0 {
        target_price.cache_read
    } else {
        target_price.input
    };
    let optimistic = (u.input as f64 * target_price.input
        + u.output as f64 * target_price.output
        + u.cache_read as f64 * eff_cr
        + u.cache_write as f64 * eff_cw)
        / 1_000_000.0;

    let total_prompt = u.input + u.cache_read + u.cache_write;
    let conservative = (total_prompt as f64 * target_price.input
        + u.output as f64 * target_price.output)
        / 1_000_000.0;

    (optimistic, conservative)
}

pub fn compute_what_if(
    models: &[ModelEfficiencyRow],
    selected_models: &HashSet<String>,
    target_model: &str,
    config: &HudConfig,
) -> WhatIfReport {
    let clean_target = target_model.trim();
    let target_price = config.get_model_price(clean_target);
    let target_display = if target_price.display_name.trim().is_empty() {
        clean_target.to_string()
    } else {
        target_price.display_name.clone()
    };
    let target_window = model_context_window(clean_target);

    let mut report = WhatIfReport {
        target_display_name: target_display,
        target_context_window: target_window,
        ..Default::default()
    };
    if clean_target.is_empty() {
        return report;
    }

    for row in models {
        if !selected_models.contains(&row.model) {
            continue;
        }
        let usage = Usage {
            input: row.input_tokens,
            output: row.output_tokens,
            cache_read: row.cache_read_tokens,
            cache_write: row.cache_creation_tokens,
        };
        let (opt, cons) = simulate_target_cost_range(usage, &target_price);
        let window_too_small = row
            .observed_max_prompt_tokens
            .is_some_and(|p| p > target_window);
        report.any_window_too_small |= window_too_small;
        report.total_original_usd += row.catalog_cost_usd;
        report.total_optimistic_usd += opt;
        report.total_conservative_usd += cons;
        report.items.push(WhatIfModelBreakdown {
            display_name: row.display_name.clone(),
            original_cost_usd: row.catalog_cost_usd,
            optimistic_cost_usd: opt,
            conservative_cost_usd: cons,
            window_too_small,
            observed_max_prompt_tokens: row.observed_max_prompt_tokens,
        });
    }

    report.optimistic_saved_usd = report.total_original_usd - report.total_optimistic_usd;
    report.conservative_saved_usd = report.total_original_usd - report.total_conservative_usd;
    if report.total_original_usd > 1e-9 {
        report.optimistic_saved_pct =
            (report.optimistic_saved_usd / report.total_original_usd) * 100.0;
        report.conservative_saved_pct =
            (report.conservative_saved_usd / report.total_original_usd) * 100.0;
    }
    report
}

struct ModelAcc {
    display_name: String,
    is_expensive: bool,
    context_window: i64,
    input_tokens: i64,
    output_tokens: i64,
    cache_read_tokens: i64,
    cache_creation_tokens: i64,
    request_count: usize,
    catalog_cost_usd: f64,
    cache_saved_usd: f64,
    cache_write_overhead_usd: f64,
    observed_max_prompt_tokens: Option<i64>,
}

struct SessionAcc {
    session_id: String,
    app_type: String,
    display_model: String,
    input_tokens: i64,
    output_tokens: i64,
    cache_read_tokens: i64,
    cache_creation_tokens: i64,
    request_count: usize,
    catalog_cost_usd: f64,
    cache_saved_usd: f64,
    cache_write_overhead_usd: f64,
    peak_prompt_tokens: Option<i64>,
    has_aggregated_history: bool,
}

pub struct EfficiencyEngine;

impl EfficiencyEngine {
    pub fn query(
        collector: &TokenCollector,
        config: &HudConfig,
        project_index: &mut SessionProjectIndex,
        preset: RangePreset,
        custom_start: Option<chrono::NaiveDate>,
        custom_end: Option<chrono::NaiveDate>,
    ) -> EfficiencyReport {
        project_index.ensure_built();
        let (start_ts, end_ts, range_text) = RangeStatsCalculator::calculate_bounds_localized(
            preset,
            custom_start,
            custom_end,
            config.lang(),
        );
        Self::query_bounds(
            collector,
            config,
            project_index,
            start_ts,
            end_ts,
            range_text,
        )
    }

    pub fn query_bounds(
        collector: &TokenCollector,
        config: &HudConfig,
        project_index: &SessionProjectIndex,
        start_ts: i64,
        end_ts: i64,
        range_text: String,
    ) -> EfficiencyReport {
        let start_date_str = Local
            .timestamp_opt(start_ts, 0)
            .single()
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "1970-01-01".to_string());
        let end_date_str = Local
            .timestamp_opt(end_ts, 0)
            .single()
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "2099-12-31".to_string());

        let tool_visible =
            |app_type: &str| config.view_mode == "cost" || config.is_tool_visible(app_type);
        let use_ccswitch = config.resolved_driver_mode() == "ccswitch"
            || (config.resolved_driver_mode() == "auto" && collector.db_path.exists());

        let mut model_map: HashMap<String, ModelAcc> = HashMap::new();
        let mut session_map: HashMap<(String, String, String), SessionAcc> = HashMap::new();
        let mut active_dates: HashSet<String> = HashSet::new();
        let mut session_covered_dates: HashSet<String> = HashSet::new();
        let mut has_rollup_only_history = false;

        let mut push_model_row =
            |raw_model: &str,
             inp: i64,
             out: i64,
             cr: i64,
             cw: i64,
             reqs: usize,
             single_prompt_peak: Option<i64>,
             peak_only: bool| {
                let short = StatsEngine::short_model_name(raw_model);
                if peak_only {
                    if let Some(acc) = model_map.get_mut(&short)
                        && let Some(p) = single_prompt_peak
                    {
                        acc.observed_max_prompt_tokens = Some(
                            acc.observed_max_prompt_tokens
                                .map_or(p, |cur| cur.max(p)),
                        );
                    }
                    return;
                }
                let price = config.get_model_price(raw_model);
                let usage = Usage {
                    input: inp,
                    output: out,
                    cache_read: cr,
                    cache_write: cw,
                };
                // 统一使用定价表重算，避免 CC Switch 中转倍率污染省钱净收益与 What-If 基准
                let catalog_cost = price.cost(usage);
                let cache_saved = config.cache_savings_usd(raw_model, cr);
                let overhead = calc_cache_write_overhead_usd(cw, &price);
                let display_name = if price.display_name.trim().is_empty() {
                    short.clone()
                } else {
                    price.display_name.clone()
                };
                let expensive = is_expensive_model(&price);
                let ctx_win = model_context_window(raw_model);

                let acc = model_map.entry(short).or_insert_with(|| ModelAcc {
                    display_name,
                    is_expensive: expensive,
                    context_window: ctx_win,
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_read_tokens: 0,
                    cache_creation_tokens: 0,
                    request_count: 0,
                    catalog_cost_usd: 0.0,
                    cache_saved_usd: 0.0,
                    cache_write_overhead_usd: 0.0,
                    observed_max_prompt_tokens: None,
                });
                acc.input_tokens += inp;
                acc.output_tokens += out;
                acc.cache_read_tokens += cr;
                acc.cache_creation_tokens += cw;
                acc.request_count += reqs;
                acc.catalog_cost_usd += catalog_cost;
                acc.cache_saved_usd += cache_saved;
                acc.cache_write_overhead_usd += overhead;
                if let Some(p) = single_prompt_peak {
                    acc.observed_max_prompt_tokens = Some(
                        acc.observed_max_prompt_tokens
                            .map_or(p, |cur| cur.max(p)),
                    );
                }
            };

        let mut push_session_row =
            |app_type: &str,
             session_id: &str,
             raw_model: &str,
             inp: i64,
             out: i64,
             cr: i64,
             cw: i64,
             reqs: usize,
             is_single_request: bool| {
                let clean_sid = session_id.trim();
                if clean_sid.is_empty() {
                    return;
                }
                let short = StatsEngine::short_model_name(raw_model);
                let price = config.get_model_price(raw_model);
                let usage = Usage {
                    input: inp,
                    output: out,
                    cache_read: cr,
                    cache_write: cw,
                };
                let catalog_cost = price.cost(usage);
                let cache_saved = config.cache_savings_usd(raw_model, cr);
                let overhead = calc_cache_write_overhead_usd(cw, &price);
                let display_model = if price.display_name.trim().is_empty() {
                    short.clone()
                } else {
                    price.display_name.clone()
                };

                let key = (
                    app_type.to_string(),
                    clean_sid.to_string(),
                    short.clone(),
                );
                let acc = session_map.entry(key).or_insert_with(|| SessionAcc {
                    session_id: clean_sid.to_string(),
                    app_type: app_type.to_string(),
                    display_model,
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_read_tokens: 0,
                    cache_creation_tokens: 0,
                    request_count: 0,
                    catalog_cost_usd: 0.0,
                    cache_saved_usd: 0.0,
                    cache_write_overhead_usd: 0.0,
                    peak_prompt_tokens: None,
                    has_aggregated_history: false,
                });
                acc.input_tokens += inp;
                acc.output_tokens += out;
                acc.cache_read_tokens += cr;
                acc.cache_creation_tokens += cw;
                acc.request_count += reqs;
                acc.catalog_cost_usd += catalog_cost;
                acc.cache_saved_usd += cache_saved;
                acc.cache_write_overhead_usd += overhead;
                if is_single_request {
                    let prompt = inp + cr + cw;
                    acc.peak_prompt_tokens =
                        Some(acc.peak_prompt_tokens.map_or(prompt, |cur| cur.max(prompt)));
                } else {
                    acc.has_aggregated_history = true;
                }
            };

        if use_ccswitch && collector.db_path.exists() {
            if let Ok(conn) = Connection::open_with_flags(
                &collector.db_path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
            ) {
                let _ = conn.busy_timeout(std::time::Duration::from_millis(500));
                let rollup_dates = query_rollup_dates(&conn);

                // 1) 模型级：先读日汇总表（全区间历史覆盖）
                let rollups_sql = "
                    SELECT date, app_type, model, input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens, request_count
                    FROM usage_daily_rollups
                    WHERE date >= ? AND date <= ?
                ";
                if let Ok(mut stmt) = conn.prepare(rollups_sql)
                    && let Ok(rows) = stmt.query_map([&start_date_str, &end_date_str], |row| {
                        let date: String = row.get(0)?;
                        let raw_app: String = row.get::<_, String>(1).unwrap_or_else(|_| "custom".into());
                        let model: String = row.get(2).unwrap_or_else(|_| "unknown".into());
                        let inp: i64 = row.get(3).unwrap_or(0);
                        let out: i64 = row.get(4).unwrap_or(0);
                        let cr: i64 = row.get(5).unwrap_or(0);
                        let cw: i64 = row.get(6).unwrap_or(0);
                        let reqs: usize = row.get::<_, i64>(7).unwrap_or(1).max(1) as usize;
                        Ok((date, TokenCollector::normalize_app_type(&raw_app), model, inp, out, cr, cw, reqs))
                    })
                {
                    for (date, app_type, model, inp, out, cr, cw, reqs) in rows.flatten() {
                        if !tool_visible(&app_type) {
                            continue;
                        }
                        active_dates.insert(date);
                        push_model_row(&model, inp, out, cr, cw, reqs, None, false);
                    }
                }

                // 2) 明细表：单请求级补充（非 rollup 日补齐模型级，全明细用于会话级与观测上下文峰值）
                let logs_sql = "
                    SELECT app_type, COALESCE(session_id, ''), model, input_tokens, output_tokens,
                           cache_read_tokens, cache_creation_tokens, created_at
                    FROM proxy_request_logs
                    WHERE created_at >= ? AND created_at <= ?
                ";
                if let Ok(mut stmt) = conn.prepare(logs_sql)
                    && let Ok(rows) = stmt.query_map([start_ts, end_ts], |row| {
                        let raw_app: String = row.get::<_, String>(0).unwrap_or_else(|_| "custom".into());
                        let sid: String = row.get(1).unwrap_or_default();
                        let model: String = row.get(2).unwrap_or_else(|_| "unknown".into());
                        let inp: i64 = row.get(3).unwrap_or(0);
                        let out: i64 = row.get(4).unwrap_or(0);
                        let cr: i64 = row.get(5).unwrap_or(0);
                        let cw: i64 = row.get(6).unwrap_or(0);
                        let ts: i64 = row.get(7).unwrap_or(0);
                        Ok((TokenCollector::normalize_app_type(&raw_app), sid, model, inp, out, cr, cw, ts))
                    })
                {
                    for (app_type, sid, model, inp, out, cr, cw, ts) in rows.flatten() {
                        if !tool_visible(&app_type) {
                            continue;
                        }
                        let date_str = Local
                            .timestamp_opt(ts, 0)
                            .single()
                            .map(|dt| dt.format("%Y-%m-%d").to_string())
                            .unwrap_or_default();
                        if !date_str.is_empty() {
                            active_dates.insert(date_str.clone());
                            if !sid.trim().is_empty() {
                                session_covered_dates.insert(date_str.clone());
                            }
                        }
                        let prompt_peak = Some(inp + cr + cw);
                        if rollup_dates.is_empty() || !rollup_dates.contains(&date_str) {
                            push_model_row(&model, inp, out, cr, cw, 1, prompt_peak, false);
                        } else {
                            // 已被日汇总统计过：仅补充单请求上下文峰值供 What-If 窗口校对
                            push_model_row(&model, inp, out, cr, cw, 1, prompt_peak, true);
                        }
                        push_session_row(&app_type, &sid, &model, inp, out, cr, cw, 1, true);
                    }
                }

                // 检查区间是否有缺乏明细覆盖的历史日期
                if active_dates.len() > session_covered_dates.len() {
                    has_rollup_only_history = true;
                }
            }
        } else {
            let today_str = Local::now().format("%Y-%m-%d").to_string();

            for entry in collector.native_scanner.daily_archive.entries.values() {
                if entry.date < today_str
                    && entry.date >= start_date_str
                    && entry.date <= end_date_str
                    && tool_visible(&entry.app_type)
                {
                    active_dates.insert(entry.date.clone());
                    push_model_row(
                        &entry.model,
                        entry.input_tokens,
                        entry.output_tokens,
                        entry.cache_read_tokens,
                        entry.cache_creation_tokens,
                        entry.request_count.max(1),
                        None,
                        false,
                    );
                }
            }

            for entry in collector.native_scanner.daily_archive.session_days.values() {
                if entry.date < today_str
                    && entry.date >= start_date_str
                    && entry.date <= end_date_str
                    && tool_visible(&entry.app_type)
                {
                    if !entry.session_id.trim().is_empty() {
                        session_covered_dates.insert(entry.date.clone());
                    }
                    push_session_row(
                        &entry.app_type,
                        &entry.session_id,
                        &entry.model,
                        entry.input_tokens,
                        entry.output_tokens,
                        entry.cache_read_tokens,
                        entry.cache_creation_tokens,
                        entry.request_count.max(1),
                        false,
                    );
                }
            }

            for r in &collector.records {
                if r.created_at >= start_ts && r.created_at <= end_ts && tool_visible(&r.app_type) {
                    let date_str = Local
                        .timestamp_opt(r.created_at, 0)
                        .single()
                        .map(|dt| dt.format("%Y-%m-%d").to_string())
                        .unwrap_or_default();
                    if !date_str.is_empty() {
                        active_dates.insert(date_str.clone());
                        if !r.session_id.trim().is_empty() {
                            session_covered_dates.insert(date_str);
                        }
                    }
                    let prompt_peak = Some(r.input_tokens + r.cache_read_tokens + r.cache_creation_tokens);
                    push_model_row(
                        &r.model,
                        r.input_tokens,
                        r.output_tokens,
                        r.cache_read_tokens,
                        r.cache_creation_tokens,
                        1,
                        prompt_peak,
                        false,
                    );
                    push_session_row(
                        &r.app_type,
                        &r.session_id,
                        &r.model,
                        r.input_tokens,
                        r.output_tokens,
                        r.cache_read_tokens,
                        r.cache_creation_tokens,
                        1,
                        true,
                    );
                }
            }
        }

        // 组装模型级列表与总览汇总
        let mut summary = CacheNetSummary::default();
        let mut total_prompt_all: i64 = 0;
        let mut total_cr_all: i64 = 0;
        let mut models: Vec<ModelEfficiencyRow> = Vec::with_capacity(model_map.len());
        for (model, acc) in model_map {
            let net = acc.cache_saved_usd - acc.cache_write_overhead_usd;
            summary.total_catalog_cost_usd += acc.catalog_cost_usd;
            summary.cache_read_saved_usd += acc.cache_saved_usd;
            summary.cache_write_overhead_usd += acc.cache_write_overhead_usd;
            summary.total_requests += acc.request_count;
            if acc.is_expensive {
                summary.expensive_model_cost_usd += acc.catalog_cost_usd;
            }
            total_prompt_all += acc.input_tokens + acc.cache_read_tokens + acc.cache_creation_tokens;
            total_cr_all += acc.cache_read_tokens;

            models.push(ModelEfficiencyRow {
                model,
                display_name: acc.display_name,
                is_expensive: acc.is_expensive,
                context_window: acc.context_window,
                input_tokens: acc.input_tokens,
                output_tokens: acc.output_tokens,
                cache_read_tokens: acc.cache_read_tokens,
                cache_creation_tokens: acc.cache_creation_tokens,
                request_count: acc.request_count,
                catalog_cost_usd: acc.catalog_cost_usd,
                cache_saved_usd: acc.cache_saved_usd,
                cache_write_overhead_usd: acc.cache_write_overhead_usd,
                net_cache_saved_usd: net,
                observed_max_prompt_tokens: acc.observed_max_prompt_tokens,
            });
        }
        models.sort_by(|a, b| {
            b.catalog_cost_usd
                .partial_cmp(&a.catalog_cost_usd)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        summary.net_cache_saved_usd =
            summary.cache_read_saved_usd - summary.cache_write_overhead_usd;
        if total_prompt_all > 0 {
            summary.cache_hit_rate_pct = (total_cr_all as f64 / total_prompt_all as f64) * 100.0;
        }
        if summary.total_catalog_cost_usd > 1e-9 {
            summary.expensive_model_share_pct =
                (summary.expensive_model_cost_usd / summary.total_catalog_cost_usd) * 100.0;
        }
        if summary.total_requests > 0 {
            summary.avg_cost_per_req_usd =
                summary.total_catalog_cost_usd / summary.total_requests as f64;
        }

        // 组装并诊断会话级行（按整个区间合并后再判定倒挂，避免跨零点误报）
        let mut sessions: Vec<SessionEfficiencyRow> = Vec::with_capacity(session_map.len());
        for (_, acc) in session_map {
            let total_prompt =
                acc.input_tokens + acc.cache_read_tokens + acc.cache_creation_tokens;
            let hit_rate_pct = if total_prompt > 0 {
                (acc.cache_read_tokens as f64 / total_prompt as f64) * 100.0
            } else {
                0.0
            };
            let net_saved = acc.cache_saved_usd - acc.cache_write_overhead_usd;
            let avg_cost = acc.catalog_cost_usd / acc.request_count.max(1) as f64;
            let (prompt_ctx, is_peak) = if !acc.has_aggregated_history
                && let Some(peak) = acc.peak_prompt_tokens
            {
                (peak, true)
            } else {
                (total_prompt / acc.request_count.max(1) as i64, false)
            };

            let mut tags = Vec::new();
            if acc.request_count >= 3
                && acc.cache_write_overhead_usd >= 0.05
                && acc.cache_write_overhead_usd > acc.cache_saved_usd
            {
                tags.push(SessionWasteTag::CacheWriteInverted {
                    overhead_usd: acc.cache_write_overhead_usd,
                    saved_usd: acc.cache_saved_usd,
                });
            }

            let heavy_threshold = if is_peak { 60_000 } else { 40_000 };
            let heavy_low = acc.request_count >= 2
                && prompt_ctx >= heavy_threshold
                && hit_rate_pct < 40.0;
            if heavy_low {
                tags.push(SessionWasteTag::HeavyLowCache {
                    prompt_tokens: prompt_ctx,
                    is_peak,
                    hit_rate_pct,
                });
            } else if total_prompt >= 200_000 && hit_rate_pct < 35.0 {
                tags.push(SessionWasteTag::LowCacheHit { hit_rate_pct });
            }

            if acc.request_count >= 2 && avg_cost >= 0.15 {
                tags.push(SessionWasteTag::HighAvgCost {
                    avg_cost_usd: avg_cost,
                });
            }

            let inversion_waste = (acc.cache_write_overhead_usd - acc.cache_saved_usd).max(0.0);
            let low_cache_waste = if hit_rate_pct < 40.0 && total_prompt > 0 {
                acc.catalog_cost_usd * ((40.0 - hit_rate_pct) / 100.0)
            } else {
                0.0
            };
            let waste_score_usd = inversion_waste + low_cache_waste;

            let meta = project_index.map.get(&acc.session_id);
            let project_name = meta
                .map(|m| m.project_name.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| crate::theme::tool_short_name(&acc.app_type, &acc.app_type).to_string());
            let session_title = meta.and_then(|m| m.title.clone());

            sessions.push(SessionEfficiencyRow {
                session_id: acc.session_id,
                app_type: acc.app_type,
                display_model: acc.display_model,
                project_name,
                session_title,
                request_count: acc.request_count,
                catalog_cost_usd: acc.catalog_cost_usd,
                avg_cost_per_req_usd: avg_cost,
                cache_hit_rate_pct: hit_rate_pct,
                net_cache_saved_usd: net_saved,
                prompt_context_tokens: prompt_ctx,
                prompt_is_peak: is_peak,
                waste_score_usd,
                tags,
            });
        }

        sessions.sort_by(|a, b| {
            let a_flagged = !a.tags.is_empty();
            let b_flagged = !b.tags.is_empty();
            b_flagged
                .cmp(&a_flagged)
                .then_with(|| {
                    b.waste_score_usd
                        .partial_cmp(&a.waste_score_usd)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| {
                    b.catalog_cost_usd
                        .partial_cmp(&a.catalog_cost_usd)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        sessions.truncate(60);

        EfficiencyReport {
            range_text,
            summary,
            models,
            sessions,
            session_covered_days: session_covered_dates.len(),
            total_active_days: active_dates.len(),
            has_rollup_only_history,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collector::TokenRecord;
    use crate::native_scanner::{NativeDailyEntry, NativeSessionDayEntry};

    #[test]
    fn test_what_if_target_price_normalization_and_window_check() {
        // 目标价：cache_write < input 且 cache_read == 0 时必须安全归一，避免虚高省钱额
        let weird_target = ModelPrice {
            display_name: "Weird".to_string(),
            input: 2.0,
            output: 6.0,
            cache_read: 0.0,
            cache_write: 0.5,
        };
        let u = Usage {
            input: 100_000,
            output: 50_000,
            cache_read: 400_000,
            cache_write: 100_000,
        };
        let (opt, cons) = simulate_target_cost_range(u, &weird_target);
        // eff_cr = 2.0, eff_cw = 2.0 -> 乐观与保守在此特殊表价下均按 input=2.0 计算：(600k*2 + 50k*6)/1M = 1.50
        assert!((opt - 1.50).abs() < 1e-6);
        assert!((cons - 1.50).abs() < 1e-6);

        // 标准 Claude Opus -> Sonnet 替换 + 上下文窗口不足检查
        let mut cfg = HudConfig::default();
        cfg.custom_pricing.insert(
            "small-window-model".to_string(),
            ModelPrice {
                display_name: "Small".to_string(),
                input: 1.0,
                output: 3.0,
                cache_read: 0.1,
                cache_write: 0.0,
            },
        );
        let models = vec![ModelEfficiencyRow {
            model: "claude-opus-4-6".to_string(),
            display_name: "Claude Opus 4.6".to_string(),
            is_expensive: true,
            context_window: 200_000,
            input_tokens: 100_000,
            output_tokens: 50_000,
            cache_read_tokens: 900_000,
            cache_creation_tokens: 200_000,
            request_count: 10,
            catalog_cost_usd: 10.0,
            cache_saved_usd: 4.0,
            cache_write_overhead_usd: 0.5,
            net_cache_saved_usd: 3.5,
            observed_max_prompt_tokens: Some(300_000),
        }];
        let mut sel = HashSet::new();
        sel.insert("claude-opus-4-6".to_string());
        let wif = compute_what_if(&models, &sel, "small-window-model", &cfg);
        assert!(wif.any_window_too_small, "300k prompt > 200k default window should warn");
        // 乐观：input=100k*1 + cache_read=900k*0.1 + cache_write=200k*max(0,1) + out=50k*3 = (100+90+200+150)/1000 = 0.54
        assert!((wif.total_optimistic_usd - 0.54).abs() < 1e-6);
        // 保守：1200k*1 + 50k*3 = 1.35
        assert!((wif.total_conservative_usd - 1.35).abs() < 1e-6);
        assert!(wif.optimistic_saved_usd > wif.conservative_saved_usd);
    }

    #[test]
    fn test_cross_midnight_session_merge_and_empty_sid_filter() {
        let mut cfg = HudConfig::default();
        cfg.driver_mode = "native".to_string();
        cfg.visible_tools.insert("claude".to_string(), true);

        let mut collector = TokenCollector::default();
        let now = Local::now();
        let today_start = crate::history_cache::local_start_of_today();
        let yest_date = (now.date_naive() - chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        let today_date = now.format("%Y-%m-%d").to_string();

        // Day 1 (昨日归档)：仅写缓存 200k（若按单日判必误判倒挂）
        collector.native_scanner.daily_archive.entries.insert(
            format!("{}|claude|claude-opus-4-6", yest_date),
            NativeDailyEntry {
                date: yest_date.clone(),
                app_type: "claude".to_string(),
                model: "claude-opus-4-6".to_string(),
                input_tokens: 1_000,
                output_tokens: 500,
                cache_read_tokens: 0,
                cache_creation_tokens: 200_000,
                request_count: 3,
            },
        );
        collector.native_scanner.daily_archive.session_days.insert(
            format!("{}|claude|cross-sess|claude-opus-4-6", yest_date),
            NativeSessionDayEntry {
                date: yest_date.clone(),
                app_type: "claude".to_string(),
                session_id: "cross-sess".to_string(),
                model: "claude-opus-4-6".to_string(),
                input_tokens: 1_000,
                output_tokens: 500,
                cache_read_tokens: 0,
                cache_creation_tokens: 200_000,
                request_count: 3,
                last_ts: today_start - 3600,
            },
        );

        // Day 2 (今日实时)：同一会话大量命中缓存读取 2M -> 全区间合并后净省钱为正，绝不能标为写缓存倒挂
        collector.records.push(TokenRecord {
            request_id: "r-cross-1".to_string(),
            session_id: "cross-sess".to_string(),
            app_type: "claude".to_string(),
            model: "claude-opus-4-6".to_string(),
            reasoning_effort: String::new(),
            input_tokens: 2_000,
            output_tokens: 400,
            cache_read_tokens: 2_000_000,
            cache_creation_tokens: 0,
            total_tokens: 2_002_400,
            total_cost_usd: 0.0,
            latency_ms: 1500,
            created_at: today_start + 600,
            cache_ttl_secs: Some(300),
        });
        // 空 session_id 必须被过滤
        collector.records.push(TokenRecord {
            request_id: "r-empty-sid".to_string(),
            session_id: "   ".to_string(),
            app_type: "claude".to_string(),
            model: "claude-opus-4-6".to_string(),
            reasoning_effort: String::new(),
            input_tokens: 500_000,
            output_tokens: 1_000,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            total_tokens: 501_000,
            total_cost_usd: 0.0,
            latency_ms: 1000,
            created_at: today_start + 700,
            cache_ttl_secs: None,
        });
        // 今日高频写入但仅 2 次请求（不满足 >=3 门槛）+ 真正重上下文低命中会话
        collector.records.push(TokenRecord {
            request_id: "r-heavy-low-1".to_string(),
            session_id: "heavy-low".to_string(),
            app_type: "claude".to_string(),
            model: "claude-sonnet-4-5".to_string(),
            reasoning_effort: String::new(),
            input_tokens: 80_000,
            output_tokens: 1_000,
            cache_read_tokens: 10_000,
            cache_creation_tokens: 0,
            total_tokens: 91_000,
            total_cost_usd: 0.0,
            latency_ms: 1000,
            created_at: today_start + 800,
            cache_ttl_secs: None,
        });
        collector.records.push(TokenRecord {
            request_id: "r-heavy-low-2".to_string(),
            session_id: "heavy-low".to_string(),
            app_type: "claude".to_string(),
            model: "claude-sonnet-4-5".to_string(),
            reasoning_effort: String::new(),
            input_tokens: 70_000,
            output_tokens: 1_000,
            cache_read_tokens: 10_000,
            cache_creation_tokens: 0,
            total_tokens: 81_000,
            total_cost_usd: 0.0,
            latency_ms: 1000,
            created_at: today_start + 900,
            cache_ttl_secs: None,
        });

        let mut idx = SessionProjectIndex::default();
        idx.indexed = true;
        let report = EfficiencyEngine::query_bounds(
            &collector,
            &cfg,
            &idx,
            today_start - 2 * 86400,
            today_start + 3600,
            format!("{} ~ {}", yest_date, today_date),
        );

        assert!(!report.sessions.iter().any(|s| s.session_id.trim().is_empty()));
        let cross = report
            .sessions
            .iter()
            .find(|s| s.session_id == "cross-sess")
            .unwrap();
        assert!(!cross.prompt_is_peak, "Mixed history + today session must report avg, not peak");
        assert!(
            !cross.tags.iter().any(|t| matches!(t, SessionWasteTag::CacheWriteInverted { .. })),
            "Cross-midnight session merged with day-2 reads must not trigger inversion"
        );
        assert!(cross.net_cache_saved_usd > 0.0);

        let heavy = report
            .sessions
            .iter()
            .find(|s| s.session_id == "heavy-low")
            .unwrap();
        assert!(heavy.prompt_is_peak, "Today-only session has true single-request peak");
        assert_eq!(heavy.prompt_context_tokens, 90_000);
        assert!(heavy.tags.iter().any(|t| matches!(t, SessionWasteTag::HeavyLowCache { is_peak: true, .. })));
    }

    #[test]
    fn test_inversion_thresholds_and_heavy_high_cache_no_false_positive() {
        let mut cfg = HudConfig::default();
        cfg.driver_mode = "native".to_string();
        cfg.visible_tools.insert("claude".to_string(), true);

        let mut collector = TokenCollector::default();
        let today_start = crate::history_cache::local_start_of_today();

        // 1) 长上下文 (100K/次) 但缓存命中率 90%：绝不应误判为 HeavyLowCache
        for i in 0..3 {
            collector.records.push(TokenRecord {
                request_id: format!("r-ok-{}", i),
                session_id: "heavy-high-hit".to_string(),
                app_type: "claude".to_string(),
                model: "claude-opus-4-6".to_string(),
                reasoning_effort: String::new(),
                input_tokens: 10_000,
                output_tokens: 500,
                cache_read_tokens: 90_000,
                cache_creation_tokens: 0,
                total_tokens: 100_500,
                total_cost_usd: 0.0,
                latency_ms: 1000,
                created_at: today_start + 100 + i,
                cache_ttl_secs: Some(300),
            });
        }

        // 2) 仅 2 次请求写缓存（不满足 >=3 门槛）：不应标为 CacheWriteInverted
        for i in 0..2 {
            collector.records.push(TokenRecord {
                request_id: format!("r-short-{}", i),
                session_id: "short-write".to_string(),
                app_type: "claude".to_string(),
                model: "claude-opus-4-6".to_string(),
                reasoning_effort: String::new(),
                input_tokens: 1_000,
                output_tokens: 200,
                cache_read_tokens: 0,
                cache_creation_tokens: 50_000,
                total_tokens: 51_200,
                total_cost_usd: 0.0,
                latency_ms: 1000,
                created_at: today_start + 200 + i,
                cache_ttl_secs: Some(300),
            });
        }

        // 3) 3 次请求且写缓存溢价 >= $0.05 且大于省钱额：应准确标为 CacheWriteInverted
        for i in 0..3 {
            collector.records.push(TokenRecord {
                request_id: format!("r-inv-{}", i),
                session_id: "real-inverted".to_string(),
                app_type: "claude".to_string(),
                model: "claude-opus-4-6".to_string(),
                reasoning_effort: String::new(),
                input_tokens: 1_000,
                output_tokens: 200,
                cache_read_tokens: 0,
                cache_creation_tokens: 50_000,
                total_tokens: 51_200,
                total_cost_usd: 0.0,
                latency_ms: 1000,
                created_at: today_start + 300 + i,
                cache_ttl_secs: Some(300),
            });
        }

        let mut idx = SessionProjectIndex::default();
        idx.indexed = true;
        let report = EfficiencyEngine::query_bounds(
            &collector,
            &cfg,
            &idx,
            today_start,
            today_start + 3600,
            "Today".to_string(),
        );

        let ok_sess = report.sessions.iter().find(|s| s.session_id == "heavy-high-hit").unwrap();
        assert!(
            !ok_sess.tags.iter().any(|t| matches!(t, SessionWasteTag::HeavyLowCache { .. })),
            "High cache hit rate long-context session must not be flagged"
        );

        let short_sess = report.sessions.iter().find(|s| s.session_id == "short-write").unwrap();
        assert!(
            !short_sess.tags.iter().any(|t| matches!(t, SessionWasteTag::CacheWriteInverted { .. })),
            "<3 requests must not be flagged as CacheWriteInverted"
        );

        let inv_sess = report.sessions.iter().find(|s| s.session_id == "real-inverted").unwrap();
        assert!(
            inv_sess.tags.iter().any(|t| matches!(t, SessionWasteTag::CacheWriteInverted { .. })),
            ">=3 requests with overhead >= $0.05 and > saved should be flagged"
        );
    }
}
