use std::time::Instant;
use chrono::TimeZone;
use eframe::egui;
use egui::{Frame, Margin, Pos2, Rect, RichText, Rounding, Sense, Stroke, Vec2};

use crate::app::TokenHudApp;
use crate::collector::TokenCollector;
use crate::stats::StatsEngine;
use crate::theme::{self, ThemeTokens};
use crate::ui::icons::{self, Icon};
use crate::ui::{pill_badge, pill_tab, render_cell};

pub fn render_flyout(app: &mut TokenHudApp, ui: &mut egui::Ui, ctx: &egui::Context, t: &ThemeTokens) {
    let lang = app.config.lang();
    let screen = ctx.screen_rect();
    let is_bottom = app.is_bottom_dock();

    let bar_rect = app.hud_bar_rect(screen);
    let flyout_rect = if is_bottom {
        Rect::from_min_max(
            screen.min,
            Pos2::new(screen.max.x, (bar_rect.min.y - 4.0).max(screen.min.y + 80.0)),
        )
    } else {
        Rect::from_min_max(
            Pos2::new(screen.min.x, (bar_rect.max.y + 4.0).min(screen.max.y)),
            screen.max,
        )
    };

    // 非固定状态下：移出横条与面板区域 220ms 后自动优雅收起（拖拽调高度时保持开启）
    if !app.flyout_pinned && app.flyout_resize_anchor.is_none() {
        let pointer_inside = ctx.input(|i| {
            i.pointer
                .hover_pos()
                .is_some_and(|pos| bar_rect.expand(3.0).contains(pos) || flyout_rect.expand(3.0).contains(pos))
        });
        if pointer_inside {
            app.cost_dropdown_hover_time = Some(Instant::now());
        } else if let Some(last_t) = app.cost_dropdown_hover_time {
            if last_t.elapsed().as_millis() > 220 {
                app.cost_dropdown_open = false;
                app.cost_dropdown_hover_time = None;
                ctx.request_repaint();
            }
        }
    }

    // 外侧边拖拽调高度交互区（上停靠在底边，下停靠在顶边）
    let resize_rect = if is_bottom {
        Rect::from_min_max(
            Pos2::new(flyout_rect.min.x + 16.0, flyout_rect.min.y),
            Pos2::new((flyout_rect.max.x - 16.0).max(flyout_rect.min.x + 48.0), flyout_rect.min.y + 11.0),
        )
    } else {
        Rect::from_min_max(
            Pos2::new(flyout_rect.min.x + 16.0, (flyout_rect.max.y - 11.0).max(flyout_rect.min.y)),
            Pos2::new((flyout_rect.max.x - 16.0).max(flyout_rect.min.x + 48.0), flyout_rect.max.y),
        )
    };

    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(flyout_rect), |ui| {
        let frame = Frame::none()
            .fill(t.flyout_bg)
            .stroke(Stroke::new(1.0, t.border_strong))
            .rounding(Rounding::same(t.flyout_rounding))
            .inner_margin(Margin {
                left: 12.0,
                right: 12.0,
                top: if is_bottom { 13.0 } else { 9.0 },
                bottom: if is_bottom { 9.0 } else { 13.0 },
            });

        frame.show(ui, |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            theme::paint_surface_accents(ui.painter(), flyout_rect.shrink(0.5), t);

            // 1. 顶部工具栏：三合一子视图切换 + 固定图钉 + 打开完整工作台
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (idx, label) in [
                    (0usize, lang.tr("多周期矩阵", "Period Matrix")),
                    (1usize, lang.tr("今日分布", "Today Split")),
                    (2usize, lang.tr("实时请求流", "Live Stream")),
                    (3usize, lang.tr("渠道切换", "Switch")),
                ] {
                    if pill_tab(ui, app.flyout_tab == idx, label, t).clicked() {
                        app.flyout_tab = idx;
                        if idx == 3 {
                            app.refresh_switcher_live();
                        }
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    if icons::action_button(
                        ui,
                        Icon::ChartBar,
                        lang.tr("工作台", "Studio"),
                        t.accent,
                        t.card_bg,
                        t.row_hover,
                        t.border_subtle,
                        t.control_rounding,
                    )
                    .clicked()
                    {
                        app.show_settings_window = true;
                        app.settings_tab = 0;
                        app.calendar_state.refresh(&app.collector, &app.config);
                    }

                    let pin_label = if app.flyout_pinned {
                        lang.tr("已固定", "Pinned")
                    } else {
                        lang.tr("固定", "Pin")
                    };
                    let pin_color = if app.flyout_pinned { t.accent } else { t.text_muted };
                    if icons::action_button(
                        ui,
                        if app.flyout_pinned { Icon::PinFilled } else { Icon::Pin },
                        pin_label,
                        pin_color,
                        if app.flyout_pinned { t.accent_soft } else { t.card_bg },
                        t.row_hover,
                        if app.flyout_pinned { t.accent } else { t.border_subtle },
                        t.control_rounding,
                    )
                    .on_hover_text(lang.tr("固定面板后移开鼠标不会自动收起", "Keep flyout open when pointer leaves"))
                    .clicked()
                    {
                        app.flyout_pinned = !app.flyout_pinned;
                    }
                });
            });

            ui.add_space(4.0);
            ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, t.divider));
            ui.add_space(5.0);

            match app.flyout_tab {
                0 => render_period_matrix(app, ui, t),
                1 => render_today_split(app, ui, t),
                2 => render_live_stream(app, ui, t),
                _ => render_quick_switch(app, ui, t),
            }
        });
    });

    // 绘制并交互展开面板纵向调高把手
    let resize_resp = ui
        .interact(resize_rect, ui.id().with("flyout_height_resize"), Sense::drag())
        .on_hover_text(lang.tr("上下拖拽调整展开面板高度", "Drag vertically to resize flyout height"));
    let grip_col = if resize_resp.hovered() || resize_resp.dragged() {
        ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
        t.accent
    } else {
        theme::with_alpha(t.text_dim, 170)
    };
    let grip_r = Rect::from_center_size(resize_rect.center(), Vec2::new(38.0, 3.0));
    ui.painter().rect_filled(grip_r, Rounding::same(1.5), grip_col);

    let pointer_screen_y = ctx.input(|i| {
        let win_y = i.viewport().outer_rect.map(|r| r.min.y).unwrap_or(0.0);
        i.pointer.latest_pos().map(|p| win_y + p.y)
    });
    if resize_resp.drag_started() {
        if let Some(sy) = pointer_screen_y {
            app.flyout_resize_anchor = Some((sy, app.config.clamped_flyout_height()));
        }
    }
    if resize_resp.dragged() {
        if let (Some((start_y, start_h)), Some(cur_y)) = (app.flyout_resize_anchor, pointer_screen_y) {
            let delta = if is_bottom { start_y - cur_y } else { cur_y - start_y };
            app.config.flyout_height = (start_h + delta).clamp(200.0, 720.0);
            app.needs_reposition = true;
            ctx.request_repaint();
        }
    }
    if resize_resp.drag_stopped() && app.flyout_resize_anchor.take().is_some() {
        app.config.save();
    }
}

/// 子视图 0：多周期模型费用矩阵 (自适应总宽、零值减噪为 "—"、斑马纹 + 悬浮高亮)
fn render_period_matrix(app: &TokenHudApp, ui: &mut egui::Ui, t: &ThemeTokens) {
    let lang = app.config.lang();
    let avail_w = (ui.available_width() - 10.0).max(580.0);
    let gap = 6.0;
    let usable = avail_w - gap * 5.0;
    let col_model = (usable * 0.25).max(135.0);
    let rem = (usable - col_model).max(400.0);
    let col_num = rem / 5.0;

    // 纯净单语表头 (告别中英混杂截断)
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
        render_cell(ui, col_model, 19.0, RichText::new(lang.tr("AI 模型", "AI Model")).size(11.0).strong().color(t.text_muted), false, None);
        render_cell(ui, col_num, 19.0, RichText::new(lang.tr("今日", "Today")).size(11.0).strong().color(t.text_muted), true, None);
        render_cell(ui, col_num, 19.0, RichText::new(lang.tr("本周", "This Week")).size(11.0).strong().color(t.text_muted), true, None);
        render_cell(ui, col_num, 19.0, RichText::new(lang.tr("本月", "This Month")).size(11.0).strong().color(t.text_muted), true, None);
        render_cell(ui, col_num, 19.0, RichText::new(lang.tr("上月", "Last Month")).size(11.0).strong().color(t.text_muted), true, None);
        render_cell(ui, col_num, 19.0, RichText::new(lang.tr("累计", "All Time")).size(11.0).strong().color(t.text_muted), true, None);
    });
    ui.add_space(2.0);
    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, t.divider));
    ui.add_space(3.0);

    let mut sum_today = 0.0;
    let mut sum_week = 0.0;
    let mut sum_month = 0.0;
    let mut sum_last_m = 0.0;
    let mut sum_total = 0.0;

    let fmt_cell = |usd: f64, active_color: egui::Color32, bold: bool| -> (RichText, Option<String>) {
        if usd.abs() < 0.0005 {
            (RichText::new("—").font(theme::mono(11.0)).color(t.text_dim), None)
        } else {
            let txt = app.config.format_cost(usd);
            let sec = app.config.format_secondary_cost(usd);
            let mut rt = RichText::new(txt.clone()).font(theme::mono(11.2)).color(active_color);
            if bold {
                rt = rt.strong();
            }
            (rt, Some(format!("{} {}", txt, sec)))
        }
    };

    let scroll_h = (ui.available_height() - 34.0).max(80.0);
    egui::ScrollArea::vertical()
        .id_salt("flyout_period_scroll")
        .max_height(scroll_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if app.cached_model_period_costs.is_empty() {
                ui.add_space(36.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(lang.tr("暂无任何模型调用记录", "No model usage records yet")).size(12.0).color(t.text_muted));
                });
            } else {
                for (idx, m) in app.cached_model_period_costs.iter().enumerate() {
                    sum_today += m.today_cost;
                    sum_week += m.week_cost;
                    sum_month += m.month_cost;
                    sum_last_m += m.last_month_cost;
                    sum_total += m.total_cost;

                    let mc = theme::model_color(&m.short_name);
                    let row_bg = ui.painter().add(egui::Shape::Noop);
                    let row = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
                        let tip = format!("{}\nID: {}", m.display_name, m.raw_model);
                        render_cell(
                            ui,
                            col_model,
                            20.0,
                            RichText::new(&m.short_name).size(11.5).strong().color(mc),
                            false,
                            Some(&tip),
                        );

                        let (rt, tip) = fmt_cell(m.today_cost, t.success, m.today_cost > 0.0);
                        render_cell(ui, col_num, 20.0, rt, true, tip.as_deref());

                        let (rt, tip) = fmt_cell(m.week_cost, t.text_primary, false);
                        render_cell(ui, col_num, 20.0, rt, true, tip.as_deref());

                        let (rt, tip) = fmt_cell(m.month_cost, t.text_primary, false);
                        render_cell(ui, col_num, 20.0, rt, true, tip.as_deref());

                        let (rt, tip) = fmt_cell(m.last_month_cost, t.text_secondary, false);
                        render_cell(ui, col_num, 20.0, rt, true, tip.as_deref());

                        let (rt, tip) = fmt_cell(m.total_cost, t.cost_gold, true);
                        render_cell(ui, col_num, 20.0, rt, true, tip.as_deref());
                    });

                    let r_rect = row.response.rect.expand2(Vec2::new(4.0, 1.0));
                    if ui.rect_contains_pointer(r_rect) {
                        ui.painter().set(row_bg, egui::Shape::rect_filled(r_rect, Rounding::same(3.5), t.row_hover));
                    } else if idx % 2 == 1 {
                        ui.painter().set(row_bg, egui::Shape::rect_filled(r_rect, Rounding::same(2.0), t.row_zebra));
                    }
                }
            }
        });

    ui.add_space(3.0);
    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, t.divider));
    ui.add_space(3.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
        render_cell(ui, col_model, 20.0, RichText::new(lang.tr("汇总合计", "Total")).size(11.5).strong().color(t.accent), false, None);
        render_cell(ui, col_num, 20.0, RichText::new(app.config.format_cost(sum_today)).font(theme::mono(11.5)).strong().color(t.success), true, None);
        render_cell(ui, col_num, 20.0, RichText::new(app.config.format_cost(sum_week)).font(theme::mono(11.5)).strong().color(t.text_primary), true, None);
        render_cell(ui, col_num, 20.0, RichText::new(app.config.format_cost(sum_month)).font(theme::mono(11.5)).strong().color(t.text_primary), true, None);
        render_cell(ui, col_num, 20.0, RichText::new(app.config.format_cost(sum_last_m)).font(theme::mono(11.5)).strong().color(t.text_secondary), true, None);
        render_cell(ui, col_num, 20.0, RichText::new(app.config.format_cost(sum_total)).font(theme::mono(11.5)).strong().color(t.cost_gold), true, None);
    });
}

/// 子视图 1：今日 Token 结构与工具/模型实时占比分布
fn render_today_split(app: &TokenHudApp, ui: &mut egui::Ui, t: &ThemeTokens) {
    let lang = app.config.lang();
    let mut in_tok: i64 = 0;
    let mut out_tok: i64 = 0;
    let mut cache_tok: i64 = 0;
    let mut by_tool: std::collections::HashMap<String, (i64, f64)> = std::collections::HashMap::new();

    for r in &app.collector.records {
        if !app.config.is_tool_visible(&r.app_type) && app.config.view_mode != "cost" {
            continue;
        }
        in_tok += r.input_tokens;
        out_tok += r.output_tokens;
        cache_tok += r.cache_read_tokens;
        let c = app.config.effective_cost(&r.model, r.total_cost_usd, r.usage());
        let entry = by_tool.entry(r.app_type.clone()).or_insert((0, 0.0));
        entry.0 += r.total_tokens;
        entry.1 += c;
    }

    let sum_tok = (in_tok + out_tok + cache_tok).max(1) as f32;
    theme::card_with(t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(lang.tr("今日 Token 构成", "Today's Token Mix")).size(11.5).strong().color(t.text_primary));
            if app.cached_today_cache_saved_usd > 0.001 {
                let saved_lbl = if lang.is_en() {
                    format!("Saved {}", app.config.format_cost(app.cached_today_cache_saved_usd))
                } else {
                    format!("缓存省下 {}", app.config.format_cost(app.cached_today_cache_saved_usd))
                };
                pill_badge(ui, &saved_lbl, t.success, t);
            }
            if let Some(mr) = app.config.monthly_budget_ratio(app.cached_month_usd) {
                let m_lbl = if lang.is_en() {
                    format!("Month {:.0}%", mr * 100.0)
                } else {
                    format!("本月预算 {:.0}%", mr * 100.0)
                };
                pill_badge(ui, &m_lbl, theme::budget_color(mr, t), t);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("{} reqs", app.collector.records.len())).font(theme::mono(11.0)).color(t.text_muted));
            });
        });

        // 三段堆叠占比条 (Input / Output / Cache Read)
        let w = ui.available_width();
        let (bar_r, _) = ui.allocate_exact_size(Vec2::new(w, 8.0), egui::Sense::hover());
        ui.painter().rect_filled(bar_r, Rounding::same(4.0), t.input_bg);
        if in_tok + out_tok + cache_tok > 0 {
            let w_cache = w * (cache_tok as f32 / sum_tok);
            let w_in = w * (in_tok as f32 / sum_tok);
            let w_out = (w - w_cache - w_in).max(0.0);
            let mut x = bar_r.min.x;
            for (seg_w, col) in [(w_cache, t.success), (w_in, t.accent), (w_out, t.cost_gold)] {
                if seg_w > 0.5 {
                    let sr = Rect::from_min_max(Pos2::new(x, bar_r.min.y), Pos2::new((x + seg_w).min(bar_r.max.x), bar_r.max.y));
                    ui.painter().rect_filled(sr, Rounding::same(2.0), col);
                    x += seg_w;
                }
            }
        }

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.spacing_mut().item_spacing.y = 4.0;
            pill_badge(ui, &format!("{}: {}", lang.tr("缓存读取", "Cache"), StatsEngine::format_compact(cache_tok)), t.success, t);
            pill_badge(ui, &format!("{}: {}", lang.tr("常规输入", "Input"), StatsEngine::format_compact(in_tok)), t.accent, t);
            pill_badge(ui, &format!("{}: {}", lang.tr("模型输出", "Output"), StatsEngine::format_compact(out_tok)), t.cost_gold, t);

            let hm = &app.session_health.metrics;
            if hm.burn_rate_usd_per_hour >= 0.01 {
                let rate_lbl = if lang.is_en() {
                    format!("Burn {}/h", app.config.format_cost(hm.burn_rate_usd_per_hour))
                } else {
                    format!("烧钱 {}/h", app.config.format_cost(hm.burn_rate_usd_per_hour))
                };
                pill_badge(ui, &rate_lbl, t.warning, t).on_hover_text(if lang.is_en() {
                    format!(
                        "Estimated burn rate from last 30m\nBurst 5m threshold: {}",
                        app.config.format_cost(hm.burst_threshold_usd)
                    )
                } else {
                    format!(
                        "按最近 30 分钟消耗折算的实时速率\n当前 Burst 5 分钟触发基线: {}",
                        app.config.format_cost(hm.burst_threshold_usd)
                    )
                });
            }
            if hm.expensive_model_share_pct >= 0.5 {
                let exp_lbl = if lang.is_en() {
                    format!("Expensive {:.0}%", hm.expensive_model_share_pct)
                } else {
                    format!("贵模型 {:.0}%", hm.expensive_model_share_pct)
                };
                pill_badge(ui, &exp_lbl, t.purple, t).on_hover_text(if lang.is_en() {
                    format!(
                        "Expensive model spend today: {}",
                        app.config.format_cost(hm.expensive_model_cost_usd)
                    )
                } else {
                    format!(
                        "今日高单价模型累计花费: {}",
                        app.config.format_cost(hm.expensive_model_cost_usd)
                    )
                });
            }
            if hm.subagent_share_pct >= 0.5 {
                let sub_lbl = if lang.is_en() {
                    format!("Subagents {:.0}%", hm.subagent_share_pct)
                } else {
                    format!("子代理 {:.0}%", hm.subagent_share_pct)
                };
                pill_badge(ui, &sub_lbl, t.text_secondary, t).on_hover_text(if lang.is_en() {
                    format!(
                        "Subagent spend today: {}",
                        app.config.format_cost(hm.subagent_cost_usd)
                    )
                } else {
                    format!(
                        "今日子代理累计花费: {}",
                        app.config.format_cost(hm.subagent_cost_usd)
                    )
                });
            }
        });
    });

    ui.add_space(6.0);
    let mut tool_vec: Vec<(String, i64, f64)> = by_tool.into_iter().map(|(k, (tok, cost))| (k, tok, cost)).collect();
    tool_vec.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    let total_cost = tool_vec.iter().map(|x| x.2).sum::<f64>().max(1e-9);

    let split_scroll_h = ui.available_height().max(70.0);
    egui::ScrollArea::vertical()
        .id_salt("flyout_split_scroll")
        .max_height(split_scroll_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if tool_vec.is_empty() {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(lang.tr("今日暂无活跃调用记录", "No active usage recorded today")).color(t.text_muted));
                });
            } else {
                for (tid, tok, cost) in tool_vec {
                    let name = theme::tool_short_name(&tid, &tid);
                    let tc = theme::tool_color(&tid);
                    let share = (cost / total_cost) as f32;
                    ui.horizontal(|ui| {
                        pill_badge(ui, name, tc, t);
                        ui.label(RichText::new(format!("{:.1}%", share * 100.0)).font(theme::mono(10.5)).color(t.text_muted));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(app.config.format_cost(cost)).font(theme::mono(11.5)).strong().color(t.cost_gold));
                            ui.label(RichText::new(StatsEngine::format_compact(tok)).font(theme::mono(11.0)).color(t.text_secondary));
                        });
                    });
                    theme::share_bar(ui, ui.available_width(), 5.0, share, tc, t);
                    ui.add_space(4.0);
                }

                if app.config.session_health_enabled && !app.session_health.sessions.is_empty() {
                    use crate::session_health::CliffReason;
                    let now_ts = chrono::Local::now().timestamp();
                    ui.add_space(4.0);
                    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, t.divider));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(lang.tr("活跃会话健康 (上下文 / 缓存命中)", "Active Sessions Health (Context / Cache Hit)"))
                            .size(11.0)
                            .strong()
                            .color(t.text_secondary),
                    );
                    ui.add_space(3.0);
                    for s in app.session_health.sessions.iter().take(6) {
                        let tc = theme::tool_color(&s.app_type);
                        let tname = theme::tool_short_name(&s.app_type, &s.app_type);
                        let sm = StatsEngine::short_model_name(&s.model);
                        let ctx_col = if s.context_pct >= app.config.context_danger_pct {
                            t.danger
                        } else if s.context_pct >= app.config.context_warn_pct {
                            t.warning
                        } else {
                            t.accent
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            pill_badge(ui, tname, tc, t);
                            ui.label(RichText::new(sm).size(10.8).strong().color(t.text_primary));
                            if s.session_cost_usd > 0.0
                                && s.subagent_cost_usd >= s.session_cost_usd * 0.99
                            {
                                pill_badge(ui, lang.tr("子任务", "Sub"), t.text_secondary, t);
                            }
                            ui.label(
                                RichText::new(format!(
                                    "{}/{} ({:.0}%)",
                                    StatsEngine::format_compact(s.latest_context_tokens),
                                    StatsEngine::format_compact(s.effective_window),
                                    s.context_pct
                                ))
                                .font(theme::mono(10.3))
                                .color(ctx_col),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{}: {:.0}%",
                                    lang.tr("命中", "Hit"),
                                    s.latest_hit_rate_pct
                                ))
                                .font(theme::mono(10.3))
                                .color(if s.latest_hit_rate_pct >= 60.0 { t.success } else { t.text_muted }),
                            )
                            .on_hover_text(if lang.is_en() {
                                format!(
                                    "Session avg hit: {:.1}% · {} reqs · Total {}",
                                    s.avg_hit_rate_pct,
                                    s.req_count,
                                    app.config.format_cost(s.session_cost_usd)
                                )
                            } else {
                                format!(
                                    "会话平均命中率: {:.1}% · {} 次请求 · 会话总花费 {}",
                                    s.avg_hit_rate_pct,
                                    s.req_count,
                                    app.config.format_cost(s.session_cost_usd)
                                )
                            });
                            if s.subagent_cost_usd > 0.001 {
                                ui.label(
                                    RichText::new(format!(
                                        "{}: {}",
                                        lang.tr("子代理", "Sub"),
                                        app.config.format_cost(s.subagent_cost_usd)
                                    ))
                                    .font(theme::mono(10.0))
                                    .color(t.text_dim),
                                );
                            }
                            if let Some((cost_5m, reqs_5m, _, ts)) = s.last_burst
                                && now_ts - ts <= 180
                            {
                                pill_badge(
                                    ui,
                                    &format!("BURST {}x {}", reqs_5m, app.config.format_cost(cost_5m)),
                                    t.danger,
                                    t,
                                );
                            } else if let Some(cd) = &s.countdown
                                && cd.expires_at > now_ts
                                && cd.expires_at - now_ts <= cd.window_secs
                            {
                                let rem = cd.expires_at - now_ts;
                                pill_badge(
                                    ui,
                                    &format!("CACHE {}:{:02}", rem / 60, rem % 60),
                                    if rem <= 30 { t.warning } else { t.accent },
                                    t,
                                );
                            }
                            if let Some((loss, reason, _)) = s.last_cliff {
                                let r_txt = match (reason, lang.is_en()) {
                                    (CliffReason::IdleOverTtl { idle_secs, ttl_secs }, true) => {
                                        format!("Cliff -{} ({}s>{}s)", app.config.format_cost(loss), idle_secs, ttl_secs)
                                    }
                                    (CliffReason::IdleOverTtl { idle_secs, ttl_secs }, false) => {
                                        format!("断层 -{} ({}s>{}s)", app.config.format_cost(loss), idle_secs, ttl_secs)
                                    }
                                    (CliffReason::Unknown, true) => {
                                        format!("Cliff -{}", app.config.format_cost(loss))
                                    }
                                    (CliffReason::Unknown, false) => {
                                        format!("断层 -{}", app.config.format_cost(loss))
                                    }
                                };
                                pill_badge(ui, &r_txt, t.danger, t);
                            }
                        });
                        theme::share_bar(
                            ui,
                            ui.available_width(),
                            4.0,
                            (s.context_pct / 100.0).clamp(0.0, 1.0),
                            ctx_col,
                            t,
                        );
                        ui.add_space(4.0);
                    }
                }
            }
        });
}

/// 子视图 2：实时单次请求流 (拆分为时间 / 工具 / 模型 / 思考强度 / 输入 / 输出 / 缓存创建 / 缓存命中 / 速率 / 费用)
fn render_live_stream(app: &TokenHudApp, ui: &mut egui::Ui, t: &ThemeTokens) {
    let lang = app.config.lang();
    let avail_w = (ui.available_width() - 10.0).max(660.0);
    let gap = 5.0;
    let w_time = 54.0;
    let w_tool = 66.0;
    let w_effort = 52.0;
    let w_in = 52.0;
    let w_out = 48.0;
    let w_cw = 54.0;
    let w_cr = 54.0;
    let w_spd = 58.0;
    let w_cost = 70.0;
    let w_model = (avail_w - w_time - w_tool - w_effort - w_in - w_out - w_cw - w_cr - w_spd - w_cost - gap * 9.0).max(110.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
        render_cell(ui, w_time, 18.0, RichText::new(lang.tr("时间", "Time")).size(10.3).strong().color(t.text_muted), false, None);
        render_cell(ui, w_tool, 18.0, RichText::new(lang.tr("工具", "Tool")).size(10.3).strong().color(t.text_muted), false, None);
        render_cell(ui, w_model, 18.0, RichText::new(lang.tr("模型", "Model")).size(10.3).strong().color(t.text_muted), false, None);
        render_cell(ui, w_effort, 18.0, RichText::new(lang.tr("思考强度", "Effort")).size(10.3).strong().color(t.text_muted), false, None);
        render_cell(ui, w_in, 18.0, RichText::new(lang.tr("输入", "Input")).size(10.3).strong().color(t.text_muted), true, None);
        render_cell(ui, w_out, 18.0, RichText::new(lang.tr("输出", "Output")).size(10.3).strong().color(t.text_muted), true, None);
        render_cell(ui, w_cw, 18.0, RichText::new(lang.tr("缓存创建", "C.Write")).size(10.3).strong().color(t.text_muted), true, None);
        render_cell(ui, w_cr, 18.0, RichText::new(lang.tr("缓存命中", "C.Read")).size(10.3).strong().color(t.text_muted), true, None);
        render_cell(ui, w_spd, 18.0, RichText::new(lang.tr("速率", "Speed")).size(10.3).strong().color(t.text_muted), true, None);
        render_cell(ui, w_cost, 18.0, RichText::new(lang.tr("费用", "Cost")).size(10.3).strong().color(t.text_muted), true, None);
    });
    ui.add_space(2.0);
    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, t.divider));
    ui.add_space(3.0);

    let fmt_tok = |val: i64, active_col: egui::Color32| -> RichText {
        if val <= 0 {
            RichText::new("—").font(theme::mono(10.5)).color(t.text_dim)
        } else {
            RichText::new(StatsEngine::format_compact(val)).font(theme::mono(10.6)).color(active_col)
        }
    };

    let fmt_effort = |raw_eff: &str| -> (String, egui::Color32, bool) {
        let norm = StatsEngine::normalize_effort(raw_eff);
        match norm.as_str() {
            "" => ("—".to_string(), t.text_dim, false),
            "none" => (lang.tr("关闭", "Off").to_string(), t.text_dim, false),
            "minimal" => (lang.tr("极低", "Min").to_string(), t.text_muted, false),
            "low" => (lang.tr("低", "Low").to_string(), t.success, true),
            "medium" => (lang.tr("中", "Med").to_string(), t.accent, true),
            "high" => (lang.tr("高", "High").to_string(), t.warning, true),
            "xhigh" => (lang.tr("极高", "XHigh").to_string(), t.purple, true),
            "max" => (lang.tr("最大", "Max").to_string(), t.danger, true),
            other => (other.to_string(), t.text_secondary, false),
        }
    };

    let stream_scroll_h = ui.available_height().max(80.0);
    egui::ScrollArea::vertical()
        .id_salt("flyout_live_stream")
        .max_height(stream_scroll_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if app.collector.records.is_empty() {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(lang.tr("今日尚无实时请求流记录", "No live requests captured today yet")).color(t.text_muted));
                });
            } else {
                for (idx, r) in app.collector.records.iter().rev().take(80).enumerate() {
                    let ts_str = chrono::Local
                        .timestamp_opt(r.created_at, 0)
                        .single()
                        .map(|dt| dt.format("%H:%M:%S").to_string())
                        .unwrap_or_else(|| "--:--:--".to_string());
                    let tool_name = theme::tool_short_name(&r.app_type, &r.app_type);
                    let tc = theme::tool_color(&r.app_type);
                    let short_m = StatsEngine::short_model_name(&r.model);
                    let mc = theme::model_color(&short_m);
                    let effort_raw = if !r.reasoning_effort.is_empty() {
                        r.reasoning_effort.clone()
                    } else {
                        StatsEngine::extract_effort_from_model(&r.model)
                    };
                    let (effort_lbl, effort_col, effort_strong) = fmt_effort(&effort_raw);
                    let cost_usd = app.config.effective_cost(&r.model, r.total_cost_usd, r.usage());
                    let spd_str = TokenCollector::request_speed(r.output_tokens, r.latency_ms)
                        .map(|s| format!("{:.0} T/s", s))
                        .unwrap_or_else(|| "—".to_string());

                    let row_bg = ui.painter().add(egui::Shape::Noop);
                    let row = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
                        render_cell(ui, w_time, 19.0, RichText::new(ts_str).font(theme::mono(10.5)).color(t.text_muted), false, None);
                        render_cell(ui, w_tool, 19.0, RichText::new(tool_name).size(10.8).strong().color(tc), false, None);
                        let mut tip = if lang.is_en() {
                            format!(
                                "Model: {}\nEffort: {}\nIn: {} | Out: {}\nCache Write: {} | Cache Read: {}\nTotal: {}",
                                r.model,
                                effort_lbl,
                                crate::config::format_int_commas(r.input_tokens),
                                crate::config::format_int_commas(r.output_tokens),
                                crate::config::format_int_commas(r.cache_creation_tokens),
                                crate::config::format_int_commas(r.cache_read_tokens),
                                crate::config::format_int_commas(r.total_tokens)
                            )
                        } else {
                            format!(
                                "模型: {}\n思考强度: {}\n输入: {} | 输出: {}\n缓存创建: {} | 缓存命中: {}\n总计: {}",
                                r.model,
                                effort_lbl,
                                crate::config::format_int_commas(r.input_tokens),
                                crate::config::format_int_commas(r.output_tokens),
                                crate::config::format_int_commas(r.cache_creation_tokens),
                                crate::config::format_int_commas(r.cache_read_tokens),
                                crate::config::format_int_commas(r.total_tokens)
                            )
                        };
                        let mut model_display = short_m.clone();
                        if let Some(tags) = app.session_health.request_tags.get(&r.request_id) {
                            use crate::session_health::{CliffReason, RequestTag};
                            let mut inline_markers: Vec<&str> = Vec::new();
                            for tg in tags {
                                match tg {
                                    RequestTag::Subagent => {
                                        inline_markers.push("Sub");
                                        tip.push_str(lang.tr("\n[子代理请求]", "\n[Subagent Request]"));
                                    }
                                    RequestTag::ContextHigh { pct, danger } => {
                                        inline_markers.push(if *danger { "CTX!" } else { "CTX↑" });
                                        tip.push_str(&if lang.is_en() {
                                            format!("\n[Context {:.1}%]", pct)
                                        } else {
                                            format!("\n[上下文达 {:.1}%]", pct)
                                        });
                                    }
                                    RequestTag::CacheCliff { loss_usd, reason } => {
                                        inline_markers.push("Cache↓");
                                        let r_txt = match (reason, lang.is_en()) {
                                            (CliffReason::IdleOverTtl { idle_secs, ttl_secs }, true) => {
                                                format!("idle {}s > {}s TTL", idle_secs, ttl_secs)
                                            }
                                            (CliffReason::IdleOverTtl { idle_secs, ttl_secs }, false) => {
                                                format!("空闲 {}s > {}s TTL", idle_secs, ttl_secs)
                                            }
                                            (CliffReason::Unknown, true) => "miss/prefix changed".to_string(),
                                            (CliffReason::Unknown, false) => "前缀变化或未命中".to_string(),
                                        };
                                        tip.push_str(&if lang.is_en() {
                                            format!("\n[Cache Cliff -{} ({})]", app.config.format_cost(*loss_usd), r_txt)
                                        } else {
                                            format!("\n[缓存断层 -{}（{}）]", app.config.format_cost(*loss_usd), r_txt)
                                        });
                                    }
                                    RequestTag::ModelSwitched => {
                                        inline_markers.push(lang.tr("切模", "Switch"));
                                        tip.push_str(lang.tr("\n[模型切换冷启动]", "\n[Model Switched]"));
                                    }
                                    RequestTag::Burst => {
                                        inline_markers.push("Burst");
                                        tip.push_str(lang.tr("\n[触发 5 分钟高频烧钱预警]", "\n[Burst Alert Triggered]"));
                                    }
                                }
                            }
                            if !inline_markers.is_empty() {
                                model_display = format!("{} [{}]", short_m, inline_markers.join("·"));
                            }
                        }
                        render_cell(ui, w_model, 19.0, RichText::new(&model_display).size(10.8).strong().color(mc), false, Some(&tip));
                        let eff_rt = if effort_strong {
                            RichText::new(&effort_lbl).size(10.5).strong().color(effort_col)
                        } else {
                            RichText::new(&effort_lbl).size(10.5).color(effort_col)
                        };
                        render_cell(ui, w_effort, 19.0, eff_rt, false, None);
                        render_cell(ui, w_in, 19.0, fmt_tok(r.input_tokens, t.accent), true, None);
                        render_cell(ui, w_out, 19.0, fmt_tok(r.output_tokens, t.text_primary), true, None);
                        render_cell(ui, w_cw, 19.0, fmt_tok(r.cache_creation_tokens, t.purple), true, None);
                        render_cell(ui, w_cr, 19.0, fmt_tok(r.cache_read_tokens, t.success), true, None);
                        render_cell(ui, w_spd, 19.0, RichText::new(&spd_str).font(theme::mono(10.6)).color(if spd_str == "—" { t.text_dim } else { t.success }), true, None);
                        let is_unpriced = app.config.is_unpriced(&r.model, r.total_cost_usd);
                        let is_spike = app.config.spike_alert_usd > 0.0 && cost_usd >= app.config.spike_alert_usd;
                        if is_unpriced {
                            render_cell(
                                ui,
                                w_cost,
                                19.0,
                                RichText::new(lang.tr("未计价", "Unpriced")).size(10.3).strong().color(t.warning),
                                true,
                                Some(lang.tr("单价表尚未收录此模型，请在设置中新增单价", "Unknown pricing; add custom price in Settings")),
                            );
                        } else {
                            let cost_txt = if is_spike {
                                format!("! {}", app.config.format_cost(cost_usd))
                            } else {
                                app.config.format_cost(cost_usd)
                            };
                            let cost_col = if is_spike { t.danger } else { t.cost_gold };
                            render_cell(ui, w_cost, 19.0, RichText::new(cost_txt).font(theme::mono(10.8)).strong().color(cost_col), true, None);
                        }
                    });

                    let r_rect = row.response.rect.expand2(Vec2::new(4.0, 1.0));
                    if ui.rect_contains_pointer(r_rect) {
                        ui.painter().set(row_bg, egui::Shape::rect_filled(r_rect, Rounding::same(3.0), t.row_hover));
                    } else if idx % 2 == 1 {
                        ui.painter().set(row_bg, egui::Shape::rect_filled(r_rect, Rounding::same(2.0), t.row_zebra));
                    }
                }
            }
        });
}

/// 子视图 3：Flyout 面板快速本地渠道切换
fn render_quick_switch(app: &mut TokenHudApp, ui: &mut egui::Ui, t: &ThemeTokens) {
    use crate::switcher::SwitchTool;
    let lang = app.config.lang();

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(lang.tr(
                "点击渠道胶囊即可直接修改本地配置文件（新开会话生效）",
                "Click a profile pill to write local CLI config directly (restart CLI session)",
            ))
            .size(11.0)
            .color(t.text_muted),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icons::action_button(
                ui,
                Icon::Swap,
                lang.tr("管理与导入", "Manage / Import"),
                t.accent,
                t.card_bg,
                t.row_hover,
                t.border_subtle,
                t.control_rounding,
            )
            .clicked()
            {
                app.show_settings_window = true;
                app.settings_tab = 6;
                app.refresh_switcher_live();
            }
        });
    });

    if let Some((ok, msg)) = &app.switcher_status {
        ui.add_space(4.0);
        let col = if *ok { t.success } else { t.danger };
        ui.label(RichText::new(msg).size(10.8).color(col));
    }

    ui.add_space(6.0);

    let tools = app.installed_switch_tools();

    let mut switch_action: Option<(SwitchTool, String)> = None;
    let mut capture_action: Option<SwitchTool> = None;

    if tools.is_empty() {
        Frame::none()
            .fill(t.card_bg)
            .stroke(Stroke::new(1.0, t.border_subtle))
            .rounding(Rounding::same(t.card_rounding))
            .inner_margin(Margin::symmetric(12.0, 12.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(lang.tr(
                        "本机暂未检测到已安装的受支持工具（未安装的工具已自动隐藏）。",
                        "No supported tools detected on this machine (uninstalled tools are hidden).",
                    ))
                    .size(11.5)
                    .color(t.text_muted),
                );
            });
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt("flyout_quick_switch_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for tool in tools {
                let tool_col = crate::ui::switcher_page::tool_accent_color(tool);
                let live_opt = app.switcher_live_cache.get(tool.id());
                let active_id = app.provider_store.active_id(tool).map(|s| s.to_string());
                let profiles: Vec<(String, String, bool)> = app
                    .provider_store
                    .profiles_for(tool)
                    .into_iter()
                    .map(|p| (p.id.clone(), p.name.clone(), p.is_official))
                    .collect();

                Frame::none()
                    .fill(t.card_bg)
                    .stroke(Stroke::new(1.0, t.border_subtle))
                    .rounding(Rounding::same(t.card_rounding))
                    .inner_margin(Margin::symmetric(10.0, 7.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                            ui.painter().circle_filled(dot_r.center(), 3.5, tool_col);
                            ui.label(RichText::new(tool.display_name()).size(11.8).strong().color(t.text_primary));
                            if let Some(live) = live_opt {
                                if !live.summary.is_empty() {
                                    ui.label(
                                        RichText::new(format!("· {}", live.summary))
                                            .font(theme::mono(10.3))
                                            .color(t.text_dim),
                                    );
                                }
                                if live.local_proxy_detected {
                                    pill_badge(ui, "127.0.0.1", t.warning, t);
                                }
                            }
                        });

                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            ui.spacing_mut().item_spacing.y = 4.0;
                            if profiles.is_empty() {
                                if pill_tab(ui, false, lang.tr("+ 捕获当前配置", "+ Capture Live"), t).clicked() {
                                    capture_action = Some(tool);
                                }
                            } else {
                                for (pid, pname, is_off) in &profiles {
                                    let is_act = active_id.as_deref() == Some(pid.as_str());
                                    let lbl = if is_act {
                                        format!("✓ {}", pname)
                                    } else if *is_off {
                                        format!("◎ {}", pname)
                                    } else {
                                        pname.clone()
                                    };
                                    if pill_tab(ui, is_act, &lbl, t).clicked() {
                                        switch_action = Some((tool, pid.clone()));
                                    }
                                }
                            }
                        });
                    });
                ui.add_space(5.0);
            }
        });

    if let Some((tool, pid)) = switch_action {
        app.switch_provider(tool, &pid);
    }
    if let Some(tool) = capture_action {
        app.capture_live_provider(tool);
    }
}
