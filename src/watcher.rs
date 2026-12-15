use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};

/// 基于操作系统原生文件系统事件 (Windows ReadDirectoryChangesW / Linux inotify) 的多源变更监控器
/// 支持同时监控 CC Switch 数据库与各 AI 工具的原生会话目录 (Claude, Antigravity, Codex, Copilot, OpenCode, Gemini CLI, DeepSeek Harness)
pub struct DbWatcher {
    _watcher: Option<RecommendedWatcher>,
    pub changed: Arc<AtomicBool>,
    pub watched_paths: Vec<PathBuf>,
}

impl DbWatcher {
    pub fn new<F>(db_path: &Path, on_change: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        let changed = Arc::new(AtomicBool::new(false));
        let changed_clone = changed.clone();

        let mut watch_dirs: Vec<(PathBuf, bool)> = Vec::new();
        let mut push_watch_dir = |dir: PathBuf, recursive: bool| {
            if dir.exists() && !watch_dirs.iter().any(|(existing, _)| existing == &dir) {
                watch_dirs.push((dir, recursive));
            }
        };

        // 1. CC Switch 数据库目录
        if let Some(p) = db_path.parent() {
            push_watch_dir(p.to_path_buf(), false); // non-recursive for db directory
        }

        // 2. 原生 Claude Code 会话目录
        if let Some(home) = dirs::home_dir() {
            push_watch_dir(home.join(".claude").join("projects"), true);

            // 3. 原生 Antigravity 会话目录 (包含桌面与 CLI)
            push_watch_dir(home.join(".gemini").join("antigravity").join("brain"), true);
            push_watch_dir(home.join(".gemini").join("antigravity-cli").join("brain"), true);

            // 4. Gemini CLI 会话目录 (~/.gemini/tmp)
            push_watch_dir(home.join(".gemini").join("tmp"), true);

            // 5. 原生 Codex 会话目录及日志库 (~/.codex/logs_*.sqlite*)
            push_watch_dir(home.join(".codex").join("sessions"), true);
            push_watch_dir(home.join(".codex"), false);

            // 6. GitHub Copilot 原生会话目录
            push_watch_dir(home.join(".copilot").join("session-state"), true);

            // 7. OpenCode 本地会话与数据库目录 (含 XDG_DATA_HOME / APPDATA / LOCALAPPDATA)
            push_watch_dir(home.join(".local").join("share").join("opencode"), true);
            push_watch_dir(home.join(".opencode"), true);

            // 8. DeepSeek Harness 原生会话目录 (~/.dsh/sessions)
            push_watch_dir(home.join(".dsh").join("sessions"), true);
        }
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.trim().is_empty()
        {
            push_watch_dir(PathBuf::from(xdg).join("opencode"), true);
        }
        if let Some(local_data) = dirs::data_local_dir() {
            push_watch_dir(local_data.join("opencode"), true);
        }
        if let Some(roaming_data) = dirs::data_dir() {
            push_watch_dir(roaming_data.join("opencode"), true);
        }

        let watcher_res = RecommendedWatcher::new(
            move |res: Result<Event, notify::Error>| {
                if let Ok(event) = res {
                    let has_valid_file = event.paths.iter().any(|p| Self::is_relevant_watched_file(p));

                    // 合并高频突发事件，仅在 false -> true 跃迁时唤醒 UI 线程
                    if has_valid_file && !changed_clone.swap(true, Ordering::SeqCst) {
                        on_change();
                    }
                }
            },
            Config::default(),
        );

        let mut watcher_opt = None;
        let mut successfully_watched = Vec::new();

        if let Ok(mut w) = watcher_res {
            for (dir, recursive) in &watch_dirs {
                let mode = if *recursive {
                    RecursiveMode::Recursive
                } else {
                    RecursiveMode::NonRecursive
                };
                if w.watch(dir, mode).is_ok() {
                    successfully_watched.push(dir.clone());
                }
            }
            watcher_opt = Some(w);
        }

        Self {
            _watcher: watcher_opt,
            changed,
            watched_paths: successfully_watched,
        }
    }

    /// 过滤需要触发同步的文件名：放行 opencode.db 与 opencode.db-wal，严禁放行 -shm（防止只读连接自触发）
    pub(crate) fn is_relevant_watched_file(path: &Path) -> bool {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            == Some(".codex")
        {
            return name.starts_with("logs_")
                && (name.ends_with(".sqlite") || name.ends_with(".sqlite-wal"));
        }
        name.starts_with("cc-switch.db")
            || name == "opencode.db"
            || name == "opencode.db-wal"
            || (name.starts_with("logs_")
                && (name.ends_with(".sqlite") || name.ends_with(".sqlite-wal")))
            || name.ends_with(".jsonl")
            || name.ends_with(".zst")
            || name.ends_with(".zstd")
            || name.ends_with(".json")
            || name.ends_with(".yaml")
    }

    /// 消费当前的变更状态标记
    pub fn take_change(&self) -> bool {
        self.changed.swap(false, Ordering::SeqCst)
    }

    /// 当前是否处于操作系统文件事件常驻监听中
    pub fn is_watching(&self) -> bool {
        self._watcher.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn test_db_watcher_event_trigger() {
        let temp_dir = std::env::temp_dir().join(format!("ai_token_hud_watcher_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);
        let test_db = temp_dir.join("cc-switch.db");
        fs::write(&test_db, b"initial").unwrap();

        let triggered = Arc::new(AtomicBool::new(false));
        let triggered_clone = triggered.clone();

        let watcher = DbWatcher::new(&test_db, move || {
            triggered_clone.store(true, Ordering::SeqCst);
        });

        assert!(watcher.is_watching());

        thread::sleep(Duration::from_millis(100));
        fs::write(&test_db, b"modified data").unwrap();

        let mut got_event = false;
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(50));
            if watcher.take_change() || triggered.load(Ordering::SeqCst) {
                got_event = true;
                break;
            }
        }

        assert!(got_event, "File modification event should be triggered by OS watcher");
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_opencode_wal_triggers_and_shm_ignored() {
        assert!(DbWatcher::is_relevant_watched_file(Path::new("/tmp/opencode.db")));
        assert!(DbWatcher::is_relevant_watched_file(Path::new("/tmp/opencode.db-wal")));
        assert!(DbWatcher::is_relevant_watched_file(Path::new("/tmp/session.v4.jsonl.zstd")));
        assert!(!DbWatcher::is_relevant_watched_file(Path::new("/tmp/opencode.db-shm")));
        assert!(DbWatcher::is_relevant_watched_file(Path::new("/home/u/.codex/logs_2.sqlite")));
        assert!(DbWatcher::is_relevant_watched_file(Path::new("/home/u/.codex/logs_2.sqlite-wal")));
        assert!(!DbWatcher::is_relevant_watched_file(Path::new("/home/u/.codex/logs_2.sqlite-shm")));
        assert!(!DbWatcher::is_relevant_watched_file(Path::new("/home/u/.codex/.codex-global-state.json")));

        let temp_dir = std::env::temp_dir().join(format!(
            "ai_token_hud_watcher_wal_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();
        let marker_db = temp_dir.join("cc-switch.db");
        fs::write(&marker_db, b"init").unwrap();

        let watcher = DbWatcher::new(&marker_db, || {});
        assert!(watcher.is_watching());
        thread::sleep(Duration::from_millis(120));
        let _ = watcher.take_change();

        // 写入 -shm 不应触发事件
        fs::write(temp_dir.join("opencode.db-shm"), b"shm-noise").unwrap();
        thread::sleep(Duration::from_millis(200));
        assert!(
            !watcher.take_change(),
            "opencode.db-shm modifications must not trigger watcher"
        );

        // 写入 -wal 应触发事件
        fs::write(temp_dir.join("opencode.db-wal"), b"wal-frame").unwrap();
        let mut got_wal = false;
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(50));
            if watcher.take_change() {
                got_wal = true;
                break;
            }
        }
        assert!(got_wal, "opencode.db-wal modification should trigger watcher");
        let _ = fs::remove_dir_all(&temp_dir);
    }
}
