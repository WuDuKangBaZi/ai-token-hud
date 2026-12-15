#[cfg(target_os = "windows")]
use std::ffi::OsStr;
#[cfg(target_os = "windows")]
use std::os::windows::ffi::OsStrExt;

const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_DOWNLOAD_BYTES: usize = 128 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct HttpRawResponse {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

pub fn is_loopback_host(host: &str) -> bool {
    let h = host.trim().trim_start_matches('[').trim_end_matches(']');
    h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1" || h == "::1"
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub is_https: bool,
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
}

/// 解析标准 HTTP/HTTPS URL 为主机、端口与请求路径
pub fn parse_http_url(url: &str) -> Result<ParsedUrl, String> {
    let trimmed = url.trim();
    let (is_https, default_port, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, 443u16, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, 80u16, r)
    } else {
        return Err(format!("不支持的 URL 协议: {}", url));
    };

    let without_fragment = rest.split('#').next().unwrap_or(rest);
    let (authority, path_and_query) = match without_fragment.find('/') {
        Some(idx) => (&without_fragment[..idx], without_fragment[idx..].to_string()),
        None => match without_fragment.find('?') {
            Some(q_idx) => (&without_fragment[..q_idx], format!("/{}", &without_fragment[q_idx..])),
            None => (without_fragment, "/".to_string()),
        },
    };

    if authority.is_empty() {
        return Err(format!("URL 缺少主机名: {}", url));
    }

    let (host, port) = if let Some(bracket_end) = authority.strip_prefix('[').and_then(|s| s.find(']')) {
        let h = &authority[1..1 + bracket_end];
        let after = &authority[2 + bracket_end..];
        let p = if let Some(port_str) = after.strip_prefix(':') {
            port_str.parse::<u16>().map_err(|_| format!("无效端口号: {}", url))?
        } else if after.is_empty() {
            default_port
        } else {
            return Err(format!("无效主机格式: {}", url));
        };
        (h.to_string(), p)
    } else if let Some((h, port_str)) = authority.rsplit_once(':') {
        let p = port_str.parse::<u16>().map_err(|_| format!("无效端口号: {}", url))?;
        (h.to_string(), p)
    } else {
        (authority.to_string(), default_port)
    };

    if host.is_empty() {
        return Err(format!("URL 主机名为空: {}", url));
    }

    Ok(ParsedUrl {
        is_https,
        host,
        port,
        path_and_query,
    })
}

#[cfg(target_os = "windows")]
fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
struct WinHttpHandle(*mut core::ffi::c_void);

#[cfg(target_os = "windows")]
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = windows_sys::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// 通过 Windows 原生 WinHTTP 接口执行带自定义请求头的 HTTPS/HTTP GET 请求，不启动任何外部子进程
#[cfg(target_os = "windows")]
pub fn get_bytes_with_headers(
    url: &str,
    headers: &[(&str, &str)],
    timeout_secs: u32,
) -> Result<Vec<u8>, String> {
    use core::ffi::c_void;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_DECOMPRESSION_FLAG_DEFLATE,
        WINHTTP_DECOMPRESSION_FLAG_GZIP, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DECOMPRESSION,
        WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    let parsed = parse_http_url(url)?;
    let agent = to_wide(concat!("AI-Token-HUD/", env!("CARGO_PKG_VERSION")));
    let host_w = to_wide(&parsed.host);
    let method_w = to_wide("GET");
    let path_w = to_wide(&parsed.path_and_query);

    unsafe {
        let mut h_session = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        );
        if h_session.is_null() {
            h_session = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                null(),
                null(),
                0,
            );
        }
        if h_session.is_null() {
            return Err(format!("WinHttpOpen 失败 (错误码 {})", GetLastError()));
        }
        let session = WinHttpHandle(h_session);

        let timeout_ms = (timeout_secs.clamp(1, 120) as i32) * 1000;
        let _ = WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);

        let h_connect = WinHttpConnect(session.0, host_w.as_ptr(), parsed.port, 0);
        if h_connect.is_null() {
            return Err(format!("连接主机失败 ({}): 错误码 {}", parsed.host, GetLastError()));
        }
        let connect = WinHttpHandle(h_connect);

        let flags = if parsed.is_https { WINHTTP_FLAG_SECURE } else { 0 };
        let h_request = WinHttpOpenRequest(
            connect.0,
            method_w.as_ptr(),
            path_w.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        );
        if h_request.is_null() {
            return Err(format!("创建 HTTP 请求失败: 错误码 {}", GetLastError()));
        }
        let request = WinHttpHandle(h_request);

        let decomp = WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE;
        let _ = WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DECOMPRESSION,
            (&decomp as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
        let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
        let _ = WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&redirect_policy as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );

        let headers_joined: String = headers
            .iter()
            .filter(|(k, _)| !k.trim().is_empty())
            .map(|(k, v)| format!("{}: {}\r\n", k.trim(), v.trim()))
            .collect();
        let headers_w = if headers_joined.is_empty() {
            None
        } else {
            Some(to_wide(&headers_joined))
        };
        let (hdr_ptr, hdr_len) = match &headers_w {
            Some(w) => (w.as_ptr(), (w.len().saturating_sub(1)) as u32),
            None => (null(), 0),
        };

        if WinHttpSendRequest(request.0, hdr_ptr, hdr_len, null(), 0, 0, 0) == 0 {
            return Err(format!("发送请求失败 ({}): 错误码 {}", url, GetLastError()));
        }
        if WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return Err(format!("接收响应超时或失败 ({}): 错误码 {}", url, GetLastError()));
        }

        let mut status_code: u32 = 0;
        let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status_code as *mut u32).cast::<c_void>(),
            &mut status_size,
            null_mut(),
        ) == 0
        {
            return Err(format!("读取 HTTP 状态码失败 ({}): 错误码 {}", url, GetLastError()));
        }
        if !(200..300).contains(&status_code) {
            return Err(format!("HTTP 请求返回状态码 {}: {}", status_code, url));
        }

        let mut body = Vec::new();
        loop {
            let mut available: u32 = 0;
            if WinHttpQueryDataAvailable(request.0, &mut available) == 0 {
                return Err(format!("读取响应大小失败 ({}): 错误码 {}", url, GetLastError()));
            }
            if available == 0 {
                break;
            }
            let chunk_len = available as usize;
            if body.len().saturating_add(chunk_len) > MAX_RESPONSE_BYTES {
                return Err(format!("响应体超过 {} MB 上限: {}", MAX_RESPONSE_BYTES / (1024 * 1024), url));
            }
            let mut buf = vec![0u8; chunk_len];
            let mut read: u32 = 0;
            if WinHttpReadData(
                request.0,
                buf.as_mut_ptr().cast::<c_void>(),
                available,
                &mut read,
            ) == 0
            {
                return Err(format!("读取响应体失败 ({}): 错误码 {}", url, GetLastError()));
            }
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buf[..read as usize]);
        }

        if body.is_empty() {
            return Err(format!("服务端返回空响应: {}", url));
        }
        Ok(body)
    }
}

#[cfg(target_os = "linux")]
fn env_proxy_for(is_https: bool) -> Option<String> {
    let vars: &[&str] = if is_https {
        &["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]
    } else {
        &["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"]
    };
    for key in vars {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// 通过纯 Rust ureq + rustls 执行带自定义请求头的 HTTPS/HTTP GET 请求，不依赖系统 OpenSSL 开发库或外部子进程
#[cfg(target_os = "linux")]
pub fn get_bytes_with_headers(
    url: &str,
    headers: &[(&str, &str)],
    timeout_secs: u32,
) -> Result<Vec<u8>, String> {
    use std::io::Read;
    use std::time::Duration;

    let parsed = parse_http_url(url)?;
    let timeout = Duration::from_secs(timeout_secs.clamp(1, 120) as u64);
    let mut builder = ureq::AgentBuilder::new()
        .timeout(timeout)
        .user_agent(concat!("AI-Token-HUD/", env!("CARGO_PKG_VERSION")))
        .https_only(parsed.is_https);

    if let Some(proxy_url) = env_proxy_for(parsed.is_https) {
        if let Ok(proxy) = ureq::Proxy::new(&proxy_url) {
            builder = builder.proxy(proxy);
        }
    }

    let agent = builder.build();
    let mut req = agent.get(url);
    for (k, v) in headers {
        if !k.trim().is_empty() {
            req = req.set(k.trim(), v.trim());
        }
    }
    let resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(code, _)) => {
            return Err(format!("HTTP 请求返回状态码 {}: {}", code, url));
        }
        Err(ureq::Error::Transport(t)) => {
            return Err(format!("HTTP 请求失败 ({}): {}", url, t));
        }
    };

    let status = resp.status();
    if !(200..300).contains(&status) {
        return Err(format!("HTTP 请求返回状态码 {}: {}", status, url));
    }

    let mut body = Vec::new();
    resp.into_reader()
        .take((MAX_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut body)
        .map_err(|e| format!("读取响应体失败 ({}): {}", url, e))?;

    if body.len() > MAX_RESPONSE_BYTES {
        return Err(format!(
            "响应体超过 {} MB 上限: {}",
            MAX_RESPONSE_BYTES / (1024 * 1024),
            url
        ));
    }
    if body.is_empty() {
        return Err(format!("服务端返回空响应: {}", url));
    }
    Ok(body)
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn get_bytes_with_headers(
    _url: &str,
    _headers: &[(&str, &str)],
    _timeout_secs: u32,
) -> Result<Vec<u8>, String> {
    let _ = MAX_RESPONSE_BYTES;
    Err("HTTP client is only implemented on Windows and Linux".to_string())
}

pub fn get_bytes(url: &str, timeout_secs: u32) -> Result<Vec<u8>, String> {
    get_bytes_with_headers(url, &[], timeout_secs)
}

/// 禁用重定向、拒绝非本机明文 HTTP、保留状态码与响应体，且错误文案仅暴露 host
#[cfg(target_os = "windows")]
fn request_no_redirect(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    req_body: Option<&[u8]>,
    timeout_secs: u32,
    max_bytes: usize,
    allow_truncate: bool,
) -> Result<HttpRawResponse, String> {
    use core::ffi::c_void;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_DECOMPRESSION_FLAG_DEFLATE,
        WINHTTP_DECOMPRESSION_FLAG_GZIP, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DECOMPRESSION,
        WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        WINHTTP_QUERY_CONTENT_TYPE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    let parsed = parse_http_url(url)?;
    if !parsed.is_https && !is_loopback_host(&parsed.host) {
        return Err(format!("拒绝向非本机明文 HTTP 地址发送凭证 ({})", parsed.host));
    }
    let max_limit = max_bytes.clamp(1024, MAX_RESPONSE_BYTES);
    let agent = to_wide(concat!("AI-Token-HUD/", env!("CARGO_PKG_VERSION")));
    let host_w = to_wide(&parsed.host);
    let method_w = to_wide(method);
    let path_w = to_wide(&parsed.path_and_query);

    unsafe {
        let mut h_session = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        );
        if h_session.is_null() {
            h_session = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                null(),
                null(),
                0,
            );
        }
        if h_session.is_null() {
            return Err(format!("WinHttpOpen 失败 (错误码 {})", GetLastError()));
        }
        let session = WinHttpHandle(h_session);

        let timeout_ms = (timeout_secs.clamp(1, 60) as i32) * 1000;
        let _ = WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);

        let h_connect = WinHttpConnect(session.0, host_w.as_ptr(), parsed.port, 0);
        if h_connect.is_null() {
            return Err(format!("连接主机失败 ({}): 错误码 {}", parsed.host, GetLastError()));
        }
        let connect = WinHttpHandle(h_connect);

        let flags = if parsed.is_https { WINHTTP_FLAG_SECURE } else { 0 };
        let h_request = WinHttpOpenRequest(
            connect.0,
            method_w.as_ptr(),
            path_w.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        );
        if h_request.is_null() {
            return Err(format!("创建 HTTP 请求失败 ({}): 错误码 {}", parsed.host, GetLastError()));
        }
        let request = WinHttpHandle(h_request);

        let decomp = WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE;
        let _ = WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DECOMPRESSION,
            (&decomp as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
        let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        let _ = WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&redirect_policy as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );

        let headers_joined: String = headers
            .iter()
            .filter(|(k, _)| !k.trim().is_empty())
            .map(|(k, v)| format!("{}: {}\r\n", k.trim(), v.trim()))
            .collect();
        let headers_w = if headers_joined.is_empty() {
            None
        } else {
            Some(to_wide(&headers_joined))
        };
        let (hdr_ptr, hdr_len) = match &headers_w {
            Some(w) => (w.as_ptr(), (w.len().saturating_sub(1)) as u32),
            None => (null(), 0),
        };
        let (body_ptr, body_len) = match req_body {
            Some(b) if !b.is_empty() => {
                let len = u32::try_from(b.len())
                    .map_err(|_| format!("请求体过大 ({})", parsed.host))?;
                (b.as_ptr().cast::<c_void>(), len)
            }
            _ => (null(), 0),
        };

        if WinHttpSendRequest(
            request.0,
            hdr_ptr,
            hdr_len,
            body_ptr,
            body_len,
            body_len,
            0,
        ) == 0
        {
            return Err(format!("发送请求失败 ({}): 错误码 {}", parsed.host, GetLastError()));
        }
        if WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return Err(format!("接收响应超时或失败 ({}): 错误码 {}", parsed.host, GetLastError()));
        }

        let mut status_code: u32 = 0;
        let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status_code as *mut u32).cast::<c_void>(),
            &mut status_size,
            null_mut(),
        ) == 0
        {
            return Err(format!("读取 HTTP 状态码失败 ({}): 错误码 {}", parsed.host, GetLastError()));
        }

        let mut ct_bytes: u32 = 0;
        let _ = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_TYPE,
            null(),
            null_mut(),
            &mut ct_bytes,
            null_mut(),
        );
        let content_type = if ct_bytes > 0 {
            let mut ct_buf = vec![0u16; (ct_bytes as usize / 2).saturating_add(1)];
            if WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_CONTENT_TYPE,
                null(),
                ct_buf.as_mut_ptr().cast::<c_void>(),
                &mut ct_bytes,
                null_mut(),
            ) != 0
            {
                let end = ct_buf.iter().position(|&c| c == 0).unwrap_or(ct_buf.len());
                String::from_utf16_lossy(&ct_buf[..end])
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        let mut body = Vec::new();
        loop {
            let mut available: u32 = 0;
            if WinHttpQueryDataAvailable(request.0, &mut available) == 0 {
                return Err(format!("读取响应大小失败 ({}): 错误码 {}", parsed.host, GetLastError()));
            }
            if available == 0 {
                break;
            }
            let chunk_len = available as usize;
            let to_read = if body.len().saturating_add(chunk_len) > max_limit {
                if allow_truncate {
                    let remaining = max_limit.saturating_sub(body.len());
                    if remaining == 0 {
                        break;
                    }
                    available.min(remaining as u32)
                } else {
                    return Err(format!("响应体超过 {} KB 上限 ({})", max_limit / 1024, parsed.host));
                }
            } else {
                available
            };
            let mut buf = vec![0u8; to_read as usize];
            let mut read: u32 = 0;
            if WinHttpReadData(
                request.0,
                buf.as_mut_ptr().cast::<c_void>(),
                to_read,
                &mut read,
            ) == 0
            {
                return Err(format!("读取响应体失败 ({}): 错误码 {}", parsed.host, GetLastError()));
            }
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buf[..read as usize]);
            if allow_truncate && body.len() >= max_limit {
                break;
            }
        }

        Ok(HttpRawResponse {
            status: status_code as u16,
            content_type,
            body,
        })
    }
}

#[cfg(target_os = "linux")]
fn request_no_redirect(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    req_body: Option<&[u8]>,
    timeout_secs: u32,
    max_bytes: usize,
    allow_truncate: bool,
) -> Result<HttpRawResponse, String> {
    use std::io::Read;
    use std::time::Duration;

    let parsed = parse_http_url(url)?;
    if !parsed.is_https && !is_loopback_host(&parsed.host) {
        return Err(format!("拒绝向非本机明文 HTTP 地址发送凭证 ({})", parsed.host));
    }
    let max_limit = max_bytes.clamp(1024, MAX_RESPONSE_BYTES);
    let timeout = Duration::from_secs(timeout_secs.clamp(1, 60) as u64);
    let mut builder = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(timeout)
        .user_agent(concat!("AI-Token-HUD/", env!("CARGO_PKG_VERSION")))
        .https_only(parsed.is_https);

    if let Some(proxy_url) = env_proxy_for(parsed.is_https)
        && let Ok(proxy) = ureq::Proxy::new(&proxy_url)
    {
        builder = builder.proxy(proxy);
    }

    let agent = builder.build();
    let mut req = agent.request(method, url);
    for (k, v) in headers {
        if !k.trim().is_empty() {
            req = req.set(k.trim(), v.trim());
        }
    }

    let call_res = match req_body {
        Some(b) => req.send_bytes(b),
        None => req.call(),
    };
    let resp = match call_res {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(ureq::Error::Transport(t)) => {
            return Err(format!("HTTP 请求失败 ({}): {}", parsed.host, t));
        }
    };

    let status = resp.status();
    let content_type = resp.content_type().to_string();
    let mut body = Vec::new();
    let read_limit = if allow_truncate { max_limit } else { max_limit + 1 };
    resp.into_reader()
        .take(read_limit as u64)
        .read_to_end(&mut body)
        .map_err(|e| format!("读取响应体失败 ({}): {}", parsed.host, e))?;
    if !allow_truncate && body.len() > max_limit {
        return Err(format!("响应体超过 {} KB 上限 ({})", max_limit / 1024, parsed.host));
    }

    Ok(HttpRawResponse {
        status,
        content_type,
        body,
    })
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn request_no_redirect(
    _method: &str,
    _url: &str,
    _headers: &[(&str, &str)],
    _req_body: Option<&[u8]>,
    _timeout_secs: u32,
    _max_bytes: usize,
    _allow_truncate: bool,
) -> Result<HttpRawResponse, String> {
    Err("HTTP client is only implemented on Windows and Linux".to_string())
}

/// 余额查询专用：禁用重定向、拒绝非本机明文 HTTP、保留状态码与响应体，且错误文案仅暴露 host
pub fn get_response_no_redirect(
    url: &str,
    headers: &[(&str, &str)],
    timeout_secs: u32,
    max_bytes: usize,
) -> Result<HttpRawResponse, String> {
    request_no_redirect("GET", url, headers, None, timeout_secs, max_bytes, false)
}

/// 接口连通性与真实对话测试专用：POST JSON，禁用重定向与非本机明文 HTTP，保留状态码与响应体
pub fn post_json_no_redirect(
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    timeout_secs: u32,
    max_bytes: usize,
) -> Result<HttpRawResponse, String> {
    request_no_redirect("POST", url, headers, Some(body), timeout_secs, max_bytes, true)
}

/// 流式下载二进制文件到指定路径，并节流回调 `(已下载字节, 总字节数)`（支持 HTTPS 重定向）
#[cfg(target_os = "windows")]
pub fn download_to_file_with_progress<F>(
    url: &str,
    headers: &[(&str, &str)],
    dest: &std::path::Path,
    timeout_secs: u32,
    max_bytes: usize,
    mut on_progress: F,
) -> Result<u64, String>
where
    F: FnMut(u64, Option<u64>),
{
    use core::ffi::c_void;
    use std::io::Write;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
        WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP, WINHTTP_QUERY_CONTENT_LENGTH,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    let parsed = parse_http_url(url)?;
    let agent = to_wide(concat!("AI-Token-HUD/", env!("CARGO_PKG_VERSION")));
    let host_w = to_wide(&parsed.host);
    let method_w = to_wide("GET");
    let path_w = to_wide(&parsed.path_and_query);

    let res: Result<u64, String> = unsafe {
        let mut h_session = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        );
        if h_session.is_null() {
            h_session = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                null(),
                null(),
                0,
            );
        }
        if h_session.is_null() {
            return Err(format!("WinHttpOpen 失败 (错误码 {})", GetLastError()));
        }
        let session = WinHttpHandle(h_session);

        let timeout_ms = (timeout_secs.clamp(5, 600) as i32) * 1000;
        let _ = WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);

        let h_connect = WinHttpConnect(session.0, host_w.as_ptr(), parsed.port, 0);
        if h_connect.is_null() {
            return Err(format!("连接主机失败 ({}): 错误码 {}", parsed.host, GetLastError()));
        }
        let connect = WinHttpHandle(h_connect);

        let flags = if parsed.is_https { WINHTTP_FLAG_SECURE } else { 0 };
        let h_request = WinHttpOpenRequest(
            connect.0,
            method_w.as_ptr(),
            path_w.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        );
        if h_request.is_null() {
            return Err(format!("创建下载请求失败: 错误码 {}", GetLastError()));
        }
        let request = WinHttpHandle(h_request);

        let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
        let _ = WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&redirect_policy as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );

        let headers_joined: String = headers
            .iter()
            .filter(|(k, _)| !k.trim().is_empty())
            .map(|(k, v)| format!("{}: {}\r\n", k.trim(), v.trim()))
            .collect();
        let headers_w = if headers_joined.is_empty() {
            None
        } else {
            Some(to_wide(&headers_joined))
        };
        let (hdr_ptr, hdr_len) = match &headers_w {
            Some(w) => (w.as_ptr(), (w.len().saturating_sub(1)) as u32),
            None => (null(), 0),
        };

        if WinHttpSendRequest(request.0, hdr_ptr, hdr_len, null(), 0, 0, 0) == 0 {
            return Err(format!("发送下载请求失败 ({}): 错误码 {}", url, GetLastError()));
        }
        if WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return Err(format!("下载接收响应超时或失败 ({}): 错误码 {}", url, GetLastError()));
        }

        let mut status_code: u32 = 0;
        let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status_code as *mut u32).cast::<c_void>(),
            &mut status_size,
            null_mut(),
        ) == 0
        {
            return Err(format!("读取 HTTP 状态码失败 ({}): 错误码 {}", url, GetLastError()));
        }
        if !(200..300).contains(&status_code) {
            return Err(format!("下载返回状态码 {}: {}", status_code, url));
        }

        let mut content_len_u32: u32 = 0;
        let mut content_len_sz: u32 = std::mem::size_of::<u32>() as u32;
        let total_opt = if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut content_len_u32 as *mut u32).cast::<c_void>(),
            &mut content_len_sz,
            null_mut(),
        ) != 0 && content_len_u32 > 0
        {
            Some(content_len_u32 as u64)
        } else {
            None
        };
        if let Some(total) = total_opt {
            if total > max_bytes as u64 {
                return Err(format!("安装包大小超过 {} MB 上限", max_bytes / (1024 * 1024)));
            }
        }

        if let Some(parent) = dest.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut file = std::fs::File::create(dest)
            .map_err(|e| format!("创建临时下载文件失败 ({}): {}", dest.display(), e))?;
        let mut downloaded: u64 = 0;
        let mut last_reported: u64 = 0;

        on_progress(0, total_opt);

        loop {
            let mut available: u32 = 0;
            if WinHttpQueryDataAvailable(request.0, &mut available) == 0 {
                return Err(format!("读取下载数据大小失败: 错误码 {}", GetLastError()));
            }
            if available == 0 {
                break;
            }
            let to_read = (available as usize).min(64 * 1024);
            if downloaded.saturating_add(to_read as u64) > max_bytes as u64 {
                return Err(format!("下载体积超过 {} MB 上限", max_bytes / (1024 * 1024)));
            }
            let mut buf = vec![0u8; to_read];
            let mut read: u32 = 0;
            if WinHttpReadData(
                request.0,
                buf.as_mut_ptr().cast::<c_void>(),
                to_read as u32,
                &mut read,
            ) == 0
            {
                return Err(format!("读取下载数据流失败: 错误码 {}", GetLastError()));
            }
            if read == 0 {
                break;
            }
            file.write_all(&buf[..read as usize])
                .map_err(|e| format!("写入下载文件失败: {}", e))?;
            downloaded += read as u64;
            if downloaded.saturating_sub(last_reported) >= 64 * 1024 {
                last_reported = downloaded;
                on_progress(downloaded, total_opt);
            }
        }

        file.flush().map_err(|e| format!("刷新下载文件失败: {}", e))?;
        if downloaded == 0 {
            return Err("服务端返回空安装包".to_string());
        }
        on_progress(downloaded, total_opt);
        Ok(downloaded)
    };

    if res.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    res
}

#[cfg(target_os = "linux")]
pub fn download_to_file_with_progress<F>(
    url: &str,
    headers: &[(&str, &str)],
    dest: &std::path::Path,
    timeout_secs: u32,
    max_bytes: usize,
    mut on_progress: F,
) -> Result<u64, String>
where
    F: FnMut(u64, Option<u64>),
{
    use std::io::{Read, Write};
    use std::time::Duration;

    let parsed = parse_http_url(url)?;
    let timeout = Duration::from_secs(timeout_secs.clamp(5, 600) as u64);
    let mut builder = ureq::AgentBuilder::new()
        .timeout(timeout)
        .user_agent(concat!("AI-Token-HUD/", env!("CARGO_PKG_VERSION")))
        .https_only(parsed.is_https);

    if let Some(proxy_url) = env_proxy_for(parsed.is_https) {
        if let Ok(proxy) = ureq::Proxy::new(&proxy_url) {
            builder = builder.proxy(proxy);
        }
    }

    let agent = builder.build();
    let mut req = agent.get(url);
    for (k, v) in headers {
        if !k.trim().is_empty() {
            req = req.set(k.trim(), v.trim());
        }
    }

    let resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(code, _)) => {
            return Err(format!("下载返回状态码 {}: {}", code, url));
        }
        Err(ureq::Error::Transport(t)) => {
            return Err(format!("下载失败 ({}): {}", url, t));
        }
    };
    let status = resp.status();
    if !(200..300).contains(&status) {
        return Err(format!("下载返回状态码 {}: {}", status, url));
    }

    let total_opt = resp
        .header("Content-Length")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&n| n > 0);
    if let Some(total) = total_opt {
        if total > max_bytes as u64 {
            return Err(format!("安装包大小超过 {} MB 上限", max_bytes / (1024 * 1024)));
        }
    }

    if let Some(parent) = dest.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut file = std::fs::File::create(dest)
        .map_err(|e| format!("创建临时下载文件失败 ({}): {}", dest.display(), e))?;
    let mut reader = resp.into_reader();
    let mut buf = [0u8; 32 * 1024];
    let mut downloaded: u64 = 0;
    let mut last_reported: u64 = 0;

    on_progress(0, total_opt);

    let res: Result<u64, String> = loop {
        match reader.read(&mut buf) {
            Ok(0) => break Ok(downloaded),
            Ok(n) => {
                if downloaded.saturating_add(n as u64) > max_bytes as u64 {
                    break Err(format!("下载体积超过 {} MB 上限", max_bytes / (1024 * 1024)));
                }
                if let Err(e) = file.write_all(&buf[..n]) {
                    break Err(format!("写入下载文件失败: {}", e));
                }
                downloaded += n as u64;
                if downloaded.saturating_sub(last_reported) >= 64 * 1024 {
                    last_reported = downloaded;
                    on_progress(downloaded, total_opt);
                }
            }
            Err(e) => break Err(format!("读取下载流失败: {}", e)),
        }
    };

    match res {
        Ok(total_read) if total_read > 0 => {
            if let Err(e) = file.flush() {
                let _ = std::fs::remove_file(dest);
                return Err(format!("刷新下载文件失败: {}", e));
            }
            on_progress(total_read, total_opt);
            Ok(total_read)
        }
        Ok(_) => {
            let _ = std::fs::remove_file(dest);
            Err("服务端返回空安装包".to_string())
        }
        Err(e) => {
            let _ = std::fs::remove_file(dest);
            Err(e)
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn download_to_file_with_progress<F>(
    _url: &str,
    _headers: &[(&str, &str)],
    _dest: &std::path::Path,
    _timeout_secs: u32,
    _max_bytes: usize,
    _on_progress: F,
) -> Result<u64, String>
where
    F: FnMut(u64, Option<u64>),
{
    let _ = MAX_DOWNLOAD_BYTES;
    Err("HTTP download is only implemented on Windows and Linux".to_string())
}

/// 探测渠道接口连通性与首包延迟，返回 `(HTTP状态码, 耗时毫秒)`
#[cfg(target_os = "windows")]
pub fn probe_endpoint(base_url: &str, timeout_secs: u32) -> Result<(u16, u64), String> {
    use core::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::time::Instant;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE,
        WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    let parsed = parse_http_url(base_url)?;
    let started = Instant::now();
    let agent = to_wide(concat!("AI-Token-HUD/", env!("CARGO_PKG_VERSION")));
    let host_w = to_wide(&parsed.host);
    let method_w = to_wide("GET");
    let path_w = to_wide(&parsed.path_and_query);

    unsafe {
        let mut h_session = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        );
        if h_session.is_null() {
            h_session = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                null(),
                null(),
                0,
            );
        }
        if h_session.is_null() {
            return Err(format!("WinHttpOpen 失败: {}", GetLastError()));
        }
        let session = WinHttpHandle(h_session);

        let timeout_ms = (timeout_secs.clamp(2, 15) as i32) * 1000;
        let _ = WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);

        let h_connect = WinHttpConnect(session.0, host_w.as_ptr(), parsed.port, 0);
        if h_connect.is_null() {
            return Err(format!("连接失败 ({}): 错误码 {}", parsed.host, GetLastError()));
        }
        let connect = WinHttpHandle(h_connect);

        let flags = if parsed.is_https { WINHTTP_FLAG_SECURE } else { 0 };
        let h_request = WinHttpOpenRequest(
            connect.0,
            method_w.as_ptr(),
            path_w.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        );
        if h_request.is_null() {
            return Err(format!("创建请求失败: {}", GetLastError()));
        }
        let request = WinHttpHandle(h_request);

        let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
        let _ = WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&redirect_policy as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );

        if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0 {
            return Err(format!("连接或 TLS 握手失败: {}", GetLastError()));
        }
        if WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return Err(format!("请求超时或无响应: {}", GetLastError()));
        }

        let mut status_code: u32 = 0;
        let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status_code as *mut u32).cast::<c_void>(),
            &mut status_size,
            null_mut(),
        ) == 0
        {
            return Err(format!("读取状态码失败: {}", GetLastError()));
        }
        Ok((status_code as u16, started.elapsed().as_millis() as u64))
    }
}

#[cfg(target_os = "linux")]
pub fn probe_endpoint(base_url: &str, timeout_secs: u32) -> Result<(u16, u64), String> {
    use std::time::{Duration, Instant};

    let parsed = parse_http_url(base_url)?;
    let started = Instant::now();
    let timeout = Duration::from_secs(timeout_secs.clamp(2, 15) as u64);
    let mut builder = ureq::AgentBuilder::new()
        .timeout(timeout)
        .user_agent(concat!("AI-Token-HUD/", env!("CARGO_PKG_VERSION")))
        .https_only(parsed.is_https);

    if let Some(proxy_url) = env_proxy_for(parsed.is_https) {
        if let Ok(proxy) = ureq::Proxy::new(&proxy_url) {
            builder = builder.proxy(proxy);
        }
    }

    let agent = builder.build();
    match agent.get(base_url).call() {
        Ok(r) => Ok((r.status(), started.elapsed().as_millis() as u64)),
        Err(ureq::Error::Status(code, _)) => Ok((code, started.elapsed().as_millis() as u64)),
        Err(ureq::Error::Transport(t)) => Err(format!("连接失败: {}", t)),
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn probe_endpoint(base_url: &str, _timeout_secs: u32) -> Result<(u16, u64), String> {
    let _ = parse_http_url(base_url)?;
    Err("HTTP probe is only implemented on Windows and Linux".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_http_url_variants() {
        assert_eq!(
            parse_http_url("https://models.dev/api.json").unwrap(),
            ParsedUrl {
                is_https: true,
                host: "models.dev".into(),
                port: 443,
                path_and_query: "/api.json".into(),
            }
        );
        assert_eq!(
            parse_http_url("http://127.0.0.1:8080/v1/rates?cur=CNY#top").unwrap(),
            ParsedUrl {
                is_https: false,
                host: "127.0.0.1".into(),
                port: 8080,
                path_and_query: "/v1/rates?cur=CNY".into(),
            }
        );
        assert_eq!(
            parse_http_url("https://openrouter.ai").unwrap(),
            ParsedUrl {
                is_https: true,
                host: "openrouter.ai".into(),
                port: 443,
                path_and_query: "/".into(),
            }
        );
        assert_eq!(
            parse_http_url("https://example.com?foo=bar").unwrap(),
            ParsedUrl {
                is_https: true,
                host: "example.com".into(),
                port: 443,
                path_and_query: "/?foo=bar".into(),
            }
        );
        assert!(parse_http_url("ftp://example.com/a").is_err());
        assert!(parse_http_url("https:///no-host").is_err());
        assert!(parse_http_url("https://bad:port/test").is_err());
        assert!(probe_endpoint("ftp://invalid", 2).is_err());
    }
}
