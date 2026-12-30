//! Click-only HTTPS links from the VEVENT URL property (RFC 5545 §3.8.4.6).
//! Descriptions, attachment URIs and subscription addresses are not actions.
use crate::ics::{Event, EventKey, HiddenEvent};
use std::fmt;

const MAX_URL: usize = 2048;

fn digest(s: &str)->bool { s.len()==64 && s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)) }

// No scheme-relative/credentialed/ambiguous host or Windows path. Public DNS
// names only (including punycode, but never a local/IP/single-label hostname).
fn dns(s:&str)->bool {
    s.len()<=253 && s.contains('.') && s.split('.').all(|label|
        !label.is_empty() && label.len()<=63 && !label.starts_with('-') && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric()||b==b'-'))
        && s.rsplit('.').next().is_some_and(|last|last.bytes().all(|b|b.is_ascii_alphabetic()) || last.starts_with("xn--"))
        && !["local","localhost","internal","lan","home"].contains(&s.rsplit('.').next().unwrap_or(""))
}
fn pieces(s:&str)->Option<(&str,&str,&str)> {
    let (scheme,rest)=s.split_once("://")?;
    let end=rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some((scheme,&rest[..end],&rest[end..]))
}
fn host(authority:&str)->Option<String> {
    // The safe event URI subset does not include credentials or custom ports.
    let name=authority.strip_suffix(":443").unwrap_or(authority);
    let name=name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase();
    dns(&name).then_some(name)
}
fn hex(b:u8)->Option<u8>{match b {b'0'..=b'9'=>Some(b-b'0'),b'a'..=b'f'=>Some(b-b'a'+10),b'A'..=b'F'=>Some(b-b'A'+10),_=>None}}
fn decoded(s:&str)->Option<Vec<u8>> {
    let mut out=Vec::with_capacity(s.len());let mut it=s.bytes();
    while let Some(b)=it.next(){
        if b==b'%' {out.push(hex(it.next()?)?*16+hex(it.next()?)?);}
        else {out.push(b);}
    }
    Some(out)
}
fn allowed_byte(b:u8)->bool {
    b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&()*+,;=%".contains(&b)
}
fn bad_decoded(b:u8)->bool {
    b<=b' ' || b==127 || matches!(b,b'\\'|b'<'|b'>'|b'"'|b'\''|b'`'|b'%')
}

/// Only an absolute HTTPS URI in our conservative web navigation subset.
/// No normalization of the acted-on string; preserve exactly the accepted URL.
pub fn safe_url(s:&str)->bool {
    if s.is_empty()||s.len()>MAX_URL||!s.bytes().all(allowed_byte) {return false;}
    let Some((scheme,authority,tail))=pieces(s)else{return false;};
    if !scheme.eq_ignore_ascii_case("https")||host(authority).is_none(){return false;}
    let Some(bytes)=decoded(tail)else{return false;};
    if bytes.iter().any(|&b|bad_decoded(b)){return false;}
    // Require a well-formed UTF-8 percent-encoded path/query rather than
    // passing an ambiguous byte sequence between different URL handlers.
    let Ok(decoded_tail)=std::str::from_utf8(&bytes)else{return false;};
    if decoded_tail.chars().any(|c|c.is_control()||c.is_whitespace()||matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')) {return false;}
    let path=normalized_path(tail);
    !path.ends_with(b".ics")&&!path.ends_with(b".ical")&&!path.ends_with(b".ifb")
}

fn normalized_path(tail:&str)->Vec<u8>{
    // Feed blocking is deliberately stricter than URI equivalence:
    // ignore queries/fragments, ASCII case, default ports, percent escapes
    // and path dot/slash variants. Never use these bytes as launch input.
    let raw=tail.split(['?','#']).next().unwrap_or_default();
    let mut path=decoded(raw).unwrap_or_else(||raw.as_bytes().to_vec());
    path.make_ascii_lowercase();
    let mut parts:Vec<&[u8]>=vec![];
    for token in path.split(|&b|b==b'/'){
        match token {b""|b"."=>{},b".."=>{parts.pop();},_=>parts.push(token)}
    }
    let mut out=vec![b'/'];out.extend(parts.join(&b'/'));out
}
fn endpoint(s:&str)->Option<(String,Vec<u8>)>{
    let (_,authority,tail)=pieces(s)?;
    // Even a configured feed with credentials/custom port (not accepted for
    // clicks) blocks its ordinary hostname/path variant.
    let a=authority.rsplit('@').next()?;
    let h=a.split(':').next()?.trim_end_matches('.').to_ascii_lowercase();
    if h.is_empty(){return None;}
    Some((h,normalized_path(tail)))
}
fn scrub_scheme(s:&str)->String{
    let low=s.to_ascii_lowercase();
    low.strip_prefix("webcal://").map_or(low.clone(),|r|format!("https://{r}"))
}

/// Never treat a subscription address as a link, including the same private
/// path with a different token or a URL nested in an external redirect.
pub struct FeedGuard { endpoints:Vec<(String,Vec<u8>)>, embedded:Vec<String> }
impl FeedGuard {
    pub fn new<'a>(feeds:impl IntoIterator<Item=&'a str>)->Self{
        let mut endpoints=vec![];let mut embedded=vec![];
        for feed in feeds {
            if let Some(e)=endpoint(feed){endpoints.push(e);}
            if feed.len()<=MAX_URL*2 {
                let v=scrub_scheme(feed);
                if !v.is_empty(){embedded.push(v);}
                if let Some(v)=decoded(feed).and_then(|b|String::from_utf8(b).ok()){
                    let v=scrub_scheme(&v);if !embedded.contains(&v){embedded.push(v);}
                }
            }
        }
        Self{endpoints,embedded}
    }
    pub fn allows(&self,url:&str)->bool{
        if !safe_url(url){return false;}
        if endpoint(url).is_none_or(|e|self.endpoints.contains(&e)){return false;}
        let low=url.to_ascii_lowercase();
        let decoded=decoded(url).and_then(|b|String::from_utf8(b).ok()).unwrap_or_default().to_ascii_lowercase();
        if self.embedded.iter().any(|feed|low.contains(feed)||decoded.contains(feed)){return false;}
        !["https://","http://","webcal://"].into_iter().any(|prefix|
            decoded.match_indices(prefix).any(|(i,_)|endpoint(&decoded[i..]).is_some_and(|e|self.endpoints.contains(&e))))
    }
}

#[derive(Clone,PartialEq,Eq)]
pub struct Link{
    raw:String,
    scoped:Option<(String,String)>, // exact feed digest and URL digest
}
impl fmt::Debug for Link{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.write_str("Link(<redacted>)")}
}
impl Link{
    pub(crate) fn parse(uri:&str)->Option<Self>{
        safe_url(uri).then(||Self{raw:uri.to_owned(),scoped:None})
    }
    pub(crate) fn len(&self)->usize {self.raw.len()}
    pub fn domain(&self)->String{pieces(&self.raw).and_then(|(_,a,_)|host(a)).unwrap_or_default()}
    fn bind(&mut self,source:&str,guard:&FeedGuard,sha:&impl Fn(&[u8])->String)->bool{
        let id=sha(self.raw.as_bytes());
        if !digest(source)||!digest(&id)||!guard.allows(&self.raw){return false;}
        self.scoped=Some((source.to_owned(),id));true
    }
}
/// Raw strings of subscription URLs never enter an action, debug message,
/// accessible name or durable store. Ambiguous source-local UID/occurrences
/// have no link target.
pub fn bind_source(events:&mut [Event], source:&str,guard:&FeedGuard,sha:impl Fn(&[u8])->String){
    use std::collections::HashMap;
    let digest=sha(source.as_bytes());
    let mut counts=HashMap::<(u64,String,Option<i64>),usize>::new();
    for e in events.iter().filter_map(|e|e.key.as_ref()){
        *counts.entry((e.source,e.uid.clone(),e.occurrence)).or_default()+=1;
    }
    for e in events{
        if e.key.as_ref().is_none_or(|k|counts.get(&(k.source,k.uid.clone(),k.occurrence))!=Some(&1))||
            e.link.as_mut().is_some_and(|u|!u.bind(&digest,guard,&sha)){e.link=None;}
    }
}

#[derive(Clone,PartialEq,Eq)]
pub struct Target{
    source:String,
    destination:String,
    event:EventKey,
    start:i64,end:i64,start_utc:Option<i64>,all_day:bool,
}
impl fmt::Debug for Target{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.write_str("EventLinkTarget(<redacted>)")}
}
impl Target{
    pub fn bind(e:&Event)->Option<Self>{
        let (source,destination)=e.link.as_ref()?.scoped.clone()?;
        Some(Self {source,destination,event:e.key.clone()?,start:e.start,end:e.end,start_utc:e.start_utc,all_day:e.all_day})
    }
    fn matches(&self,e:&Event)->bool{
        Self::bind(e).as_ref()==Some(self)
    }
}

/// Resolve only from the latest complete configured snapshot, never the URL
/// captured by a previous UI action. Reject changed times, hidden/removed
/// entries, different URLs and duplicate identities.
pub fn resolve<'a>(
    target:&Target,sources:impl IntoIterator<Item=(&'a str,&'a [Event])>,
    hidden:&[HiddenEvent], guard:&FeedGuard,sha:impl Fn(&[u8])->String
)->Option<&'a str>{
    if hidden.iter().any(|h|h.key==target.event){return None;}
    let mut exact=None;
    for (source,events) in sources {
        if sha(source.as_bytes())!=target.source {continue;}
        if exact.is_some(){return None;}
        let mut copies=events.iter().filter(|e|e.key.as_ref()==Some(&target.event));
        let e=copies.next()?;
        if copies.next().is_some()||!target.matches(e){return None;}
        let raw=&e.link.as_ref()?.raw;
        if sha(raw.as_bytes())!=target.destination||!guard.allows(raw){return None;}
        exact=Some(raw.as_str());
    }
    exact
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::{date::Date,ics};
    fn sha(bytes:&[u8])->String{
        use std::hash::{DefaultHasher,Hash,Hasher};
        let mut h=DefaultHasher::new();bytes.hash(&mut h);format!("{:064x}",h.finish())
    }
    #[test]
    fn only_unambiguous_absolute_https(){
        for value in ["https://example.test/event?id=a_B-0%3D&kind=details#section",
            "https://calendar.example.test/%E2%9C%93","HTTPS://EVENT.EXAMPLE.TEST:443/a"]{assert!(safe_url(value),"{value}");}
        for value in ["http://example.test/a","file:///c:/auto.exe","https://user:pass@example.test/",
            "https://example.test:23/","https://example.test/a%0d%0a","https://example.test/a%00",
            "https://example.test/%22start","https://example.test/%2522","https://example.test/%20a",
            "https://example.test\\@other.test/","https://example.test/%5Cfoo","https://example.test/%zz",
            "https://127.0.0.1/","https://localhost/","https://printer.local/","https://[::1]/",
            "https://example.test/a%2eICS","https://example.test/c.ical","https://example.test/a%E2%80%AE",
            "ms-settings:privacy","javascript:alert(1)","zoommtg://meeting","//example.test/a"]{assert!(!safe_url(value),"{value}");}
    }
    #[test]
    fn feed_destination_and_nested_secret_are_blocked(){
        let feed="https://calendar.example.test/private/feed?token=fixture-secret";
        let guard=FeedGuard::new([feed]);
        for url in [feed,"https://CALENDAR.example.test:443/private/./feed?different=1",
            "https://calendar.example.test/private/%66eed","https://other.example.test/?url=https%3A%2F%2Fcalendar.example.test%2Fprivate%2Ffeed%3Ftoken%3Dfixture-secret"]{
            assert!(!guard.allows(url),"{url}");
        }
        assert!(guard.allows("https://calendar.example.test/event?id=event"));
    }
    #[test]
    fn only_a_single_explicit_event_url_is_eligible(){
        let day=Date::new(2026,12,27);
        let source="https://feed.example.test/private?token=hidden";
        let guard=FeedGuard::new([source]);
        for extra in [
            "DESCRIPTION:https://example.test/description",
            "LOCATION:https://example.test/location",
            "ATTACH:https://example.test/file",
            "URL:https://example.test/a\nURL:https://example.test/b",
            "URL;VALUE=TEXT:https://example.test/a",
            "URL:http://example.test/insecure",
            "BEGIN:VALARM\nURL:https://example.test/hidden\nEND:VALARM",
            "URL:https://feed.example.test/private?token=hidden",
        ]{
            let ics=format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:fixture\nDTSTART:20261227T120000Z\n{extra}\nEND:VEVENT\nEND:VCALENDAR");
            let mut events=ics::subscription(&ics,1,day,day.add(1),&|t|t);
            assert_eq!(events.len(),1,"{extra}");
            bind_source(&mut events,source,&guard,sha);
            assert!(Target::bind(&events[0]).is_none(),"{extra}");
        }
        let body="BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:fixture\nDTSTART:20261227T120000Z\nURL:https://example.test/lo\n ng/path\nEND:VEVENT\nEND:VCALENDAR";
        let mut events=ics::subscription(body,1,day,day.add(1),&|t|t);
        bind_source(&mut events,source,&guard,sha);
        assert!(Target::bind(&events[0]).is_some());
        events[0].key=None;
        bind_source(&mut events,source,&guard,sha);
        assert!(events[0].link.is_none());
    }
    #[test]
    fn exact_recurrence_source_and_click_lifetime(){
        let body="BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:fixture\nSUMMARY:Meeting\nDTSTART:20261227T120000Z\nRRULE:FREQ=DAILY;COUNT=3\nURL:https://meet.example.test/original\nEND:VEVENT\nBEGIN:VEVENT\nUID:fixture\nRECURRENCE-ID:20261228T120000Z\nDTSTART:20261228T130000Z\nURL;VALUE=URI:https://meet.example.test/edited\nEND:VEVENT\nBEGIN:VEVENT\nUID:fixture\nRECURRENCE-ID:20261229T120000Z\nDTSTART:20261229T140000Z\nSTATUS:CANCELLED\nEND:VEVENT\nEND:VCALENDAR";
        let d=Date::new(2026,12,27);let mut events=ics::subscription(body,1,d,d.add(3),&|t|t);
        assert_eq!(events.len(),2);
        let source="https://feed.example.test/private?token=hidden";
        let guard=FeedGuard::new([source]);
        assert!(Target::bind(&events[0]).is_none()); // not yet an authorized snapshot
        bind_source(&mut events,source,&guard,sha);
        let target=Target::bind(&events[1]).unwrap();
        let hit=|v:&[Event],hidden:&[HiddenEvent]|resolve(&target,[(source,v)],hidden,&guard,sha).map(str::to_owned);
        assert_eq!(hit(&events,&[]),Some("https://meet.example.test/edited".into()));
        let mut changed=events.clone();
        changed[1].link=Link::parse("https://meet.example.test/new");
        bind_source(&mut changed,source,&guard,sha);
        assert!(hit(&changed,&[]).is_none());
        assert!(hit(&events,&[HiddenEvent{key:events[1].key.clone().unwrap(),label:"fixture".into()}]).is_none());
        assert!(resolve(&target,[("https://other.example.test/feed",events.as_slice())],&[],&guard,sha).is_none());
        let mut duplicate=events.clone();duplicate.push(events[1].clone());
        assert!(hit(&duplicate,&[]).is_none());
        assert!(!format!("{:?} {:?}",target,events[1].link).contains("meet.example"));
    }
}
