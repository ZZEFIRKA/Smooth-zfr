//! Bounded calendar-local zone definitions. Bundled IANA rules remain authoritative.
use super::{property, repeat, stamp, time_params, unescape, Clock, Date, Freq, Rule, Stamp, DAY};
use chrono_tz::Tz;
use std::{borrow::Cow, collections::{HashMap, HashSet}};

const MAX_ZONES: usize = 16;
const MAX_NAME: usize = 255;
const MAX_OBSERVANCES: usize = 128;
const MAX_RULE: usize = 1024;
const MAX_CHANGES: usize = 22_000;
const MAX_TOTAL_CHANGES: usize = 85_000;

pub(super) type Zones = HashMap<String, Zone>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Change {
    utc: i64,
    before: i64,
    after: i64,
}
impl Change {
    fn wall_lo(self) -> i64 { self.utc + self.before.min(self.after) }
    fn wall_hi(self) -> i64 { self.utc + self.before.max(self.after) }
}

#[derive(Debug)]
pub(super) struct Zone(Vec<Change>);
// A zone is a single immutable entry in a subscription. Compare identity in
// constant time when deciding whether a recurrence reference is in its clock.
impl PartialEq for Zone {
    fn eq(&self, other: &Self) -> bool { std::ptr::eq(self, other) }
}
impl Eq for Zone {}
impl Zone {
    fn offset(&self, changed: usize) -> i64 {
        if changed == 0 { self.0[0].before } else { self.0[changed - 1].after }
    }
    pub(super) fn wall(&self, utc: i64) -> Option<i64> {
        utc.checked_add(self.offset(self.0.partition_point(|c| c.utc <= utc)))
    }
    pub(super) fn instant(&self, raw: i64, generated: bool) -> Option<i64> {
        // Threshold is the later wall clock of a transition: on overlap this
        // chooses the first occurrence; explicit gaps use the pre-gap offset.
        let changed = self.0.partition_point(|c| c.wall_hi() <= raw);
        if generated && self.0.get(changed).is_some_and(|c| c.after > c.before && raw >= c.wall_lo()) {
            return None;
        }
        raw.checked_sub(self.offset(changed))
    }
}

fn id(value: &str) -> Cow<'_, str> {
    if value.contains('\\') { Cow::Owned(unescape(value)) } else { Cow::Borrowed(value.trim()) }
}
pub(super) fn lookup<'z>(zones: &'z Zones, value: &str) -> Option<&'z Zone> {
    zones.get(id(value).as_ref())
}

fn offset(value: &str) -> Option<i64> {
    let b = value.as_bytes();
    if !matches!(b.len(), 5 | 7) || !b[1..].iter().all(u8::is_ascii_digit) { return None; }
    let part = |i| value.get(i..i + 2)?.parse::<i64>().ok();
    let (h,m,s) = (part(1)?, part(3)?, if b.len() == 7 { part(5)? } else { 0 });
    if h >= 24 || m >= 60 || s >= 60 { return None; }
    let total = h * 3600 + m * 60 + s;
    match b[0] { b'+' => Some(total), b'-' if total != 0 => Some(-total), _ => None }
}

fn wall_stamp(head: &str, value: &str) -> Option<Stamp<'static>> {
    let s = stamp(head, value, None)?;
    (s.clock == Clock::Floating).then_some(s)
}

#[derive(Default)]
struct Observation<'a> {
    before: Option<i64>,
    after: Option<i64>,
    start: Option<Stamp<'static>>,
    rule: Option<&'a str>,
    dates: Vec<i64>,
}
impl<'a> Observation<'a> {
    fn field(&mut self, head: &str, value: &'a str) -> Option<()> {
        let name = head.split(';').next()?.to_ascii_uppercase();
        match name.as_str() {
            "TZOFFSETFROM" if self.before.is_none() => self.before = Some(offset(value)?),
            "TZOFFSETTO" if self.after.is_none() => self.after = Some(offset(value)?),
            "DTSTART" if self.start.is_none() => self.start = Some(wall_stamp(head, value)?),
            "RRULE" if self.rule.is_none() && value.len() <= MAX_RULE => self.rule = Some(value),
            "RDATE" => {
                for date in value.split(',') {
                    if self.dates.len() >= MAX_CHANGES { return None; }
                    self.dates.push(wall_stamp(head, date)?.raw);
                }
            }
            "TZNAME" | "COMMENT" => {}
            _ if name.starts_with("X-") => {}
            _ => return None,
        }
        Some(())
    }
    fn expand(self, changes: &mut Vec<Change>, budget: &mut usize, available: usize) -> Option<()> {
        let (before,after,start) = (self.before?, self.after?, self.start?);
        let mut add = |raw: i64| {
            if changes.len() >= MAX_CHANGES.min(available) { return false; }
            let Some(utc) = raw.checked_sub(before) else { return false; };
            changes.push(Change { utc, before, after });
            true
        };
        if !self.dates.iter().copied().all(&mut add) { return None; }
        if let Some(rule) = self.rule {
            let rule = Rule::parse_with(&rule.to_ascii_uppercase(), start, Some(before))?;
            if rule.freq != Freq::Yearly { return None; }
            let mut onset = false;
            let hi = (Date::new(9999,12,31).days() + 1) * DAY;
            repeat(&rule, start, start.raw, hi, budget, &mut |s, _| {
                onset |= s.raw == start.raw;
                add(s.raw)
            })?;
            // Outlook uses 1601-01-01 as an anchor for both perpetual
            // observances, not as two conflicting real transitions.
            let outlook_anchor = Date::of(start.raw) == Date::new(1601,1,1)
                && rule.interval == 1 && rule.count.is_none() && rule.until.is_none()
                && rule.month.len() == 1 && rule.by_day.len() == 1 && rule.by_day[0].0 != 0
                && rule.month_day.is_empty() && rule.by_pos.is_empty();
            if !onset && !outlook_anchor { return None; }
        } else if !add(start.raw) { return None; }
        Some(())
    }
}

fn observation_name(v: &str) -> bool {
    v.eq_ignore_ascii_case("STANDARD") || v.eq_ignore_ascii_case("DAYLIGHT")
}

fn zone_id(body: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut found = None;
    for (head, value) in body.lines().filter_map(property) {
        if head.eq_ignore_ascii_case("BEGIN") { depth += 1; }
        else if head.eq_ignore_ascii_case("END") { depth = depth.saturating_sub(1); }
        else if depth == 0 && head.split(';').next()?.eq_ignore_ascii_case("TZID") {
            if value.len() > MAX_NAME || found.replace(value).is_some() { return None; }
        }
    }
    found
}

fn compile(body: &str, budget: &mut usize, available: usize) -> Option<Zone> {
    let mut obs = None::<(&str,Observation<'_>)>;
    let mut changes = Vec::<Change>::new();
    let mut count = 0usize;
    for (head, value) in body.lines().filter_map(property) {
        if head.eq_ignore_ascii_case("BEGIN") {
            if obs.is_some() || !observation_name(value) || count >= MAX_OBSERVANCES { return None; }
            obs = Some((value, Observation::default()));
            count += 1;
        } else if head.eq_ignore_ascii_case("END") {
            let (name, item) = obs.take()?;
            if !name.eq_ignore_ascii_case(value) { return None; }
            item.expand(&mut changes, budget, available)?;
        } else if let Some((_, item)) = &mut obs {
            item.field(head,value)?;
        } else {
            // TZURL is metadata only; never fetch external zone definitions.
            let name = head.split(';').next()?.to_ascii_uppercase();
            if !matches!(name.as_str(), "TZID" | "TZURL" | "LAST-MODIFIED") && !name.starts_with("X-") { return None; }
        }
    }
    if obs.is_some() || changes.is_empty() { return None; }
    changes.sort_unstable();
    changes.dedup();
    if changes.windows(2).any(|p| p[0].utc == p[1].utc
        || p[0].after != p[1].before || p[0].wall_hi() > p[1].wall_lo()) { return None; }
    Some(Zone(changes))
}

/// Parse only definitions that enter this feed's events. Duplicate, malformed
/// or unsupported definitions stay unavailable; the event parser then rejects
/// unresolved live times rather than replacing their feed's last good agenda.
pub(super) fn read(text: &str, budget: &mut usize) -> Option<Zones> {
    let mut zones = Zones::new();
    if !text.lines().any(|line| line.eq_ignore_ascii_case("BEGIN:VTIMEZONE")) { return Some(zones); }
    let mut wanted = HashSet::new();
    let mut depth = 0usize;
    for (head, value) in text.lines().filter_map(property) {
        let name = head.split(';').next()?.to_ascii_uppercase();
        if name == "BEGIN" {
            if depth > 0 || value.eq_ignore_ascii_case("VEVENT") { depth += 1; }
        } else if name == "END" {
            depth = depth.saturating_sub(1);
        } else if depth == 1 && matches!(name.as_str(),"DTSTART"|"DTEND"|"EXDATE"|"RDATE"|"RECURRENCE-ID") {
            if let Some(id) = time_params(head).and_then(|(zone,_)| zone).filter(|s| s.parse::<Tz>().is_err()) {
                if id.len() > MAX_NAME { return None; }
                wanted.insert(self::id(id));
                if wanted.len() > MAX_ZONES { return None; }
            }
        }
    }
    if wanted.is_empty() { return Some(zones); }
    let mut seen = HashSet::new();
    let mut start = None;
    let mut total = 0usize;
    let mut at = 0usize;
    for chunk in text.split_inclusive('\n') {
        let line = chunk.trim_end_matches(['\n','\r']);
        if line.eq_ignore_ascii_case("BEGIN:VTIMEZONE") {
            if start.replace(at + chunk.len()).is_some() { return None; }
        } else if line.eq_ignore_ascii_case("END:VTIMEZONE") {
            let body = &text[start.take()?..at];
            if let Some(name) = zone_id(body).map(id).filter(|n| wanted.contains(n)) {
                if seen.insert(name.clone()) {
                    if let Some(zone) = compile(body, budget, MAX_TOTAL_CHANGES - total) {
                        total += zone.0.len();
                        zones.insert(name.into_owned(),zone);
                    }
                    if *budget == 0 { return None; }
                } else {
                    zones.remove(name.as_ref());
                }
            }
        }
        at += chunk.len();
    }
    if start.is_some() { return None; }
    Some(zones)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ics::{subscription_checked, Event};

    const OUTLOOK: &str = "BEGIN:VTIMEZONE\nTZID:(UTC-05:00) Eastern Time\\, US\nBEGIN:STANDARD\nDTSTART:16010101T020000\nTZOFFSETFROM:-0400\nTZOFFSETTO:-0500\nRRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=1SU;BYMONTH=11\nEND:STANDARD\nBEGIN:DAYLIGHT\nDTSTART:16010101T020000\nTZOFFSETFROM:-0500\nTZOFFSETTO:-0400\nRRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=2SU;BYMONTH=3\nEND:DAYLIGHT\nEND:VTIMEZONE";
    const LABEL: &str = "\"(UTC-05:00) Eastern Time, US\"";
    fn event(label: &str, time: &str, extra: &str) -> String {
        format!("BEGIN:VEVENT\nUID:custom\nDTSTART;TZID={label}:{time}\n{extra}\nEND:VEVENT")
    }
    fn read_at(zone: &str, events: &str, from: Date, count: i64) -> Option<Vec<Event>> {
        subscription_checked(&format!("BEGIN:VCALENDAR\n{zone}\n{events}\nEND:VCALENDAR"), 23, from, from.add(count), &|u| u)
    }
    #[test]
    fn outlook_custom_zone_and_utc_recurrence_exclusion() {
        let d = Date::new(2026,3,7);
        let work = event(LABEL, "20260307T120000", "DURATION:P1D\nRRULE:FREQ=DAILY;COUNT=3\nEXDATE:20260308T160000Z");
        let got = read_at(OUTLOOK, &work, d, 4).unwrap();
        assert_eq!(got.iter().map(|e| (e.start_utc.unwrap(), e.end-e.start)).collect::<Vec<_>>(),
            [(d.at(17*60),23*3600), (d.add(2).at(16*60),DAY)]);
        assert_eq!(got[0].key.as_ref().unwrap().source,23);
        assert_eq!(got[1].key.as_ref().unwrap().occurrence,Some(d.add(2).at(12*60)));
    }
    #[test]
    fn custom_fold_first_occurrence_and_generated_gap_skips_without_counting() {
        let d = Date::new(2026,3,7);
        let gap = event(LABEL,"20260307T023000","RRULE:FREQ=DAILY;COUNT=3");
        let got = read_at(OUTLOOK,&gap,d,4).unwrap();
        assert_eq!(got.iter().map(|e|e.start).collect::<Vec<_>>(),[d.at(450),d.add(2).at(390),d.add(3).at(390)]);
        let explicit = event(LABEL,"20260308T023000","");
        assert_eq!(read_at(OUTLOOK,&explicit,d,4).unwrap()[0].start,d.add(1).at(450));
        let d = Date::new(2026,11,1);
        let fold = event(LABEL,"20261101T013000","");
        assert_eq!(read_at(OUTLOOK,&fold,d,1).unwrap()[0].start,d.at(330));
    }
    #[test]
    fn explicit_observance_dates_and_utc_until() {
        let zone = "BEGIN:VTIMEZONE\nTZID:Custom/Season\nBEGIN:DAYLIGHT\nDTSTART:20260308T020000\nTZOFFSETFROM:-0500\nTZOFFSETTO:-0400\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU;UNTIL=20260308T070000Z\nEND:DAYLIGHT\nBEGIN:STANDARD\nDTSTART:20261101T020000\nTZOFFSETFROM:-0400\nTZOFFSETTO:-0500\nEND:STANDARD\nBEGIN:DAYLIGHT\nDTSTART:20270314T020000\nRDATE:20280312T020000\nTZOFFSETFROM:-0500\nTZOFFSETTO:-0400\nEND:DAYLIGHT\nBEGIN:STANDARD\nDTSTART:20271107T020000\nRDATE:20281105T020000\nTZOFFSETFROM:-0400\nTZOFFSETTO:-0500\nEND:STANDARD\nEND:VTIMEZONE";
        for (year, expected) in [(2026,16),(2027,16),(2028,16),(2029,17)] {
            let day = Date::new(year,7,1);
            let e = event("Custom/Season",&format!("{year}0701T120000"),"");
            assert_eq!(read_at(zone,&e,day,1).unwrap()[0].start,day.at(expected*60));
        }
    }
    #[test]
    fn custom_zones_are_bounded_and_invalid_definitions_do_not_replace_iana() {
        let d = Date::new(2026,7,1);
        let e = event(LABEL,"20260701T120000","");
        assert!(read_at(&format!("{OUTLOOK}\n{OUTLOOK}"),&e,d,2).is_none());
        assert!(read_at(&OUTLOOK.replace("-0500","-9960"),&e,d,2).is_none());
        assert!(read_at(&OUTLOOK.replace("FREQ=YEARLY","FREQ=SECONDLY"),&e,d,2).is_none());
        let iana = OUTLOOK.replace("(UTC-05:00) Eastern Time\\, US","America/New_York").replace("-0500","-9960");
        assert_eq!(read_at(&iana,&event("America/New_York","20260701T120000",""),d,2).unwrap()[0].start,d.at(960));
        let many = (0..=MAX_ZONES).map(|i|event(&format!("Unknown/{i}"),"20260701T120000","")).collect::<Vec<_>>().join("\n");
        assert!(read_at(OUTLOOK,&many,d,2).is_none());
        assert!(read_at(OUTLOOK,&event("UTC","20260701T120000","RDATE;TZID=Unknown/zone:20260702T120000"),d,2).is_none());
    }
}
