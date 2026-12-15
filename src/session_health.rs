use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use crate::collector::TokenRecord;
use crate::config::HudConfig;
use crate::pricing_catalog::{is_expensive_model, model_context_window};
use crate::stats::StatsEngine;

const WINDOW_ESCALATION_TIERS: &[i64] = &[200_000, 400_000, 1_000_000, 2_000_000];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliffReason {
    IdleOverTtl { idle_secs: i64, ttl_secs: i64 },
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RequestTag {
    ContextHigh { pct: f32, danger: bool },
    CacheCliff { loss_usd: f64, reason: CliffReason },
    ModelSwitched,
    Burst,
    Subagent,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CountdownCandidate {
    pub model: String,
    pub expires_at: i64,
    pub ttl_secs: i64,
    pub window_secs: i64,
    pub potential_loss_usd: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HudAlertKind {
    Burst {
        session_id: String,
        app_type: String,
        cost_5m_usd: f64,
        reqs_5m: usize,
        threshold_usd: f64,
        triggered_at: i64,
    },
    CacheCountdown {
        session_id: String,
        app_type: String,
        model: String,
        remaining_secs: i64,
        ttl_secs: i64,
        potential_loss_usd: f64,
        expires_at: i64,
    },
    ContextDanger {
        session_id: String,
        app_type: String,
        model: String,
        pct: f32,
        context_tokens: i64,
        window_tokens: i64,
        last_ts: i64,
    },
    CacheCliff {
        session_id: String,
        app_type: String,
        model: String,
        loss_usd: f64,
        reason: CliffReason,
        triggered_at: i64,
    },
    ContextWarn {
        session_id: String,
        app_type: String,
        model: String,
        pct: f32,
        context_tokens: i64,
        window_tokens: i64,
        last_ts: i64,
    },
}

#[derive(Debug, Clone, Default)]
pub struct HudAlertEvaluation {
    pub primary: Option<HudAlertKind>,
    pub extra_count: usize,
    pub next_repaint_after: Option<Duration>,
}

#[derive(Debug, Clone)]
pub struct SessionHealthRow {
    pub session_id: String,
    pub app_type: String,
    pub model: String,
    pub latest_context_tokens: i64,
    pub effective_window: i64,
    pub context_pct: f32,
    pub latest_hit_rate_pct: f32,
    pub avg_hit_rate_pct: f32,
    pub last_ts: i64,
    pub req_count: usize,
    pub session_cost_usd: f64,
    pub subagent_cost_usd: f64,
    pub last_cliff: Option<(f64, CliffReason, i64)>,
    pub countdown: Option<CountdownCandidate>,
    pub last_burst: Option<(f64, usize, f64, i64)>,
    pub context_alert_tier: u8,
    pub context_alert_ts: i64,
}

#[derive(Debug, Clone, Default)]
pub struct TodayHealthMetrics {
    pub burn_rate_usd_per_hour: f64,
    pub expensive_model_cost_usd: f64,
    pub expensive_model_share_pct: f32,
    pub subagent_cost_usd: f64,
    pub subagent_share_pct: f32,
    pub burst_threshold_usd: f64,
}

#[derive(Debug, Clone, Default)]
pub struct SessionHealthSnapshot {
    pub sessions: Vec<SessionHealthRow>,
    pub request_tags: HashMap<String, Vec<RequestTag>>,
    pub metrics: TodayHealthMetrics,
}

#[derive(Debug, Clone)]
struct ChainState {
    req_count: usize,
    prev_ts: i64,
    prev_context_tokens: i64,
    prev_cache_read: i64,
    recent_hit_rates: VecDeque<f64>,
    effective_window: i64,
    warned_60: bool,
    warned_80: bool,
    ttl_secs: i64,
    explicit_ttl: bool,
    unexplained_misses: u8,
    countdown_disabled: bool,
}

impl ChainState {
    fn new(initial_window: i64) -> Self {
        Self {
            req_count: 0,
            prev_ts: 0,
            prev_context_tokens: 0,
            prev_cache_read: 0,
            recent_hit_rates: VecDeque::with_capacity(6),
            effective_window: initial_window.max(100_000),
            warned_60: false,
            warned_80: false,
            ttl_secs: 300,
            explicit_ttl: false,
            unexplained_misses: 0,
            countdown_disabled: false,
        }
    }
}

#[derive(Debug, Clone)]
struct SessionAgg {
    app_type: String,
    main_model: String,
    fallback_model: String,
    last_main_model_norm: Option<String>,
    latest_context_tokens: i64,
    effective_window: i64,
    context_pct: f32,
    latest_hit_rate_pct: f32,
    hit_numerator: i64,
    hit_denominator: i64,
    last_ts: i64,
    req_count: usize,
    session_cost_usd: f64,
    subagent_cost_usd: f64,
    last_cliff: Option<(f64, CliffReason, i64)>,
    countdown: Option<CountdownCandidate>,
    countdown_last_ts: i64,
    last_burst: Option<(f64, usize, f64, i64)>,
    last_burst_ts: i64,
    burst_window: VecDeque<(i64, f64)>,
    burst_window_sum: f64,
    context_alert_tier: u8,
    context_alert_ts: i64,
}

impl SessionAgg {
    fn new(app_type: String, model: String) -> Self {
        Self {
            app_type,
            main_model: String::new(),
            fallback_model: model,
            last_main_model_norm: None,
            latest_context_tokens: 0,
            effective_window: 200_000,
            context_pct: 0.0,
            latest_hit_rate_pct: 0.0,
            hit_numerator: 0,
            hit_denominator: 0,
            last_ts: 0,
            req_count: 0,
            session_cost_usd: 0.0,
            subagent_cost_usd: 0.0,
            last_cliff: None,
            countdown: None,
            countdown_last_ts: 0,
            last_burst: None,
            last_burst_ts: i64::MIN / 2,
            burst_window: VecDeque::new(),
            burst_window_sum: 0.0,
            context_alert_tier: 0,
            context_alert_ts: 0,
        }
    }
}

fn escalate_context_window(base_window: i64, observed_tokens: i64) -> i64 {
    let mut w = base_window.max(100_000);
    if observed_tokens <= w {
        return w;
    }
    for &tier in WINDOW_ESCALATION_TIERS {
        if tier >= observed_tokens && tier > w {
            w = tier;
            break;
        }
    }
    if observed_tokens > w {
        let blocks = (observed_tokens + 99_999) / 100_000;
        w = blocks * 100_000;
    }
    w
}

fn compute_burst_threshold(
    sorted_records: &[(&TokenRecord, f64)],
    recent_7d_daily_avg_usd: Option<f64>,
) -> f64 {
    let abs_floor = recent_7d_daily_avg_usd
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|avg| (avg * 0.10).clamp(1.0, 10.0))
        .unwrap_or(2.0);

    let mut buckets: HashMap<i64, f64> = HashMap::new();
    for (r, cost) in sorted_records {
        if *cost > 0.0 {
            *buckets.entry(r.created_at.div_euclid(300)).or_insert(0.0) += *cost;
        }
    }
    if buckets.len() >= 6 {
        let mut vals: Vec<f64> = buckets.into_values().collect();
        vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mid = vals.len() / 2;
        let median = if vals.len() % 2 == 1 {
            vals[mid]
        } else {
            (vals[mid - 1] + vals[mid]) * 0.5
        };
        abs_floor.max(median * 3.0)
    } else {
        abs_floor
    }
}

impl SessionHealthSnapshot {
    pub fn build(
        records: &[TokenRecord],
        config: &HudConfig,
        recent_7d_daily_avg_usd: Option<f64>,
    ) -> Self {
        let now_ts = chrono::Local::now().timestamp();
        Self::build_with_now(records, config, recent_7d_daily_avg_usd, now_ts)
    }

    pub fn build_with_now(
        records: &[TokenRecord],
        config: &HudConfig,
        recent_7d_daily_avg_usd: Option<f64>,
        now_ts: i64,
    ) -> Self {
        let mut visible: Vec<(usize, &TokenRecord, f64)> = records
            .iter()
            .enumerate()
            .filter(|(_, r)| config.view_mode == "cost" || config.is_tool_visible(&r.app_type))
            .map(|(idx, r)| {
                let cost = config.effective_cost(&r.model, r.total_cost_usd, r.usage());
                (idx, r, cost)
            })
            .collect();

        if visible.is_empty() {
            return Self::default();
        }

        visible.sort_by(|(ia, ra, _), (ib, rb, _)| {
            ra.created_at
                .cmp(&rb.created_at)
                .then_with(|| ia.cmp(ib))
        });

        let ordered_refs: Vec<(&TokenRecord, f64)> =
            visible.iter().map(|(_, r, c)| (*r, *c)).collect();
        let burst_threshold = compute_burst_threshold(&ordered_refs, recent_7d_daily_avg_usd);

        let mut total_cost = 0.0;
        let mut expensive_cost = 0.0;
        let mut subagent_cost = 0.0;
        let mut cost_last_30m = 0.0;
        let mut latest_ts_seen = 0i64;

        let mut chains: HashMap<(String, String, String), ChainState> = HashMap::new();
        let mut sessions: HashMap<String, SessionAgg> = HashMap::new();
        let mut request_tags: HashMap<String, Vec<RequestTag>> = HashMap::new();

        let cooldown_secs = config.burst_cooldown_mins.max(1) * 60;

        for &(_, r, cost) in &visible {
            total_cost += cost;
            latest_ts_seen = latest_ts_seen.max(r.created_at);
            if now_ts - r.created_at <= 1800 && r.created_at <= now_ts + 60 {
                cost_last_30m += cost;
            }
            let price = config.get_model_price(&r.model);
            if is_expensive_model(&price) {
                expensive_cost += cost;
            }

            let is_sub = r.is_subagent();
            if is_sub {
                subagent_cost += cost;
            }

            let sid = if r.session_id.trim().is_empty() {
                format!("{}:{}", r.app_type, r.request_id)
            } else {
                r.session_id.clone()
            };
            let agent_id = r.agent_chain_id();
            let model_norm = StatsEngine::canonical_model_id(&r.model);

            let sess = sessions
                .entry(sid.clone())
                .or_insert_with(|| SessionAgg::new(r.app_type.clone(), r.model.clone()));
            sess.req_count += 1;
            sess.session_cost_usd += cost;
            sess.last_ts = sess.last_ts.max(r.created_at);
            if is_sub {
                sess.subagent_cost_usd += cost;
                request_tags
                    .entry(r.request_id.clone())
                    .or_default()
                    .push(RequestTag::Subagent);
            }

            // 父会话级 Burst 窗口（含子代理费用）
            sess.burst_window.push_back((r.created_at, cost));
            sess.burst_window_sum += cost;
            while let Some(&(front_ts, front_cost)) = sess.burst_window.front() {
                if r.created_at - front_ts > 300 {
                    sess.burst_window.pop_front();
                    sess.burst_window_sum = (sess.burst_window_sum - front_cost).max(0.0);
                } else {
                    break;
                }
            }
            if sess.burst_window.len() >= 8
                && sess.burst_window_sum >= burst_threshold
                && r.created_at - sess.last_burst_ts >= cooldown_secs
            {
                sess.last_burst_ts = r.created_at;
                sess.last_burst = Some((
                    sess.burst_window_sum,
                    sess.burst_window.len(),
                    burst_threshold,
                    r.created_at,
                ));
                request_tags
                    .entry(r.request_id.clone())
                    .or_default()
                    .push(RequestTag::Burst);
            }

            // 仅主链参与上下文膨胀、缓存断层与 TTL 倒计时检测；纯子任务会话仍回填基础上下文占用
            if is_sub {
                if sess.main_model.is_empty() {
                    let ctx_tok = r.input_tokens + r.cache_read_tokens + r.cache_creation_tokens;
                    let win = escalate_context_window(model_context_window(&r.model), ctx_tok);
                    sess.latest_context_tokens = ctx_tok;
                    sess.effective_window = win;
                    sess.context_pct = if win > 0 {
                        ((ctx_tok as f64 / win as f64) * 100.0) as f32
                    } else {
                        0.0
                    };
                }
                continue;
            }

            sess.main_model = r.model.clone();
            if let Some(prev_m) = &sess.last_main_model_norm
                && prev_m != &model_norm
            {
                request_tags
                    .entry(r.request_id.clone())
                    .or_default()
                    .push(RequestTag::ModelSwitched);
            }
            sess.last_main_model_norm = Some(model_norm.clone());

            let context_tokens = r.input_tokens + r.cache_read_tokens + r.cache_creation_tokens;
            sess.hit_numerator += r.cache_read_tokens;
            sess.hit_denominator += context_tokens;
            let hit_rate = if context_tokens > 0 {
                r.cache_read_tokens as f64 / context_tokens as f64
            } else {
                0.0
            };

            let base_window = model_context_window(&r.model);
            let chain = chains
                .entry((sid.clone(), agent_id, model_norm.clone()))
                .or_insert_with(|| ChainState::new(base_window));

            chain.effective_window = escalate_context_window(chain.effective_window, context_tokens);
            let window = chain.effective_window;

            // 检测 /compact（有效输入骤降 >= 35%）并重置阶梯提醒锁存
            if chain.prev_context_tokens > 0
                && (context_tokens as f64) < (chain.prev_context_tokens as f64) * 0.65
            {
                chain.warned_60 = false;
                chain.warned_80 = false;
                sess.context_alert_tier = 0;
            }

            let ctx_pct = ((context_tokens as f64 / window as f64) * 100.0) as f32;
            if ctx_pct >= config.context_danger_pct {
                if !chain.warned_80 {
                    chain.warned_80 = true;
                    chain.warned_60 = true;
                    sess.context_alert_tier = 2;
                    sess.context_alert_ts = r.created_at;
                    request_tags
                        .entry(r.request_id.clone())
                        .or_default()
                        .push(RequestTag::ContextHigh {
                            pct: ctx_pct,
                            danger: true,
                        });
                }
            } else if ctx_pct >= config.context_warn_pct {
                if !chain.warned_60 {
                    chain.warned_60 = true;
                    if sess.context_alert_tier < 2 {
                        sess.context_alert_tier = 1;
                        sess.context_alert_ts = r.created_at;
                    }
                    request_tags
                        .entry(r.request_id.clone())
                        .or_default()
                        .push(RequestTag::ContextHigh {
                            pct: ctx_pct,
                            danger: false,
                        });
                }
            } else if sess.context_alert_tier > 0 && ctx_pct < config.context_warn_pct * 0.85 {
                sess.context_alert_tier = 0;
            }

            // 缓存 TTL 解析与中转自适应修正
            let supports_countdown =
                r.app_type == "claude" || model_norm.contains("claude");
            if let Some(explicit) = r.cache_ttl_secs {
                chain.ttl_secs = explicit;
                chain.explicit_ttl = true;
            }

            let gap_secs = if chain.prev_ts > 0 {
                (r.created_at - chain.prev_ts).max(0)
            } else {
                0
            };

            if supports_countdown && !chain.explicit_ttl && chain.prev_ts > 0 {
                if gap_secs > chain.ttl_secs && hit_rate >= 0.40 && chain.ttl_secs < 3600 {
                    chain.ttl_secs = 3600;
                    chain.unexplained_misses = 0;
                } else if gap_secs < chain.ttl_secs.saturating_sub(15)
                    && context_tokens >= 20_000
                    && hit_rate < 0.20
                {
                    chain.unexplained_misses = chain.unexplained_misses.saturating_add(1);
                    if chain.unexplained_misses >= 2 {
                        chain.countdown_disabled = true;
                    }
                } else if hit_rate >= 0.40 {
                    chain.unexplained_misses = 0;
                }
            }

            // 缓存断层（Cache Cliff）判定
            let write_rate = if price.cache_write > 0.0 {
                price.cache_write
            } else {
                price.input
            };
            let delta_per_m = (write_rate - price.cache_read).max(0.0);

            if chain.req_count >= 3 && !chain.recent_hit_rates.is_empty() {
                let avg_recent_hit = chain.recent_hit_rates.iter().sum::<f64>()
                    / chain.recent_hit_rates.len() as f64;
                let not_compact = (context_tokens as f64)
                    >= (chain.prev_context_tokens as f64) * 0.75;
                if avg_recent_hit > 0.70
                    && hit_rate < 0.25
                    && context_tokens >= 20_000
                    && not_compact
                {
                    let lost_tokens = (chain.prev_cache_read - r.cache_read_tokens)
                        .max(r.cache_creation_tokens)
                        .max(0);
                    let loss_usd = (lost_tokens as f64 / 1_000_000.0) * delta_per_m;
                    if loss_usd >= config.cache_cliff_min_loss_usd {
                        let reason = if gap_secs > chain.ttl_secs {
                            CliffReason::IdleOverTtl {
                                idle_secs: gap_secs,
                                ttl_secs: chain.ttl_secs,
                            }
                        } else {
                            CliffReason::Unknown
                        };
                        sess.last_cliff = Some((loss_usd, reason, r.created_at));
                        request_tags
                            .entry(r.request_id.clone())
                            .or_default()
                            .push(RequestTag::CacheCliff { loss_usd, reason });
                    }
                }
            }

            // 更新链最近命中率与状态
            chain.req_count += 1;
            chain.prev_ts = r.created_at;
            chain.prev_context_tokens = context_tokens;
            chain.prev_cache_read = r.cache_read_tokens;
            if chain.recent_hit_rates.len() >= 5 {
                chain.recent_hit_rates.pop_front();
            }
            chain.recent_hit_rates.push_back(hit_rate);

            sess.latest_context_tokens = context_tokens;
            sess.effective_window = window;
            sess.context_pct = ctx_pct;
            sess.latest_hit_rate_pct = (hit_rate * 100.0) as f32;

            // 缓存到期倒计时候选
            let prefix_tokens = r.cache_read_tokens + r.cache_creation_tokens;
            let potential_loss_usd = (prefix_tokens as f64 / 1_000_000.0) * delta_per_m;
            if supports_countdown
                && !chain.countdown_disabled
                && chain.req_count >= 3
                && prefix_tokens > 0
                && potential_loss_usd >= config.cache_cliff_min_loss_usd
            {
                let lat_secs = (r.latency_ms / 1000).max(0);
                let req_start = r.created_at - lat_secs;
                let expires_at = req_start + chain.ttl_secs - 10;
                let window_secs = if chain.ttl_secs >= 3600 { 300 } else { 90 };
                if r.created_at >= sess.countdown_last_ts {
                    sess.countdown_last_ts = r.created_at;
                    sess.countdown = Some(CountdownCandidate {
                        model: r.model.clone(),
                        expires_at,
                        ttl_secs: chain.ttl_secs,
                        window_secs,
                        potential_loss_usd,
                    });
                }
            } else if r.created_at >= sess.countdown_last_ts && chain.countdown_disabled {
                sess.countdown = None;
            }
        }

        let mut rows: Vec<SessionHealthRow> = sessions
            .into_iter()
            .map(|(session_id, s)| {
                let model = if !s.main_model.is_empty() {
                    s.main_model
                } else {
                    s.fallback_model
                };
                let avg_hit = if s.hit_denominator > 0 {
                    ((s.hit_numerator as f64 / s.hit_denominator as f64) * 100.0) as f32
                } else {
                    0.0
                };
                SessionHealthRow {
                    session_id,
                    app_type: s.app_type,
                    model,
                    latest_context_tokens: s.latest_context_tokens,
                    effective_window: s.effective_window,
                    context_pct: s.context_pct,
                    latest_hit_rate_pct: s.latest_hit_rate_pct,
                    avg_hit_rate_pct: avg_hit,
                    last_ts: s.last_ts,
                    req_count: s.req_count,
                    session_cost_usd: s.session_cost_usd,
                    subagent_cost_usd: s.subagent_cost_usd,
                    last_cliff: s.last_cliff,
                    countdown: s.countdown,
                    last_burst: s.last_burst,
                    context_alert_tier: s.context_alert_tier,
                    context_alert_ts: s.context_alert_ts,
                }
            })
            .collect();

        rows.sort_by(|a, b| b.last_ts.cmp(&a.last_ts));

        // 最近 60 分钟有活跃则输出近期 $/h 烧钱速率（基于最近 30 分钟窗口折算）
        let burn_rate_usd_per_hour = if latest_ts_seen > 0 && now_ts - latest_ts_seen <= 3600 {
            cost_last_30m * 2.0
        } else {
            0.0
        };
        let expensive_share = if total_cost > 1e-9 {
            ((expensive_cost / total_cost) * 100.0) as f32
        } else {
            0.0
        };
        let subagent_share = if total_cost > 1e-9 {
            ((subagent_cost / total_cost) * 100.0) as f32
        } else {
            0.0
        };

        Self {
            sessions: rows,
            request_tags,
            metrics: TodayHealthMetrics {
                burn_rate_usd_per_hour,
                expensive_model_cost_usd: expensive_cost,
                expensive_model_share_pct: expensive_share,
                subagent_cost_usd: subagent_cost,
                subagent_share_pct: subagent_share,
                burst_threshold_usd: burst_threshold,
            },
        }
    }

    pub fn evaluate_hud_alerts(&self, now_ts: i64, config: &HudConfig) -> HudAlertEvaluation {
        if !config.session_health_enabled {
            return HudAlertEvaluation::default();
        }

        let mut best_burst: Option<HudAlertKind> = None;
        let mut best_countdown: Option<HudAlertKind> = None;
        let mut best_ctx_danger: Option<HudAlertKind> = None;
        let mut best_cliff: Option<HudAlertKind> = None;
        let mut best_ctx_warn: Option<HudAlertKind> = None;

        let mut active_sessions_with_alert = 0usize;
        let mut any_in_countdown_window = false;
        let mut earliest_window_wait_secs: Option<i64> = None;

        for s in &self.sessions {
            let mut session_has_alert = false;

            if config.burst_alert_enabled
                && let Some((cost_5m, reqs_5m, threshold, triggered_at)) = s.last_burst
                && now_ts - triggered_at <= 180
            {
                session_has_alert = true;
                let replace = match &best_burst {
                    Some(HudAlertKind::Burst { cost_5m_usd, .. }) => cost_5m > *cost_5m_usd,
                    _ => true,
                };
                if replace {
                    best_burst = Some(HudAlertKind::Burst {
                        session_id: s.session_id.clone(),
                        app_type: s.app_type.clone(),
                        cost_5m_usd: cost_5m,
                        reqs_5m,
                        threshold_usd: threshold,
                        triggered_at,
                    });
                }
            }

            if config.cache_countdown_enabled
                && let Some(cd) = &s.countdown
            {
                let remaining = cd.expires_at - now_ts;
                if remaining > 0 {
                    if remaining <= cd.window_secs {
                        any_in_countdown_window = true;
                        session_has_alert = true;
                        let replace = match &best_countdown {
                            Some(HudAlertKind::CacheCountdown {
                                potential_loss_usd, ..
                            }) => cd.potential_loss_usd > *potential_loss_usd,
                            _ => true,
                        };
                        if replace {
                            best_countdown = Some(HudAlertKind::CacheCountdown {
                                session_id: s.session_id.clone(),
                                app_type: s.app_type.clone(),
                                model: cd.model.clone(),
                                remaining_secs: remaining,
                                ttl_secs: cd.ttl_secs,
                                potential_loss_usd: cd.potential_loss_usd,
                                expires_at: cd.expires_at,
                            });
                        }
                    } else {
                        let wait = remaining - cd.window_secs;
                        earliest_window_wait_secs = Some(match earliest_window_wait_secs {
                            Some(prev) => prev.min(wait),
                            None => wait,
                        });
                    }
                }
            }

            if s.context_alert_tier == 2 && now_ts - s.context_alert_ts <= 180 {
                session_has_alert = true;
                let replace = match &best_ctx_danger {
                    Some(HudAlertKind::ContextDanger { pct, .. }) => s.context_pct > *pct,
                    _ => true,
                };
                if replace {
                    best_ctx_danger = Some(HudAlertKind::ContextDanger {
                        session_id: s.session_id.clone(),
                        app_type: s.app_type.clone(),
                        model: s.model.clone(),
                        pct: s.context_pct,
                        context_tokens: s.latest_context_tokens,
                        window_tokens: s.effective_window,
                        last_ts: s.last_ts,
                    });
                }
            } else if s.context_alert_tier == 1 && now_ts - s.context_alert_ts <= 180 {
                session_has_alert = true;
                let replace = match &best_ctx_warn {
                    Some(HudAlertKind::ContextWarn { pct, .. }) => s.context_pct > *pct,
                    _ => true,
                };
                if replace {
                    best_ctx_warn = Some(HudAlertKind::ContextWarn {
                        session_id: s.session_id.clone(),
                        app_type: s.app_type.clone(),
                        model: s.model.clone(),
                        pct: s.context_pct,
                        context_tokens: s.latest_context_tokens,
                        window_tokens: s.effective_window,
                        last_ts: s.last_ts,
                    });
                }
            }

            if let Some((loss_usd, reason, triggered_at)) = s.last_cliff
                && now_ts - triggered_at <= 120
            {
                session_has_alert = true;
                let replace = match &best_cliff {
                    Some(HudAlertKind::CacheCliff {
                        loss_usd: prev_loss,
                        ..
                    }) => loss_usd > *prev_loss,
                    _ => true,
                };
                if replace {
                    best_cliff = Some(HudAlertKind::CacheCliff {
                        session_id: s.session_id.clone(),
                        app_type: s.app_type.clone(),
                        model: s.model.clone(),
                        loss_usd,
                        reason,
                        triggered_at,
                    });
                }
            }

            if session_has_alert {
                active_sessions_with_alert += 1;
            }
        }

        let mut tier_count = 0usize;
        for opt in [
            &best_burst,
            &best_countdown,
            &best_ctx_danger,
            &best_cliff,
            &best_ctx_warn,
        ] {
            if opt.is_some() {
                tier_count += 1;
            }
        }

        let primary = best_burst
            .or(best_countdown)
            .or(best_ctx_danger)
            .or(best_cliff)
            .or(best_ctx_warn);

        let total_alerts = tier_count.max(active_sessions_with_alert);
        let extra_count = if primary.is_some() {
            total_alerts.saturating_sub(1)
        } else {
            0
        };

        let next_repaint_after = if any_in_countdown_window {
            Some(Duration::from_secs(1))
        } else {
            earliest_window_wait_secs.map(|w| Duration::from_secs(w.max(1) as u64))
        };

        HudAlertEvaluation {
            primary,
            extra_count,
            next_repaint_after,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_rec(
        req_id: &str,
        sid: &str,
        app: &str,
        model: &str,
        inp: i64,
        cr: i64,
        cw: i64,
        ts: i64,
    ) -> TokenRecord {
        TokenRecord {
            request_id: req_id.to_string(),
            session_id: sid.to_string(),
            app_type: app.to_string(),
            model: model.to_string(),
            reasoning_effort: String::new(),
            input_tokens: inp,
            output_tokens: 500,
            cache_read_tokens: cr,
            cache_creation_tokens: cw,
            total_tokens: inp + 500 + cr + cw,
            total_cost_usd: 0.0,
            latency_ms: 2000,
            created_at: ts,
            cache_ttl_secs: None,
        }
    }

    #[test]
    fn test_context_bloat_compact_reset_and_window_escalation() {
        let mut cfg = HudConfig::default();
        cfg.visible_tools.insert("claude".into(), true);
        cfg.visible_tools.insert("codex".into(), true);

        // 1. 200K 模型在 60% / 80% 各报一次，compact 后重置，再次膨胀重新告警
        let records = vec![
            mk_rec("r1", "s1", "claude", "claude-sonnet-4-6", 80_000, 0, 0, 1000),
            mk_rec("r2", "s1", "claude", "claude-sonnet-4-6", 125_000, 0, 0, 1010), // 62.5% -> warn
            mk_rec("r3", "s1", "claude", "claude-sonnet-4-6", 140_000, 0, 0, 1020), // same tier -> suppressed
            mk_rec("r4", "s1", "claude", "claude-sonnet-4-6", 165_000, 0, 0, 1030), // 82.5% -> danger
            mk_rec("r5", "s1", "claude", "claude-sonnet-4-6", 40_000, 0, 0, 1040),  // compact reset
            mk_rec("r6", "s1", "claude", "claude-sonnet-4-6", 130_000, 0, 0, 1050), // warn again!
            // 2. 观测输入超过目录 200K 窗口 -> 自动升档到 400K/1M，不误报 80%
            mk_rec("x1", "s2", "codex", "gpt-5", 220_000, 0, 0, 1060),
        ];

        let snap = SessionHealthSnapshot::build_with_now(&records, &cfg, None, 1065);
        assert!(matches!(
            snap.request_tags.get("r2").and_then(|v| v.first()),
            Some(RequestTag::ContextHigh { danger: false, .. })
        ));
        assert!(!snap.request_tags.contains_key("r3"));
        assert!(matches!(
            snap.request_tags.get("r4").and_then(|v| v.first()),
            Some(RequestTag::ContextHigh { danger: true, .. })
        ));
        assert!(matches!(
            snap.request_tags.get("r6").and_then(|v| v.first()),
            Some(RequestTag::ContextHigh { danger: false, .. })
        ));

        let s2 = snap.sessions.iter().find(|s| s.session_id == "s2").unwrap();
        assert_eq!(s2.effective_window, 400_000);
        assert!(s2.context_pct < 60.0);
        assert_eq!(s2.context_alert_tier, 0);
    }

    #[test]
    fn test_cache_cliff_subagent_isolation_and_model_switch() {
        let mut cfg = HudConfig::default();
        cfg.visible_tools.insert("claude".into(), true);

        let mut records = vec![
            mk_rec("claude_m1", "s1", "claude", "claude-opus-4-6", 10_000, 90_000, 0, 1000),
            mk_rec("claude_m2", "s1", "claude", "claude-opus-4-6", 10_000, 90_000, 0, 1020),
            mk_rec("claude_m3", "s1", "claude", "claude-opus-4-6", 10_000, 90_000, 0, 1040),
            // 子代理冷启动夹杂进来，绝不能污染主链
            mk_rec("claude_agent-a99_1050_1", "s1", "claude", "claude-haiku-4-5", 15_000, 0, 0, 1050),
            // 切换到 Sonnet 属于换模型新链冷启动，只标记 ModelSwitched，不报 CacheCliff
            mk_rec("claude_m4", "s1", "claude", "claude-sonnet-4-6", 90_000, 0, 0, 1060),
            // 回到 Opus 主链且停顿超过 300s TTL 导致命中率暴跌 -> 触发 CacheCliff(IdleOverTtl)
            mk_rec("claude_m5", "s1", "claude", "claude-opus-4-6", 10_000, 0, 90_000, 1400),
        ];
        records[0].cache_ttl_secs = Some(300);

        let snap = SessionHealthSnapshot::build_with_now(&records, &cfg, None, 1420);
        assert!(snap
            .request_tags
            .get("claude_agent-a99_1050_1")
            .is_some_and(|t| t.contains(&RequestTag::Subagent)));
        assert!(snap
            .request_tags
            .get("claude_m4")
            .is_some_and(|t| t.contains(&RequestTag::ModelSwitched)));
        assert!(!snap
            .request_tags
            .get("claude_m4")
            .is_some_and(|t| t.iter().any(|x| matches!(x, RequestTag::CacheCliff { .. }))));

        let m5_tags = snap.request_tags.get("claude_m5").unwrap();
        assert!(m5_tags.iter().any(|t| matches!(
            t,
            RequestTag::CacheCliff {
                reason: CliffReason::IdleOverTtl { ttl_secs: 300, .. },
                loss_usd,
            } if *loss_usd >= 0.10
        )));

        let eval = snap.evaluate_hud_alerts(1430, &cfg);
        assert!(matches!(eval.primary, Some(HudAlertKind::CacheCliff { .. })));
        // 超过 2 分钟后 CacheCliff 徽章自动消失
        let eval_expired = snap.evaluate_hud_alerts(1530, &cfg);
        assert!(!matches!(
            eval_expired.primary,
            Some(HudAlertKind::CacheCliff { .. })
        ));
    }

    #[test]
    fn test_ttl_countdown_adaptive_relay_and_wakeup() {
        let mut cfg = HudConfig::default();
        cfg.visible_tools.insert("claude".into(), true);

        // 中转未带 ephemeral_5m/1h 字段，但在间隔 > 300s (400s) 后仍然高命中 -> 自适应升档为 1 小时 TTL
        let records = vec![
            mk_rec("r1", "s1", "claude", "claude-opus-4-6", 5_000, 95_000, 0, 1000),
            mk_rec("r2", "s1", "claude", "claude-opus-4-6", 5_000, 95_000, 0, 1400),
            mk_rec("r3", "s1", "claude", "claude-opus-4-6", 5_000, 95_000, 0, 1450),
        ];

        let snap = SessionHealthSnapshot::build_with_now(&records, &cfg, None, 1460);
        let cd = snap.sessions[0].countdown.as_ref().unwrap();
        assert_eq!(cd.ttl_secs, 3600);
        assert_eq!(cd.window_secs, 300);

        // 还未进入最后 5 分钟窗口：不展示徽章，但返回精准唤醒时间
        let eval_early = snap.evaluate_hud_alerts(2000, &cfg);
        assert!(eval_early.primary.is_none());
        assert!(eval_early.next_repaint_after.is_some());

        // 进入最后 5 分钟窗口：展示倒计时，每秒唤醒
        let eval_win = snap.evaluate_hud_alerts(cd.expires_at - 120, &cfg);
        assert!(matches!(
            eval_win.primary,
            Some(HudAlertKind::CacheCountdown {
                remaining_secs: 120,
                ..
            })
        ));
        assert_eq!(eval_win.next_repaint_after, Some(Duration::from_secs(1)));

        // 到期后停止重绘并撤回徽章
        let eval_done = snap.evaluate_hud_alerts(cd.expires_at + 1, &cfg);
        assert!(eval_done.primary.is_none());
        assert!(eval_done.next_repaint_after.is_none());

        // 若未超 TTL 却连续两次无故未命中 -> 关闭该链倒计时
        let unstable = vec![
            mk_rec("u1", "s2", "claude", "claude-opus-4-6", 5_000, 95_000, 0, 1000),
            mk_rec("u2", "s2", "claude", "claude-opus-4-6", 90_000, 0, 0, 1060),
            mk_rec("u3", "s2", "claude", "claude-opus-4-6", 90_000, 0, 0, 1120),
        ];
        let snap_unstable = SessionHealthSnapshot::build_with_now(&unstable, &cfg, None, 1130);
        assert!(snap_unstable.sessions[0].countdown.is_none());
    }

    #[test]
    fn test_burst_hybrid_baseline_priority_and_cooldown() {
        let mut cfg = HudConfig::default();
        cfg.visible_tools.insert("codex".into(), true);

        // 构造 8 条 5 分钟内高频高额请求（单条总费用 ~0.35 * 8 = 2.80 >= $2.00 默认绝对下限）
        let mut records = Vec::new();
        for i in 0..8 {
            let mut r = mk_rec(
                &format!("b{}", i),
                "s-burst",
                "codex",
                "gpt-5.4",
                100_000,
                0,
                0,
                2000 + i * 10,
            );
            r.total_cost_usd = 0.35;
            records.push(r);
        }
        // 冷却期内再来 8 条不应重复触发
        for i in 0..8 {
            let mut r = mk_rec(
                &format!("b_cool_{}", i),
                "s-burst",
                "codex",
                "gpt-5.4",
                100_000,
                0,
                0,
                2200 + i * 10,
            );
            r.total_cost_usd = 0.35;
            records.push(r);
        }

        let snap = SessionHealthSnapshot::build_with_now(&records, &cfg, None, 2280);
        assert!(snap
            .request_tags
            .get("b7")
            .is_some_and(|t| t.contains(&RequestTag::Burst)));
        assert!(!snap
            .request_tags
            .get("b_cool_7")
            .is_some_and(|t| t.contains(&RequestTag::Burst)));

        let eval = snap.evaluate_hud_alerts(2100, &cfg);
        assert!(matches!(eval.primary, Some(HudAlertKind::Burst { .. })));
    }
}
