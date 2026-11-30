use std::cmp::Ordering;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use serde_json::Value;

use crate::http_client;

pub const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/WuDuKangBaZi/ai-token-hud/releases/latest";
pub const RELEASES_PAGE_URL: &str = "https://github.com/WuDuKangBaZi/ai-token-hud/releases";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
/// 启动自动检查冷却时间（6 小时，避免触发 GitHub 匿名 API 60 次/小时限流）
pub const AUTO_CHECK_COOLDOWN_SECS: i64 = 6 * 3600;
const MIN_VALID_BINARY_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub download_url: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub name: String,
    pub body: String,
    pub html_url: String,
    pub asset: Option<ReleaseAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    UpToDate { latest_tag: String },
    Available(ReleaseInfo),
}

#[derive(Debug, Clone, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate { latest_tag: String },
    Available(ReleaseInfo),
    Downloading {
        info: ReleaseInfo,
        downloaded: u64,
        total: Option<u64>,
    },
    Extracting { info: ReleaseInfo },
    Replacing { info: ReleaseInfo },
    Restarting { info: ReleaseInfo },
    Error {
        info: Option<ReleaseInfo>,
        message: String,
    },
}

impl UpdateState {
    pub fn info(&self) -> Option<&ReleaseInfo> {
        match self {
            UpdateState::Available(i)
            | UpdateState::Downloading { info: i, .. }
            | UpdateState::Extracting { info: i }
            | UpdateState::Replacing { info: i }
            | UpdateState::Restarting { info: i } => Some(i),
            UpdateState::Error { info, .. } => info.as_ref(),
            _ => None,
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            UpdateState::Checking
                | UpdateState::Downloading { .. }
                | UpdateState::Extracting { .. }
                | UpdateState::Replacing { .. }
                | UpdateState::Restarting { .. }
        )
    }
}

#[derive(Debug, Clone)]
pub enum UpdateEvent {
    CheckDone {
        manual: bool,
        result: Result<UpdateCheckOutcome, String>,
    },
    Downloading {
        downloaded: u64,
        total: Option<u64>,
    },
    Extracting,
    Replacing,
    ReadyToRestart {
        exe_path: PathBuf,
    },
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

pub fn normalize_tag(tag: &str) -> String {
    let trimmed = tag.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let bare = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    format!("v{}", bare)
}

/// 严格解析 SemVer (`[v]MAJOR.MINOR[.PATCH][-PRERELEASE][+BUILD]`)
pub fn parse_semver(raw: &str) -> Option<SemVer> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let without_build = without_v.split('+').next()?.trim();
    if without_build.is_empty() {
        return None;
    }

    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) => {
            if p.trim().is_empty() {
                return None;
            }
            (c, Some(p.trim().to_string()))
        }
        None => (without_build, None),
    };

    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = match parts.next() {
        Some(p) => p.parse::<u64>().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }

    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut it_a = a.split('.');
    let mut it_b = b.split('.');
    loop {
        match (it_a.next(), it_b.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(sa), Some(sb)) => {
                let ord = match (sa.parse::<u64>(), sb.parse::<u64>()) {
                    (Ok(na), Ok(nb)) => na.cmp(&nb),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => sa.cmp(sb),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

pub fn compare_semver(a: &str, b: &str) -> Option<Ordering> {
    let va = parse_semver(a)?;
    let vb = parse_semver(b)?;

    let core_ord = (va.major, va.minor, va.patch).cmp(&(vb.major, vb.minor, vb.patch));
    if core_ord != Ordering::Equal {
        return Some(core_ord);
    }

    Some(match (&va.pre, &vb.pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(pa), Some(pb)) => compare_prerelease(pa, pb),
    })
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    compare_semver(candidate, current) == Some(Ordering::Greater)
}

pub fn should_auto_check(auto_enabled: bool, last_ts: Option<i64>, now_ts: i64) -> bool {
    if !auto_enabled {
        return false;
    }
    match last_ts {
        None => true,
        Some(prev) => now_ts.saturating_sub(prev) >= AUTO_CHECK_COOLDOWN_SECS,
    }
}

fn arch_keywords(target_arch: &str) -> &'static [&'static str] {
    match target_arch {
        "x86_64" | "amd64" | "x64" => &["x86_64", "amd64", "x64"],
        "aarch64" | "arm64" => &["aarch64", "arm64"],
        "x86" | "i686" => &["x86", "i686", "386"],
        _ => &[],
    }
}

fn is_ignored_auxiliary_asset(lower_name: &str) -> bool {
    lower_name.ends_with(".sha256")
        || lower_name.ends_with(".sha512")
        || lower_name.ends_with(".sig")
        || lower_name.ends_with(".asc")
        || lower_name.ends_with(".txt")
        || lower_name.ends_with(".pdb")
}

/// 按当前操作系统与架构筛选最匹配的 GitHub Release 资产
pub fn select_platform_asset<'a>(
    assets: &'a [ReleaseAsset],
    target_os: &str,
    target_arch: &str,
) -> Option<&'a ReleaseAsset> {
    let arch_kws = arch_keywords(target_arch);
    let matches_arch = |lower: &str| -> bool {
        arch_kws.is_empty() || arch_kws.iter().any(|k| lower.contains(k))
    };

    let candidates: Vec<&ReleaseAsset> = assets
        .iter()
        .filter(|a| {
            let l = a.name.to_ascii_lowercase();
            !a.download_url.trim().is_empty() && !is_ignored_auxiliary_asset(&l)
        })
        .collect();

    if target_os == "windows" {
        let is_win = |l: &str| l.contains("windows") || l.contains("win64") || l.contains("win32");
        if let Some(a) = candidates
            .iter()
            .find(|a| {
                let l = a.name.to_ascii_lowercase();
                l.ends_with(".zip") && is_win(&l) && matches_arch(&l)
            })
        {
            return Some(a);
        }
        if let Some(a) = candidates.iter().find(|a| {
            let l = a.name.to_ascii_lowercase();
            l.ends_with(".zip") && is_win(&l)
        }) {
            return Some(a);
        }
        if let Some(a) = candidates.iter().find(|a| {
            let l = a.name.to_ascii_lowercase();
            l.ends_with(".exe") && matches_arch(&l)
        }) {
            return Some(a);
        }
        if let Some(a) = candidates
            .iter()
            .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
        {
            return Some(a);
        }
        return None;
    }

    if target_os == "linux" {
        let is_linux = |l: &str| l.contains("linux");
        let is_tar_gz = |l: &str| l.ends_with(".tar.gz") || l.ends_with(".tgz");
        if let Some(a) = candidates.iter().find(|a| {
            let l = a.name.to_ascii_lowercase();
            is_tar_gz(&l) && is_linux(&l) && matches_arch(&l)
        }) {
            return Some(a);
        }
        if let Some(a) = candidates.iter().find(|a| {
            let l = a.name.to_ascii_lowercase();
            is_tar_gz(&l) && is_linux(&l)
        }) {
            return Some(a);
        }
        if let Some(a) = candidates.iter().find(|a| {
            let l = a.name.to_ascii_lowercase();
            l.ends_with(".zip") && is_linux(&l) && matches_arch(&l)
        }) {
            return Some(a);
        }
        if let Some(a) = candidates.iter().find(|a| {
            let l = a.name.to_ascii_lowercase();
            l.ends_with(".zip") && is_linux(&l)
        }) {
            return Some(a);
        }
        // 独立可执行文件兜底（排除包格式与 Windows 产物）
        if let Some(a) = candidates.iter().find(|a| {
            let l = a.name.to_ascii_lowercase();
            is_linux(&l)
                && matches_arch(&l)
                && !l.ends_with(".deb")
                && !l.ends_with(".rpm")
                && !l.ends_with(".appimage")
                && !l.ends_with(".exe")
        }) {
            return Some(a);
        }
        return None;
    }

    None
}

pub fn parse_release_json(
    bytes: &[u8],
    target_os: &str,
    target_arch: &str,
) -> Result<ReleaseInfo, String> {
    let val: Value = serde_json::from_slice(bytes)
        .map_err(|e| format!("解析 GitHub Release JSON 失败: {}", e))?;

    let tag_raw = val
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "GitHub Release 响应缺少 tag_name".to_string())?;
    let tag_name = normalize_tag(tag_raw);

    let name = val
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| tag_name.clone());

    let body = val
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let html_url = val
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| RELEASES_PAGE_URL.to_string());

    let mut assets = Vec::new();
    if let Some(arr) = val.get("assets").and_then(|v| v.as_array()) {
        for item in arr {
            let asset_name = item
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            let download_url = item
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            let size = item.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            if !asset_name.is_empty() && !download_url.is_empty() {
                assets.push(ReleaseAsset {
                    name: asset_name,
                    download_url,
                    size,
                });
            }
        }
    }

    let matched = select_platform_asset(&assets, target_os, target_arch).cloned();
    Ok(ReleaseInfo {
        tag_name,
        name,
        body,
        html_url,
        asset: matched,
    })
}

/// 查询 GitHub Releases latest 并与当前版本号对比
pub fn check_latest_release(current_version: &str) -> Result<UpdateCheckOutcome, String> {
    let bytes = http_client::get_bytes_with_headers(
        LATEST_RELEASE_API,
        &[
            ("Accept", "application/vnd.github+json"),
            ("X-GitHub-Api-Version", "2022-11-28"),
        ],
        10,
    )?;
    let info = parse_release_json(&bytes, std::env::consts::OS, std::env::consts::ARCH)?;
    if is_newer_version(current_version, &info.tag_name) {
        Ok(UpdateCheckOutcome::Available(info))
    } else {
        Ok(UpdateCheckOutcome::UpToDate {
            latest_tag: info.tag_name,
        })
    }
}

/// 校验新可执行文件的最小长度与平台魔数头（Windows `MZ`，Linux `\x7fELF`）
pub fn validate_binary_magic(path: &Path, target_os: &str, min_bytes: u64) -> Result<(), String> {
    let meta = fs::metadata(path)
        .map_err(|e| format!("无法读取新程序文件属性 ({}): {}", path.display(), e))?;
    if meta.len() < min_bytes {
        return Err(format!(
            "新可执行文件体积异常过小 ({} 字节)，已中止替换",
            meta.len()
        ));
    }
    let mut f = fs::File::open(path)
        .map_err(|e| format!("无法打开新程序文件 ({}): {}", path.display(), e))?;
    let mut head = [0u8; 4];
    let n = f
        .read(&mut head)
        .map_err(|e| format!("读取文件头魔数失败: {}", e))?;

    match target_os {
        "windows" => {
            if n < 2 || &head[..2] != b"MZ" {
                return Err("下载文件不是有效的 Windows PE 可执行文件 (缺少 MZ 头)".to_string());
            }
        }
        "linux" => {
            if n < 4 || &head[..4] != b"\x7fELF" {
                return Err("下载文件不是有效的 Linux ELF 可执行文件 (缺少 ELF 头)".to_string());
            }
        }
        _ => {}
    }
    Ok(())
}

/// 从下载的安装包中提取目标可执行文件（支持 `.zip`、`.tar.gz`/`.tgz`、裸可执行文件）
pub fn extract_binary_from_asset(
    asset_path: &Path,
    asset_name: &str,
    extract_dir: &Path,
    target_os: &str,
) -> Result<PathBuf, String> {
    fs::create_dir_all(extract_dir)
        .map_err(|e| format!("创建解压目录失败 ({}): {}", extract_dir.display(), e))?;

    let lower = asset_name.to_ascii_lowercase();
    let expected_name = if target_os == "windows" {
        "ai-token-hud.exe"
    } else {
        "ai-token-hud"
    };

    if lower.ends_with(".zip") {
        let file = fs::File::open(asset_path)
            .map_err(|e| format!("打开 ZIP 安装包失败: {}", e))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| format!("解析 ZIP 安装包失败: {}", e))?;

        let mut target_idx: Option<usize> = None;
        for i in 0..archive.len() {
            let entry = archive
                .by_index(i)
                .map_err(|e| format!("读取 ZIP 条目失败: {}", e))?;
            if entry.is_dir() {
                continue;
            }
            let Some(fname) = entry
                .enclosed_name()
                .and_then(|p| p.file_name().and_then(|n| n.to_str()).map(|s| s.to_string()))
            else {
                continue;
            };
            if fname.eq_ignore_ascii_case(expected_name) {
                target_idx = Some(i);
                break;
            }
            if target_os == "windows"
                && fname.to_ascii_lowercase().ends_with(".exe")
                && target_idx.is_none()
            {
                target_idx = Some(i);
            }
        }

        let idx = target_idx.ok_or_else(|| {
            format!("ZIP 压缩包内未找到可执行文件 ({})", expected_name)
        })?;
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| format!("提取 ZIP 条目失败: {}", e))?;
        let out_path = extract_dir.join(expected_name);
        let mut out_file = fs::File::create(&out_path)
            .map_err(|e| format!("创建解压文件失败: {}", e))?;
        std::io::copy(&mut entry, &mut out_file)
            .map_err(|e| format!("解压写入失败: {}", e))?;
        return Ok(out_path);
    }

    if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        let file = fs::File::open(asset_path)
            .map_err(|e| format!("打开 tar.gz 安装包失败: {}", e))?;
        let gz = flate2::read::GzDecoder::new(file);
        let mut archive = tar::Archive::new(gz);
        let entries = archive
            .entries()
            .map_err(|e| format!("读取 tar.gz 归档失败: {}", e))?;

        for entry_res in entries {
            let mut entry = entry_res.map_err(|e| format!("读取 tar 条目失败: {}", e))?;
            if !entry.header().entry_type().is_file() {
                continue;
            }
            let path = entry
                .path()
                .map_err(|e| format!("读取 tar 路径失败: {}", e))?;
            let fname = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("");
            if fname.eq_ignore_ascii_case(expected_name) {
                let out_path = extract_dir.join(expected_name);
                let mut out_file = fs::File::create(&out_path)
                    .map_err(|e| format!("创建解压文件失败: {}", e))?;
                std::io::copy(&mut entry, &mut out_file)
                    .map_err(|e| format!("解压写入失败: {}", e))?;
                return Ok(out_path);
            }
        }
        return Err(format!(
            "tar.gz 压缩包内未找到可执行文件 ({})",
            expected_name
        ));
    }

    let out_path = extract_dir.join(expected_name);
    if asset_path != out_path {
        fs::copy(asset_path, &out_path)
            .map_err(|e| format!("复制可执行文件失败: {}", e))?;
    }
    Ok(out_path)
}

pub fn old_backup_path(current_exe: &Path) -> PathBuf {
    let fname = current_exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("ai-token-hud.exe");
    current_exe.with_file_name(format!("{}.old", fname))
}

pub fn cleanup_old_binary_at(current_exe: &Path) {
    let old_path = old_backup_path(current_exe);
    if old_path.exists() {
        let _ = fs::remove_file(&old_path);
    }
}

pub fn cleanup_old_binary_on_startup() {
    if cfg!(test) {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        cleanup_old_binary_at(&exe);
    }
}

fn check_dir_writable(dir: &Path) -> Result<(), String> {
    let probe = dir.join(format!(".ai-token-hud-perm-probe-{}", std::process::id()));
    fs::write(&probe, b"probe").map_err(|e| {
        format!(
            "当前程序目录无写入权限 ({}): {}。请手动下载覆盖更新",
            dir.display(),
            e
        )
    })?;
    let _ = fs::remove_file(&probe);
    Ok(())
}

/// 安全替换当前可执行文件（带权限预检、Linux 原子重命名与 Windows `.old` 回滚保护）
pub fn replace_binary_safely(
    current_exe: &Path,
    new_binary: &Path,
    target_os: &str,
) -> Result<(), String> {
    let exe_dir = current_exe
        .parent()
        .ok_or_else(|| "无法确定当前程序所在目录".to_string())?;
    check_dir_writable(exe_dir)?;

    if target_os == "windows" {
        let old_path = old_backup_path(current_exe);
        if old_path.exists() {
            fs::remove_file(&old_path).map_err(|e| {
                format!(
                    "无法清理旧版备份文件 ({}): {}，请关闭占用进程或手动更新",
                    old_path.display(),
                    e
                )
            })?;
        }

        if current_exe.exists() {
            fs::rename(current_exe, &old_path).map_err(|e| {
                format!("无法重命名当前程序文件 ({}): {}", current_exe.display(), e)
            })?;
        }

        // 先尝试同卷原子移动，跨卷时回退 copy；若失败立即回滚 .old -> 原路径
        let install_res = match fs::rename(new_binary, current_exe) {
            Ok(()) => Ok(()),
            Err(_) => fs::copy(new_binary, current_exe).map(|_| ()),
        };
        if let Err(e) = install_res {
            if old_path.exists() && !current_exe.exists() {
                let _ = fs::rename(&old_path, current_exe);
            }
            return Err(format!("写入新版本程序失败（已自动回滚原文件）: {}", e));
        }
        Ok(())
    } else {
        let fname = current_exe
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("ai-token-hud");
        let staged = exe_dir.join(format!(".{}.update.tmp.{}", fname, std::process::id()));
        if let Err(e) = fs::copy(new_binary, &staged) {
            let _ = fs::remove_file(&staged);
            return Err(format!("复制新版本程序失败: {}", e));
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(e) = fs::set_permissions(&staged, fs::Permissions::from_mode(0o755)) {
                let _ = fs::remove_file(&staged);
                return Err(format!("设置新程序可执行权限失败: {}", e));
            }
        }

        if let Err(e) = fs::rename(&staged, current_exe) {
            let _ = fs::remove_file(&staged);
            return Err(format!("原子替换可执行文件失败: {}", e));
        }
        Ok(())
    }
}

/// 后台工作线程执行：下载 -> 解压 -> 校验魔数 -> 安全替换 -> 通知 UI 重启
pub fn download_and_install_update<F>(info: &ReleaseInfo, mut emit: F)
where
    F: FnMut(UpdateEvent),
{
    let Some(asset) = info.asset.as_ref() else {
        emit(UpdateEvent::Failed {
            message: "当前 Release 未包含适配本机平台的安装包，请前往 GitHub 手动下载".to_string(),
        });
        return;
    };

    let work_dir = std::env::temp_dir().join(format!(
        "ai-token-hud-update-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&work_dir);
    if let Err(e) = fs::create_dir_all(&work_dir) {
        emit(UpdateEvent::Failed {
            message: format!("创建更新临时目录失败: {}", e),
        });
        return;
    }

    let safe_asset_name = Path::new(&asset.name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("update_asset");
    let archive_path = work_dir.join(safe_asset_name);

    let dl_res = http_client::download_to_file_with_progress(
        &asset.download_url,
        &[("Accept", "application/octet-stream")],
        &archive_path,
        180,
        http_client::MAX_DOWNLOAD_BYTES,
        |downloaded, total| {
            emit(UpdateEvent::Downloading {
                downloaded,
                total: total.or((asset.size > 0).then_some(asset.size)),
            });
        },
    );

    if let Err(e) = dl_res {
        let _ = fs::remove_dir_all(&work_dir);
        emit(UpdateEvent::Failed { message: e });
        return;
    }

    emit(UpdateEvent::Extracting);
    let extract_dir = work_dir.join("extracted");
    let extracted_bin = match extract_binary_from_asset(
        &archive_path,
        safe_asset_name,
        &extract_dir,
        std::env::consts::OS,
    ) {
        Ok(p) => p,
        Err(e) => {
            let _ = fs::remove_dir_all(&work_dir);
            emit(UpdateEvent::Failed { message: e });
            return;
        }
    };

    if let Err(e) = validate_binary_magic(&extracted_bin, std::env::consts::OS, MIN_VALID_BINARY_BYTES) {
        let _ = fs::remove_dir_all(&work_dir);
        emit(UpdateEvent::Failed { message: e });
        return;
    }

    emit(UpdateEvent::Replacing);
    let current_exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            let _ = fs::remove_dir_all(&work_dir);
            emit(UpdateEvent::Failed {
                message: format!("获取当前可执行文件路径失败: {}", e),
            });
            return;
        }
    };

    if let Err(e) = replace_binary_safely(&current_exe, &extracted_bin, std::env::consts::OS) {
        let _ = fs::remove_dir_all(&work_dir);
        emit(UpdateEvent::Failed { message: e });
        return;
    }

    let _ = fs::remove_dir_all(&work_dir);
    emit(UpdateEvent::ReadyToRestart {
        exe_path: current_exe,
    });
}

/// 截断整理更新日志摘要用于 UI 横幅展示
pub fn summarize_release_notes(body: &str, max_lines: usize) -> String {
    let lines: Vec<String> = body
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .take(max_lines.max(1))
        .map(|l| {
            if l.chars().count() > 110 {
                let head: String = l.chars().take(107).collect();
                format!("{}...", head)
            } else {
                l.to_string()
            }
        })
        .collect();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn test_semver_parsing_and_comparison() {
        assert_eq!(compare_semver("v0.3.0", "0.3.0"), Some(Ordering::Equal));
        assert_eq!(compare_semver("0.2.10", "0.2.9"), Some(Ordering::Greater));
        assert_eq!(compare_semver("v0.3.0", "0.2.99"), Some(Ordering::Greater));
        assert_eq!(compare_semver("0.3.0", "0.3.0-rc.1"), Some(Ordering::Greater));
        assert_eq!(compare_semver("0.3.0-beta.2", "0.3.0-beta.10"), Some(Ordering::Less));
        assert!(is_newer_version("0.2.3", "v0.3.0"));
        assert!(!is_newer_version("0.3.0", "v0.3.0"));
        assert!(!is_newer_version("0.3.0", "v0.2.9"));
        assert!(parse_semver("not-a-version").is_none());

        assert!(should_auto_check(true, None, 10_000));
        assert!(!should_auto_check(false, None, 10_000));
        assert!(!should_auto_check(true, Some(10_000), 10_000 + 3600));
        assert!(should_auto_check(true, Some(10_000), 10_000 + AUTO_CHECK_COOLDOWN_SECS));
    }

    #[test]
    fn test_github_release_json_and_platform_asset_matching() {
        let json = br###"{
          "tag_name": "v0.4.0",
          "name": "v0.4.0 Release",
          "html_url": "https://github.com/WuDuKangBaZi/ai-token-hud/releases/tag/v0.4.0",
          "body": "## Highlights\n- Feature A\n- Feature B",
          "assets": [
            { "name": "ai-token-hud-v0.4.0-windows-x64.zip.sha256", "browser_download_url": "https://example.com/win.sha256", "size": 64 },
            { "name": "ai-token-hud-v0.4.0-windows-x64.zip", "browser_download_url": "https://example.com/win.zip", "size": 9000000 },
            { "name": "ai-token-hud-v0.4.0-linux-x64.tar.gz", "browser_download_url": "https://example.com/linux.tar.gz", "size": 8000000 }
          ]
        }"###;

        let win = parse_release_json(json, "windows", "x86_64").unwrap();
        assert_eq!(win.tag_name, "v0.4.0");
        assert_eq!(win.asset.unwrap().name, "ai-token-hud-v0.4.0-windows-x64.zip");

        let lin = parse_release_json(json, "linux", "x86_64").unwrap();
        assert_eq!(lin.asset.unwrap().name, "ai-token-hud-v0.4.0-linux-x64.tar.gz");
    }

    #[test]
    fn test_extract_zip_tar_gz_and_magic_validation() {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_updater_arch_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // 1. Windows ZIP 提取与 MZ 魔数校验
        let zip_path = dir.join("win.zip");
        {
            let f = fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("README.md", opts).unwrap();
            zw.write_all(b"readme").unwrap();
            zw.start_file("ai-token-hud.exe", opts).unwrap();
            let mut payload = b"MZ\x90\x00".to_vec();
            payload.resize(2048, 0);
            zw.write_all(&payload).unwrap();
            zw.finish().unwrap();
        }
        let win_ext_dir = dir.join("out_win");
        let win_bin = extract_binary_from_asset(&zip_path, "win.zip", &win_ext_dir, "windows").unwrap();
        assert!(validate_binary_magic(&win_bin, "windows", 1024).is_ok());
        assert!(validate_binary_magic(&win_bin, "linux", 1024).is_err());

        // 2. Linux tar.gz 提取与 ELF 魔数校验
        let tgz_path = dir.join("linux.tar.gz");
        {
            let f = fs::File::create(&tgz_path).unwrap();
            let gz = flate2::write::GzEncoder::new(f, flate2::Compression::default());
            let mut tb = tar::Builder::new(gz);
            let mut elf = b"\x7fELF\x02\x01".to_vec();
            elf.resize(2048, 0);
            let mut header = tar::Header::new_gnu();
            header.set_size(elf.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            tb.append_data(&mut header, "bin/ai-token-hud", elf.as_slice())
                .unwrap();
            tb.finish().unwrap();
        }
        let lin_ext_dir = dir.join("out_lin");
        let lin_bin = extract_binary_from_asset(&tgz_path, "linux.tar.gz", &lin_ext_dir, "linux").unwrap();
        assert!(validate_binary_magic(&lin_bin, "linux", 1024).is_ok());
        assert!(validate_binary_magic(&lin_bin, "linux", 100_000).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_replace_binary_safely_windows_and_linux_sim() {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_updater_replace_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Windows 自替换模拟 + .old 清理
        let cur_win = dir.join("ai-token-hud.exe");
        let new_win = dir.join("new_win.exe");
        fs::write(&cur_win, b"MZ-OLD").unwrap();
        fs::write(&new_win, b"MZ-NEW").unwrap();
        replace_binary_safely(&cur_win, &new_win, "windows").unwrap();
        assert_eq!(fs::read(&cur_win).unwrap(), b"MZ-NEW");
        assert_eq!(fs::read(old_backup_path(&cur_win)).unwrap(), b"MZ-OLD");
        cleanup_old_binary_at(&cur_win);
        assert!(!old_backup_path(&cur_win).exists());

        // Windows 替换失败自动回滚测试（new_binary 不存在）
        let missing_new = dir.join("missing.exe");
        assert!(replace_binary_safely(&cur_win, &missing_new, "windows").is_err());
        assert_eq!(fs::read(&cur_win).unwrap(), b"MZ-NEW");

        // Linux 原子重命名模拟
        let cur_lin = dir.join("ai-token-hud");
        let new_lin = dir.join("new_lin");
        fs::write(&cur_lin, b"\x7fELF-OLD").unwrap();
        fs::write(&new_lin, b"\x7fELF-NEW").unwrap();
        replace_binary_safely(&cur_lin, &new_lin, "linux").unwrap();
        assert_eq!(fs::read(&cur_lin).unwrap(), b"\x7fELF-NEW");

        let _ = fs::remove_dir_all(&dir);
    }
}
