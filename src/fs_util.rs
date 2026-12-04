use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);
static LOG_LOCK: Mutex<()> = Mutex::new(());
const MAX_LOG_BYTES: u64 = 256 * 1024;

fn log_path() -> PathBuf {
    crate::config::HudConfig::app_dir().join("app.log")
}

/// 将单条日志追加到指定文件，超过 `max_bytes` 时轮转为 `<path>.1`
pub fn append_log_to_path(
    path: &Path,
    level: &str,
    scope: &str,
    msg: &str,
    max_bytes: u64,
) {
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    if let Ok(meta) = fs::metadata(path) {
        if meta.len() >= max_bytes {
            let backup = PathBuf::from(format!("{}.1", path.display()));
            let _ = fs::remove_file(&backup);
            let _ = fs::rename(path, &backup);
        }
    }

    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let line = format!("[{}] [{}] [{}] {}\n", ts, level, scope, msg);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
    }
}

/// 记录错误日志到 `~/.ai-token-hud/app.log`（测试期跳过真实目录写入）
pub fn log_error(scope: &str, msg: &str) {
    #[cfg(debug_assertions)]
    eprintln!("[ERROR] [{}] {}", scope, msg);
    if cfg!(test) {
        return;
    }
    append_log_to_path(&log_path(), "ERROR", scope, msg, MAX_LOG_BYTES);
}

/// 记录警告日志到 `~/.ai-token-hud/app.log`（测试期跳过真实目录写入）
pub fn log_warn(scope: &str, msg: &str) {
    #[cfg(debug_assertions)]
    eprintln!("[WARN] [{}] {}", scope, msg);
    if cfg!(test) {
        return;
    }
    append_log_to_path(&log_path(), "WARN", scope, msg, MAX_LOG_BYTES);
}

#[cfg(target_os = "windows")]
fn restrict_file_to_current_user(path: &Path) -> Result<(), String> {
    use core::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_USER: u32 = 1;
    const SDDL_REVISION_1: u32 = 1;
    const SE_FILE_OBJECT: u32 = 1;
    const DACL_SECURITY_INFORMATION: u32 = 0x0000_0004;
    const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;

    #[repr(C)]
    struct SidAndAttributes {
        sid: *mut c_void,
        attributes: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn CloseHandle(hObject: isize) -> i32;
        fn LocalFree(hMem: *mut c_void) -> *mut c_void;
        fn GetLastError() -> u32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(
            ProcessHandle: isize,
            DesiredAccess: u32,
            TokenHandle: *mut isize,
        ) -> i32;
        fn GetTokenInformation(
            TokenHandle: isize,
            TokenInformationClass: u32,
            TokenInformation: *mut u8,
            TokenInformationLength: u32,
            ReturnLength: *mut u32,
        ) -> i32;
        fn ConvertSidToStringSidW(Sid: *mut c_void, StringSid: *mut *mut u16) -> i32;
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            StringSecurityDescriptor: *const u16,
            StringSDRevision: u32,
            SecurityDescriptor: *mut *mut c_void,
            SecurityDescriptorSize: *mut u32,
        ) -> i32;
        fn GetSecurityDescriptorDacl(
            pSecurityDescriptor: *mut c_void,
            lpbDaclPresent: *mut i32,
            pDacl: *mut *mut c_void,
            lpbDaclDefaulted: *mut i32,
        ) -> i32;
        fn SetNamedSecurityInfoW(
            pObjectName: *const u16,
            ObjectType: u32,
            SecurityInfo: u32,
            psidOwner: *mut c_void,
            psidGroup: *mut c_void,
            pDacl: *mut c_void,
            pSacl: *mut c_void,
        ) -> u32;
    }

    struct HandleGuard(isize);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    struct LocalMemGuard(*mut c_void);
    impl Drop for LocalMemGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = LocalFree(self.0);
                }
            }
        }
    }

    unsafe {
        let mut token: isize = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(format!("OpenProcessToken failed: {}", GetLastError()));
        }
        let _token_guard = HandleGuard(token);

        let mut needed: u32 = 0;
        let _ = GetTokenInformation(token, TOKEN_USER, core::ptr::null_mut(), 0, &mut needed);
        if needed == 0 {
            return Err(format!("GetTokenInformation size failed: {}", GetLastError()));
        }
        let mut buf = vec![0u8; needed as usize];
        if GetTokenInformation(token, TOKEN_USER, buf.as_mut_ptr(), needed, &mut needed) == 0 {
            return Err(format!("GetTokenInformation failed: {}", GetLastError()));
        }
        if buf.len() < core::mem::size_of::<SidAndAttributes>() {
            return Err("TokenUser buffer truncated".to_string());
        }
        let sid = (*(buf.as_ptr().cast::<SidAndAttributes>())).sid;
        if sid.is_null() {
            return Err("TokenUser SID is null".to_string());
        }

        let mut sid_wptr: *mut u16 = core::ptr::null_mut();
        if ConvertSidToStringSidW(sid, &mut sid_wptr) == 0 || sid_wptr.is_null() {
            return Err(format!("ConvertSidToStringSidW failed: {}", GetLastError()));
        }
        let _sid_guard = LocalMemGuard(sid_wptr.cast::<c_void>());

        let mut len = 0usize;
        while *sid_wptr.add(len) != 0 {
            len += 1;
        }
        let sid_str = String::from_utf16_lossy(core::slice::from_raw_parts(sid_wptr, len));
        let sddl = format!("D:P(A;;FA;;;{})", sid_str);
        let sddl_wide: Vec<u16> = sddl.encode_utf16().chain(core::iter::once(0)).collect();

        let mut sd: *mut c_void = core::ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_wide.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            core::ptr::null_mut(),
        ) == 0
            || sd.is_null()
        {
            return Err(format!(
                "ConvertStringSecurityDescriptorToSecurityDescriptorW failed: {}",
                GetLastError()
            ));
        }
        let _sd_guard = LocalMemGuard(sd);

        let mut dacl_present: i32 = 0;
        let mut dacl: *mut c_void = core::ptr::null_mut();
        let mut dacl_defaulted: i32 = 0;
        if GetSecurityDescriptorDacl(sd, &mut dacl_present, &mut dacl, &mut dacl_defaulted) == 0
            || dacl_present == 0
            || dacl.is_null()
        {
            return Err(format!("GetSecurityDescriptorDacl failed: {}", GetLastError()));
        }

        let path_wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(core::iter::once(0))
            .collect();
        let status = SetNamedSecurityInfoW(
            path_wide.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            dacl,
            core::ptr::null_mut(),
        );
        if status != 0 {
            return Err(format!("SetNamedSecurityInfoW failed with code {}", status));
        }
    }
    Ok(())
}

/// 原子写入本地文件（先写同目录唯一临时文件再重命名；`sensitive` 时收紧文件权限）
pub fn atomic_write_file(path: &Path, content: &str, sensitive: bool) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建目录失败 ({}): {}", parent.display(), e))?;
    }

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = path.with_file_name(format!(
        "{}.ai-token-hud.tmp.{}.{}",
        file_name,
        std::process::id(),
        seq
    ));

    if let Err(e) = fs::write(&tmp_path, content.as_bytes()) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("写入临时文件失败 ({}): {}", tmp_path.display(), e));
    }

    #[cfg(unix)]
    if sensitive {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(target_os = "windows")]
    if sensitive {
        if let Err(e) = restrict_file_to_current_user(&tmp_path) {
            log_warn("fs_util", &format!("设置敏感文件权限失败 ({}): {}", tmp_path.display(), e));
        }
    }

    let used_fallback = match fs::rename(&tmp_path, path) {
        Ok(()) => false,
        Err(rename_err) => {
            // Windows 上跨卷或偶发占锁时回退直写并清理临时文件
            let write_res = fs::write(path, content.as_bytes());
            let _ = fs::remove_file(&tmp_path);
            write_res.map_err(|e| {
                format!(
                    "写入配置文件失败 ({}): {} (rename: {})",
                    path.display(),
                    e,
                    rename_err
                )
            })?;
            true
        }
    };

    #[cfg(unix)]
    if sensitive {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(target_os = "windows")]
    if sensitive && used_fallback {
        if let Err(e) = restrict_file_to_current_user(path) {
            log_warn("fs_util", &format!("设置敏感文件权限失败 ({}): {}", path.display(), e));
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = used_fallback;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_atomic_write_file_creates_overwrites_and_cleans_tmp() {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_fs_util_atomic_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let target = dir.join("nested").join("config.json");
        atomic_write_file(&target, "{\"v\":1}", false).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "{\"v\":1}");

        atomic_write_file(&target, "{\"v\":2,\"secret\":\"ok\"}", true).unwrap();
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "{\"v\":2,\"secret\":\"ok\"}"
        );

        let entries: Vec<String> = fs::read_dir(target.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries, vec!["config.json".to_string()]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_rotating_log_appends_and_rotates() {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_fs_util_log_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let log_file = dir.join("app.log");
        let backup = dir.join("app.log.1");

        append_log_to_path(&log_file, "ERROR", "test", "first-message-long-enough-for-rotation", 64);
        assert!(log_file.exists());
        assert!(!backup.exists());

        // 再追加两次触发超过 64 字节上限的轮转
        append_log_to_path(&log_file, "ERROR", "test", "second-message-long-enough-for-rotation", 64);
        append_log_to_path(&log_file, "WARN", "test", "third-message", 64);

        assert!(backup.exists(), "超过阈值后应轮转产生 app.log.1");
        let cur = fs::read_to_string(&log_file).unwrap();
        assert!(cur.contains("[WARN] [test] third-message"));

        let _ = fs::remove_dir_all(&dir);
    }
}
