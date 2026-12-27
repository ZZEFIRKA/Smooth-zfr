//! Coalescing, cancellation and last-good validation for private calendar feeds.
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, atomic::{AtomicU64, Ordering}};

pub const MAX_BYTES: usize = 8 << 20;
const MAX_DEPTH: usize = 32;
pub(crate) const MAX_EVENTS: usize = 20_000;

/// One worker at a time. Configuration changes invalidate its ticket, so a
/// slow response from a removed subscription cannot restore its events.
#[derive(Default)]
pub struct Refresh {
    generation: Arc<AtomicU64>,
    active: Option<u64>,
}

#[derive(Clone)]
pub struct Ticket {
    generation: Arc<AtomicU64>,
    id: u64,
}
impl Ticket {
    pub fn id(&self) -> u64 { self.id }
    pub fn current(&self) -> bool { self.generation.load(Ordering::Acquire) == self.id }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finished {
    Accept,
    /// A configuration edit invalidated the in-flight request. The new set
    /// of subscriptions gets one fresh request after this worker exits.
    Retry,
    Ignore,
}

impl Refresh {
    pub fn begin(&mut self) -> Option<Ticket> {
        if self.active.is_some() { return None; }
        let id = self.generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        self.active = Some(id);
        Some(Ticket { generation: Arc::clone(&self.generation), id })
    }
    pub fn invalidate(&mut self) { self.generation.fetch_add(1, Ordering::AcqRel); }
    pub fn finish(&mut self, id: u64) -> Finished {
        if self.active != Some(id) { return Finished::Ignore; }
        self.active = None;
        if self.generation.load(Ordering::Acquire) == id { Finished::Accept }
        else { Finished::Retry }
    }
}

/// Do not normalize a URL into a different cache/hidden-event identity. Just
/// skip empty and exactly duplicated subscriptions, preserving first order.
pub fn unique_urls(urls: &[String]) -> Vec<&str> {
    let mut seen = HashSet::new();
    urls.iter().map(String::as_str).filter(|u| !u.trim().is_empty() && seen.insert(*u)).collect()
}

/// A distinct disk namespace bound to the exact URL (including query and
/// any case-sensitive bytes). The old 64-bit cache name was not an identity
/// proof, so it is never consulted. A crypto failure disables disk caching
/// rather than creating a shared empty/invalid filename. The caller supplies
/// the platform's existing SHA-256 implementation.
fn url_digest(url:&str,sha256:impl FnOnce(&[u8])->String)->Option<String>{let d=sha256(url.as_bytes());(d.len()==64&&d.bytes().all(|b|b.is_ascii_hexdigit())).then(||d.to_ascii_lowercase())}
pub fn cache_filename(url:&str,sha256:impl FnOnce(&[u8])->String)->Option<String>{url_digest(url,sha256).map(|id|format!("v2-{id}.ics"))}

/// Host only: never fall back to a malformed full URL or include userinfo,
/// path, query, fragment or port in a private subscription label.
pub fn host_label(url:&str)->Option<String>{
    let(scheme,rest)=url.split_once("://")?;if !scheme.eq_ignore_ascii_case("https"){return None;}
    let authority=rest.split(['/','?','#']).next()?;let host_port=authority.rsplit('@').next()?;
    let valid_port=|s:&str|!s.is_empty()&&s.bytes().all(|b|b.is_ascii_digit())&&s.parse::<u16>().is_ok_and(|n|n>0);
    let host=if let Some(rest)=host_port.strip_prefix('['){
        let(address,tail)=rest.split_once(']')?;if !tail.is_empty()&&!tail.strip_prefix(':').is_some_and(valid_port){return None;}
        let ip=address.parse::<std::net::Ipv6Addr>().ok()?;format!("[{ip}]")
    }else{
        let name=if let Some((name,port))=host_port.rsplit_once(':'){if !valid_port(port){return None;}name}else{host_port};
        let labels=name.strip_suffix('.').unwrap_or(name);
        if labels.is_empty()||labels.len()>253||!labels.split('.').all(|l|!l.is_empty()&&l.len()<=63&&l.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-')&&!l.starts_with('-')&&!l.ends_with('-')){return None;}
        name.to_owned()
    };Some(format!("{host}/…"))
}

/// Opaque digest plus the private exact subscription string. The latter is
/// needed to verify a current match and fail closed even on a hash collision.
#[derive(Clone,PartialEq,Eq)]
pub struct CalendarTarget{digest:String,exact:String}
impl std::fmt::Debug for CalendarTarget{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.debug_struct("CalendarTarget").field("id",&self.digest).finish_non_exhaustive()}}
impl CalendarTarget{
    pub fn bind(url:&str,sha256:impl FnOnce(&[u8])->String)->Option<Self>{Some(Self{digest:url_digest(url,sha256)?,exact:url.to_owned()})}
    pub fn remove_from(&self,configured:&mut Vec<String>,sha256:impl Fn(&[u8])->String)->bool{
        if url_digest(&self.exact,&sha256).as_deref()!=Some(self.digest.as_str()){return false;}
        let mut found=false;
        for url in configured.iter(){let Some(id)=url_digest(url,&sha256) else{return false};if id==self.digest{if url!=&self.exact{return false;}found=true;}}
        if found{configured.retain(|url|url!=&self.exact);}found
    }
}

/// Memory of the last good events per exact subscription. Failure without a
/// disk cache must not remove an already displayed snapshot; a *successful*
/// empty calendar must clear it. Keep URL identity private and never log it.
pub struct Snapshot<T> { sources: HashMap<String, Vec<T>>, order: Vec<String> }
impl<T> Default for Snapshot<T> {
    fn default() -> Self { Self { sources: HashMap::new(), order: vec![] } }
}
impl<T> Snapshot<T> {
    pub fn retain(&mut self, urls: &[String]) {
        let ordered = unique_urls(urls);
        let allowed = ordered.iter().copied().collect::<HashSet<_>>();
        self.sources.retain(|url, _| allowed.contains(url.as_str()));
        self.order = ordered.into_iter().map(str::to_owned).collect();
    }
    pub fn reconcile(&mut self, urls: &[String], results: Vec<(String, Option<Vec<T>>)>) {
        self.retain(urls);
        let allowed = unique_urls(urls).into_iter().collect::<HashSet<_>>();
        for (url, events) in results {
            if allowed.contains(url.as_str()) {
                if let Some(events) = events { self.sources.insert(url, events); }
            }
        }
    }
    pub fn events(&self) -> impl Iterator<Item = &T> { self.order.iter().filter_map(|url| self.sources.get(url)).flatten() }
    /// The exact source remains private; local consumers may hash it for
    /// occurrence identity without depending on a legacy 64-bit cache key.
    pub fn by_source(&self) -> impl Iterator<Item = (&str, &[T])> {
        self.order.iter().filter_map(|url| self.sources.get(url).map(|events|(url.as_str(),events.as_slice())))
    }
}

pub(crate) fn unfold(text: &str) -> String {
    text.strip_prefix(char::from_u32(0xfeff).unwrap()).unwrap_or(text)
        .replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "")
}

/// A successful HTTP response is not proof of a complete calendar. The root
/// must be well-formed and closed, including nested components. A complete
/// empty calendar is valid and may actually mean that all events were removed.
/// This is envelope validation, not a claim to support every RFC5545 property.
pub fn complete(text: &str) -> bool {
    if text.len() > MAX_BYTES { return false; }
    let mut stack: Vec<&str> = Vec::new();
    let mut closed = false;
    let mut seen_root = false;
    let mut events = 0usize;
    let text = unfold(text);
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() { continue; }
        if closed { return false; }
        let Some((name, value)) = line.split_once(':') else { return false };
        if name.eq_ignore_ascii_case("BEGIN") {
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') { return false; }
            if stack.is_empty() {
                if seen_root || !value.eq_ignore_ascii_case("VCALENDAR") { return false; }
                seen_root = true;
            } else if value.eq_ignore_ascii_case("VCALENDAR") || stack.len() >= MAX_DEPTH {
                return false;
            }
            if value.eq_ignore_ascii_case("VEVENT") {
                events += 1;
                if events > MAX_EVENTS { return false; }
            }
            stack.push(value);
        } else if name.eq_ignore_ascii_case("END") {
            if !stack.pop().is_some_and(|open| open.eq_ignore_ascii_case(value)) { return false; }
            closed = stack.is_empty();
        } else if stack.is_empty() || name.is_empty() {
            return false;
        }
    }
    seen_root && closed && stack.is_empty()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyKind { Fresh, Cached }
/// A partial or malformed download cannot replace a usable cached copy. The
/// caller writes only Fresh; cached private content never leaves the device.
pub fn choose<'a>(fresh: Option<&'a str>, cached: Option<&'a str>) -> Option<(&'a str, CopyKind)> {
    fresh.filter(|text| complete(text)).map(|text| (text, CopyKind::Fresh))
        .or_else(|| cached.filter(|text| complete(text)).map(|text| (text, CopyKind::Cached)))
}

/// Validate and fully parse the download before selecting it for display or
/// caching. A resource-bound refusal is not a successful empty calendar.
/// Read the bounded last copy lazily only when fresh is unavailable/invalid.
pub fn choose_parsed<T>(fresh: Option<&str>, cached: impl FnOnce() -> Option<String>, mut parse: impl FnMut(&str) -> Option<T>) -> Option<(T, CopyKind)> {
    if let Some((text,kind)) = choose(fresh,None) {
        if let Some(value) = parse(text) { return Some((value,kind)); }
    }
    let cache = cached()?;
    let (text,kind) = choose(None,Some(&cache))?;
    Some((parse(text)?,kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opening_panels_joins_one_worker_and_only_current_results_apply() {
        let mut refresh = Refresh::default();
        let a = refresh.begin().unwrap();
        assert!(a.current());
        for _ in 0..50 { assert!(refresh.begin().is_none()); }
        // Remove or replace the subscription while A is still downloading.
        refresh.invalidate();
        assert!(!a.current());
        assert!(refresh.begin().is_none());
        refresh.invalidate(); // second edit before A returns; still one retry
        assert_eq!(refresh.finish(a.id()), Finished::Retry);
        let b = refresh.begin().unwrap();
        assert!(b.current());
        assert_ne!(b.id(), a.id());
        assert_eq!(refresh.finish(a.id()), Finished::Ignore);
        assert!(refresh.begin().is_none(), "an old response cannot release B");
        assert_eq!(refresh.finish(b.id()), Finished::Accept);
        assert_eq!(refresh.finish(b.id()), Finished::Ignore);
    }
    #[test]
    fn duplicate_subscriptions_do_not_duplicate_requests_or_change_identity() {
        let urls = ["https://example.invalid/a.ics", "https://example.invalid/b.ics", "https://example.invalid/a.ics", " "]
            .map(str::to_owned);
        assert_eq!(unique_urls(&urls), ["https://example.invalid/a.ics", "https://example.invalid/b.ics"]);
    }
    #[test]
    fn cache_namespace_uses_exact_url_bytes_not_a_legacy_short_hash() {
        // Independently calculated SHA-256 vectors, with a synthetic change to
        // the query and trailing byte. The injected function checks the exact
        // bytes it receives; Windows exercises the real BCrypt implementation.
        let a="https://example.invalid/synthetic-a.ics?x=1";
        let b="https://example.invalid/synthetic-a.ics?x=2";
        let spaced="https://example.invalid/synthetic-a.ics?x=1 ";
        let ka=cache_filename(a,|bytes| { assert_eq!(bytes,a.as_bytes()); "ed20a49b4d1ede1eb051a25baa04a4ae57752888efb2b33bd48e36f9680c064c".into() }).unwrap();
        let kb=cache_filename(b,|bytes| { assert_eq!(bytes,b.as_bytes()); "47a16253e2c0ef14995716efbf3af59ca23f7428ffd0d37d2da2b0e72ae9092b".into() }).unwrap();
        let kc=cache_filename(spaced,|bytes| { assert_eq!(bytes,spaced.as_bytes()); "857a1fd0101252a5f5c6ab202a7d6b06635b2c50bcb50caf7123aff09a60c5a5".into() }).unwrap();
        assert_ne!(ka,kb); assert_ne!(ka,kc);
        // Even if the former event identity collided, it cannot address either
        // new filename. We never use an unbound legacy .ics file as a fallback.
        let colliding_legacy="0123456789abcdef.ics";
        for name in [&ka,&kb,&kc] {
            assert!(name.starts_with("v2-") && name.ends_with(".ics"));
            assert_eq!(name.len(),71); assert_ne!(name,colliding_legacy);
            assert!(!name.contains("example.invalid"));
        }
        assert!(cache_filename(a,|_|String::new()).is_none());
        assert!(cache_filename(a,|_|"/".repeat(64)).is_none());
        assert!(cache_filename(a,|_|"ab".repeat(8)).is_none());
    }
    #[test]
    fn private_calendar_label_never_displays_secret_parts(){
        for url in ["https://user:synthetic-secret@example.invalid/private-path?token=synthetic-query#secret","https://example.invalid?private=synthetic","https://example.invalid#synthetic","https://example.invalid:443/private"]{assert_eq!(host_label(url).as_deref(),Some("example.invalid/…"));}
        assert_eq!(host_label("https://user:secret@[2001:db8::1]:8443/a?x=secret").as_deref(),Some("[2001:db8::1]/…"));
        for bad in ["not-a-url-secret","https://user:token@?secret","https://private%2ftoken/a","https://example.invalid:secret","https://-not-a-host.invalid/path"]{assert_eq!(host_label(bad),None);}
    }
    #[test]
    fn exact_calendar_removal_rejects_stale_row_hash_collision_and_secret_debug(){
        let a="https://example.invalid?private=synthetic-a";let b="https://example.invalid?private=synthetic-b";
        let digest=|bytes:&[u8]|if bytes==a.as_bytes(){"a".repeat(64)}else{"b".repeat(64)};
        let old=CalendarTarget::bind(a,digest).unwrap();let other=CalendarTarget::bind(b,digest).unwrap();
        assert_ne!(old,other);assert!(!format!("{old:?}").contains("synthetic-a"));assert!(!format!("{old:?}").contains("example.invalid"));
        let mut urls=vec![b.to_owned(),a.to_owned(),a.to_owned()];assert!(old.remove_from(&mut urls,digest));assert_eq!(urls,[b]);assert!(!old.remove_from(&mut urls,digest));assert_eq!(urls,[b]);
        let collision=|_:&[u8]|"c".repeat(64);let old=CalendarTarget::bind(a,collision).unwrap();assert_ne!(old,CalendarTarget::bind(b,collision).unwrap());let mut urls=vec![b.to_owned(),a.to_owned()];
        assert!(!old.remove_from(&mut urls,collision));assert_eq!(urls,[b,a]);assert!(CalendarTarget::bind(a,|_|String::new()).is_none());
    }
    #[test]
    fn a_missing_disk_copy_keeps_retained_memory_and_removed_source_is_never_revived() {
        let a = "https://example.invalid/a.ics".to_owned();
        let b = "https://example.invalid/b.ics".to_owned();
        let mut snap = Snapshot::default();
        snap.reconcile(&[a.clone(), b.clone()], vec![(a.clone(), Some(vec!["a"])), (b.clone(), Some(vec!["b"]))]);
        snap.reconcile(&[a.clone(), b.clone()], vec![(a.clone(), None), (b.clone(), Some(vec!["b2"]))]);
        assert_eq!(snap.events().copied().collect::<Vec<_>>(), ["a", "b2"]);
        snap.retain(&[b.clone(), a.clone()]);
        assert_eq!(snap.events().copied().collect::<Vec<_>>(), ["b2", "a"], "ties follow configured subscription order");
        snap.retain(&[a.clone()]);
        snap.reconcile(&[a.clone()], vec![(b.clone(), Some(vec!["late private b"])), (a.clone(), None)]);
        assert_eq!(snap.events().copied().collect::<Vec<_>>(), ["a"]);
        snap.reconcile(&[a.clone()], vec![(a.clone(), Some(vec![]))]);
        assert_eq!(snap.events().count(), 0, "an actual valid empty feed clears old items");
    }
    #[test]
    fn only_closed_envelopes_are_fresh_and_a_genuine_empty_calendar_is_valid() {
        let good = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:test\r\nDTSTART:20261224T100000Z\r\nSUMMARY:Example\r\n BEGIN:literal text\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let empty = "BEGIN:VCALENDAR\nVERSION:2.0\nEND:VCALENDAR\n";
        assert!(complete(good));
        assert!(complete(empty));
        for bad in ["<html>BEGIN:VCALENDAR</html>", "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:test", "BEGIN:VCALENDAR\nBEGIN:VEVENT\nEND:VCALENDAR", "BEGIN:VCALENDAR\nEND:VCALENDAR\n<html>", "BEGIN:VCALENDAR\nBEGIN:VCALENDAR\nEND:VCALENDAR\nEND:VCALENDAR", "END:VCALENDAR", "BEGIN:VCALENDAR\n invalid\nEND:VEVENT\nEND:VCALENDAR"] {
            assert!(!complete(bad), "{bad}");
            assert_eq!(choose(Some(bad), Some(good)), Some((good, CopyKind::Cached)));
        }
        assert_eq!(choose(None, Some(good)), Some((good, CopyKind::Cached)));
        assert_eq!(choose(Some(empty), Some(good)), Some((empty, CopyKind::Fresh)));
        assert_eq!(choose(Some("BEGIN:VCALENDAR"), Some("BEGIN:VCALENDAR")), None);
    }
}
