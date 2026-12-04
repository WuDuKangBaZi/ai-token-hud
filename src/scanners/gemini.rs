use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::collector::TokenRecord;
use crate::config::{HudConfig, Usage};
use crate::native_scanner::{FileCursor, NativeScanner};

/// `FileCursor::last_total_input` 在 Gemini 游标中复用为代理类型标记（0 = 未确定）
const AGENT_SUB: i64 = 1;
const AGENT_MAIN: i64 = 2;

struct GeminiTarget {
    path: PathBuf,
    in_subagent_dir: bool,
    dir_parent_sid: Option<String>,
    is_jsonl: bool,
}

fn collect_gemini_targets(tmp_dir: &Path) -> Vec<GeminiTarget> {
    let mut targets = Vec::new();
    let Ok(proj_dirs) = fs::read_dir(tmp_dir) else {
        return targets;
    };

    for proj in proj_dirs.flatten() {
        let chats_dir = proj.path().join("chats");
        if !chats_dir.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(&chats_dir) else {
            continue;
        };

        let mut jsonl_stems: HashSet<String> = HashSet::new();
        let mut json_candidates: Vec<PathBuf> = Vec::new();

        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                // 兼容 chats/<parentSessionId>/<subSession>.jsonl 子代理目录
                if let Ok(sub_entries) = fs::read_dir(&path) {
                    for sub in sub_entries.flatten() {
                        let sp = sub.path();
                        if sp.is_file()
                            && sp.extension().and_then(|e| e.to_str()) == Some("jsonl")
                        {
                            targets.push(GeminiTarget {
                                path: sp,
                                in_subagent_dir: true,
                                dir_parent_sid: Some(name.clone()),
                                is_jsonl: true,
                            });
                        }
                    }
                }
                continue;
            }
            if !path.is_file() {
                continue;
            }
            // 显式跳过 checkpoint-*.json 快照与 logs.json 审计日志
            if !name.starts_with("session-") {
                continue;
            }
            if name.ends_with(".jsonl") {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    jsonl_stems.insert(stem.to_string());
                }
                targets.push(GeminiTarget {
                    path,
                    in_subagent_dir: false,
                    dir_parent_sid: None,
                    is_jsonl: true,
                });
            } else if name.ends_with(".json") {
                json_candidates.push(path);
            }
        }

        // 若旧版 session-*.json 已迁移为同名 session-*.jsonl，只扫 .jsonl 避免双算
        for jp in json_candidates {
            let stem = jp.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if !jsonl_stems.contains(stem) {
                targets.push(GeminiTarget {
                    path: jp,
                    in_subagent_dir: false,
                    dir_parent_sid: None,
                    is_jsonl: false,
                });
            }
        }
    }
    targets
}

impl NativeScanner {
    /// 6. 扫描 Gemini CLI 原生会话 (`~/.gemini/tmp/<slug>/chats/session-*.jsonl` 及遗留 `.json`)
    pub(crate) fn scan_gemini_sessions(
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
        let tmp_dir = home.join(".gemini").join("tmp");
        if !tmp_dir.exists() {
            return;
        }

        for target in collect_gemini_targets(&tmp_dir) {
            self.scan_single_gemini_file(
                &target.path,
                target.is_jsonl,
                target.in_subagent_dir,
                target.dir_parent_sid.as_deref(),
                config,
                today_start,
                records,
                cursor_dirty,
                archive_dirty,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn scan_single_gemini_file(
        &mut self,
        path: &Path,
        is_jsonl: bool,
        in_subagent_dir: bool,
        dir_parent_sid: Option<&str>,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        if is_jsonl {
            self.scan_single_gemini_jsonl(
                path,
                in_subagent_dir,
                dir_parent_sid,
                config,
                today_start,
                records,
                cursor_dirty,
                archive_dirty,
            );
        } else {
            self.scan_single_gemini_json(
                path,
                in_subagent_dir,
                dir_parent_sid,
                config,
                today_start,
                records,
                cursor_dirty,
                archive_dirty,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_gemini_message(
        &mut self,
        v: &Value,
        session_id: &str,
        parent_sid: &str,
        is_subagent: bool,
        stem: &str,
        mtime_sec: u64,
        offset_or_idx: u64,
        last_user_ts_ms: &mut i64,
        last_msg_id: &mut String,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        archive_dirty: &mut bool,
    ) {
        let ts_ms = Self::parse_ts_ms(v.get("timestamp"));
        let msg_type = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if msg_type == "user" {
            if let Some(t) = ts_ms {
                *last_user_ts_ms = t;
            }
            return;
        }
        if msg_type != "gemini" && v.get("tokens").is_none() {
            return;
        }

        let Some(tokens) = v.get("tokens").filter(|t| t.is_object()) else {
            return;
        };
        let model = v
            .get("model")
            .and_then(|m| m.as_str())
            .map(str::trim)
            .unwrap_or("");
        if model.is_empty() {
            return;
        }

        let msg_id = v
            .get("id")
            .and_then(|s| s.as_str())
            .map(str::trim)
            .unwrap_or("");
        if !msg_id.is_empty() && msg_id == last_msg_id.as_str() {
            return;
        }

        let raw_in = tokens.get("input").and_then(|n| n.as_i64()).unwrap_or(0).max(0);
        let raw_out = tokens.get("output").and_then(|n| n.as_i64()).unwrap_or(0).max(0);
        let cached = tokens.get("cached").and_then(|n| n.as_i64()).unwrap_or(0).max(0);
        let thoughts = tokens.get("thoughts").and_then(|n| n.as_i64()).unwrap_or(0).max(0);
        let tool = tokens.get("tool").and_then(|n| n.as_i64()).unwrap_or(0).max(0);

        // 实机核实：Gemini `input` 已包含 `cached`，且 `total = input + output + thoughts + tool`
        let inp = raw_in.saturating_sub(cached) + tool;
        let out = raw_out + thoughts;
        let cr = cached;
        let tot = inp + out + cr;
        if tot <= 0 {
            return;
        }

        let end_ms = ts_ms.unwrap_or((mtime_sec as i64) * 1000);
        let ts = end_ms / 1000;
        let latency_ms = Self::compute_native_latency_ms(*last_user_ts_ms, end_ms, out, 100);
        *last_user_ts_ms = end_ms;

        let price = config.get_model_price(model);
        let cost = price.cost(Usage {
            input: inp,
            output: out,
            cache_read: cr,
            cache_write: 0,
        });

        let own_sid = if session_id.is_empty() { stem } else { session_id };
        let suffix = if !msg_id.is_empty() {
            msg_id.to_string()
        } else {
            format!("{}_{}", ts, offset_or_idx)
        };
        let (request_id, effective_sid) = if is_subagent {
            let rec_sid = if parent_sid.is_empty() {
                own_sid.to_string()
            } else {
                parent_sid.to_string()
            };
            (
                TokenRecord::make_subagent_request_id("gemini", own_sid, &suffix),
                rec_sid,
            )
        } else {
            (format!("gemini_{}_{}", own_sid, suffix), own_sid.to_string())
        };

        if !msg_id.is_empty() {
            *last_msg_id = msg_id.to_string();
        }

        self.push_record_or_archive(
            TokenRecord {
                request_id,
                session_id: effective_sid,
                app_type: "gemini".to_string(),
                model: model.to_string(),
                reasoning_effort: String::new(),
                input_tokens: inp,
                output_tokens: out,
                cache_read_tokens: cr,
                cache_creation_tokens: 0,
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

    #[allow(clippy::too_many_arguments)]
    fn scan_single_gemini_jsonl(
        &mut self,
        path: &Path,
        in_subagent_dir: bool,
        dir_parent_sid: Option<&str>,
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
        let mut cursor = self.state.cursors.get(&file_key).cloned().unwrap_or_default();

        if file_len == cursor.last_byte_offset && mtime_sec == cursor.last_modified_sec {
            return;
        }
        if file_len < cursor.last_byte_offset {
            cursor = FileCursor::default();
        }

        let Ok(file) = File::open(path) else {
            return;
        };
        let mut reader = BufReader::new(file);
        if reader.seek(SeekFrom::Start(cursor.last_byte_offset)).is_err() {
            return;
        }

        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("gemini")
            .to_string();
        if cursor.last_cwd.is_empty()
            && let Some(p) = dir_parent_sid
        {
            cursor.last_cwd = p.to_string();
        }

        let mut current_offset = cursor.last_byte_offset;
        let mut last_user_ts_ms = cursor.last_event_ts_ms;
        let mut last_msg_id = cursor.last_msg_id.clone();
        let mut session_id = cursor.last_session_id.clone();
        let mut parent_sid = cursor.last_cwd.clone();
        let mut agent_flag = cursor.last_total_input;
        let mut line = String::new();

        loop {
            let n = match reader.read_line(&mut line) {
                Ok(n) => n,
                Err(_) => break,
            };
            if n == 0 {
                break;
            }
            let line_end_offset = current_offset + n as u64;
            let trimmed = line.trim();
            if trimmed.is_empty() || !trimmed.ends_with('}') {
                if trimmed.is_empty() {
                    current_offset = line_end_offset;
                }
                line.clear();
                continue;
            }
            current_offset = line_end_offset;

            if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                // 跳过 $set / $patch（含 removeIds，已花 token 绝不扣减）
                if v.get("$set").is_some() || v.get("$patch").is_some() {
                    line.clear();
                    continue;
                }

                if let Some(sid) = v.get("sessionId").and_then(|s| s.as_str())
                    && !sid.trim().is_empty()
                {
                    session_id = sid.trim().to_string();
                }
                if let Some(psid) = v.get("parentSessionId").and_then(|s| s.as_str())
                    && !psid.trim().is_empty()
                {
                    parent_sid = psid.trim().to_string();
                }
                if let Some(kind) = v.get("kind").and_then(|k| k.as_str()) {
                    let k = kind.trim();
                    if k == "main" {
                        agent_flag = AGENT_MAIN;
                    } else if !k.is_empty() {
                        agent_flag = AGENT_SUB;
                    }
                }

                let is_subagent = match agent_flag {
                    AGENT_SUB => true,
                    AGENT_MAIN => false,
                    _ => in_subagent_dir,
                };

                self.emit_gemini_message(
                    &v,
                    &session_id,
                    &parent_sid,
                    is_subagent,
                    &stem,
                    mtime_sec,
                    current_offset,
                    &mut last_user_ts_ms,
                    &mut last_msg_id,
                    config,
                    today_start,
                    records,
                    archive_dirty,
                );
            }
            line.clear();
        }

        cursor.last_byte_offset = current_offset;
        cursor.last_modified_sec = mtime_sec;
        cursor.last_event_ts_ms = last_user_ts_ms;
        cursor.last_msg_id = last_msg_id;
        cursor.last_session_id = session_id;
        cursor.last_cwd = parent_sid;
        cursor.last_total_input = agent_flag;
        self.upsert_cursor(file_key, cursor);
        *cursor_dirty = true;
    }

    #[allow(clippy::too_many_arguments)]
    fn scan_single_gemini_json(
        &mut self,
        path: &Path,
        in_subagent_dir: bool,
        dir_parent_sid: Option<&str>,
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
        let mut cursor = self.state.cursors.get(&file_key).cloned().unwrap_or_default();

        if file_len == cursor.last_byte_offset && mtime_sec == cursor.last_modified_sec {
            return;
        }

        let Ok(raw) = fs::read_to_string(path) else {
            return;
        };
        let Ok(root) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let Some(messages) = root.get("messages").and_then(|m| m.as_array()) else {
            return;
        };

        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("gemini")
            .to_string();
        let session_id = root
            .get("sessionId")
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&stem)
            .to_string();
        let parent_sid = root
            .get("parentSessionId")
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(dir_parent_sid)
            .unwrap_or("")
            .to_string();
        let is_subagent = match root.get("kind").and_then(|k| k.as_str()).map(str::trim) {
            Some("main") => false,
            Some(k) if !k.is_empty() => true,
            _ => in_subagent_dir,
        };

        let prev_count = cursor.last_total_output.max(0) as usize;
        let start_idx = if messages.len() < prev_count {
            0
        } else {
            prev_count
        };

        let mut last_user_ts_ms = if start_idx == 0 {
            0
        } else {
            cursor.last_event_ts_ms
        };
        let mut last_msg_id = if start_idx == 0 {
            String::new()
        } else {
            cursor.last_msg_id.clone()
        };

        for (idx, msg) in messages.iter().enumerate().skip(start_idx) {
            self.emit_gemini_message(
                msg,
                &session_id,
                &parent_sid,
                is_subagent,
                &stem,
                mtime_sec,
                idx as u64,
                &mut last_user_ts_ms,
                &mut last_msg_id,
                config,
                today_start,
                records,
                archive_dirty,
            );
        }

        cursor.last_modified_sec = mtime_sec;
        cursor.last_byte_offset = file_len;
        cursor.last_total_output = messages.len() as i64;
        cursor.last_event_ts_ms = last_user_ts_ms;
        cursor.last_msg_id = last_msg_id;
        cursor.last_session_id = session_id;
        cursor.last_cwd = parent_sid;
        self.upsert_cursor(file_key, cursor);
        *cursor_dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_gemini_jsonl_tokens_patch_dedup_and_incremental() {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_gemini_jsonl_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let chats = dir.join("proj-a").join("chats");
        fs::create_dir_all(&chats).unwrap();
        let fpath = chats.join("session-2026-12-04T10-00-abcd1234.jsonl");

        let lines = concat!(
            r#"{"sessionId":"gem-sess-1","kind":"main","startTime":"2026-12-04T10:00:00Z"}"#, "\n",
            r#"{"id":"u1","type":"user","timestamp":"2026-12-04T10:00:01Z","content":"hi"}"#, "\n",
            r#"{"id":"g1","type":"gemini","timestamp":"2026-12-04T10:00:03Z","model":"gemini-4-neon","tokens":{"input":1000,"output":200,"cached":600,"thoughts":50,"tool":40,"total":1290}}"#, "\n",
            // 工具调用完成后的紧邻重复行（同一 id，相同 token）
            r#"{"id":"g1","type":"gemini","timestamp":"2026-12-04T10:00:03Z","model":"gemini-4-neon","tokens":{"input":1000,"output":200,"cached":600,"thoughts":50,"tool":40,"total":1290}}"#, "\n",
            // tokens: null 且无 model -> 跳过
            r#"{"id":"g2","type":"gemini","timestamp":"2026-12-04T10:00:04Z","tokens":null}"#, "\n",
            // $set / $patch (含 removeIds) -> 跳过，不能扣减 g1
            r#"{"$patch":{"updates":{},"removeIds":["g1"]}}"#, "\n",
            r#"{"$set":{"lastUpdated":"2026-12-04T10:00:05Z"}}"#, "\n"
        );
        fs::write(&fpath, lines).unwrap();

        let cfg = HudConfig::default();
        let mut scanner = NativeScanner::new_ephemeral();
        let mut recs = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_single_gemini_file(&fpath, true, false, None, &cfg, 0, &mut recs, &mut cd, &mut ad);

        assert_eq!(recs.len(), 1);
        let r = &recs[0];
        assert_eq!(r.app_type, "gemini");
        assert_eq!(r.session_id, "gem-sess-1");
        assert!(!r.is_subagent());
        // inp = 1000 - 600 + 40 = 440; out = 200 + 50 = 250; cached = 600; total = 1290
        assert_eq!(r.input_tokens, 440);
        assert_eq!(r.output_tokens, 250);
        assert_eq!(r.cache_read_tokens, 600);
        assert_eq!(r.total_tokens, 1290);
        assert_eq!(r.latency_ms, 2000);
        assert!(r.total_cost_usd > 0.0);

        // 追加跨轮重复 g1 + 新消息 g3，验证断点续读去重
        use std::io::Write;
        let mut f = fs::OpenOptions::new().append(true).open(&fpath).unwrap();
        writeln!(
            f,
            r#"{{"id":"g1","type":"gemini","timestamp":"2026-12-04T10:00:03Z","model":"gemini-4-neon","tokens":{{"input":1000,"output":200,"cached":600,"thoughts":50,"tool":40,"total":1290}}}}"#
        ).unwrap();
        writeln!(
            f,
            r#"{{"id":"g3","type":"gemini","timestamp":"2026-12-04T10:00:08Z","model":"gemini-4-neon","tokens":{{"input":500,"output":100,"cached":0,"thoughts":0,"tool":0,"total":600}}}}"#
        ).unwrap();

        let mut recs2 = Vec::new();
        scanner.scan_single_gemini_file(&fpath, true, false, None, &cfg, 0, &mut recs2, &mut cd, &mut ad);
        assert_eq!(recs2.len(), 1);
        assert_eq!(recs2[0].request_id, "gemini_gem-sess-1_g3");
        assert_eq!(recs2[0].total_tokens, 600);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_gemini_subagent_kind_precedence_and_legacy_json_filtering() {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_gemini_sub_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let chats = dir.join("proj-b").join("chats");
        let sub_dir = chats.join("parent-01");
        fs::create_dir_all(&sub_dir).unwrap();

        // 1) 首行显式 kind: "main" 的文件即使放在子目录，也应以首行 kind 为准
        let main_override = sub_dir.join("session-override.jsonl");
        fs::write(
            &main_override,
            concat!(
                r#"{"sessionId":"s-override","kind":"main"}"#, "\n",
                r#"{"id":"m1","type":"gemini","timestamp":"2026-12-04T11:00:02Z","model":"gemini-4-neon","tokens":{"input":100,"output":20,"cached":0,"thoughts":0,"tool":0,"total":120}}"#, "\n"
            ),
        ).unwrap();

        // 2) 真实子代理 (kind: "subagent")
        let sub_file = sub_dir.join("sub-01.jsonl");
        fs::write(
            &sub_file,
            concat!(
                r#"{"sessionId":"sub_01","parentSessionId":"parent-01","kind":"subagent"}"#, "\n",
                r#"{"id":"m2","type":"gemini","timestamp":"2026-12-04T11:00:05Z","model":"gemini-4-neon","tokens":{"input":300,"output":40,"cached":100,"thoughts":10,"tool":0,"total":350}}"#, "\n"
            ),
        ).unwrap();

        // 3) 应跳过的 checkpoint-*.json、logs.json、已迁移的同名 session-1.json，以及独立的遗留 session-legacy.json
        fs::write(chats.join("checkpoint-save1.json"), r#"{"messages":[]}"#).unwrap();
        fs::write(dir.join("proj-b").join("logs.json"), r#"[]"#).unwrap();
        fs::write(chats.join("session-1.jsonl"), r#"{"sessionId":"s1","kind":"main"}"#).unwrap();
        fs::write(chats.join("session-1.json"), r#"{"sessionId":"s1","messages":[]}"#).unwrap();
        let legacy_path = chats.join("session-legacy.json");
        fs::write(
            &legacy_path,
            r#"{
                "sessionId": "legacy-1",
                "messages": [
                    {"id":"u1","type":"user","timestamp":"2026-12-04T09:00:00Z"},
                    {"id":"g1","type":"gemini","timestamp":"2026-12-04T09:00:02Z","model":"gemini-4-neon","tokens":{"input":200,"output":50,"cached":50,"thoughts":0,"tool":0,"total":250}}
                ]
            }"#,
        ).unwrap();

        let targets = collect_gemini_targets(&dir);
        let names: Vec<String> = targets
            .iter()
            .map(|t| t.path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert!(names.contains(&"session-1.jsonl".to_string()));
        assert!(!names.contains(&"session-1.json".to_string()));
        assert!(names.contains(&"session-legacy.json".to_string()));
        assert!(!names.contains(&"checkpoint-save1.json".to_string()));
        assert!(!names.contains(&"logs.json".to_string()));

        let cfg = HudConfig::default();
        let mut scanner = NativeScanner::new_ephemeral();
        let mut recs = Vec::new();
        let mut cd = false;
        let mut ad = false;
        for t in &targets {
            scanner.scan_single_gemini_file(
                &t.path,
                t.is_jsonl,
                t.in_subagent_dir,
                t.dir_parent_sid.as_deref(),
                &cfg,
                0,
                &mut recs,
                &mut cd,
                &mut ad,
            );
        }
        assert_eq!(recs.len(), 3);
        let r_override = recs.iter().find(|r| r.session_id == "s-override").unwrap();
        assert!(!r_override.is_subagent(), "kind='main' must override subagent directory");

        let r_sub = recs.iter().find(|r| r.is_subagent()).unwrap();
        assert_eq!(r_sub.session_id, "parent-01");
        assert_eq!(r_sub.agent_chain_id(), "agent-sub-01");

        let r_leg = recs.iter().find(|r| r.session_id == "legacy-1").unwrap();
        assert_eq!(r_leg.input_tokens, 150);
        assert_eq!(r_leg.cache_read_tokens, 50);

        // 遗留 JSON 追加消息后再扫不重复
        fs::write(
            &legacy_path,
            r#"{
                "sessionId": "legacy-1",
                "messages": [
                    {"id":"u1","type":"user","timestamp":"2026-12-04T09:00:00Z"},
                    {"id":"g1","type":"gemini","timestamp":"2026-12-04T09:00:02Z","model":"gemini-4-neon","tokens":{"input":200,"output":50,"cached":50,"thoughts":0,"tool":0,"total":250}},
                    {"id":"g2","type":"gemini","timestamp":"2026-12-04T09:00:05Z","model":"gemini-4-neon","tokens":{"input":100,"output":30,"cached":0,"thoughts":0,"tool":0,"total":130}}
                ]
            }"#,
        ).unwrap();
        let mut recs2 = Vec::new();
        scanner.scan_single_gemini_file(&legacy_path, false, false, None, &cfg, 0, &mut recs2, &mut cd, &mut ad);
        assert_eq!(recs2.len(), 1);
        assert_eq!(recs2[0].request_id, "gemini_legacy-1_g2");

        let _ = fs::remove_dir_all(&dir);
    }
}
