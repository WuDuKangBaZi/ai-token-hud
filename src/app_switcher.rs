use std::collections::HashMap;
use std::path::Path;
use eframe::egui;

use crate::app::TokenHudApp;
use crate::switcher::{
    ApiKeyEndpoint, ApiProtocol, ProviderProfile, SwitchTool, ToolDeploymentOverride,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelsFetchTarget {
    Profile,
    Endpoint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiTestTarget {
    Card(String),
    EndpointEditor,
    ProfileEditor,
}

#[derive(Debug, Clone)]
pub struct EndpointEditorState {
    pub open: bool,
    pub editing_id: Option<String>,
    pub name: String,
    pub protocol: ApiProtocol,
    pub base_url: String,
    pub api_key: String,
    pub reveal_key: bool,
    pub default_model: String,
    pub models: Vec<String>,
    pub notes: String,
    pub balance_mode: crate::switcher::BalanceQueryMode,
    pub target_tools: Vec<SwitchTool>,
    pub tool_overrides: HashMap<String, ToolDeploymentOverride>,
    pub show_overrides: bool,
    pub expanded_override_tool: Option<SwitchTool>,
    pub fetched_models: Vec<String>,
    pub model_filter: String,
    pub is_fetching_models: bool,
    pub fetch_models_status: Option<(bool, String)>,
    pub test_prompt: String,
    pub is_testing_api: bool,
    pub api_test_result: Option<crate::switcher::ApiTestOutcome>,
    pub error: Option<String>,
}

impl Default for EndpointEditorState {
    fn default() -> Self {
        Self {
            open: false,
            editing_id: None,
            name: String::new(),
            protocol: ApiProtocol::OpenAi,
            base_url: String::new(),
            api_key: String::new(),
            reveal_key: false,
            default_model: String::new(),
            models: Vec::new(),
            notes: String::new(),
            balance_mode: crate::switcher::BalanceQueryMode::Auto,
            target_tools: Vec::new(),
            tool_overrides: HashMap::new(),
            show_overrides: false,
            expanded_override_tool: None,
            fetched_models: Vec::new(),
            model_filter: String::new(),
            is_fetching_models: false,
            fetch_models_status: None,
            test_prompt: crate::switcher::DEFAULT_API_TEST_PROMPT.to_string(),
            is_testing_api: false,
            api_test_result: None,
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SwitcherEditorState {
    pub open: bool,
    pub editing_id: Option<String>,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub reveal_key: bool,
    pub model: String,
    pub is_official: bool,
    pub balance_mode: crate::switcher::BalanceQueryMode,
    pub notes: String,
    pub claude_opus: String,
    pub claude_sonnet: String,
    pub claude_haiku: String,
    pub codex_provider_key: String,
    pub codex_wire_api: String,
    pub codex_use_bearer_token: bool,
    pub opencode_provider_key: String,
    pub opencode_npm: String,
    pub extra_models: Vec<String>,
    pub extra_provider_key: String,
    pub kimi_provider_type: String,
    pub openclaw_api_type: String,
    pub qwen_wire_api: String,
    pub fetched_models: Vec<String>,
    pub model_filter: String,
    pub is_fetching_models: bool,
    pub fetch_models_status: Option<(bool, String)>,
    pub claude_pick_slot: usize,
    pub test_prompt: String,
    pub is_testing_api: bool,
    pub api_test_result: Option<crate::switcher::ApiTestOutcome>,
    pub error: Option<String>,
}

impl Default for SwitcherEditorState {
    fn default() -> Self {
        Self {
            open: false,
            editing_id: None,
            name: String::new(),
            base_url: String::new(),
            api_key: String::new(),
            reveal_key: false,
            model: String::new(),
            is_official: false,
            balance_mode: crate::switcher::BalanceQueryMode::Auto,
            notes: String::new(),
            claude_opus: String::new(),
            claude_sonnet: String::new(),
            claude_haiku: String::new(),
            codex_provider_key: "custom".to_string(),
            codex_wire_api: "responses".to_string(),
            codex_use_bearer_token: true,
            opencode_provider_key: String::new(),
            opencode_npm: "@ai-sdk/openai-compatible".to_string(),
            extra_models: Vec::new(),
            extra_provider_key: String::new(),
            kimi_provider_type: "openai_legacy".to_string(),
            openclaw_api_type: "openai-completions".to_string(),
            qwen_wire_api: String::new(),
            fetched_models: Vec::new(),
            model_filter: String::new(),
            is_fetching_models: false,
            fetch_models_status: None,
            claude_pick_slot: 0,
            test_prompt: crate::switcher::DEFAULT_API_TEST_PROMPT.to_string(),
            is_testing_api: false,
            api_test_result: None,
            error: None,
        }
    }
}

impl TokenHudApp {
    pub fn installed_switch_tools(&self) -> Vec<SwitchTool> {
        SwitchTool::ALL
            .iter()
            .copied()
            .filter(|tool| {
                self.switcher_live_cache
                    .get(tool.id())
                    .is_some_and(|s| s.installed)
            })
            .collect()
    }

    pub fn build_tray_switch_menus(&self) -> Vec<crate::tray::TrayToolMenu> {
        self.installed_switch_tools()
            .into_iter()
            .map(|tool| {
                let active = self.provider_store.active_id(tool);
                let profiles = self
                    .provider_store
                    .profiles_for(tool)
                    .into_iter()
                    .map(|p| (p.id.clone(), p.name.clone(), active == Some(p.id.as_str())))
                    .collect();
                crate::tray::TrayToolMenu {
                    tool_id: tool.id().to_string(),
                    tool_name: tool.display_name().to_string(),
                    profiles,
                }
            })
            .collect()
    }

    pub fn refresh_switcher_live(&mut self) {
        if cfg!(test) {
            return;
        }
        let home = crate::switcher::default_home_dir();
        self.switcher_live_cache.clear();
        for tool in SwitchTool::ALL {
            let snap = crate::switcher::adapter(tool).read_live(&home);
            self.switcher_live_cache.insert(tool.id().to_string(), snap);
        }
        let installed = self.installed_switch_tools();
        if !installed.is_empty() && !installed.contains(&self.switcher_selected_tool) {
            self.switcher_selected_tool = installed[0];
        }
    }

    pub fn switch_provider(&mut self, tool: SwitchTool, profile_id: &str) {
        let lang = self.config.lang();
        let Some(profile) = self
            .provider_store
            .profiles
            .iter()
            .find(|p| p.tool == tool && p.id == profile_id)
            .cloned()
        else {
            self.switcher_status = Some((
                false,
                lang.tr("未找到目标渠道配置", "Target provider profile not found")
                    .to_string(),
            ));
            return;
        };

        let home = crate::switcher::default_home_dir();
        let backup = crate::switcher::default_backup_root();
        let sw = crate::switcher::adapter(tool);
        match sw.apply_profile(&home, &backup, &profile) {
            Ok(written) => {
                self.provider_store.set_active(tool, &profile.id);
                let save_warn = self.provider_store.save().err();
                self.refresh_switcher_live();
                self.sync_tray_menu();
                let msg = if lang.is_en() {
                    format!(
                        "Switched {} to \"{}\" ({} file(s) updated). Restart CLI session to take effect.{}",
                        tool.display_name(),
                        profile.name,
                        written.len(),
                        save_warn
                            .map(|e| format!(" [warn: {}]", e))
                            .unwrap_or_default()
                    )
                } else {
                    format!(
                        "已将 {} 切换为「{}」（更新 {} 个配置文件），新开或重启终端会话生效。{}",
                        tool.display_name(),
                        profile.name,
                        written.len(),
                        save_warn
                            .map(|e| format!("（保存警告: {}）", e))
                            .unwrap_or_default()
                    )
                };
                self.switcher_status = Some((true, msg));
            }
            Err(e) => {
                self.switcher_status = Some((
                    false,
                    if lang.is_en() {
                        format!("Switch failed for {}: {}", tool.display_name(), e)
                    } else {
                        format!("{} 切换失败: {}", tool.display_name(), e)
                    },
                ));
            }
        }
    }

    pub fn import_from_cc_switch(&mut self) {
        let lang = self.config.lang();
        let home = crate::switcher::default_home_dir();
        let db_path = crate::switcher::importers::cc_switch_db_path(&home);
        match crate::switcher::importers::import_from_cc_switch(&db_path) {
            Ok(imported) => {
                let total = imported.len();
                let report = crate::switcher::importers::merge_imported_profiles(
                    &mut self.provider_store,
                    imported,
                );
                let sync_rep = if self.switcher_hub_mode {
                    self.provider_store.sync_all_standalone_to_endpoints()
                } else {
                    Default::default()
                };
                if !cfg!(test) {
                    let _ = self.provider_store.save();
                }
                self.sync_tray_menu();
                self.switcher_status = Some((
                    true,
                    if lang.is_en() {
                        if sync_rep.endpoints_created > 0 || sync_rep.profiles_linked > 0 {
                            format!(
                                "CC Switch import complete: {} scanned ({} added, {} updated), synced to {} shared endpoint(s).",
                                total, report.added, report.updated, sync_rep.endpoints_created
                            )
                        } else {
                            format!(
                                "CC Switch import complete: {} scanned ({} added, {} updated).",
                                total, report.added, report.updated
                            )
                        }
                    } else if sync_rep.endpoints_created > 0 || sync_rep.profiles_linked > 0 {
                        format!(
                            "已从 CC Switch 导入 {} 条渠道（新增 {}，更新 {}），并同步生成 {} 个共享接口。",
                            total, report.added, report.updated, sync_rep.endpoints_created
                        )
                    } else {
                        format!(
                            "已从 CC Switch 导入 {} 条渠道（新增 {}，更新 {}）。",
                            total, report.added, report.updated
                        )
                    },
                ));
            }
            Err(e) => {
                self.switcher_status = Some((false, e));
            }
        }
    }

    pub fn import_from_codex_plus_plus(&mut self) {
        let lang = self.config.lang();
        let home = crate::switcher::default_home_dir();
        let settings_path = crate::switcher::importers::codex_plus_plus_settings_path(&home);
        match crate::switcher::importers::import_from_codex_plus_plus(&settings_path) {
            Ok(imported) => {
                let total = imported.len();
                let report = crate::switcher::importers::merge_imported_profiles(
                    &mut self.provider_store,
                    imported,
                );
                let sync_rep = if self.switcher_hub_mode {
                    self.provider_store.sync_all_standalone_to_endpoints()
                } else {
                    Default::default()
                };
                if !cfg!(test) {
                    let _ = self.provider_store.save();
                }
                self.sync_tray_menu();
                self.switcher_status = Some((
                    true,
                    if lang.is_en() {
                        if sync_rep.endpoints_created > 0 || sync_rep.profiles_linked > 0 {
                            format!(
                                "Codex Plus Plus import complete: {} scanned ({} added, {} updated), synced to {} shared endpoint(s).",
                                total, report.added, report.updated, sync_rep.endpoints_created
                            )
                        } else {
                            format!(
                                "Codex Plus Plus import complete: {} scanned ({} added, {} updated).",
                                total, report.added, report.updated
                            )
                        }
                    } else if sync_rep.endpoints_created > 0 || sync_rep.profiles_linked > 0 {
                        format!(
                            "已从 Codex Plus Plus 导入 {} 条渠道（新增 {}，更新 {}），并同步生成 {} 个共享接口。",
                            total, report.added, report.updated, sync_rep.endpoints_created
                        )
                    } else {
                        format!(
                            "已从 Codex Plus Plus 导入 {} 条渠道（新增 {}，更新 {}）。",
                            total, report.added, report.updated
                        )
                    },
                ));
            }
            Err(e) => {
                self.switcher_status = Some((false, e));
            }
        }
    }

    pub fn capture_live_provider(&mut self, tool: SwitchTool) {
        let lang = self.config.lang();
        let home = crate::switcher::default_home_dir();
        let sw = crate::switcher::adapter(tool);
        match sw.capture_live_profile(&home) {
            Some(profile) => {
                let pid = profile.id.clone();
                let pname = profile.name.clone();
                self.provider_store.upsert(profile);
                if self.provider_store.active_id(tool).is_none() {
                    self.provider_store.set_active(tool, &pid);
                }
                let _ = self.provider_store.save();
                self.refresh_switcher_live();
                self.sync_tray_menu();
                self.switcher_status = Some((
                    true,
                    if lang.is_en() {
                        format!("Captured current {} config as \"{}\".", tool.display_name(), pname)
                    } else {
                        format!("已捕获 {} 当前本地配置为「{}」。", tool.display_name(), pname)
                    },
                ));
            }
            None => {
                self.switcher_status = Some((
                    false,
                    if lang.is_en() {
                        format!("No existing local config file found for {}.", tool.display_name())
                    } else {
                        format!("未检测到 {} 的本地配置文件。", tool.display_name())
                    },
                ));
            }
        }
    }

    pub fn trigger_provider_probe(&mut self, profile_id: String, base_url: String, ctx: &egui::Context) {
        if base_url.trim().is_empty() || self.switcher_probing_ids.contains(&profile_id) {
            return;
        }
        self.switcher_probing_ids.insert(profile_id.clone());
        let tx = self.probe_tx.clone();
        let ctx_rep = ctx.clone();
        std::thread::spawn(move || {
            let res = crate::http_client::probe_endpoint(&base_url, 6);
            let _ = tx.send((profile_id, res));
            ctx_rep.request_repaint();
        });
    }

    fn spawn_api_test(
        &self,
        target: ApiTestTarget,
        req: crate::switcher::ApiTestRequest,
        ctx: &egui::Context,
    ) {
        let tx = self.api_test_tx.clone();
        let ctx_rep = ctx.clone();
        std::thread::spawn(move || {
            let outcome = crate::switcher::api_test::run_api_test(&req);
            let _ = tx.send((target, outcome));
            ctx_rep.request_repaint();
        });
    }

    pub fn trigger_endpoint_card_api_test(&mut self, ep: &ApiKeyEndpoint, ctx: &egui::Context) {
        if self.switcher_api_testing_ids.contains(&ep.id) {
            return;
        }
        let model = if !ep.default_model.trim().is_empty() {
            ep.default_model.trim().to_string()
        } else {
            ep.models
                .first()
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let req = crate::switcher::ApiTestRequest {
            protocol: crate::switcher::ApiTestProtocol::from_api_protocol(ep.protocol),
            base_url: ep.base_url.trim().to_string(),
            api_key: ep.api_key.trim().to_string(),
            model,
            prompt: crate::switcher::DEFAULT_API_TEST_PROMPT.to_string(),
        };
        if req.base_url.is_empty() || req.model.is_empty() {
            let outcome = crate::switcher::api_test::run_api_test(&req);
            self.switcher_api_test_results.insert(ep.id.clone(), outcome);
            return;
        }
        self.switcher_api_testing_ids.insert(ep.id.clone());
        self.spawn_api_test(ApiTestTarget::Card(ep.id.clone()), req, ctx);
    }

    pub fn trigger_profile_card_api_test(&mut self, profile: &ProviderProfile, ctx: &egui::Context) {
        if self.switcher_api_testing_ids.contains(&profile.id) {
            return;
        }
        let base_url = if profile.is_official && profile.base_url.trim().is_empty() {
            crate::switcher::models::default_official_base_url(profile.tool)
                .unwrap_or("")
                .to_string()
        } else {
            profile.base_url.trim().to_string()
        };
        let model = if !profile.model.trim().is_empty() {
            profile.model.trim().to_string()
        } else {
            profile
                .extra_models
                .first()
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let req = crate::switcher::ApiTestRequest {
            protocol: crate::switcher::ApiTestProtocol::from_profile(profile),
            base_url,
            api_key: profile.api_key.trim().to_string(),
            model,
            prompt: crate::switcher::DEFAULT_API_TEST_PROMPT.to_string(),
        };
        if req.base_url.is_empty() || req.model.is_empty() {
            let outcome = crate::switcher::api_test::run_api_test(&req);
            self.switcher_api_test_results
                .insert(profile.id.clone(), outcome);
            return;
        }
        self.switcher_api_testing_ids.insert(profile.id.clone());
        self.spawn_api_test(ApiTestTarget::Card(profile.id.clone()), req, ctx);
    }

    pub fn trigger_endpoint_editor_api_test(&mut self, ctx: &egui::Context) {
        if self.endpoint_editor.is_testing_api {
            return;
        }
        let model = if !self.endpoint_editor.default_model.trim().is_empty() {
            self.endpoint_editor.default_model.trim().to_string()
        } else {
            self.endpoint_editor
                .models
                .first()
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let req = crate::switcher::ApiTestRequest {
            protocol: crate::switcher::ApiTestProtocol::from_api_protocol(
                self.endpoint_editor.protocol,
            ),
            base_url: self.endpoint_editor.base_url.trim().to_string(),
            api_key: self.endpoint_editor.api_key.trim().to_string(),
            model,
            prompt: self.endpoint_editor.test_prompt.clone(),
        };
        if req.base_url.is_empty() || req.model.is_empty() {
            self.endpoint_editor.api_test_result =
                Some(crate::switcher::api_test::run_api_test(&req));
            return;
        }
        self.endpoint_editor.is_testing_api = true;
        self.endpoint_editor.api_test_result = None;
        self.spawn_api_test(ApiTestTarget::EndpointEditor, req, ctx);
    }

    pub fn trigger_profile_editor_api_test(&mut self, ctx: &egui::Context) {
        if self.switcher_editor.is_testing_api {
            return;
        }
        let tool = self.switcher_selected_tool;
        let base_url = if self.switcher_editor.is_official && self.switcher_editor.base_url.trim().is_empty() {
            crate::switcher::models::default_official_base_url(tool)
                .unwrap_or("")
                .to_string()
        } else {
            self.switcher_editor.base_url.trim().to_string()
        };
        let model = if !self.switcher_editor.model.trim().is_empty() {
            self.switcher_editor.model.trim().to_string()
        } else {
            self.switcher_editor
                .extra_models
                .first()
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let mut temp_profile = ProviderProfile::new(tool, &self.switcher_editor.name);
        temp_profile.base_url = base_url.clone();
        temp_profile.is_official = self.switcher_editor.is_official;
        temp_profile.codex_wire_api = self.switcher_editor.codex_wire_api.clone();
        temp_profile.opencode_npm = self.switcher_editor.opencode_npm.clone();
        temp_profile.qwen_wire_api = self.switcher_editor.qwen_wire_api.clone();
        temp_profile.kimi_provider_type = self.switcher_editor.kimi_provider_type.clone();
        temp_profile.openclaw_api_type = self.switcher_editor.openclaw_api_type.clone();

        let req = crate::switcher::ApiTestRequest {
            protocol: crate::switcher::ApiTestProtocol::from_profile(&temp_profile),
            base_url,
            api_key: self.switcher_editor.api_key.trim().to_string(),
            model,
            prompt: self.switcher_editor.test_prompt.clone(),
        };
        if req.base_url.is_empty() || req.model.is_empty() {
            self.switcher_editor.api_test_result =
                Some(crate::switcher::api_test::run_api_test(&req));
            return;
        }
        self.switcher_editor.is_testing_api = true;
        self.switcher_editor.api_test_result = None;
        self.spawn_api_test(ApiTestTarget::ProfileEditor, req, ctx);
    }

    pub fn trigger_balance_query(
        &mut self,
        base_url: String,
        api_key: String,
        is_official: bool,
        mode: crate::switcher::BalanceQueryMode,
        ctx: &egui::Context,
    ) {
        if !crate::switcher::balance::can_query_balance(&base_url, &api_key, is_official, mode) {
            return;
        }
        let cache_key = crate::switcher::balance::balance_cache_key(&base_url, &api_key, mode);
        if self.switcher_balance_loading.contains(&cache_key) {
            return;
        }
        let host = crate::switcher::balance::extract_host_key(&base_url);
        let known_relay = self.provider_store.relay_hosts.get(&host).copied();
        self.switcher_balance_loading.insert(cache_key.clone());
        let tx = self.balance_tx.clone();
        let ctx_rep = ctx.clone();
        std::thread::spawn(move || {
            let res = crate::switcher::balance::fetch_balance(
                &base_url,
                &api_key,
                is_official,
                mode,
                known_relay,
            );
            let _ = tx.send((cache_key, res));
            ctx_rep.request_repaint();
        });
    }

    pub fn trigger_batch_balance_refresh(
        &mut self,
        targets: Vec<(String, String, bool, crate::switcher::BalanceQueryMode)>,
        ctx: &egui::Context,
    ) {
        use std::collections::HashMap;
        let mut by_host: HashMap<
            String,
            Vec<(String, String, String, bool, crate::switcher::BalanceQueryMode, Option<crate::switcher::RelaySiteKind>)>,
        > = HashMap::new();
        let mut seen_keys = std::collections::HashSet::new();

        for (base_url, api_key, is_official, mode) in targets {
            if !crate::switcher::balance::can_query_balance(&base_url, &api_key, is_official, mode) {
                continue;
            }
            let cache_key = crate::switcher::balance::balance_cache_key(&base_url, &api_key, mode);
            if !seen_keys.insert(cache_key.clone()) || self.switcher_balance_loading.contains(&cache_key) {
                continue;
            }
            let host = crate::switcher::balance::extract_host_key(&base_url);
            let known_relay = self.provider_store.relay_hosts.get(&host).copied();
            self.switcher_balance_loading.insert(cache_key.clone());
            by_host
                .entry(host)
                .or_default()
                .push((cache_key, base_url, api_key, is_official, mode, known_relay));
        }

        for (_, jobs) in by_host {
            let tx = self.balance_tx.clone();
            let ctx_rep = ctx.clone();
            std::thread::spawn(move || {
                for (cache_key, base_url, api_key, is_official, mode, known_relay) in jobs {
                    let res = crate::switcher::balance::fetch_balance(
                        &base_url,
                        &api_key,
                        is_official,
                        mode,
                        known_relay,
                    );
                    let _ = tx.send((cache_key, res));
                }
                ctx_rep.request_repaint();
            });
        }
    }

    pub fn open_switcher_editor_new(&mut self, tool: SwitchTool) {
        self.switcher_selected_tool = tool;
        self.switcher_editor = SwitcherEditorState {
            open: true,
            ..Default::default()
        };
    }

    pub fn open_switcher_editor_edit(&mut self, profile: &ProviderProfile) {
        self.switcher_selected_tool = profile.tool;
        self.switcher_editor = SwitcherEditorState {
            open: true,
            editing_id: Some(profile.id.clone()),
            name: profile.name.clone(),
            base_url: profile.base_url.clone(),
            api_key: profile.api_key.clone(),
            reveal_key: false,
            model: profile.model.clone(),
            is_official: profile.is_official,
            balance_mode: profile.balance_mode,
            notes: profile.notes.clone(),
            claude_opus: profile.claude_opus_model.clone(),
            claude_sonnet: profile.claude_sonnet_model.clone(),
            claude_haiku: profile.claude_haiku_model.clone(),
            codex_provider_key: profile.codex_provider_key.clone(),
            codex_wire_api: profile.codex_wire_api.clone(),
            codex_use_bearer_token: profile.codex_use_bearer_token,
            opencode_provider_key: profile.opencode_provider_key.clone(),
            opencode_npm: profile.opencode_npm.clone(),
            extra_models: profile.extra_models.clone(),
            extra_provider_key: profile.extra_provider_key.clone(),
            kimi_provider_type: profile.kimi_provider_type.clone(),
            openclaw_api_type: profile.openclaw_api_type.clone(),
            qwen_wire_api: profile.qwen_wire_api.clone(),
            fetched_models: Vec::new(),
            model_filter: String::new(),
            is_fetching_models: false,
            fetch_models_status: None,
            claude_pick_slot: 0,
            test_prompt: crate::switcher::DEFAULT_API_TEST_PROMPT.to_string(),
            is_testing_api: false,
            api_test_result: None,
            error: None,
        };
    }

    pub fn trigger_fetch_provider_models(&mut self, ctx: &egui::Context) {
        if self.switcher_editor.is_fetching_models {
            return;
        }
        let lang = self.config.lang();
        let tool = self.switcher_selected_tool;
        let effective_url = if self.switcher_editor.is_official && self.switcher_editor.base_url.trim().is_empty() {
            crate::switcher::models::default_official_base_url(tool)
                .unwrap_or("")
                .to_string()
        } else {
            self.switcher_editor.base_url.trim().to_string()
        };

        if effective_url.is_empty() {
            self.switcher_editor.fetch_models_status = Some((
                false,
                lang.tr("请先填写 Base URL 再获取模型列表", "Please enter Base URL first")
                    .to_string(),
            ));
            return;
        }

        if let Err(e) = crate::http_client::parse_http_url(&effective_url) {
            self.switcher_editor.fetch_models_status = Some((false, e));
            return;
        }

        self.switcher_editor.is_fetching_models = true;
        self.switcher_editor.fetch_models_status = None;
        let api_key = self.switcher_editor.api_key.clone();
        let tx = self.models_fetch_tx.clone();
        let ctx_rep = ctx.clone();
        std::thread::spawn(move || {
            let res = crate::switcher::models::fetch_provider_models(tool, &effective_url, &api_key);
            let _ = tx.send((ModelsFetchTarget::Profile, res));
            ctx_rep.request_repaint();
        });
    }

    pub fn save_switcher_editor(&mut self) {
        let lang = self.config.lang();
        let name = self.switcher_editor.name.trim().to_string();
        if name.is_empty() {
            self.switcher_editor.error = Some(
                lang.tr("请填写渠道名称", "Provider name is required")
                    .to_string(),
            );
            return;
        }
        if (!self.switcher_editor.is_official || self.switcher_selected_tool == SwitchTool::Codex)
            && !self.switcher_editor.base_url.trim().is_empty()
            && let Err(e) = crate::http_client::parse_http_url(&self.switcher_editor.base_url)
        {
            self.switcher_editor.error = Some(e);
            return;
        }

        let tool = self.switcher_selected_tool;
        let mut profile = self
            .switcher_editor
            .editing_id
            .as_deref()
            .and_then(|id| self.provider_store.find_by_id(id).cloned())
            .unwrap_or_else(|| ProviderProfile::new(tool, &name));

        profile.tool = tool;
        profile.name = name;
        profile.base_url = self.switcher_editor.base_url.trim().to_string();
        profile.api_key = self.switcher_editor.api_key.trim().to_string();
        profile.model = self.switcher_editor.model.trim().to_string();
        profile.is_official = self.switcher_editor.is_official;
        profile.balance_mode = self.switcher_editor.balance_mode;
        profile.notes = self.switcher_editor.notes.trim().to_string();
        profile.claude_opus_model = self.switcher_editor.claude_opus.trim().to_string();
        profile.claude_sonnet_model = self.switcher_editor.claude_sonnet.trim().to_string();
        profile.claude_haiku_model = self.switcher_editor.claude_haiku.trim().to_string();
        profile.codex_provider_key = if self.switcher_editor.codex_provider_key.trim().is_empty() {
            "custom".to_string()
        } else {
            self.switcher_editor.codex_provider_key.trim().to_string()
        };
        profile.codex_wire_api = if self.switcher_editor.codex_wire_api.trim().is_empty() {
            "responses".to_string()
        } else {
            self.switcher_editor.codex_wire_api.trim().to_string()
        };
        profile.codex_use_bearer_token = self.switcher_editor.codex_use_bearer_token;
        profile.opencode_provider_key = self.switcher_editor.opencode_provider_key.trim().to_string();
        profile.opencode_npm = if self.switcher_editor.opencode_npm.trim().is_empty() {
            "@ai-sdk/openai-compatible".to_string()
        } else {
            self.switcher_editor.opencode_npm.trim().to_string()
        };
        let mut deduped_extra = Vec::new();
        let mut seen_extra = std::collections::HashSet::new();
        if !profile.model.is_empty() {
            seen_extra.insert(profile.model.to_ascii_lowercase());
        }
        for raw in &self.switcher_editor.extra_models {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if seen_extra.insert(trimmed.to_ascii_lowercase()) {
                deduped_extra.push(trimmed.to_string());
            }
        }
        self.switcher_editor.extra_models = deduped_extra.clone();
        profile.extra_models = deduped_extra;
        profile.extra_provider_key = self.switcher_editor.extra_provider_key.trim().to_string();
        profile.kimi_provider_type = if self.switcher_editor.kimi_provider_type.trim().is_empty() {
            "openai_legacy".to_string()
        } else {
            self.switcher_editor.kimi_provider_type.trim().to_string()
        };
        profile.openclaw_api_type = if self.switcher_editor.openclaw_api_type.trim().is_empty() {
            "openai-completions".to_string()
        } else {
            self.switcher_editor.openclaw_api_type.trim().to_string()
        };
        profile.qwen_wire_api =
            crate::switcher::hub::normalize_qwen_wire_api(&self.switcher_editor.qwen_wire_api)
                .to_string();

        let saved_id = profile.id.clone();
        let was_active = self.provider_store.active_id(tool) == Some(saved_id.as_str());
        self.provider_store.upsert(profile);
        let _ = self.provider_store.save();
        self.sync_tray_menu();
        self.switcher_editor.open = false;
        self.switcher_editor.error = None;
        if !cfg!(test) && was_active {
            self.switch_provider(tool, &saved_id);
        } else {
            self.switcher_status = Some((
                true,
                lang.tr("渠道预设已保存", "Provider profile saved")
                    .to_string(),
            ));
        }
    }

    pub fn open_endpoint_editor_new(&mut self) {
        self.switcher_hub_mode = true;
        self.switcher_editor.open = false;
        self.switcher_editor.error = None;
        let installed = self.installed_switch_tools();
        let default_targets: Vec<SwitchTool> = ApiProtocol::OpenAi
            .recommended_tools()
            .iter()
            .copied()
            .filter(|t| installed.is_empty() || installed.contains(t))
            .collect();
        self.endpoint_editor = EndpointEditorState {
            open: true,
            protocol: ApiProtocol::OpenAi,
            target_tools: default_targets,
            ..Default::default()
        };
    }

    pub fn open_endpoint_editor_edit(
        &mut self,
        endpoint: &ApiKeyEndpoint,
        focus_tool: Option<SwitchTool>,
    ) {
        self.switcher_hub_mode = true;
        self.switcher_editor.open = false;
        self.switcher_editor.error = None;
        let has_overrides = endpoint.tool_overrides.values().any(|o| !o.is_empty());
        let expanded = focus_tool.or_else(|| {
            endpoint
                .target_tools
                .iter()
                .copied()
                .find(|t| endpoint.override_for(*t).is_some_and(|o| !o.is_empty()))
        });
        self.endpoint_editor = EndpointEditorState {
            open: true,
            editing_id: Some(endpoint.id.clone()),
            name: endpoint.name.clone(),
            protocol: endpoint.protocol,
            base_url: endpoint.base_url.clone(),
            api_key: endpoint.api_key.clone(),
            reveal_key: false,
            default_model: endpoint.default_model.clone(),
            models: endpoint.models.clone(),
            notes: endpoint.notes.clone(),
            balance_mode: endpoint.balance_mode,
            target_tools: endpoint.target_tools.clone(),
            tool_overrides: endpoint.tool_overrides.clone(),
            show_overrides: focus_tool.is_some() || has_overrides,
            expanded_override_tool: expanded,
            fetched_models: Vec::new(),
            model_filter: String::new(),
            is_fetching_models: false,
            fetch_models_status: None,
            test_prompt: crate::switcher::DEFAULT_API_TEST_PROMPT.to_string(),
            is_testing_api: false,
            api_test_result: None,
            error: None,
        };
    }

    pub fn trigger_fetch_endpoint_models(&mut self, ctx: &egui::Context) {
        if self.endpoint_editor.is_fetching_models {
            return;
        }
        let lang = self.config.lang();
        let url = self.endpoint_editor.base_url.trim().to_string();
        if url.is_empty() {
            self.endpoint_editor.fetch_models_status = Some((
                false,
                lang.tr("请先填写 Base URL 再获取模型列表", "Please enter Base URL first")
                    .to_string(),
            ));
            return;
        }
        if let Err(e) = crate::http_client::parse_http_url(&url) {
            self.endpoint_editor.fetch_models_status = Some((false, e));
            return;
        }

        self.endpoint_editor.is_fetching_models = true;
        self.endpoint_editor.fetch_models_status = None;
        let hint_tool = self.endpoint_editor.protocol.fetch_tool_hint();
        let api_key = self.endpoint_editor.api_key.clone();
        let tx = self.models_fetch_tx.clone();
        let ctx_rep = ctx.clone();
        std::thread::spawn(move || {
            let res = crate::switcher::models::fetch_provider_models(hint_tool, &url, &api_key);
            let _ = tx.send((ModelsFetchTarget::Endpoint, res));
            ctx_rep.request_repaint();
        });
    }

    pub fn save_endpoint_editor(&mut self, deploy_after_save: bool) {
        let lang = self.config.lang();
        let name = self.endpoint_editor.name.trim().to_string();
        if name.is_empty() {
            self.endpoint_editor.error = Some(
                lang.tr("请填写共享接口名称", "Shared endpoint name is required")
                    .to_string(),
            );
            return;
        }
        if !self.endpoint_editor.base_url.trim().is_empty()
            && let Err(e) = crate::http_client::parse_http_url(&self.endpoint_editor.base_url)
        {
            self.endpoint_editor.error = Some(e);
            return;
        }

        let mut ep = self
            .endpoint_editor
            .editing_id
            .as_deref()
            .and_then(|id| self.provider_store.find_endpoint(id).cloned())
            .unwrap_or_else(|| ApiKeyEndpoint::new(&name, self.endpoint_editor.protocol));

        ep.name = name;
        ep.protocol = self.endpoint_editor.protocol;
        ep.base_url = self.endpoint_editor.base_url.trim().to_string();
        ep.api_key = self.endpoint_editor.api_key.trim().to_string();
        ep.default_model = self.endpoint_editor.default_model.trim().to_string();
        ep.models = ApiKeyEndpoint::normalize_models(&self.endpoint_editor.models);
        ep.notes = self.endpoint_editor.notes.trim().to_string();
        ep.balance_mode = self.endpoint_editor.balance_mode;
        ep.target_tools = ApiKeyEndpoint::normalize_target_tools(&self.endpoint_editor.target_tools);
        ep.tool_overrides = self.endpoint_editor.tool_overrides.clone();

        let saved_id = ep.id.clone();
        let active_linked = self.provider_store.sync_endpoint(ep);
        if !cfg!(test) {
            let _ = self.provider_store.save();
        }
        self.sync_tray_menu();
        self.endpoint_editor.open = false;
        self.endpoint_editor.error = None;

        if deploy_after_save {
            self.deploy_endpoint(&saved_id, None);
        } else if !cfg!(test) && !active_linked.is_empty() {
            let tools: Vec<SwitchTool> = active_linked.into_iter().map(|(t, _)| t).collect();
            let home = crate::switcher::default_home_dir();
            let backup = crate::switcher::default_backup_root();
            self.deploy_endpoint_subset(&saved_id, &tools, &home, &backup);
        } else {
            self.switcher_status = Some((
                true,
                lang.tr("共享接口已保存", "Shared endpoint saved")
                    .to_string(),
            ));
        }
    }

    pub fn deploy_endpoint(&mut self, endpoint_id: &str, single_tool: Option<SwitchTool>) {
        let lang = self.config.lang();
        let Some(mut ep) = self.provider_store.find_endpoint(endpoint_id).cloned() else {
            self.switcher_status = Some((
                false,
                lang.tr("未找到目标共享接口", "Target shared endpoint not found")
                    .to_string(),
            ));
            return;
        };

        let tools_to_deploy: Vec<SwitchTool> = if let Some(tool) = single_tool {
            if !ep.target_tools.contains(&tool) {
                ep.target_tools.push(tool);
                self.provider_store.sync_endpoint(ep);
            }
            vec![tool]
        } else {
            if ep.target_tools.is_empty() {
                self.switcher_status = Some((
                    false,
                    lang.tr(
                        "请先在编辑页勾选至少一个部署目标工具",
                        "Select at least one target tool in Edit first",
                    )
                    .to_string(),
                ));
                return;
            }
            let installed = self.installed_switch_tools();
            let filtered: Vec<SwitchTool> = ep
                .target_tools
                .iter()
                .copied()
                .filter(|t| installed.contains(t))
                .collect();
            if filtered.is_empty() {
                ep.target_tools.clone()
            } else {
                filtered
            }
        };

        if cfg!(test) {
            return;
        }
        let home = crate::switcher::default_home_dir();
        let backup = crate::switcher::default_backup_root();
        self.deploy_endpoint_subset(endpoint_id, &tools_to_deploy, &home, &backup);
    }

    pub fn deploy_endpoint_subset(
        &mut self,
        endpoint_id: &str,
        tools: &[SwitchTool],
        home: &Path,
        backup: &Path,
    ) {
        let lang = self.config.lang();
        let ep_name = self
            .provider_store
            .find_endpoint(endpoint_id)
            .map(|e| e.name.clone())
            .unwrap_or_else(|| endpoint_id.to_string());

        let mut succeeded: Vec<&'static str> = Vec::new();
        let mut failed: Vec<String> = Vec::new();

        for &tool in tools {
            let Some(profile) = self
                .provider_store
                .linked_profile(endpoint_id, tool)
                .cloned()
            else {
                failed.push(format!("{}: profile missing", tool.display_name()));
                continue;
            };
            match crate::switcher::adapter(tool).apply_profile(home, backup, &profile) {
                Ok(_) => {
                    self.provider_store.set_active(tool, &profile.id);
                    succeeded.push(tool.display_name());
                }
                Err(e) => {
                    failed.push(format!("{}: {}", tool.display_name(), e));
                }
            }
        }

        let save_warn = if !cfg!(test) {
            self.provider_store.save().err()
        } else {
            None
        };
        self.refresh_switcher_live();
        self.sync_tray_menu();

        if failed.is_empty() {
            let joined = succeeded.join(" · ");
            let msg = if lang.is_en() {
                format!(
                    "Deployed \"{}\" to {} tool(s): {}. Restart CLI sessions to take effect.{}",
                    ep_name,
                    succeeded.len(),
                    joined,
                    save_warn
                        .map(|e| format!(" [warn: {}]", e))
                        .unwrap_or_default()
                )
            } else {
                format!(
                    "已将共享接口「{}」部署到 {} 个工具：{}（新开或重启终端生效）。{}",
                    ep_name,
                    succeeded.len(),
                    joined,
                    save_warn
                        .map(|e| format!("（保存警告: {}）", e))
                        .unwrap_or_default()
                )
            };
            self.switcher_status = Some((true, msg));
        } else if !succeeded.is_empty() {
            let msg = if lang.is_en() {
                format!(
                    "Partially deployed \"{}\" (OK: {}; Failed: {}).",
                    ep_name,
                    succeeded.join(", "),
                    failed.join(" | ")
                )
            } else {
                format!(
                    "「{}」部分部署成功（成功: {}；失败: {}）。",
                    ep_name,
                    succeeded.join("、"),
                    failed.join(" | ")
                )
            };
            self.switcher_status = Some((false, msg));
        } else {
            let msg = if lang.is_en() {
                format!("Deploy failed for \"{}\": {}", ep_name, failed.join(" | "))
            } else {
                format!("「{}」部署失败: {}", ep_name, failed.join(" | "))
            };
            self.switcher_status = Some((false, msg));
        }
    }

    pub fn promote_profile_to_endpoint(&mut self, profile_id: &str) {
        let lang = self.config.lang();
        let Some(ep_id) = self.provider_store.promote_profile_to_endpoint(profile_id) else {
            self.switcher_status = Some((
                false,
                lang.tr(
                    "无法将官方直连配置转为共享接口",
                    "Cannot promote official mode profile to a shared endpoint",
                )
                .to_string(),
            ));
            return;
        };
        if !cfg!(test) {
            let _ = self.provider_store.save();
        }
        self.sync_tray_menu();
        if let Some(ep) = self.provider_store.find_endpoint(&ep_id).cloned() {
            self.open_endpoint_editor_edit(&ep, None);
            self.switcher_status = Some((
                true,
                lang.tr(
                    "已转为共享接口！现在可直接在下方勾选 Codex / OpenCode 等更多目标工具并部署。",
                    "Promoted to shared endpoint! Check additional tools below and click Save & Deploy.",
                )
                .to_string(),
            ));
        }
    }

    pub fn sync_own_configs_to_endpoints(&mut self) {
        let lang = self.config.lang();
        let installed = self.installed_switch_tools();
        let live_captured = if cfg!(test) {
            0
        } else {
            let home = crate::switcher::default_home_dir();
            self.provider_store
                .capture_missing_live_profiles(&home, &installed)
        };
        let report = self.provider_store.sync_all_standalone_to_endpoints();
        if live_captured == 0 && report.endpoints_created == 0 && report.profiles_linked == 0 {
            self.switcher_status = Some((
                true,
                lang.tr(
                    "自身已有渠道与本机各工具配置均已同步至共享接口，暂无新增项。",
                    "All existing profiles and live local configs are already synced.",
                )
                .to_string(),
            ));
            return;
        }
        if !cfg!(test) {
            let _ = self.provider_store.save();
        }
        self.refresh_switcher_live();
        self.sync_tray_menu();
        self.switcher_status = Some((
            true,
            if lang.is_en() {
                format!(
                    "Synced own configs: {} live config(s) captured, {} profile(s) linked into {} shared endpoint(s).",
                    live_captured, report.profiles_linked, report.endpoints_created
                )
            } else {
                format!(
                    "已从自身配置同步：捕获 {} 条本机当前配置，将 {} 条工具渠道汇总/关联为 {} 个共享接口（原有激活状态已保留）。",
                    live_captured, report.profiles_linked, report.endpoints_created
                )
            },
        ));
    }
}
