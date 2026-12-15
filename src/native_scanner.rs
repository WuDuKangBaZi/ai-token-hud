use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use chrono::{DateTime, Local, TimeZone};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cache_db::NativeCacheDb;
use crate::collector::TokenRecord;
use crate::config::{HudConfig, Usage};

pub(crate) const NATIVE_SCAN_REV: u32 = 6;
const NATIVE_FLUSH_INTERVAL_SECS: u64 = 10;

/// 单个会话文件的增量解析游标 (支持字节偏移断点续读与累计字段精确求差)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileCursor {
    #[serde(default)]
    pub last_modified_sec: u64,
    #[serde(default)]
    pub last_byte_offset: u64,
    #[serde(default)]
    pub last_model: String,
    #[serde(default)]
    pub last_effort: String,
    #[serde(default)]
    pub last_cwd: String,
    #[serde(default)]
    pub last_session_id: String,
    #[serde(default)]
    pub last_total_input: i64,
    #[serde(default)]
    pub last_total_output: i64,
    #[serde(default)]
    pub last_total_cache_read: i64,
    #[serde(default)]
    pub last_total_cache_write: i64,
    #[serde(default)]
    pub last_event_ts_ms: i64,
    #[serde(default)]
    pub last_msg_id: String,
    #[serde(default)]
    pub last_turn_start_ms: i64,
    #[serde(default)]
    pub last_agent_done_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NativeScanState {
    #[serde(default)]
    pub rev: u32,
    #[serde(default)]
    pub cursors: HashMap<String, FileCursor>,
}

/// 原生模式每日聚合归档条目 (为无 CC Switch 用户提供完整的日历热力与多周期历史)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NativeDailyEntry {
    pub date: String,
    pub app_type: String,
    pub model: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub request_count: usize,
}

/// 原生模式按日期+工具+会话+模型粒度的归档条目 (支持跨天项目与会话消耗排行榜)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NativeSessionDayEntry {
    pub date: String,
    pub app_type: String,
    pub session_id: String,
    pub model: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub request_count: usize,
    #[serde(default)]
    pub last_ts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NativeDailyArchive {
    #[serde(default)]
    pub entries: HashMap<String, NativeDailyEntry>,
    #[serde(default)]
    pub session_days: HashMap<String, NativeSessionDayEntry>,
}

impl NativeDailyArchive {
    pub fn path() -> PathBuf {
        HudConfig::app_dir().join("native_daily.json")
    }

    pub fn load_from_path(p: &Path) -> Self {
        if p.exists() {
            if let Ok(content) = fs::read_to_string(p) {
                if let Ok(archive) = serde_json::from_str::<Self>(&content) {
                    return archive;
                }
            }
        }
        Self::default()
    }

    pub fn load() -> Self {
        if cfg!(test) {
            return Self::default();
        }
        Self::load_from_path(&Self::path())
    }

    #[allow(dead_code)]
    pub fn save(&self) {
        if cfg!(test) {
            return;
        }
        let p = Self::path();
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(content) = serde_json::to_string(self) {
            let _ = fs::write(p, content);
        }
    }

    pub fn add_record(&mut self, rec: &TokenRecord) -> (String, String) {
        let date = Local
            .timestamp_opt(rec.created_at, 0)
            .single()
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "1970-01-01".to_string());
        let key = format!("{}|{}|{}", date, rec.app_type, rec.model);
        let entry = self.entries.entry(key.clone()).or_insert_with(|| NativeDailyEntry {
            date: date.clone(),
            app_type: rec.app_type.clone(),
            model: rec.model.clone(),
            ..Default::default()
        });
        entry.input_tokens += rec.input_tokens;
        entry.output_tokens += rec.output_tokens;
        entry.cache_read_tokens += rec.cache_read_tokens;
        entry.cache_creation_tokens += rec.cache_creation_tokens;
        entry.request_count += 1;

        let sess_key = format!("{}|{}|{}|{}", date, rec.app_type, rec.session_id, rec.model);
        let s_entry = self.session_days.entry(sess_key.clone()).or_insert_with(|| NativeSessionDayEntry {
            date,
            app_type: rec.app_type.clone(),
            session_id: rec.session_id.clone(),
            model: rec.model.clone(),
            ..Default::default()
        });
        s_entry.input_tokens += rec.input_tokens;
        s_entry.output_tokens += rec.output_tokens;
        s_entry.cache_read_tokens += rec.cache_read_tokens;
        s_entry.cache_creation_tokens += rec.cache_creation_tokens;
        s_entry.request_count += 1;
        s_entry.last_ts = s_entry.last_ts.max(rec.created_at);
        (key, sess_key)
    }
}

/// 今日已扫描原生记录缓存 (防止应用重启或切换模式后游标在 EOF 导致今日会话数据丢失)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NativeTodayCache {
    #[serde(default)]
    pub today_start: i64,
    #[serde(default)]
    pub records: Vec<TokenRecord>,
}

impl NativeTodayCache {
    #[allow(dead_code)]
    pub fn path() -> PathBuf {
        HudConfig::app_dir().join("native_today.json")
    }

    pub fn load_from_path(p: &Path) -> Self {
        if p.exists() {
            if let Ok(content) = fs::read_to_string(p) {
                if let Ok(cache) = serde_json::from_str::<Self>(&content) {
                    return cache;
                }
            }
        }
        Self::default()
    }

    #[allow(dead_code)]
    pub fn load() -> Self {
        if cfg!(test) {
            return Self::default();
        }
        Self::load_from_path(&Self::path())
    }

    #[allow(dead_code)]
    pub fn save(&self) {
        if cfg!(test) {
            return;
        }
        let p = Self::path();
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(content) = serde_json::to_string(self) {
            let _ = fs::write(p, content);
        }
    }
}

pub struct NativeScanner {
    pub state: NativeScanState,
    pub daily_archive: NativeDailyArchive,
    pub today_cache: NativeTodayCache,
    #[allow(dead_code)]
    pub cache_file: PathBuf,
    cache_db: Option<NativeCacheDb>,
    pub(crate) dirty_cursor_keys: HashSet<String>,
    pub(crate) deleted_cursor_keys: HashSet<String>,
    dirty_daily_keys: HashSet<String>,
    dirty_session_day_keys: HashSet<String>,
    pending_today_records: Vec<TokenRecord>,
    today_pruned_before: Option<i64>,
    needs_full_replace: bool,
    pub(crate) cursors_dirty: bool,
    pub(crate) archive_dirty: bool,
    pub(crate) today_dirty: bool,
    pub(crate) historical_archive_dirty: bool,
    last_flush: Option<Instant>,
}

impl Default for NativeScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeScanner {
    pub fn db_path() -> PathBuf {
        HudConfig::app_dir().join("native_cache.db")
    }

    /// 创建纯内存临时扫描器（不打开 SQLite，用于测试与后台全量重新扫描线程）
    pub fn new_ephemeral() -> Self {
        Self {
            state: NativeScanState {
                rev: NATIVE_SCAN_REV,
                cursors: HashMap::new(),
            },
            daily_archive: NativeDailyArchive::default(),
            today_cache: NativeTodayCache::default(),
            cache_file: Self::db_path(),
            cache_db: None,
            dirty_cursor_keys: HashSet::new(),
            deleted_cursor_keys: HashSet::new(),
            dirty_daily_keys: HashSet::new(),
            dirty_session_day_keys: HashSet::new(),
            pending_today_records: Vec::new(),
            today_pruned_before: None,
            needs_full_replace: false,
            cursors_dirty: false,
            archive_dirty: false,
            today_dirty: false,
            historical_archive_dirty: false,
            last_flush: None,
        }
    }

    pub fn new() -> Self {
        if cfg!(test) {
            return Self::new_ephemeral();
        }

        let app_dir = HudConfig::app_dir();
        let db_path = Self::db_path();
        let mut cache_db = NativeCacheDb::open(&db_path).ok();
        let (mut state, daily_archive, today_cache) = if let Some(ref mut db) = cache_db {
            match db.get_scan_rev() {
                Some(rev) if rev == NATIVE_SCAN_REV => db.load_all().unwrap_or_else(|_| {
                    (
                        NativeScanState {
                            rev: NATIVE_SCAN_REV,
                            cursors: HashMap::new(),
                        },
                        NativeDailyArchive::default(),
                        NativeTodayCache::default(),
                    )
                }),
                None => {
                    if let Some(migrated) = db.migrate_legacy_json_in_dir(&app_dir, NATIVE_SCAN_REV) {
                        migrated
                    } else {
                        let empty_state = NativeScanState {
                            rev: NATIVE_SCAN_REV,
                            cursors: HashMap::new(),
                        };
                        let empty_arch = NativeDailyArchive::default();
                        let empty_today = NativeTodayCache::default();
                        let _ = db.replace_all(&empty_state, &empty_arch, &empty_today);
                        (empty_state, empty_arch, empty_today)
                    }
                }
                Some(_) => {
                    let empty_state = NativeScanState {
                        rev: NATIVE_SCAN_REV,
                        cursors: HashMap::new(),
                    };
                    let empty_arch = NativeDailyArchive::default();
                    let empty_today = NativeTodayCache::default();
                    let _ = db.replace_all(&empty_state, &empty_arch, &empty_today);
                    (empty_state, empty_arch, empty_today)
                }
            }
        } else {
            (
                NativeScanState {
                    rev: NATIVE_SCAN_REV,
                    cursors: HashMap::new(),
                },
                NativeDailyArchive::default(),
                NativeTodayCache::default(),
            )
        };

        let stale_cursors: Vec<String> = state
            .cursors
            .keys()
            .filter(|p| !Self::cursor_key_exists(p))
            .cloned()
            .collect();
        if !stale_cursors.is_empty() {
            for p in &stale_cursors {
                state.cursors.remove(p);
            }
            if let Some(ref mut db) = cache_db {
                let _ = db.delete_cursors(&stale_cursors);
            }
        }

        Self {
            state,
            daily_archive,
            today_cache,
            cache_file: db_path,
            cache_db,
            dirty_cursor_keys: HashSet::new(),
            deleted_cursor_keys: HashSet::new(),
            dirty_daily_keys: HashSet::new(),
            dirty_session_day_keys: HashSet::new(),
            pending_today_records: Vec::new(),
            today_pruned_before: None,
            needs_full_replace: false,
            cursors_dirty: false,
            archive_dirty: false,
            today_dirty: false,
            historical_archive_dirty: false,
            last_flush: None,
        }
    }

    pub fn take_historical_archive_dirty(&mut self) -> bool {
        std::mem::replace(&mut self.historical_archive_dirty, false)
    }

    pub fn load_daily_archive() -> NativeDailyArchive {
        if cfg!(test) {
            return NativeDailyArchive::default();
        }
        NativeCacheDb::load_daily_archive_readonly(&Self::db_path())
            .unwrap_or_else(NativeDailyArchive::load)
    }

    pub fn cached_today_records(&self, today_start: i64) -> Vec<TokenRecord> {
        self.today_cache
            .records
            .iter()
            .filter(|r| r.created_at >= today_start)
            .cloned()
            .collect()
    }

    pub fn prune_today_cache(&mut self, today_start: i64) {
        let before = self.today_cache.records.len();
        self.today_cache.records.retain(|r| r.created_at >= today_start);
        self.pending_today_records.retain(|r| r.created_at >= today_start);
        if self.today_cache.today_start != today_start || self.today_cache.records.len() != before {
            self.today_cache.today_start = today_start;
            self.today_pruned_before = Some(
                self.today_pruned_before
                    .map_or(today_start, |prev| prev.max(today_start)),
            );
            self.today_dirty = true;
            self.flush_if_dirty();
        }
    }

    pub(crate) const OPENCODE_SESSION_CURSOR_SEP: &str = "#opencode-session:";

    pub(crate) fn cursor_key_exists(key: &str) -> bool {
        if Path::new(key).exists() {
            return true;
        }
        if let Some((base, _)) = key.rsplit_once(Self::OPENCODE_SESSION_CURSOR_SEP) {
            return Path::new(base).exists();
        }
        false
    }

    pub(crate) fn upsert_cursor(&mut self, key: String, cursor: FileCursor) {
        self.deleted_cursor_keys.remove(&key);
        self.dirty_cursor_keys.insert(key.clone());
        self.state.cursors.insert(key, cursor);
    }

    pub(crate) fn remove_cursor(&mut self, key: &str) -> bool {
        if self.state.cursors.remove(key).is_some() {
            self.dirty_cursor_keys.remove(key);
            self.deleted_cursor_keys.insert(key.to_string());
            true
        } else {
            false
        }
    }

    pub fn has_pending_writes(&self) -> bool {
        self.needs_full_replace
            || self.cursors_dirty
            || self.archive_dirty
            || self.today_dirty
            || !self.dirty_cursor_keys.is_empty()
            || !self.deleted_cursor_keys.is_empty()
            || !self.dirty_daily_keys.is_empty()
            || !self.dirty_session_day_keys.is_empty()
            || !self.pending_today_records.is_empty()
            || self.today_pruned_before.is_some()
    }

    /// 仅按脏键 O(1) 增量点写 SQLite（或全量替换），避免无谓整包覆写
    pub fn flush_if_dirty(&mut self) {
        if !self.has_pending_writes() {
            return;
        }
        if self.today_dirty || !self.pending_today_records.is_empty() {
            self.today_cache.records.sort_by_key(|r| r.created_at);
        }
        if !cfg!(test) {
            if let Some(ref mut db) = self.cache_db {
                if self.needs_full_replace {
                    let _ = db.replace_all(&self.state, &self.daily_archive, &self.today_cache);
                } else {
                    let _ = db.apply_delta(
                        &self.state.cursors,
                        &self.dirty_cursor_keys,
                        &self.daily_archive,
                        &self.dirty_daily_keys,
                        &self.dirty_session_day_keys,
                        self.today_cache.today_start,
                        self.today_pruned_before,
                        &self.pending_today_records,
                    );
                    if !self.deleted_cursor_keys.is_empty() {
                        let deleted: Vec<String> = self.deleted_cursor_keys.iter().cloned().collect();
                        let _ = db.delete_cursors(&deleted);
                    }
                }
            }
        }
        self.dirty_cursor_keys.clear();
        self.deleted_cursor_keys.clear();
        self.dirty_daily_keys.clear();
        self.dirty_session_day_keys.clear();
        self.pending_today_records.clear();
        self.today_pruned_before = None;
        self.needs_full_replace = false;
        self.cursors_dirty = false;
        self.archive_dirty = false;
        self.today_dirty = false;
        self.last_flush = Some(Instant::now());
    }

    /// 节流刷盘：首次启动立即落盘，此后每 10 秒合并落盘一次
    pub fn flush_if_due(&mut self) {
        if !self.has_pending_writes() {
            return;
        }
        let due = match self.last_flush {
            None => true,
            Some(t) => t.elapsed().as_secs() >= NATIVE_FLUSH_INTERVAL_SECS,
        };
        if due {
            self.flush_if_dirty();
        }
    }

    /// 用全量重新扫描的结果原子替换当前内存状态并全量落盘至 SQLite
    pub fn apply_full_rescan(
        &mut self,
        state: NativeScanState,
        daily_archive: NativeDailyArchive,
        mut today_cache: NativeTodayCache,
    ) {
        today_cache.records.sort_by_key(|r| r.created_at);
        self.state = state;
        self.daily_archive = daily_archive;
        self.today_cache = today_cache;
        self.dirty_cursor_keys.clear();
        self.deleted_cursor_keys.clear();
        self.dirty_daily_keys.clear();
        self.dirty_session_day_keys.clear();
        self.pending_today_records.clear();
        self.today_pruned_before = None;
        self.needs_full_replace = true;
        self.flush_if_dirty();
    }

    /// 优雅退出：落盘所有脏变更并执行被动 WAL checkpoint
    pub fn shutdown(&mut self) {
        self.flush_if_dirty();
        if !cfg!(test) {
            if let Some(ref db) = self.cache_db {
                db.checkpoint_passive();
            }
        }
    }

    #[allow(dead_code)]
    pub fn prune_missing_cursors(&mut self) -> usize {
        let stale: Vec<String> = self
            .state
            .cursors
            .keys()
            .filter(|p| !Self::cursor_key_exists(p))
            .cloned()
            .collect();
        let count = stale.len();
        if count > 0 {
            for p in &stale {
                self.state.cursors.remove(p);
                self.dirty_cursor_keys.remove(p);
            }
            if !cfg!(test) {
                if let Some(ref mut db) = self.cache_db {
                    let _ = db.delete_cursors(&stale);
                }
            }
        }
        count
    }

    /// 扫描所有支持的本地原生会话日志并生成今日增量 TokenRecord，同时把所有已扫描记录归档到 NativeDailyArchive
    pub fn scan_incremental(&mut self, config: &HudConfig, today_start: i64) -> Vec<TokenRecord> {
        let mut records = Vec::new();
        let mut cursor_dirty = false;
        let mut archive_dirty = false;

        self.scan_claude_sessions(config, today_start, &mut records, &mut cursor_dirty, &mut archive_dirty);
        self.scan_antigravity_sessions(config, today_start, &mut records, &mut cursor_dirty, &mut archive_dirty);
        self.scan_codex_sessions(config, today_start, &mut records, &mut cursor_dirty, &mut archive_dirty);
        self.scan_copilot_sessions(config, today_start, &mut records, &mut cursor_dirty, &mut archive_dirty);
        self.scan_opencode_sessions(config, today_start, &mut records, &mut cursor_dirty, &mut archive_dirty);
        self.scan_gemini_sessions(config, today_start, &mut records, &mut cursor_dirty, &mut archive_dirty);
        self.scan_dsh_sessions(config, today_start, &mut records, &mut cursor_dirty, &mut archive_dirty);

        self.cursors_dirty |= cursor_dirty;
        self.archive_dirty |= archive_dirty;
        if !records.is_empty() && today_start > 0 {
            self.today_dirty = true;
            self.today_cache.records.sort_by_key(|r| r.created_at);
        }
        self.flush_if_due();

        records.sort_by_key(|r| r.created_at);
        records
    }

    pub(crate) fn compute_native_latency_ms(start_ms: i64, end_ms: i64, output_tokens: i64, min_ms: i64) -> i64 {
        if start_ms <= 0 || end_ms <= start_ms {
            return 0;
        }
        let delta = end_ms - start_ms;
        if delta < min_ms || delta > 600_000 {
            return 0;
        }
        if output_tokens > 0 && (output_tokens as f64 / (delta as f64 / 1000.0)) > 500.0 {
            return 0;
        }
        delta
    }

    pub(crate) fn parse_ts_ms(val: Option<&Value>) -> Option<i64> {
        val.and_then(|v| v.as_str())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.timestamp_millis())
    }

    pub(crate) fn push_record_or_archive(
        &mut self,
        rec: TokenRecord,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        archive_dirty: &mut bool,
    ) {
        // 统一归档到 NativeDailyArchive (下游所有消费者按 date < today_str 过滤，跨日零点不会丢失前一天数据)
        let (daily_key, sess_key) = self.daily_archive.add_record(&rec);
        self.dirty_daily_keys.insert(daily_key);
        self.dirty_session_day_keys.insert(sess_key);
        *archive_dirty = true;
        if today_start > 0 && rec.created_at < today_start {
            self.historical_archive_dirty = true;
        }

        if today_start <= 0 || rec.created_at >= today_start {
            if today_start > 0 {
                if self.today_cache.today_start != today_start {
                    self.today_cache.today_start = today_start;
                    self.today_cache.records.retain(|r| r.created_at >= today_start);
                    self.pending_today_records.retain(|r| r.created_at >= today_start);
                    self.today_pruned_before = Some(
                        self.today_pruned_before
                            .map_or(today_start, |prev| prev.max(today_start)),
                    );
                }
                self.today_cache.records.push(rec.clone());
                self.pending_today_records.push(rec.clone());
            }
            records.push(rec);
        }
    }

    /// 1. 扫描 Claude Code 原生会话 (~/.claude/projects/*/*.jsonl 与 <sid>/subagents/*.jsonl)
    fn scan_claude_sessions(
        &mut self,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        let Some(home) = dirs::home_dir() else { return; };
        let claude_projects = home.join(".claude").join("projects");
        if !claude_projects.exists() {
            return;
        }

        let Ok(projects) = fs::read_dir(&claude_projects) else { return; };
        for proj in projects.flatten() {
            let proj_path = proj.path();
            if !proj_path.is_dir() {
                continue;
            }
            let Ok(session_files) = fs::read_dir(&proj_path) else { continue; };
            for s_entry in session_files.flatten() {
                let file_path = s_entry.path();
                if file_path.is_dir() {
                    let sub_dir = file_path.join("subagents");
                    if sub_dir.is_dir() {
                        if let Ok(sub_files) = fs::read_dir(&sub_dir) {
                            for sub in sub_files.flatten() {
                                self.scan_single_claude_file(
                                    &sub.path(),
                                    config,
                                    today_start,
                                    records,
                                    cursor_dirty,
                                    archive_dirty,
                                );
                            }
                        }
                    }
                } else {
                    self.scan_single_claude_file(&file_path, config, today_start, records, cursor_dirty, archive_dirty);
                }
            }
        }
    }

    pub fn scan_single_claude_file(
        &mut self,
        file_path: &Path,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        if file_path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            return;
        }
        let Ok(meta) = file_path.metadata() else { return; };
        let mtime_sec = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let file_key = file_path.to_string_lossy().to_string();
        let mut cursor = self.state.cursors.get(&file_key).cloned().unwrap_or_default();

        if cursor.last_byte_offset >= meta.len() && cursor.last_modified_sec == mtime_sec {
            return;
        }
        if meta.len() < cursor.last_byte_offset {
            cursor.last_byte_offset = 0;
            cursor.last_event_ts_ms = 0;
            cursor.last_msg_id.clear();
        }

        let Ok(mut file) = File::open(file_path) else { return; };
        if file.seek(SeekFrom::Start(cursor.last_byte_offset)).is_err() {
            return;
        }

        let stem_sid = file_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();

        struct ClaudePending {
            msg_id: String,
            sid: String,
            model: String,
            effort: String,
            inp: i64,
            out: i64,
            cr: i64,
            cw: i64,
            req_start_ms: i64,
            end_ts_ms: i64,
            offset: u64,
            cache_ttl_secs: Option<i64>,
        }

        let mut pending: Vec<ClaudePending> = Vec::new();
        let mut reader = BufReader::new(file);
        let mut line = String::new();
        let mut current_offset = cursor.last_byte_offset;
        let mut request_start_ms = cursor.last_event_ts_ms;
        let mut last_flushed_msg_id = cursor.last_msg_id.clone();

        while let Ok(bytes_read) = reader.read_line(&mut line) {
            if bytes_read == 0 {
                break;
            }
            current_offset += bytes_read as u64;

            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                let ts_opt = Self::parse_ts_ms(v.get("timestamp"));
                if let Some(cwd) = v.get("cwd").and_then(|c| c.as_str()) {
                    cursor.last_cwd = cwd.to_string();
                }

                let row_type = v.get("type").and_then(|s| s.as_str()).unwrap_or("");
                if row_type == "api-request" || row_type == "user" {
                    if let Some(ts_ms) = ts_opt {
                        request_start_ms = ts_ms;
                    }
                } else if row_type == "assistant" {
                    if let Some(msg) = v.get("message") {
                        let msg_id = msg.get("id").and_then(|s| s.as_str()).unwrap_or("").to_string();
                        if !msg_id.is_empty() && msg_id == last_flushed_msg_id {
                            line.clear();
                            continue;
                        }
                        let model = msg
                            .get("model")
                            .and_then(|m| m.as_str())
                            .unwrap_or("claude-opus-5-5")
                            .to_string();
                        let effort = v
                            .get("perTurnEffort")
                            .or_else(|| v.get("effort"))
                            .or_else(|| msg.get("effort"))
                            .and_then(|s| s.as_str())
                            .map(crate::stats::StatsEngine::normalize_effort)
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| crate::stats::StatsEngine::extract_effort_from_model(&model));
                        if let Some(u) = msg.get("usage") {
                            let inp = u.get("input_tokens").and_then(|n| n.as_i64()).unwrap_or(0);
                            let out = u.get("output_tokens").and_then(|n| n.as_i64()).unwrap_or(0);
                            let cr = u.get("cache_read_input_tokens").and_then(|n| n.as_i64()).unwrap_or(0);
                            let cw = u.get("cache_creation_input_tokens").and_then(|n| n.as_i64()).unwrap_or(0);
                            let cache_ttl_secs = u.get("cache_creation").and_then(|cc| {
                                let t1h = cc.get("ephemeral_1h_input_tokens").and_then(|n| n.as_i64()).unwrap_or(0);
                                let t5m = cc.get("ephemeral_5m_input_tokens").and_then(|n| n.as_i64()).unwrap_or(0);
                                if t1h > 0 {
                                    Some(3600)
                                } else if t5m > 0 {
                                    Some(300)
                                } else {
                                    None
                                }
                            });
                            if inp + out + cr + cw > 0 {
                                let end_ts_ms = ts_opt.unwrap_or((mtime_sec as i64) * 1000);
                                let sid = v
                                    .get("sessionId")
                                    .and_then(|s| s.as_str())
                                    .unwrap_or(&stem_sid)
                                    .to_string();

                                // 同一 message.id 的多段 block（thinking/text/tool_use）合并为一条，保留首次请求起点与末次结束时间
                                if !msg_id.is_empty() {
                                    if let Some(existing) = pending.iter_mut().rev().find(|p| p.msg_id == msg_id) {
                                        existing.model = model;
                                        if !effort.is_empty() {
                                            existing.effort = effort;
                                        }
                                        existing.inp = inp;
                                        existing.out = out;
                                        existing.cr = cr;
                                        existing.cw = cw;
                                        existing.end_ts_ms = end_ts_ms;
                                        existing.offset = current_offset;
                                        existing.sid = sid;
                                        if cache_ttl_secs.is_some() {
                                            existing.cache_ttl_secs = cache_ttl_secs;
                                        }
                                        line.clear();
                                        continue;
                                    }
                                }

                                pending.push(ClaudePending {
                                    msg_id,
                                    sid,
                                    model,
                                    effort,
                                    inp,
                                    out,
                                    cr,
                                    cw,
                                    req_start_ms: request_start_ms,
                                    end_ts_ms,
                                    offset: current_offset,
                                    cache_ttl_secs,
                                });
                            }
                        }
                    }
                }
            }
            line.clear();
        }

        for item in pending {
            let tot = item.inp + item.out + item.cr + item.cw;
            let ts = item.end_ts_ms / 1000;
            let latency_ms = Self::compute_native_latency_ms(item.req_start_ms, item.end_ts_ms, item.out, 500);
            let p = config.get_model_price(&item.model);
            let cost = p.cost(Usage {
                input: item.inp,
                output: item.out,
                cache_read: item.cr,
                cache_write: item.cw,
            });
            if !item.msg_id.is_empty() {
                last_flushed_msg_id = item.msg_id;
            }
            self.push_record_or_archive(
                TokenRecord {
                    request_id: format!("claude_{}_{}_{}", stem_sid, ts, item.offset),
                    session_id: item.sid,
                    app_type: "claude".to_string(),
                    model: item.model,
                    reasoning_effort: item.effort,
                    input_tokens: item.inp,
                    output_tokens: item.out,
                    cache_read_tokens: item.cr,
                    cache_creation_tokens: item.cw,
                    total_tokens: tot,
                    total_cost_usd: cost,
                    latency_ms,
                    created_at: ts,
                    cache_ttl_secs: item.cache_ttl_secs,
                },
                today_start,
                records,
                archive_dirty,
            );
        }

        cursor.last_byte_offset = current_offset;
        cursor.last_modified_sec = mtime_sec;
        cursor.last_event_ts_ms = request_start_ms;
        cursor.last_msg_id = last_flushed_msg_id;
        self.dirty_cursor_keys.insert(file_key.clone());
        self.state.cursors.insert(file_key, cursor);
        *cursor_dirty = true;
    }

    /// 2. 扫描 Antigravity 原生会话 (~/.gemini/antigravity*/brain/*/transcript.jsonl)
    fn scan_antigravity_sessions(
        &mut self,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        let Some(home) = dirs::home_dir() else { return; };
        let roots = [
            home.join(".gemini").join("antigravity").join("brain"),
            home.join(".gemini").join("antigravity-cli").join("brain"),
        ];
        self.scan_antigravity_roots(&roots, config, today_start, records, cursor_dirty, archive_dirty);
    }

    fn scan_antigravity_roots(
        &mut self,
        roots: &[PathBuf],
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        for root in roots {
            if !root.exists() {
                continue;
            }
            let Ok(conv_dirs) = fs::read_dir(root) else { continue; };
            for c_entry in conv_dirs.flatten() {
                let conv_path = c_entry.path();
                if !conv_path.is_dir() {
                    continue;
                }
                let transcript_path = conv_path.join(".system_generated").join("logs").join("transcript.jsonl");
                if !transcript_path.exists() {
                    continue;
                }
                let conv_id = conv_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                self.scan_single_antigravity_file(
                    &transcript_path,
                    &conv_id,
                    config,
                    today_start,
                    records,
                    cursor_dirty,
                    archive_dirty,
                );
            }
        }
    }

    pub fn scan_single_antigravity_file(
        &mut self,
        transcript_path: &Path,
        conv_id: &str,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        let Ok(meta) = transcript_path.metadata() else { return; };
        let modified_sys = meta.modified().ok();
        let mtime_sec = modified_sys
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mtime_ms = modified_sys
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or((mtime_sec as i64) * 1000);

        let file_key = transcript_path.to_string_lossy().to_string();
        let mut cursor = self.state.cursors.get(&file_key).cloned().unwrap_or_default();

        if cursor.last_byte_offset >= meta.len() && cursor.last_modified_sec == mtime_sec {
            return;
        }
        if meta.len() < cursor.last_byte_offset {
            cursor.last_byte_offset = 0;
            cursor.last_event_ts_ms = 0;
        }

        let Ok(mut file) = File::open(transcript_path) else { return; };
        if file.seek(SeekFrom::Start(cursor.last_byte_offset)).is_err() {
            return;
        }

        let mut reader = BufReader::new(file);
        let mut line = String::new();
        let mut current_offset = cursor.last_byte_offset;
        let mut steps: Vec<(String, Option<i64>, Value, u64)> = Vec::new();

        while let Ok(bytes_read) = reader.read_line(&mut line) {
            if bytes_read == 0 {
                break;
            }
            current_offset += bytes_read as u64;
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                let stype = v.get("type").and_then(|s| s.as_str()).unwrap_or("").to_string();
                let ts_opt = Self::parse_ts_ms(v.get("created_at"));
                steps.push((stype, ts_opt, v, current_offset));
            }
            line.clear();
        }

        for i in 0..steps.len() {
            let (ref stype, cur_ts_opt, ref v, off) = steps[i];
            if stype != "PLANNER_RESPONSE" {
                continue;
            }
            let inp = v.get("input_tokens").and_then(|n| n.as_i64()).unwrap_or(0);
            let out = v.get("output_tokens").and_then(|n| n.as_i64()).unwrap_or(0);
            let cr = v.get("cache_read_tokens").and_then(|n| n.as_i64()).unwrap_or(0);
            let cw = v
                .get("cache_creation_tokens")
                .or_else(|| v.get("cache_write_tokens"))
                .and_then(|n| n.as_i64())
                .unwrap_or(0);
            let tot = inp + out + cr + cw;
            if tot <= 0 {
                continue;
            }

            // Antigravity created_at 为步骤开始时间：优先用下一步(非 USER_INPUT)开始时间，末尾实时增量回退用文件 mtime_ms
            let latency_ms = match (cur_ts_opt, steps.get(i + 1)) {
                (Some(cur_ts), Some((next_type, Some(next_ts), _, _))) if next_type != "USER_INPUT" => {
                    Self::compute_native_latency_ms(cur_ts, *next_ts, out, 500)
                }
                (Some(cur_ts), None) => {
                    Self::compute_native_latency_ms(cur_ts, mtime_ms, out, 500)
                }
                _ => 0,
            };

            let ts = cur_ts_opt.map(|ms| ms / 1000).unwrap_or(mtime_sec as i64);
            let model = v
                .get("model")
                .and_then(|m| m.as_str())
                .unwrap_or("gemini-3.8-flash-high");
            let effort = v
                .get("effort")
                .or_else(|| v.get("reasoning_effort"))
                .or_else(|| v.get("thinking_level"))
                .and_then(|s| s.as_str())
                .map(crate::stats::StatsEngine::normalize_effort)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| crate::stats::StatsEngine::extract_effort_from_model(model));
            let p = config.get_model_price(model);
            let cost = p.cost(Usage {
                input: inp,
                output: out,
                cache_read: cr,
                cache_write: cw,
            });

            self.push_record_or_archive(
                TokenRecord {
                    request_id: format!("agy_{}_{}", ts, off),
                    session_id: conv_id.to_string(),
                    app_type: "agy".to_string(),
                    model: model.to_string(),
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
        }

        cursor.last_byte_offset = current_offset;
        cursor.last_modified_sec = mtime_sec;
        self.dirty_cursor_keys.insert(file_key.clone());
        self.state.cursors.insert(file_key, cursor);
        *cursor_dirty = true;
    }

    pub fn extract_codex_sid_from_path(path: &Path) -> String {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let stripped = name
            .strip_suffix(".zst")
            .unwrap_or(name);
        let stripped = stripped
            .strip_suffix(".jsonl")
            .unwrap_or(stripped);
        crate::project_stats::extract_trailing_uuid(stripped)
            .unwrap_or_else(|| stripped.to_string())
    }

    fn is_codex_subagent_meta(payload: &Value) -> bool {
        if payload.get("source").and_then(|s| s.get("subagent")).is_some() {
            return true;
        }
        if payload
            .get("parent_thread_id")
            .and_then(|s| s.as_str())
            .is_some_and(|s| !s.trim().is_empty())
        {
            return true;
        }
        payload
            .get("thread_source")
            .and_then(|s| s.as_str())
            .is_some_and(|s| {
                let t = s.trim();
                !t.is_empty()
                    && !matches!(
                        t.to_ascii_lowercase().as_str(),
                        "user" | "cli" | "vscode" | "desktop" | "exec"
                    )
            })
    }

    fn find_newest_codex_sqlite(codex_dir: &Path, prefix: &str) -> Option<PathBuf> {
        let entries = fs::read_dir(codex_dir).ok()?;
        let mut best: Option<(u64, u64, PathBuf)> = None;
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(rest) = name.strip_prefix(prefix) else {
                continue;
            };
            let Some(num_str) = rest.strip_suffix(".sqlite") else {
                continue;
            };
            if num_str.is_empty() || !num_str.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let Ok(ver) = num_str.parse::<u64>() else {
                continue;
            };
            let mtime = path
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let replace = match &best {
                None => true,
                Some((best_ver, best_mtime, _)) => (ver, mtime) > (*best_ver, *best_mtime),
            };
            if replace {
                best = Some((ver, mtime, path));
            }
        }
        best.map(|(_, _, p)| p)
    }

    fn collect_codex_state_thread_ids(codex_dir: &Path) -> HashSet<String> {
        let mut out = HashSet::new();
        let Some(state_db) = Self::find_newest_codex_sqlite(codex_dir, "state_") else {
            return out;
        };
        let Ok(conn) = Connection::open_with_flags(&state_db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        else {
            return out;
        };
        let _ = conn.busy_timeout(Duration::from_millis(500));
        let Ok(mut stmt) = conn.prepare("SELECT id FROM threads") else {
            return out;
        };
        if let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) {
            for tid in rows.flatten() {
                let t = tid.trim();
                if !t.is_empty() {
                    out.insert(t.to_string());
                }
            }
        }
        out
    }

    fn extract_log_kv<'a>(body: &'a str, key: &str) -> Option<&'a str> {
        let mut search_from = 0;
        while let Some(rel) = body[search_from..].find(key) {
            let start = search_from + rel;
            let prev_ok = start == 0
                || (!body.as_bytes()[start - 1].is_ascii_alphanumeric()
                    && !matches!(body.as_bytes()[start - 1], b'_' | b'.' | b'-'));
            if prev_ok {
                let mut val = &body[start + key.len()..];
                if let Some(stripped) = val.strip_prefix('"') {
                    val = stripped;
                }
                let end = val
                    .find(|c: char| c.is_whitespace() || matches!(c, '}' | ',' | '"' | ')' | ';'))
                    .unwrap_or(val.len());
                return Some(&val[..end]);
            }
            search_from = start + key.len();
        }
        None
    }

    fn parse_codex_turn_log_body(body: &str) -> Option<(String, String, i64)> {
        if !body.contains("post sampling token usage") {
            return None;
        }
        let model = Self::extract_log_kv(body, "model=")?.trim().to_string();
        if model.is_empty() {
            return None;
        }
        let effort = Self::extract_log_kv(body, "codex.turn.reasoning_effort=")
            .map(crate::stats::StatsEngine::normalize_effort)
            .unwrap_or_default();
        let total_tokens = Self::extract_log_kv(body, "total_usage_tokens=")?
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|&v| v > 0)?;
        Some((model, effort, total_tokens))
    }

    /// 3. 扫描 Codex 原生会话目录 (~/.codex/sessions/YYYY/MM/DD/*) 及临时后台子任务 (logs_*.sqlite)
    fn scan_codex_sessions(
        &mut self,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        let Some(home) = dirs::home_dir() else { return; };
        let codex_dir = home.join(".codex");
        let codex_sessions = codex_dir.join("sessions");
        let mut persisted_thread_ids = HashSet::new();

        if codex_sessions.exists() {
            let today = Local::now().date_naive();
            let lookback_days = if cfg!(test) { 2 } else { 90 };
            for offset in (0..=lookback_days).rev() {
                let d = today - chrono::Duration::days(offset);
                let dir = codex_sessions
                    .join(d.format("%Y").to_string())
                    .join(d.format("%m").to_string())
                    .join(d.format("%d").to_string());
                if !dir.exists() {
                    continue;
                }
                let Ok(files) = fs::read_dir(&dir) else { continue; };
                for entry in files.flatten() {
                    let path = entry.path();
                    let ext = path.extension().and_then(|e| e.to_str());
                    if matches!(ext, Some("jsonl") | Some("zst")) {
                        let sid = Self::extract_codex_sid_from_path(&path);
                        if !sid.is_empty() {
                            persisted_thread_ids.insert(sid);
                        }
                    }
                    self.scan_single_codex_file(
                        &path,
                        config,
                        today_start,
                        records,
                        cursor_dirty,
                        archive_dirty,
                    );
                }
            }
        }

        if codex_dir.exists() {
            self.scan_codex_ephemeral_logs(
                &codex_dir,
                &persisted_thread_ids,
                config,
                today_start,
                records,
                cursor_dirty,
                archive_dirty,
            );
        }
    }

    /// 扫描 Codex 临时后台子任务日志 (~/.codex/logs_*.sqlite，如 memory_stage1 的 gpt-6.1-terra 与后台 gpt-6-luna)
    #[allow(clippy::too_many_arguments)]
    pub fn scan_codex_ephemeral_logs(
        &mut self,
        codex_dir: &Path,
        persisted_thread_ids: &HashSet<String>,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        let Some(logs_db) = Self::find_newest_codex_sqlite(codex_dir, "logs_") else {
            return;
        };
        let Ok(main_meta) = logs_db.metadata() else {
            return;
        };
        let main_mtime = main_meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let wal_path = PathBuf::from(format!("{}-wal", logs_db.display()));
        let (wal_mtime, wal_len) = wal_path
            .metadata()
            .ok()
            .map(|m| {
                let mt = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                (mt, m.len())
            })
            .unwrap_or((0, 0));

        let mtime_sec = main_mtime.max(wal_mtime);
        let total_len = main_meta.len().saturating_add(wal_len);
        let db_key = logs_db.to_string_lossy().to_string();
        let mut cursor = self.state.cursors.get(&db_key).cloned().unwrap_or_default();

        let mut last_seen_id = cursor.last_msg_id.parse::<i64>().unwrap_or(0);
        let mut max_seen_id;
        let mut fetched_rows: Vec<(i64, i64, Option<String>, String)> = Vec::new();

        {
            let Ok(conn) = Connection::open_with_flags(&logs_db, OpenFlags::SQLITE_OPEN_READ_ONLY)
            else {
                return;
            };
            let _ = conn.busy_timeout(Duration::from_millis(500));

            let Ok(max_table_id) = conn.query_row(
                "SELECT COALESCE(MAX(id), 0) FROM logs",
                [],
                |row| row.get::<_, i64>(0),
            ) else {
                return;
            };

            if last_seen_id > 0 && max_table_id == last_seen_id {
                return;
            }
            if max_table_id < last_seen_id {
                last_seen_id = 0;
            }
            max_seen_id = last_seen_id.max(max_table_id);

            let lookback_days = if cfg!(test) { 2i64 } else { 90i64 };
            let cutoff_ts = today_start.saturating_sub(lookback_days * 86400);

            if last_seen_id > 0 {
                let Ok(mut stmt) = conn.prepare(
                    "SELECT id, ts, thread_id, feedback_log_body
                     FROM logs
                     WHERE id > ?1 AND target = 'codex_core::session::turn'
                     ORDER BY id ASC",
                ) else {
                    return;
                };
                if let Ok(rows) = stmt.query_map([last_seen_id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                }) {
                    for r in rows.flatten() {
                        fetched_rows.push(r);
                    }
                }
            } else {
                let Ok(mut stmt) = conn.prepare(
                    "SELECT id, ts, thread_id, feedback_log_body
                     FROM logs
                     WHERE ts >= ?1 AND target = 'codex_core::session::turn'
                     ORDER BY id ASC",
                ) else {
                    return;
                };
                if let Ok(rows) = stmt.query_map([cutoff_ts], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                }) {
                    for r in rows.flatten() {
                        fetched_rows.push(r);
                    }
                }
            }
        }

        if !fetched_rows.is_empty() {
            let mut all_persisted = Self::collect_codex_state_thread_ids(codex_dir);
            all_persisted.extend(persisted_thread_ids.iter().cloned());

            for (row_id, ts, thread_id_opt, body) in fetched_rows {
                max_seen_id = max_seen_id.max(row_id);
                let tid = thread_id_opt
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        Self::extract_log_kv(&body, "thread_id=")
                            .or_else(|| Self::extract_log_kv(&body, "thread.id="))
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    })
                    .unwrap_or("")
                    .to_string();
                if tid.is_empty() || all_persisted.contains(&tid) {
                    continue;
                }
                let Some((model, effort, total_tokens)) = Self::parse_codex_turn_log_body(&body)
                else {
                    continue;
                };

                let cost = config.get_model_price(&model).cost(Usage {
                    input: total_tokens,
                    output: 0,
                    cache_read: 0,
                    cache_write: 0,
                });

                self.push_record_or_archive(
                    TokenRecord {
                        request_id: TokenRecord::make_subagent_request_id(
                            "codex",
                            &tid,
                            &format!("log_{}", row_id),
                        ),
                        session_id: tid,
                        app_type: "codex".to_string(),
                        model,
                        reasoning_effort: effort,
                        input_tokens: total_tokens,
                        output_tokens: 0,
                        cache_read_tokens: 0,
                        cache_creation_tokens: 0,
                        total_tokens,
                        total_cost_usd: cost,
                        latency_ms: 0,
                        created_at: ts,
                        cache_ttl_secs: None,
                    },
                    today_start,
                    records,
                    archive_dirty,
                );
            }
        }

        cursor.last_modified_sec = mtime_sec;
        cursor.last_byte_offset = total_len;
        cursor.last_msg_id = max_seen_id.to_string();
        self.dirty_cursor_keys.insert(db_key.clone());
        self.state.cursors.insert(db_key, cursor);
        *cursor_dirty = true;
    }

    /// 扫描单个 Codex 会话文件（支持增量字节 seek + payload 嵌套字段 + 精确分项差值计价）
    pub fn scan_single_codex_file(
        &mut self,
        path: &Path,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        let ext = path.extension().and_then(|e| e.to_str());
        let is_jsonl = ext == Some("jsonl");
        let is_zst = ext == Some("zst");
        if !is_jsonl && !is_zst {
            return;
        }

        let Ok(meta) = path.metadata() else { return; };
        let mtime_sec = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let file_key = path.to_string_lossy().to_string();
        let mut cursor = self.state.cursors.get(&file_key).cloned().unwrap_or_default();

        if cursor.last_byte_offset >= meta.len() && cursor.last_modified_sec == mtime_sec {
            return;
        }
        if meta.len() < cursor.last_byte_offset {
            cursor.last_byte_offset = 0;
            cursor.last_effort.clear();
            cursor.last_msg_id.clear();
            cursor.last_total_input = 0;
            cursor.last_total_output = 0;
            cursor.last_total_cache_read = 0;
            cursor.last_total_cache_write = 0;
            cursor.last_event_ts_ms = 0;
            cursor.last_turn_start_ms = 0;
            cursor.last_agent_done_ms = 0;
        }

        let mut current_model = if cursor.last_model.is_empty() {
            "gpt-5.6-sol".to_string()
        } else {
            cursor.last_model.clone()
        };
        let mut current_effort = cursor.last_effort.clone();
        let mut current_sid = if !cursor.last_session_id.is_empty() {
            cursor.last_session_id.clone()
        } else {
            Self::extract_codex_sid_from_path(path)
        };
        let mut subagent_id: Option<String> = cursor
            .last_msg_id
            .strip_prefix("subagent:")
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let mut cursor_last_msg_id = cursor.last_msg_id.clone();

        let mut prev_in = cursor.last_total_input;
        let mut prev_out = cursor.last_total_output;
        let mut prev_cr = cursor.last_total_cache_read;
        let mut prev_cw = cursor.last_total_cache_write;
        let mut turn_start_ms = cursor.last_turn_start_ms;
        let mut agent_done_ms = cursor.last_agent_done_ms;
        let mut current_offset = cursor.last_byte_offset;
        let mut seen_compacted_preamble = false;
        let mut seen_turn_activity = false;

        let Ok(mut file) = File::open(path) else { return; };

        let mut process_line = |line: &str, line_tag: u64, scanner: &mut Self| {
            let Ok(v) = serde_json::from_str::<Value>(line) else { return; };
            let payload = v.get("payload").unwrap_or(&v);
            let ts_opt = Self::parse_ts_ms(v.get("timestamp"));
            let top_type = v.get("type").and_then(|s| s.as_str()).unwrap_or("");
            let sub_type = payload.get("type").and_then(|s| s.as_str()).unwrap_or("");

            if let Some(m) = payload
                .get("model")
                .or_else(|| payload.get("thread_settings").and_then(|ts| ts.get("model")))
                .or_else(|| v.get("model"))
                .or_else(|| v.get("turn_context").and_then(|tc| tc.get("model")))
                .and_then(|s| s.as_str())
            {
                current_model = m.to_string();
            }
            if let Some(eff) = payload
                .get("effort")
                .or_else(|| payload.get("reasoning_effort"))
                .or_else(|| {
                    payload
                        .get("collaboration_mode")
                        .and_then(|c| c.get("settings"))
                        .and_then(|s| s.get("reasoning_effort"))
                })
                .or_else(|| v.get("effort"))
                .or_else(|| v.get("reasoning_effort"))
                .and_then(|s| s.as_str())
            {
                let norm = crate::stats::StatsEngine::normalize_effort(eff);
                if !norm.is_empty() {
                    current_effort = norm;
                }
            }
            if let Some(cwd) = payload.get("cwd").or_else(|| v.get("cwd")).and_then(|s| s.as_str()) {
                cursor.last_cwd = cwd.to_string();
            }
            if top_type == "session_meta" {
                if let Some(sid) = payload
                    .get("session_id")
                    .or_else(|| payload.get("parent_thread_id"))
                    .or_else(|| payload.get("id"))
                    .and_then(|s| s.as_str())
                {
                    current_sid = sid.to_string();
                }
                if Self::is_codex_subagent_meta(payload) {
                    let own_tid = payload
                        .get("id")
                        .and_then(|s| s.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| Self::extract_codex_sid_from_path(path));
                    subagent_id = Some(own_tid.clone());
                    cursor_last_msg_id = format!("subagent:{}", own_tid);
                }
            }

            if top_type == "compacted"
                && prev_in == 0
                && prev_out == 0
                && prev_cr == 0
                && prev_cw == 0
                && !seen_turn_activity
            {
                seen_compacted_preamble = true;
            } else if sub_type == "task_started"
                || top_type == "response_item"
                || top_type == "token_usage_record"
            {
                seen_turn_activity = true;
                seen_compacted_preamble = false;
            }

            // 更新推理起始与结束时间锚点（忽略 function_call_output，用 function_call/message/AgentMessage 作为生成完成时刻）
            if let Some(ts_ms) = ts_opt {
                if top_type == "turn_context" || sub_type == "task_started" {
                    turn_start_ms = ts_ms;
                } else if top_type == "response_item" && matches!(sub_type, "function_call" | "message") {
                    agent_done_ms = ts_ms;
                } else if top_type == "event_msg" && sub_type == "item_completed" {
                    let item_type = payload
                        .get("item")
                        .and_then(|it| it.get("type"))
                        .and_then(|s| s.as_str())
                        .unwrap_or("");
                    if item_type == "AgentMessage" || item_type == "Reasoning" {
                        agent_done_ms = ts_ms;
                    }
                }
            }

            let is_token_count = sub_type == "token_count" || line.contains("\"token_count\"");
            if is_token_count {
                let info = payload
                    .get("info")
                    .or_else(|| v.get("info"))
                    .or_else(|| v.get("event_msg"));
                if let Some(usage) = info.and_then(|i| i.get("total_token_usage").or_else(|| i.get("token_usage"))) {
                    let raw_in = usage.get("input_tokens").and_then(|n| n.as_i64()).unwrap_or(0);
                    let out = usage.get("output_tokens").and_then(|n| n.as_i64()).unwrap_or(0);
                    let cr = usage
                        .get("cached_input_tokens")
                        .or_else(|| usage.get("cache_read_input_tokens"))
                        .and_then(|n| n.as_i64())
                        .unwrap_or(0);
                    let cw = usage
                        .get("cache_write_input_tokens")
                        .or_else(|| usage.get("cache_creation_input_tokens"))
                        .and_then(|n| n.as_i64())
                        .unwrap_or(0);

                    let d_raw_in;
                    let d_out;
                    let d_cr;
                    let d_cw;
                    let is_first_usage = prev_in == 0 && prev_out == 0 && prev_cr == 0 && prev_cw == 0;

                    if is_first_usage && seen_compacted_preamble {
                        prev_in = prev_in.max(raw_in);
                        prev_out = prev_out.max(out);
                        prev_cr = prev_cr.max(cr);
                        prev_cw = prev_cw.max(cw);
                        seen_compacted_preamble = false;
                        return;
                    }

                    if is_first_usage {
                        if let Some(last_usage) = info.and_then(|i| i.get("last_token_usage")) {
                            let l_in = last_usage.get("input_tokens").and_then(|n| n.as_i64()).unwrap_or(0).max(0);
                            let l_out = last_usage.get("output_tokens").and_then(|n| n.as_i64()).unwrap_or(0).max(0);
                            let l_cr = last_usage
                                .get("cached_input_tokens")
                                .or_else(|| last_usage.get("cache_read_input_tokens"))
                                .and_then(|n| n.as_i64())
                                .unwrap_or(0)
                                .max(0);
                            let l_cw = last_usage
                                .get("cache_write_input_tokens")
                                .or_else(|| last_usage.get("cache_creation_input_tokens"))
                                .and_then(|n| n.as_i64())
                                .unwrap_or(0)
                                .max(0);
                            if raw_in > l_in || out > l_out || cr > l_cr || cw > l_cw {
                                d_raw_in = l_in;
                                d_out = l_out;
                                d_cr = l_cr;
                                d_cw = l_cw;
                            } else {
                                d_raw_in = (raw_in - prev_in).max(0);
                                d_out = (out - prev_out).max(0);
                                d_cr = (cr - prev_cr).max(0);
                                d_cw = (cw - prev_cw).max(0);
                            }
                        } else {
                            d_raw_in = (raw_in - prev_in).max(0);
                            d_out = (out - prev_out).max(0);
                            d_cr = (cr - prev_cr).max(0);
                            d_cw = (cw - prev_cw).max(0);
                        }
                    } else {
                        d_raw_in = (raw_in - prev_in).max(0);
                        d_out = (out - prev_out).max(0);
                        d_cr = (cr - prev_cr).max(0);
                        d_cw = (cw - prev_cw).max(0);
                    }

                    prev_in = prev_in.max(raw_in);
                    prev_out = prev_out.max(out);
                    prev_cr = prev_cr.max(cr);
                    prev_cw = prev_cw.max(cw);

                    let uncached_in = (d_raw_in - d_cr).max(0);
                    let delta_tot = uncached_in + d_out + d_cr + d_cw;
                    if delta_tot > 0 {
                        let rec_ts_ms = ts_opt.unwrap_or((mtime_sec as i64) * 1000);
                        let ts = rec_ts_ms / 1000;
                        let end_ms = if agent_done_ms > turn_start_ms {
                            agent_done_ms
                        } else {
                            rec_ts_ms
                        };
                        let latency_ms = Self::compute_native_latency_ms(turn_start_ms, end_ms, d_out, 500);
                        turn_start_ms = rec_ts_ms;
                        agent_done_ms = 0;

                        let p = config.get_model_price(&current_model);
                        let cost = p.cost(Usage {
                            input: uncached_in,
                            output: d_out,
                            cache_read: d_cr,
                            cache_write: d_cw,
                        });
                        let rec_effort = if !current_effort.is_empty() {
                            current_effort.clone()
                        } else {
                            crate::stats::StatsEngine::extract_effort_from_model(&current_model)
                        };

                        let request_id = if let Some(ref agent_id) = subagent_id {
                            TokenRecord::make_subagent_request_id(
                                "codex",
                                agent_id,
                                &format!("{}_{}", ts, line_tag),
                            )
                        } else {
                            format!("codex_{}_{}", ts, line_tag)
                        };

                        scanner.push_record_or_archive(
                            TokenRecord {
                                request_id,
                                session_id: current_sid.clone(),
                                app_type: "codex".to_string(),
                                model: current_model.clone(),
                                reasoning_effort: rec_effort,
                                input_tokens: uncached_in,
                                output_tokens: d_out,
                                cache_read_tokens: d_cr,
                                cache_creation_tokens: d_cw,
                                total_tokens: delta_tot,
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
                }
            }
        };

        if is_zst {
            if let Ok(decoder) = zstd::stream::read::Decoder::new(file) {
                let reader = BufReader::new(decoder);
                for (idx, l) in reader.lines().map_while(Result::ok).enumerate() {
                    process_line(&l, idx as u64, self);
                }
                current_offset = meta.len();
            }
        } else {
            if file.seek(SeekFrom::Start(cursor.last_byte_offset)).is_err() {
                return;
            }
            let mut reader = BufReader::new(file);
            let mut line = String::new();
            while let Ok(bytes_read) = reader.read_line(&mut line) {
                if bytes_read == 0 {
                    break;
                }
                current_offset += bytes_read as u64;
                process_line(&line, current_offset, self);
                line.clear();
            }
        }

        cursor.last_byte_offset = current_offset;
        cursor.last_modified_sec = mtime_sec;
        cursor.last_model = current_model;
        cursor.last_effort = current_effort;
        cursor.last_session_id = current_sid;
        cursor.last_msg_id = cursor_last_msg_id;
        cursor.last_total_input = prev_in;
        cursor.last_total_output = prev_out;
        cursor.last_total_cache_read = prev_cr;
        cursor.last_total_cache_write = prev_cw;
        cursor.last_turn_start_ms = turn_start_ms;
        cursor.last_agent_done_ms = agent_done_ms;
        self.dirty_cursor_keys.insert(file_key.clone());
        self.state.cursors.insert(file_key, cursor);
        *cursor_dirty = true;
    }

    /// 4. 扫描 GitHub Copilot 原生会话 (~/.copilot/session-state/<uuid>/events.jsonl)
    fn scan_copilot_sessions(
        &mut self,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        let Some(home) = dirs::home_dir() else { return; };
        let copilot_root = home.join(".copilot").join("session-state");
        if !copilot_root.exists() {
            return;
        }
        let Ok(dirs) = fs::read_dir(&copilot_root) else { return; };
        for entry in dirs.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let events_path = dir.join("events.jsonl");
            if !events_path.exists() {
                continue;
            }
            let sid = dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            if sid.is_empty() {
                continue;
            }
            self.scan_single_copilot_file(
                &events_path,
                &sid,
                config,
                today_start,
                records,
                cursor_dirty,
                archive_dirty,
            );
        }
    }

    pub fn scan_single_copilot_file(
        &mut self,
        events_path: &Path,
        session_id: &str,
        config: &HudConfig,
        today_start: i64,
        records: &mut Vec<TokenRecord>,
        cursor_dirty: &mut bool,
        archive_dirty: &mut bool,
    ) {
        let Ok(meta) = events_path.metadata() else { return; };
        let mtime_sec = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let file_key = events_path.to_string_lossy().to_string();
        let mut cursor = self.state.cursors.get(&file_key).cloned().unwrap_or_default();

        if cursor.last_byte_offset >= meta.len() && cursor.last_modified_sec == mtime_sec {
            return;
        }
        if meta.len() < cursor.last_byte_offset {
            cursor.last_byte_offset = 0;
        }

        let Ok(mut file) = File::open(events_path) else { return; };
        if file.seek(SeekFrom::Start(cursor.last_byte_offset)).is_err() {
            return;
        }

        let mut reader = BufReader::new(file);
        let mut line = String::new();
        let mut current_offset = cursor.last_byte_offset;

        while let Ok(bytes_read) = reader.read_line(&mut line) {
            if bytes_read == 0 {
                break;
            }
            current_offset += bytes_read as u64;

            if line.contains("\"session.usage_record\"") {
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    if v.get("type").and_then(|s| s.as_str()) == Some("session.usage_record") {
                        if let Some(usage) = v.get("data").and_then(|d| d.get("usage")) {
                            let model = usage
                                .get("model")
                                .or_else(|| usage.get("responseModel"))
                                .and_then(|s| s.as_str())
                                .unwrap_or("copilot-unknown")
                                .to_string();
                            let raw_in = usage.get("inputTokens").and_then(|n| n.as_i64()).unwrap_or(0);
                            let out = usage.get("outputTokens").and_then(|n| n.as_i64()).unwrap_or(0);
                            let cr = usage.get("cacheReadTokens").and_then(|n| n.as_i64()).unwrap_or(0);
                            let cw = usage.get("cacheWriteTokens").and_then(|n| n.as_i64()).unwrap_or(0);
                            // Copilot inputTokens 包含 cacheReadTokens，按未命中与命中分别计价
                            let uncached_in = (raw_in - cr).max(0);
                            let tot = uncached_in + out + cr + cw;
                            if tot > 0 {
                                let raw_dur = usage.get("duration").and_then(|n| n.as_i64()).unwrap_or(0);
                                let latency_ms = if (100..=600_000).contains(&raw_dur) {
                                    if out > 0 && (out as f64 / (raw_dur as f64 / 1000.0)) > 500.0 {
                                        0
                                    } else {
                                        raw_dur
                                    }
                                } else {
                                    0
                                };
                                let ts = Self::parse_ts_ms(v.get("timestamp"))
                                    .map(|ms| ms / 1000)
                                    .unwrap_or(mtime_sec as i64);
                                let p = config.get_model_price(&model);
                                let cost = p.cost(Usage {
                                    input: uncached_in,
                                    output: out,
                                    cache_read: cr,
                                    cache_write: cw,
                                });
                                let effort = usage
                                    .get("reasoningEffort")
                                    .or_else(|| usage.get("effort"))
                                    .and_then(|s| s.as_str())
                                    .map(crate::stats::StatsEngine::normalize_effort)
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| crate::stats::StatsEngine::extract_effort_from_model(&model));
                                self.push_record_or_archive(
                                    TokenRecord {
                                        request_id: format!("copilot_{}_{}", ts, current_offset),
                                        session_id: session_id.to_string(),
                                        app_type: "copilot".to_string(),
                                        model,
                                        reasoning_effort: effort,
                                        input_tokens: uncached_in,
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
                            }
                        }
                    }
                }
            }
            line.clear();
        }

        cursor.last_byte_offset = current_offset;
        cursor.last_modified_sec = mtime_sec;
        self.dirty_cursor_keys.insert(file_key.clone());
        self.state.cursors.insert(file_key, cursor);
        *cursor_dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_claude_session_parsing() {
        let config = HudConfig::default();
        let mut scanner = NativeScanner::new();
        let mut records = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_claude_sessions(&config, 0, &mut records, &mut cd, &mut ad);
        println!("Test parsed {} Claude records", records.len());
    }

    #[test]
    fn test_antigravity_session_parsing() {
        let temp_dir = std::env::temp_dir().join(format!(
            "ai_token_hud_agy_roots_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_dir);
        let brain_dir = temp_dir.join("brain");
        let logs_dir = brain_dir
            .join("conv-fixture-1")
            .join(".system_generated")
            .join("logs");
        fs::create_dir_all(&logs_dir).unwrap();

        let transcript_path = logs_dir.join("transcript.jsonl");
        fs::write(
            &transcript_path,
            concat!(
                r#"{"type":"USER_INPUT","created_at":"2026-11-24T10:00:00Z","content":"hello"}"#, "\n",
                r#"{"type":"PLANNER_RESPONSE","created_at":"2026-11-24T10:00:02Z","model":"gemini-4-neon-high","input_tokens":1200,"output_tokens":450,"cache_read_tokens":3000,"cache_creation_tokens":200}"#, "\n",
                r#"{"type":"GENERIC","created_at":"2026-11-24T10:00:10Z"}"#, "\n",
            ),
        )
        .unwrap();

        let config = HudConfig::default();
        let mut scanner = NativeScanner::new_ephemeral();
        let mut records = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_antigravity_roots(&[brain_dir], &config, 0, &mut records, &mut cd, &mut ad);

        assert_eq!(records.len(), 1);
        assert_eq!(records[0].app_type, "agy");
        assert_eq!(records[0].session_id, "conv-fixture-1");
        assert_eq!(records[0].model, "gemini-4-neon-high");
        assert_eq!(records[0].reasoning_effort, "high");
        assert_eq!(records[0].input_tokens, 1200);
        assert_eq!(records[0].output_tokens, 450);
        assert_eq!(records[0].cache_read_tokens, 3000);
        assert_eq!(records[0].cache_creation_tokens, 200);
        assert_eq!(records[0].total_tokens, 4850);
        assert_eq!(records[0].latency_ms, 8_000);
        assert!(records[0].total_cost_usd > 0.0);
        assert!(cd);
        assert!(ad);

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_codex_payload_incremental_no_double_count() {
        let temp_dir = std::env::temp_dir().join(format!("ai_token_hud_codex_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);
        let file = temp_dir.join("rollout-test.jsonl");

        let line1 = r#"{"timestamp":"2026-11-24T10:00:00Z","type":"session_meta","payload":{"id":"sess-1","cwd":"D:/Code/Demo"}}"#;
        let line2 = r#"{"timestamp":"2026-11-24T10:00:01Z","type":"turn_context","payload":{"model":"gpt-5.4","cwd":"D:/Code/Demo"}}"#;
        let line2a = r#"{"timestamp":"2026-11-24T10:00:04Z","type":"response_item","payload":{"type":"function_call"}}"#;
        let line2b = r#"{"timestamp":"2026-11-24T10:00:05.999Z","type":"response_item","payload":{"type":"function_call_output"}}"#;
        let line3 = r#"{"timestamp":"2026-11-24T10:00:06Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":10000,"cached_input_tokens":6000,"cache_write_input_tokens":0,"output_tokens":500}}}}"#;
        fs::write(&file, format!("{}\n{}\n{}\n{}\n{}\n", line1, line2, line2a, line2b, line3)).unwrap();

        let config = HudConfig::default();
        let mut scanner = NativeScanner::new();
        let mut records = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_single_codex_file(&file, &config, 0, &mut records, &mut cd, &mut ad);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].input_tokens, 4000);
        assert_eq!(records[0].cache_read_tokens, 6000);
        assert_eq!(records[0].output_tokens, 500);
        assert_eq!(records[0].total_tokens, 10500);
        assert_eq!(records[0].session_id, "sess-1");
        assert_eq!(records[0].latency_ms, 3000, "应使用 turn_context(10:00:01) 到 function_call(10:00:04) 的 3s 生成耗时，不被 function_call_output 覆写");
        let spd0 = crate::collector::TokenCollector::request_speed(records[0].output_tokens, records[0].latency_ms).unwrap();
        assert!((spd0 - 166.666).abs() < 0.2);

        // 第二次扫描：追加完整回合 (turn_context -> AgentMessage item_completed -> token_count)
        let line4a = r#"{"timestamp":"2026-11-24T10:00:07Z","type":"turn_context","payload":{"model":"gpt-5.4"}}"#;
        let line4b = r#"{"timestamp":"2026-11-24T10:00:11Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage"}}}"#;
        let line4c = r#"{"timestamp":"2026-11-24T10:00:11.005Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":15000,"cached_input_tokens":10000,"cache_write_input_tokens":0,"output_tokens":800}}}}"#;
        use std::io::Write;
        let mut f = fs::OpenOptions::new().append(true).open(&file).unwrap();
        writeln!(f, "{}\n{}\n{}", line4a, line4b, line4c).unwrap();
        drop(f);

        let mut records2 = Vec::new();
        scanner.scan_single_codex_file(&file, &config, 0, &mut records2, &mut cd, &mut ad);
        assert_eq!(records2.len(), 1);
        assert_eq!(records2[0].input_tokens, 1000);
        assert_eq!(records2[0].cache_read_tokens, 4000);
        assert_eq!(records2[0].output_tokens, 300);
        assert_eq!(records2[0].total_tokens, 5300);
        assert_eq!(records2[0].latency_ms, 4000);

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_claude_dedup_message_id_and_real_latency() {
        let temp_dir = std::env::temp_dir().join(format!("ai_token_hud_claude_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);
        let file = temp_dir.join("session-dedup.jsonl");

        let l1 = r#"{"type":"user","timestamp":"2026-11-24T10:00:00.000Z","sessionId":"s-c1"}"#;
        let l2 = r#"{"type":"api-request","timestamp":"2026-11-24T10:00:00.000Z"}"#;
        let l3 = r#"{"type":"file-history-snapshot"}"#;
        let l4 = r#"{"type":"assistant","timestamp":"2026-11-24T10:00:06.000Z","sessionId":"s-c1","message":{"id":"msg_1","model":"claude-opus-5-5","usage":{"input_tokens":100,"output_tokens":1000,"cache_read_input_tokens":500,"cache_creation_input_tokens":0}}}"#;
        let l5 = r#"{"type":"assistant","timestamp":"2026-11-24T10:00:12.500Z","sessionId":"s-c1","message":{"id":"msg_1","model":"claude-opus-5-5","usage":{"input_tokens":100,"output_tokens":1000,"cache_read_input_tokens":500,"cache_creation_input_tokens":0}}}"#;
        fs::write(&file, format!("{}\n{}\n{}\n{}\n{}\n", l1, l2, l3, l4, l5)).unwrap();

        let config = HudConfig::default();
        let mut scanner = NativeScanner::new();
        let mut records = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_single_claude_file(&file, &config, 0, &mut records, &mut cd, &mut ad);

        assert_eq!(records.len(), 1, "同一 message.id 的多条 block 不得重复计费");
        assert_eq!(records[0].output_tokens, 1000);
        assert_eq!(records[0].latency_ms, 12_500);
        let spd = crate::collector::TokenCollector::request_speed(records[0].output_tokens, records[0].latency_ms).unwrap();
        assert!((spd - 80.0).abs() < 0.1);

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_antigravity_forward_step_latency_no_tool_spike() {
        let temp_dir = std::env::temp_dir().join(format!("ai_token_hud_agy_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);
        let file = temp_dir.join("transcript.jsonl");

        let s1 = r#"{"type":"GENERIC","created_at":"2026-01-01T10:00:00Z"}"#;
        let s2 = r#"{"type":"PLANNER_RESPONSE","created_at":"2026-01-01T10:00:02Z","model":"gemini-4-neon-high","input_tokens":500,"output_tokens":1200,"cache_read_tokens":2000}"#;
        let s3 = r#"{"type":"GENERIC","created_at":"2026-01-01T10:00:17Z"}"#;
        let s4 = r#"{"type":"PLANNER_RESPONSE","created_at":"2026-01-01T10:00:19Z","model":"gemini-4-neon-high","input_tokens":500,"output_tokens":800,"cache_read_tokens":2000}"#;
        fs::write(&file, format!("{}\n{}\n{}\n{}\n", s1, s2, s3, s4)).unwrap();

        let config = HudConfig::default();
        let mut scanner = NativeScanner::new();
        let mut records = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_single_antigravity_file(&file, "conv-1", &config, 0, &mut records, &mut cd, &mut ad);

        assert_eq!(records.len(), 2);
        assert_eq!(records[0].latency_ms, 15_000, "应使用下一步开始时间差 15s，而非前一步工具耗时 2s");
        let spd0 = crate::collector::TokenCollector::request_speed(records[0].output_tokens, records[0].latency_ms).unwrap();
        assert!((spd0 - 80.0).abs() < 0.1);
        assert_eq!(records[1].latency_ms, 0, "超过 600s 的旧末尾步骤应置 0");

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_antigravity_live_append_uses_mtime_latency() {
        let temp_dir = std::env::temp_dir().join(format!("ai_token_hud_agylive_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);
        let file = temp_dir.join("transcript.jsonl");

        let start_ts = (chrono::Utc::now() - chrono::Duration::seconds(8)).to_rfc3339();
        let row = format!(
            r#"{{"type":"PLANNER_RESPONSE","created_at":"{}","model":"gemini-4-hydrogen-high","input_tokens":400,"output_tokens":640,"cache_read_tokens":1000}}"#,
            start_ts
        );
        fs::write(&file, format!("{}\n", row)).unwrap();

        let config = HudConfig::default();
        let mut scanner = NativeScanner::new();
        let mut records = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_single_antigravity_file(&file, "conv-live", &config, 0, &mut records, &mut cd, &mut ad);

        assert_eq!(records.len(), 1);
        assert!(
            (5_000..=15_000).contains(&records[0].latency_ms),
            "实时追加末尾步骤应基于 mtime_ms 推算出合理耗时，实际={}ms",
            records[0].latency_ms
        );
        let spd = crate::collector::TokenCollector::request_speed(records[0].output_tokens, records[0].latency_ms).unwrap();
        assert!(spd > 0.0);

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_copilot_usage_record_parsing() {
        let temp_dir = std::env::temp_dir().join(format!("ai_token_hud_copilot_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);
        let file = temp_dir.join("events.jsonl");

        let l1 = r#"{"type":"session.start","timestamp":"2026-11-24T06:00:00Z","data":{"sessionId":"cop-1"}}"#;
        let l2 = r#"{"type":"session.usage_record","timestamp":"2026-11-24T06:27:32.628Z","data":{"usage":{"model":"gpt-5.4","inputTokens":36666,"outputTokens":150,"cacheReadTokens":36352,"cacheWriteTokens":0,"cost":1.0,"duration":3000}}}"#;
        fs::write(&file, format!("{}\n{}\n", l1, l2)).unwrap();

        let config = HudConfig::default();
        let mut scanner = NativeScanner::new();
        let mut records = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_single_copilot_file(&file, "cop-1", &config, 0, &mut records, &mut cd, &mut ad);

        assert_eq!(records.len(), 1);
        assert_eq!(records[0].app_type, "copilot");
        assert_eq!(records[0].session_id, "cop-1");
        assert_eq!(records[0].input_tokens, 314);
        assert_eq!(records[0].cache_read_tokens, 36352);
        assert_eq!(records[0].output_tokens, 150);
        assert_eq!(records[0].latency_ms, 3000);
        assert!((records[0].total_cost_usd - 1.0).abs() > 1e-6, "Cost should come from pricing table, not Copilot premium request multiplier");
        assert!(!scanner.daily_archive.session_days.is_empty());

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_native_today_cache_and_codex_sid_persistence() {
        let temp_dir = std::env::temp_dir().join(format!("ai_token_hud_sidpersist_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);
        let uuid = "019a1111-2222-7333-8444-555566667777";
        let file = temp_dir.join(format!("rollout-2026-11-24T10-00-00-{}.jsonl", uuid));
        let today_start = crate::history_cache::local_start_of_today();
        let now_rfc = Local::now().to_rfc3339();

        let l1 = format!("{{\"timestamp\":\"{}\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{}\",\"cwd\":\"D:/Code/Demo\"}}}}", now_rfc, uuid);
        let l2 = format!("{{\"timestamp\":\"{}\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"token_count\",\"info\":{{\"total_token_usage\":{{\"input_tokens\":5000,\"cached_input_tokens\":2000,\"output_tokens\":200}}}}}}}}", now_rfc);
        fs::write(&file, format!("{}\n{}\n", l1, l2)).unwrap();

        let config = HudConfig::default();
        let mut scanner = NativeScanner::new();
        let mut recs1 = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_single_codex_file(&file, &config, today_start, &mut recs1, &mut cd, &mut ad);
        assert_eq!(recs1.len(), 1);
        assert_eq!(recs1[0].session_id, uuid);
        assert_eq!(scanner.cached_today_records(today_start).len(), 1);

        let now_rfc2 = Local::now().to_rfc3339();
        let l3 = format!("{{\"timestamp\":\"{}\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"token_count\",\"info\":{{\"total_token_usage\":{{\"input_tokens\":7000,\"cached_input_tokens\":3000,\"output_tokens\":350}}}}}}}}", now_rfc2);
        use std::io::Write;
        let mut f = fs::OpenOptions::new().append(true).open(&file).unwrap();
        writeln!(f, "{}", l3).unwrap();
        drop(f);

        let mut recs2 = Vec::new();
        scanner.scan_single_codex_file(&file, &config, today_start, &mut recs2, &mut cd, &mut ad);
        assert_eq!(recs2.len(), 1);
        assert_eq!(recs2[0].session_id, uuid, "Incremental Codex scan should preserve cursor.last_session_id");
        assert_eq!(scanner.cached_today_records(today_start).len(), 2);

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_native_scanner_per_file_dirty_and_throttle() {
        let temp_dir = std::env::temp_dir().join(format!("ai_token_hud_dirty_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);
        let file = temp_dir.join("transcript.jsonl");

        // 仅写入无 Token 消耗的 USER_INPUT 行：应只触发 cursor_dirty，不触发 archive_dirty
        fs::write(&file, "{\"type\":\"USER_INPUT\",\"created_at\":\"2026-11-24T10:00:00Z\",\"content\":\"hi\"}\n").unwrap();

        let config = HudConfig::default();
        let mut scanner = NativeScanner::new();
        let mut records = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_single_antigravity_file(&file, "conv-d1", &config, 0, &mut records, &mut cd, &mut ad);
        assert!(cd, "字节游标前进应置 cursor_dirty");
        assert!(!ad, "无消费增量不得触发 archive_dirty");
        assert!(records.is_empty());

        // 首次 flush_if_due 应立即清理并记录 last_flush
        scanner.cursors_dirty = cd;
        scanner.archive_dirty = ad;
        assert!(scanner.has_pending_writes());
        scanner.flush_if_due();
        assert!(!scanner.has_pending_writes(), "首次启动应立即落盘并清空脏标记");

        // 10 秒窗口内再次脏化应暂存在内存而不立即落盘，直到显式调用 flush_if_dirty
        scanner.cursors_dirty = true;
        scanner.flush_if_due();
        assert!(scanner.has_pending_writes(), "10 秒节流窗口内应合并等待下一次刷盘");
        scanner.flush_if_dirty();
        assert!(!scanner.has_pending_writes(), "显式刷盘应清空所有脏标记");

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_apply_full_rescan_replaces_stale_state() {
        let mut scanner = NativeScanner::new_ephemeral();
        scanner.state.cursors.insert("D:/stale.jsonl".to_string(), FileCursor::default());
        scanner.daily_archive.entries.insert(
            "2026-01-01|claude|old".to_string(),
            NativeDailyEntry::default(),
        );
        scanner.today_cache.records.push(TokenRecord {
            request_id: "stale_req".into(),
            session_id: "s".into(),
            app_type: "claude".into(),
            model: "old".into(),
            reasoning_effort: String::new(),
            input_tokens: 1,
            output_tokens: 1,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            total_tokens: 2,
            total_cost_usd: 0.0,
            latency_ms: 0,
            created_at: 100,
            cache_ttl_secs: None,
        });

        let mut new_state = NativeScanState {
            rev: NATIVE_SCAN_REV,
            cursors: HashMap::new(),
        };
        new_state.cursors.insert("D:/fresh.jsonl".to_string(), FileCursor::default());
        let mut new_arch = NativeDailyArchive::default();
        new_arch.entries.insert(
            "2026-11-24|codex|gpt-5.3-codex".to_string(),
            NativeDailyEntry::default(),
        );
        let new_today = NativeTodayCache {
            today_start: 1_760_000_000,
            records: Vec::new(),
        };

        scanner.apply_full_rescan(new_state, new_arch, new_today);
        assert!(!scanner.has_pending_writes());
        assert!(!scanner.state.cursors.contains_key("D:/stale.jsonl"));
        assert!(scanner.state.cursors.contains_key("D:/fresh.jsonl"));
        assert!(!scanner.daily_archive.entries.contains_key("2026-01-01|claude|old"));
        assert!(scanner.daily_archive.entries.contains_key("2026-11-24|codex|gpt-5.3-codex"));
        assert!(scanner.today_cache.records.is_empty());
    }

    #[test]
    fn test_native_scanners_extract_reasoning_effort() {
        let dir = std::env::temp_dir().join(format!("ai_token_hud_effort_parse_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let cfg = HudConfig::default();
        let mut scanner = NativeScanner::new_ephemeral();
        let mut recs = Vec::new();
        let mut c_dirty = false;
        let mut a_dirty = false;

        // 1. Claude: perTurnEffort / effort
        let claude_path = dir.join("claude_eff.jsonl");
        fs::write(
            &claude_path,
            concat!(
                r#"{"type":"user","timestamp":"2026-11-27T10:00:00Z"}"#, "\n",
                r#"{"type":"assistant","timestamp":"2026-11-27T10:00:02Z","effort":"high","perTurnEffort":"high","sessionId":"s-c","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":100,"output_tokens":50}}}"#, "\n",
            ),
        )
        .unwrap();
        scanner.scan_single_claude_file(&claude_path, &cfg, 0, &mut recs, &mut c_dirty, &mut a_dirty);
        assert_eq!(recs.last().unwrap().reasoning_effort, "high");

        // 2. Antigravity: model suffix
        let agy_path = dir.join("transcript.jsonl");
        fs::write(
            &agy_path,
            concat!(
                r#"{"type":"PLANNER_RESPONSE","created_at":"2026-11-27T10:01:00Z","model":"gemini-4-neon-medium","input_tokens":100,"output_tokens":40}"#, "\n",
            ),
        )
        .unwrap();
        scanner.scan_single_antigravity_file(&agy_path, "conv-1", &cfg, 0, &mut recs, &mut c_dirty, &mut a_dirty);
        assert_eq!(recs.last().unwrap().reasoning_effort, "medium");

        // 3. Codex: turn_context effort + incremental persistence
        let codex_path = dir.join("rollout-2026-11-27.jsonl");
        fs::write(
            &codex_path,
            concat!(
                r#"{"type":"turn_context","timestamp":"2026-11-27T10:02:00Z","payload":{"model":"gpt-6.2-sol","effort":"max"}}"#, "\n",
                r#"{"type":"event_msg","timestamp":"2026-11-27T10:02:02Z","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":200,"output_tokens":80}}}}"#, "\n",
            ),
        )
        .unwrap();
        scanner.scan_single_codex_file(&codex_path, &cfg, 0, &mut recs, &mut c_dirty, &mut a_dirty);
        assert_eq!(recs.last().unwrap().reasoning_effort, "max");
        let codex_key = codex_path.to_string_lossy().to_string();
        assert_eq!(scanner.state.cursors[&codex_key].last_effort, "max");

        // 4. Copilot: usage.reasoningEffort
        let copilot_path = dir.join("events.jsonl");
        fs::write(
            &copilot_path,
            concat!(
                r#"{"type":"session.usage_record","timestamp":"2026-11-27T10:03:00Z","data":{"usage":{"model":"claude-opus-5.5","inputTokens":300,"outputTokens":90,"reasoningEffort":"low"}}}"#, "\n",
            ),
        )
        .unwrap();
        scanner.scan_single_copilot_file(&copilot_path, "cop-1", &cfg, 0, &mut recs, &mut c_dirty, &mut a_dirty);
        assert_eq!(recs.last().unwrap().reasoning_effort, "low");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_historical_archive_dirty_flag_on_past_record() {
        let mut scanner = NativeScanner::new_ephemeral();
        let today_start = 1_800_000_000i64;
        let mut recs = Vec::new();
        let mut a_dirty = false;

        let make_rec = |id: &str, ts: i64| TokenRecord {
            request_id: id.to_string(),
            session_id: "sess-1".to_string(),
            app_type: "claude".to_string(),
            model: "claude-sonnet-4-6".to_string(),
            reasoning_effort: String::new(),
            input_tokens: 100,
            output_tokens: 50,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            total_tokens: 150,
            total_cost_usd: 0.0,
            latency_ms: 1000,
            created_at: ts,
            cache_ttl_secs: None,
        };

        scanner.push_record_or_archive(
            make_rec("today", today_start + 60),
            today_start,
            &mut recs,
            &mut a_dirty,
        );
        assert!(!scanner.take_historical_archive_dirty());

        scanner.push_record_or_archive(
            make_rec("past", today_start - 120),
            today_start,
            &mut recs,
            &mut a_dirty,
        );
        assert!(scanner.take_historical_archive_dirty());
        assert!(!scanner.take_historical_archive_dirty());
    }

    #[test]
    fn test_claude_cache_creation_ttl_parsing() {
        let dir = std::env::temp_dir().join(format!("ai_token_hud_ttl_parse_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let cfg = HudConfig::default();
        let mut scanner = NativeScanner::new_ephemeral();
        let mut recs = Vec::new();
        let mut c_dirty = false;
        let mut a_dirty = false;

        let path = dir.join("sess-ttl.jsonl");
        fs::write(
            &path,
            concat!(
                r#"{"type":"user","timestamp":"2026-12-01T10:00:00Z"}"#, "\n",
                r#"{"type":"assistant","timestamp":"2026-12-01T10:00:02Z","sessionId":"s-ttl","message":{"id":"m5","model":"claude-opus-4-6","usage":{"input_tokens":100,"output_tokens":50,"cache_creation_input_tokens":5000,"cache_creation":{"ephemeral_5m_input_tokens":5000,"ephemeral_1h_input_tokens":0}}}}"#, "\n",
                r#"{"type":"assistant","timestamp":"2026-12-01T10:01:02Z","sessionId":"s-ttl","message":{"id":"m1h","model":"claude-opus-4-6","usage":{"input_tokens":100,"output_tokens":50,"cache_creation_input_tokens":8000,"cache_creation":{"ephemeral_5m_input_tokens":0,"ephemeral_1h_input_tokens":8000}}}}"#, "\n",
            ),
        )
        .unwrap();

        scanner.scan_single_claude_file(&path, &cfg, 0, &mut recs, &mut c_dirty, &mut a_dirty);
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0].cache_ttl_secs, Some(300));
        assert_eq!(recs[1].cache_ttl_secs, Some(3600));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_codex_segmented_rollover_uses_last_token_usage_on_first_event() {
        let dir = std::env::temp_dir().join(format!("ai_token_hud_codex_seg_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let file = dir.join("rollout-2026-12-07T13-15-11-sess1_seg2.jsonl");
        fs::write(
            &file,
            concat!(
                r#"{"timestamp":"2026-12-07T05:15:11.590Z","type":"session_meta","payload":{"id":"sess-seg","cwd":"D:/Code/Demo"}}"#, "\n",
                r#"{"timestamp":"2026-12-07T05:15:11.782Z","type":"event_msg","payload":{"type":"task_started"}}"#, "\n",
                r#"{"timestamp":"2026-12-07T05:15:12.817Z","type":"turn_context","payload":{"model":"gpt-6.1-sol","effort":"high"}}"#, "\n",
                r#"{"timestamp":"2026-12-07T05:15:41.725Z","type":"response_item","payload":{"type":"message"}}"#, "\n",
                r#"{"timestamp":"2026-12-07T05:15:43.245Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":19602648,"cached_input_tokens":12826792,"cache_write_input_tokens":163004,"output_tokens":69229},"last_token_usage":{"input_tokens":37490,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":651}}}}"#, "\n",
                r#"{"timestamp":"2026-12-07T05:15:44.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":19602648,"cached_input_tokens":12826792,"cache_write_input_tokens":163004,"output_tokens":69229},"last_token_usage":{"input_tokens":37490,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":651}}}}"#, "\n",
                r#"{"timestamp":"2026-12-07T05:16:00.000Z","type":"turn_context","payload":{"model":"gpt-6.1-sol","effort":"high"}}"#, "\n",
                r#"{"timestamp":"2026-12-07T05:16:40.000Z","type":"response_item","payload":{"type":"message"}}"#, "\n",
                r#"{"timestamp":"2026-12-07T05:16:41.537Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":19644927,"cached_input_tokens":12862563,"cache_write_input_tokens":163004,"output_tokens":69847},"last_token_usage":{"input_tokens":42279,"cached_input_tokens":35771,"cache_write_input_tokens":0,"output_tokens":618}}}}"#, "\n",
            ),
        )
        .unwrap();

        let cfg = HudConfig::default();
        let mut scanner = NativeScanner::new_ephemeral();
        let mut recs = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_single_codex_file(&file, &cfg, 0, &mut recs, &mut cd, &mut ad);

        assert_eq!(recs.len(), 2, "重复的 token_count 应去重，仅产出 2 条有效回合");
        assert_eq!(recs[0].input_tokens, 37_490);
        assert_eq!(recs[0].output_tokens, 651);
        assert_eq!(recs[0].cache_read_tokens, 0);
        assert_eq!(recs[0].cache_creation_tokens, 0);

        assert_eq!(recs[1].input_tokens, 6_508);
        assert_eq!(recs[1].cache_read_tokens, 35_771);
        assert_eq!(recs[1].cache_creation_tokens, 0);
        assert_eq!(recs[1].output_tokens, 618);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_codex_segmented_rollover_zero_last_token_usage_skips_spike() {
        let dir = std::env::temp_dir().join(format!("ai_token_hud_codex_seg_zero_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let file = dir.join("rollout-2026-12-04T10-20-17-sess2_seg2.jsonl");
        fs::write(
            &file,
            concat!(
                r#"{"timestamp":"2026-12-04T02:20:17.445Z","type":"session_meta","payload":{"id":"sess-zero"}}"#, "\n",
                r#"{"timestamp":"2026-12-04T02:20:17.698Z","type":"event_msg","payload":{"type":"task_started"}}"#, "\n",
                r#"{"timestamp":"2026-12-04T02:20:18.723Z","type":"turn_context","payload":{"model":"gpt-6.1-sol"}}"#, "\n",
                r#"{"timestamp":"2026-12-04T02:20:23.308Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":182972275,"cached_input_tokens":158533670,"cache_write_input_tokens":0,"output_tokens":1490251},"last_token_usage":{"input_tokens":0,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":0}}}}"#, "\n",
                r#"{"timestamp":"2026-12-04T02:20:24.498Z","type":"turn_context","payload":{"model":"gpt-6.1-sol"}}"#, "\n",
                r#"{"timestamp":"2026-12-04T02:20:30.000Z","type":"response_item","payload":{"type":"message"}}"#, "\n",
                r#"{"timestamp":"2026-12-04T02:20:31.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":182975275,"cached_input_tokens":158535670,"cache_write_input_tokens":0,"output_tokens":1490351},"last_token_usage":{"input_tokens":3000,"cached_input_tokens":2000,"cache_write_input_tokens":0,"output_tokens":100}}}}"#, "\n",
            ),
        )
        .unwrap();

        let cfg = HudConfig::default();
        let mut scanner = NativeScanner::new_ephemeral();
        let mut recs = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_single_codex_file(&file, &cfg, 0, &mut recs, &mut cd, &mut ad);

        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].input_tokens, 1000);
        assert_eq!(recs[0].cache_read_tokens, 2000);
        assert_eq!(recs[0].output_tokens, 100);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_codex_compacted_preamble_baseline_not_double_counted() {
        let dir = std::env::temp_dir().join(format!("ai_token_hud_codex_compacted_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let file = dir.join("rollout-2026-12-07T11-55-23-compacted.jsonl");
        fs::write(
            &file,
            concat!(
                r#"{"timestamp":"2026-12-07T03:55:23.218Z","type":"session_meta","payload":{"id":"sess-comp"}}"#, "\n",
                r#"{"timestamp":"2026-12-07T03:55:23.218Z","type":"compacted","payload":{"message":"summary"}}"#, "\n",
                r#"{"timestamp":"2026-12-07T03:55:23.219Z","type":"world_state","payload":{}}"#, "\n",
                r#"{"timestamp":"2026-12-07T03:55:23.219Z","type":"turn_context","payload":{"model":"gpt-6.1-sol"}}"#, "\n",
                r#"{"timestamp":"2026-12-07T03:55:23.219Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":172568,"cached_input_tokens":26026,"cache_write_input_tokens":0,"output_tokens":372},"last_token_usage":{"input_tokens":172568,"cached_input_tokens":26026,"cache_write_input_tokens":0,"output_tokens":372}}}}"#, "\n",
                r#"{"timestamp":"2026-12-07T03:55:23.244Z","type":"event_msg","payload":{"type":"task_started"}}"#, "\n",
                r#"{"timestamp":"2026-12-07T03:55:23.249Z","type":"turn_context","payload":{"model":"gpt-6.1-sol"}}"#, "\n",
                r#"{"timestamp":"2026-12-07T03:55:49.263Z","type":"response_item","payload":{"type":"message"}}"#, "\n",
                r#"{"timestamp":"2026-12-07T03:55:49.564Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":227261,"cached_input_tokens":26026,"cache_write_input_tokens":0,"output_tokens":452},"last_token_usage":{"input_tokens":54693,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":80}}}}"#, "\n",
            ),
        )
        .unwrap();

        let cfg = HudConfig::default();
        let mut scanner = NativeScanner::new_ephemeral();
        let mut recs = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_single_codex_file(&file, &cfg, 0, &mut recs, &mut cd, &mut ad);

        assert_eq!(recs.len(), 1, "compacted 前导基线快照不应重复记账");
        assert_eq!(recs[0].input_tokens, 54_693);
        assert_eq!(recs[0].cache_read_tokens, 0);
        assert_eq!(recs[0].output_tokens, 80);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_codex_subagent_rollout_tagging_and_incremental_persistence() {
        let dir = std::env::temp_dir().join(format!("ai_token_hud_codex_sub_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let parent_id = "01a274de-474e-7b51-b8fb-82e172574881";
        let sub_id = "01a27795-098a-7200-b098-d1101f9c1043";
        let file = dir.join(format!("rollout-2026-12-15T10-43-05-{}.jsonl", sub_id));
        let meta_line = format!(
            r#"{{"timestamp":"2026-12-15T02:43:06.082Z","type":"session_meta","payload":{{"session_id":"{}","id":"{}","parent_thread_id":"{}","source":{{"subagent":{{"other":"guardian"}}}},"thread_source":"guardian_review"}}}}"#,
            parent_id, sub_id, parent_id
        );
        fs::write(
            &file,
            format!(
                "{}\n{}\n{}\n",
                meta_line,
                r#"{"timestamp":"2026-12-15T02:43:06.093Z","type":"event_msg","payload":{"type":"thread_settings_applied","thread_settings":{"model":"gpt-5.6-luna"}}}"#,
                r#"{"timestamp":"2026-12-15T02:43:13.966Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":37840,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":90},"last_token_usage":{"input_tokens":37840,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":90}}}}"#,
            ),
        )
        .unwrap();

        let cfg = HudConfig::default();
        let mut scanner = NativeScanner::new_ephemeral();
        let mut recs = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_single_codex_file(&file, &cfg, 0, &mut recs, &mut cd, &mut ad);

        assert_eq!(recs.len(), 1);
        assert!(recs[0].is_subagent(), "guardian_review 应标记为子代理");
        assert_eq!(recs[0].session_id, parent_id);
        assert_eq!(recs[0].model, "gpt-5.6-luna");

        // 增量追加第二条 token_count，无需重读 session_meta 仍应保持 is_subagent()
        let mut f = fs::OpenOptions::new().append(true).open(&file).unwrap();
        use std::io::Write;
        writeln!(
            f,
            r#"{{"timestamp":"2026-12-15T02:46:22.617Z","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":47400,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":197}},"last_token_usage":{{"input_tokens":9560,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":107}}}}}}}}"#
        )
        .unwrap();
        drop(f);

        let mut recs2 = Vec::new();
        scanner.scan_single_codex_file(&file, &cfg, 0, &mut recs2, &mut cd, &mut ad);
        assert_eq!(recs2.len(), 1);
        assert!(recs2[0].is_subagent(), "增量扫描必须从 cursor.last_msg_id 延续子代理标记");
        assert_eq!(recs2[0].session_id, parent_id);
        assert_eq!(recs2[0].model, "gpt-5.6-luna");
        assert_eq!(recs2[0].input_tokens, 9_560);
        assert_eq!(recs2[0].output_tokens, 107);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_codex_ephemeral_logs_sqlite_dedup_and_incremental() {
        let dir = std::env::temp_dir().join(format!("ai_token_hud_codex_ephem_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let state_db = dir.join("state_5.sqlite");
        {
            let conn = Connection::open(&state_db).unwrap();
            conn.execute_batch("CREATE TABLE threads (id TEXT PRIMARY KEY);").unwrap();
            conn.execute("INSERT INTO threads (id) VALUES (?1)", ["persisted-in-state"]).unwrap();
        }

        let now = Local::now().timestamp();
        let logs_db = dir.join("logs_2.sqlite");
        let _keep_open = Connection::open(&logs_db).unwrap();
        _keep_open.execute_batch("PRAGMA journal_mode = WAL;").unwrap();
        {
            let conn = Connection::open(&logs_db).unwrap();
            conn.execute_batch(
                "CREATE TABLE logs (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    ts INTEGER NOT NULL,
                    target TEXT,
                    feedback_log_body TEXT,
                    thread_id TEXT
                );",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO logs (ts, target, thread_id, feedback_log_body) VALUES (?1, ?2, ?3, ?4)",
                (
                    now - 30,
                    "codex_core::session::turn",
                    "persisted-in-state",
                    "turn{model=gpt-6.3-astra codex.turn.reasoning_effort=medium}: post sampling token usage total_usage_tokens=168103",
                ),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO logs (ts, target, thread_id, feedback_log_body) VALUES (?1, ?2, ?3, ?4)",
                (
                    now - 25,
                    "codex_core::session::turn",
                    "persisted-in-rollout",
                    "turn{model=gpt-5.6-luna codex.turn.reasoning_effort=low}: post sampling token usage total_usage_tokens=37930",
                ),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO logs (ts, target, thread_id, feedback_log_body) VALUES (?1, ?2, ?3, ?4)",
                (
                    now - 20,
                    "codex_core::session::turn",
                    "ephem-terra-1",
                    "turn{review_model=unset model=gpt-6.1-terra codex.turn.reasoning_effort=medium}: post sampling token usage total_usage_tokens=28365",
                ),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO logs (ts, target, thread_id, feedback_log_body) VALUES (?1, ?2, ?3, ?4)",
                (
                    now - 15,
                    "codex_core::session::turn",
                    "ephem-luna-1",
                    "turn{model=gpt-6-luna codex.turn.reasoning_effort=low}: post sampling token usage total_usage_tokens=26245",
                ),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO logs (ts, target, thread_id, feedback_log_body) VALUES (?1, ?2, ?3, ?4)",
                (
                    now - 10,
                    "codex_core::stream_events_utils",
                    "ephem-terra-1",
                    "non turn line should be ignored",
                ),
            )
            .unwrap();
        }

        let mut persisted_set = HashSet::new();
        persisted_set.insert("persisted-in-rollout".to_string());

        let cfg = HudConfig::default();
        let mut scanner = NativeScanner::new_ephemeral();
        let mut recs = Vec::new();
        let mut cd = false;
        let mut ad = false;
        scanner.scan_codex_ephemeral_logs(&dir, &persisted_set, &cfg, 0, &mut recs, &mut cd, &mut ad);

        assert_eq!(recs.len(), 2, "应只提取 2 条未落盘的临时子任务，跳过已持久化会话");
        assert_eq!(recs[0].model, "gpt-6.1-terra");
        assert_eq!(recs[0].reasoning_effort, "medium");
        assert_eq!(recs[0].total_tokens, 28_365);
        assert!(recs[0].is_subagent());
        assert!(recs[0].total_cost_usd > 0.0);

        assert_eq!(recs[1].model, "gpt-6-luna");
        assert_eq!(recs[1].reasoning_effort, "low");
        assert_eq!(recs[1].total_tokens, 26_245);
        assert!(recs[1].is_subagent());

        // 未变更再次扫描应不重复产出
        let mut recs_noop = Vec::new();
        scanner.scan_codex_ephemeral_logs(&dir, &persisted_set, &cfg, 0, &mut recs_noop, &mut cd, &mut ad);
        assert!(recs_noop.is_empty());

        // 追加 1 条新 terra 回合，应仅增量产出 1 条
        {
            let conn = Connection::open(&logs_db).unwrap();
            conn.execute(
                "INSERT INTO logs (ts, target, thread_id, feedback_log_body) VALUES (?1, ?2, ?3, ?4)",
                (
                    now - 5,
                    "codex_core::session::turn",
                    "ephem-terra-1",
                    "turn{model=gpt-6.1-terra codex.turn.reasoning_effort=medium}: post sampling token usage total_usage_tokens=74845 padding_for_size_change_1234567890",
                ),
            )
            .unwrap();
        }

        let mut recs_inc = Vec::new();
        scanner.scan_codex_ephemeral_logs(&dir, &persisted_set, &cfg, 0, &mut recs_inc, &mut cd, &mut ad);
        assert_eq!(recs_inc.len(), 1);
        assert_eq!(recs_inc[0].model, "gpt-6.1-terra");
        assert_eq!(recs_inc[0].total_tokens, 74_845);
        assert!(recs_inc[0].is_subagent());

        drop(_keep_open);
        let _ = fs::remove_dir_all(&dir);
    }
}
