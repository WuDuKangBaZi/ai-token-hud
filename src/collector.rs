use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use rusqlite::{Connection, OpenFlags};

use serde::{Deserialize, Serialize};

#[allow(dead_code)]
pub const USD_TO_CNY: f64 = 7.25;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)]
pub struct TokenRecord {
    pub request_id: String,
    pub session_id: String,
    pub app_type: String,
    pub model: String,
    #[serde(default)]
    pub reasoning_effort: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub total_tokens: i64,
    pub total_cost_usd: f64,
    pub latency_ms: i64,
    pub created_at: i64,
    /// 仅内存态使用的缓存 TTL（秒），不入库以保持 SQLite 表结构零迁移
    #[serde(skip)]
    pub cache_ttl_secs: Option<i64>,
}

pub struct TokenCollector {
    pub db_path: PathBuf,
    pub records: Vec<TokenRecord>,
    pub last_sync_timestamp: i64,
    pub last_sync_rowid: i64,
    pub today_start: i64,
    pub current_speed: f64,
    pub last_speed_update: f64,
    pub native_scanner: crate::native_scanner::NativeScanner,
}

impl Default for TokenCollector {
    fn default() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let db_path = home.join(".cc-switch").join("cc-switch.db");
        let today_start = crate::history_cache::local_start_of_today();

        Self {
            db_path,
            records: Vec::new(),
            last_sync_timestamp: today_start - 1,
            last_sync_rowid: 0,
            today_start,
            current_speed: 0.0,
            last_speed_update: 0.0,
            native_scanner: crate::native_scanner::NativeScanner::new(),
        }
    }
}

impl TokenRecord {
    pub fn usage(&self) -> crate::config::Usage {
        crate::config::Usage {
            input: self.input_tokens,
            output: self.output_tokens,
            cache_read: self.cache_read_tokens,
            cache_write: self.cache_creation_tokens,
        }
    }

    pub fn make_subagent_request_id(app_type: &str, raw_agent_id: &str, suffix: &str) -> String {
        let stripped = raw_agent_id
            .trim()
            .strip_prefix("agent-")
            .unwrap_or(raw_agent_id.trim());
        let clean: String = stripped
            .chars()
            .map(|c| if c == '_' { '-' } else { c })
            .collect();
        let clean = if clean.is_empty() { "sub" } else { &clean };
        format!("{}_agent-{}_{}", app_type, clean, suffix)
    }

    pub fn is_subagent(&self) -> bool {
        self.request_id
            .split_once('_')
            .is_some_and(|(_, rest)| rest.starts_with("agent-"))
    }

    /// 返回缓存链所属的代理标识（主链固定为 `"main"`，子代理按 `agent-<id>` 隔离）
    pub fn agent_chain_id(&self) -> String {
        if let Some((_, rest)) = self.request_id.split_once('_')
            && rest.starts_with("agent-")
            && let Some((agent_id, _)) = rest.split_once('_')
            && !agent_id.is_empty()
        {
            return agent_id.to_string();
        }
        "main".to_string()
    }
}

impl TokenCollector {
    pub fn normalize_app_type(raw: &str) -> String {
        let lower = raw.trim().to_lowercase();
        if lower.contains("copilot") {
            "copilot".to_string()
        } else if lower.contains("codex") {
            "codex".to_string()
        } else if lower.contains("claude") {
            "claude".to_string()
        } else if lower.contains("antigravity") || lower == "agy" {
            "agy".to_string()
        } else if lower.contains("gemini") {
            "gemini".to_string()
        } else if lower.contains("qwen") {
            "qwen".to_string()
        } else if lower.contains("cursor") {
            "cursor".to_string()
        } else if lower.contains("aider") {
            "aider".to_string()
        } else if lower.contains("cline") {
            "cline".to_string()
        } else if lower.contains("continue") {
            "continue".to_string()
        } else if lower.contains("opencode") {
            "opencode".to_string()
        } else if lower == "dsh"
            || lower.contains("deepseek-harness")
            || lower.contains("deepseek_harness")
            || lower.contains("deepseek harness")
            || lower.contains("deepseekharness")
        {
            "dsh".to_string()
        } else {
            lower
        }
    }

    /// 单次请求的输出生成速率 (Token/秒)。
    /// 耗时缺失或不足 100ms 的记录返回 None：会话日志导入的记录里约一成 latency_ms 为 0，
    /// 若把耗时兜底成 0.1 秒，476 个输出 Token 就会被算成 4760 T/s。
    /// 只用输出 Token 计算——总 Token 含几十万缓存读取，除以耗时没有意义。
    pub fn request_speed(output_tokens: i64, latency_ms: i64) -> Option<f64> {
        if output_tokens <= 0 || latency_ms < 100 {
            return None;
        }
        Some(output_tokens as f64 / (latency_ms as f64 / 1000.0))
    }

    pub fn now_sec() -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    }

    pub fn sync(&mut self, config: &crate::config::HudConfig) -> usize {
        if config.resolved_driver_mode() == "native" {
            self.sync_native(config)
        } else {
            self.sync_cc_switch()
        }
    }

    pub fn flush_native_cache(&mut self) {
        self.native_scanner.flush_if_dirty();
    }

    pub fn shutdown_native_cache(&mut self) {
        self.native_scanner.shutdown();
    }

    /// 原生会话扫描模式同步：直接扫描 Claude, Antigravity, Codex, Copilot 本地原生会话目录
    pub fn sync_native(&mut self, config: &crate::config::HudConfig) -> usize {
        let current_today_start = crate::history_cache::local_start_of_today();
        if current_today_start > self.today_start {
            self.today_start = current_today_start;
            self.records.retain(|r| r.created_at >= current_today_start);
            self.last_sync_timestamp = current_today_start - 1;
            self.native_scanner.prune_today_cache(current_today_start);
        }

        // 启动恢复或切回原生模式时，从持久化今日缓存还原已完成扫描的今日记录，防止游标到 EOF 后丢失今日数据
        if self.records.is_empty() {
            let cached = self.native_scanner.cached_today_records(self.today_start);
            if !cached.is_empty() {
                for rec in cached {
                    if rec.created_at > self.last_sync_timestamp {
                        self.last_sync_timestamp = rec.created_at;
                    }
                    self.records.push(rec);
                }
            }
        }

        let new_records = self.native_scanner.scan_incremental(config, self.today_start);
        let count = new_records.len();
        if count > 0 {
            for rec in new_records {
                if rec.created_at > self.last_sync_timestamp {
                    self.last_sync_timestamp = rec.created_at;
                }
                self.records.push(rec);
            }
        }

        // 按时间戳排序，确保按时间顺序倒序拾取最新有效速率且 Live Stream 时间有序
        self.records.sort_by_key(|r| r.created_at);
        if let Some((spd, ts)) = self
            .records
            .iter()
            .rev()
            .find_map(|r| Self::request_speed(r.output_tokens, r.latency_ms).map(|s| (s, r.created_at as f64)))
        {
            if ts >= self.last_speed_update || self.current_speed <= 0.0 {
                self.current_speed = spd;
                self.last_speed_update = ts;
            }
        }
        count
    }

    pub fn sync_cc_switch(&mut self) -> usize {
        if !self.db_path.exists() {
            return 0;
        }

        let current_today_start = crate::history_cache::local_start_of_today();
        // 跨日处理 (如果跨越了零点，清空内存中昨日记录，并将增量起始点更新为今日零点)
        if current_today_start > self.today_start {
            self.today_start = current_today_start;
            self.records.retain(|r| r.created_at >= current_today_start);
            if self.last_sync_timestamp < current_today_start - 1 {
                self.last_sync_timestamp = current_today_start - 1;
            }
            self.last_sync_rowid = 0;
        }

        let mut new_count = 0;
        let is_first_sync = self.last_sync_rowid == 0;

        // 以只读 URI 打开，避免锁住主进程
        if let Ok(conn) = Connection::open_with_flags(&self.db_path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI) {
            let _ = conn.busy_timeout(std::time::Duration::from_millis(500));
            let (query, param): (&str, i64) = if is_first_sync {
                (
                    "SELECT rowid, request_id, app_type, model, input_tokens, output_tokens,
                            cache_read_tokens, total_cost_usd, latency_ms, created_at, cache_creation_tokens,
                            COALESCE(session_id, '')
                     FROM proxy_request_logs
                     WHERE created_at >= ?
                     ORDER BY rowid ASC",
                    self.today_start,
                )
            } else {
                (
                    "SELECT rowid, request_id, app_type, model, input_tokens, output_tokens,
                            cache_read_tokens, total_cost_usd, latency_ms, created_at, cache_creation_tokens,
                            COALESCE(session_id, '')
                     FROM proxy_request_logs
                     WHERE rowid > ?
                     ORDER BY rowid ASC",
                    self.last_sync_rowid,
                )
            };

            if let Ok(mut stmt) = conn.prepare(query) {
                if let Ok(rows) = stmt.query_map([param], |row| {
                    let rowid: i64 = row.get(0).unwrap_or(0);
                    let cost_str: Option<String> = row.get(7).ok();
                    let cost: f64 = cost_str.and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
                    let input_tok: i64 = row.get(4).unwrap_or(0);
                    let output_tok: i64 = row.get(5).unwrap_or(0);
                    let cache_tok: i64 = row.get(6).unwrap_or(0);
                    let cw_tok: i64 = row.get(10).unwrap_or(0);
                    let total_tok = input_tok + output_tok + cache_tok + cw_tok;

                    let raw_app: String = row.get::<_, String>(2).unwrap_or_else(|_| "custom".into());
                    let app_type = Self::normalize_app_type(&raw_app);
                    let session_id: String = row.get(11).unwrap_or_default();
                    let model: String = row.get::<_, String>(3).unwrap_or_else(|_| "unknown".into());
                    let reasoning_effort = crate::stats::StatsEngine::extract_effort_from_model(&model);

                    Ok((
                        rowid,
                        TokenRecord {
                            request_id: row.get(1).unwrap_or_default(),
                            session_id,
                            app_type,
                            model,
                            reasoning_effort,
                            input_tokens: input_tok,
                            output_tokens: output_tok,
                            cache_read_tokens: cache_tok,
                            cache_creation_tokens: cw_tok,
                            total_tokens: total_tok,
                            total_cost_usd: cost,
                            latency_ms: row.get(8).unwrap_or(0),
                            created_at: row.get(9).unwrap_or(0),
                            cache_ttl_secs: None,
                        },
                    ))
                }) {
                    let mut latest_speed = 0.0;
                    let mut latest_speed_ts = 0.0;
                    for r_res in rows.flatten() {
                        let (rowid, rec) = r_res;
                        if rowid > self.last_sync_rowid {
                            self.last_sync_rowid = rowid;
                        }
                        if rec.created_at > self.last_sync_timestamp {
                            self.last_sync_timestamp = rec.created_at;
                        }

                        let speed = Self::request_speed(rec.output_tokens, rec.latency_ms).unwrap_or(0.0);

                        if speed > 0.0 {
                            latest_speed = speed;
                            latest_speed_ts = rec.created_at as f64;
                        }

                        self.records.push(rec);
                        new_count += 1;
                    }

                    if latest_speed > 0.0 {
                        self.current_speed = latest_speed;
                        self.last_speed_update = latest_speed_ts;
                    } else if self.current_speed <= 0.0 {
                        // 若今日尚无记录，从数据库拾取最近一次历史请求的速率作为初始基准
                        if let Ok(mut stmt_last) = conn.prepare(
                            "SELECT output_tokens, latency_ms, created_at FROM proxy_request_logs
                             WHERE output_tokens > 0 AND latency_ms >= 100 ORDER BY rowid DESC LIMIT 1"
                        ) {
                            if let Ok(mut last_rows) = stmt_last.query([]) {
                                if let Ok(Some(row)) = last_rows.next() {
                                    let out_tok: i64 = row.get(0).unwrap_or(0);
                                    let lat_ms: i64 = row.get(1).unwrap_or(0);
                                    let created_at: i64 = row.get(2).unwrap_or(0);
                                    let s = Self::request_speed(out_tok, lat_ms).unwrap_or(0.0);
                                    if s > 0.0 {
                                        self.current_speed = s;
                                        self.last_speed_update = created_at as f64;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        new_count
    }

    pub fn get_realtime_speed(&mut self) -> i64 {
        // 恒定保持最近一次会话日志读取到的真实速率，直到下一次日志刷新才改变 (不回落归零)
        self.current_speed.round() as i64
    }

    /// 距最近一次产生速率的请求已过去的秒数 (用于 HUD 区分「生成中」与「空闲」)
    pub fn seconds_since_last_activity(&self) -> f64 {
        Self::now_sec() - self.last_speed_update
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_request_speed_ignores_unknown_latency() {
        // 复现线上记录：476 个输出 Token、latency_ms 为 0，此前显示为 4760 T/s
        assert_eq!(TokenCollector::request_speed(476, 0), None);
        assert_eq!(TokenCollector::request_speed(476, 50), None);
        assert_eq!(TokenCollector::request_speed(0, 5000), None);
        assert_eq!(TokenCollector::request_speed(1510, 14847).map(|s| s.round()), Some(102.0));
    }

    #[test]
    fn test_collector_speed() {
        let mut collector = TokenCollector::default();
        let config = crate::config::HudConfig::default();
        let count = collector.sync(&config);
        let speed = collector.get_realtime_speed();
        println!("Initial sync records: {}, last_rowid: {}, speed: {}", count, collector.last_sync_rowid, speed);
        if config.resolved_driver_mode() == "ccswitch" {
            assert!(collector.last_sync_rowid > 0);
            assert!(speed > 0, "Initial speed should be retained from latest DB record");
        } else if collector.records.iter().any(|r| r.latency_ms >= 100 && r.output_tokens > 0) {
            assert!(speed > 0, "Initial speed should be retained from latest native record");
        }

        // Verify speed stays constant without decay
        let speed_after = collector.get_realtime_speed();
        assert_eq!(speed, speed_after, "Speed should hold steady until next request arrives");
    }

    #[test]
    fn test_sync_native_picks_latest_chronological_speed() {
        let mut cfg = crate::config::HudConfig::default();
        cfg.driver_mode = "native".to_string();

        let mut collector = TokenCollector::default();
        let today_start = crate::history_cache::local_start_of_today();
        collector.today_start = today_start;
        let ts_base = today_start + 200_000;
        // Intentionally insert newer timestamp BEFORE older timestamp (simulating unsorted dir walk)
        collector.native_scanner.today_cache.records.push(TokenRecord {
            request_id: "new".into(),
            session_id: "s-new".into(),
            app_type: "agy".into(),
            model: "gemini-4-neon".into(),
            reasoning_effort: String::new(),
            input_tokens: 100,
            output_tokens: 1000,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            total_tokens: 1100,
            total_cost_usd: 0.0,
            latency_ms: 10_000, // 100 T/s
            created_at: ts_base + 2000,
            cache_ttl_secs: None,
        });
        collector.native_scanner.today_cache.records.push(TokenRecord {
            request_id: "old".into(),
            session_id: "s-old".into(),
            app_type: "claude".into(),
            model: "claude-opus-5-5".into(),
            reasoning_effort: String::new(),
            input_tokens: 100,
            output_tokens: 200,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            total_tokens: 300,
            total_cost_usd: 0.0,
            latency_ms: 10_000, // 20 T/s
            created_at: ts_base + 1000,
            cache_ttl_secs: None,
        });
        collector.native_scanner.today_cache.records.push(TokenRecord {
            request_id: "newest-zero-lat".into(),
            session_id: "s-new".into(),
            app_type: "agy".into(),
            model: "gemini-4-neon".into(),
            reasoning_effort: String::new(),
            input_tokens: 100,
            output_tokens: 100,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            total_tokens: 200,
            total_cost_usd: 0.0,
            latency_ms: 0, // zero latency should be skipped for speed
            created_at: ts_base + 3000,
            cache_ttl_secs: None,
        });

        let _ = collector.sync_native(&cfg);
        assert_eq!(collector.get_realtime_speed(), 100, "Should pick chronologically newest non-zero speed (100 T/s)");
    }

    #[test]
    fn test_subagent_request_id_and_chain_isolation() {
        let mk = |request_id: &str| TokenRecord {
            request_id: request_id.to_string(),
            session_id: "s1".to_string(),
            app_type: "opencode".to_string(),
            model: "claude-sonnet-4-5".to_string(),
            reasoning_effort: String::new(),
            input_tokens: 1,
            output_tokens: 1,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            total_tokens: 2,
            total_cost_usd: 0.0,
            latency_ms: 0,
            created_at: 1000,
            cache_ttl_secs: None,
        };

        // 兼容历史 Claude 格式
        let claude_sub = mk("claude_agent-a1b2_170000_120");
        assert!(claude_sub.is_subagent());
        assert_eq!(claude_sub.agent_chain_id(), "agent-a1b2");

        // OpenCode 带下划线的 ses_xxx 清洗后不会合并成同一条链
        let oc_id_1 = TokenRecord::make_subagent_request_id("opencode", "ses_f4cf", "msg_100");
        let oc_id_2 = TokenRecord::make_subagent_request_id("opencode", "ses_a91b", "msg_101");
        assert_eq!(oc_id_1, "opencode_agent-ses-f4cf_msg_100");
        let oc_sub_1 = mk(&oc_id_1);
        let oc_sub_2 = mk(&oc_id_2);
        assert!(oc_sub_1.is_subagent());
        assert_eq!(oc_sub_1.agent_chain_id(), "agent-ses-f4cf");
        assert_eq!(oc_sub_2.agent_chain_id(), "agent-ses-a91b");
        assert_ne!(oc_sub_1.agent_chain_id(), oc_sub_2.agent_chain_id());

        // Gemini 子代理与主链隔离
        let gem_sub = mk(&TokenRecord::make_subagent_request_id("gemini", "sub_01", "m1"));
        assert!(gem_sub.is_subagent());
        assert_eq!(gem_sub.agent_chain_id(), "agent-sub-01");
        let main_rec = mk("opencode_msg_102");
        assert!(!main_rec.is_subagent());
        assert_eq!(main_rec.agent_chain_id(), "main");

        assert_eq!(TokenCollector::normalize_app_type("Gemini-CLI"), "gemini");
        assert_eq!(TokenCollector::normalize_app_type("qwen-code"), "qwen");
        assert_eq!(TokenCollector::normalize_app_type("DeepSeek-Harness"), "dsh");
        assert_eq!(TokenCollector::normalize_app_type("dsh"), "dsh");
    }
}
