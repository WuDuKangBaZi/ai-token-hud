use std::collections::HashSet;
use eframe::egui;
use egui::{Frame, Margin, RichText, Rounding, Stroke};

use crate::app::TokenHudApp;
use crate::switcher::{
    mask_secret, ApiKeyEndpoint, ApiProtocol, SwitchTool, ToolDeploymentOverride,
};
use crate::theme::{self, ThemeTokens};
use crate::ui::icons::{self, Icon};
use crate::ui::switcher_page::tool_accent_color;
use crate::ui::{pill_badge, pill_tab, toggle_switch};

/// 共享接口中心视图：以 API Key 为主体，统一维护凭证并一键部署到多个目标工具
pub fn render_hub_view(
    app: &mut TokenHudApp,
    ui: &mut egui::Ui,
    root_ctx: &egui::Context,
    installed_tools: &[SwitchTool],
    t: &ThemeTokens,
) {
    let lang = app.config.lang();

    // 1. 已安装工具实时状态概览条（点击可跳转对应工具单页 / 官方模式）
    if !installed_tools.is_empty() {
        let mut jump_tool: Option<SwitchTool> = None;
        let strip_card = theme::card_with(t).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(lang.tr("已安装工具实时状态", "Installed Tools Live Status"))
                        .size(12.0)
                        .strong()
                        .color(t.text_primary),
                );
                ui.label(
                    RichText::new(lang.tr(
                        "点击工具可进入单工具详情与官方 OAuth 模式",
                        "Click any tool for single-tool config or Official mode",
                    ))
                    .size(10.8)
                    .color(t.text_dim),
                );
            });
            ui.add_space(5.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.spacing_mut().item_spacing.y = 5.0;
                for &tool in installed_tools {
                    let active_name = app
                        .provider_store
                        .active_id(tool)
                        .and_then(|id| app.provider_store.find_by_id(id))
                        .map(|p| p.name.clone())
                        .or_else(|| {
                            app.switcher_live_cache
                                .get(tool.id())
                                .map(|s| s.summary.clone())
                                .filter(|s| !s.is_empty())
                        })
                        .unwrap_or_else(|| lang.tr("未绑定", "Unbound").to_string());
                    let label = format!("● {} · {}", tool.display_name(), active_name);
                    let resp = pill_tab(ui, false, &label, t).on_hover_text(
                        app.switcher_live_cache
                            .get(tool.id())
                            .map(|s| s.summary.as_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or(tool.display_name()),
                    );
                    if resp.clicked() {
                        jump_tool = Some(tool);
                    }
                }
            });
        });
        theme::paint_surface_accents(ui.painter(), strip_card.response.rect.shrink(0.5), t);
        if let Some(tool) = jump_tool {
            app.switcher_hub_mode = false;
            app.switcher_selected_tool = tool;
            app.endpoint_editor.open = false;
            app.endpoint_editor.error = None;
            return;
        }
    }

    // 2. 行内共享接口新增/编辑表单
    if app.endpoint_editor.open {
        ui.add_space(8.0);
        render_endpoint_editor(app, ui, root_ctx, installed_tools, t);
    }

    ui.add_space(8.0);

    // 3. 共享接口卡片列表
    let endpoints: Vec<ApiKeyEndpoint> = app.provider_store.endpoints.clone();
    let unsynced = app.provider_store.count_unsynced_standalone_profiles();

    if endpoints.is_empty() {
        let mut sync_own_now = false;
        let mut create_now = false;
        let empty_card = theme::card_with(t).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.add_space(12.0);
                ui.label(
                    RichText::new(lang.tr(
                        "暂无共享 API Key 接口",
                        "No shared API key endpoints yet",
                    ))
                    .size(12.5)
                    .color(t.text_muted),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(lang.tr(
                        "你可以直接「从自身配置同步」（读取本软件已有渠道及本机各工具当前配置文件），或手动新增一个共享接口一对多部署。",
                        "Sync from your existing saved profiles & live CLI configs in one click, or create a new shared endpoint to deploy across tools.",
                    ))
                    .size(11.0)
                    .color(t.text_dim),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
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
                        create_now = true;
                    }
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
                        t.success,
                        theme::with_alpha(t.success, 24),
                        t.row_hover,
                        t.success,
                        t.control_rounding,
                    )
                    .clicked()
                    {
                        sync_own_now = true;
                    }
                });
                ui.add_space(8.0);
            });
        });
        theme::paint_surface_accents(ui.painter(), empty_card.response.rect.shrink(0.5), t);
        if create_now {
            app.open_endpoint_editor_new();
        }
        if sync_own_now {
            app.sync_own_configs_to_endpoints();
        }
        return;
    }

    let mut deploy_all_req: Option<String> = None;
    let mut deploy_one_req: Option<(String, SwitchTool)> = None;
    let mut edit_req: Option<(ApiKeyEndpoint, Option<SwitchTool>)> = None;
    let mut delete_req: Option<String> = None;
    let mut probe_req: Option<(String, String)> = None;
    let mut api_test_req: Option<ApiKeyEndpoint> = None;

    for ep in &endpoints {
        render_endpoint_card(
            app,
            ui,
            root_ctx,
            ep,
            installed_tools,
            t,
            &mut deploy_all_req,
            &mut deploy_one_req,
            &mut edit_req,
            &mut delete_req,
            &mut probe_req,
            &mut api_test_req,
        );
        ui.add_space(6.0);
    }

    if let Some(ep_id) = deploy_all_req {
        app.deploy_endpoint(&ep_id, None);
    }
    if let Some((ep_id, tool)) = deploy_one_req {
        app.deploy_endpoint(&ep_id, Some(tool));
    }
    if let Some((ep, focus)) = edit_req {
        app.open_endpoint_editor_edit(&ep, focus);
    }
    if let Some(ep_id) = delete_req
        && app.provider_store.delete_endpoint(&ep_id)
    {
        if !cfg!(test) {
            let _ = app.provider_store.save();
        }
        app.sync_tray_menu();
        app.switcher_status = Some((
            true,
            lang.tr(
                "已删除共享接口及其绑定渠道（未修改本地 CLI 配置文件）",
                "Shared endpoint deleted (local CLI config files untouched)",
            )
            .to_string(),
        ));
    }
    if let Some((ep_id, url)) = probe_req {
        app.trigger_provider_probe(ep_id, url, root_ctx);
    }
    if let Some(ep) = api_test_req {
        app.trigger_endpoint_card_api_test(&ep, root_ctx);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_endpoint_card(
    app: &mut TokenHudApp,
    ui: &mut egui::Ui,
    root_ctx: &egui::Context,
    ep: &ApiKeyEndpoint,
    installed_tools: &[SwitchTool],
    t: &ThemeTokens,
    deploy_all_req: &mut Option<String>,
    deploy_one_req: &mut Option<(String, SwitchTool)>,
    edit_req: &mut Option<(ApiKeyEndpoint, Option<SwitchTool>)>,
    delete_req: &mut Option<String>,
    probe_req: &mut Option<(String, String)>,
    api_test_req: &mut Option<ApiKeyEndpoint>,
) {
    let lang = app.config.lang();
    let active_count = ep
        .target_tools
        .iter()
        .filter(|tool| app.provider_store.is_endpoint_active_on(&ep.id, **tool))
        .count();
    let any_active = active_count > 0;
    let card_border = if any_active {
        Stroke::new(1.3, t.accent)
    } else {
        Stroke::new(1.0, t.border_subtle)
    };
    let card_bg = if any_active {
        theme::with_alpha(t.accent, 14)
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
                    ui.label(
                        RichText::new(&ep.name)
                            .size(13.0)
                            .strong()
                            .color(t.text_primary),
                    );
                    pill_badge(ui, ep.protocol.label(lang.is_en()), t.purple, t);
                    if any_active {
                        pill_badge(
                            ui,
                            &if lang.is_en() {
                                format!("ACTIVE ON {}", active_count)
                            } else {
                                format!("已启用于 {} 个工具", active_count)
                            },
                            t.success,
                            t,
                        );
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
                        *delete_req = Some(ep.id.clone());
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
                        *edit_req = Some((ep.clone(), None));
                    }

                    if !ep.base_url.trim().is_empty() {
                        let testing_api = app.switcher_api_testing_ids.contains(&ep.id);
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
                                "发送「你好」测试当前共享接口协议与默认模型是否可用",
                                "Send \"你好\" to test this shared endpoint's protocol and default model",
                            ))
                            .clicked()
                        {
                            *api_test_req = Some(ep.clone());
                        } else if testing_api {
                            pill_badge(ui, test_lbl, t.purple, t);
                        }

                        let probing = app.switcher_probing_ids.contains(&ep.id);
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
                            *probe_req = Some((ep.id.clone(), ep.base_url.clone()));
                        } else if probing {
                            pill_badge(ui, ping_lbl, t.cost_gold, t);
                        }
                    }

                    let deploy_count = if installed_tools.is_empty() {
                        ep.target_tools.len()
                    } else {
                        let installed_targets = ep
                            .target_tools
                            .iter()
                            .filter(|tool| installed_tools.contains(tool))
                            .count();
                        if installed_targets == 0 {
                            ep.target_tools.len()
                        } else {
                            installed_targets
                        }
                    };
                    let deploy_lbl = if any_active {
                        if lang.is_en() {
                            format!("Re-deploy ({})", deploy_count)
                        } else {
                            format!("重新部署 ({})", deploy_count)
                        }
                    } else if lang.is_en() {
                        format!("Deploy All ({})", deploy_count)
                    } else {
                        format!("一键部署 ({})", deploy_count)
                    };
                    if icons::action_button(
                        ui,
                        Icon::Check,
                        &deploy_lbl,
                        if any_active { t.success } else { t.accent },
                        if any_active {
                            theme::with_alpha(t.success, 24)
                        } else {
                            t.accent_soft
                        },
                        t.row_hover,
                        if any_active { t.success } else { t.accent },
                        t.control_rounding,
                    )
                    .clicked()
                    {
                        *deploy_all_req = Some(ep.id.clone());
                    }
                });
            });

            ui.add_space(5.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if !ep.base_url.is_empty() {
                    ui.label(
                        RichText::new(format!("URL: {}", ep.base_url))
                            .font(theme::mono(10.8))
                            .color(t.text_secondary),
                    );
                }
                if !ep.default_model.is_empty() {
                    let extra_cnt = ep
                        .models
                        .iter()
                        .filter(|m| !m.eq_ignore_ascii_case(ep.default_model.trim()))
                        .count();
                    let model_text = if extra_cnt == 0 {
                        format!("{}: {}", lang.tr("模型", "Model"), ep.default_model)
                    } else {
                        format!(
                            "{}: {} (+{})",
                            lang.tr("模型", "Model"),
                            ep.default_model,
                            extra_cnt
                        )
                    };
                    ui.label(
                        RichText::new(model_text)
                            .font(theme::mono(10.8))
                            .color(t.accent),
                    );
                }
                if !ep.api_key.is_empty() {
                    let revealed = app.switcher_reveal_keys.get(&ep.id).copied().unwrap_or(false);
                    let key_display = if revealed {
                        ep.api_key.clone()
                    } else {
                        mask_secret(&ep.api_key)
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
                        app.switcher_reveal_keys.insert(ep.id.clone(), !revealed);
                    }
                }
                if let Some(probe_res) = app.switcher_probe_results.get(&ep.id) {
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
                    &ep.base_url,
                    &ep.api_key,
                    false,
                    ep.balance_mode,
                    t,
                );
            });

            // 目标工具部署条：点击单个工具可单独下发该工具配置
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.label(
                    RichText::new(lang.tr("部署到:", "Deploy to:"))
                        .size(10.8)
                        .color(t.text_muted),
                );
                if ep.target_tools.is_empty() {
                    ui.label(
                        RichText::new(lang.tr(
                            "未勾选工具（点击「编辑」选择 Codex / OpenCode 等）",
                            "No tools selected (click Edit to choose Codex / OpenCode / etc.)",
                        ))
                        .size(10.5)
                        .color(t.text_dim),
                    );
                } else {
                    for &tool in &ep.target_tools {
                        let is_active = app.provider_store.is_endpoint_active_on(&ep.id, tool);
                        let is_installed = installed_tools.is_empty() || installed_tools.contains(&tool);
                        let has_ov = ep.override_for(tool).is_some_and(|o| !o.is_empty());
                        let eff_model = ep.resolved_model(tool);
                        let mut lbl = if is_active {
                            format!("✓ {}", tool.display_name())
                        } else {
                            format!("● {}", tool.display_name())
                        };
                        if has_ov {
                            lbl.push_str(" *");
                        }
                        if !is_installed {
                            lbl.push_str(" (!)");
                        }
                        let tip = if lang.is_en() {
                            format!(
                                "Model: {} · Click to deploy only to {}",
                                if eff_model.is_empty() { "(default)" } else { &eff_model },
                                tool.display_name()
                            )
                        } else {
                            format!(
                                "生效模型: {} · 点击单独部署到 {}",
                                if eff_model.is_empty() { "（默认）" } else { &eff_model },
                                tool.display_name()
                            )
                        };
                        if pill_tab(ui, is_active, &lbl, t)
                            .on_hover_text(tip)
                            .clicked()
                        {
                            *deploy_one_req = Some((ep.id.clone(), tool));
                        }
                    }
                }
            });

            if let Some(api_res) = app.switcher_api_test_results.get(&ep.id) {
                ui.add_space(4.0);
                crate::ui::switcher_page::render_api_test_result(ui, api_res, lang, t);
            }

            if !ep.notes.is_empty() {
                ui.add_space(3.0);
                ui.label(RichText::new(&ep.notes).size(10.5).color(t.text_dim));
            }
        });
    theme::paint_surface_accents(ui.painter(), card_resp.response.rect.shrink(0.5), t);
}

fn render_endpoint_editor(
    app: &mut TokenHudApp,
    ui: &mut egui::Ui,
    root_ctx: &egui::Context,
    installed_tools: &[SwitchTool],
    t: &ThemeTokens,
) {
    let lang = app.config.lang();
    let title = if app.endpoint_editor.editing_id.is_some() {
        lang.tr("编辑共享接口", "Edit Shared Endpoint")
    } else {
        lang.tr("新增共享接口 (一对多部署)", "New Shared Endpoint (Multi-Tool)")
    };

    let card = theme::card_with(t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(title)
                    .size(12.5)
                    .strong()
                    .color(t.accent),
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new(lang.tr("协议:", "Protocol:"))
                    .size(11.0)
                    .color(t.text_muted),
            );
            for proto in ApiProtocol::ALL {
                if pill_tab(
                    ui,
                    app.endpoint_editor.protocol == proto,
                    proto.label(lang.is_en()),
                    t,
                )
                .on_hover_text(proto.description(lang.is_en()))
                .clicked()
                {
                    app.endpoint_editor.protocol = proto;
                    if app.endpoint_editor.editing_id.is_none()
                        && app.endpoint_editor.target_tools.is_empty()
                    {
                        app.endpoint_editor.target_tools = proto
                            .recommended_tools()
                            .iter()
                            .copied()
                            .filter(|tool| installed_tools.is_empty() || installed_tools.contains(tool))
                            .collect();
                    }
                }
            }
        });

        if app.endpoint_editor.protocol == ApiProtocol::OpenAiResponses {
            ui.add_space(4.0);
            ui.label(
                RichText::new(lang.tr(
                    "将统一使用 /v1/responses 下发至 Codex、OpenCode (@ai-sdk/openai)、Qwen (wireApi: responses)、Kimi (openai_responses) 与 OpenClaw (openai-responses)",
                    "Deploys /v1/responses to Codex, OpenCode (@ai-sdk/openai), Qwen (wireApi: responses), Kimi (openai_responses), and OpenClaw (openai-responses)",
                ))
                .size(10.5)
                .color(t.text_muted),
            );
        }

        ui.add_space(6.0);
        let presets = crate::switcher::presets::presets_for_tool(
            app.endpoint_editor.protocol.preset_tool_hint(),
        );
        if !presets.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.label(
                    RichText::new(lang.tr("快捷模板:", "Quick Presets:"))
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
                        app.endpoint_editor.base_url.trim() == preset.base_url,
                        lbl,
                        t,
                    )
                    .clicked()
                    {
                        if app.endpoint_editor.name.trim().is_empty() {
                            app.endpoint_editor.name = lbl.to_string();
                        }
                        app.endpoint_editor.base_url = preset.base_url.to_string();
                        app.endpoint_editor.default_model = preset.default_model.to_string();
                    }
                }
            });
            ui.add_space(5.0);
        }

        let mut trigger_api_test = false;
        egui::Grid::new("switcher_endpoint_editor_grid")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label(
                    RichText::new(lang.tr("名称:", "Name:"))
                        .size(11.5)
                        .color(t.text_secondary),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut app.endpoint_editor.name)
                        .desired_width(320.0)
                        .hint_text(lang.tr("例如：云桥主 Key / DeepSeek", "e.g. Relay Key / DeepSeek")),
                );
                ui.end_row();

                ui.label(RichText::new("Base URL:").size(11.5).color(t.text_secondary));
                ui.add(
                    egui::TextEdit::singleline(&mut app.endpoint_editor.base_url)
                        .desired_width(380.0)
                        .hint_text("https://api.example.com/v1"),
                );
                ui.end_row();

                ui.label(RichText::new("API Key:").size(11.5).color(t.text_secondary));
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.endpoint_editor.api_key)
                            .password(!app.endpoint_editor.reveal_key)
                            .desired_width(320.0)
                            .hint_text("sk-..."),
                    );
                    let lbl = if app.endpoint_editor.reveal_key {
                        lang.tr("隐藏", "Hide")
                    } else {
                        lang.tr("显示", "Show")
                    };
                    if pill_tab(ui, app.endpoint_editor.reveal_key, lbl, t).clicked() {
                        app.endpoint_editor.reveal_key = !app.endpoint_editor.reveal_key;
                    }
                });
                ui.end_row();

                ui.label(
                    RichText::new(lang.tr("默认模型:", "Default Model:"))
                        .size(11.5)
                        .color(t.text_secondary),
                );
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.endpoint_editor.default_model)
                            .desired_width(290.0)
                            .hint_text(match app.endpoint_editor.protocol {
                                ApiProtocol::OpenAi | ApiProtocol::OpenAiResponses => {
                                    "gpt-5.4 / deepseek-chat"
                                }
                                ApiProtocol::Anthropic => "claude-sonnet-4-6",
                                ApiProtocol::Gemini => "gemini-2.5-pro",
                            }),
                    );
                    if app.endpoint_editor.is_fetching_models {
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
                        "自动请求当前接口的 /models 并同步到支持目录的工具（Codex / OpenCode 等）",
                        "Query /models and sync the list to supported tools (Codex / OpenCode / etc.)",
                    ))
                    .clicked()
                    {
                        app.trigger_fetch_endpoint_models(root_ctx);
                    }
                });
                ui.end_row();

                ui.label(
                    RichText::new(lang.tr("共享模型列表:", "Synced Models:"))
                        .size(11.0)
                        .color(t.text_muted),
                );
                ui.horizontal_wrapped(|ui| {
                    let count = ApiKeyEndpoint::normalize_models(&{
                        let mut list = Vec::new();
                        if !app.endpoint_editor.default_model.trim().is_empty() {
                            list.push(app.endpoint_editor.default_model.clone());
                        }
                        list.extend(app.endpoint_editor.models.iter().cloned());
                        list
                    })
                    .len();
                    pill_badge(
                        ui,
                        &if lang.is_en() {
                            format!("{} model(s)", count)
                        } else {
                            format!("{} 个模型", count)
                        },
                        if count > 1 { t.success } else { t.accent },
                        t,
                    );
                    if app.endpoint_editor.models.len() > 1
                        && icons::action_button(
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
                        app.endpoint_editor.models.clear();
                    }
                });
                ui.end_row();

                ui.label(
                    RichText::new(lang.tr("余额查询:", "Balance:"))
                        .size(11.0)
                        .color(t.text_muted),
                );
                crate::ui::balance_badge::render_balance_mode_selector(
                    ui,
                    &mut app.endpoint_editor.balance_mode,
                    &app.endpoint_editor.base_url,
                    lang,
                    t,
                );
                ui.end_row();

                ui.label(
                    RichText::new(lang.tr("备注:", "Notes:"))
                        .size(11.0)
                        .color(t.text_muted),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut app.endpoint_editor.notes).desired_width(380.0),
                );
                ui.end_row();

                ui.label(
                    RichText::new(lang.tr("接口测试:", "API Test:"))
                        .size(11.0)
                        .color(t.text_muted),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.endpoint_editor.test_prompt)
                            .desired_width(220.0)
                            .hint_text(crate::switcher::DEFAULT_API_TEST_PROMPT),
                    );
                    if app.endpoint_editor.is_testing_api {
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
                        "按当前选择的协议与默认模型发送测试消息（默认「你好」）",
                        "Send test prompt (default \"你好\") using selected protocol and default model",
                    ))
                    .clicked()
                    {
                        trigger_api_test = true;
                    }
                });
                ui.end_row();
            });

        if trigger_api_test {
            app.trigger_endpoint_editor_api_test(root_ctx);
        }

        if let Some(api_res) = &app.endpoint_editor.api_test_result {
            ui.add_space(5.0);
            crate::ui::switcher_page::render_api_test_result(ui, api_res, lang, t);
        }

        if let Some((ok, msg)) = &app.endpoint_editor.fetch_models_status {
            ui.add_space(5.0);
            let col = if *ok { t.success } else { t.danger };
            ui.label(RichText::new(msg).size(11.0).color(col));
        }

        if !app.endpoint_editor.fetched_models.is_empty() {
            ui.add_space(6.0);
            Frame::none()
                .fill(t.input_bg)
                .stroke(Stroke::new(1.0, t.border_subtle))
                .rounding(Rounding::same(t.control_rounding))
                .inner_margin(Margin::symmetric(10.0, 8.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let q = app.endpoint_editor.model_filter.trim().to_ascii_lowercase();
                    let filtered: Vec<String> = app
                        .endpoint_editor
                        .fetched_models
                        .iter()
                        .filter(|m| q.is_empty() || m.to_ascii_lowercase().contains(&q))
                        .cloned()
                        .collect();

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.add(
                            egui::TextEdit::singleline(&mut app.endpoint_editor.model_filter)
                                .desired_width(180.0)
                                .hint_text(lang.tr("筛选模型...", "Filter models...")),
                        );
                        pill_badge(
                            ui,
                            &format!("{}/{}", filtered.len(), app.endpoint_editor.fetched_models.len()),
                            t.accent,
                            t,
                        );
                        if icons::action_button(
                            ui,
                            Icon::Check,
                            lang.tr("同步全部模型", "Sync All Models"),
                            t.success,
                            t.card_bg,
                            t.row_hover,
                            t.border_subtle,
                            t.control_rounding,
                        )
                        .clicked()
                        {
                            app.endpoint_editor.models = app.endpoint_editor.fetched_models.clone();
                            if app.endpoint_editor.default_model.trim().is_empty()
                                && let Some(first) = app.endpoint_editor.models.first()
                            {
                                app.endpoint_editor.default_model = first.clone();
                            }
                        }
                        if !app.endpoint_editor.models.is_empty()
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
                            app.endpoint_editor.models.clear();
                        }
                    });

                    ui.add_space(6.0);
                    let current_default = app.endpoint_editor.default_model.trim().to_string();
                    let mut picked: Option<String> = None;
                    egui::ScrollArea::vertical()
                        .id_salt("switcher_endpoint_models_scroll")
                        .max_height(120.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                ui.spacing_mut().item_spacing.y = 4.0;
                                for m in &filtered {
                                    if pill_tab(ui, m == &current_default, m, t).clicked() {
                                        picked = Some(m.clone());
                                    }
                                }
                            });
                        });
                    if let Some(m) = picked {
                        app.endpoint_editor.default_model = m;
                    }
                });
        }

        // 部署目标工具多选区域
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(
                RichText::new(lang.tr("部署目标工具:", "Target Tools:"))
                    .size(11.5)
                    .strong()
                    .color(t.text_primary),
            );
            let proto = app.endpoint_editor.protocol;
            if pill_tab(
                ui,
                false,
                lang.tr("勾选兼容工具", "Recommended"),
                t,
            )
            .clicked()
            {
                app.endpoint_editor.target_tools = proto
                    .recommended_tools()
                    .iter()
                    .copied()
                    .filter(|tool| installed_tools.is_empty() || installed_tools.contains(tool))
                    .collect();
            }
            if pill_tab(ui, false, lang.tr("全选已安装", "All Installed"), t).clicked() {
                app.endpoint_editor.target_tools = if installed_tools.is_empty() {
                    SwitchTool::ALL.to_vec()
                } else {
                    installed_tools.to_vec()
                };
            }
            if pill_tab(ui, false, lang.tr("清空", "Clear"), t).clicked() {
                app.endpoint_editor.target_tools.clear();
            }
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.spacing_mut().item_spacing.y = 5.0;
            let mut candidate_tools: Vec<SwitchTool> = if installed_tools.is_empty() {
                SwitchTool::ALL.to_vec()
            } else {
                installed_tools.to_vec()
            };
            for &tool in &app.endpoint_editor.target_tools {
                if !candidate_tools.contains(&tool) {
                    candidate_tools.push(tool);
                }
            }
            let installed_set: HashSet<SwitchTool> = installed_tools.iter().copied().collect();
            for tool in candidate_tools {
                let selected = app.endpoint_editor.target_tools.contains(&tool);
                let rec = app.endpoint_editor.protocol.is_recommended(tool);
                let is_inst = installed_set.is_empty() || installed_set.contains(&tool);
                let mut lbl = if selected {
                    format!("✓ {}", tool.display_name())
                } else {
                    tool.display_name().to_string()
                };
                if !is_inst {
                    lbl.push_str(lang.tr(" (未检测)", " (Missing)"));
                }
                let tip = if rec {
                    lang.tr("兼容当前协议（推荐）", "Compatible with selected protocol")
                } else {
                    lang.tr(
                        "与当前主协议不同，建议展开下方单工具覆写微调参数",
                        "Differs from primary protocol; customize override below if needed",
                    )
                };
                if pill_tab(ui, selected, &lbl, t).on_hover_text(tip).clicked() {
                    if selected {
                        app.endpoint_editor.target_tools.retain(|x| *x != tool);
                    } else {
                        app.endpoint_editor.target_tools.push(tool);
                        app.endpoint_editor.target_tools =
                            ApiKeyEndpoint::normalize_target_tools(&app.endpoint_editor.target_tools);
                    }
                }
            }
        });

        // 可折叠的单工具差异化覆写区域
        if !app.endpoint_editor.target_tools.is_empty() {
            ui.add_space(8.0);
            render_override_section(app, ui, t);
        }

        if let Some(err) = &app.endpoint_editor.error {
            ui.add_space(5.0);
            ui.label(RichText::new(err).size(11.0).color(t.danger));
        }

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if icons::action_button(
                ui,
                Icon::Check,
                lang.tr("保存并部署", "Save & Deploy"),
                t.success,
                theme::with_alpha(t.success, 24),
                t.row_hover,
                t.success,
                t.control_rounding,
            )
            .clicked()
            {
                app.save_endpoint_editor(true);
            }
            if icons::action_button(
                ui,
                Icon::Edit,
                lang.tr("仅保存", "Save Only"),
                t.accent,
                t.accent_soft,
                t.row_hover,
                t.accent,
                t.control_rounding,
            )
            .clicked()
            {
                app.save_endpoint_editor(false);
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
                app.endpoint_editor.open = false;
                app.endpoint_editor.error = None;
            }
        });
    });
    theme::paint_surface_accents(ui.painter(), card.response.rect.shrink(0.5), t);
}

fn render_override_section(app: &mut TokenHudApp, ui: &mut egui::Ui, t: &ThemeTokens) {
    let lang = app.config.lang();
    let custom_count = app
        .endpoint_editor
        .target_tools
        .iter()
        .filter(|tool| {
            app.endpoint_editor
                .tool_overrides
                .get(tool.id())
                .is_some_and(|o| !o.is_empty())
        })
        .count();

    ui.horizontal_wrapped(|ui| {
        let toggle_lbl = if app.endpoint_editor.show_overrides {
            lang.tr("收起单工具覆写", "Hide Per-Tool Overrides")
        } else {
            lang.tr(
                "展开单工具覆写（模型 / 协议参数）",
                "Per-Tool Overrides (Model / Protocol Params)",
            )
        };
        if pill_tab(ui, app.endpoint_editor.show_overrides, toggle_lbl, t).clicked() {
            app.endpoint_editor.show_overrides = !app.endpoint_editor.show_overrides;
        }
        if custom_count > 0 {
            pill_badge(
                ui,
                &if lang.is_en() {
                    format!("{} customized", custom_count)
                } else {
                    format!("{} 项已自定义", custom_count)
                },
                t.purple,
                t,
            );
        }
    });

    if !app.endpoint_editor.show_overrides {
        return;
    }

    ui.add_space(5.0);
    let selected_tools = app.endpoint_editor.target_tools.clone();
    if app
        .endpoint_editor
        .expanded_override_tool
        .is_none_or(|cur| !selected_tools.contains(&cur))
    {
        app.endpoint_editor.expanded_override_tool = selected_tools.first().copied();
    }
    let Some(ov_tool) = app.endpoint_editor.expanded_override_tool else {
        return;
    };

    Frame::none()
        .fill(t.input_bg)
        .stroke(Stroke::new(1.0, t.border_subtle))
        .rounding(Rounding::same(t.control_rounding))
        .inner_margin(Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.spacing_mut().item_spacing.y = 4.0;
                for tool in &selected_tools {
                    let has_ov = app
                        .endpoint_editor
                        .tool_overrides
                        .get(tool.id())
                        .is_some_and(|o| !o.is_empty());
                    let lbl = if has_ov {
                        format!("● {} *", tool.display_name())
                    } else {
                        tool.display_name().to_string()
                    };
                    if pill_tab(ui, ov_tool == *tool, &lbl, t).clicked() {
                        app.endpoint_editor.expanded_override_tool = Some(*tool);
                    }
                }
            });

            ui.add_space(6.0);
            let mut ov = app
                .endpoint_editor
                .tool_overrides
                .get(ov_tool.id())
                .cloned()
                .unwrap_or_default();
            let proto = app.endpoint_editor.protocol;
            let tool_col = tool_accent_color(ov_tool);

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} · {}",
                        ov_tool.display_name(),
                        lang.tr("差异化参数覆写", "Custom Overrides")
                    ))
                    .size(11.5)
                    .strong()
                    .color(tool_col),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !ov.is_empty()
                        && icons::action_button(
                            ui,
                            Icon::Reset,
                            lang.tr("重置为共享默认", "Reset to Shared"),
                            t.text_secondary,
                            t.card_bg,
                            t.row_hover,
                            t.border_subtle,
                            t.control_rounding,
                        )
                        .clicked()
                    {
                        ov = ToolDeploymentOverride::default();
                    }
                });
            });

            ui.add_space(4.0);
            egui::Grid::new(format!("ep_override_grid_{}", ov_tool.id()))
                .num_columns(2)
                .spacing([10.0, 5.0])
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(lang.tr("专属默认模型:", "Tool Model:"))
                            .size(11.0)
                            .color(t.text_muted),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut ov.model)
                            .desired_width(280.0)
                            .hint_text(lang.tr("留空则共用上方默认模型", "Empty = use shared default model")),
                    );
                    ui.end_row();

                    match ov_tool {
                        SwitchTool::Claude => {
                            ui.label(
                                RichText::new("Opus / Sonnet / Haiku:")
                                    .size(11.0)
                                    .color(t.text_muted),
                            );
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut ov.claude_opus_model)
                                        .desired_width(110.0)
                                        .hint_text("Opus"),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut ov.claude_sonnet_model)
                                        .desired_width(110.0)
                                        .hint_text("Sonnet"),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut ov.claude_haiku_model)
                                        .desired_width(110.0)
                                        .hint_text("Haiku"),
                                );
                            });
                            ui.end_row();
                        }
                        SwitchTool::Codex => {
                            ui.label(
                                RichText::new(lang.tr("Provider / 接口类型:", "Provider / Wire API:"))
                                    .size(11.0)
                                    .color(t.text_muted),
                            );
                            ui.horizontal_wrapped(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut ov.codex_provider_key)
                                        .desired_width(120.0)
                                        .hint_text(lang.tr("默认按名称生成", "auto from name")),
                                );
                                let cur_wire = if ov.codex_wire_api.is_empty() {
                                    "responses".to_string()
                                } else {
                                    ov.codex_wire_api.clone()
                                };
                                for (w, tip) in [
                                    ("responses", lang.tr("Responses API (/v1/responses)", "Responses API (/v1/responses)")),
                                    ("chat", lang.tr("标准 Chat Completions (/v1/chat/completions)", "Standard Chat Completions (/v1/chat/completions)")),
                                ] {
                                    if pill_tab(ui, cur_wire == w, w, t)
                                        .on_hover_text(tip)
                                        .clicked()
                                    {
                                        ov.codex_wire_api = if w == "responses" {
                                            String::new()
                                        } else {
                                            w.to_string()
                                        };
                                    }
                                }
                                let mut use_bearer = ov.codex_use_bearer_token.unwrap_or(true);
                                if toggle_switch(ui, &mut use_bearer, t).changed() {
                                    ov.codex_use_bearer_token =
                                        if use_bearer { None } else { Some(false) };
                                }
                                ui.label(
                                    RichText::new(lang.tr("保留官方登录", "Keep Official Login"))
                                        .size(10.8)
                                        .color(t.text_muted),
                                )
                                .on_hover_text(lang.tr(
                                    "开启后将 Key 写入 config.toml 的 experimental_bearer_token，保留并恢复 auth.json 中的 ChatGPT OAuth；关闭则写入 auth.json 的 OPENAI_API_KEY",
                                    "Write key to experimental_bearer_token in config.toml and preserve/restore ChatGPT OAuth in auth.json; turn off to write OPENAI_API_KEY in auth.json",
                                ));
                            });
                            ui.end_row();
                        }
                        SwitchTool::OpenCode => {
                            ui.label(
                                RichText::new("Provider Key / NPM:")
                                    .size(11.0)
                                    .color(t.text_muted),
                            );
                            ui.vertical(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut ov.opencode_provider_key)
                                            .desired_width(120.0)
                                            .hint_text(lang.tr("默认按名称生成", "auto from name")),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut ov.opencode_npm)
                                            .desired_width(210.0)
                                            .hint_text(proto.default_opencode_npm()),
                                    );
                                });
                                ui.add_space(3.0);
                                let cur_npm = if ov.opencode_npm.is_empty() {
                                    proto.default_opencode_npm().to_string()
                                } else {
                                    ov.opencode_npm.clone()
                                };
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
                                        if pill_tab(ui, cur_npm == npm_pkg, lbl, t)
                                            .on_hover_text(tip)
                                            .clicked()
                                        {
                                            ov.opencode_npm =
                                                if npm_pkg == proto.default_opencode_npm() {
                                                    String::new()
                                                } else {
                                                    npm_pkg.to_string()
                                                };
                                        }
                                    }
                                });
                            });
                            ui.end_row();
                        }
                        SwitchTool::Qwen => {
                            ui.label(
                                RichText::new(lang.tr("接口类型:", "API Type:"))
                                    .size(11.0)
                                    .color(t.text_muted),
                            );
                            ui.horizontal_wrapped(|ui| {
                                let cur_qw = if ov.qwen_wire_api.is_empty() {
                                    proto.default_qwen_wire_api()
                                } else {
                                    crate::switcher::hub::normalize_qwen_wire_api(&ov.qwen_wire_api)
                                };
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
                                        ov.qwen_wire_api = if qw_val == proto.default_qwen_wire_api() {
                                            String::new()
                                        } else if qw_val == "responses" {
                                            "responses".to_string()
                                        } else {
                                            "chat".to_string()
                                        };
                                    }
                                }
                            });
                            ui.end_row();
                        }
                        SwitchTool::Kimi => {
                            ui.label(
                                RichText::new("Kimi Key / Type:")
                                    .size(11.0)
                                    .color(t.text_muted),
                            );
                            ui.horizontal_wrapped(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut ov.extra_provider_key)
                                        .desired_width(110.0)
                                        .hint_text(lang.tr("默认按名称生成", "auto from name")),
                                );
                                let cur_kt = if ov.kimi_provider_type.is_empty() {
                                    proto.default_kimi_type().to_string()
                                } else {
                                    ov.kimi_provider_type.clone()
                                };
                                for (kt, tip) in [
                                    ("openai_legacy", "/v1/chat/completions (openai_legacy)"),
                                    ("openai_responses", "/v1/responses (openai_responses)"),
                                    ("kimi", "Kimi Coding native"),
                                    ("openai", "OpenAI provider type"),
                                    ("anthropic", "/v1/messages (anthropic)"),
                                ] {
                                    if pill_tab(ui, cur_kt == kt, kt, t)
                                        .on_hover_text(tip)
                                        .clicked()
                                    {
                                        ov.kimi_provider_type = if kt == proto.default_kimi_type() {
                                            String::new()
                                        } else {
                                            kt.to_string()
                                        };
                                    }
                                }
                            });
                            ui.end_row();
                        }
                        SwitchTool::OpenClaw => {
                            ui.label(
                                RichText::new("OpenClaw Key / API:")
                                    .size(11.0)
                                    .color(t.text_muted),
                            );
                            ui.horizontal_wrapped(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut ov.extra_provider_key)
                                        .desired_width(105.0)
                                        .hint_text(lang.tr("默认按名称生成", "auto from name")),
                                );
                                let cur_api = if ov.openclaw_api_type.is_empty() {
                                    proto.default_openclaw_api().to_string()
                                } else {
                                    ov.openclaw_api_type.clone()
                                };
                                for (api_t, tip) in [
                                    ("openai-completions", "/v1/chat/completions"),
                                    ("openai-responses", "/v1/responses"),
                                    ("anthropic-messages", "/v1/messages"),
                                    ("google-generative-ai", "/v1beta"),
                                ] {
                                    if pill_tab(ui, cur_api == api_t, api_t, t)
                                        .on_hover_text(tip)
                                        .clicked()
                                    {
                                        ov.openclaw_api_type =
                                            if api_t == proto.default_openclaw_api() {
                                                String::new()
                                            } else {
                                                api_t.to_string()
                                            };
                                    }
                                }
                            });
                            ui.end_row();
                        }
                        SwitchTool::CodeBuddy => {
                            ui.label(RichText::new("Vendor Key:").size(11.0).color(t.text_muted));
                            ui.add(
                                egui::TextEdit::singleline(&mut ov.extra_provider_key)
                                    .desired_width(180.0)
                                    .hint_text(lang.tr("默认使用接口名称", "default: endpoint name")),
                            );
                            ui.end_row();
                        }
                        SwitchTool::Gemini | SwitchTool::IFlow => {}
                    }
                });

            if ov.is_empty() {
                app.endpoint_editor.tool_overrides.remove(ov_tool.id());
            } else {
                app.endpoint_editor
                    .tool_overrides
                    .insert(ov_tool.id().to_string(), ov);
            }
        });
}
