use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{params, Connection, OpenFlags};
use serde_json::Value;

use crate::collector::TokenRecord;
use crate::config::{HudConfig, Usage};
use crate::native_scanner::{FileCursor, NativeScanner};

/// 超时兜底（3 小时）：仅当某条未完成消息长期无更新时推进全局水位，防止永久卡住低水位
const PENDING_TIMEOUT_MS: i64 = 3 * 3600 * 1000;

struct OpenCodeMsgRow {
    id: String,
    session_id: String,
    parent_id: Option<String>,
    role: String,
    model: String,
    finish: String,
    has_error: bool,
    inp: i64,
    out_total: i64,
    cr: i64,
    cw: i64,
    created_ms: i64,
    completed_ms: i64,
    updated_ms: i64,
}

pub(crate) fn discover_opencode_dbs() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        candidates.push(PathBuf::from(xdg).join("opencode").join("opencode.db"));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(
            home.join(".local")
                .join("share")
                .join("opencode")
                .join("opencode.db"),
        );
        candidates.push(home.join(".opencode").join("opencode.db"));
    }
    if let Some(local_data) = dirs::data_local_dir() {
        candidates.push(local_data.join("opencode").join("opencode.db"));
    }
    if let Some(roaming_data) = dirs::data_dir() {
        candidates.push(roaming_data.join("opencode").join("opencode.db"));
    }

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in candidates {
        if !p.is_file() {
            continue;
        }
        let canon = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
        if seen.insert(canon) {
            out.push(p);
        }
    }
    out
}

fn normalize_epoch_ms(raw: i64) -> i64 {
    if raw > 0 && raw < 10_000_000_000 {
        raw.saturating_mul(1000)
    } else {
        raw
    }
}

fn extract_opencode_model(v: &Value) -> String {
    if let Some(s) = v.get("modelID").and_then(|x| x.as_str())
        && !s.trim().is_empty()
    {
        return s.trim().to_string();
    }
    if let Some(m) = v.get("model") {
        if let Some(s) = m.as_str()
            && !s.trim().is_empty()
        {
            return s.trim().to_string();
        }
        if let Some(s) = m.get("modelID").and_then(|x| x.as_str())
            && !s.trim().is_empty()
        {
            return s.trim().to_string();
        }
        if let Some(s) = m.get("id").and_then(|x| x.as_str())
            && !s.trim().is_empty()
        {
            return s.trim().to_string();
        }
    }
    String::new()
}

fn table_columns(conn: &Connection, table_name: &str) -> HashSet<String> {
    let mut cols = HashSet::new();
    let sql = match table_name {
        "message" => "PRAGMA table_info(message)",
        "session_message" => "PRAGMA table_info(session_message)",
        "session" => "PRAGMA table_info(session)",
        "session_v2" => "PRAGMA table_info(session_v2)",
        _ => return cols,
    };
    if let Ok(mut stmt) = conn.prepare(sql)
        && let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(1))
    {
        for col in rows.flatten() {
            cols.insert(col);
        }
    }
    cols
}

fn detect_opencode_tables(conn: &Connection) -> Option<(&'static str, Option<&'static str>)> {
    let mut existing = HashSet::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type='table' AND name IN ('message', 'session_message', 'session', 'session_v2')",
    ) && let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0))
    {
        for name in rows.flatten() {
            existing.insert(name);
        }
    }
    let msg_table = if existing.contains("message") {
        "message"
    } else if existing.contains("session_message") {
        "session_message"
    } else {
        return None;
    };
    let sess_table = if existing.contains("session") {
        Some("session")
    } else if existing.contains("session_v2") {
        Some("session_v2")
    } else {
        None
    };
    Some((msg_table, sess_table))
}

impl NativeScanner {
    /// 5. 扫描 OpenCode SQLite 会话库 (`opencode.db`)
    pub(crate) fn scan_opencode_sessions(
        &mut self,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        let now_ms = chrono::Utc::now().timestamp_millis();
        for db_path in discover_opencode_dbs() {
            self.scan_single_opencode_db(
                &db_path,
                config,
                today_start,
                now_ms,
                records,
                cursor_dirty,
                archive_dirty,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn scan_single_opencode_db(
        &mut self,
        db_path: &Path,
        config: &HudConfig,
        today_start: i64,
        now_ms: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        if !db_path.is_file() {
            return;
        }
        // 只读打开、用完即关，不长持连接阻塞对方 WAL checkpoint
        let Ok(conn) = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        else {
            return;
        };
        let _ = conn.busy_timeout(Duration::from_millis(500));

        let Some((msg_table, sess_table)) = detect_opencode_tables(&conn) else {
            return;
        };
        let msg_cols = table_columns(&conn, msg_table);
        if !msg_cols.contains("id") || !msg_cols.contains("session_id") || !msg_cols.contains("data")
        {
            return;
        }
        let has_time_created = msg_cols.contains("time_created");
        let has_time_updated = msg_cols.contains("time_updated");

        let join_sess = sess_table.filter(|st| {
            let sc = table_columns(&conn, st);
            sc.contains("id") && sc.contains("parent_id")
        });

        let time_created_expr = if has_time_created {
            "COALESCE(m.time_created, 0)"
        } else {
            "0"
        };
        let time_updated_expr = if has_time_updated {
            "COALESCE(m.time_updated, 0)"
        } else {
            "0"
        };
        let sql = if let Some(st) = join_sess {
            format!(
                "SELECT m.id, m.session_id, m.data, {time_created_expr}, {time_updated_expr}, s.parent_id
                 FROM {msg_table} m
                 LEFT JOIN {st} s ON m.session_id = s.id
                 WHERE m.id > ?1
                 ORDER BY m.id ASC"
            )
        } else {
            format!(
                "SELECT m.id, m.session_id, m.data, {time_created_expr}, {time_updated_expr}, NULL
                 FROM {msg_table} m
                 WHERE m.id > ?1
                 ORDER BY m.id ASC"
            )
        };

        let db_key = db_path.to_string_lossy().to_string();
        let old_global_watermark = self
            .state
            .cursors
            .get(&db_key)
            .map(|c| c.last_msg_id.clone())
            .unwrap_or_default();

        let mut rows_out: Vec<OpenCodeMsgRow> = Vec::new();
        {
            let Ok(mut stmt) = conn.prepare(&sql) else {
                return;
            };
            let Ok(mapped) = stmt.query_map(params![old_global_watermark], |row| {
                let id: String = row.get(0)?;
                let session_id: String = row.get(1)?;
                let data_str: String = row.get(2)?;
                let col_created: i64 = row.get(3).unwrap_or(0);
                let col_updated: i64 = row.get(4).unwrap_or(0);
                let parent_id: Option<String> = row.get(5).ok().flatten();
                Ok((id, session_id, data_str, col_created, col_updated, parent_id))
            }) else {
                return;
            };

            for item in mapped.flatten() {
                let (id, session_id, data_str, col_created, col_updated, parent_id) = item;
                let Ok(v) = serde_json::from_str::<Value>(&data_str) else {
                    rows_out.push(OpenCodeMsgRow {
                        id,
                        session_id,
                        parent_id,
                        role: String::new(),
                        model: String::new(),
                        finish: String::new(),
                        has_error: false,
                        inp: 0,
                        out_total: 0,
                        cr: 0,
                        cw: 0,
                        created_ms: normalize_epoch_ms(col_created),
                        completed_ms: 0,
                        updated_ms: normalize_epoch_ms(col_updated),
                    });
                    continue;
                };

                let role = v
                    .get("role")
                    .and_then(|r| r.as_str())
                    .unwrap_or("")
                    .to_string();
                let model = extract_opencode_model(&v);
                let finish = v
                    .get("finish")
                    .and_then(|f| f.as_str())
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string();
                let has_error = v.get("error").is_some_and(|e| !e.is_null());

                let tokens = v.get("tokens");
                // 实机核实：OpenCode `tokens.input` 为纯非缓存输入，绝不减去 cache.read
                let inp = tokens
                    .and_then(|t| t.get("input"))
                    .and_then(|n| n.as_i64())
                    .unwrap_or(0)
                    .max(0);
                let out = tokens
                    .and_then(|t| t.get("output"))
                    .and_then(|n| n.as_i64())
                    .unwrap_or(0)
                    .max(0);
                let reasoning = tokens
                    .and_then(|t| t.get("reasoning"))
                    .and_then(|n| n.as_i64())
                    .unwrap_or(0)
                    .max(0);
                let cr = tokens
                    .and_then(|t| t.get("cache"))
                    .and_then(|c| c.get("read"))
                    .and_then(|n| n.as_i64())
                    .unwrap_or(0)
                    .max(0);
                let cw = tokens
                    .and_then(|t| t.get("cache"))
                    .and_then(|c| c.get("write"))
                    .and_then(|n| n.as_i64())
                    .unwrap_or(0)
                    .max(0);

                let time_obj = v.get("time");
                let created_ms = time_obj
                    .and_then(|t| t.get("created"))
                    .and_then(|n| n.as_i64())
                    .map(normalize_epoch_ms)
                    .filter(|&x| x > 0)
                    .unwrap_or_else(|| normalize_epoch_ms(col_created));
                let completed_ms = time_obj
                    .and_then(|t| t.get("completed"))
                    .and_then(|n| n.as_i64())
                    .map(normalize_epoch_ms)
                    .unwrap_or(0);
                let updated_ms = normalize_epoch_ms(col_updated).max(completed_ms).max(created_ms);

                rows_out.push(OpenCodeMsgRow {
                    id,
                    session_id,
                    parent_id,
                    role,
                    model,
                    finish,
                    has_error,
                    inp,
                    out_total: out + reasoning,
                    cr,
                    cw,
                    created_ms,
                    completed_ms,
                    updated_ms,
                });
            }
        }
        // 显式提前释放只读 SQLite 连接，避免后续耗时逻辑持有读锁
        drop(conn);

        if rows_out.is_empty() {
            return;
        }

        // 收集当前库已有的临时会话级游标 (<db_key>#opencode-session:<session_id>)
        let sess_prefix = format!("{}{}", db_key, Self::OPENCODE_SESSION_CURSOR_SEP);
        let mut session_watermarks: HashMap<String, String> = HashMap::new();
        for (k, c) in &self.state.cursors {
            if let Some(sid) = k.strip_prefix(&sess_prefix)
                && !sid.is_empty()
                && !c.last_msg_id.is_empty()
            {
                session_watermarks.insert(sid.to_string(), c.last_msg_id.clone());
            }
        }

        // 预计算同会话中最新 assistant 消息 ID，供终态规则 3 使用
        let mut latest_assistant_by_session: HashMap<String, String> = HashMap::new();
        for r in &rows_out {
            if r.role == "assistant" {
                latest_assistant_by_session
                    .entry(r.session_id.clone())
                    .and_modify(|cur| {
                        if r.id > *cur {
                            *cur = r.id.clone();
                        }
                    })
                    .or_insert_with(|| r.id.clone());
            }
        }

        let mut prev_row_id = old_global_watermark.clone();
        let mut first_pending_watermark: Option<String> = None;
        let mut blocked_sessions: HashSet<String> = HashSet::new();
        let mut emitted_sessions: HashMap<String, String> = HashMap::new();

        for r in &rows_out {
            if r.role != "assistant" {
                prev_row_id = r.id.clone();
                continue;
            }

            // 已由临时会话游标发出的消息直接跳过（严禁重复进归档）
            if let Some(sess_wm) = session_watermarks.get(&r.session_id)
                && r.id.as_str() <= sess_wm.as_str()
            {
                prev_row_id = r.id.clone();
                continue;
            }

            let has_finish = !r.finish.is_empty();
            let has_error_or_completed = r.has_error || r.completed_ms > 0;
            let has_newer_in_session = latest_assistant_by_session
                .get(&r.session_id)
                .is_some_and(|latest| latest.as_str() > r.id.as_str());
            let ref_ms = if r.updated_ms > 0 {
                r.updated_ms
            } else {
                r.created_ms
            };
            let timed_out = ref_ms > 0 && now_ms.saturating_sub(ref_ms) >= PENDING_TIMEOUT_MS;

            let is_final = has_finish || has_error_or_completed || has_newer_in_session || timed_out;
            if !is_final {
                if first_pending_watermark.is_none() {
                    first_pending_watermark = Some(prev_row_id.clone());
                }
                blocked_sessions.insert(r.session_id.clone());
                prev_row_id = r.id.clone();
                continue;
            }

            if blocked_sessions.contains(&r.session_id) {
                prev_row_id = r.id.clone();
                continue;
            }

            let tot = r.inp + r.out_total + r.cr + r.cw;
            if tot > 0 && !r.model.is_empty() {
                let ts_ms = if r.completed_ms > 0 {
                    r.completed_ms
                } else if r.created_ms > 0 {
                    r.created_ms
                } else {
                    now_ms
                };
                let ts = ts_ms / 1000;
                let latency_ms = if r.completed_ms > 0 && r.created_ms > 0 {
                    Self::compute_native_latency_ms(r.created_ms, r.completed_ms, r.out_total, 100)
                } else {
                    0
                };
                let price = config.get_model_price(&r.model);
                let cost = price.cost(Usage {
                    input: r.inp,
                    output: r.out_total,
                    cache_read: r.cr,
                    cache_write: r.cw,
                });

                let parent_sid = r
                    .parent_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let (request_id, session_id) = if let Some(parent) = parent_sid {
                    (
                        TokenRecord::make_subagent_request_id("opencode", &r.session_id, &r.id),
                        parent.to_string(),
                    )
                } else {
                    (format!("opencode_{}", r.id), r.session_id.clone())
                };

                self.push_record_or_archive(
                    TokenRecord {
                        request_id,
                        session_id,
                        app_type: "opencode".to_string(),
                        model: r.model.clone(),
                        reasoning_effort: String::new(),
                        input_tokens: r.inp,
                        output_tokens: r.out_total,
                        cache_read_tokens: r.cr,
                        cache_creation_tokens: r.cw,
                        total_tokens: tot,
                        total_cost_usd: cost,
                        latency_ms,
                        created_at: ts,
                        cache_ttl_secs: None,
                    },
                    today_start,
                    records,
                    archive_dirty,
                );
            }

            emitted_sessions.insert(r.session_id.clone(), r.id.clone());
            prev_row_id = r.id.clone();
        }

        let candidate_global = first_pending_watermark.unwrap_or_else(|| prev_row_id.clone());
        let new_global_watermark = if candidate_global > old_global_watermark {
            candidate_global
        } else {
            old_global_watermark.clone()
        };

        if new_global_watermark != old_global_watermark {
            let mut cursor = self.state.cursors.get(&db_key).cloned().unwrap_or_default();
            cursor.last_msg_id = new_global_watermark.clone();
            self.upsert_cursor(db_key.clone(), cursor);
            *cursor_dirty = true;
        }

        // 合并已有与本次新发出的会话游标；一旦被全局水位越过，自动清理回收
        for (sid, id) in emitted_sessions {
            session_watermarks
                .entry(sid)
                .and_modify(|cur| {
                    if id > *cur {
                        *cur = id.clone();
                    }
                })
                .or_insert(id);
        }

        for (sid, last_id) in session_watermarks {
            let sess_key = format!("{}{}", sess_prefix, sid);
            if last_id.as_str() > new_global_watermark.as_str() {
                let changed = self
                    .state
                    .cursors
                    .get(&sess_key)
                    .is_none_or(|c| c.last_msg_id != last_id);
                if changed {
                    self.upsert_cursor(
                        sess_key,
                        FileCursor {
                            last_msg_id: last_id,
                            ..Default::default()
                        },
                    );
                    *cursor_dirty = true;
                }
            } else if self.remove_cursor(&sess_key) {
                *cursor_dirty = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_test_opencode_db(path: &Path) -> Connection {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE session (
                id TEXT PRIMARY KEY,
                parent_id TEXT,
                directory TEXT,
                title TEXT,
                time_updated INTEGER
            );
            CREATE TABLE message (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                time_created INTEGER NOT NULL,
                time_updated INTEGER NOT NULL,
                data TEXT NOT NULL
            );",
        )
        .unwrap();
        conn
    }

    #[test]
    fn test_opencode_tokens_reasoning_and_no_cache_deduction() {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_opencode_basic_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let db_path = dir.join("opencode.db");
        let conn = create_test_opencode_db(&db_path);

        let now_ms = 1_760_100_000_000i64;
        conn.execute(
            "INSERT INTO session (id, parent_id, directory, title, time_updated) VALUES ('ses_main', NULL, 'D:/Code/app', 'Fix bug', ?1)",
            params![now_ms],
        ).unwrap();

        let data = serde_json::json!({
            "role": "assistant",
            "modelID": "claude-sonnet-4-5",
            "finish": "stop",
            "tokens": {
                "total": 9343,
                "input": 87,
                "output": 120,
                "reasoning": 48,
                "cache": { "read": 9088, "write": 0 }
            },
            "cost": 0,
            "time": { "created": now_ms - 2000, "completed": now_ms }
        })
        .to_string();
        conn.execute(
            "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_001', 'ses_main', ?1, ?2, ?3)",
            params![now_ms - 2000, now_ms, data],
        ).unwrap();
        drop(conn);

        let cfg = HudConfig::default();
        let mut scanner = NativeScanner::new_ephemeral();
        let mut records = Vec::new();
        let mut cdirty = false;
        let mut adirty = false;
        scanner.scan_single_opencode_db(
            &db_path,
            &cfg,
            (now_ms / 1000) - 3600,
            now_ms + 1000,
            &mut records,
            &mut cdirty,
            &mut adirty,
        );

        assert_eq!(records.len(), 1);
        let r = &records[0];
        assert_eq!(r.app_type, "opencode");
        assert_eq!(r.session_id, "ses_main");
        assert_eq!(r.input_tokens, 87, "tokens.input must NOT subtract cache.read");
        assert_eq!(r.output_tokens, 168, "output must include output + reasoning");
        assert_eq!(r.cache_read_tokens, 9088);
        assert_eq!(r.total_tokens, 9343);
        assert!(r.total_cost_usd > 0.0, "must compute cost from pricing table when db cost=0");
        assert_eq!(r.latency_ms, 2000);
        assert!(!r.is_subagent());

        // 重复扫描不双算
        let mut records2 = Vec::new();
        scanner.scan_single_opencode_db(
            &db_path,
            &cfg,
            (now_ms / 1000) - 3600,
            now_ms + 2000,
            &mut records2,
            &mut cdirty,
            &mut adirty,
        );
        assert!(records2.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_opencode_head_of_line_blocking_and_cursor_gc() {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_opencode_hol_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let db_path = dir.join("opencode.db");
        let conn = create_test_opencode_db(&db_path);

        let t0 = 1_760_200_000_000i64;
        conn.execute(
            "INSERT INTO session (id, parent_id, directory, title, time_updated) VALUES ('ses_A', NULL, 'D:/A', 'A', ?1)",
            params![t0],
        ).unwrap();
        conn.execute(
            "INSERT INTO session (id, parent_id, directory, title, time_updated) VALUES ('ses_B', NULL, 'D:/B', 'B', ?1)",
            params![t0],
        ).unwrap();

        // msg_100: 会话 A 仍在流式输出 (finish 为空, completed 为空, token=0)
        let msg_a_pending = serde_json::json!({
            "role": "assistant",
            "modelID": "gpt-5.2",
            "tokens": { "input": 0, "output": 0, "reasoning": 0, "cache": { "read": 0, "write": 0 } },
            "time": { "created": t0 }
        }).to_string();
        // msg_101: 会话 B 已带 finish 完成 (早于 completed 写入)
        let msg_b_done = serde_json::json!({
            "role": "assistant",
            "modelID": "gpt-5.2",
            "finish": "tool-calls",
            "tokens": { "input": 500, "output": 100, "reasoning": 0, "cache": { "read": 0, "write": 0 } },
            "time": { "created": t0 + 100 }
        }).to_string();
        conn.execute(
            "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_100', 'ses_A', ?1, ?1, ?2)",
            params![t0, msg_a_pending],
        ).unwrap();
        conn.execute(
            "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_101', 'ses_B', ?1, ?1, ?2)",
            params![t0 + 100, msg_b_done],
        ).unwrap();

        let cfg = HudConfig::default();
        let mut scanner = NativeScanner::new_ephemeral();
        let mut recs1 = Vec::new();
        let mut cd = false;
        let mut ad = false;

        scanner.scan_single_opencode_db(&db_path, &cfg, 0, t0 + 5000, &mut recs1, &mut cd, &mut ad);
        assert_eq!(recs1.len(), 1, "ses_B must NOT be head-of-line blocked by ses_A");
        assert_eq!(recs1[0].session_id, "ses_B");

        let db_key = db_path.to_string_lossy().to_string();
        let ses_b_key = format!("{}#opencode-session:ses_B", db_key);
        assert_eq!(
            scanner.state.cursors.get(&db_key).map(|c| c.last_msg_id.as_str()).unwrap_or(""),
            "",
            "Global watermark must stay before msg_100"
        );
        assert_eq!(
            scanner.state.cursors.get(&ses_b_key).map(|c| c.last_msg_id.as_str()),
            Some("msg_101")
        );

        // 第二轮：msg_100 仍未完成，ses_B 新增 msg_102 完成
        let msg_b_2 = serde_json::json!({
            "role": "assistant",
            "modelID": "gpt-5.2",
            "finish": "stop",
            "tokens": { "input": 600, "output": 50, "reasoning": 0, "cache": { "read": 0, "write": 0 } },
            "time": { "created": t0 + 6000, "completed": t0 + 7000 }
        }).to_string();
        conn.execute(
            "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_102', 'ses_B', ?1, ?2, ?3)",
            params![t0 + 6000, t0 + 7000, msg_b_2],
        ).unwrap();

        let mut recs2 = Vec::new();
        scanner.scan_single_opencode_db(&db_path, &cfg, 0, t0 + 8000, &mut recs2, &mut cd, &mut ad);
        assert_eq!(recs2.len(), 1, "Only new msg_102 should emit; msg_101 must not double-count");
        assert_eq!(recs2[0].request_id, "opencode_msg_102");
        assert_eq!(
            scanner.state.cursors.get(&ses_b_key).map(|c| c.last_msg_id.as_str()),
            Some("msg_102")
        );

        // 第三轮：msg_100 完成，全局水位越过 msg_102，ses_B 临时游标应被自动回收
        let msg_a_done = serde_json::json!({
            "role": "assistant",
            "modelID": "gpt-5.2",
            "finish": "stop",
            "tokens": { "input": 300, "output": 80, "reasoning": 0, "cache": { "read": 0, "write": 0 } },
            "time": { "created": t0, "completed": t0 + 9000 }
        }).to_string();
        conn.execute(
            "UPDATE message SET time_updated = ?1, data = ?2 WHERE id = 'msg_100'",
            params![t0 + 9000, msg_a_done],
        ).unwrap();
        drop(conn);

        let mut recs3 = Vec::new();
        scanner.scan_single_opencode_db(&db_path, &cfg, 0, t0 + 10_000, &mut recs3, &mut cd, &mut ad);
        assert_eq!(recs3.len(), 1);
        assert_eq!(recs3[0].request_id, "opencode_msg_100");
        assert_eq!(
            scanner.state.cursors.get(&db_key).map(|c| c.last_msg_id.as_str()),
            Some("msg_102")
        );
        assert!(
            !scanner.state.cursors.contains_key(&ses_b_key),
            "Temporary session cursor should be GC'd once global watermark passes it"
        );
        assert!(scanner.deleted_cursor_keys.contains(&ses_b_key));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_opencode_finality_rules_and_subagent_chain() {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_opencode_rules_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let db_path = dir.join("C#").join("opencode.db");
        let conn = create_test_opencode_db(&db_path);

        let t0 = 1_760_300_000_000i64;
        conn.execute(
            "INSERT INTO session (id, parent_id, directory, title, time_updated) VALUES ('ses_parent', NULL, 'D:/P', 'Main', ?1)",
            params![t0],
        ).unwrap();
        conn.execute(
            "INSERT INTO session (id, parent_id, directory, title, time_updated) VALUES ('ses_sub_1', 'ses_parent', 'D:/P', 'Subtask', ?1)",
            params![t0],
        ).unwrap();

        // msg_001: error 且 0 token -> 跳过并推进
        let err_msg = serde_json::json!({
            "role": "assistant",
            "modelID": "claude-sonnet-4-5",
            "error": { "name": "APIError", "statusCode": 504 },
            "tokens": { "input": 0, "output": 0, "reasoning": 0, "cache": { "read": 0, "write": 0 } },
            "time": { "created": t0, "completed": t0 + 100 }
        }).to_string();
        // msg_002: 子代理消息 (同会话有更新的 msg_003，触发规则 3)
        let sub_msg1 = serde_json::json!({
            "role": "assistant",
            "modelID": "claude-sonnet-4-5",
            "tokens": { "input": 200, "output": 50, "reasoning": 0, "cache": { "read": 1000, "write": 0 } },
            "time": { "created": t0 + 200 }
        }).to_string();
        // msg_003: 子代理未完成消息，但已超过 3 小时未更新 -> 触发规则 4 超时兜底
        let sub_msg2 = serde_json::json!({
            "role": "assistant",
            "modelID": "claude-sonnet-4-5",
            "tokens": { "input": 100, "output": 20, "reasoning": 0, "cache": { "read": 0, "write": 0 } },
            "time": { "created": t0 + 300 }
        }).to_string();

        conn.execute(
            "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_001', 'ses_parent', ?1, ?1, ?2)",
            params![t0, err_msg],
        ).unwrap();
        conn.execute(
            "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_002', 'ses_sub_1', ?1, ?1, ?2)",
            params![t0 + 200, sub_msg1],
        ).unwrap();
        conn.execute(
            "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_003', 'ses_sub_1', ?1, ?1, ?2)",
            params![t0 + 300, sub_msg2],
        ).unwrap();
        drop(conn);

        let cfg = HudConfig::default();
        let mut scanner = NativeScanner::new_ephemeral();
        let mut recs = Vec::new();
        let mut cd = false;
        let mut ad = false;
        // now_ms 在 4 小时后，触发 msg_003 超时兜底
        scanner.scan_single_opencode_db(
            &db_path,
            &cfg,
            0,
            t0 + 4 * 3600 * 1000,
            &mut recs,
            &mut cd,
            &mut ad,
        );

        assert_eq!(recs.len(), 2, "0-token error msg skipped; both subagent messages emitted");
        assert!(recs[0].is_subagent());
        assert_eq!(recs[0].session_id, "ses_parent");
        assert_eq!(recs[0].agent_chain_id(), "agent-ses-sub-1");
        assert_eq!(recs[1].agent_chain_id(), "agent-ses-sub-1");

        // 含 `#` 目录与 `#opencode-session:` 虚拟键的 cursor_key_exists 校验
        let db_key = db_path.to_string_lossy().to_string();
        assert!(NativeScanner::cursor_key_exists(&db_key));
        assert!(NativeScanner::cursor_key_exists(&format!(
            "{}#opencode-session:ses_sub_1",
            db_key
        )));
        let _ = fs::remove_dir_all(&dir);
        assert!(!NativeScanner::cursor_key_exists(&db_key));
        assert!(!NativeScanner::cursor_key_exists(&format!(
            "{}#opencode-session:ses_sub_1",
            db_key
        )));
    }
}
