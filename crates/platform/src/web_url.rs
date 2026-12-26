//! Bounded HTTP request URL policy, without OS calls or pointer dereferencing.
use std::{net::{Ipv4Addr, Ipv6Addr}, ops::Range};

// WinHTTP and HSTRING ultimately take Windows-sized lengths. This also keeps
// pathological configuration strings out of parsing and request construction.
const MAX_URL_BYTES: usize = 32_768;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Target<'a> {
    pub host: &'a str,
    pub port: u16,
    pub secure: bool,
    pub path: String,
}

fn port(s: &str) -> Option<u16> {
    if s.is_empty() || s.len() > 5 || !s.bytes().all(|b| b.is_ascii_digit()) { return None; }
    s.parse::<u16>().ok().filter(|n| *n != 0)
}
fn dns(host: &str) -> bool {
    // WinHTTP requires international hostnames to have already been converted
    // to Punycode. Do not silently reinterpret, decode, or strip credentials.
    let name = host.strip_suffix('.').unwrap_or(host);
    if name.is_empty() || name.len() > 253 || !name.is_ascii() { return false; }
    if name.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return name.parse::<Ipv4Addr>().is_ok();
    }
    name.split('.').all(|label| {
        !label.is_empty() && label.len() <= 63
            && label.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            && label.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

/// The HTTP exception is available only in the unit-test binary, for its exact
/// IPv4 loopback fixture host. A caller cannot turn it on in production.
pub(super) fn parse(url: &str, allow_fixture: bool) -> Option<Target<'_>> {
    if url.is_empty() || url.len() > MAX_URL_BYTES
        || url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    { return None; }
    let (scheme, rest) = url.split_once("://")?;
    let secure = scheme.eq_ignore_ascii_case("https");
    if !secure && !(allow_fixture && scheme.eq_ignore_ascii_case("http")) { return None; }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let default_port = if secure { 443 } else { 80 };
    let (host, port) = if let Some(ip) = authority.strip_prefix('[') {
        let close = ip.find(']')? + 1;
        let literal = authority.get(1..close)?;
        literal.parse::<Ipv6Addr>().ok()?;
        let host = authority.get(..close + 1)?;
        let suffix = authority.get(close + 1..)?;
        (host, if suffix.is_empty() { default_port } else { port(suffix.strip_prefix(':')?)? })
    } else {
        let (host, number) = authority.split_once(':').map_or((authority, None), |(h, p)| (h, Some(p)));
        if !dns(host) { return None; }
        (host, number.map_or(Some(default_port), port)?)
    };
    if !secure && host != "127.0.0.1" { return None; }
    // The target handed to WinHttpOpenRequest is origin-form. A URL may end
    // after its host/port, or start with a query; fragments never leave us.
    let path = tail.split_once('#').map_or(tail, |(p, _)| p);
    let path = if path.starts_with('/') { path.to_owned() } else { format!("/{path}") };
    Some(Target { host, port, secure, path })
}

impl Target<'_> {
    /// WinHttpCrackUrl may expose a bracketed IPv6 literal or its contents.
    /// Nothing else is allowed to change the selected authority.
    pub fn matches_host(&self, native: &str) -> bool {
        self.host.eq_ignore_ascii_case(native) || self.host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).is_some_and(|h| h.eq_ignore_ascii_case(native))
    }
}

/// Native pointer-returning parse: prove a nonempty aligned range is contained
/// in the input allocation. Do not use offset_from on an unchecked pointer.
pub(super) fn wide_subrange(base: usize, units: usize, pointer: usize, count: usize) -> Option<Range<usize>> {
    let width = size_of::<u16>();
    let bytes = pointer.checked_sub(base)?;
    if base == 0 || pointer == 0 || base % width != 0 || bytes % width != 0 || count == 0 { return None; }
    let start = bytes / width;
    let end = start.checked_add(count)?;
    (end <= units).then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn root_queries_ports_and_fragments() {
        for (u,p,port) in [
            ("https://example.invalid", "/", 443),
            ("https://example.invalid#private", "/", 443),
            ("https://example.invalid?ics=1#private", "/?ics=1", 443),
            ("HTTPS://Example.invalid:8443", "/", 8443),
            ("https://example.invalid:8443/calendar.ics?x=%23#private", "/calendar.ics?x=%23", 8443),
            ("https://example.invalid/a/b?x=1", "/a/b?x=1", 443),
        ] {
            let t = parse(u, false).unwrap();
            assert_eq!((t.path.as_str(), t.port, t.secure), (p, port, true));
            assert!(t.matches_host("example.invalid"));
        }
        let v6 = parse("https://[2001:db8::1]:444/a", false).unwrap();
        assert_eq!((v6.host, v6.port, v6.path.as_str()), ("[2001:db8::1]",444,"/a"));
        assert!(v6.matches_host("2001:DB8::1"));
        assert!(!v6.matches_host("2001:db8::2"));
    }
    #[test]
    fn ambiguous_or_invalid_authority_is_rejected() {
        for u in ["", "https://", "http://example.invalid", "file:///x", "https://user:pass@example.invalid/x", "https://a%40b.example/x", "https://example.invalid\\@evil.invalid/x",
            "https://example.invalid:", "https://example.invalid:0", "https://example.invalid:65536", "https://example.invalid:+443", "https://example.invalid:443:444", "https://[2001:db8::1", "https://[]", "https://2001:db8::1",
            "https://a..b", "https://-a.example", "https://a_.example", "https://bücher.example", "https://127.000.0.1", "https://example.invalid/\0bad", "https://example.invalid/\r\nX", "https://example.invalid /a"] {
            assert!(parse(u, false).is_none(), "{u:?}");
        }
        assert!(parse(&format!("https://example.invalid/{}", "x".repeat(MAX_URL_BYTES)), false).is_none());
        assert!(parse("https://xn--bcher-kva.example/calendar.ics", false).is_some());
    }
    #[test]
    fn only_exact_fixture_host_can_be_unencrypted() {
        assert!(parse("http://127.0.0.1:12345/?test#secret", false).is_none());
        let t = parse("http://127.0.0.1:12345/?test#secret", true).unwrap();
        assert_eq!((t.host, t.port, t.path.as_str(), t.secure), ("127.0.0.1", 12345, "/?test", false));
        for host in ["127.0.0.2", "127.0.0.1.", "localhost", "127.1", "[::1]", "127.0.0.1.example.invalid", "127.0.0.1@other.invalid"] {
            assert!(parse(&format!("http://{host}/"), true).is_none());
        }
    }
    #[test]
    fn pointer_ranges_do_not_allow_null_outside_misaligned_or_overflowed_host() {
        assert_eq!(wide_subrange(100, 8, 104, 3), Some(2..5));
        for (base, n, p, count) in [(0,8,2,1), (100,8,0,1), (100,8,98,1), (100,8,101,1), (100,8,116,1), (100,8,112,3), (100,8,100,0), (100,8,102,usize::MAX)] {
            assert!(wide_subrange(base,n,p,count).is_none());
        }
    }
}
