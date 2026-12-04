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
    pub checksum_asset: Option<ReleaseAsset>,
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

/// 从 Release 资产列表中匹配目标安装包对应的 SHA-256 校验文件（优先同名 `.sha256`，次选 `SHA256SUMS.txt` / `checksums.txt`）
pub fn select_checksum_asset<'a>(
    assets: &'a [ReleaseAsset],
    target_asset_name: &str,
) -> Option<&'a ReleaseAsset> {
    let valid_assets: Vec<&ReleaseAsset> = assets
        .iter()
        .filter(|a| !a.download_url.trim().is_empty())
        .collect();
    let expected_sidecar = format!("{}.sha256", target_asset_name.trim());
    if let Some(a) = valid_assets
        .iter()
        .find(|a| a.name.trim().eq_ignore_ascii_case(&expected_sidecar))
    {
        return Some(*a);
    }
    if let Some(a) = valid_assets
        .iter()
        .find(|a| a.name.trim().eq_ignore_ascii_case("SHA256SUMS.txt"))
    {
        return Some(*a);
    }
    valid_assets
        .iter()
        .find(|a| a.name.trim().eq_ignore_ascii_case("checksums.txt"))
        .copied()
}

/// 校验更新下载 URL 必须为 HTTPS 且属于 GitHub 官方资产域名
pub fn is_allowed_download_url(url: &str) -> bool {
    let Ok(parsed) = http_client::parse_http_url(url) else {
        return false;
    };
    if !parsed.is_https {
        return false;
    }
    let host = parsed.host.to_ascii_lowercase();
    if host.is_empty() || host.contains('@') {
        return false;
    }
    host == "github.com" || host.ends_with(".githubusercontent.com")
}

const SHA256_INIT: [u32; 8] = [
    0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a,
    0x510e_527f, 0x9b05_688c, 0x1f83_d9ab, 0x5be0_cd19,
];

const SHA256_K: [u32; 64] = [
    0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1, 0x923f_82a4, 0xab1c_5ed5,
    0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3, 0x72be_5d74, 0x80de_b1fe, 0x9bdc_06a7, 0xc19b_f174,
    0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc, 0x2de9_2c6f, 0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da,
    0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7, 0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967,
    0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc, 0x5338_0d13, 0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85,
    0xa2bf_e8a1, 0xa81a_664b, 0xc24b_8b70, 0xc76c_51a3, 0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070,
    0x19a4_c116, 0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5, 0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
    0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208, 0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7, 0xc671_78f2,
];

struct Sha256 {
    state: [u32; 8],
    block: [u8; 64],
    block_len: usize,
    total_bytes: u64,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            state: SHA256_INIT,
            block: [0u8; 64],
            block_len: 0,
            total_bytes: 0,
        }
    }

    fn compress(state: &mut [u32; 8], chunk: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, word) in w[..16].iter_mut().enumerate() {
            let off = i * 4;
            *word = u32::from_be_bytes([chunk[off], chunk[off + 1], chunk[off + 2], chunk[off + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
        if self.block_len > 0 {
            let take = (64 - self.block_len).min(data.len());
            self.block[self.block_len..self.block_len + take].copy_from_slice(&data[..take]);
            self.block_len += take;
            data = &data[take..];
            if self.block_len == 64 {
                let chunk = self.block;
                Self::compress(&mut self.state, &chunk);
                self.block_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut chunk = [0u8; 64];
            chunk.copy_from_slice(&data[..64]);
            Self::compress(&mut self.state, &chunk);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.block[..data.len()].copy_from_slice(data);
            self.block_len = data.len();
        }
    }

    fn finalize(mut self) -> [u8; 32] {
        let total_bits = self.total_bytes.wrapping_mul(8);
        self.block[self.block_len] = 0x80;
        self.block_len += 1;
        if self.block_len > 56 {
            self.block[self.block_len..].fill(0);
            let chunk = self.block;
            Self::compress(&mut self.state, &chunk);
            self.block_len = 0;
        }
        self.block[self.block_len..56].fill(0);
        self.block[56..64].copy_from_slice(&total_bits.to_be_bytes());
        let chunk = self.block;
        Self::compress(&mut self.state, &chunk);

        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize()
}

pub fn sha256_file_hex(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path)
        .map_err(|e| format!("无法打开待校验文件 ({}): {}", path.display(), e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取待校验文件失败 ({}): {}", path.display(), e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{:02x}", b));
    }
    Ok(hex)
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// 从 `.sha256` 或 `SHA256SUMS.txt` 内容中解析目标安装包对应的 64 位小写 SHA-256 摘要
pub fn parse_expected_sha256(content: &str, target_asset_name: &str) -> Option<String> {
    let target_fname = Path::new(target_asset_name.trim())
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(target_asset_name.trim());
    let cleaned = content.trim_start_matches('\u{feff}');
    let mut non_empty_lines = 0usize;
    let mut bare_candidates: Vec<String> = Vec::new();

    for raw_line in cleaned.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        non_empty_lines += 1;

        let (hash_tok, rest) = match line.find(char::is_whitespace) {
            Some(idx) => (&line[..idx], line[idx..].trim()),
            None => (line, ""),
        };
        if !is_valid_sha256_hex(hash_tok) {
            continue;
        }
        let hash_lower = hash_tok.to_ascii_lowercase();
        if rest.is_empty() {
            bare_candidates.push(hash_lower);
        } else {
            let file_spec = rest.trim_start_matches('*').trim();
            let base = file_spec.rsplit(['/', '\\']).next().unwrap_or(file_spec);
            if base.eq_ignore_ascii_case(target_fname) {
                return Some(hash_lower);
            }
        }
    }

    if non_empty_lines == 1 && bare_candidates.len() == 1 {
        return bare_candidates.into_iter().next();
    }
    None
}

pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<(), String> {
    let expected = expected_hex.trim().to_ascii_lowercase();
    if !is_valid_sha256_hex(&expected) {
        return Err("无效的 SHA-256 预期摘要格式".to_string());
    }
    let actual = sha256_file_hex(path)?;
    if actual != expected {
        return Err(format!(
            "安装包 SHA-256 校验失败（预期 {}，实际 {}），已中止安装",
            expected, actual
        ));
    }
    Ok(())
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
    let checksum_asset = matched
        .as_ref()
        .and_then(|a| select_checksum_asset(&assets, &a.name).cloned());
    Ok(ReleaseInfo {
        tag_name,
        name,
        body,
        html_url,
        asset: matched,
        checksum_asset,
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

/// 后台工作线程执行：URL/SHA-256 校验 -> 下载 -> 校验摘要 -> 解压 -> 校验魔数 -> 安全替换 -> 通知 UI 重启
pub fn download_and_install_update<F>(info: &ReleaseInfo, mut emit: F)
where
    F: FnMut(UpdateEvent),
{
    let fail = |emit: &mut F, message: String| {
        crate::fs_util::log_error("updater", &message);
        emit(UpdateEvent::Failed { message });
    };

    let Some(asset) = info.asset.as_ref() else {
        fail(
            &mut emit,
            "当前 Release 未包含适配本机平台的安装包，请前往 GitHub 手动下载".to_string(),
        );
        return;
    };

    if !is_allowed_download_url(&asset.download_url) {
        fail(
            &mut emit,
            format!(
                "更新安装包下载地址不受信任 ({})，已中止更新",
                asset.download_url
            ),
        );
        return;
    }

    let Some(checksum_asset) = info.checksum_asset.as_ref() else {
        fail(
            &mut emit,
            "当前 Release 缺少 .sha256 / SHA256SUMS.txt 校验文件，无法验证完整性，请前往 GitHub Releases 手动下载"
                .to_string(),
        );
        return;
    };

    if !is_allowed_download_url(&checksum_asset.download_url) {
        fail(
            &mut emit,
            format!(
                "校验文件下载地址不受信任 ({})，已中止更新",
                checksum_asset.download_url
            ),
        );
        return;
    }

    let checksum_bytes = match http_client::get_bytes_with_headers(
        &checksum_asset.download_url,
        &[("Accept", "text/plain, application/octet-stream")],
        30,
    ) {
        Ok(b) => b,
        Err(e) => {
            fail(&mut emit, format!("下载 SHA-256 校验文件失败: {}", e));
            return;
        }
    };
    let checksum_text = String::from_utf8_lossy(&checksum_bytes);
    let Some(expected_sha256) = parse_expected_sha256(&checksum_text, &asset.name) else {
        fail(
            &mut emit,
            format!("未能从 {} 解析出 {} 的 SHA-256 摘要", checksum_asset.name, asset.name),
        );
        return;
    };

    let work_dir = std::env::temp_dir().join(format!(
        "ai-token-hud-update-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&work_dir);
    if let Err(e) = fs::create_dir_all(&work_dir) {
        fail(&mut emit, format!("创建更新临时目录失败: {}", e));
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
        fail(&mut emit, e);
        return;
    }

    if let Err(e) = verify_file_sha256(&archive_path, &expected_sha256) {
        let _ = fs::remove_dir_all(&work_dir);
        fail(&mut emit, e);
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
            fail(&mut emit, e);
            return;
        }
    };

    if let Err(e) = validate_binary_magic(&extracted_bin, std::env::consts::OS, MIN_VALID_BINARY_BYTES) {
        let _ = fs::remove_dir_all(&work_dir);
        fail(&mut emit, e);
        return;
    }

    emit(UpdateEvent::Replacing);
    let current_exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            let _ = fs::remove_dir_all(&work_dir);
            fail(&mut emit, format!("获取当前可执行文件路径失败: {}", e));
            return;
        }
    };

    if let Err(e) = replace_binary_safely(&current_exe, &extracted_bin, std::env::consts::OS) {
        let _ = fs::remove_dir_all(&work_dir);
        fail(&mut emit, e);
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
            { "name": "ai-token-hud-v0.4.0-windows-x64.zip.sha256", "browser_download_url": "https://github.com/WuDuKangBaZi/ai-token-hud/releases/download/v0.4.0/win.sha256", "size": 64 },
            { "name": "ai-token-hud-v0.4.0-windows-x64.zip", "browser_download_url": "https://github.com/WuDuKangBaZi/ai-token-hud/releases/download/v0.4.0/win.zip", "size": 9000000 },
            { "name": "ai-token-hud-v0.4.0-linux-x64.tar.gz", "browser_download_url": "https://github.com/WuDuKangBaZi/ai-token-hud/releases/download/v0.4.0/linux.tar.gz", "size": 8000000 },
            { "name": "SHA256SUMS.txt", "browser_download_url": "https://github.com/WuDuKangBaZi/ai-token-hud/releases/download/v0.4.0/SHA256SUMS.txt", "size": 256 }
          ]
        }"###;

        let win = parse_release_json(json, "windows", "x86_64").unwrap();
        assert_eq!(win.tag_name, "v0.4.0");
        assert_eq!(win.asset.unwrap().name, "ai-token-hud-v0.4.0-windows-x64.zip");
        assert_eq!(win.checksum_asset.unwrap().name, "ai-token-hud-v0.4.0-windows-x64.zip.sha256");

        let lin = parse_release_json(json, "linux", "x86_64").unwrap();
        assert_eq!(lin.asset.unwrap().name, "ai-token-hud-v0.4.0-linux-x64.tar.gz");
        assert_eq!(lin.checksum_asset.unwrap().name, "SHA256SUMS.txt");
    }

    #[test]
    fn test_sha256_nist_vectors() {
        let to_hex = |bytes: [u8; 32]| -> String {
            bytes.iter().map(|b| format!("{:02x}", b)).collect()
        };
        assert_eq!(
            to_hex(sha256_bytes(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            to_hex(sha256_bytes(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            to_hex(sha256_bytes(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn test_allowed_download_urls() {
        assert!(is_allowed_download_url(
            "https://github.com/WuDuKangBaZi/ai-token-hud/releases/download/v0.3.0/app.zip"
        ));
        assert!(is_allowed_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset/12345"
        ));
        assert!(!is_allowed_download_url(
            "http://github.com/WuDuKangBaZi/ai-token-hud/releases/download/v0.3.0/app.zip"
        ));
        assert!(!is_allowed_download_url("https://example.com/app.zip"));
        assert!(!is_allowed_download_url("https://evilgithub.com/app.zip"));
        assert!(!is_allowed_download_url("https://evilgithubusercontent.com/app.zip"));
    }

    #[test]
    fn test_parse_expected_sha256_and_verify_file() {
        let dir = std::env::temp_dir().join(format!(
            "ai_token_hud_updater_sha_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let file_path = dir.join("ai-token-hud-v0.4.0-windows-x64.zip");
        fs::write(&file_path, b"abc").unwrap();
        let abc_hex = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

        let sidecar = format!("{}  ai-token-hud-v0.4.0-windows-x64.zip\n", abc_hex.to_ascii_uppercase());
        assert_eq!(
            parse_expected_sha256(&sidecar, "ai-token-hud-v0.4.0-windows-x64.zip").as_deref(),
            Some(abc_hex)
        );

        let sums = format!(
            "0000000000000000000000000000000000000000000000000000000000000000  ai-token-hud-v0.4.0-linux-x64.tar.gz\n\
             {} *./dist/ai-token-hud-v0.4.0-windows-x64.zip\n",
            abc_hex
        );
        assert_eq!(
            parse_expected_sha256(&sums, "ai-token-hud-v0.4.0-windows-x64.zip").as_deref(),
            Some(abc_hex)
        );
        assert_eq!(
            parse_expected_sha256(&format!("  {}\n", abc_hex), "any.zip").as_deref(),
            Some(abc_hex)
        );
        assert!(parse_expected_sha256(&format!("{}\n{}", abc_hex, abc_hex), "other.zip").is_none());

        assert!(verify_file_sha256(&file_path, abc_hex).is_ok());
        assert!(verify_file_sha256(
            &file_path,
            "0000000000000000000000000000000000000000000000000000000000000000"
        )
        .is_err());

        let _ = fs::remove_dir_all(&dir);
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
