use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::collector::TokenRecord;
use crate::config::{HudConfig, Usage};
use crate::native_scanner::NativeScanner;

/// `FileCursor::last_total_output` 在 DeepSeek Harness 游标中复用为代理角色标记（0 = 未确定）
const AGENT_SUB: i64 = 1;
const AGENT_MAIN: i64 = 2;
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

#[derive(Clone, Copy, PartialEq, Eq)]
enum DshFormat {
    Zstd,
    Jsonl,
}

fn classify_dsh_file(path: &Path) -> Option<DshFormat> {
    let name = path.file_name()?.to_str()?;
    if name.ends_with(".jsonl.zstd") || name.ends_with(".jsonl.zst") {
        Some(DshFormat::Zstd)
    } else if name.ends_with(".jsonl") {
        Some(DshFormat::Jsonl)
    } else {
        None
    }
}

fn collect_dsh_targets(sessions_root: &Path) -> Vec<(PathBuf, DshFormat)> {
    let mut targets = Vec::new();
    collect_dsh_targets_recursive(sessions_root, 0, &mut targets);
    targets.sort_by(|a, b| a.0.cmp(&b.0));
    targets
}

fn collect_dsh_targets_recursive(
    dir: &Path,
    depth: usize,
    out: &mut Vec<(PathBuf, DshFormat)>,
) {
    if depth > 3 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_dsh_targets_recursive(&p, depth + 1, out);
        } else if p.is_file()
            && let Some(fmt) = classify_dsh_file(&p)
        {
            out.push((p, fmt));
        }
    }
}

pub(crate) fn parse_dsh_time_ms(val: Option<&Value>) -> Option<i64> {
    let v = val?;
    if let Some(n) = v.as_i64() {
        if n <= 0 {
            return None;
        }
        return Some(if n < 10_000_000_000 {
            n.saturating_mul(1000)
        } else {
            n
        });
    }
    if let Some(f) = v.as_f64()
        && f.is_finite()
        && f > 0.0
    {
        let n = f.round() as i64;
        return Some(if n < 10_000_000_000 {
            n.saturating_mul(1000)
        } else {
            n
        });
    }
    NativeScanner::parse_ts_ms(Some(v))
}

fn fallback_sid_from_path(path: &Path) -> String {
    if let Some(parent_name) = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return parent_name.to_string();
    }
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("dsh")
        .to_string()
}

fn extract_dsh_usage(data: &Value) -> Option<&Value> {
    if let Some(u) = data.get("usage").filter(|u| u.is_object()) {
        return Some(u);
    }
    if let Some(stream) = data.get("stream").and_then(|s| s.as_array()) {
        for item in stream.iter().rev() {
            let Some(chunk) = item.get("chunk") else {
                continue;
            };
            if chunk.get("type").and_then(|t| t.as_str()) == Some("usage")
                && let Some(u) = chunk.get("usage").filter(|u| u.is_object())
            {
                return Some(u);
            }
        }
    }
    None
}

fn extract_stream_span_ms(data: &Value) -> (i64, i64) {
    let Some(stream) = data.get("stream").and_then(|s| s.as_array()) else {
        return (0, 0);
    };
    let mut first_ms: i64 = 0;
    let mut last_ms: i64 = 0;
    for item in stream {
        let ts = parse_dsh_time_ms(item.get("time").or_else(|| item.get("time0")));
        if let Some(t) = ts {
            if first_ms == 0 || t < first_ms {
                first_ms = t;
            }
            if t > last_ms {
                last_ms = t;
            }
        }
    }
    (first_ms, last_ms)
}

fn read_usage_i64(usage: &Value, keys: &[&str]) -> i64 {
    for k in keys {
        if let Some(v) = usage.get(*k).and_then(|n| n.as_i64()) {
            return v.max(0);
        }
    }
    0
}

fn non_empty_str(val: Option<&Value>) -> Option<&str> {
    val.and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

impl NativeScanner {
    /// 7. 扫描 DeepSeek Harness 原生会话 (`~/.dsh/sessions/*/*/session.v*.jsonl.zstd`)
    pub(crate) fn scan_dsh_sessions(
        &mut self,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        let Some(home) = dirs::home_dir() else {
            return;
        };
        let sessions_root = home.join(".dsh").join("sessions");
        self.scan_dsh_sessions_in(
            &sessions_root,
            config,
            today_start,
            records,
            cursor_dirty,
            archive_dirty,
        );
    }

    pub(crate) fn scan_dsh_sessions_in(
        &mut self,
        sessions_root: &Path,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        if !sessions_root.is_dir() {
            return;
        }
        let mut seen = HashSet::new();
        for (path, fmt) in collect_dsh_targets(sessions_root) {
            let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if !seen.insert(canon) {
                continue;
            }
            self.scan_single_dsh_file(
                &path,
                fmt == DshFormat::Zstd,
                config,
                today_start,
                records,
                cursor_dirty,
                archive_dirty,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn scan_single_dsh_file(
        &mut self,
        path: &Path,
        is_zst: bool,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        let Ok(meta) = fs::metadata(path) else {
            return;
        };
        let mtime_sec = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let file_len = meta.len();

        let file_key = path.to_string_lossy().to_string();
        let had_cursor = self.state.cursors.contains_key(&file_key);
        let mut cursor = self.state.cursors.get(&file_key).cloned().unwrap_or_default();

        if cursor.last_byte_offset >= file_len && cursor.last_modified_sec == mtime_sec && had_cursor {
            return;
        }

        let mut read_start = if file_len < cursor.last_byte_offset {
            // 文件被截断/重写时从头扫描，保留 seq 与 msg_id 去重游标以防重复计入
            0
        } else {
            cursor.last_byte_offset
        };

        let Ok(mut file) = File::open(path) else {
            return;
        };

        let mut current_sid = if !cursor.last_session_id.is_empty() {
            cursor.last_session_id.clone()
        } else {
            fallback_sid_from_path(path)
        };
        let mut parent_sid = cursor.last_cwd.clone();
        let mut agent_kind = cursor.last_total_output;
        let mut last_seen_seq_plus_one = cursor.last_total_input;
        let mut last_msg_id = cursor.last_msg_id.clone();
        let mut current_model = cursor.last_model.clone();
        let mut current_effort = cursor.last_effort.clone();
        let mut step_start_ms = cursor.last_turn_start_ms;
        let mut current_offset = read_start;

        let mut process_line = |line: &str, frame_offset: u64, scanner: &mut Self| {
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                return;
            };
            let ev_type = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
            let data = v.get("data").unwrap_or(&Value::Null);

            match ev_type {
                "session" => {
                    if let Some(id) = non_empty_str(v.get("id")) {
                        current_sid = id.to_string();
                    }
                    if let Some(ps) = non_empty_str(v.get("parentSession")) {
                        parent_sid = ps.to_string();
                        agent_kind = AGENT_SUB;
                    } else if v.get("origin").and_then(|o| o.as_str()) == Some("subagent")
                        || v.get("delegationDepth").and_then(|d| d.as_i64()).unwrap_or(0) > 0
                    {
                        agent_kind = AGENT_SUB;
                    } else if agent_kind == 0 {
                        agent_kind = AGENT_MAIN;
                    }
                }
                "model/selection" | "request/context" => {
                    if let Some(m) = non_empty_str(data.get("model")) {
                        current_model = m.to_string();
                    }
                    if let Some(eff) = non_empty_str(
                        data.get("reasoningEffort").or_else(|| data.get("effort")),
                    ) {
                        current_effort = eff.to_string();
                    }
                }
                "request/header" => {
                    let cfg = data.get("header").and_then(|h| h.get("config"));
                    if let Some(c) = cfg {
                        if let Some(m) = non_empty_str(c.get("model")) {
                            current_model = m.to_string();
                        }
                        if let Some(eff) = non_empty_str(
                            c.get("reasoningEffort").or_else(|| c.get("effort")),
                        ) {
                            current_effort = eff.to_string();
                        }
                    }
                }
                "step/start" | "llm/retry-started" => {
                    if let Some(t) = parse_dsh_time_ms(v.get("time")) {
                        step_start_ms = t;
                    }
                }
                "assistant/message" => {
                    let seq_opt = v.get("seq").and_then(|n| n.as_i64());
                    if let Some(s) = seq_opt
                        && s >= 0
                        && s.saturating_add(1) <= last_seen_seq_plus_one
                    {
                        return;
                    }

                    let msg = data.get("message").unwrap_or(&Value::Null);
                    let msg_id = non_empty_str(msg.get("id")).unwrap_or("");
                    if !msg_id.is_empty() && msg_id == last_msg_id.as_str() {
                        return;
                    }

                    let Some(usage) = extract_dsh_usage(data) else {
                        return;
                    };

                    let inp = read_usage_i64(usage, &["inputTokens", "input_tokens"]);
                    let out = read_usage_i64(usage, &["outputTokens", "output_tokens"]);
                    let cr = read_usage_i64(usage, &["cacheReadTokens", "cache_read_tokens"]);
                    let cw = read_usage_i64(
                        usage,
                        &[
                            "cacheWriteTokens",
                            "cacheCreationTokens",
                            "cache_write_tokens",
                            "cache_creation_tokens",
                        ],
                    );
                    let tot = inp + out + cr + cw;
                    if tot <= 0 {
                        return;
                    }

                    let msg_src = msg.get("source").unwrap_or(&Value::Null);
                    let replay_model = msg_src
                        .get("replayState")
                        .and_then(|r| r.get("response"))
                        .and_then(|r| r.get("model"));
                    let resolved_model = non_empty_str(msg_src.get("model"))
                        .or_else(|| non_empty_str(replay_model))
                        .or_else(|| {
                            let m = current_model.trim();
                            if m.is_empty() { None } else { Some(m) }
                        })
                        .unwrap_or("unknown")
                        .to_string();
                    if resolved_model != "unknown" {
                        current_model = resolved_model.clone();
                    }

                    let effort = non_empty_str(
                        data.get("reasoningEffort")
                            .or_else(|| data.get("effort"))
                            .or_else(|| msg_src.get("reasoningEffort"))
                            .or_else(|| msg_src.get("effort")),
                    )
                    .map(|s| s.to_string())
                    .or_else(|| {
                        let e = current_effort.trim();
                        if e.is_empty() {
                            None
                        } else {
                            Some(e.to_string())
                        }
                    })
                    .unwrap_or_else(|| {
                        crate::stats::StatsEngine::extract_effort_from_model(&resolved_model)
                    });

                    let end_ms = parse_dsh_time_ms(v.get("time"))
                        .unwrap_or_else(|| (mtime_sec as i64).saturating_mul(1000));
                    let ts = end_ms / 1000;

                    let mut latency_ms =
                        Self::compute_native_latency_ms(step_start_ms, end_ms, out, 100);
                    if latency_ms == 0 {
                        let (stream_start_ms, stream_end_ms) = extract_stream_span_ms(data);
                        latency_ms = Self::compute_native_latency_ms(
                            stream_start_ms,
                            stream_end_ms,
                            out,
                            100,
                        );
                    }
                    step_start_ms = end_ms;

                    let price = config.get_model_price(&resolved_model);
                    let cost = price.cost(Usage {
                        input: inp,
                        output: out,
                        cache_read: cr,
                        cache_write: cw,
                    });

                    let own_sid = if current_sid.is_empty() {
                        fallback_sid_from_path(path)
                    } else {
                        current_sid.clone()
                    };
                    let suffix = if !msg_id.is_empty() {
                        msg_id.to_string()
                    } else if let Some(s) = seq_opt {
                        format!("{}_s{}", ts, s)
                    } else {
                        format!("{}_{}", ts, frame_offset)
                    };

                    let (request_id, effective_sid) = if agent_kind == AGENT_SUB {
                        let rec_sid = if !parent_sid.is_empty() {
                            parent_sid.clone()
                        } else {
                            own_sid.clone()
                        };
                        (
                            TokenRecord::make_subagent_request_id("dsh", &own_sid, &suffix),
                            rec_sid,
                        )
                    } else {
                        (format!("dsh_{}_{}", own_sid, suffix), own_sid)
                    };

                    scanner.push_record_or_archive(
                        TokenRecord {
                            request_id,
                            session_id: effective_sid,
                            app_type: "dsh".to_string(),
                            model: resolved_model,
                            reasoning_effort: effort,
                            input_tokens: inp,
                            output_tokens: out,
                            cache_read_tokens: cr,
                            cache_creation_tokens: cw,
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

                    if let Some(s) = seq_opt
                        && s >= 0
                    {
                        last_seen_seq_plus_one = last_seen_seq_plus_one.max(s.saturating_add(1));
                    }
                    if !msg_id.is_empty() {
                        last_msg_id = msg_id.to_string();
                    }
                }
                _ => {}
            }
        };

        if is_zst {
            if file.seek(SeekFrom::Start(read_start)).is_err() {
                return;
            }
            let mut tail = Vec::new();
            if file.read_to_end(&mut tail).is_err() {
                return;
            }

            // 若增量偏移处不是合法 zstd 帧头（说明文件被原地重写/重打包），回退从 0 全量重扫（靠 seq/msg_id 去重）
            if read_start > 0 && tail.len() >= 4 && tail[..4] != ZSTD_MAGIC {
                if file.seek(SeekFrom::Start(0)).is_err() {
                    return;
                }
                tail.clear();
                if file.read_to_end(&mut tail).is_err() {
                    return;
                }
                read_start = 0;
            }

            let mut pos: usize = 0;
            while pos < tail.len() {
                let slice = &tail[pos..];
                let Ok(dec) = zstd::stream::read::Decoder::with_buffer(Cursor::new(slice)) else {
                    break;
                };
                let mut dec = dec.single_frame();
                let mut frame_bytes = Vec::new();
                if dec.read_to_end(&mut frame_bytes).is_err() {
                    // 写入未完成的尾部截断帧：不推进游标，等待下次写入补齐
                    break;
                }
                let consumed = dec.finish().position() as usize;
                if consumed == 0 {
                    break;
                }
                if let Ok(text) = std::str::from_utf8(&frame_bytes) {
                    for line in text.lines() {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            process_line(trimmed, read_start + pos as u64, self);
                        }
                    }
                }
                pos += consumed;
            }
            current_offset = read_start + pos as u64;
        } else {
            if file.seek(SeekFrom::Start(read_start)).is_err() {
                return;
            }
            let mut reader = BufReader::new(file);
            let mut line = String::new();
            while let Ok(n) = reader.read_line(&mut line) {
                if n == 0 {
                    break;
                }
                if !line.ends_with('\n') {
                    // 半行写入未完成：不推进游标，等待换行符落盘
                    break;
                }
                current_offset += n as u64;
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    process_line(trimmed, current_offset, self);
                }
                line.clear();
            }
        }

        cursor.last_byte_offset = current_offset;
        cursor.last_modified_sec = mtime_sec;
        cursor.last_session_id = current_sid;
        cursor.last_cwd = parent_sid;
        cursor.last_total_output = agent_kind;
        cursor.last_total_input = last_seen_seq_plus_one;
        cursor.last_msg_id = last_msg_id;
        cursor.last_model = current_model;
        cursor.last_effort = current_effort;
        cursor.last_turn_start_ms = step_start_ms;
        self.upsert_cursor(file_key, cursor);
        *cursor_dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn encode_zstd_frame(lines: &[&str]) -> Vec<u8> {
        let mut raw = String::new();
        for l in lines {
            raw.push_str(l);
            raw.push('\n');
        }
        let mut out = Vec::new();
        {
            let mut enc = zstd::stream::write::Encoder::new(&mut out, 0).unwrap();
            enc.write_all(raw.as_bytes()).unwrap();
            enc.finish().unwrap();
        }
        out
    }

    #[test]
    fn test_dsh_multiframe_zstd_incremental_and_latency() {
        let base = std::env::temp_dir().join(format!(
            "ai_token_hud_dsh_inc_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let sess_dir = base.join("--D-Demo--").join("session-demo-1");
        fs::create_dir_all(&sess_dir).unwrap();
        let file_path = sess_dir.join("session.v4.jsonl.zstd");

        let now_ms = chrono::Local::now().timestamp_millis();
        let today_start = crate::history_cache::local_start_of_today();

        // 写入 2 个拼接 zstd 帧：帧 1 含 session/model/step_start，帧 2 含 assistant/message + 下一轮 step/start
        let frame1 = encode_zstd_frame(&[
            &format!(
                r#"{{"type":"session","version":4,"id":"session-demo-1","createdAt":{},"cwd":"D:\\Demo","delegationDepth":0}}"#,
                now_ms - 20_000
            ),
            &format!(
                r#"{{"type":"model/selection","seq":3,"time":{},"data":{{"provider":"once","model":"deepseek-v4.1-flash"}}}}"#,
                now_ms - 18_000
            ),
            &format!(
                r#"{{"type":"step/start","seq":7,"time":{},"data":{{"turn":1,"step":1}}}}"#,
                now_ms - 10_000
            ),
        ]);
        let frame2 = encode_zstd_frame(&[
            &format!(
                r#"{{"type":"assistant/message","seq":18,"time":{},"data":{{"turn":1,"step":1,"message":{{"id":"msg-1","role":"assistant","source":{{"kind":"model","provider":"once","model":"deepseek-v4.1-flash"}}}},"usage":{{"inputTokens":14146,"outputTokens":99,"totalTokens":14255,"cacheReadTokens":10}}}}}}"#,
                now_ms - 5_000
            ),
            &format!(
                r#"{{"type":"step/start","seq":20,"time":{},"data":{{"turn":1,"step":2}}}}"#,
                now_ms - 4_000
            ),
        ]);
        let mut initial = Vec::new();
        initial.extend_from_slice(&frame1);
        initial.extend_from_slice(&frame2);
        fs::write(&file_path, &initial).unwrap();

        let mut scanner = NativeScanner::new_ephemeral();
        let config = HudConfig::default();
        let mut records = Vec::new();
        let mut c_dirty = false;
        let mut a_dirty = false;

        scanner.scan_dsh_sessions_in(
            &base,
            &config,
            today_start,
            &mut records,
            &mut c_dirty,
            &mut a_dirty,
        );

        assert_eq!(records.len(), 1);
        assert!(c_dirty);
        assert!(a_dirty);
        let r1 = &records[0];
        assert_eq!(r1.app_type, "dsh");
        assert_eq!(r1.session_id, "session-demo-1");
        assert_eq!(r1.model, "deepseek-v4.1-flash");
        assert_eq!(r1.input_tokens, 14_146);
        assert_eq!(r1.output_tokens, 99);
        assert_eq!(r1.cache_read_tokens, 10);
        assert_eq!(r1.cache_creation_tokens, 0);
        assert_eq!(r1.total_tokens, 14_255);
        assert_eq!(r1.latency_ms, 5_000);
        assert!(!r1.is_subagent());
        let expected_cost = config.get_model_price("deepseek-v4.1-flash").cost(Usage {
            input: 14_146,
            output: 99,
            cache_read: 10,
            cache_write: 0,
        });
        assert!((r1.total_cost_usd - expected_cost).abs() < 1e-12);

        // 追加第 3 帧：验证增量扫描仅输出新消息且继承第 2 帧的 step/start 锚点
        let frame3 = encode_zstd_frame(&[&format!(
            r#"{{"type":"assistant/message","seq":25,"time":{},"data":{{"turn":1,"step":2,"message":{{"id":"msg-2","role":"assistant","source":{{"kind":"model","provider":"once","model":"deepseek-v4.1-flash"}}}},"usage":{{"inputTokens":3644,"outputTokens":166,"totalTokens":19180,"cacheReadTokens":15370}}}}}}"#,
            now_ms - 1_000
        )]);
        let mut appended = initial.clone();
        appended.extend_from_slice(&frame3);
        fs::write(&file_path, &appended).unwrap();

        let mut records2 = Vec::new();
        c_dirty = false;
        a_dirty = false;
        scanner.scan_dsh_sessions_in(
            &base,
            &config,
            today_start,
            &mut records2,
            &mut c_dirty,
            &mut a_dirty,
        );
        assert_eq!(records2.len(), 1);
        let r2 = &records2[0];
        assert_eq!(r2.input_tokens, 3_644);
        assert_eq!(r2.output_tokens, 166);
        assert_eq!(r2.cache_read_tokens, 15_370);
        assert_eq!(r2.latency_ms, 3_000);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_dsh_truncated_trailing_frame_recovers_without_dup() {
        let base = std::env::temp_dir().join(format!(
            "ai_token_hud_dsh_partial_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let sess_dir = base.join("--D-Demo--").join("session-part-1");
        fs::create_dir_all(&sess_dir).unwrap();
        let file_path = sess_dir.join("session.v4.jsonl.zstd");

        let now_ms = chrono::Local::now().timestamp_millis();
        let today_start = crate::history_cache::local_start_of_today();

        let frame1 = encode_zstd_frame(&[
            &format!(
                r#"{{"type":"session","version":4,"id":"session-part-1","createdAt":{},"cwd":"D:\\Demo"}}"#,
                now_ms - 15_000
            ),
            &format!(
                r#"{{"type":"step/start","seq":1,"time":{},"data":{{"turn":1,"step":1}}}}"#,
                now_ms - 10_000
            ),
            &format!(
                r#"{{"type":"assistant/message","seq":2,"time":{},"data":{{"message":{{"id":"m1","source":{{"model":"deepseek-v4.1-flash"}}}},"usage":{{"inputTokens":100,"outputTokens":50,"totalTokens":150}}}}}}"#,
                now_ms - 8_000
            ),
        ]);
        let frame2 = encode_zstd_frame(&[
            &format!(
                r#"{{"type":"step/start","seq":3,"time":{},"data":{{"turn":1,"step":2}}}}"#,
                now_ms - 6_000
            ),
            &format!(
                r#"{{"type":"assistant/message","seq":4,"time":{},"data":{{"message":{{"id":"m2","source":{{"model":"deepseek-v4.1-flash"}}}},"usage":{{"inputTokens":200,"outputTokens":60,"totalTokens":260}}}}}}"#,
                now_ms - 2_000
            ),
        ]);

        // 模拟第 2 帧写到一半被截断
        let half_len = frame2.len() / 2;
        let mut partial = frame1.clone();
        partial.extend_from_slice(&frame2[..half_len]);
        fs::write(&file_path, &partial).unwrap();

        let mut scanner = NativeScanner::new_ephemeral();
        let config = HudConfig::default();
        let mut records = Vec::new();
        let mut c_dirty = false;
        let mut a_dirty = false;
        scanner.scan_dsh_sessions_in(
            &base,
            &config,
            today_start,
            &mut records,
            &mut c_dirty,
            &mut a_dirty,
        );
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].input_tokens, 100);
        let saved_offset = scanner
            .state
            .cursors
            .get(&file_path.to_string_lossy().to_string())
            .unwrap()
            .last_byte_offset;
        assert_eq!(saved_offset, frame1.len() as u64);

        // 补齐第 2 帧
        let mut complete = frame1;
        complete.extend_from_slice(&frame2);
        fs::write(&file_path, &complete).unwrap();

        let mut records2 = Vec::new();
        scanner.scan_dsh_sessions_in(
            &base,
            &config,
            today_start,
            &mut records2,
            &mut c_dirty,
            &mut a_dirty,
        );
        assert_eq!(records2.len(), 1);
        assert_eq!(records2[0].input_tokens, 200);
        assert_eq!(records2[0].output_tokens, 60);
        assert_eq!(records2[0].latency_ms, 4_000);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_dsh_subagent_and_rewrite_dedup() {
        let base = std::env::temp_dir().join(format!(
            "ai_token_hud_dsh_sub_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let sess_dir = base.join("--D-Demo--").join("sub-uuid-99");
        fs::create_dir_all(&sess_dir).unwrap();
        let file_path = sess_dir.join("session.v3.jsonl.zstd");

        let now_ms = chrono::Local::now().timestamp_millis();
        let today_start = crate::history_cache::local_start_of_today();

        let frame1 = encode_zstd_frame(&[
            &format!(
                r#"{{"type":"session","version":3,"id":"sub-uuid-99","createdAt":{},"cwd":"D:\\Demo","parentSession":"session-parent-1","origin":"subagent","delegationDepth":1}}"#,
                now_ms - 10_000
            ),
            &format!(
                r#"{{"type":"assistant/message","seq":10,"time":{},"data":{{"message":{{"id":"sub-m1","source":{{"model":"deepseek-v4-pro"}}}},"usage":{{"inputTokens":500,"outputTokens":80,"cacheReadTokens":200,"totalTokens":780}}}}}}"#,
                now_ms - 5_000
            ),
        ]);
        fs::write(&file_path, &frame1).unwrap();

        let mut scanner = NativeScanner::new_ephemeral();
        let config = HudConfig::default();
        let mut records = Vec::new();
        let mut c_dirty = false;
        let mut a_dirty = false;
        scanner.scan_dsh_sessions_in(
            &base,
            &config,
            today_start,
            &mut records,
            &mut c_dirty,
            &mut a_dirty,
        );
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].session_id, "session-parent-1");
        assert!(records[0].is_subagent());
        assert_eq!(records[0].agent_chain_id(), "agent-sub-uuid-99");

        // 模拟原地重打包（新压缩流更短，但含旧消息 seq=10 + 新消息 seq=11）
        let repacked = encode_zstd_frame(&[
            &format!(
                r#"{{"type":"session","version":3,"id":"sub-uuid-99","createdAt":{},"cwd":"D:\\Demo","parentSession":"session-parent-1","origin":"subagent","delegationDepth":1}}"#,
                now_ms - 10_000
            ),
            &format!(
                r#"{{"type":"assistant/message","seq":10,"time":{},"data":{{"message":{{"id":"sub-m1","source":{{"model":"deepseek-v4-pro"}}}},"usage":{{"inputTokens":500,"outputTokens":80,"cacheReadTokens":200,"totalTokens":780}}}}}}"#,
                now_ms - 5_000
            ),
            &format!(
                r#"{{"type":"assistant/message","seq":11,"time":{},"data":{{"message":{{"id":"sub-m2","source":{{"model":"deepseek-v4-pro"}}}},"usage":{{"inputTokens":120,"outputTokens":40,"cacheReadTokens":0,"totalTokens":160}}}}}}"#,
                now_ms - 2_000
            ),
        ]);
        fs::write(&file_path, &repacked).unwrap();

        let mut records2 = Vec::new();
        scanner.scan_dsh_sessions_in(
            &base,
            &config,
            today_start,
            &mut records2,
            &mut c_dirty,
            &mut a_dirty,
        );
        assert_eq!(records2.len(), 1);
        assert_eq!(records2[0].input_tokens, 120);
        assert!(records2[0].is_subagent());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_dsh_real_local_sessions_smoke() {
        let Some(home) = dirs::home_dir() else {
            return;
        };
        let dsh_root = home.join(".dsh");
        let sessions_root = dsh_root.join("sessions");
        if !sessions_root.is_dir() {
            return;
        }

        let mut scanner = NativeScanner::new_ephemeral();
        let config = HudConfig::default();
        let today_start = crate::history_cache::local_start_of_today();
        let mut today_records = Vec::new();
        let mut c_dirty = false;
        let mut a_dirty = false;
        scanner.scan_dsh_sessions_in(
            &sessions_root,
            &config,
            today_start,
            &mut today_records,
            &mut c_dirty,
            &mut a_dirty,
        );

        let total_reqs: usize = scanner
            .daily_archive
            .entries
            .values()
            .filter(|e| e.app_type == "dsh")
            .map(|e| e.request_count)
            .sum();
        let total_tokens: i64 = scanner
            .daily_archive
            .entries
            .values()
            .filter(|e| e.app_type == "dsh")
            .map(|e| e.input_tokens + e.output_tokens + e.cache_read_tokens + e.cache_creation_tokens)
            .sum();

        let mut proj_map = std::collections::HashMap::new();
        crate::project_stats::index_dsh_dir(&dsh_root, &mut proj_map);

        println!(
            "Real ~/.dsh smoke: today_records={}, archived_reqs={}, archived_tokens={}, proj_sessions={}",
            today_records.len(),
            total_reqs,
            total_tokens,
            proj_map.len()
        );
        assert!(total_reqs > 0, "Expected non-zero requests when ~/.dsh/sessions has logs");
        assert!(total_tokens > 0);
        assert!(today_records.iter().all(|r| r.app_type == "dsh" && r.total_tokens > 0));
    }
}
