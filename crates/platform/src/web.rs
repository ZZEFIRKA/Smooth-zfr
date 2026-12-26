//! Fetching documents, and new versions of the program.
use std::ffi::c_void;
use windows::core::*;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Networking::WinHttp::*;

struct Handle(*mut c_void);
impl Handle {
    fn new(p: *mut c_void) -> Result<Handle> {
        if p.is_null() {
            Err(Error::from_thread())
        } else {
            Ok(Handle(p))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

const LIMIT: usize = 8 << 20;

pub fn get(url: &str) -> Result<String> {
    fetch(url, LIMIT, |_| {}).map(|b| String::from_utf8_lossy(&b).into_owned())
}
fn status(code: u32) -> HRESULT {
    HRESULT(0x8019_0000u32 as i32 | code as i32)
}

/// Not more than about `limit` bytes. `so_far` hears how many there are.
pub fn fetch(url: &str, limit: usize, so_far: impl FnMut(usize)) -> Result<Vec<u8>> {
    request(url, limit, so_far, "GET", "", "")
}
pub fn request(url: &str, limit: usize, so_far: impl FnMut(usize), method: &str, headers: &str, body: &str) -> Result<Vec<u8>> {
    request_inner(url, limit, so_far, method, headers, body, false).map(|r| r.body)
}

pub struct Response {
    pub meta: smooth_core::release::HttpMeta,
    pub body: Vec<u8>,
}

/// The release checker needs HTTP status and backoff headers even on errors.
/// Keep legacy callers' success/error contract on ordinary document requests.
pub fn response(url: &str, limit: usize, headers: &str) -> Result<Response> {
    request_inner(url, limit, |_| {}, "GET", headers, "", true)
}

fn response_header(r: *mut c_void, name: &str) -> Option<String> {
    let wide = HSTRING::from(name);
    let mut bytes = 0u32;
    unsafe {
        let _ = WinHttpQueryHeaders(r, WINHTTP_QUERY_CUSTOM, &wide, None, &mut bytes, std::ptr::null_mut());
        // Metadata headers are tiny; don't allocate from an unbounded length.
        if bytes == 0 || bytes > 4096 || bytes % 2 != 0 { return None; }
        let mut data = vec![0u16; (bytes / 2) as usize];
        WinHttpQueryHeaders(r, WINHTTP_QUERY_CUSTOM, &wide, Some(data.as_mut_ptr().cast()), &mut bytes, std::ptr::null_mut()).ok()?;
        let len = ((bytes / 2) as usize).min(data.len());
        let text = String::from_utf16_lossy(&data[..len]).trim_end_matches('\0').trim().to_owned();
        (!text.is_empty()).then_some(text)
    }
}

fn request_inner(url: &str, limit: usize, mut so_far: impl FnMut(usize), method: &str, headers: &str, body: &str, with_status: bool) -> Result<Response> {
    unsafe {
        let wide: Vec<u16> = url.encode_utf16().collect();
        // A length of 0 tells WinHTTP to look for a terminating NUL, which wide does not have.
        if wide.is_empty() {
            return Err(E_INVALIDARG.into());
        }
        let mut u = URL_COMPONENTS { dwStructSize: size_of::<URL_COMPONENTS>() as u32, dwHostNameLength: u32::MAX, dwUrlPathLength: u32::MAX, ..Default::default() };
        WinHttpCrackUrl(&wide, 0, &mut u)?;
        let host = HSTRING::from_wide(std::slice::from_raw_parts(u.lpszHostName.0, u.dwHostNameLength as usize));
        let secure = u.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS;
        // Production never transmits unencrypted requests. Only the unit-test
        // binary can use an exact local fixture server on loopback.
        #[cfg(test)]
        let local_fixture = u.nScheme == WINHTTP_INTERNET_SCHEME_HTTP && host == "127.0.0.1";
        #[cfg(not(test))]
        let local_fixture = false;
        if !secure && !local_fixture { return Err(E_INVALIDARG.into()); }
        // SAFETY: the host pointer lies inside wide, which outlives this block.
        let after = u.lpszHostName.0.offset_from(wide.as_ptr()) as usize + u.dwHostNameLength as usize;
        let path = HSTRING::from_wide(&request_path(&wide[after..]));
        let agent = HSTRING::from(concat!("Smooth/", env!("CARGO_PKG_VERSION")));
        let s = Handle::new(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0))?;
        WinHttpSetTimeouts(s.0, 5000, 5000, 5000, 10000)?;
        // No compression: with it, reading fails on some machines, and the documents are small.
        let c = Handle::new(WinHttpConnect(s.0, &host, u.nPort, 0))?;
        let r = Handle::new(WinHttpOpenRequest(c.0, &HSTRING::from(method), &path, None, None, std::ptr::null(), if secure { WINHTTP_FLAG_SECURE } else { Default::default() }))?;
        if !headers.is_empty() {
            WinHttpSetOption(Some(r.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes()))?;
        }
        let headers: Vec<_> = headers.encode_utf16().collect();
        let n = body.len() as u32;
        WinHttpSendRequest(r.0, (!headers.is_empty()).then_some(headers.as_slice()), (n > 0).then_some(body.as_ptr().cast()), n, n, 0)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut())?;
        let (mut code, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, None, Some(&mut code as *mut _ as _), &mut n, std::ptr::null_mut())?;
        if !with_status && !(200..300).contains(&code) {
            return Err(Error::new(status(code), format!("HTTP {code}")));
        }
        let meta = if with_status {
            smooth_core::release::HttpMeta {
                code,
                retry_after: response_header(r.0, "Retry-After"),
                rate_remaining: response_header(r.0, "X-RateLimit-Remaining").and_then(|v| v.parse().ok()),
                rate_reset: response_header(r.0, "X-RateLimit-Reset").and_then(|v| v.parse().ok()),
                etag: response_header(r.0, "ETag"),
            }
        } else { smooth_core::release::HttpMeta { code, ..Default::default() } };
        let mut out = vec![];
        let mut b = [0u8; 16384];
        loop {
            let mut n = 0;
            if let Err(e) = WinHttpReadData(r.0, b.as_mut_ptr() as _, b.len() as u32, &mut n) {
                if with_status {
                    // Headers have already arrived. Preserve server backoff
                    // even if the error body drops; an incomplete success
                    // document is not valid release metadata.
                    if (200..300).contains(&code) { out.clear(); }
                    break;
                }
                return Err(e);
            }
            if n == 0 { break; }
            if out.len().saturating_add(n as usize) > limit {
                if with_status {
                    if (200..300).contains(&code) { out.clear(); }
                    break;
                }
                return Err(Error::new(E_INVALIDARG, "Response exceeds size limit"));
            }
            out.extend_from_slice(&b[..n as usize]);
            so_far(out.len());
        }
        Ok(Response { meta, body: out })
    }
}

#[cfg(test)]
mod request_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    fn fixture(reply: String, expected_header: Option<&'static str>, request_headers: &str) -> Response {
        let port = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = port.local_addr().unwrap();
        port.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let at = Instant::now();
            let mut connection = loop {
                if let Ok((c, _)) = port.accept() { break c; }
                assert!(at.elapsed() < Duration::from_secs(5), "loopback fixture not reached");
                std::thread::sleep(Duration::from_millis(10));
            };
            connection.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut request = Vec::new();
            let mut chunk = [0; 1024];
            while !request.windows(4).any(|v| v == b"\r\n\r\n") {
                let n = connection.read(&mut chunk).unwrap();
                assert!(n > 0 && request.len() < 16384);
                request.extend_from_slice(&chunk[..n]);
            }
            if let Some(h) = expected_header {
                assert!(String::from_utf8_lossy(&request).to_ascii_lowercase().contains(h));
            }
            connection.write_all(reply.as_bytes()).unwrap();
        });
        let response = response(&format!("http://{address}/metadata"), 512, request_headers).unwrap();
        server.join().unwrap();
        response
    }

    #[test]
    fn winhttp_preserves_rate_limit_headers_and_status_from_loopback_fixture() {
        let body = "rate limited";
        let reply = format!("HTTP/1.1 403 Forbidden\r\nRetry-After: 123\r\nX-RateLimit-Remaining: 0\r\nX-RateLimit-Reset: 1800001234\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        let r = fixture(reply, None, "");
        assert_eq!(r.meta.code, 403);
        assert_eq!(r.meta.retry_after.as_deref(), Some("123"));
        assert_eq!(r.meta.rate_remaining, Some(0));
        assert_eq!(r.meta.rate_reset, Some(1_800_001_234));
        assert_eq!(r.body, body.as_bytes());
    }

    #[test]
    fn oversized_release_error_keeps_server_deadline_without_a_truncated_success() {
        let body = "x".repeat(2048);
        let reply = format!("HTTP/1.1 429 Too Many Requests\r\nRetry-After: 90\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        let limited = fixture(reply, None, "");
        assert_eq!(limited.meta.code, 429);
        assert_eq!(limited.meta.retry_after.as_deref(), Some("90"));
        let reply = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        let invalid = fixture(reply, None, "");
        assert_eq!(invalid.meta.code, 200);
        assert!(invalid.body.is_empty(), "oversized success cannot be parsed as complete metadata");
    }

    #[test]
    fn winhttp_conditional_header_and_not_modified_from_loopback_fixture() {
        let r = fixture("HTTP/1.1 304 Not Modified\r\nETag: W/\"abc\"\r\nConnection: close\r\n\r\n".into(),
            Some(r#"if-none-match: w/"abc""#), "If-None-Match: W/\"abc\"\r\n");
        assert_eq!(r.meta.code, 304);
        assert_eq!(r.meta.etag.as_deref(), Some(r#"W/"abc""#));
        assert!(r.body.is_empty());
    }
}

/// What follows the host in a URL, as the path of a request: `:port` is dropped, a missing path
/// becomes `/` (also before a query), and the `#fragment` is never sent.
fn request_path(rest: &[u16]) -> Vec<u16> {
    let rest = rest.strip_prefix(&[b':' as u16]).map_or(rest, |r| {
        let n = r.iter().take_while(|c| (b'0' as u16..=b'9' as u16).contains(c)).count();
        &r[n..]
    });
    let rest = &rest[..rest.iter().position(|c| *c == b'#' as u16).unwrap_or(rest.len())];
    let mut out = vec![];
    if rest.first() != Some(&(b'/' as u16)) {
        out.push(b'/' as u16);
    }
    out.extend_from_slice(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn path(s: &str) -> String {
        String::from_utf16(&request_path(&s.encode_utf16().collect::<Vec<_>>())).unwrap()
    }
    #[test]
    fn a_missing_path_is_the_root() {
        assert_eq!(path(""), "/");
        assert_eq!(path("?ics=1"), "/?ics=1");
        assert_eq!(path(":8443"), "/");
        assert_eq!(path(":8443?x=1#f"), "/?x=1");
    }
    #[test]
    fn paths_stay_and_fragments_go() {
        assert_eq!(path("/a/b?x=1#frag"), "/a/b?x=1");
        assert_eq!(path(":443/cal.ics#top"), "/cal.ics");
    }
    #[test]
    fn only_https_is_fetched() {
        assert!(fetch("http://example.com/a", 10, |_| {}).is_err());
        assert!(fetch("", 10, |_| {}).is_err());
    }
}
