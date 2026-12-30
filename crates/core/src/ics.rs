//! Reads calendars in iCalendar form and lists what happens between two days.
use crate::{calendar_sync, date::{Date, DAY}};
use chrono::{DateTime, LocalResult, Offset, TimeZone};
use chrono_tz::{GapInfo, Tz};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

mod vtimezone;

/// Identity inside one subscription. The source is the cache key, never the secret ICS URL.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventKey {
    pub source: u64,
    pub uid: String,
    /// Original occurrence in the series' own clock, not the displayed time.
    pub occurrence: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HiddenEvent {
    pub key: EventKey,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub title: String,
    pub place: String,
    /// Optional explicit event website; never a source subscription address.
    pub link: Option<crate::calendar_links::Link>,
    /// Local seconds.
    pub start: i64,
    pub end: i64,
    /// Real instant of UTC/TZID events, for elapsed-time countdowns.
    pub start_utc: Option<i64>,
    pub all_day: bool,
    pub key: Option<EventKey>,
}

// A UTC rule recurs in UTC; a named-zone rule recurs in that zone's civil
// clock. Convert each valid occurrence, not just the first one. Floating
// values and all-day dates deliberately have no absolute timezone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clock<'z> { Date, Floating, Utc, Zoned(Tz), Custom(&'z vtimezone::Zone) }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp<'z> { raw: i64, clock: Clock<'z> }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Identity { Date(i64), Floating(i64), Instant(i64) }

fn identity_at_or_after(a: Identity, b: Identity) -> bool {
    match (a,b) {
        (Identity::Date(a),Identity::Date(b)) | (Identity::Floating(a),Identity::Floating(b))
        | (Identity::Instant(a),Identity::Instant(b)) => a>=b,
        _ => false,
    }
}

impl Clock<'_> {
    fn absolute(self) -> bool { matches!(self, Self::Utc | Self::Zoned(_) | Self::Custom(_)) }
}
impl<'z> Stamp<'z> {
    fn instant(self, generated: bool) -> Option<i64> {
        match self.clock {
            Clock::Utc => Some(self.raw),
            Clock::Custom(zone) => zone.instant(self.raw, generated),
            Clock::Zoned(tz) => {
                let wall = DateTime::from_timestamp(self.raw, 0)?.naive_utc();
                match tz.from_local_datetime(&wall) {
                    LocalResult::Single(t) | LocalResult::Ambiguous(t, _) => Some(t.timestamp()),
                    // RFC5545 generated nonexistent times are skipped and do
                    // not count. An explicitly given gap time uses the offset
                    // before the transition, as reported by the IANA library.
                    LocalResult::None if !generated => {
                        let offset = GapInfo::new(&wall, &tz)?.begin?.1.fix().local_minus_utc();
                        self.raw.checked_sub(i64::from(offset))
                    }
                    LocalResult::None => None,
                }
            }
            _ => None,
        }
    }
    fn identity(self, generated: bool) -> Option<Identity> {
        Some(match self.clock {
            Clock::Date => Identity::Date(self.raw),
            Clock::Floating => Identity::Floating(self.raw),
            _ => Identity::Instant(self.instant(generated)?),
        })
    }
    fn concrete(self, generated: bool) -> Option<i64> {
        if self.clock.absolute() { self.instant(generated) } else { Some(self.raw) }
    }
    // A few providers omit the matching TZID on an exception. Its exact UID
    // identifies the master, so a floating *reference* uses the series clock,
    // never the receiver's arbitrary local zone. Explicit UTC stays UTC.
    fn reference(mut self, clock: Clock<'z>) -> Self {
        if self.clock == Clock::Floating && clock.absolute() { self.clock = clock; }
        self
    }
    fn in_clock(self, clock: Clock<'_>) -> Option<i64> {
        if self.clock == clock { return Some(self.raw); }
        if self.clock.absolute() && clock.absolute() {
            let utc = self.instant(false)?;
            return match clock {
                Clock::Utc => Some(utc),
                Clock::Custom(zone) => zone.wall(utc),
                Clock::Zoned(tz) => Some(DateTime::from_timestamp(utc, 0)?.with_timezone(&tz).naive_local().and_utc().timestamp()),
                _ => None,
            };
        }
        None
    }
}

/// A DURATION with days/weeks is nominal in the event's civil clock.
/// Hours/minutes/seconds are elapsed time after those days. DTEND retains
/// the existing exact elapsed duration for recurring DATE-TIME events.
#[derive(Clone, Copy)]
enum Span { Exact(i64), Nominal { days: i64, seconds: i64 } }
impl Span {
    fn end(self, start: Stamp<'_>, concrete: i64) -> Option<i64> {
        match self {
            Self::Exact(secs) => concrete.checked_add(secs),
            Self::Nominal { days, seconds } => {
                let after_days = if days == 0 { concrete } else {
                    let raw = start.raw.checked_add(days.checked_mul(DAY)?)?;
                    if raw > (Date::new(9999,12,31).days()+1)*DAY { return None; }
                    (Stamp { raw, ..start }).concrete(false)?
                };
                after_days.checked_add(seconds)
                    .filter(|&t| t <= (Date::new(9999,12,31).days()+2)*DAY)
            }
        }
    }
    fn lookback(self) -> i64 {
        match self {
            Self::Exact(secs) => secs,
            // A civil day can be longer than 24h across a fall-back; the
            // absolute-clock query also keeps its existing timezone pad.
            Self::Nominal { days, seconds } => days*DAY+seconds+if days>0 {2*DAY}else{0},
        }
    }
}

/// Positive RFC5545 VEVENT duration. DATE allows whole days or weeks only.
/// The week form is exclusive; time fields are ordered H/M/S, with no gaps.
fn event_duration(text: &str, all_day: bool) -> Option<Span> {
    const MAX_DAYS: i64 = 10_000 * 366;
    let v=text.trim();
    if !v.is_ascii() { return None; }
    let mut rest=v.strip_prefix('+').unwrap_or(v).strip_prefix('P')?;
    let field=|s: &str| -> Option<(i64,u8,usize)> {
        let n=s.bytes().take_while(u8::is_ascii_digit).count();
        if n==0 {return None;}
        Some((s[..n].parse().ok()?,*s.as_bytes().get(n)?,n+1))
    };
    let mut days=0;
    let mut seconds=0i64;
    if !rest.starts_with('T') {
        let (n,unit,len)=field(rest)?;
        rest=&rest[len..];
        days=match unit {
            b'W' if rest.is_empty()=>n.checked_mul(7)?,
            b'D'=>n,
            _=>return None,
        };
        if days>MAX_DAYS {return None;}
    }
    if !rest.is_empty() {
        if all_day {return None;}
        rest=rest.strip_prefix('T')?;
        if rest.is_empty() {return None;}
        let mut previous=0;
        while !rest.is_empty() {
            let (n,unit,len)=field(rest)?;
            let (order,scale)=match unit {b'H'=>(1,3600),b'M'=>(2,60),b'S'=>(3,1),_=>return None};
            if order<=previous {return None;}
            // RFC5545 nests optional seconds within minutes when hours are present.
            if previous==1 && order==3 { return None; }
            previous=order;
            seconds=seconds.checked_add(n.checked_mul(scale)?)?;
            rest=&rest[len..];
        }
    }
    (days*DAY+seconds.min(MAX_DAYS*DAY+1)>0 && seconds<=MAX_DAYS*DAY)
        .then_some(Span::Nominal {days,seconds})
}

#[derive(Clone, Copy)]
enum RdateEnd<'z> { Explicit(Stamp<'z>), Duration(Span) }
#[derive(Clone, Copy)]
struct Rdate<'z> { start: Stamp<'z>, end: Option<RdateEnd<'z>> }

#[derive(Default, Clone)]
struct Raw<'z> {
    title: String,
    place: String,
    link: Option<crate::calendar_links::Link>,
    link_seen: bool,
    start: Option<Stamp<'z>>,
    end: Option<Stamp<'z>>,
    end_present: bool,
    duration: Option<String>,
    duration_duplicate: bool,
    rule: String,
    skip: Vec<Stamp<'z>>,
    dates: Vec<Rdate<'z>>,
    recurrence_id: Option<Stamp<'z>>,
    recurrence_present: bool,
    unsupported_exclusion: bool,
    range_change: bool,
    uid: String,
    cancelled: bool,
}

fn unescape(s: &str) -> String {
    // Decode one escape at a time: `\\\\n` is a literal backslash and n,
    // not a newline introduced by a second string replacement.
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match if c == '\\' { chars.next() } else { None } {
            Some('n' | 'N') => out.push(' '),
            Some(sign @ (',' | ';' | '\\')) => out.push(sign),
            Some(other) => out.extend([c, other]),
            None => out.push(c),
        }
    }
    out.trim().to_owned()
}

/// Find the value separator without treating a colon inside a quoted parameter as one.
fn property(line: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    for (i, b) in line.bytes().enumerate() {
        if b == b'"' { quoted = !quoted; }
        if b == b':' && !quoted { return Some((&line[..i], &line[i+1..])); }
    }
    None
}

fn time_params(head: &str) -> Option<(Option<&str>, Option<&str>)> {
    let mut tzid = None;
    let mut value_type = None;
    let mut quoted = false;
    for param in head.split(|c| {
        if c == '"' { quoted = !quoted; }
        c == ';' && !quoted
    }).skip(1) {
        let (name, value) = param.split_once('=')?;
        let value = value.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(value);
        if name.eq_ignore_ascii_case("TZID") {
            if tzid.replace(value).is_some() { return None; }
        } else if name.eq_ignore_ascii_case("VALUE") {
            if value_type.replace(value).is_some() { return None; }
        }
    }
    Some((tzid, value_type))
}

/// Strict RFC DATE/DATE-TIME. Prefer bundled IANA data, then a validated
/// calendar-local VTIMEZONE. Unknown zones are never treated as device local.
fn stamp<'z>(head: &str, v: &str, zones: Option<&'z vtimezone::Zones>) -> Option<Stamp<'z>> {
    let (tzid, value_type) = time_params(head)?;
    stamp_with_params(tzid, value_type, v, zones)
}

fn stamp_with_params<'z>(tzid: Option<&str>, value_type: Option<&str>, v: &str, zones: Option<&'z vtimezone::Zones>) -> Option<Stamp<'z>> {
    if !v.is_ascii() || !matches!(v.len(), 8 | 15 | 16) { return None; }
    let n = |a: usize, b: usize| {
        let s = v.get(a..b)?;
        s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse::<i64>().ok()).flatten()
    };
    let d = Date::new(n(0,4)? as i32, n(4,6)? as u8, n(6,8)? as u8);
    if !(1..=9999).contains(&d.y) || !(1..=12).contains(&d.m) || d.d == 0 || d.d > d.month_len() { return None; }
    if v.len() == 8 {
        if tzid.is_some() || value_type.is_some_and(|t| !t.eq_ignore_ascii_case("DATE")) { return None; }
        return Some(Stamp { raw: d.days()*DAY, clock: Clock::Date });
    }
    if !v.as_bytes()[8].eq_ignore_ascii_case(&b'T') || value_type.is_some_and(|t| !t.eq_ignore_ascii_case("DATE-TIME")) { return None; }
    let (h,m,s) = (n(9,11)?, n(11,13)?, n(13,15)?);
    if h > 23 || m > 59 || s > 60 { return None; }
    let utc = v.len() == 16;
    let clock = if utc {
        if tzid.is_some() || !v.as_bytes()[15].eq_ignore_ascii_case(&b'Z') { return None; }
        Clock::Utc
    } else if let Some(tzid) = tzid {
        if let Ok(iana) = tzid.parse() { Clock::Zoned(iana) }
        else { Clock::Custom(vtimezone::lookup(zones?, tzid)?) }
    } else { Clock::Floating };
    Some(Stamp { raw: d.days()*DAY + h*3600 + m*60 + s.min(59), clock })
}

/// RDATE with VALUE=PERIOD supplies a per-instance length, not just another
/// start time. Parse both ends under the same exact DATE-TIME parameters.
fn rdate<'z>(head: &str, value: &str, zones: &'z vtimezone::Zones) -> Option<Rdate<'z>> {
    let (tzid, kind)=time_params(head)?;
    if !kind.is_some_and(|k| k.eq_ignore_ascii_case("PERIOD")) {
        return Some(Rdate { start: stamp_with_params(tzid, kind, value, Some(zones))?, end: None });
    }
    let (first,last)=value.split_once('/')?;
    let time=|v|stamp_with_params(tzid, Some("DATE-TIME"), v, Some(zones));
    let start=time(first)?;
    let end=if last.starts_with('P') || last.starts_with("+P") {
        RdateEnd::Duration(event_duration(last,false)?)
    } else { RdateEnd::Explicit(time(last)?) };
    Some(Rdate { start, end: Some(end) })
}

const MAX_DATES_PER_EVENT: usize = 8192;
const MAX_OUTPUT: usize = 50_000;
const MAX_OUTPUT_TEXT: usize = 16 << 20;
const MAX_PERIODS: usize = 73_000;
const TOTAL_PERIOD_BUDGET: usize = 1_000_000;

/// Everything touching `from..to` (days, `to` excluded). `to_local` converts each UTC instant.
pub fn events(text: &str, from: Date, to: Date, to_local: &dyn Fn(i64) -> i64) -> Vec<Event> {
    subscription(text, 0, from, to, to_local)
}
pub fn subscription(text: &str, source: u64, from: Date, to: Date, to_local: &dyn Fn(i64) -> i64) -> Vec<Event> {
    subscription_checked(text, source, from, to, to_local).unwrap_or_default()
}

/// None means resource limits prevented a complete expansion. The worker then
/// retains its last good source instead of replacing it with partial output.
pub fn subscription_checked(text: &str, source: u64, from: Date, to: Date, to_local: &dyn Fn(i64) -> i64) -> Option<Vec<Event>> {
    if text.len() > calendar_sync::MAX_BYTES { return None; }
    let unfolded = calendar_sync::unfold(text);
    let mut budget = TOTAL_PERIOD_BUDGET;
    let zones = vtimezone::read(&unfolded, &mut budget)?;
    let mut raws = Vec::<Raw<'_>>::new();
    let mut cur: Option<Raw<'_>> = None;
    let mut nested = 0u32;
    for line in unfolded.lines() {
        let Some((head, val)) = property(line) else { continue };
        let name = head.split(';').next().unwrap_or("").to_ascii_uppercase();
        if name == "BEGIN" {
            if val.eq_ignore_ascii_case("VEVENT") && cur.is_none() {
                cur = Some(Raw::default()); nested = 0;
            } else if cur.is_some() { nested += 1; if nested > 32 { return None; } }
            continue;
        }
        if name == "END" {
            if nested > 0 { nested -= 1; }
            else if val.eq_ignore_ascii_case("VEVENT") {
                raws.extend(cur.take());
                if raws.len() > calendar_sync::MAX_EVENTS { return None; }
            }
            continue;
        }
        let Some(r) = cur.as_mut().filter(|_| nested == 0) else { continue };
        match name.as_str() {
            "SUMMARY" => r.title = unescape(val),
            "LOCATION" => r.place = unescape(val),
            "URL" => {
                // URI, unlike SUMMARY/LOCATION TEXT: no text-unescape, and
                // duplicate properties never select whichever comes last.
                let supported=head.split_once(';').is_none_or(|(_,param)|param.eq_ignore_ascii_case("VALUE=URI")||param.eq_ignore_ascii_case("VALUE=\"URI\""));
                r.link=if !r.link_seen&&supported {crate::calendar_links::Link::parse(val)} else {None};
                r.link_seen=true;
            }
            "DTSTART" => r.start = stamp(head, val, Some(&zones)),
            "DTEND" => { r.end_present = true; r.end = stamp(head, val, Some(&zones)); }
            "DURATION" => if r.duration.replace(val.to_owned()).is_some() {r.duration_duplicate=true;},
            "RRULE" => if r.rule.is_empty() { r.rule = val.to_ascii_uppercase(); } else { r.rule = "UNSUPPORTED".into(); },
            "EXDATE" => {
                for value in val.split(',') {
                    if r.skip.len() >= MAX_DATES_PER_EVENT { return None; }
                    if let Some(t)=stamp(head,value,Some(&zones)) { r.skip.push(t); }
                    else { r.unsupported_exclusion=true; }
                }
            }
            "RDATE" => {
                for value in val.split(',') {
                    if r.dates.len() >= MAX_DATES_PER_EVENT { return None; }
                    if let Some(t)=rdate(head,value,&zones) { r.dates.push(t); }
                    // Losing an explicit occurrence is not an honest complete
                    // refresh, including a malformed or unknown PERIOD zone.
                    else { r.unsupported_exclusion=true; }
                }
            }
            "RECURRENCE-ID" => {
                r.recurrence_present = true;
                r.recurrence_id = stamp(head, val, Some(&zones));
                // THISANDFUTURE changes the rule beyond the explicit instance;
                // without full range semantics do not invent its later times.
                for param in head.split(';').skip(1) {
                    if let Some((k,v)) = param.split_once('=') {
                        if k.eq_ignore_ascii_case("RANGE") {
                            if v.trim_matches('"').eq_ignore_ascii_case("THISANDFUTURE") { r.range_change=true; }
                            else { r.unsupported_exclusion=true; }
                        }
                    }
                }
            }
            "UID" => r.uid = val.trim().to_string(),
            "STATUS" => r.cancelled = val.eq_ignore_ascii_case("CANCELLED"),
            _ => {}
        }
    }
    // A closed document containing unresolvable live start/end or exception
    // information is not an honest empty calendar. Preserve last good at the
    // source boundary rather than caching an incorrectly cleared agenda.
    if raws.iter().any(|r| r.unsupported_exclusion || r.recurrence_present && r.recurrence_id.is_none()
        || !r.cancelled && (r.start.is_none() || r.end_present && r.end.is_none())) { return None; }
    let masters: HashMap<&str, Clock<'_>> = raws.iter().filter(|r| !r.uid.is_empty() && !r.recurrence_present)
        .filter_map(|r| Some((r.uid.as_str(), r.start?.clock))).collect();
    fn reference<'z>(masters: &HashMap<&str, Clock<'z>>, r: &Raw<'z>, t: Stamp<'z>) -> Stamp<'z> {
        t.reference(masters.get(r.uid.as_str()).copied().unwrap_or(t.clock))
    }
    let mut moved = HashMap::<(&str, Identity), bool>::new();
    let mut cancelled_series = HashSet::new();
    let mut ranges = HashMap::<&str, Identity>::new();
    for r in raws.iter().filter(|r| !r.uid.is_empty()) {
        let Some(id) = r.recurrence_id else {
            if r.cancelled { cancelled_series.insert(r.uid.as_str()); }
            continue;
        };
        let id = reference(&masters,r,id);
        if let Some(&clock) = masters.get(r.uid.as_str()) {
            id.in_clock(clock)?; // mismatched date/instant cannot safely cancel a master
        }
        let identity = id.identity(false)?;
        moved.entry((r.uid.as_str(),identity)).and_modify(|cancelled| *cancelled |= r.cancelled).or_insert(r.cancelled);
        if r.range_change {
            ranges.entry(r.uid.as_str()).and_modify(|old| { if identity_at_or_after(*old,identity) { *old=identity; } }).or_insert(identity);
        }
    }
    let (lo, hi) = (from.days()*DAY, to.days()*DAY);
    let mut out = Vec::new();
    let mut output_text = 0usize;
    for r in &raws {
        let Some(start) = r.start else { continue };
        if r.cancelled || cancelled_series.contains(r.uid.as_str()) { continue; }
        // A feed with both live and cancelled records for the same original
        // occurrence must not advertise it. This parser does not resolve
        // revision precedence; file order is not authority to reactivate it.
        if let Some(original) = r.recurrence_id.filter(|_| !r.uid.is_empty()) {
            let identity = reference(&masters,r,original).identity(false)?;
            if moved.get(&(r.uid.as_str(),identity)) == Some(&true) { continue; }
        }
        let all_day = start.clock == Clock::Date;
        let initial = start.concrete(false)?;
        let span = match r.end {
            Some(e) if e.clock == start.clock || e.clock.absolute() && start.clock.absolute() => Span::Exact(e.concrete(false)?.checked_sub(initial)?),
            Some(_) => return None,
            // Prefer a valid explicit DTEND if a provider sends both.
            None if r.duration_duplicate => return None,
            None => match r.duration.as_deref() {
                Some(text) => event_duration(text,all_day)?,
                None => Span::Exact(if all_day {DAY}else{0}),
            },
        };
        let end=span.end(start,initial)?;
        if end < initial || all_day && end == initial { return None; }
        let mut skip = HashSet::new();
        for &t in &r.skip {
            let t = t.reference(start.clock);
            t.in_clock(start.clock)?;
            skip.insert(t.identity(false)?);
        }
        // A PERIOD at the same recurrence identity overrides the master's
        // length (even if also emitted by RRULE/DTSTART). Resolve explicit
        // periods before expansion so the result does not depend on order.
        let mut dates = Vec::new();
        let mut period_ends = HashMap::<Identity, i64>::new();
        if !r.recurrence_present {
            for date in &r.dates {
                let instance=date.start.reference(start.clock);
                instance.in_clock(start.clock)?; // mismatched values are not a complete feed
                let identity=instance.identity(false)?;
                if let Some(period)=date.end {
                    if instance.clock==Clock::Date { return None; }
                    let actual=instance.concrete(false)?;
                    let end=match period {
                        RdateEnd::Explicit(last)=>{
                            let last=last.reference(instance.clock);
                            last.in_clock(instance.clock)?;
                            last.concrete(false)?
                        }
                        RdateEnd::Duration(duration)=>duration.end(instance,actual)?,
                    };
                    if end<=actual { return None; }
                    if period_ends.insert(identity,end).is_some_and(|previous|previous!=end) { return None; }
                }
                dates.push(instance);
            }
        }
        let mut seen = HashSet::new();
        let mut push = |s: Stamp<'_>, generated: bool| -> bool {
            // An RDATE must be in a compatible clock/value type; never mix
            // an all-day date with an instant or float with a different series.
            if !(s.clock == start.clock || s.clock.absolute() && start.clock.absolute()) { return true; }
            let Some(identity) = s.identity(generated) else { return true };
            if skip.contains(&identity) || !r.recurrence_present && (moved.contains_key(&(r.uid.as_str(), identity))
                || ranges.get(r.uid.as_str()).is_some_and(|cut| identity_at_or_after(identity,*cut))) { return true; }
            let Some(actual) = s.concrete(generated) else { return true };
            // Ordinary UTC RDATE inherits the master's nominal civil
            // duration; an explicit PERIOD has its own computed endpoint.
            let end=if let Some(&end)=period_ends.get(&identity) { end } else {
                let Some(raw) = s.in_clock(start.clock) else { return false };
                let Some(end) = span.end(Stamp { raw, clock: start.clock }, actual) else { return false };
                end
            };
            if end < actual { return false; }
            let (display, display_end) = if s.clock.absolute() { (to_local(actual), to_local(end)) } else { (actual,end) };
            if display >= hi || display_end <= lo && display < lo || !seen.insert(identity) { return true; }
            if out.len() >= MAX_OUTPUT { return false; }
            // Repeated long summaries, locations and UIDs otherwise multiply a
            // small input into gigabytes of cloned event strings.
            let bytes = r.title.len().saturating_add(r.place.len()).saturating_add(r.uid.len())
                .saturating_add(r.link.as_ref().map_or(0,crate::calendar_links::Link::len));
            output_text = output_text.saturating_add(bytes);
            if output_text > MAX_OUTPUT_TEXT { return false; }
            let occurrence = r.recurrence_id.and_then(|t| reference(&masters,r,t).in_clock(masters.get(r.uid.as_str()).copied().unwrap_or(t.clock)))
                .or_else(|| if !r.rule.is_empty() || s != start { s.in_clock(start.clock) } else { None });
            let key = (!r.uid.is_empty()).then(|| EventKey { source, uid: r.uid.clone(), occurrence });
            out.push(Event { title: r.title.clone(), place: r.place.clone(), link:r.link.clone(), start: display, end: display_end, start_utc: s.clock.absolute().then_some(actual), all_day, key });
            true
        };
        if r.recurrence_present || r.rule.is_empty() {
            if !push(start, false) { return None; }
        } else if let Some(rule) = Rule::parse(&r.rule, start) {
            // Absolute and named-zone wall clocks may differ from the user's
            // clock by a day near midnight. Expand with a conservative pad,
            // then filter on actual displayed local times in push().
            let pad = if start.clock.absolute() { 2*DAY } else { 0 };
            repeat(&rule, start, lo.saturating_sub(span.lookback()).saturating_sub(pad), hi.saturating_add(pad), &mut budget, &mut push)?;
        } else {
            // Unsupported recurrence constraints are not an invitation to
            // guess a simpler schedule. Preserve its explicit seed only.
            if !push(start, false) { return None; }
        }
        // PERIODs are considered even if their distinct duration makes them
        // overlap the query from before the master's ordinary lookback.
        for date in dates {
            if !push(date, false) { return None; }
        }
    }
    out.sort_by(|a,b| (a.start,&a.title).cmp(&(b.start,&b.title)));
    Some(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Freq { Daily, Weekly, Monthly, Yearly }
struct Rule {
    freq: Freq,
    interval: i64,
    count: Option<i64>,
    until: Option<Stamp<'static>>,
    by_day: Vec<(i64,usize)>,
    month_day: Vec<i64>,
    month: Vec<i64>,
    by_pos: Vec<i64>,
    week_start: usize,
}
fn weekday(name: &str) -> Option<usize> { ["MO","TU","WE","TH","FR","SA","SU"].iter().position(|d| *d == name) }
fn list_numbers(v: &str, min: i64, max: i64, zero: bool) -> Option<Vec<i64>> {
    let mut values = Vec::new();
    for v in v.split(',') {
        let n: i64 = v.parse().ok()?;
        if n < min || n > max || !zero && n == 0 { return None; }
        if !values.contains(&n) { values.push(n); }
    }
    Some(values)
}
impl Rule {
    fn parse(text: &str, start: Stamp<'_>) -> Option<Self> {
        Self::parse_with(text, start, None)
    }
    fn parse_with(text: &str, start: Stamp<'_>, transition_from: Option<i64>) -> Option<Self> {
        let mut parts = HashMap::new();
        for p in text.split(';') {
            let (k,v) = p.split_once('=')?;
            if !matches!(k,"FREQ"|"INTERVAL"|"COUNT"|"UNTIL"|"BYDAY"|"BYMONTHDAY"|"BYMONTH"|"BYSETPOS"|"WKST") || v.is_empty() || parts.insert(k,v).is_some() { return None; }
        }
        let freq = match *parts.get("FREQ")? { "DAILY"=>Freq::Daily,"WEEKLY"=>Freq::Weekly,"MONTHLY"=>Freq::Monthly,"YEARLY"=>Freq::Yearly,_=>return None };
        let positive = |k, max| -> Option<Option<i64>> {
            match parts.get(k) { Some(v) => { let n = v.parse::<i64>().ok()?; (n>0 && n<=max).then_some(Some(n)) }, None=>Some(None) }
        };
        let interval = positive("INTERVAL",100_000)?.unwrap_or(1);
        let count = positive("COUNT",i64::MAX)?;
        if count.is_some() && parts.contains_key("UNTIL") { return None; }
        let until = match parts.get("UNTIL") {
            Some(v) => {
                let mut stamp = stamp("", v, None)?;
                if let Some(before) = transition_from {
                    // Observance UNTIL is UTC; its repetitions use the clock
                    // before the transition, which is not yet a resolved zone.
                    if stamp.clock != Clock::Utc { return None; }
                    stamp = Stamp { clock: Clock::Floating, raw: stamp.raw.checked_add(before)? };
                }
                Some(stamp)
            }
            None => None,
        };
        if let Some(u) = until {
            if start.clock == Clock::Date && u.clock != Clock::Date
                || u.clock != Clock::Date && start.clock.absolute() != u.clock.absolute() { return None; }
        }
        let mut by_day = Vec::new();
        if let Some(days) = parts.get("BYDAY") {
            for part in days.split(',') {
                let (n,d) = part.split_at_checked(part.len().checked_sub(2)?)?;
                let ord: i64 = if n.is_empty() { 0 } else { let v=n.parse().ok()?; if v==0 || !(-5..=5).contains(&v) { return None; } v };
                if ord != 0 && !(freq == Freq::Monthly || freq == Freq::Yearly && parts.contains_key("BYMONTH")) { return None; }
                let day=(ord,weekday(d)?);
                if !by_day.contains(&day) { by_day.push(day); }
            }
            // Year-wide nth weekday rules are deliberately not approximated.
            if freq == Freq::Yearly && !parts.contains_key("BYMONTH") { return None; }
        }
        let nums = |k,min,max,zero| -> Option<Vec<i64>> { match parts.get(k) { Some(v)=>list_numbers(v,min,max,zero), None=>Some(vec![]) } };
        let month_day=nums("BYMONTHDAY",-31,31,false)?;
        let month=nums("BYMONTH",1,12,false)?;
        let by_pos=nums("BYSETPOS",-366,366,false)?;
        if !month_day.is_empty() && matches!(freq,Freq::Daily|Freq::Weekly) { return None; }
        if !by_pos.is_empty() && (!(freq == Freq::Monthly || freq == Freq::Yearly && !month.is_empty())
            || by_day.is_empty() && month_day.is_empty() && month.is_empty()) { return None; }
        let week_start=match parts.get("WKST") { Some(v) if freq==Freq::Weekly=>weekday(v)?, Some(_)=>return None, None=>0 };
        Some(Self {freq,interval,count,until,by_day,month_day,month,by_pos,week_start})
    }
    fn within_until(&self, s: Stamp<'_>, generated: bool) -> bool {
        let Some(until)=self.until else { return true };
        if until.clock==Clock::Date { s.raw <= until.raw+DAY-1 }
        else if until.clock.absolute() { match (s.instant(generated),until.instant(false)) { (Some(a),Some(b))=>a<=b,_=>false } }
        else { s.raw<=until.raw }
    }
    fn month_days(&self, first: Date, default_day: u8) -> Vec<Date> {
        let len=first.month_len() as i64;
        if self.by_day.is_empty() && self.month_day.is_empty() {
            return if i64::from(default_day)<=len { vec![Date{d:default_day,..first}] } else { vec![] };
        }
        let weekday=first.weekday();
        (0..len).filter(|&day| {
            let by_day=self.by_day.is_empty() || self.by_day.iter().any(|&(n,w)| (weekday+day as usize)%7==w && (n==0 || n==day/7+1 || n==-((len-1-day)/7+1)));
            let by_month=self.month_day.is_empty() || self.month_day.contains(&(day+1)) || self.month_day.contains(&(day-len));
            by_day && by_month
        }).map(|d| first.add(d)).collect()
    }
    fn select_positions(&self, days: Vec<Date>) -> Vec<Date> {
        if self.by_pos.is_empty() { return days; }
        let count=days.len() as i64;
        days.into_iter().enumerate().filter_map(|(i,d)| {
            let i=i as i64+1;
            (self.by_pos.contains(&i) || self.by_pos.contains(&(i-count-1))).then_some(d)
        }).collect()
    }
}

fn repeat<'z>(rule: &Rule, start: Stamp<'z>, lo: i64, hi: i64, budget: &mut usize, push: &mut dyn FnMut(Stamp<'z>,bool)->bool) -> Option<()> {
    let d0=Date::of(start.raw);
    let tod=start.raw.rem_euclid(DAY);
    let d_lo=Date::of(lo.max(Date::new(1,1,1).days()*DAY));
    // Without COUNT, old periods need not be replayed. With COUNT, count all
    // accepted rule instances; the global budget protects pathological input.
    let first=if rule.count.is_none() {
        let periods=match rule.freq {
            Freq::Daily=>d_lo.days()-d0.days(), Freq::Weekly=>(d_lo.days()-d0.days()).div_euclid(7),
            Freq::Monthly=>i64::from(d_lo.y-d0.y)*12+i64::from(d_lo.m)-i64::from(d0.m), Freq::Yearly=>i64::from(d_lo.y-d0.y),
        };
        (periods.div_euclid(rule.interval)-1).max(0)
    } else { 0 };
    let mut left=rule.count.unwrap_or(i64::MAX);
    let last_day=Date::new(9999,12,31).days();
    for period in 0..MAX_PERIODS {
        if *budget==0 { return None; }
        *budget-=1;
        if left<=0 { return Some(()); }
        let k=(first+period as i64).checked_mul(rule.interval)?;
        let (boundary,days)=match rule.freq {
            Freq::Daily=>{
                if k>last_day-d0.days() { return Some(()); }
                let d=d0.add(k);
                (d,if rule.by_day.is_empty() || rule.by_day.iter().any(|&(_,w)| w==d.weekday()) { vec![d] } else { vec![] })
            }
            Freq::Weekly=>{
                let week=d0.add(-(((d0.weekday()+7-rule.week_start)%7) as i64));
                let days=k.checked_mul(7)?;
                if days>last_day-week.days() { return Some(()); }
                let week=week.add(days);
                let mut weekdays=if rule.by_day.is_empty() { vec![d0.weekday()] } else { rule.by_day.iter().map(|&(_,w)|w).collect() };
                weekdays.sort_by_key(|&w|(w+7-rule.week_start)%7); weekdays.dedup();
                (week,weekdays.into_iter().map(|w|week.add(((w+7-rule.week_start)%7) as i64)).collect())
            }
            Freq::Monthly=>{
                let months=i64::from(9999-d0.y)*12+i64::from(12-d0.m);
                if k>months { return Some(()); }
                let month=Date{d:1,..d0}.add_months(k as i32);
                (month,if rule.month.is_empty() || rule.month.contains(&i64::from(month.m)) {
                    rule.select_positions(rule.month_days(month,d0.d))
                } else { vec![] })
            }
            Freq::Yearly=>{
                if k>i64::from(9999-d0.y) { return Some(()); }
                let year=d0.y+k as i32;
                let mut months=if !rule.month.is_empty() { rule.month.clone() }
                    else if !rule.month_day.is_empty() { (1..=12).collect() } else { vec![i64::from(d0.m)] };
                months.sort(); months.dedup();
                let days=months.into_iter().flat_map(|m|rule.month_days(Date::new(year,m as u8,1),d0.d)).collect();
                (Date::new(year,1,1),rule.select_positions(days))
            }
        };
        if boundary.days()*DAY>=hi { return Some(()); }
        for d in days {
            if *budget==0 { return None; }
            *budget-=1;
            if d.y>9999 { return Some(()); }
            let raw=d.days()*DAY+tod;
            if raw<start.raw { continue; }
            if raw>=hi || left<=0 { return Some(()); }
            // BYMONTH limits daily and weekly rules too, before COUNT is
            // consumed. Monthly/yearly choices were already filtered above.
            if !rule.month.is_empty() && !rule.month.contains(&i64::from(d.m)) { continue; }
            let s=Stamp{raw,clock:start.clock};
            let generated=raw!=start.raw;
            if s.concrete(generated).is_none() { continue; }
            if !rule.within_until(s,generated) { return Some(()); }
            left-=1;
            if raw>=lo && !push(s,generated) { return None; }
        }
    }
    None // bounded expansion, never publish a partial cache
}

#[cfg(test)]
mod tests {
    use super::*;
    fn list(body: &str, from: Date, days: i64) -> Vec<(String, String)> {
        let t = format!("BEGIN:VCALENDAR\r\n{}\r\nEND:VCALENDAR", body.replace('\n', "\r\n"));
        events(&t, from, from.add(days), &|u| u + 3600).into_iter().map(|e| (e.title, format!("{} {}", Date::of(e.start).key(), crate::date::clock(crate::date::minutes(e.start), true)))).collect()
    }
    #[test]
    fn signs_with_a_backslash() {
        for (written, meant) in [
            (r"\\\\srv\\new\\notes", r"\\srv\new\notes"),
            (r"Room 1\, left\; up\nBring tea\NThanks", "Room 1, left; up Bring tea Thanks"),
            (r"a\\, b", r"a\, b"),
            (r"C:\temp", r"C:\temp"),
            ("end\\", "end\\"),
        ] {
            assert_eq!(unescape(written), meant, "{written}");
        }
    }
    const NEW_YORK: &str = "BEGIN:VTIMEZONE\nTZID:America/New_York\nBEGIN:DAYLIGHT\nTZOFFSETFROM:-0500\nTZOFFSETTO:-0400\nDTSTART:19700308T020000\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU\nEND:DAYLIGHT\nBEGIN:STANDARD\nTZOFFSETFROM:-0400\nTZOFFSETTO:-0500\nDTSTART:19701101T020000\nRRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=1SU\nEND:STANDARD\nEND:VTIMEZONE";
    #[test]
    fn dates_that_were_added() {
        let at = |body: &str| list(&format!("{NEW_YORK}\nBEGIN:VEVENT\nUID:a\nSUMMARY:x\n{body}\nEND:VEVENT"), Date::new(2026, 12, 1), 31).into_iter().map(|e| e.1).collect::<Vec<_>>();
        assert_eq!(at("DTSTART:20261201T090000\nRDATE:20261209T100000,20261217T090000\nRDATE:20261203T090000"), ["2026-12-01 9:00", "2026-12-03 9:00", "2026-12-09 10:00", "2026-12-17 9:00"]);
        assert_eq!(at("DTSTART:20261201T090000\nRRULE:FREQ=WEEKLY;COUNT=2\nRDATE:20261208T090000,20261210T090000"), ["2026-12-01 9:00", "2026-12-08 9:00", "2026-12-10 9:00"], "in both is still once");
        assert_eq!(
            at("DTSTART;TZID=America/New_York:20261201T093000\nRDATE;TZID=America/New_York:20261202T093000\nRDATE;VALUE=PERIOD:20261203T143000Z/PT1H"),
            ["2026-12-01 15:30", "2026-12-02 15:30", "2026-12-03 15:30"]
        );
        assert_eq!(at("DTSTART;VALUE=DATE:20261224\nRDATE;VALUE=DATE:20261231"), ["2026-12-24 0:00", "2026-12-31 0:00"]);
        assert_eq!(at("DTSTART:20261201T090000\nRDATE:20261209T090000,20261210T090000\nEXDATE:20261209T090000"), ["2026-12-01 9:00", "2026-12-10 9:00"]);
    }
    #[test]
    fn every_rule_keeps_to_its_months() {
        let days = |rule: &str, start: &str, from: Date, n| {
            let r = list(&format!("BEGIN:VEVENT\nSUMMARY:x\nDTSTART:{start}\nRRULE:{rule}\nEND:VEVENT"), from, n);
            r.into_iter().map(|e| e.1.split(' ').next().unwrap().to_string()).collect::<Vec<_>>()
        };
        let year = |rule: &str, start: &str| days(rule, start, Date::new(2026, 1, 1), 365);
        assert_eq!(year("FREQ=MONTHLY;BYMONTH=1,4,7,10;BYMONTHDAY=1", "20260101T090000"), ["2026-01-01", "2026-04-01", "2026-07-01", "2026-10-01"], "once a quarter");
        assert_eq!(year("FREQ=WEEKLY;BYDAY=MO;BYMONTH=11", "20261116T090000"), ["2026-11-16", "2026-11-23", "2026-11-30"]);
        assert_eq!(year("FREQ=DAILY;INTERVAL=10;BYMONTH=2,3;COUNT=4", "20260210T090000"), ["2026-02-10", "2026-02-20", "2026-03-02", "2026-03-12"]);
        assert_eq!(days("FREQ=DAILY;BYMONTH=1;COUNT=32", "20260101T090000", Date::new(2027, 1, 1), 31), ["2027-01-01"], "the months between do not count");
    }
    #[test]
    fn weeks_begin_where_the_rule_says() {
        let days = |rule: &str, start: &str, from: Date, n| {
            let r = list(&format!("BEGIN:VEVENT\nSUMMARY:x\nDTSTART:{start}\nRRULE:{rule}\nEND:VEVENT"), from, n);
            r.into_iter().map(|e| e.1.split(' ').next().unwrap().to_string()).collect::<Vec<_>>()
        };
        // Both examples are from RFC 5545, 3.8.5.3.
        let aug = |start: &str| days(&format!("FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST={start}"), "19970805T090000", Date::new(1997, 8, 1), 31);
        assert_eq!(aug("MO"), ["1997-08-05", "1997-08-10", "1997-08-19", "1997-08-24"]);
        assert_eq!(aug("SU"), ["1997-08-05", "1997-08-17", "1997-08-19", "1997-08-31"]);
        assert_eq!(days("FREQ=WEEKLY;WKST=SU;INTERVAL=2;BYDAY=SU,WE", "20261206T090000", Date::new(2026, 12, 1), 31), ["2026-12-06", "2026-12-09", "2026-12-20", "2026-12-23"]);
    }
    #[test]
    fn checked_event_duration_and_dtend_precedence() {
        let from=Date::new(2026,12,21);
        let parse=|rows: &str| subscription_checked(&format!("BEGIN:VCALENDAR
BEGIN:VEVENT
UID:duration
{rows}
END:VEVENT
END:VCALENDAR"),7,from,from.add(14),&|u|u);
        for (fields,expected) in [
            ("DTSTART:20261222T090000
DURATION:PT1H30M",5400),
            ("DTSTART;VALUE=DATE:20261222
DURATION:P2D",2*DAY),
            ("DTSTART:20261222T090000
DURATION:+P1W",7*DAY),
            ("DTSTART:20261222T090000
DURATION:P1DT1H2M3S",DAY+3723),
            ("DTSTART:20261222T090000
DTEND:20261222T100000
DURATION:PT5H",3600),
        ] {
            let events=parse(fields).unwrap();
            assert_eq!(events.len(),1, "{fields}");
            assert_eq!(events[0].end-events[0].start,expected,"{fields}");
            assert_eq!(events[0].key.as_ref().unwrap().source,7);
        }
        for bad in ["P", "PT", "P1DT", "PT0S", "-PT1H", "P1M", "P1W2D", "P1\u{301}DT2H",
            "PT1H2H", "PT1H2S", "PT1S2M", "PT1H2", "PT.5H", "PT9999999999999999999H"] {
            assert!(parse(&format!("DTSTART:20261222T090000
DURATION:{bad}")).is_none(),"{bad}");
        }
        assert!(parse("DTSTART;VALUE=DATE:20261222
DURATION:PT24H").is_none());
        assert!(parse("DTSTART:20261222T090000
DURATION:PT1H
DURATION:PT2H").is_none());
    }
    #[test]
    fn nominal_days_follow_each_occurrences_clock_but_hours_are_elapsed() {
        let from=Date::new(2026,3,7);
        let parse=|duration: &str| {
            let text=format!("BEGIN:VCALENDAR
BEGIN:VEVENT
UID:dst
DTSTART;TZID=America/New_York:20260307T120000
DURATION:{duration}
RRULE:FREQ=DAILY;COUNT=2
END:VEVENT
END:VCALENDAR");
            subscription_checked(&text,7,from,from.add(4),&|u|u).unwrap()
                .into_iter().map(|e|e.end-e.start).collect::<Vec<_>>()
        };
        assert_eq!(parse("P1D"),[23*3600,24*3600]);
        assert_eq!(parse("PT24H"),[24*3600,24*3600]);
        assert_eq!(parse("P1DT2H"),[25*3600,26*3600]);
    }
    #[test]
    fn utc_rdate_uses_the_masters_nominal_duration() {
        let d = Date::new(2026,3,6);
        let body = "BEGIN:VEVENT\nUID:edge\nDTSTART;TZID=America/New_York:20260306T120000\nDURATION:P1D\nRDATE:20260307T170000Z\nEND:VEVENT";
        let got = subscription_checked(body, 3, d, d.add(4), &|u|u).unwrap();
        assert_eq!(got.into_iter().map(|e| e.end-e.start).collect::<Vec<_>>(), [DAY,23*3600]);
    }
    #[test]
    fn supported_yearly_ordinals_and_positions_use_the_complete_yearly_set() {
        let from=Date::new(2026,1,1);
        let parse=|start: &str,rule: &str| {
            let text=format!("BEGIN:VCALENDAR
BEGIN:VEVENT
DTSTART:{start}
RRULE:{rule}
END:VEVENT
END:VCALENDAR");
            subscription_checked(&text,9,from,from.add(730),&|u|u).unwrap()
                .into_iter().map(|e|Date::of(e.start).key()).collect::<Vec<_>>()
        };
        assert_eq!(parse("20261126T090000","FREQ=YEARLY;BYMONTH=11;BYDAY=4TH;COUNT=2"),
            ["2026-11-26","2027-11-25"]);
        assert_eq!(parse("20261127T090000","FREQ=YEARLY;BYMONTH=3,11;BYDAY=FR;BYSETPOS=-1;COUNT=2"),
            ["2026-11-27","2027-11-26"]);
        assert_eq!(parse("20261127T090000","FREQ=YEARLY;BYDAY=-1FR;COUNT=2"),["2026-11-27"]);
    }
    #[test]
    fn single_folded_and_utc() {
        let r = list("BEGIN:VEVENT\nSUMMARY:Design\\, rev\n iew\nDTSTART:20261224T130000Z\nDTEND:20261224T140000Z\nBEGIN:VALARM\nSUMMARY:no\nEND:VALARM\nEND:VEVENT", Date::new(2026, 12, 24), 1);
        assert_eq!(r, [("Design, review".to_string(), "2026-12-24 14:00".to_string())]);
    }
    #[test]
    fn weekly_with_exceptions_and_moves() {
        let r = list(
            "BEGIN:VEVENT\nUID:a\nSUMMARY:Standup\nDTSTART;TZID=Europe/Warsaw:20261130T093000\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE,FR\nEXDATE;TZID=Europe/Warsaw:20261225T093000\nEND:VEVENT\nBEGIN:VEVENT\nUID:a\nRECURRENCE-ID:20261223T093000\nSUMMARY:Standup late\nDTSTART:20261223T110000\nEND:VEVENT",
            Date::new(2026, 12, 21), 7);
        assert_eq!(r.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["2026-12-21 9:30", "2026-12-23 11:00"]);
    }
    #[test]
    fn rules() {
        let one =
            |rule: &str, start: &str, from: Date, days| list(&format!("BEGIN:VEVENT\nSUMMARY:x\nDTSTART:{start}\nRRULE:{rule}\nEND:VEVENT"), from, days).into_iter().map(|x| x.1).collect::<Vec<_>>();
        assert_eq!(one("FREQ=DAILY;COUNT=3", "20261224T100000", Date::new(2026, 12, 20), 30).len(), 3);
        assert_eq!(one("FREQ=DAILY;INTERVAL=2;UNTIL=20261230", "20261224T100000", Date::new(2026, 12, 20), 30).len(), 4);
        assert_eq!(one("FREQ=MONTHLY;BYDAY=-1FR", "20261127T100000", Date::new(2026, 12, 1), 31), ["2026-12-25 10:00"]);
        assert_eq!(one("FREQ=MONTHLY;BYDAY=2TU", "20261110T100000", Date::new(2026, 12, 1), 31), ["2026-12-08 10:00"]);
        assert_eq!(one("FREQ=MONTHLY", "20260131T100000", Date::new(2026, 3, 1), 31), ["2026-03-31 10:00"]);
        assert_eq!(one("FREQ=YEARLY", "19900315", Date::new(2027, 3, 1), 31), ["2027-03-15 0:00"]);
        assert_eq!(one("FREQ=SECONDLY", "20261224T100000", Date::new(2026, 12, 24), 1).len(), 1);
    }
    #[test]
    fn keys_follow_renames_and_moved_occurrences_but_not_a_different_feed() {
        let first = "BEGIN:VEVENT\nUID:a\nSUMMARY:Title A\nDTSTART:20261224T130000Z\nEND:VEVENT";
        let edited = "BEGIN:VEVENT\nUID:a\nSUMMARY:Title B\nDTSTART:20261225T130000Z\nEND:VEVENT";
        let repeat = "BEGIN:VEVENT\nUID:b\nDTSTART:20261224T130000Z\nRRULE:FREQ=DAILY;COUNT=2\nEND:VEVENT";
        let moved = format!("{repeat}\nBEGIN:VEVENT\nUID:b\nRECURRENCE-ID:20261225T130000Z\nDTSTART:20261225T180000Z\nEND:VEVENT");
        let day = Date::new(2026, 12, 24);
        let read = |text, source, offset| subscription(text, source, day, day.add(3), &|t| t + offset);
        assert_eq!(read(first, 1, 3600)[0].key, read(edited, 1, -7200)[0].key);
        assert_ne!(read(first, 1, 0)[0].key, read(first, 2, 0)[0].key);
        let before = read(repeat, 1, 0);
        let after = read(&moved, 1, 3600);
        assert_eq!(before.len(), 2);
        assert_eq!(after.len(), 2);
        assert_ne!(before[0].key, before[1].key);
        assert_eq!(before[1].key, after[1].key);
        assert_ne!(before[1].start, after[1].start);
        let hidden = vec![HiddenEvent { key: before[1].key.clone().unwrap(), label: "Standup".into() }];
        let saved = serde_json::to_string(&hidden).unwrap();
        assert_eq!(serde_json::from_str::<Vec<HiddenEvent>>(&saved).unwrap(), hidden);
    }
    #[test]
    fn monthly_plain_weekdays_include_every_match() {
        let r = list("BEGIN:VEVENT\nSUMMARY:x\nDTSTART:20261207T090000\nRRULE:FREQ=MONTHLY;BYDAY=MO;COUNT=5\nEND:VEVENT", Date::new(2026, 12, 1), 50);
        assert_eq!(r.iter().map(|e| e.1.as_str()).collect::<Vec<_>>(), ["2026-12-07 9:00", "2026-12-14 9:00", "2026-12-21 9:00", "2026-12-28 9:00", "2027-01-04 9:00",]);
    }
    #[test]
    fn monthly_weekdays_are_counted_in_date_order() {
        let r = list("BEGIN:VEVENT\nSUMMARY:x\nDTSTART:20261207T090000\nRRULE:FREQ=MONTHLY;BYDAY=-1FR,1MO;COUNT=3\nEND:VEVENT", Date::new(2026, 12, 1), 62);
        assert_eq!(r.iter().map(|e| e.1.as_str()).collect::<Vec<_>>(), ["2026-12-07 9:00", "2026-12-25 9:00", "2027-01-04 9:00"]);
    }
    #[test]
    fn monthly_overlapping_weekdays_count_once() {
        let r = list("BEGIN:VEVENT\nSUMMARY:x\nDTSTART:20260803T090000\nRRULE:FREQ=MONTHLY;BYDAY=1MO,-5MO;COUNT=3\nEXDATE:20260907T090000\nEND:VEVENT", Date::new(2026, 8, 1), 92);
        assert_eq!(r.iter().map(|e| e.1.as_str()).collect::<Vec<_>>(), ["2026-08-03 9:00", "2026-10-05 9:00"]);
    }
    #[test]
    fn monthly_weekdays_respect_start_and_until() {
        let r = list("BEGIN:VEVENT\nSUMMARY:x\nDTSTART:20261209T090000\nRRULE:FREQ=MONTHLY;BYDAY=WE,MO;UNTIL=20270104T090000\nEND:VEVENT", Date::new(2026, 12, 1), 45);
        assert_eq!(
            r.iter().map(|e| e.1.as_str()).collect::<Vec<_>>(),
            ["2026-12-09 9:00", "2026-12-14 9:00", "2026-12-16 9:00", "2026-12-21 9:00", "2026-12-23 9:00", "2026-12-28 9:00", "2026-12-30 9:00", "2027-01-04 9:00",]
        );
    }
    #[test]
    fn monthly_places_among_the_weekdays() {
        let days = |rule: &str| {
            let r = list(&format!("BEGIN:VEVENT\nSUMMARY:x\nDTSTART:20261201T090000\nRRULE:FREQ=MONTHLY;{rule}\nEND:VEVENT"), Date::new(2026, 12, 1), 62);
            r.into_iter().map(|e| e.1.split(' ').next().unwrap().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(days("BYDAY=TU;BYSETPOS=2"), ["2026-12-08", "2027-01-12"], "the second Tuesday");
        assert_eq!(days("BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1"), ["2026-12-31", "2027-01-29"], "the last working day");
        assert_eq!(days("BYDAY=SA,SU;BYSETPOS=1,-1;COUNT=3"), ["2026-12-05", "2026-12-27", "2027-01-02"]);
    }
    #[test]
    fn geographically_zoned_events_display_correct_local_time() {
        let day = Date::new(2026, 12, 24);
        let body = "BEGIN:VEVENT\nUID:zone\nDTSTART;TZID=Asia/Shanghai:20261224T100000\nDTEND;TZID=Asia/Shanghai:20261224T110000\nEND:VEVENT";
        let got = events(body, day, day.add(1), &|u| u + 3 * 3600);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].start, got[0].end), (day.at(5 * 60), day.at(6 * 60)));
    }
    #[test]
    fn utc_recurrence_preserves_instant_across_display_dst_and_exdate() {
        let day = Date::new(2026, 3, 28);
        let shift = day.add(1).at(60); // synthetic local zone springs forward at 01:00 UTC
        let local = |u| u + if u < shift { 3600 } else { 7200 };
        let body = "BEGIN:VEVENT\nUID:series\nDTSTART:20260328T090000Z\nDTEND:20260328T100000Z\nRRULE:FREQ=DAILY;COUNT=3\nEND:VEVENT";
        let got = subscription(body, 42, day, day.add(4), &local);
        assert_eq!(got.iter().map(|e| e.start).collect::<Vec<_>>(), [day.at(600), day.add(1).at(660), day.add(2).at(660)]);
        assert_eq!(got.iter().map(|e| e.end - e.start).collect::<Vec<_>>(), [3600, 3600, 3600]);
        assert_eq!(got[1].key.as_ref().unwrap().occurrence, Some(day.add(1).at(540)));
        let with_skip = body.replace("END:VEVENT", "EXDATE:20260329T090000Z\nEND:VEVENT");
        let got = subscription(&with_skip, 42, day, day.add(4), &local);
        assert_eq!(got.iter().map(|e| e.start).collect::<Vec<_>>(), [day.at(600), day.add(2).at(660)]);
    }
    #[test]
    fn explicit_rdate_is_union_deduplicated_and_excluded_by_exdate() {
        let day = Date::new(2026, 12, 24);
        let body = "BEGIN:VEVENT\nUID:dates\nDTSTART:20261224T100000Z\nRDATE:20261224T100000Z,20261226T100000Z,20261227T100000Z\nEXDATE:20261227T100000Z\nEND:VEVENT";
        let got = events(body, day, day.add(5), &|u| u);
        assert_eq!(got.iter().map(|e| e.start).collect::<Vec<_>>(), [day.at(600), day.add(2).at(600)]);
        assert_eq!(got[0].key.as_ref().unwrap().occurrence,None,"preserve legacy seed identity for RDATE-only sources");
        let combined="BEGIN:VEVENT\nUID:union\nDTSTART:20261224T100000Z\nRRULE:FREQ=DAILY;COUNT=2\nRDATE:20261225T100000Z,20261226T100000Z\nEXDATE:20261224T100000Z\nEND:VEVENT";
        let got=events(combined,day,day.add(5),&|u|u);
        assert_eq!(got.iter().map(|e|e.start).collect::<Vec<_>>(),[day.add(1).at(600),day.add(2).at(600)]);
    }
    #[test]
    fn bymonth_limits_every_frequency_before_count() {
        let parse=|rule: &str,start: &str,from: Date,to:Date| {
            let text=format!("BEGIN:VEVENT\nUID:month\nDTSTART:{start}\nRRULE:{rule}\nEND:VEVENT");
            subscription_checked(&text,7,from,to,&|u|u).unwrap().iter().map(|e| Date::of(e.start).key()).collect::<Vec<_>>()
        };
        let year=Date::new(2026,1,1);
        assert_eq!(parse("FREQ=MONTHLY;BYMONTH=1,4,7,10;BYMONTHDAY=1", "20260101T090000",year,year.add(365)),
            ["2026-01-01","2026-04-01","2026-07-01","2026-10-01"]);
        assert_eq!(parse("FREQ=WEEKLY;BYDAY=MO;BYMONTH=11", "20261116T090000",year,year.add(365)),
            ["2026-11-16","2026-11-23","2026-11-30"]);
        assert_eq!(parse("FREQ=DAILY;INTERVAL=10;BYMONTH=2,3;COUNT=4", "20260210T090000",year,year.add(365)),
            ["2026-02-10","2026-02-20","2026-03-02","2026-03-12"]);
        assert_eq!(parse("FREQ=DAILY;BYMONTH=1;COUNT=32", "20260101T090000",year.add(365),year.add(396)),["2027-01-01"]);
        let aug=Date::new(1997,8,1);
        assert_eq!(parse("FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO", "19970805T090000",aug,aug.add(31)),
            ["1997-08-05","1997-08-10","1997-08-19","1997-08-24"]);
        assert_eq!(parse("FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU", "19970805T090000",aug,aug.add(31)),
            ["1997-08-05","1997-08-17","1997-08-19","1997-08-31"]);
    }
    #[test]
    fn rdate_period_duration_is_per_instance_and_deduplicates_by_series_identity() {
        let day=Date::new(2026,12,24);
        let text="BEGIN:VEVENT\nUID:period\nDTSTART:20261224T100000Z\nDURATION:PT1H\nRRULE:FREQ=DAILY;COUNT=3\nRDATE:20261225T100000Z\nRDATE;VALUE=PERIOD:20261225T100000Z/PT3H,20261227T100000Z/20261227T123000Z,20261228T100000Z/PT2H\nEXDATE:20261226T100000Z,20261228T100000Z\nEND:VEVENT";
        let got=subscription_checked(text,19,day,day.add(6),&|u|u).unwrap();
        assert_eq!(got.iter().map(|e|(Date::of(e.start).key(),e.end-e.start)).collect::<Vec<_>>(),
            [("2026-12-24".to_owned(),3600),("2026-12-25".to_owned(),10800),("2026-12-27".to_owned(),9000)]);
        for e in &got { let key=e.key.as_ref().unwrap(); assert_eq!(key.source,19); assert_eq!(key.occurrence,Some(e.start)); }
        let seed="BEGIN:VEVENT\nUID:seed\nDTSTART:20261224T100000Z\nRDATE;VALUE=PERIOD:20261224T100000Z/PT2H\nEND:VEVENT";
        let e=subscription_checked(seed,19,day,day.add(1),&|u|u).unwrap();
        assert_eq!(e.len(),1); assert_eq!(e[0].end-e[0].start,7200); assert_eq!(e[0].key.as_ref().unwrap().occurrence,None);
        let overlap="BEGIN:VEVENT\nDTSTART:20261201T090000Z\nDURATION:PT1H\nRRULE:FREQ=DAILY;COUNT=2\nRDATE;VALUE=PERIOD:20261202T090000Z/P30D\nEND:VEVENT";
        assert_eq!(subscription_checked(overlap,19,day,day.add(1),&|u|u).unwrap().len(),1);
    }
    #[test]
    fn period_dst_and_malformed_feed_are_exact() {
        let day=Date::new(2026,3,6);
        let text="BEGIN:VEVENT\nUID:period\nDTSTART;TZID=America/New_York:20260306T120000\nDURATION:PT1H\nRDATE;TZID=America/New_York;VALUE=PERIOD:20260307T120000/P1D\nRDATE;VALUE=PERIOD:20260307T180000Z/P1D\nEND:VEVENT";
        let got=subscription_checked(text,8,day,day.add(5),&|u|u).unwrap();
        assert_eq!(got.iter().map(|e|e.end-e.start).collect::<Vec<_>>(),[3600,23*3600,24*3600]);
        let from=Date::new(2026,12,24);
        for fields in ["RDATE;VALUE=PERIOD:20261225T100000Z/PT0S", "RDATE;VALUE=PERIOD:20261225T100000Z/20261225T090000Z",
            "RDATE;VALUE=PERIOD:20261225T100000Z/PT1H,20261225T100000Z/PT2H", "RDATE;VALUE=PERIOD:20261225T100000Z/20261226",
            "RDATE;TZID=Unknown/zone;VALUE=PERIOD:20261225T100000/PT1H", "RDATE:garbage", "RDATE;VALUE=DATE:20261225"] {
            let text=format!("BEGIN:VEVENT\nDTSTART:20261224T100000Z\n{fields}\nEND:VEVENT");
            assert!(subscription_checked(&text,1,from,from.add(7),&|u|u).is_none(),"{fields}");
        }
    }
    #[test]
    fn escapes_are_decoded_once() {
        for (written,meant) in [(r"\\\\srv\\new\\notes",r"\\srv\new\notes"),(r"Room 1\, left\; up\nBring tea\NThanks","Room 1, left; up Bring tea Thanks"),
            (r"a\\, b",r"a\, b"),(r"C:\temp",r"C:\temp"),("end\\","end\\")] {
            assert_eq!(unescape(written),meant,"{written}");
        }
    }
    #[test]
    fn invalid_timestamps_and_unsupported_constraints_do_not_invent_occurrences() {
        let day = Date::new(2026, 12, 24);
        for stamp in ["20261224T10", "20261224T999999Z", "20261224X100000Z", "20261224T106000Z", "20261224T100000BAD"] {
            let body = format!("BEGIN:VEVENT\nDTSTART:{stamp}\nEND:VEVENT");
            assert!(events(&body, day, day.add(10), &|u|u).is_empty(), "{stamp}");
        }
        let body = "BEGIN:VEVENT\nDTSTART:20261224T100000Z\nRRULE:FREQ=DAILY;COUNT=3;BYHOUR=10,14\nEND:VEVENT";
        assert_eq!(events(body, day, day.add(10), &|u|u).len(), 1, "only explicit seed, not an invented unsupported pattern");
    }
    #[test]
    fn oversized_recurrence_interval_cannot_panic_or_wrap() {
        let day = Date::new(2026, 12, 24);
        let body = "BEGIN:VEVENT\nDTSTART:20261224T100000Z\nRRULE:FREQ=WEEKLY;INTERVAL=9223372036854775807;COUNT=2\nEND:VEVENT";
        let got = events(body, day, day.add(10), &|u|u);
        assert_eq!(got.len(), 1);
    }
    #[test]
    fn source_timezone_gap_fold_and_named_recurrence_are_resolved_per_date() {
        let day = Date::new(2026,3,7);
        let body = "BEGIN:VEVENT\nUID:gap\nDTSTART;TZID=America/New_York:20260307T023000\nRRULE:FREQ=DAILY;COUNT=3\nEND:VEVENT";
        let got = events(body,day,day.add(5),&|u|u);
        // 02:30 NY March 8 is nonexistent; it does not consume COUNT.
        assert_eq!(got.iter().map(|e|e.start).collect::<Vec<_>>(),[day.at(450),day.add(2).at(390),day.add(3).at(390)]);
        let gap="BEGIN:VEVENT\nDTSTART;TZID=America/New_York:20260308T023000\nEND:VEVENT";
        assert_eq!(events(gap,day,day.add(5),&|u|u)[0].start,day.add(1).at(450));
        let fall=Date::new(2026,11,1);
        let fold="BEGIN:VEVENT\nDTSTART;TZID=America/New_York:20261101T013000\nEND:VEVENT";
        assert_eq!(events(fold,fall,fall.add(1),&|u|u)[0].start,fall.at(330),"earlier offset in fold");
    }
    #[test]
    fn date_and_floating_values_do_not_shift_with_the_device_clock() {
        let day=Date::new(2026,12,24);
        let body="BEGIN:VEVENT\nUID:all\nDTSTART;VALUE=DATE:20261224\nDTEND;VALUE=DATE:20261226\nEND:VEVENT\nBEGIN:VEVENT\nUID:float\nDTSTART:20261224T090000\nDTEND:20261224T100000\nEND:VEVENT";
        let a=events(body,day,day.add(3),&|u|u-12*3600);
        let b=events(body,day,day.add(3),&|u|u+13*3600);
        assert_eq!(a,b);
        assert_eq!((a[0].start,a[0].end,a[0].all_day),(day.at(0),day.add(2).at(0),true));
        assert_eq!((a[1].start,a[1].end,a[1].all_day),(day.at(540),day.at(600),false));
    }
    #[test]
    fn named_series_accepts_utc_exception_reference_without_changing_hidden_key() {
        let day=Date::new(2026,3,7);
        let master="BEGIN:VEVENT\nUID:series\nDTSTART;TZID=America/New_York:20260307T090000\nRRULE:FREQ=DAILY;COUNT=3\nEND:VEVENT";
        let before=subscription(master,8,day,day.add(4),&|u|u);
        assert_eq!(before.iter().map(|e|e.start).collect::<Vec<_>>(),[day.at(840),day.add(1).at(780),day.add(2).at(780)]);
        let until=master.replace("COUNT=3","UNTIL=20260308T130000Z");
        assert_eq!(events(&until,day,day.add(4),&|u|u).len(),2,"UTC UNTIL is inclusive against absolute named-zone instants");
        let moved=format!("{master}\nBEGIN:VEVENT\nUID:series\nRECURRENCE-ID:20260308T130000Z\nDTSTART:20260308T160000Z\nEND:VEVENT");
        let after=subscription(&moved,8,day,day.add(4),&|u|u);
        assert_eq!(after.len(),3);
        assert_eq!(after[1].start,day.add(1).at(960));
        assert_eq!(before[1].key,after[1].key);
        let range=moved.replace("RECURRENCE-ID:20260308", "RECURRENCE-ID;RANGE=THISANDFUTURE:20260308");
        let partial=subscription(&range,8,day,day.add(4),&|u|u);
        assert_eq!(partial.len(),2,"do not invent later times of an unsupported range change");
    }
    #[test]
    fn standard_month_days_and_week_starts_are_honored() {
        let day=Date::new(2026,12,1);
        let body="BEGIN:VEVENT\nDTSTART:20261201T090000\nRRULE:FREQ=MONTHLY;BYMONTHDAY=1,-1;COUNT=4\nEND:VEVENT";
        let got=events(body,day,day.add(62),&|u|u);
        assert_eq!(got.iter().map(|e|Date::of(e.start).key()).collect::<Vec<_>>(),["2026-12-01","2026-12-31","2027-01-01","2027-01-31"]);
        let start=Date::new(2026,12,6); // Sunday
        let body="BEGIN:VEVENT\nDTSTART:20261206T090000\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=SU,MO;WKST=SU;COUNT=4\nEND:VEVENT";
        let got=events(body,start,start.add(20),&|u|u);
        assert_eq!(got.iter().map(|e|Date::of(e.start).key()).collect::<Vec<_>>(),["2026-12-06","2026-12-07","2026-12-20","2026-12-21"]);
    }
    #[test]
    fn malformed_or_unexpandable_complete_feed_retains_good_cache_not_a_fake_empty() {
        use crate::calendar_sync::{choose_parsed, complete, CopyKind};
        let day=Date::new(2026,12,24);
        let cache="BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:good\nDTSTART:20261224T100000Z\nEND:VEVENT\nEND:VCALENDAR";
        let malformed="BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20261224T10\nEND:VEVENT\nEND:VCALENDAR";
        let custom="BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART;TZID=Custom/Unresolved:20261224T100000\nEND:VEVENT\nEND:VCALENDAR";
        let mut huge=String::from("BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20261224T100000Z\nRDATE:");
        for n in 0..=MAX_DATES_PER_EVENT { if n>0 { huge.push(','); } huge.push_str("20261225T100000Z"); }
        huge.push_str("\nEND:VEVENT\nEND:VCALENDAR");
        let parse=|s:&str|subscription_checked(s,1,day,day.add(4),&|u|u);
        let malformed_period="BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:period\nDTSTART:20261224T100000Z\nRDATE;VALUE=PERIOD:20261225T100000Z/PT0S\nEND:VEVENT\nEND:VCALENDAR";
        for bad in [malformed,custom,malformed_period,huge.as_str()] {
            assert!(complete(bad)); assert!(parse(bad).is_none());
            let (events,kind)=choose_parsed(Some(bad),||Some(cache.into()),parse).unwrap();
            assert_eq!(kind,CopyKind::Cached); assert_eq!(events.len(),1);
        }
        let empty="BEGIN:VCALENDAR\nVERSION:2.0\nEND:VCALENDAR";
        let (events,kind)=choose_parsed(Some(empty),||panic!("cache not needed"),parse).unwrap();
        assert_eq!(kind,CopyKind::Fresh); assert!(events.is_empty());
        let cancelled="BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:cancelled\nSTATUS:CANCELLED\nEND:VEVENT\nEND:VCALENDAR";
        assert_eq!(parse(cancelled).unwrap().len(),0,"legitimate cancelled event is not a malformed start");
    }
    #[test]
    fn repeated_large_text_is_bounded_before_cache_commit() {
        let day=Date::new(2026,12,24);
        // 1 MiB title in a 30-day series: input stays below 8 MiB, expanded
        // strings would exceed the per-feed output memory budget.
        let text=format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:large\nDTSTART:20261224T100000Z\nRRULE:FREQ=DAILY;COUNT=30\nSUMMARY:{}\nEND:VEVENT\nEND:VCALENDAR", "x".repeat(1<<20));
        assert!(crate::calendar_sync::complete(&text));
        assert!(subscription_checked(&text,1,day,day.add(40),&|u|u).is_none());
    }
    #[test]
    fn garbage_is_harmless() {
        assert!(events("BEGIN:VEVENT\nDTSTART:2026\nDTSTART:ąąąąąąąąąąąą\nRRULE:FREQ=WEEKLY;BYDAY=X\nRRULE:FREQ=WEEKLY;BYDAY=€\nEND:VEVENT", Date::new(2026, 1, 1), Date::new(2026, 2, 1), &|x| x)
            .is_empty());
    }
}
