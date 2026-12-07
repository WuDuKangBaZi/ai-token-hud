use eframe::egui;
use egui::{Frame, Margin, RichText, Rounding, Stroke, Vec2};

use crate::app::TokenHudApp;
use crate::efficiency::{compute_what_if, SessionWasteTag};
use crate::range_stats::RangePreset;
use crate::stats::StatsEngine;
use crate::theme::{self, ThemeTokens};
use crate::ui::icons::{self, Icon};
use crate::ui::{pill_badge, pill_tab, toggle_switch};

/// 导航页 7：省钱与效率诊断 + What-If 模型替换模拟器
pub fn render_efficiency_page(app: &mut TokenHudApp, ui: &mut egui::Ui, t: &ThemeTokens) {
    let lang = app.config.lang();

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(lang.tr(
                "省钱与效率诊断 · What-If 降本模拟器",
                "Savings & Efficiency Diagnostics · What-If Simulator",
            ))
            .size(14.5)
            .strong()
            .color(t.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icons::action_button(
                ui,
                Icon::Refresh,
                lang.tr("刷新诊断", "Refresh"),
                t.accent,
                t.accent_soft,
                t.row_hover,
                t.accent,
                t.control_rounding,
            )
            .clicked()
            {
                app.refresh_efficiency();
            }
        });
    });

    ui.add_space(5.0);

    // 顶部时间区间条
    let mut range_changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        let presets = [
            (RangePreset::Hours24, lang.tr("24小时", "24h")),
            (RangePreset::Today, lang.tr("今天", "Today")),
            (RangePreset::Yesterday, lang.tr("昨天", "Yesterday")),
            (RangePreset::ThisWeek, lang.tr("本周", "This Week")),
            (RangePreset::Week7Days, lang.tr("近7天", "7 Days")),
            (RangePreset::ThisMonth, lang.tr("本月", "This Month")),
            (RangePreset::Month30Days, lang.tr("近30天", "30 Days")),
            (RangePreset::All, lang.tr("全部", "All Time")),
        ];
        for (p, label) in presets {
            if pill_tab(ui, app.efficiency_preset == p, label, t).clicked() {
                app.efficiency_preset = p;
                app.efficiency_custom_start = None;
                app.efficiency_custom_end = None;
                range_changed = true;
            }
        }
        if app.calendar_state.range_preset == RangePreset::Custom
            && app.calendar_state.custom_start_date.is_some()
            && pill_tab(
                ui,
                app.efficiency_preset == RangePreset::Custom,
                lang.tr("同步日历自定义", "Calendar Custom"),
                t,
            )
            .clicked()
        {
            app.efficiency_preset = RangePreset::Custom;
            app.efficiency_custom_start = app.calendar_state.custom_start_date;
            app.efficiency_custom_end = app.calendar_state.custom_end_date;
            range_changed = true;
        }
        if !app.cached_efficiency.range_text.is_empty() {
            ui.add_space(4.0);
            pill_badge(ui, &app.cached_efficiency.range_text, t.accent, t);
        }
    });
    if range_changed {
        app.refresh_efficiency();
    }

    ui.add_space(8.0);

    // ================= 区块 1：周期缓存净收益总览（模型级全区间） =================
    let sum = app.cached_efficiency.summary.clone();
    ui.columns(4, |cols| {
        let kpi = |ui: &mut egui::Ui, title: &str, value: String, sub: String, accent: egui::Color32| {
            let resp = theme::card_with(t).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(title).size(10.8).color(t.text_muted));
                ui.add_space(3.0);
                ui.label(RichText::new(value).font(theme::mono(16.0)).strong().color(accent));
                ui.add_space(2.0);
                ui.label(RichText::new(sub).size(10.0).color(t.text_dim));
            });
            theme::paint_surface_accents(ui.painter(), resp.response.rect.shrink(0.5), t);
        };

        kpi(
            &mut cols[0],
            lang.tr("表价总花费 (模型级)", "Catalog Spend (All Days)"),
            app.config.format_cost(sum.total_catalog_cost_usd),
            if lang.is_en() {
                format!("{} requests (catalog rates)", sum.total_requests)
            } else {
                format!("{} 次请求 (按官方单价重算)", sum.total_requests)
            },
            t.cost_gold,
        );

        let net_col = if sum.net_cache_saved_usd >= 0.0 {
            t.success
        } else {
            t.danger
        };
        kpi(
            &mut cols[1],
            lang.tr("缓存净省钱 (5m 档估算)", "Net Cache Saved (5m Est.)"),
            app.config.format_cost(sum.net_cache_saved_usd),
            if lang.is_en() {
                format!(
                    "Read +{} / Write -{}",
                    app.config.format_cost(sum.cache_read_saved_usd),
                    app.config.format_cost(sum.cache_write_overhead_usd)
                )
            } else {
                format!(
                    "读取省 {} · 写入溢价 {}",
                    app.config.format_cost(sum.cache_read_saved_usd),
                    app.config.format_cost(sum.cache_write_overhead_usd)
                )
            },
            net_col,
        );

        let hit_col = if sum.cache_hit_rate_pct >= 65.0 {
            t.success
        } else if sum.cache_hit_rate_pct >= 35.0 {
            t.accent
        } else {
            t.warning
        };
        kpi(
            &mut cols[2],
            lang.tr("有效缓存命中率", "Effective Cache Hit"),
            format!("{:.1}%", sum.cache_hit_rate_pct),
            lang.tr("缓存读取占总输入比例", "Cache read share of prompt")
                .to_string(),
            hit_col,
        );

        kpi(
            &mut cols[3],
            lang.tr("高单价模型占比", "Expensive Model Share"),
            format!("{:.1}%", sum.expensive_model_share_pct),
            if lang.is_en() {
                format!(
                    "{} · Avg {}/req",
                    app.config.format_cost(sum.expensive_model_cost_usd),
                    app.config.format_cost(sum.avg_cost_per_req_usd)
                )
            } else {
                format!(
                    "{} · 均价 {}/次",
                    app.config.format_cost(sum.expensive_model_cost_usd),
                    app.config.format_cost(sum.avg_cost_per_req_usd)
                )
            },
            if sum.expensive_model_share_pct >= 60.0 {
                t.purple
            } else {
                t.text_primary
            },
        );
    });

    ui.add_space(8.0);

    // ================= 区块 2：今日单请求实时健康补充（显式标注仅统计今日） =================
    let hm = &app.session_health.metrics;
    let today_cliff_loss_usd: f64 = app
        .session_health
        .request_tags
        .values()
        .flatten()
        .filter_map(|tag| match tag {
            crate::session_health::RequestTag::CacheCliff { loss_usd, .. } => Some(*loss_usd),
            _ => None,
        })
        .sum();
    let today_alert_sessions = app
        .session_health
        .sessions
        .iter()
        .filter(|s| s.context_alert_tier > 0 || s.last_cliff.is_some() || s.last_burst.is_some())
        .count();
    let health_card = theme::card_with(t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(
                RichText::new(lang.tr(
                    "今日单请求健康快照",
                    "Today's Per-Request Health",
                ))
                .size(12.0)
                .strong()
                .color(t.text_primary),
            );
            pill_badge(
                ui,
                lang.tr("仅统计今日明细", "Today Only"),
                t.accent,
                t,
            );
            pill_badge(
                ui,
                &if lang.is_en() {
                    format!(
                        "Cliff Loss {}",
                        app.config.format_cost(today_cliff_loss_usd)
                    )
                } else {
                    format!(
                        "今日断层损失 {}",
                        app.config.format_cost(today_cliff_loss_usd)
                    )
                },
                if today_cliff_loss_usd >= 0.10 {
                    t.danger
                } else {
                    t.text_secondary
                },
                t,
            );
            pill_badge(
                ui,
                &if lang.is_en() {
                    format!(
                        "Subagents {:.0}% ({})",
                        hm.subagent_share_pct,
                        app.config.format_cost(hm.subagent_cost_usd)
                    )
                } else {
                    format!(
                        "子代理 {:.0}% ({})",
                        hm.subagent_share_pct,
                        app.config.format_cost(hm.subagent_cost_usd)
                    )
                },
                t.purple,
                t,
            );
            if hm.burn_rate_usd_per_hour >= 0.01 {
                pill_badge(
                    ui,
                    &if lang.is_en() {
                        format!("Burn {}/h", app.config.format_cost(hm.burn_rate_usd_per_hour))
                    } else {
                        format!("烧钱速率 {}/h", app.config.format_cost(hm.burn_rate_usd_per_hour))
                    },
                    t.warning,
                    t,
                );
            }
            if today_alert_sessions > 0 {
                pill_badge(
                    ui,
                    &if lang.is_en() {
                        format!("{} Alert Session(s)", today_alert_sessions)
                    } else {
                        format!("{} 个预警会话", today_alert_sessions)
                    },
                    t.warning,
                    t,
                );
            }
        });
    });
    theme::paint_surface_accents(ui.painter(), health_card.response.rect.shrink(0.5), t);

    ui.add_space(8.0);

    // ================= 区块 3：What-If 模型替换降本模拟器（模型级全区间） =================
    let models_snapshot = app.cached_efficiency.models.clone();
    let wif_card = theme::card_with(t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(
                RichText::new(lang.tr(
                    "What-If 模型替换降本模拟器",
                    "What-If Model Replacement Simulator",
                ))
                .size(12.5)
                .strong()
                .color(t.text_primary),
            );
            ui.label(
                RichText::new(lang.tr(
                    "按相同 Token 量估算（未计跨家族分词器与输出长度差异）",
                    "Estimated on identical token counts (cross-family tokenizer/length differences not modeled)",
                ))
                .size(10.2)
                .color(t.text_dim),
            );
        });

        ui.add_space(6.0);
        if models_snapshot.is_empty() {
            ui.label(
                RichText::new(lang.tr(
                    "当前区间无可用模型调用记录",
                    "No model usage in the selected range",
                ))
                .size(11.0)
                .color(t.text_muted),
            );
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                ui.label(
                    RichText::new(lang.tr("待替换源模型:", "Source Models:"))
                        .size(11.0)
                        .color(t.text_secondary),
                );
                if pill_tab(ui, false, lang.tr("仅选高价", "Expensive"), t).clicked() {
                    app.what_if_selected_models.clear();
                    for m in &models_snapshot {
                        if m.is_expensive {
                            app.what_if_selected_models.insert(m.model.clone());
                        }
                    }
                }
                if pill_tab(ui, false, lang.tr("全选", "All"), t).clicked() {
                    for m in &models_snapshot {
                        app.what_if_selected_models.insert(m.model.clone());
                    }
                }
                if pill_tab(ui, false, lang.tr("清空", "None"), t).clicked() {
                    app.what_if_selected_models.clear();
                }

                for m in &models_snapshot {
                    let selected = app.what_if_selected_models.contains(&m.model);
                    let lbl = if m.is_expensive {
                        format!("★ {} ({})", m.display_name, app.config.format_cost(m.catalog_cost_usd))
                    } else {
                        format!("{} ({})", m.display_name, app.config.format_cost(m.catalog_cost_usd))
                    };
                    if pill_tab(ui, selected, &lbl, t)
                        .on_hover_text(if lang.is_en() {
                            format!(
                                "{} reqs · Net Cache {} (Read +{} / Write -{}) · Window {}",
                                m.request_count,
                                app.config.format_cost(m.net_cache_saved_usd),
                                app.config.format_cost(m.cache_saved_usd),
                                app.config.format_cost(m.cache_write_overhead_usd),
                                StatsEngine::format_compact(m.context_window),
                            )
                        } else {
                            format!(
                                "{} 次请求 · 缓存净省 {} (读省 {} / 写溢价 {}) · 窗口 {}",
                                m.request_count,
                                app.config.format_cost(m.net_cache_saved_usd),
                                app.config.format_cost(m.cache_saved_usd),
                                app.config.format_cost(m.cache_write_overhead_usd),
                                StatsEngine::format_compact(m.context_window),
                            )
                        })
                        .clicked()
                    {
                        if selected {
                            app.what_if_selected_models.remove(&m.model);
                        } else {
                            app.what_if_selected_models.insert(m.model.clone());
                        }
                    }
                }
            });

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                ui.label(
                    RichText::new(lang.tr("目标替代模型:", "Target Model:"))
                        .size(11.0)
                        .color(t.text_secondary),
                );
                for (id, lbl) in [
                    ("claude-sonnet-4-5", "Sonnet 4.5"),
                    ("gemini-3.8-flash-high", "Gemini Flash"),
                    ("deepseek-chat", "DeepSeek"),
                    ("gpt-5-mini", "GPT-5 Mini"),
                ] {
                    if pill_tab(ui, app.what_if_target_model.trim() == id, lbl, t).clicked() {
                        app.what_if_target_model = id.to_string();
                    }
                }
                ui.add(
                    egui::TextEdit::singleline(&mut app.what_if_target_model)
                        .desired_width(185.0)
                        .hint_text("model id..."),
                );
            });

            let wif = compute_what_if(
                &models_snapshot,
                &app.what_if_selected_models,
                &app.what_if_target_model,
                &app.config,
            );
            ui.add_space(8.0);

            if wif.items.is_empty() {
                ui.label(
                    RichText::new(lang.tr(
                        "请至少勾选一个源模型并填写有效目标模型",
                        "Select at least one source model and a valid target model",
                    ))
                    .size(11.0)
                    .color(t.text_muted),
                );
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    pill_badge(
                        ui,
                        &if lang.is_en() {
                            format!("Original: {}", app.config.format_cost(wif.total_original_usd))
                        } else {
                            format!("原表价花费: {}", app.config.format_cost(wif.total_original_usd))
                        },
                        t.cost_gold,
                        t,
                    );
                    pill_badge(
                        ui,
                        &if lang.is_en() {
                            format!(
                                "Optimistic (Same Cache): {} (Save {} / {:.1}%)",
                                app.config.format_cost(wif.total_optimistic_usd),
                                app.config.format_cost(wif.optimistic_saved_usd),
                                wif.optimistic_saved_pct
                            )
                        } else {
                            format!(
                                "乐观 (保持命中率): {} (省 {} / {:.1}%)",
                                app.config.format_cost(wif.total_optimistic_usd),
                                app.config.format_cost(wif.optimistic_saved_usd),
                                wif.optimistic_saved_pct
                            )
                        },
                        if wif.optimistic_saved_usd >= 0.0 {
                            t.success
                        } else {
                            t.danger
                        },
                        t,
                    );
                    pill_badge(
                        ui,
                        &if lang.is_en() {
                            format!(
                                "Conservative (No Cache): {} (Save {} / {:.1}%)",
                                app.config.format_cost(wif.total_conservative_usd),
                                app.config.format_cost(wif.conservative_saved_usd),
                                wif.conservative_saved_pct
                            )
                        } else {
                            format!(
                                "保守 (无缓存重算): {} (省 {} / {:.1}%)",
                                app.config.format_cost(wif.total_conservative_usd),
                                app.config.format_cost(wif.conservative_saved_usd),
                                wif.conservative_saved_pct
                            )
                        },
                        if wif.conservative_saved_usd >= 0.0 {
                            t.accent
                        } else {
                            t.warning
                        },
                        t,
                    );
                });

                if wif.any_window_too_small {
                    ui.add_space(5.0);
                    Frame::none()
                        .fill(theme::with_alpha(t.warning, 24))
                        .stroke(Stroke::new(1.0, theme::with_alpha(t.warning, 120)))
                        .rounding(Rounding::same(t.control_rounding))
                        .inner_margin(Margin::symmetric(8.0, 5.0))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(if lang.is_en() {
                                    format!(
                                        "⚠ Target model {} ({} context window) is smaller than observed prompt peaks in selected models — full replacement may not fit.",
                                        wif.target_display_name,
                                        StatsEngine::format_compact(wif.target_context_window)
                                    )
                                } else {
                                    format!(
                                        "⚠ 目标模型 {} 的上下文窗口 ({}) 小于部分已观测单次请求上下文峰值，存在无法直接平替的风险。",
                                        wif.target_display_name,
                                        StatsEngine::format_compact(wif.target_context_window)
                                    )
                                })
                                .size(10.8)
                                .color(t.warning),
                            );
                        });
                }

                ui.add_space(5.0);
                for item in &wif.items {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        ui.label(
                            RichText::new(&item.display_name)
                                .size(10.8)
                                .color(t.text_primary),
                        );
                        let line = if lang.is_en() {
                            format!(
                                "Orig {} -> Opt {} / Cons {}",
                                app.config.format_cost(item.original_cost_usd),
                                app.config.format_cost(item.optimistic_cost_usd),
                                app.config.format_cost(item.conservative_cost_usd),
                            )
                        } else {
                            format!(
                                "原 {} -> 乐观 {} / 保守 {}",
                                app.config.format_cost(item.original_cost_usd),
                                app.config.format_cost(item.optimistic_cost_usd),
                                app.config.format_cost(item.conservative_cost_usd),
                            )
                        };
                        ui.label(
                            RichText::new(line)
                                .font(theme::mono(10.5))
                                .color(t.text_secondary),
                        );
                        if item.window_too_small
                            && let Some(peak) = item.observed_max_prompt_tokens
                        {
                            pill_badge(
                                ui,
                                &format!(
                                    "{} {}",
                                    lang.tr("超窗口", "Window Exceeded"),
                                    StatsEngine::format_compact(peak)
                                ),
                                t.warning,
                                t,
                            );
                        }
                    });
                }
            }
        }
    });
    theme::paint_surface_accents(ui.painter(), wif_card.response.rect.shrink(0.5), t);

    ui.add_space(8.0);

    // ================= 区块 4：Top 低效 / 高消耗会话诊断榜（会话级明细） =================
    let report = &app.cached_efficiency;
    let sess_card = theme::card_with(t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(
                RichText::new(lang.tr(
                    "低效与高消耗会话诊断榜 (按区间合并后判定)",
                    "Session Efficiency & Waste Leaderboard",
                ))
                .size(12.5)
                .strong()
                .color(t.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(
                    RichText::new(lang.tr("仅看异常会话", "Flagged Only"))
                        .size(11.0)
                        .color(t.text_secondary),
                );
                let _ = toggle_switch(ui, &mut app.efficiency_only_flagged, t);
            });
        });

        if report.total_active_days > 0
            && (report.has_rollup_only_history
                || report.session_covered_days < report.total_active_days)
        {
            ui.add_space(4.0);
            Frame::none()
                .fill(theme::with_alpha(t.warning, 20))
                .stroke(Stroke::new(1.0, theme::with_alpha(t.warning, 100)))
                .rounding(Rounding::same(t.control_rounding))
                .inner_margin(Margin::symmetric(8.0, 4.0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(if lang.is_en() {
                            format!(
                                "Session leaderboard covers {}/{} active day(s) in range (earlier daily rollups lack session_id).",
                                report.session_covered_days, report.total_active_days
                            )
                        } else {
                            format!(
                                "会话榜覆盖区间内 {} / {} 个活跃日（更早的日汇总表不含 session_id，已完整计入上方模型级总览）。",
                                report.session_covered_days, report.total_active_days
                            )
                        })
                        .size(10.5)
                        .color(t.warning),
                    );
                });
        }

        ui.add_space(6.0);
        let filtered: Vec<_> = report
            .sessions
            .iter()
            .filter(|s| !app.efficiency_only_flagged || !s.tags.is_empty())
            .collect();

        if filtered.is_empty() {
            ui.label(
                RichText::new(lang.tr(
                    "当前区间暂无匹配的会话诊断记录",
                    "No matching session diagnostics in the selected range",
                ))
                .size(11.0)
                .color(t.text_muted),
            );
        } else {
            for row in filtered.iter().take(25) {
                let row_frame = Frame::none()
                    .fill(theme::with_alpha(t.input_bg, 140))
                    .stroke(Stroke::new(1.0, t.border_subtle))
                    .rounding(Rounding::same(t.control_rounding))
                    .inner_margin(Margin::symmetric(10.0, 7.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.spacing_mut().item_spacing.y = 4.0;
                            let tc = theme::tool_color(&row.app_type);
                            pill_badge(
                                ui,
                                theme::tool_short_name(&row.app_type, &row.app_type),
                                tc,
                                t,
                            );
                            let title = row
                                .session_title
                                .as_deref()
                                .filter(|s| !s.is_empty())
                                .unwrap_or(&row.session_id);
                            ui.label(
                                RichText::new(format!("{} · {}", row.project_name, title))
                                    .size(11.5)
                                    .strong()
                                    .color(t.text_primary),
                            );
                            ui.label(
                                RichText::new(&row.display_model)
                                    .font(theme::mono(10.5))
                                    .color(t.accent),
                            );

                            for tag in &row.tags {
                                match tag {
                                    SessionWasteTag::CacheWriteInverted { overhead_usd, saved_usd } => {
                                        pill_badge(
                                            ui,
                                            lang.tr("写缓存倒挂", "Write Inverted"),
                                            t.danger,
                                            t,
                                        )
                                        .on_hover_text(if lang.is_en() {
                                            format!(
                                                "5m-tier write overhead {} exceeded read savings {}",
                                                app.config.format_cost(*overhead_usd),
                                                app.config.format_cost(*saved_usd)
                                            )
                                        } else {
                                            format!(
                                                "按 5 分钟档估算：写缓存溢价 {} 高于缓存读取省钱 {}",
                                                app.config.format_cost(*overhead_usd),
                                                app.config.format_cost(*saved_usd)
                                            )
                                        });
                                    }
                                    SessionWasteTag::HeavyLowCache {
                                        prompt_tokens,
                                        is_peak,
                                        hit_rate_pct,
                                    } => {
                                        pill_badge(
                                            ui,
                                            lang.tr("重上下文低命中", "Heavy + Low Hit"),
                                            t.warning,
                                            t,
                                        )
                                        .on_hover_text(if lang.is_en() {
                                            format!(
                                                "{} context {} with only {:.1}% cache hit",
                                                if *is_peak { "Peak" } else { "Avg" },
                                                StatsEngine::format_compact(*prompt_tokens),
                                                hit_rate_pct
                                            )
                                        } else {
                                            format!(
                                                "{}输入上下文达 {}，但缓存命中仅 {:.1}%",
                                                if *is_peak { "峰值" } else { "均次" },
                                                StatsEngine::format_compact(*prompt_tokens),
                                                hit_rate_pct
                                            )
                                        });
                                    }
                                    SessionWasteTag::LowCacheHit { hit_rate_pct } => {
                                        pill_badge(
                                            ui,
                                            lang.tr("低缓存命中", "Low Cache Hit"),
                                            t.warning,
                                            t,
                                        )
                                        .on_hover_text(format!("{:.1}%", hit_rate_pct));
                                    }
                                    SessionWasteTag::HighAvgCost { avg_cost_usd } => {
                                        pill_badge(
                                            ui,
                                            lang.tr("单次均价偏高", "High Avg/Req"),
                                            t.purple,
                                            t,
                                        )
                                        .on_hover_text(app.config.format_cost(*avg_cost_usd));
                                    }
                                }
                            }
                        });

                        ui.add_space(3.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            let ctx_lbl = if row.prompt_is_peak {
                                lang.tr("峰值上下文", "Peak Ctx")
                            } else {
                                lang.tr("均次上下文", "Avg Ctx")
                            };
                            ui.label(
                                RichText::new(format!(
                                    "{}: {}  |  {}: {:.1}%  |  {}: {}  |  {}: {} ({} reqs, {}/req)",
                                    ctx_lbl,
                                    StatsEngine::format_compact(row.prompt_context_tokens),
                                    lang.tr("命中", "Hit"),
                                    row.cache_hit_rate_pct,
                                    lang.tr("净省", "Net Saved"),
                                    app.config.format_cost(row.net_cache_saved_usd),
                                    lang.tr("表价", "Catalog"),
                                    app.config.format_cost(row.catalog_cost_usd),
                                    row.request_count,
                                    app.config.format_cost(row.avg_cost_per_req_usd),
                                ))
                                .font(theme::mono(10.5))
                                .color(t.text_secondary),
                            );
                        });
                    });
                let _ = row_frame;
                ui.add_space(4.0);
            }
        }
    });
    theme::paint_surface_accents(ui.painter(), sess_card.response.rect.shrink(0.5), t);
}
