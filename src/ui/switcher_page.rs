use eframe::egui;
use egui::{Color32, Frame, Margin, RichText, Rounding, Stroke};

use crate::app::TokenHudApp;
use crate::switcher::{mask_secret, ProviderProfile, SwitchTool};
use crate::theme::{self, ThemeTokens};
use crate::ui::icons::{self, Icon};
use crate::ui::{pill_badge, pill_tab, toggle_switch};

pub fn tool_accent_color(tool: SwitchTool) -> Color32 {
    match tool {
        SwitchTool::Gemini => Color32::from_rgb(96, 165, 250),
        SwitchTool::Qwen => Color32::from_rgb(139, 92, 246),
        SwitchTool::Kimi => Color32::from_rgb(56, 189, 248),
        SwitchTool::IFlow => Color32::from_rgb(20, 184, 166),
        SwitchTool::CodeBuddy => Color32::from_rgb(34, 197, 94),
        SwitchTool::OpenClaw => Color32::from_rgb(249, 115, 22),
        _ => theme::tool_color(tool.id()),
    }
}

pub(crate) fn render_api_test_result(
    ui: &mut egui::Ui,
    res: &crate::switcher::ApiTestOutcome,
    lang: crate::i18n::Lang,
    t: &ThemeTokens,
) {
    let col = if res.ok { t.success } else { t.danger };
    let status_txt = match res.status {
        Some(code) => format!("HTTP {} · {} ms · {}", code, res.elapsed_ms, res.protocol.label()),
        None => format!("{} ms · {}", res.elapsed_ms, res.protocol.label()),
    };
    let detail_txt = if res.ok {
        format!("{}: {}", lang.tr("回复", "Reply"), res.reply_preview)
    } else {
        format!(
            "{}: {}",
            lang.tr("错误", "Error"),
            res.error.as_deref().unwrap_or(lang.tr("未知错误", "Unknown error"))
        )
    };
    let tip = if res.endpoint_url.is_empty() {
        detail_txt.clone()
    } else {
        format!("{}\n{}", res.endpoint_url, detail_txt)
    };

    Frame::none()
        .fill(theme::with_alpha(col, 18))
        .stroke(Stroke::new(1.0, theme::with_alpha(col, 100)))
        .rounding(Rounding::same(t.control_rounding))
        .inner_margin(Margin::symmetric(8.0, 5.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.spacing_mut().item_spacing.y = 3.0;
                pill_badge(ui, &status_txt, col, t);
                ui.label(RichText::new(&detail_txt).size(10.8).color(col))
                    .on_hover_text(tip);
            });
        });
}

/// 导航页 6：本地配置文件直连切换器（仅展示本机已安装的受支持工具）
pub fn render_switcher_page(
    app: &mut TokenHudApp,
    ui: &mut egui::Ui,
    root_ctx: &egui::Context,
    t: &ThemeTokens,
) {
    let lang = app.config.lang();
    let installed_tools = app.installed_switch_tools();
    if !installed_tools.is_empty() && !installed_tools.contains(&app.switcher_selected_tool) {
        app.switcher_selected_tool = installed_tools[0];
        app.switcher_editor.open = false;
        app.switcher_editor.error = None;
    }

    // 1. 顶部说明与工具选择栏
    let header_card = theme::card_with(t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(lang.tr("本地渠道切换 (直连配置文件)", "Local Provider Switcher"))
                    .size(13.5)
                    .strong()
                    .color(t.text_primary),
            );
            pill_badge(
                ui,
                lang.tr("无网关 · 原子写入 · 首次自动备份", "No Gateway · Atomic Write · Auto Backup"),
                t.accent,
                t,
            );
        });
        ui.add_space(3.0);
        ui.label(
            RichText::new(lang.tr(
                "仅展示本机已检测安装的 CLI / Desktop 工具，直接无损合并修改本地配置文件（新开或重启对应工具生效）。",
                "Shows only installed CLI / Desktop tools detected on this machine and merges local config files losslessly (restart tool to apply).",
            ))
            .size(11.0)
            .color(t.text_muted),
        );

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.spacing_mut().item_spacing.y = 6.0;
            let ep_count = app.provider_store.endpoints.len();
            let hub_lbl = if lang.is_en() {
                format!("◆ Shared Keys ({})", ep_count)
            } else {
                format!("◆ 共享接口 ({})", ep_count)
            };
            if pill_tab(ui, app.switcher_hub_mode, &hub_lbl, t).clicked() {
                app.switcher_hub_mode = true;
                app.switcher_editor.open = false;
                app.switcher_editor.error = None;
            }
            for &tool in &installed_tools {
                let count = app.provider_store.profiles_for(tool).len();
                let label = format!("● {} ({})", tool.display_name(), count);
                if pill_tab(
                    ui,
                    !app.switcher_hub_mode && app.switcher_selected_tool == tool,
                    &label,
                    t,
                )
                .clicked()
                {
                    app.switcher_hub_mode = false;
                    app.switcher_selected_tool = tool;
                    app.switcher_editor.open = false;
                    app.switcher_editor.error = None;
                    app.endpoint_editor.open = false;
                    app.endpoint_editor.error = None;
                }
            }
        });

        ui.add_space(8.0);
        // 2. 操作工具栏：共享接口模式下展示新增共享接口/合并重复渠道；单工具模式下展示新增渠道/捕获当前配置
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.spacing_mut().item_spacing.y = 6.0;

            let selected_tool = app.switcher_selected_tool;
            if app.switcher_hub_mode {
                if icons::action_button(
                    ui,
                    Icon::Edit,
                    lang.tr("新增共享接口", "Add Shared Key"),
                    t.accent,
                    t.accent_soft,
                    t.row_hover,
                    t.accent,
                    t.control_rounding,
                )
                .clicked()
                {
                    app.open_endpoint_editor_new();
                }

                let unsynced = app.provider_store.count_unsynced_standalone_profiles();
                let sync_lbl = if unsynced > 0 {
                    if lang.is_en() {
                        format!("Sync Own Configs ({})", unsynced)
                    } else {
                        format!("从自身配置同步 ({})", unsynced)
                    }
                } else {
                    lang.tr("从自身配置同步", "Sync Own Configs").to_string()
                };
                if icons::action_button(
                    ui,
                    Icon::Swap,
                    &sync_lbl,
                    if unsynced > 0 {
                        t.success
                    } else {
                        t.text_secondary
                    },
                    t.input_bg,
                    t.row_hover,
                    t.border_subtle,
                    t.control_rounding,
                )
                .on_hover_text(lang.tr(
                    "一键同步本软件已有渠道预设及本机已安装工具的当前配置文件到共享接口（自动合并相同 URL + Key，保留激活状态）",
                    "Sync existing saved profiles and live local CLI configs into shared endpoints (auto-merges matching URL + Key)",
                ))
                .clicked()
                {
                    app.sync_own_configs_to_endpoints();
                }

                let batch_targets: Vec<(String, String, bool, crate::switcher::BalanceQueryMode)> = app
                    .provider_store
                    .endpoints
                    .iter()
                    .filter(|ep| {
                        crate::switcher::balance::can_query_balance(
                            &ep.base_url,
                            &ep.api_key,
                            false,
                            ep.balance_mode,
                        )
                    })
                    .map(|ep| (ep.base_url.clone(), ep.api_key.clone(), false, ep.balance_mode))
                    .collect();
                if !batch_targets.is_empty()
                    && icons::action_button(
                        ui,
                        Icon::Refresh,
                        lang.tr("批量查余额", "Check Balances"),
                        t.accent,
                        t.input_bg,
                        t.row_hover,
                        t.border_subtle,
                        t.control_rounding,
                    )
                    .on_hover_text(lang.tr(
                        "按域名去重并串行查询所有已开启余额查询的共享接口",
                        "Serially query balances per host across enabled shared endpoints",
                    ))
                    .clicked()
                {
                    app.trigger_batch_balance_refresh(batch_targets, root_ctx);
                }
            } else if !installed_tools.is_empty()
                && icons::action_button(
                    ui,
                    Icon::Edit,
                    lang.tr("新增渠道", "Add Provider"),
                    t.accent,
                    t.accent_soft,
                    t.row_hover,
                    t.accent,
                    t.control_rounding,
                )
                .clicked()
            {
                app.open_switcher_editor_new(selected_tool);
            }

            if icons::action_button(
                ui,
                Icon::Swap,
                lang.tr("导入 CC Switch", "Import CC Switch"),
                t.success,
                t.input_bg,
                t.row_hover,
                t.border_subtle,
                t.control_rounding,
            )
            .on_hover_text(lang.tr(
                "从 ~/.cc-switch/cc-switch.db 只读导入已有渠道预设",
                "Import provider profiles read-only from ~/.cc-switch/cc-switch.db",
            ))
            .clicked()
            {
                app.import_from_cc_switch();
            }

            if icons::action_button(
                ui,
                Icon::Sparkles,
                lang.tr("导入 Codex++", "Import Codex++"),
                t.purple,
                t.input_bg,
                t.row_hover,
                t.border_subtle,
                t.control_rounding,
            )
            .on_hover_text(lang.tr(
                "从 ~/.codex-session-delete/settings.json 导入 Codex Plus Plus 中转预设",
                "Import relay profiles from Codex Plus Plus (~/.codex-session-delete/settings.json)",
            ))
            .clicked()
            {
                app.import_from_codex_plus_plus();
            }

            if !app.switcher_hub_mode
                && !installed_tools.is_empty()
                && icons::action_button(
                    ui,
                    Icon::Copy,
                    lang.tr("捕获当前配置", "Capture Live"),
                    t.text_primary,
                    t.input_bg,
                    t.row_hover,
                    t.border_subtle,
                    t.control_rounding,
                )
                .on_hover_text(lang.tr(
                    "读取本机当前配置文件并保存为一个渠道预设",
                    "Save current on-disk CLI configuration as a reusable profile",
                ))
                .clicked()
            {
                app.capture_live_provider(selected_tool);
            }

            if icons::action_button(
                ui,
                Icon::Refresh,
                lang.tr("重新检测", "Re-detect"),
                t.text_secondary,
                t.input_bg,
                t.row_hover,
                t.border_subtle,
                t.control_rounding,
            )
            .clicked()
            {
                app.refresh_switcher_live();
                app.sync_tray_menu();
            }
        });
    });
    theme::paint_surface_accents(ui.painter(), header_card.response.rect.shrink(0.5), t);

    // 操作状态反馈条
    if let Some((ok, msg)) = &app.switcher_status {
        ui.add_space(6.0);
        let col = if *ok { t.success } else { t.danger };
        Frame::none()
            .fill(theme::with_alpha(col, 24))
            .stroke(Stroke::new(1.0, theme::with_alpha(col, 110)))
            .rounding(Rounding::same(t.control_rounding))
            .inner_margin(Margin::symmetric(10.0, 6.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(msg).size(11.5).color(col));
            });
    }

    ui.add_space(8.0);

    if app.switcher_hub_mode {
        crate::ui::switcher_hub::render_hub_view(app, ui, root_ctx, &installed_tools, t);
        return;
    }

    if installed_tools.is_empty() {
        let none_card = theme::card_with(t).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.add_space(16.0);
                ui.label(
                    RichText::new(lang.tr(
                        "本机暂未检测到已安装的受支持 AI 工具（未安装的工具已自动隐藏）",
                        "No supported AI tools detected on this machine (uninstalled tools are hidden)",
                    ))
                    .size(13.0)
                    .strong()
                    .color(t.text_secondary),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(lang.tr(
                        "支持探测：Claude Code · OpenAI Codex (CLI/Desktop) · Gemini CLI · OpenCode (CLI/Desktop) · Qwen Code · Kimi Code · iFlow CLI · CodeBuddy / WorkBuddy · OpenClaw",
                        "Supported: Claude Code · OpenAI Codex (CLI/Desktop) · Gemini CLI · OpenCode (CLI/Desktop) · Qwen Code · Kimi Code · iFlow CLI · CodeBuddy / WorkBuddy · OpenClaw",
                    ))
                    .size(11.0)
                    .color(t.text_dim),
                );
                ui.add_space(16.0);
            });
        });
        theme::paint_surface_accents(ui.painter(), none_card.response.rect.shrink(0.5), t);
        return;
    }

    // 3. 当前本地磁盘实时状态卡片
    let tool = app.switcher_selected_tool;
    let tool_col = tool_accent_color(tool);
    let live_opt = app.switcher_live_cache.get(tool.id()).cloned();
    let live_card = theme::card_with(t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("{} · {}", tool.display_name(), lang.tr("本机实时配置", "Live Local Config")))
                    .size(12.0)
                    .strong()
                    .color(tool_col),
            );
            if let Some(live) = &live_opt {
                if live.installed {
                    pill_badge(ui, lang.tr("已检测", "Detected"), t.success, t);
                } else {
                    pill_badge(ui, lang.tr("未检测到目录", "Dir Not Found"), t.text_dim, t);
                }
                if live.is_official {
                    pill_badge(ui, lang.tr("官方 / OAuth", "Official / OAuth"), t.accent, t);
                } else if live.has_official_oauth {
                    pill_badge(ui, lang.tr("保留官方登录", "Official Login Kept"), t.accent, t);
                }
                if live.has_api_key {
                    pill_badge(ui, lang.tr("已配置 Key", "Key Set"), t.cost_gold, t);
                }
            }
        });

        ui.add_space(4.0);
        if let Some(live) = &live_opt {
            let paths_txt = live
                .config_paths
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("  |  ");
            ui.label(RichText::new(paths_txt).font(theme::mono(10.5)).color(t.text_dim));
            if !live.summary.is_empty() {
                ui.label(
                    RichText::new(format!("{}: {}", lang.tr("当前生效", "Active"), live.summary))
                        .size(11.5)
                        .color(t.text_secondary),
                );
            }
            if live.local_proxy_detected {
                ui.add_space(4.0);
                Frame::none()
                    .fill(theme::with_alpha(t.warning, 24))
                    .stroke(Stroke::new(1.0, theme::with_alpha(t.warning, 120)))
                    .rounding(Rounding::same(t.control_rounding))
                    .inner_margin(Margin::symmetric(8.0, 5.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(lang.tr(
                                "⚠ 检测到当前配置指向本机代理（127.0.0.1 / localhost）。若正在使用其他代理网关，直接切换渠道将会覆盖该代理地址。",
                                "⚠ Local proxy address detected (127.0.0.1 / localhost). Switching a profile will overwrite this local proxy URL.",
                            ))
                            .size(10.8)
                            .color(t.warning),
                        );
                    });
            }
        } else {
            ui.label(
                RichText::new(lang.tr("点击「刷新状态」读取本地配置快照", "Click Refresh to inspect local configuration files"))
                    .size(11.0)
                    .color(t.text_muted),
            );
        }
    });
    theme::paint_surface_accents(ui.painter(), live_card.response.rect.shrink(0.5), t);

    // 4. 行内新增/编辑表单
    if app.switcher_editor.open {
        ui.add_space(8.0);
        render_editor_card(app, ui, root_ctx, tool, t);
    }

    ui.add_space(8.0);

    // 5. 渠道卡片列表
    let profiles: Vec<ProviderProfile> = app
        .provider_store
        .profiles
        .iter()
        .filter(|p| p.tool == tool)
        .cloned()
        .collect();
    let active_id = app.provider_store.active_id(tool).map(|s| s.to_string());

    if profiles.is_empty() {
        let empty_card = theme::card_with(t).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.add_space(12.0);
                ui.label(
                    RichText::new(lang.tr(
                        "当前工具暂无渠道预设",
                        "No provider profiles for this tool yet",
                    ))
                    .size(12.5)
                    .color(t.text_muted),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(lang.tr(
                        "你可以点击上方「新增渠道」、「捕获当前配置」，或一键从 CC Switch / Codex++ 导入。",
                        "Use Add Provider, Capture Live, or Import from CC Switch / Codex++ above.",
                    ))
                    .size(11.0)
                    .color(t.text_dim),
                );
                ui.add_space(12.0);
            });
        });
        theme::paint_surface_accents(ui.painter(), empty_card.response.rect.shrink(0.5), t);
        return;
    }

    let mut switch_req: Option<String> = None;
    let mut edit_req: Option<ProviderProfile> = None;
    let mut promote_req: Option<String> = None;
    let mut delete_req: Option<(String, bool)> = None;
    let mut probe_req: Option<(String, String)> = None;
    let mut api_test_req: Option<ProviderProfile> = None;

    for p in &profiles {
        let is_active = active_id.as_deref() == Some(p.id.as_str());
        let is_shared = p.endpoint_id.is_some();
        let card_border = if is_active {
            Stroke::new(1.3, tool_col)
        } else {
            Stroke::new(1.0, t.border_subtle)
        };
        let card_bg = if is_active {
            theme::with_alpha(tool_col, 14)
        } else {
            t.card_bg
        };

        let card_resp = Frame::none()
            .fill(card_bg)
            .stroke(card_border)
            .rounding(Rounding::same(t.card_rounding))
            .inner_margin(Margin::symmetric(12.0, 10.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(RichText::new(&p.name).size(13.0).strong().color(t.text_primary));
                        if is_active {
                            pill_badge(ui, lang.tr("当前启用", "ACTIVE"), t.success, t);
                        }
                        if p.is_official {
                            let official_lbl = if p.tool == SwitchTool::Codex && !p.base_url.trim().is_empty() {
                                lang.tr("官方转发", "OFFICIAL PROXY")
                            } else {
                                lang.tr("官方直连", "OFFICIAL")
                            };
                            pill_badge(ui, official_lbl, t.accent, t);
                        }
                        if is_shared {
                            pill_badge(ui, lang.tr("共享接口", "Shared Key"), t.purple, t);
                        } else {
                            let src_label = match p.source.as_str() {
                                "cc-switch" => "CC Switch",
                                "codex-plus-plus" => "Codex++",
                                "live" => lang.tr("本机捕获", "Live"),
                                _ => lang.tr("手动", "Manual"),
                            };
                            pill_badge(ui, src_label, t.text_muted, t);
                        }
                        if !p.is_official {
                            let api_badge: Option<&str> = match p.tool {
                                SwitchTool::Codex => Some(if p.codex_wire_api.trim() == "chat" {
                                    "Chat"
                                } else {
                                    "Responses"
                                }),
                                SwitchTool::OpenCode => match p.opencode_npm.trim() {
                                    "@ai-sdk/openai" => Some("Responses"),
                                    "@ai-sdk/openai-compatible" | "" => Some("Chat"),
                                    "@ai-sdk/anthropic" => Some("Anthropic"),
                                    "@ai-sdk/google" => Some("Gemini"),
                                    other => Some(other),
                                },
                                SwitchTool::Qwen => Some(
                                    if crate::switcher::hub::normalize_qwen_wire_api(&p.qwen_wire_api)
                                        == "responses"
                                    {
                                        "Responses"
                                    } else {
                                        "Chat"
                                    },
                                ),
                                SwitchTool::Kimi => match p.kimi_provider_type.trim() {
                                    "openai_responses" => Some("Responses"),
                                    "openai_legacy" | "" => Some("Chat"),
                                    other => Some(other),
                                },
                                SwitchTool::OpenClaw => match p.openclaw_api_type.trim() {
                                    "openai-responses" => Some("Responses"),
                                    "openai-completions" | "" => Some("Chat"),
                                    other => Some(other),
                                },
                                _ => None,
                            };
                            if let Some(badge) = api_badge {
                                let badge_col = if badge == "Responses" {
                                    t.accent
                                } else {
                                    t.text_muted
                                };
                                pill_badge(ui, badge, badge_col, t);
                            }
                            if p.tool == SwitchTool::Codex {
                                if p.codex_use_bearer_token {
                                    pill_badge(ui, lang.tr("保留官方登录", "Keep OAuth"), t.success, t);
                                } else {
                                    pill_badge(ui, "auth.json", t.text_dim, t);
                                }
                            }
                        }
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;

                        if icons::action_button(
                            ui,
                            Icon::Close,
                            lang.tr("删除", "Del"),
                            t.danger,
                            t.input_bg,
                            t.row_hover,
                            t.border_subtle,
                            t.control_rounding,
                        )
                        .clicked()
                        {
                            delete_req = Some((p.id.clone(), is_shared));
                        }

                        if icons::action_button(
                            ui,
                            Icon::Edit,
                            lang.tr("编辑", "Edit"),
                            t.text_secondary,
                            t.input_bg,
                            t.row_hover,
                            t.border_subtle,
                            t.control_rounding,
                        )
                        .clicked()
                        {
                            edit_req = Some(p.clone());
                        }

                        if !is_shared
                            && !p.is_official
                            && (!p.base_url.trim().is_empty() || !p.api_key.trim().is_empty())
                            && icons::action_button(
                                ui,
                                Icon::Swap,
                                lang.tr("转为共享", "Share"),
                                t.purple,
                                t.input_bg,
                                t.row_hover,
                                t.border_subtle,
                                t.control_rounding,
                            )
                            .on_hover_text(lang.tr(
                                "将此渠道升级为共享接口，方便同步部署到 Codex / OpenCode 等其他工具",
                                "Promote to a shared endpoint to deploy across Codex, OpenCode and other tools",
                            ))
                            .clicked()
                        {
                            promote_req = Some(p.id.clone());
                        }

                        let can_api_test = !p.base_url.trim().is_empty()
                            || (p.is_official
                                && crate::switcher::models::default_official_base_url(p.tool)
                                    .is_some());
                        if can_api_test {
                            let testing_api = app.switcher_api_testing_ids.contains(&p.id);
                            let test_lbl = if testing_api {
                                lang.tr("测试中...", "Testing...")
                            } else {
                                lang.tr("测试", "Test")
                            };
                            if !testing_api
                                && icons::action_button(
                                    ui,
                                    Icon::Sparkles,
                                    test_lbl,
                                    t.purple,
                                    t.input_bg,
                                    t.row_hover,
                                    t.border_subtle,
                                    t.control_rounding,
                                )
                                .on_hover_text(lang.tr(
                                    "发送「你好」测试当前渠道接口与模型是否可用",
                                    "Send \"你好\" to test this provider's endpoint and model",
                                ))
                                .clicked()
                            {
                                api_test_req = Some(p.clone());
                            } else if testing_api {
                                pill_badge(ui, test_lbl, t.purple, t);
                            }
                        }

                        if !p.is_official && !p.base_url.trim().is_empty() {
                            let probing = app.switcher_probing_ids.contains(&p.id);
                            let ping_lbl = if probing {
                                lang.tr("测速中...", "Testing...")
                            } else {
                                lang.tr("测速", "Ping")
                            };
                            if !probing
                                && icons::action_button(
                                    ui,
                                    Icon::Bolt,
                                    ping_lbl,
                                    t.cost_gold,
                                    t.input_bg,
                                    t.row_hover,
                                    t.border_subtle,
                                    t.control_rounding,
                                )
                                .clicked()
                            {
                                probe_req = Some((p.id.clone(), p.base_url.clone()));
                            } else if probing {
                                pill_badge(ui, ping_lbl, t.cost_gold, t);
                            }
                        }

                        let sw_lbl = if is_active {
                            lang.tr("重新应用", "Re-apply")
                        } else {
                            lang.tr("启用切换", "Switch")
                        };
                        if icons::action_button(
                            ui,
                            Icon::Check,
                            sw_lbl,
                            if is_active { t.success } else { t.accent },
                            if is_active {
                                theme::with_alpha(t.success, 24)
                            } else {
                                t.accent_soft
                            },
                            t.row_hover,
                            if is_active { t.success } else { t.accent },
                            t.control_rounding,
                        )
                        .clicked()
                        {
                            switch_req = Some(p.id.clone());
                        }
                    });
                });

                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    if !p.base_url.is_empty() {
                        ui.label(
                            RichText::new(format!("URL: {}", p.base_url))
                                .font(theme::mono(10.8))
                                .color(t.text_secondary),
                        );
                    } else if p.is_official {
                        ui.label(
                            RichText::new(lang.tr("官方默认端点 (无第三方覆写)", "Official endpoint (no relay override)"))
                                .size(10.8)
                                .color(t.text_muted),
                        );
                    }
                    if !p.model.is_empty() {
                        let model_text = if p.extra_models.is_empty() {
                            format!("{}: {}", lang.tr("模型", "Model"), p.model)
                        } else {
                            format!(
                                "{}: {} (+{})",
                                lang.tr("模型", "Model"),
                                p.model,
                                p.extra_models.len()
                            )
                        };
                        ui.label(
                            RichText::new(model_text)
                                .font(theme::mono(10.8))
                                .color(t.accent),
                        );
                    }
                    if !p.api_key.is_empty() {
                        let revealed = app.switcher_reveal_keys.get(&p.id).copied().unwrap_or(false);
                        let key_display = if revealed {
                            p.api_key.clone()
                        } else {
                            mask_secret(&p.api_key)
                        };
                        ui.label(
                            RichText::new(format!("Key: {}", key_display))
                                .font(theme::mono(10.5))
                                .color(t.text_dim),
                        );
                        let eye_lbl = if revealed {
                            lang.tr("隐藏", "Hide")
                        } else {
                            lang.tr("查看", "Show")
                        };
                        if pill_tab(ui, revealed, eye_lbl, t).clicked() {
                            app.switcher_reveal_keys.insert(p.id.clone(), !revealed);
                        }
                    }
                    if let Some(probe_res) = app.switcher_probe_results.get(&p.id) {
                        match probe_res {
                            Ok((code, ms)) => {
                                pill_badge(ui, &format!("{} ms · HTTP {}", ms, code), t.success, t);
                            }
                            Err(err) => {
                                pill_badge(ui, &format!("ERR: {}", err), t.danger, t);
                            }
                        }
                    }
                    crate::ui::balance_badge::render_balance_badge(
                        ui,
                        app,
                        root_ctx,
                        &p.base_url,
                        &p.api_key,
                        p.is_official,
                        p.balance_mode,
                        t,
                    );
                });

                if let Some(api_res) = app.switcher_api_test_results.get(&p.id) {
                    ui.add_space(4.0);
                    render_api_test_result(ui, api_res, lang, t);
                }

                if !p.notes.is_empty() {
                    ui.add_space(3.0);
                    ui.label(RichText::new(&p.notes).size(10.5).color(t.text_dim));
                }
            });
        theme::paint_surface_accents(ui.painter(), card_resp.response.rect.shrink(0.5), t);
        ui.add_space(6.0);
    }

    if let Some(pid) = switch_req {
        app.switch_provider(tool, &pid);
    }
    if let Some(profile) = edit_req {
        if let Some(ep) = profile
            .endpoint_id
            .as_deref()
            .and_then(|eid| app.provider_store.find_endpoint(eid).cloned())
        {
            app.open_endpoint_editor_edit(&ep, Some(tool));
        } else {
            app.open_switcher_editor_edit(&profile);
        }
    }
    if let Some(pid) = promote_req {
        app.promote_profile_to_endpoint(&pid);
    }
    if let Some((pid, was_shared)) = delete_req
        && app.provider_store.delete(&pid)
    {
        if !cfg!(test) {
            let _ = app.provider_store.save();
        }
        app.sync_tray_menu();
        app.switcher_status = Some((
            true,
            if was_shared {
                lang.tr(
                    "已解除该工具与共享接口的绑定（未修改本地 CLI 文件）",
                    "Unlinked this tool from the shared endpoint (local CLI config untouched)",
                )
            } else {
                lang.tr(
                    "已删除该渠道预设（未修改本地 CLI 文件）",
                    "Profile deleted (local CLI config untouched)",
                )
            }
            .to_string(),
        ));
    }
    if let Some((pid, url)) = probe_req {
        app.trigger_provider_probe(pid, url, root_ctx);
    }
    if let Some(profile) = api_test_req {
        app.trigger_profile_card_api_test(&profile, root_ctx);
    }
}

fn render_editor_card(
    app: &mut TokenHudApp,
    ui: &mut egui::Ui,
    root_ctx: &egui::Context,
    tool: SwitchTool,
    t: &ThemeTokens,
) {
    let lang = app.config.lang();
    let title = if app.switcher_editor.editing_id.is_some() {
        lang.tr("编辑渠道预设", "Edit Provider Profile")
    } else {
        lang.tr("新增渠道预设", "New Provider Profile")
    };

    let card = theme::card_with(t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("{} · {}", title, tool.display_name()))
                    .size(12.5)
                    .strong()
                    .color(t.accent),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if toggle_switch(ui, &mut app.switcher_editor.is_official, t).changed() {}
                ui.label(
                    RichText::new(lang.tr("官方直连模式 (清除第三方代理覆写)", "Official Mode"))
                        .size(11.0)
                        .color(t.text_secondary),
                );
            });
        });

        ui.add_space(6.0);
        if !app.switcher_editor.is_official {
            let presets = crate::switcher::presets::presets_for_tool(tool);
            if !presets.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(
                        RichText::new(lang.tr("国产快捷模板:", "Quick Presets:"))
                            .size(11.0)
                            .color(t.text_muted),
                    );
                    for preset in presets {
                        let lbl = if lang.is_en() {
                            preset.label_en
                        } else {
                            preset.label_zh
                        };
                        if pill_tab(
                            ui,
                            app.switcher_editor.base_url.trim() == preset.base_url,
                            lbl,
                            t,
                        )
                        .clicked()
                        {
                            if app.switcher_editor.name.trim().is_empty() {
                                app.switcher_editor.name = lbl.to_string();
                            }
                            app.switcher_editor.base_url = preset.base_url.to_string();
                            app.switcher_editor.model = preset.default_model.to_string();
                            app.switcher_editor.extra_provider_key = preset.id.to_string();
                            app.switcher_editor.kimi_provider_type = preset.kimi_type.to_string();
                            app.switcher_editor.openclaw_api_type = preset.openclaw_api.to_string();
                            app.switcher_editor.qwen_wire_api.clear();
                            if tool == SwitchTool::OpenCode {
                                app.switcher_editor.opencode_npm =
                                    "@ai-sdk/openai-compatible".to_string();
                            }
                        }
                    }
                });
                ui.add_space(5.0);
            }
        }
        let mut trigger_api_test = false;
        egui::Grid::new("switcher_editor_grid")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label(RichText::new(lang.tr("名称:", "Name:")).size(11.5).color(t.text_secondary));
                ui.add(
                    egui::TextEdit::singleline(&mut app.switcher_editor.name)
                        .desired_width(320.0)
                        .hint_text(lang.tr("例如：官方 / 云桥中转", "e.g. Official / Relay A")),
                );
                ui.end_row();

                if !app.switcher_editor.is_official || tool == SwitchTool::Codex {
                    let (url_label, url_hint) = if app.switcher_editor.is_official {
                        (
                            lang.tr("转发地址 (可选):", "Forward URL (opt):"),
                            lang.tr(
                                "留空直连官方；填写则保留官方登录并写入 openai_base_url",
                                "Leave empty for official direct; set to forward via openai_base_url",
                            ),
                        )
                    } else {
                        ("Base URL:", "https://api.example.com")
                    };
                    ui.label(RichText::new(url_label).size(11.5).color(t.text_secondary));
                    ui.add(
                        egui::TextEdit::singleline(&mut app.switcher_editor.base_url)
                            .desired_width(380.0)
                            .hint_text(url_hint),
                    );
                    ui.end_row();
                }

                ui.label(RichText::new("API Key:").size(11.5).color(t.text_secondary));
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.switcher_editor.api_key)
                            .password(!app.switcher_editor.reveal_key)
                            .desired_width(320.0)
                            .hint_text(if app.switcher_editor.is_official {
                                lang.tr("留空则保留官方 OAuth 登录", "Leave empty for OAuth")
                            } else {
                                "sk-..."
                            }),
                    );
                    let lbl = if app.switcher_editor.reveal_key {
                        lang.tr("隐藏", "Hide")
                    } else {
                        lang.tr("显示", "Show")
                    };
                    if pill_tab(ui, app.switcher_editor.reveal_key, lbl, t).clicked() {
                        app.switcher_editor.reveal_key = !app.switcher_editor.reveal_key;
                    }
                });
                ui.end_row();

                ui.label(RichText::new(lang.tr("默认模型:", "Default Model:")).size(11.5).color(t.text_secondary));
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.switcher_editor.model)
                            .desired_width(290.0)
                            .hint_text(match tool {
                                SwitchTool::Claude => "claude-sonnet-4-6",
                                SwitchTool::Codex => "gpt-5.4",
                                SwitchTool::Gemini => "gemini-2.5-pro",
                                SwitchTool::OpenCode => "deepseek-v4",
                                SwitchTool::Qwen => "qwen3-coder-plus",
                                SwitchTool::Kimi => "kimi-for-coding",
                                SwitchTool::IFlow => "Qwen3-Coder",
                                SwitchTool::CodeBuddy => "glm-4.7",
                                SwitchTool::OpenClaw => "deepseek-chat",
                            }),
                    );
                    if app.switcher_editor.is_fetching_models {
                        pill_badge(ui, lang.tr("获取中...", "Fetching..."), t.accent, t);
                    } else if icons::action_button(
                        ui,
                        Icon::Refresh,
                        lang.tr("获取模型", "Fetch Models"),
                        t.accent,
                        t.accent_soft,
                        t.row_hover,
                        t.accent,
                        t.control_rounding,
                    )
                    .on_hover_text(lang.tr(
                        "自动请求当前渠道的 /models 接口拉取可用模型列表",
                        "Query the provider's /models endpoint to populate available models",
                    ))
                    .clicked()
                    {
                        app.trigger_fetch_provider_models(root_ctx);
                    }
                });
                ui.end_row();

                match tool {
                    SwitchTool::Claude if !app.switcher_editor.is_official => {
                        ui.label(RichText::new("Opus / Sonnet / Haiku:").size(11.0).color(t.text_muted));
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut app.switcher_editor.claude_opus)
                                    .desired_width(115.0)
                                    .hint_text("Opus"),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut app.switcher_editor.claude_sonnet)
                                    .desired_width(115.0)
                                    .hint_text("Sonnet"),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut app.switcher_editor.claude_haiku)
                                    .desired_width(115.0)
                                    .hint_text("Haiku"),
                            );
                        });
                        ui.end_row();
                    }
                    SwitchTool::Codex if !app.switcher_editor.is_official => {
                        ui.label(
                            RichText::new(lang.tr("Provider / 接口类型:", "Provider / Wire API:"))
                                .size(11.0)
                                .color(t.text_muted),
                        );
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut app.switcher_editor.codex_provider_key)
                                    .desired_width(120.0)
                                    .hint_text("custom"),
                            );
                            for (w, tip) in [
                                (
                                    "responses",
                                    lang.tr("Responses API (/v1/responses)", "Responses API (/v1/responses)"),
                                ),
                                (
                                    "chat",
                                    lang.tr(
                                        "标准 Chat Completions (/v1/chat/completions)",
                                        "Standard Chat Completions (/v1/chat/completions)",
                                    ),
                                ),
                            ] {
                                if pill_tab(ui, app.switcher_editor.codex_wire_api == w, w, t)
                                    .on_hover_text(tip)
                                    .clicked()
                                {
                                    app.switcher_editor.codex_wire_api = w.to_string();
                                }
                            }
                            if toggle_switch(ui, &mut app.switcher_editor.codex_use_bearer_token, t)
                                .changed()
                            {}
                            ui.label(
                                RichText::new(lang.tr("保留官方登录 (Bearer)", "Keep Official Login (Bearer)"))
                                    .size(10.8)
                                    .color(t.text_muted),
                            )
                            .on_hover_text(lang.tr(
                                "开启后将 Key 写入 config.toml 的 experimental_bearer_token，保留并恢复 auth.json 中的 ChatGPT OAuth；关闭则写入 auth.json 的 OPENAI_API_KEY",
                                "Write key to experimental_bearer_token in config.toml and preserve/restore ChatGPT OAuth in auth.json; turn off to write OPENAI_API_KEY in auth.json",
                            ));
                        });
                        ui.end_row();

                        ui.label(
                            RichText::new(lang.tr("Codex 目录模型:", "Codex Catalog:"))
                                .size(11.0)
                                .color(t.text_muted),
                        );
                        ui.horizontal_wrapped(|ui| {
                            let catalog_count = usize::from(!app.switcher_editor.model.trim().is_empty())
                                + app.switcher_editor.extra_models.len();
                            pill_badge(
                                ui,
                                &if lang.is_en() {
                                    format!("{} model(s)", catalog_count)
                                } else {
                                    format!("{} 个模型", catalog_count)
                                },
                                if catalog_count > 1 {
                                    t.success
                                } else {
                                    t.accent
                                },
                                t,
                            );
                            if !app.switcher_editor.extra_models.is_empty() {
                                if icons::action_button(
                                    ui,
                                    Icon::Reset,
                                    lang.tr("仅保留默认", "Default Only"),
                                    t.text_secondary,
                                    t.input_bg,
                                    t.row_hover,
                                    t.border_subtle,
                                    t.control_rounding,
                                )
                                .clicked()
                                {
                                    app.switcher_editor.extra_models.clear();
                                }
                            } else {
                                ui.label(
                                    RichText::new(lang.tr(
                                        "点击「获取模型」可自动同步全部可用模型到 Codex 下拉列表",
                                        "Click 'Fetch Models' to sync all relay models to Codex picker",
                                    ))
                                    .size(10.5)
                                    .color(t.text_dim),
                                );
                            }
                        });
                        ui.end_row();
                    }
                    SwitchTool::OpenCode if !app.switcher_editor.is_official => {
                        ui.label(RichText::new("Provider Key:").size(11.0).color(t.text_muted));
                        ui.add(
                            egui::TextEdit::singleline(&mut app.switcher_editor.opencode_provider_key)
                                .desired_width(180.0)
                                .hint_text("custom"),
                        );
                        ui.end_row();

                        ui.label(
                            RichText::new(lang.tr("接口类型 (NPM):", "API Type (NPM):"))
                                .size(11.0)
                                .color(t.text_muted),
                        );
                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                for (lbl, npm_pkg, tip) in [
                                    (
                                        "Chat",
                                        "@ai-sdk/openai-compatible",
                                        "/v1/chat/completions (@ai-sdk/openai-compatible)",
                                    ),
                                    (
                                        "Responses",
                                        "@ai-sdk/openai",
                                        "/v1/responses (@ai-sdk/openai)",
                                    ),
                                    (
                                        "Anthropic",
                                        "@ai-sdk/anthropic",
                                        "/v1/messages (@ai-sdk/anthropic)",
                                    ),
                                    (
                                        "Gemini",
                                        "@ai-sdk/google",
                                        "/v1beta (@ai-sdk/google)",
                                    ),
                                ] {
                                    if pill_tab(
                                        ui,
                                        app.switcher_editor.opencode_npm.trim() == npm_pkg,
                                        lbl,
                                        t,
                                    )
                                    .on_hover_text(tip)
                                    .clicked()
                                    {
                                        app.switcher_editor.opencode_npm = npm_pkg.to_string();
                                    }
                                }
                            });
                            ui.add_space(3.0);
                            ui.add(
                                egui::TextEdit::singleline(&mut app.switcher_editor.opencode_npm)
                                    .desired_width(240.0)
                                    .hint_text("@ai-sdk/openai-compatible"),
                            );
                        });
                        ui.end_row();
                    }
                    SwitchTool::Qwen if !app.switcher_editor.is_official => {
                        ui.label(
                            RichText::new(lang.tr("接口类型:", "API Type:"))
                                .size(11.0)
                                .color(t.text_muted),
                        );
                        ui.horizontal_wrapped(|ui| {
                            let cur_qw = crate::switcher::hub::normalize_qwen_wire_api(
                                &app.switcher_editor.qwen_wire_api,
                            );
                            for (qw_val, qw_lbl, qw_tip) in [
                                (
                                    "",
                                    "Chat",
                                    lang.tr(
                                        "标准 Chat Completions (/v1/chat/completions)",
                                        "Standard Chat Completions (/v1/chat/completions)",
                                    ),
                                ),
                                (
                                    "responses",
                                    "Responses",
                                    lang.tr(
                                        "Responses API (/v1/responses，写入 wireApi: responses)",
                                        "Responses API (/v1/responses, writes wireApi: responses)",
                                    ),
                                ),
                            ] {
                                if pill_tab(ui, cur_qw == qw_val, qw_lbl, t)
                                    .on_hover_text(qw_tip)
                                    .clicked()
                                {
                                    app.switcher_editor.qwen_wire_api = qw_val.to_string();
                                }
                            }
                        });
                        ui.end_row();
                    }
                    SwitchTool::Kimi if !app.switcher_editor.is_official => {
                        ui.label(RichText::new("Kimi Key / Type:").size(11.0).color(t.text_muted));
                        ui.horizontal_wrapped(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut app.switcher_editor.extra_provider_key)
                                    .desired_width(110.0)
                                    .hint_text("custom"),
                            );
                            for (kt, tip) in [
                                ("openai_legacy", "/v1/chat/completions (openai_legacy)"),
                                ("openai_responses", "/v1/responses (openai_responses)"),
                                ("kimi", "Kimi Coding native"),
                                ("openai", "OpenAI provider type"),
                                ("anthropic", "/v1/messages (anthropic)"),
                            ] {
                                if pill_tab(ui, app.switcher_editor.kimi_provider_type == kt, kt, t)
                                    .on_hover_text(tip)
                                    .clicked()
                                {
                                    app.switcher_editor.kimi_provider_type = kt.to_string();
                                }
                            }
                        });
                        ui.end_row();
                    }
                    SwitchTool::OpenClaw if !app.switcher_editor.is_official => {
                        ui.label(RichText::new("OpenClaw Key / API:").size(11.0).color(t.text_muted));
                        ui.horizontal_wrapped(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut app.switcher_editor.extra_provider_key)
                                    .desired_width(105.0)
                                    .hint_text("custom"),
                            );
                            for (api_t, tip) in [
                                ("openai-completions", "/v1/chat/completions"),
                                ("openai-responses", "/v1/responses"),
                                ("anthropic-messages", "/v1/messages"),
                                ("google-generative-ai", "/v1beta"),
                            ] {
                                if pill_tab(ui, app.switcher_editor.openclaw_api_type == api_t, api_t, t)
                                    .on_hover_text(tip)
                                    .clicked()
                                {
                                    app.switcher_editor.openclaw_api_type = api_t.to_string();
                                }
                            }
                        });
                        ui.end_row();
                    }
                    SwitchTool::CodeBuddy if !app.switcher_editor.is_official => {
                        ui.label(RichText::new("Vendor Key:").size(11.0).color(t.text_muted));
                        ui.add(
                            egui::TextEdit::singleline(&mut app.switcher_editor.extra_provider_key)
                                .desired_width(180.0)
                                .hint_text("CustomVendor"),
                        );
                        ui.end_row();
                    }
                    _ => {}
                }

                if !app.switcher_editor.is_official {
                    ui.label(
                        RichText::new(lang.tr("余额查询:", "Balance:"))
                            .size(11.0)
                            .color(t.text_muted),
                    );
                    crate::ui::balance_badge::render_balance_mode_selector(
                        ui,
                        &mut app.switcher_editor.balance_mode,
                        &app.switcher_editor.base_url,
                        lang,
                        t,
                    );
                    ui.end_row();
                }

                ui.label(RichText::new(lang.tr("备注:", "Notes:")).size(11.0).color(t.text_muted));
                ui.add(
                    egui::TextEdit::singleline(&mut app.switcher_editor.notes)
                        .desired_width(380.0),
                );
                ui.end_row();

                ui.label(RichText::new(lang.tr("接口测试:", "API Test:")).size(11.0).color(t.text_muted));
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.switcher_editor.test_prompt)
                            .desired_width(220.0)
                            .hint_text(crate::switcher::DEFAULT_API_TEST_PROMPT),
                    );
                    if app.switcher_editor.is_testing_api {
                        pill_badge(ui, lang.tr("测试中...", "Testing..."), t.purple, t);
                    } else if icons::action_button(
                        ui,
                        Icon::Sparkles,
                        lang.tr("测试接口", "Test API"),
                        t.purple,
                        theme::with_alpha(t.purple, 22),
                        t.row_hover,
                        t.purple,
                        t.control_rounding,
                    )
                    .on_hover_text(lang.tr(
                        "按当前选择的接口类型与模型发送测试消息（默认「你好」）",
                        "Send test prompt (default \"你好\") using selected protocol and model",
                    ))
                    .clicked()
                    {
                        trigger_api_test = true;
                    }
                });
                ui.end_row();
            });

        if trigger_api_test {
            app.trigger_profile_editor_api_test(root_ctx);
        }

        if let Some(api_res) = &app.switcher_editor.api_test_result {
            ui.add_space(5.0);
            render_api_test_result(ui, api_res, lang, t);
        }

        if let Some((ok, msg)) = &app.switcher_editor.fetch_models_status {
            ui.add_space(5.0);
            let col = if *ok { t.success } else { t.danger };
            ui.label(RichText::new(msg).size(11.0).color(col));
        }

        if !app.switcher_editor.fetched_models.is_empty() {
            ui.add_space(6.0);
            Frame::none()
                .fill(t.input_bg)
                .stroke(Stroke::new(1.0, t.border_subtle))
                .rounding(Rounding::same(t.control_rounding))
                .inner_margin(Margin::symmetric(10.0, 8.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let q = app.switcher_editor.model_filter.trim().to_ascii_lowercase();
                    let filtered: Vec<String> = app
                        .switcher_editor
                        .fetched_models
                        .iter()
                        .filter(|m| q.is_empty() || m.to_ascii_lowercase().contains(&q))
                        .cloned()
                        .collect();

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.add(
                            egui::TextEdit::singleline(&mut app.switcher_editor.model_filter)
                                .desired_width(180.0)
                                .hint_text(lang.tr("筛选模型...", "Filter models...")),
                        );
                        pill_badge(
                            ui,
                            &format!("{}/{}", filtered.len(), app.switcher_editor.fetched_models.len()),
                            t.accent,
                            t,
                        );

                        if tool == SwitchTool::Claude && !app.switcher_editor.is_official {
                            ui.label(RichText::new(lang.tr("填入:", "Target:")).size(10.8).color(t.text_muted));
                            for (slot_idx, slot_lbl) in [
                                (0usize, lang.tr("默认", "Default")),
                                (1usize, "Opus"),
                                (2usize, "Sonnet"),
                                (3usize, "Haiku"),
                            ] {
                                if pill_tab(ui, app.switcher_editor.claude_pick_slot == slot_idx, slot_lbl, t).clicked() {
                                    app.switcher_editor.claude_pick_slot = slot_idx;
                                }
                            }
                        } else if tool == SwitchTool::OpenCode && !app.switcher_editor.is_official {
                            if icons::action_button(
                                ui,
                                Icon::Check,
                                lang.tr("同步全部到 OpenCode", "Sync All to OpenCode"),
                                t.success,
                                t.card_bg,
                                t.row_hover,
                                t.border_subtle,
                                t.control_rounding,
                            )
                            .clicked()
                            {
                                let all = app.switcher_editor.fetched_models.clone();
                                if let Some(first) = all.first() {
                                    if app.switcher_editor.model.trim().is_empty() {
                                        app.switcher_editor.model = first.clone();
                                    }
                                }
                                let primary = app.switcher_editor.model.trim().to_string();
                                app.switcher_editor.extra_models = all
                                    .into_iter()
                                    .filter(|m| m != &primary)
                                    .collect();
                                app.switcher_editor.fetch_models_status = Some((
                                    true,
                                    lang.tr("已同步全部模型至 OpenCode extra_models", "Synced all models to OpenCode config")
                                        .to_string(),
                                ));
                            }
                        } else if tool == SwitchTool::Codex && !app.switcher_editor.is_official {
                            if icons::action_button(
                                ui,
                                Icon::Check,
                                lang.tr("同步全部到 Codex", "Sync All to Codex"),
                                t.success,
                                t.card_bg,
                                t.row_hover,
                                t.border_subtle,
                                t.control_rounding,
                            )
                            .clicked()
                            {
                                let all = app.switcher_editor.fetched_models.clone();
                                if let Some(first) = all.first() {
                                    if app.switcher_editor.model.trim().is_empty() {
                                        app.switcher_editor.model = first.clone();
                                    }
                                }
                                let primary = app.switcher_editor.model.trim().to_string();
                                let mut seen = std::collections::HashSet::new();
                                if !primary.is_empty() {
                                    seen.insert(primary.to_ascii_lowercase());
                                }
                                app.switcher_editor.extra_models = all
                                    .into_iter()
                                    .filter(|m| {
                                        let trimmed = m.trim();
                                        !trimmed.is_empty()
                                            && seen.insert(trimmed.to_ascii_lowercase())
                                    })
                                    .collect();
                                app.switcher_editor.fetch_models_status = Some((
                                    true,
                                    lang.tr(
                                        "已同步全部模型到 Codex 模型目录",
                                        "Synced all models to Codex model catalog",
                                    )
                                    .to_string(),
                                ));
                            }
                            if !app.switcher_editor.extra_models.is_empty()
                                && icons::action_button(
                                    ui,
                                    Icon::Reset,
                                    lang.tr("仅保留默认", "Default Only"),
                                    t.text_secondary,
                                    t.card_bg,
                                    t.row_hover,
                                    t.border_subtle,
                                    t.control_rounding,
                                )
                                .clicked()
                            {
                                app.switcher_editor.extra_models.clear();
                                app.switcher_editor.fetch_models_status = Some((
                                    true,
                                    lang.tr(
                                        "已清空扩展模型，Codex 将仅展示当前默认模型",
                                        "Cleared extra models; Codex will list default model only",
                                    )
                                    .to_string(),
                                ));
                            }
                        }
                    });

                    ui.add_space(6.0);
                    let current_target = match (tool, app.switcher_editor.claude_pick_slot) {
                        (SwitchTool::Claude, 1) => app.switcher_editor.claude_opus.as_str(),
                        (SwitchTool::Claude, 2) => app.switcher_editor.claude_sonnet.as_str(),
                        (SwitchTool::Claude, 3) => app.switcher_editor.claude_haiku.as_str(),
                        _ => app.switcher_editor.model.as_str(),
                    }
                    .trim()
                    .to_string();

                    let mut picked_model: Option<String> = None;
                    egui::ScrollArea::vertical()
                        .id_salt("switcher_fetched_models_scroll")
                        .max_height(130.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                ui.spacing_mut().item_spacing.y = 4.0;
                                for m in &filtered {
                                    let selected = m == &current_target;
                                    if pill_tab(ui, selected, m, t).clicked() {
                                        picked_model = Some(m.clone());
                                    }
                                }
                            });
                        });

                    if let Some(m) = picked_model {
                        match (tool, app.switcher_editor.claude_pick_slot) {
                            (SwitchTool::Claude, 1) => app.switcher_editor.claude_opus = m,
                            (SwitchTool::Claude, 2) => app.switcher_editor.claude_sonnet = m,
                            (SwitchTool::Claude, 3) => app.switcher_editor.claude_haiku = m,
                            (SwitchTool::Codex | SwitchTool::OpenCode, _)
                                if !app.switcher_editor.is_official
                                    && !app.switcher_editor.extra_models.is_empty() =>
                            {
                                let prev = app.switcher_editor.model.trim().to_string();
                                if !prev.is_empty()
                                    && !prev.eq_ignore_ascii_case(&m)
                                    && !app
                                        .switcher_editor
                                        .extra_models
                                        .iter()
                                        .any(|e| e.eq_ignore_ascii_case(&prev))
                                {
                                    app.switcher_editor.extra_models.push(prev);
                                }
                                app.switcher_editor
                                    .extra_models
                                    .retain(|e| !e.eq_ignore_ascii_case(&m));
                                app.switcher_editor.model = m;
                            }
                            _ => app.switcher_editor.model = m,
                        }
                    }
                });
        }

        if let Some(err) = &app.switcher_editor.error {
            ui.add_space(4.0);
            ui.label(RichText::new(err).size(11.0).color(t.danger));
        }

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if icons::action_button(
                ui,
                Icon::Check,
                lang.tr("保存预设", "Save Profile"),
                t.success,
                theme::with_alpha(t.success, 24),
                t.row_hover,
                t.success,
                t.control_rounding,
            )
            .clicked()
            {
                app.save_switcher_editor();
            }
            if icons::action_button(
                ui,
                Icon::Close,
                lang.tr("取消", "Cancel"),
                t.text_muted,
                t.input_bg,
                t.row_hover,
                t.border_subtle,
                t.control_rounding,
            )
            .clicked()
            {
                app.switcher_editor.open = false;
                app.switcher_editor.error = None;
            }
        });
    });
    theme::paint_surface_accents(ui.painter(), card.response.rect.shrink(0.5), t);
}
