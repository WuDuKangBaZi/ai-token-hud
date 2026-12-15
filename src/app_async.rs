use std::path::PathBuf;
use std::time::Instant;
use eframe::egui;

use crate::app::TokenHudApp;
use crate::project_stats::SessionProjectIndex;
use crate::switcher::SwitchTool;

pub struct FullRescanResult {
    pub state: crate::native_scanner::NativeScanState,
    pub daily_archive: crate::native_scanner::NativeDailyArchive,
    pub today_cache: crate::native_scanner::NativeTodayCache,
    pub project_index: SessionProjectIndex,
    pub elapsed_ms: u128,
    pub file_count: usize,
    pub daily_count: usize,
    pub session_day_count: usize,
    pub today_count: usize,
}

impl TokenHudApp {
    pub fn available_update_tag(&self) -> Option<&str> {
        match &self.update_state {
            crate::updater::UpdateState::Available(info) => {
                if self.config.skipped_update_version.as_deref() == Some(info.tag_name.as_str()) {
                    None
                } else {
                    Some(info.tag_name.as_str())
                }
            }
            _ => None,
        }
    }

    pub fn trigger_update_check(&mut self, ctx: &egui::Context, manual: bool) {
        if cfg!(test) || self.update_state.is_busy() {
            return;
        }
        if manual {
            self.update_state = crate::updater::UpdateState::Checking;
        }
        let tx = self.update_tx.clone();
        let ctx_rep = ctx.clone();
        std::thread::spawn(move || {
            let result = crate::updater::check_latest_release(crate::updater::CURRENT_VERSION);
            let _ = tx.send(crate::updater::UpdateEvent::CheckDone { manual, result });
            ctx_rep.request_repaint();
        });
    }

    pub fn trigger_start_update(&mut self, ctx: &egui::Context) {
        if cfg!(test) || self.update_state.is_busy() {
            return;
        }
        let Some(info) = self.update_state.info().cloned() else {
            return;
        };
        self.update_state = crate::updater::UpdateState::Downloading {
            info: info.clone(),
            downloaded: 0,
            total: info.asset.as_ref().and_then(|a| (a.size > 0).then_some(a.size)),
        };
        let tx = self.update_tx.clone();
        let ctx_rep = ctx.clone();
        std::thread::spawn(move || {
            crate::updater::download_and_install_update(&info, |ev| {
                let _ = tx.send(ev);
                ctx_rep.request_repaint();
            });
        });
    }

    pub fn skip_available_update(&mut self) {
        if let Some(info) = self.update_state.info().cloned() {
            self.config.skipped_update_version = Some(info.tag_name);
            self.config.save();
            self.update_state = crate::updater::UpdateState::Idle;
            self.sync_tray_menu();
        }
    }

    pub(crate) fn complete_update_and_restart(&mut self, exe_path: &std::path::Path) {
        if cfg!(test) {
            return;
        }
        let info_opt = self.update_state.info().cloned();
        if let Some(info) = info_opt.clone() {
            self.update_state = crate::updater::UpdateState::Restarting { info };
        }
        self.config.save();
        self.collector.shutdown_native_cache();
        self.tray = None;
        self.hotkey_manager = None;
        crate::win_fx::cleanup_ipc_socket();
        crate::win_fx::release_single_instance();

        match std::process::Command::new(exe_path).spawn() {
            Ok(_) => {
                std::process::exit(0);
            }
            Err(e) => {
                let lang = self.config.lang();
                self.update_state = crate::updater::UpdateState::Error {
                    info: info_opt,
                    message: if lang.is_en() {
                        format!("Updated binary written, but failed to restart automatically: {}", e)
                    } else {
                        format!("新版程序已替换完成，但自动拉起重启失败: {}", e)
                    },
                };
            }
        }
    }

    /// 后台非阻塞全量重新扫描所有原生会话日志与项目索引，完成后替换 SQLite 缓存并重建全部统计视图
    pub fn trigger_full_rescan(&mut self, ctx: &egui::Context) {
        if self.is_rescanning {
            return;
        }
        let lang = self.config.lang();
        self.is_rescanning = true;
        self.rescan_status = Some(
            lang.tr(
                "⏳ 正在全量重新扫描所有会话日志与项目索引...",
                "⏳ Rescanning all session logs and project index...",
            )
            .to_string(),
        );
        let config = self.config.clone();
        let tx = self.rescan_tx.clone();
        let ctx_rep = ctx.clone();
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let today_start = crate::history_cache::local_start_of_today();
            let mut scanner = crate::native_scanner::NativeScanner::new_ephemeral();
            let _ = scanner.scan_incremental(&config, today_start);

            let mut project_index = SessionProjectIndex::default();
            project_index.rebuild();

            let file_count = scanner.state.cursors.len();
            let daily_count = scanner.daily_archive.entries.len();
            let session_day_count = scanner.daily_archive.session_days.len();
            let today_count = scanner.today_cache.records.len();

            let _ = tx.send(FullRescanResult {
                state: scanner.state,
                daily_archive: scanner.daily_archive,
                today_cache: scanner.today_cache,
                project_index,
                elapsed_ms: t0.elapsed().as_millis(),
                file_count,
                daily_count,
                session_day_count,
                today_count,
            });
            ctx_rep.request_repaint();
        });
    }

    /// 轮询并消费所有后台异步通道（汇率、模型库、全量重扫、延迟测速、模型拉取、自动更新）
    pub(crate) fn poll_async_channels(&mut self) {
        let lang = self.config.lang();
        while let Ok(res) = self.rate_rx.try_recv() {
            self.is_fetching_rate = false;
            match res {
                Ok(new_rate) => {
                    let now_str = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
                    self.config.usd_to_cny_rate = new_rate;
                    self.config.last_rate_fetch_time = Some(now_str.clone());
                    self.config.save();
                    self.exchange_rate_status = Some(if lang.is_en() {
                        format!("✅ Synced: 1 USD = {:.4} CNY ({})", new_rate, now_str)
                    } else {
                        format!("✅ 汇率同步成功: 1 USD = {:.4} CNY ({})", new_rate, now_str)
                    });
                    self.refresh_stats();
                    self.calendar_state.refresh(&self.collector, &self.config);
                }
                Err(e) => {
                    self.exchange_rate_status = Some(if lang.is_en() {
                        format!("❌ Sync failed: {} (kept current rate)", e)
                    } else {
                        format!("❌ 同步失败: {} (已保持当前汇率)", e)
                    });
                }
            }
        }

        while let Ok(res) = self.pricing_rx.try_recv() {
            self.is_fetching_pricing = false;
            match res {
                Ok(catalog) => {
                    let save_res = crate::pricing_catalog::save_cached_to_disk(&catalog);
                    let meta = crate::pricing_catalog::apply_online_catalog(catalog);
                    self.config.last_pricing_fetch_time = meta.updated_at.clone();
                    self.config.save();
                    let warn_suffix = save_res
                        .err()
                        .map(|e| {
                            if lang.is_en() {
                                format!(" (cache warning: {})", e)
                            } else {
                                format!("（写缓存警告: {}）", e)
                            }
                        })
                        .unwrap_or_default();
                    self.pricing_sync_status = Some(if lang.is_en() {
                        format!(
                            "✅ Synced {} models ({} online · {}){}",
                            meta.total_count,
                            meta.online_count,
                            meta.source.as_deref().unwrap_or("-"),
                            warn_suffix
                        )
                    } else {
                        format!(
                            "✅ 已同步 {} 款模型（在线 {} · 来源: {}）{}",
                            meta.total_count,
                            meta.online_count,
                            meta.source.as_deref().unwrap_or("-"),
                            warn_suffix
                        )
                    });
                    self.on_pricing_changed();
                }
                Err(e) => {
                    self.pricing_sync_status = Some(if lang.is_en() {
                        format!("❌ Online update failed: {}", e)
                    } else {
                        format!("❌ 在线更新失败: {}", e)
                    });
                }
            }
        }

        while let Ok(res) = self.rescan_rx.try_recv() {
            self.is_rescanning = false;
            self.collector
                .native_scanner
                .apply_full_rescan(res.state, res.daily_archive, res.today_cache);
            self.collector.today_start = crate::history_cache::local_start_of_today();
            self.collector.records.clear();
            self.collector.last_sync_rowid = 0;
            self.collector.last_sync_timestamp = self.collector.today_start - 1;
            self.collector.current_speed = 0.0;
            self.collector.last_speed_update = 0.0;
            self.collector.sync(&self.config);
            self.collector.flush_native_cache();

            self.history_cache
                .force_rebuild(&self.collector.db_path, &self.config);
            self.period_base_cache.invalidate();
            self.project_index = res.project_index;

            self.refresh_stats();
            self.calendar_state.refresh(&self.collector, &self.config);
            self.refresh_breakdown();
            self.refresh_project_attribution();
            self.refresh_efficiency();
            self.last_sync = Instant::now();

            let elapsed_s = res.elapsed_ms as f64 / 1000.0;
            self.rescan_status = Some(if lang.is_en() {
                format!(
                    "✅ Rescan complete in {:.2}s: {} files, {} daily entries, {} session-days, {} today records",
                    elapsed_s, res.file_count, res.daily_count, res.session_day_count, res.today_count
                )
            } else {
                format!(
                    "✅ 全量重扫完成 ({:.2}s): {} 个文件游标 · {} 条日汇总 · {} 条会话明细 · {} 条今日记录",
                    elapsed_s, res.file_count, res.daily_count, res.session_day_count, res.today_count
                )
            });
        }

        while let Ok((pid, res)) = self.probe_rx.try_recv() {
            self.switcher_probing_ids.remove(&pid);
            self.switcher_probe_results.insert(pid, res);
        }

        let mut relay_hosts_dirty = false;
        while let Ok((cache_key, res)) = self.balance_rx.try_recv() {
            self.switcher_balance_loading.remove(&cache_key);
            if let crate::switcher::BalanceOutcome::Available {
                detected_relay: Some((ref host, kind)),
                ..
            } = res
                && self.provider_store.relay_hosts.get(host).copied() != Some(kind)
            {
                self.provider_store.relay_hosts.insert(host.clone(), kind);
                relay_hosts_dirty = true;
            }
            self.switcher_balance_cache.insert(cache_key, res);
        }
        if relay_hosts_dirty && !cfg!(test) {
            let _ = self.provider_store.save();
        }

        while let Ok((target, res)) = self.models_fetch_rx.try_recv() {
            match target {
                crate::app::ModelsFetchTarget::Profile => {
                    self.switcher_editor.is_fetching_models = false;
                    match res {
                        Ok(models) => {
                            let count = models.len();
                            if self.switcher_editor.model.trim().is_empty() {
                                if let Some(first) = models.first() {
                                    self.switcher_editor.model = first.clone();
                                }
                            }
                            self.switcher_editor.fetched_models = models;
                            if self.switcher_selected_tool == SwitchTool::Codex
                                && !self.switcher_editor.is_official
                            {
                                let primary = self.switcher_editor.model.trim().to_string();
                                self.switcher_editor.extra_models = self
                                    .switcher_editor
                                    .fetched_models
                                    .iter()
                                    .filter(|m| !m.eq_ignore_ascii_case(&primary))
                                    .cloned()
                                    .collect();
                                self.switcher_editor.fetch_models_status = Some((
                                    true,
                                    if lang.is_en() {
                                        format!(
                                            "Fetched {} model(s) and synced to Codex model catalog. Click any chip below to set the default model.",
                                            count
                                        )
                                    } else {
                                        format!(
                                            "已获取 {} 个模型并同步到 Codex 模型目录；点击下方标签可设为默认模型。",
                                            count
                                        )
                                    },
                                ));
                            } else {
                                self.switcher_editor.fetch_models_status = Some((
                                    true,
                                    if lang.is_en() {
                                        format!(
                                            "Fetched {} model(s). Click any chip below to fill.",
                                            count
                                        )
                                    } else {
                                        format!("已获取 {} 个模型，点击下方标签即可填入。", count)
                                    },
                                ));
                            }
                        }
                        Err(e) => {
                            self.switcher_editor.fetch_models_status = Some((
                                false,
                                if lang.is_en() {
                                    format!("Failed to fetch models: {}", e)
                                } else {
                                    format!("获取模型失败: {}", e)
                                },
                            ));
                        }
                    }
                }
                crate::app::ModelsFetchTarget::Endpoint => {
                    self.endpoint_editor.is_fetching_models = false;
                    match res {
                        Ok(models) => {
                            let count = models.len();
                            if self.endpoint_editor.default_model.trim().is_empty()
                                && let Some(first) = models.first()
                            {
                                self.endpoint_editor.default_model = first.clone();
                            }
                            self.endpoint_editor.fetched_models = models.clone();
                            self.endpoint_editor.models = models;
                            self.endpoint_editor.fetch_models_status = Some((
                                true,
                                if lang.is_en() {
                                    format!(
                                        "Fetched {} model(s) and synced to shared model list. Click any chip below to set default model.",
                                        count
                                    )
                                } else {
                                    format!(
                                        "已获取 {} 个模型并同步至共享模型列表；点击下方标签可切换默认模型。",
                                        count
                                    )
                                },
                            ));
                        }
                        Err(e) => {
                            self.endpoint_editor.fetch_models_status = Some((
                                false,
                                if lang.is_en() {
                                    format!("Failed to fetch models: {}", e)
                                } else {
                                    format!("获取模型失败: {}", e)
                                },
                            ));
                        }
                    }
                }
            }
        }

        while let Ok((target, outcome)) = self.api_test_rx.try_recv() {
            match target {
                crate::app_switcher::ApiTestTarget::Card(id) => {
                    self.switcher_api_testing_ids.remove(&id);
                    self.switcher_api_test_results.insert(id, outcome);
                }
                crate::app_switcher::ApiTestTarget::EndpointEditor => {
                    self.endpoint_editor.is_testing_api = false;
                    self.endpoint_editor.api_test_result = Some(outcome);
                }
                crate::app_switcher::ApiTestTarget::ProfileEditor => {
                    self.switcher_editor.is_testing_api = false;
                    self.switcher_editor.api_test_result = Some(outcome);
                }
            }
        }

        let mut restart_target: Option<PathBuf> = None;
        while let Ok(ev) = self.update_rx.try_recv() {
            match ev {
                crate::updater::UpdateEvent::CheckDone { manual, result } => {
                    self.config.last_update_check_ts = Some(chrono::Utc::now().timestamp());
                    self.config.save();
                    match result {
                        Ok(crate::updater::UpdateCheckOutcome::Available(info)) => {
                            let is_skipped = !manual
                                && self.config.skipped_update_version.as_deref()
                                    == Some(info.tag_name.as_str());
                            if is_skipped {
                                self.update_state = crate::updater::UpdateState::Idle;
                            } else {
                                self.update_state = crate::updater::UpdateState::Available(info);
                                self.sync_tray_menu();
                            }
                        }
                        Ok(crate::updater::UpdateCheckOutcome::UpToDate { latest_tag }) => {
                            self.update_state = if manual {
                                crate::updater::UpdateState::UpToDate { latest_tag }
                            } else {
                                crate::updater::UpdateState::Idle
                            };
                        }
                        Err(message) => {
                            if manual {
                                self.update_state = crate::updater::UpdateState::Error {
                                    info: None,
                                    message,
                                };
                            }
                        }
                    }
                }
                crate::updater::UpdateEvent::Downloading { downloaded, total } => {
                    if let Some(info) = self.update_state.info().cloned() {
                        self.update_state = crate::updater::UpdateState::Downloading {
                            info,
                            downloaded,
                            total,
                        };
                    }
                }
                crate::updater::UpdateEvent::Extracting => {
                    if let Some(info) = self.update_state.info().cloned() {
                        self.update_state = crate::updater::UpdateState::Extracting { info };
                    }
                }
                crate::updater::UpdateEvent::Replacing => {
                    if let Some(info) = self.update_state.info().cloned() {
                        self.update_state = crate::updater::UpdateState::Replacing { info };
                    }
                }
                crate::updater::UpdateEvent::ReadyToRestart { exe_path } => {
                    restart_target = Some(exe_path);
                }
                crate::updater::UpdateEvent::Failed { message } => {
                    let info = self.update_state.info().cloned();
                    self.update_state = crate::updater::UpdateState::Error { info, message };
                }
            }
        }
        if let Some(exe_path) = restart_target {
            self.complete_update_and_restart(&exe_path);
        }
    }
}
