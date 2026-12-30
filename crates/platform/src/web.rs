//! Fetching documents, and new versions of the program.
use std::ffi::c_void;
use windows::core::*;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Networking::WinHttp::*;
#[path = "web_url.rs"]
mod url_model;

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
    /// False when the body exceeded its bound or ended in a read error.
    /// A valid received HTTP status is still available to the caller.
    pub complete: bool,
}

/// The release checker needs HTTP status and backoff headers even on errors.
/// Keep legacy callers' success/error contract on ordinary document requests.
pub fn response(url: &str, limit: usize, headers: &str) -> Result<Response> {
    response_method(url, limit, "GET", headers)
}
/// The exact status and rate-limit headers survive an error body. Headered
/// requests still have redirects disabled in the shared transport.
pub fn response_method(url: &str, limit: usize, method: &str, headers: &str) -> Result<Response> {
    response_with_body(url,limit,method,headers,"")
}
/// The exact server status and Retry-After also survive POST/PUT with a body.
/// Headered requests retain the existing NEVER redirect policy.
pub fn response_with_body(url:&str,limit:usize,method:&str,headers:&str,body:&str)->Result<Response>{
    request_inner(url,limit,|_|{},method,headers,body,true)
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
        let target = url_model::parse(url, cfg!(test)).ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
        let wide: Vec<u16> = url.encode_utf16().collect();
        let mut u = URL_COMPONENTS { dwStructSize: size_of::<URL_COMPONENTS>() as u32, dwHostNameLength: u32::MAX, ..Default::default() };
        WinHttpCrackUrl(&wide, 0, &mut u)?;
        // Validate the pointer/count without pointer arithmetic or a raw slice.
        // A missing path is valid: our bounded model supplies its origin-form
        // request target, including a query but never a fragment.
        let range = url_model::wide_subrange(wide.as_ptr() as usize, wide.len(), u.lpszHostName.0 as usize, u.dwHostNameLength as usize)
            .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
        let host_units = wide.get(range).ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
        let native_host = String::from_utf16(host_units).map_err(|_| Error::from_hresult(E_INVALIDARG))?;
        let secure = target.secure;
        if !target.matches_host(&native_host) || u.nPort != target.port || (if secure { u.nScheme != WINHTTP_INTERNET_SCHEME_HTTPS } else { u.nScheme != WINHTTP_INTERNET_SCHEME_HTTP }) {
            return Err(E_INVALIDARG.into());
        }
        let host = HSTRING::from_wide(host_units);
        let path = HSTRING::from(&target.path);
        let agent = HSTRING::from(concat!("Smooth/", env!("CARGO_PKG_VERSION")));
        let s = Handle::new(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0))?;
        WinHttpSetTimeouts(s.0, 5000, 5000, 5000, 10000)?;
        // No compression: with it, reading fails on some machines, and the documents are small.
        let c = Handle::new(WinHttpConnect(s.0, &host, target.port, 0))?;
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
        let mut complete=true;
        let mut b = [0u8; 16384];
        loop {
            let mut n = 0;
            if let Err(e) = WinHttpReadData(r.0, b.as_mut_ptr() as _, b.len() as u32, &mut n) {
                if with_status {
                    // Headers have already arrived. Preserve server backoff
                    // even if the error body drops; an incomplete success
                    // document is not valid release metadata.
                    if (200..300).contains(&code) { out.clear(); }
                    complete=false;
                    break;
                }
                return Err(e);
            }
            if n == 0 { break; }
            if out.len().saturating_add(n as usize) > limit {
                if with_status {
                    if (200..300).contains(&code) { out.clear(); }
                    complete=false;
                    break;
                }
                return Err(Error::new(E_INVALIDARG, "Response exceeds size limit"));
            }
            out.extend_from_slice(&b[..n as usize]);
            so_far(out.len());
        }
        Ok(Response { meta, body: out, complete })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    fn fixture(reply: String, expected_header: Option<&'static str>, request_headers: &str) -> Response {
        fixture_path(reply, expected_header, request_headers, "/metadata", "/metadata")
    }
    fn fixture_path(reply: String, expected_header: Option<&'static str>, request_headers: &str, suffix: &str, expected_path: &'static str) -> Response {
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
            // On Windows an accepted socket can inherit the listener's nonblocking mode.
            // Wait for the HTTP headers even when accept wins the race with the first write.
            connection.set_nonblocking(false).unwrap();
            connection.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
            connection.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut request = Vec::new();
            let mut chunk = [0; 1024];
            while !request.windows(4).any(|v| v == b"\r\n\r\n") {
                let n = connection.read(&mut chunk).unwrap();
                assert!(n > 0 && request.len() < 16384);
                request.extend_from_slice(&chunk[..n]);
            }
            let line = String::from_utf8_lossy(&request);
            assert!(line.starts_with(&format!("GET {expected_path} HTTP/")), "unexpected request target");
            if let Some(h) = expected_header {
                assert!(String::from_utf8_lossy(&request).to_ascii_lowercase().contains(h));
            }
            connection.write_all(reply.as_bytes()).unwrap();
        });
        let response = response(&format!("http://{address}{suffix}"), 512, request_headers).unwrap();
        server.join().unwrap();
        response
    }

    #[test]
    fn winhttp_pathless_url_query_and_fragment_only_use_origin_form() {
        for (suffix, path) in [("", "/"), ("?x=1#private", "/?x=1"), ("/cal.ics#private", "/cal.ics")] {
            let r = fixture_path("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".into(), None, "", suffix, path);
            assert_eq!(r.meta.code, 200);
            assert_eq!(r.body, b"ok");
        }
    }

    #[test]
    fn winhttp_body_mutation_keeps_exact_rate_limit_without_replaying() {
        let port=TcpListener::bind(("127.0.0.1",0)).unwrap();
        let address=port.local_addr().unwrap();
        port.set_nonblocking(true).unwrap();
        let body=r#"{"synthetic":true}"#;
        let server=std::thread::spawn(move||{
            let at=Instant::now();
            let mut socket=loop{
                if let Ok((c,_))=port.accept(){break c;}
                assert!(at.elapsed()<Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(10));
            };
            socket.set_nonblocking(false).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            socket.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut request=Vec::new();
            let mut bytes=[0;512];
            loop {
                let n=socket.read(&mut bytes).unwrap();
                assert!(n>0&&request.len()<8192);
                request.extend_from_slice(&bytes[..n]);
                if let Some(end)=request.windows(4).position(|w|w==b"\r\n\r\n"){
                    if request.len()>=end+4+body.len(){
                        assert!(request.starts_with(b"PUT /player HTTP/"));
                        assert_eq!(&request[end+4..],body.as_bytes());
                        break;
                    }
                }
            }
            socket.write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 3600\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            // The one response cannot trigger an implicit request replay.
            drop(socket);
            assert!(port.accept().is_err());
        });
        let r=response_with_body(&format!("http://{address}/player"),64,"PUT","Content-Type: application/json\r\n",body).unwrap();
        server.join().unwrap();
        assert_eq!(r.meta.code,429);
        assert!(r.complete&&r.body.is_empty());
        assert_eq!(r.meta.retry_after_seconds(10),Some(3600));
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
        assert!(!invalid.complete);
        assert!(!limited.complete);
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
