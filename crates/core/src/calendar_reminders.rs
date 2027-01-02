//! Local appointment reminders. Only opaque occurrence digests, phase and
//! delivery time go to disk; display text is joined from the current calendar.
use crate::{date::Date, ics::{Event, HiddenEvent}, store::OwnEvent};
use serde::{Deserialize, Serialize};
use std::collections::{BinaryHeap, BTreeMap, HashMap, HashSet};

pub const PRESETS: [u16; 7] = [5, 15, 30, 60, 120, 1440, 10080];
pub const MAX_LEADS: usize = 16;
pub const MAX_LEAD: u16 = 10080;
const GRACE: i64 = 90;
const RETENTION: i64 = 7 * 86400;
const MAX_RECORDS: usize = 1024;
const MAX_CANDIDATES: usize = 2048;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub before_minutes: Vec<u16>,
}
impl Settings {
    pub fn repair(&mut self) {
        self.before_minutes.retain(|n| (1..=MAX_LEAD).contains(n));
        self.before_minutes.sort_unstable();
        self.before_minutes.dedup();
        self.before_minutes.truncate(MAX_LEADS);
    }
    pub fn set(&mut self, minutes: u16, on: bool) -> bool {
        if !(1..=MAX_LEAD).contains(&minutes) { return false; }
        match self.before_minutes.binary_search(&minutes) {
            Ok(i) if !on => { self.before_minutes.remove(i); }
            Err(i) if on && self.before_minutes.len() < MAX_LEADS => self.before_minutes.insert(i, minutes),
            Err(_) if on => return false,
            _ => {}
        }
        true
    }
}
pub fn parse_lead(input: &str) -> Option<u16> {
    let n = input.trim();
    if n.len() > 5 || !n.bytes().all(|b| b.is_ascii_digit()) { return None; }
    n.parse().ok().filter(|x| (1..=MAX_LEAD).contains(x))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    id: String,
    title: String,
    pub day: Date,
    pub start: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticeKey { id: String, lead: u16, at: i64 }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub key: NoticeKey,
    pub title: String,
    pub day: Date,
    pub start: i64,
}
impl Notice {
    pub fn lead(&self) -> u16 { self.key.lead }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stage { lead: u16, at: i64 }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ledger {
    pub armed_at: i64,
    #[serde(default)]
    history_floor: i64,
    stages: BTreeMap<String, Stage>,
}
impl Ledger {
    pub fn new(now: i64) -> Self { Self { armed_at: now, history_floor: 0, stages: BTreeMap::new() } }
    pub fn valid(&self) -> bool {
        (0..253402300800).contains(&self.armed_at) && (0..253402300800).contains(&self.history_floor)
            && self.stages.len() <= MAX_RECORDS
            && self.stages.iter().all(|(id, s)| digest(id) && s.lead <= MAX_LEAD && (0..253402300800).contains(&s.at))
    }

    /// The caller must commit this next ledger atomically before presenting any
    /// new stage. A clock rollback cannot make an earlier phase new again.
    pub fn plan(&self, now: i64, config: &Settings, calendar: &[Candidate]) -> (Self, Option<Notice>, i64) {
        let mut next = self.clone();
        let cutoff=now.saturating_sub(RETENTION);
        if self.stages.values().any(|stage|stage.at<cutoff) {
            next.history_floor = self.history_floor.max(cutoff);
        }
        let earliest = now.saturating_sub(GRACE).max(self.armed_at).max(next.history_floor);
        // If a wall clock leaps beyond retention and returns, do not replay
        // a phase whose history was pruned while the clock was ahead.
        let floor = next.history_floor;
        next.stages.retain(|_, stage| stage.at >= floor);
        let mut due = Vec::new();
        let mut wake = now.saturating_add(60);
        if !config.enabled { return (next, None, wake); }
        for e in calendar {
            let previous = self.stages.get(&e.id);
            let mut selected = None;
            // Smallest lead is the latest phase. Start always exists.
            for lead in std::iter::once(0).chain(config.before_minutes.iter().copied()) {
                if lead > MAX_LEAD || previous.is_some_and(|s| s.lead <= lead) { continue; }
                let at = e.start.saturating_sub(i64::from(lead)*60);
                if at < earliest { continue; }
                if at > now { wake = wake.min(at); continue; }
                if selected.is_none_or(|(old,_)| lead < old) { selected = Some((lead, at)); }
            }
            if let Some((lead, at)) = selected { due.push((e, lead, at)); }
        }
        due.sort_unstable_by(|a,b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)).then_with(|| a.0.id.cmp(&b.0.id)));
        // Commit all due stages in one small atomic write; even a wake with
        // many appointments produces only one popup, the rest are in the center.
        let mut popup = None;
        for (e, lead, at) in due {
            if next.stages.len() >= MAX_RECORDS && !next.stages.contains_key(&e.id) { continue; }
            let stage = Stage { lead, at };
            if popup.is_none() { popup = Some(notice(e, &stage)); }
            next.stages.insert(e.id.clone(), stage);
        }
        (next, popup, wake)
    }

    /// Session-only dismissal keys name a committed phase, not its current
    /// presence in the calendar view. Advancing or pruning the ledger
    /// retires only that exact key.
    pub fn contains_notice(&self, key: &NoticeKey) -> bool {
        self.stages.get(&key.id).is_some_and(|s| s.lead == key.lead && s.at == key.at)
    }

    pub fn notices(&self, calendar: &[Candidate]) -> Vec<Notice> {
        let mut v: Vec<_> = calendar.iter().filter_map(|e| self.stages.get(&e.id).map(|s| notice(e,s))).collect();
        v.sort_unstable_by(|a,b| b.key.at.cmp(&a.key.at).then_with(|| a.key.id.cmp(&b.key.id)));
        v
    }
}
fn notice(e: &Candidate, s: &Stage) -> Notice {
    Notice { key: NoticeKey { id:e.id.clone(), lead:s.lead, at:s.at }, title:e.title.clone(), day:e.day, start:e.start }
}
fn digest(s: &str) -> bool { s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) }

pub fn safe_title(text: &str) -> String {
    text.chars().filter(|c| !c.is_control() && !matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(240).collect::<String>().trim().to_owned()
}

/// Choose the first real instant during a local fold. A spring-forward gap
/// has no exact civil time, so don't invent an alarm there.
pub fn resolve_wall(wall: i64, to_local: impl Fn(i64)->Option<i64>) -> Option<i64> {
    [-129600, -21600, 0, 21600, 129600].into_iter().filter_map(|delta| {
        let sample = wall.checked_add(delta)?;
        let offset = to_local(sample)?.checked_sub(sample)?;
        if offset.unsigned_abs() > 86400 { return None; }
        let utc = wall.checked_sub(offset)?;
        (to_local(utc) == Some(wall)).then_some(utc)
    }).min()
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Raw<'a> {
    priority: (bool,i64),
    source: Option<&'a str>, uid: &'a str, occurrence: Option<i64>,
    wall: i64, utc: Option<i64>, all_day: bool, title: &'a str,
}

pub fn collect<'a>(
    own: &'a [OwnEvent], sources: impl IntoIterator<Item=(&'a str,&'a [Event])>,
    hidden: &[HiddenEvent], cfg:&Settings, now: i64, local_now: i64,
    to_local: impl Fn(i64)->Option<i64>, sha: impl Fn(&[u8])->String,
) -> Vec<Candidate> {
    let mut raw = BinaryHeap::<Raw<'a>>::new();
    let mut offer = |mut e:Raw<'a>| {
        let delta=e.utc.map_or_else(||e.wall.saturating_sub(local_now),|t|t.saturating_sub(now));
        if !(-RETENTION-86400..=8*86400).contains(&delta) { return; }
        // Under load, keep the nearest current/upcoming events, then the
        // newest history. Earlier feeds or a long local list cannot starve the
        // next appointment merely because their records were enumerated first.
        let next=std::iter::once(0).chain(cfg.before_minutes.iter().copied())
            .map(|m|delta.saturating_sub(i64::from(m)*60)).filter(|&t|t>=-GRACE).map(|t|t.max(0)).min();
        e.priority=next.map_or((true,delta.abs()),|at|(false,at));
        if raw.len() < MAX_CANDIDATES { raw.push(e); }
        else if raw.peek().is_some_and(|last|last>&e) { raw.pop(); raw.push(e); }
    };
    for e in own {
        offer(Raw{priority:Default::default(),source:None,uid:&e.title,occurrence:None,wall:e.start,utc:None,all_day:e.is_all_day(),title:&e.title});
    }
    let hidden:HashSet<_>=hidden.iter().map(|h|(h.key.source,h.key.uid.as_str(),h.key.occurrence)).collect();
    for (url, events) in sources {
        // Count before time/visibility filtering: malformed duplicate UID
        // rows for the same recurrence occurrence cannot appoint a winner.
        let mut seen = HashMap::<(&str,Option<i64>),usize>::new();
        for e in events.iter().filter_map(|e| e.key.as_ref()) {
            *seen.entry((&e.uid,e.occurrence)).or_default() += 1;
        }
        for e in events {
            let Some(k) = e.key.as_ref() else { continue; };
            if seen[&(k.uid.as_str(),k.occurrence)] != 1 || hidden.contains(&(k.source,k.uid.as_str(),k.occurrence)) { continue; }
            offer(Raw{priority:Default::default(),source:Some(url),uid:&k.uid,occurrence:k.occurrence,wall:e.start,utc:e.start_utc,all_day:e.all_day,title:&e.title});
        }
    }
    let mut candidates = BTreeMap::<String, Option<Candidate>>::new();
    let mut sources = HashMap::<&str,String>::new();
    for r in raw.into_sorted_vec() {
        let explicit = r.utc.is_some();
        let Some(start) = r.utc.or_else(|| resolve_wall(r.wall,&to_local)) else { continue; };
        let source = if let Some(url)=r.source {
            let id=sources.entry(url).or_insert_with(||sha(url.as_bytes()));
            if !digest(id) { continue; }
            id.as_str()
        } else { "" };
        // Length-delimited exact values (no separator collisions). Absolute
        // events retain their identity when only the recipient's timezone changes.
        let mut bytes = b"smooth.calendar.reminder.v1\0".to_vec();
        for piece in [source,r.uid] {
            bytes.extend_from_slice(&(piece.len() as u64).to_le_bytes());
            bytes.extend_from_slice(piece.as_bytes());
        }
        bytes.push(u8::from(r.occurrence.is_some()));
        bytes.extend_from_slice(&r.occurrence.unwrap_or_default().to_le_bytes());
        bytes.push(u8::from(r.all_day));
        bytes.push(u8::from(explicit));
        bytes.extend_from_slice(&if explicit {start} else {r.wall}.to_le_bytes());
        let id = sha(&bytes);
        let title = safe_title(r.title);
        if !digest(&id) || title.is_empty() { continue; }
        let e = Candidate{id:id.clone(),title,day:Date::of(if explicit {to_local(start).unwrap_or(r.wall)} else {r.wall}),start};
        candidates.entry(id).and_modify(|old| {
            if old.as_ref() != Some(&e) { *old=None; }
        }).or_insert(Some(e));
    }
    candidates.into_values().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn candidate(id:u8,start:i64) -> Candidate {
        Candidate{id:format!("{id:064x}"),title:"Same".into(),day:Date::of(start),start}
    }
    fn on(leads:Vec<u16>) -> Settings { Settings{enabled:true,before_minutes:leads} }
    fn fixture_digest(bytes:&[u8])->String {
        // Deterministic identity fixture, never used in the runtime.
        use std::hash::{DefaultHasher,Hash,Hasher};
        let mut h=DefaultHasher::new();bytes.hash(&mut h);format!("{:064x}",h.finish())
    }
    #[test]
    fn configurable_offsets_and_input_bounds() {
        let mut cfg=on(vec![0,15,37,15,10081,5]);
        cfg.repair();assert_eq!(cfg.before_minutes,[5,15,37]);
        assert!(cfg.set(37,false));assert!(cfg.set(10080,true));
        for n in 110..123 { assert!(cfg.set(n,true)); }
        assert!(!cfg.set(4,true));assert!(cfg.set(5,true));
        assert_eq!(parse_lead(" 37 "),Some(37));assert_eq!(parse_lead("0"),None);
        assert_eq!(parse_lead("10081"),None);assert_eq!(parse_lead("+2"),None);
    }
    #[test]
    fn latest_phase_replaces_same_event_and_keeps_same_title_sibling() {
        let cfg=on(vec![15,5]);
        let calendar=[candidate(1,10000),candidate(2,10600)];
        let start=Ledger::new(9000);
        let (lead,popup,_)=start.plan(9100,&cfg,&calendar);
        assert_eq!(popup.unwrap().lead(),15);
        let (sibling,popup,_)=lead.plan(9700,&cfg,&calendar);
        assert_eq!(popup.unwrap().lead(),5);assert_eq!(sibling.notices(&calendar).len(),2);
        let (started,popup,_)=sibling.plan(10000,&cfg,&calendar);
        assert_eq!(popup.unwrap().lead(),0);
        assert_eq!(started.notices(&calendar).iter().map(Notice::lead).collect::<Vec<_>>(),[0,15]);
        assert_eq!(started.plan(9101,&cfg,&calendar).1,None);
        assert_eq!(started.plan(10001,&cfg,&calendar).1,None);
    }
    #[test]
    fn first_enable_skips_old_stage_and_sleep_coalesces_to_latest() {
        let calendar=[candidate(1,10000)];
        let cfg=on(vec![1,15]);
        let initial=Ledger::new(9120);
        assert_eq!(initial.plan(9120,&cfg,&calendar).1,None);
        assert_eq!(initial.plan(10100,&cfg,&calendar).1,None);
        let (next,popup,_)=initial.plan(10010,&cfg,&calendar);
        assert_eq!(popup.unwrap().lead(),0);
        let reopened:Ledger=serde_json::from_str(&serde_json::to_string(&next).unwrap()).unwrap();
        assert_eq!(reopened.plan(10010,&cfg,&calendar).1,None);
        assert_eq!(reopened.notices(&calendar).len(),1);
    }
    #[test]
    fn exact_sources_recurrence_edits_cancel_old_history_and_hide() {
        let body="BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:fixture\nSUMMARY:Same\nDTSTART:20261101T061000Z\nRRULE:FREQ=DAILY;COUNT=2\nEND:VEVENT\nEND:VCALENDAR";
        let day=Date::new(2026,11,1);let now=day.at(370);
        let local=|u|u-if u<day.at(360){4*3600}else{5*3600};
        let events=crate::ics::subscription(body,1,day,day.add(3),&local);
        let read=|events:&[Event],hidden:&[HiddenEvent]| collect(&[],[("private-a",events),("private-b",events)],hidden,&on(vec![]),now,local(now),|t|Some(local(t)),fixture_digest);
        let got=read(&events,&[]);assert_eq!(got.len(),4);assert_eq!(got.iter().filter(|e|e.start==now).count(),2);
        let (ledger,_,_)=Ledger::new(now).plan(now,&on(vec![]),&got);
        assert_eq!(ledger.notices(&got).len(),2);
        let text=serde_json::to_string(&ledger).unwrap();
        for raw in ["private-a","private-b","fixture","Same"] { assert!(!text.contains(raw)); }
        let mut shifted=events.to_vec();let old=shifted[0].start_utc.unwrap();
        shifted[0].start_utc=Some(old+60);assert!(ledger.notices(&read(&shifted,&[])).is_empty());
        let hidden=[HiddenEvent{key:events[0].key.clone().unwrap(),label:"fixture".into()}];
        assert!(ledger.notices(&read(&events,&hidden)).is_empty());
        let mut duplicate=events.to_vec();duplicate.push(events[0].clone());
        assert_eq!(read(&duplicate,&[]).len(),2);
    }
    #[test]
    fn cancellations_retire_only_the_exact_source_series_or_original_occurrence() {
        let day=Date::new(2026,12,28);
        let at=day.at(660);
        let cfg=on(vec![15]);
        let master="BEGIN:VEVENT\nUID:series\nDTSTART:20261227T100000Z\nRRULE:FREQ=DAILY;COUNT=3\nSUMMARY:Series\nEND:VEVENT";
        let moved="BEGIN:VEVENT\nUID:series\nRECURRENCE-ID:20261228T100000Z\nDTSTART:20261228T110000Z\nSUMMARY:Moved\nEND:VEVENT";
        let sibling="BEGIN:VEVENT\nUID:series\nRECURRENCE-ID:20261229T100000Z\nDTSTART:20261228T110000Z\nSUMMARY:Sibling\nEND:VEVENT";
        let other="BEGIN:VEVENT\nUID:other\nDTSTART:20261228T110000Z\nSUMMARY:Other UID\nEND:VEVENT";
        // Same original instant written in its named timezone, no DTSTART:
        // the moved DTSTART (11:00Z) also belongs to an untouched occurrence.
        let cancel="BEGIN:VEVENT\nUID:series\nRECURRENCE-ID;TZID=America/New_York:20261228T050000\nSTATUS:CANCELLED\nEND:VEVENT";
        let cancel_master="BEGIN:VEVENT\nUID:series\nSTATUS:CANCELLED\nEND:VEVENT";
        let read=|source,rows:&[&str]|{
            let body=format!("BEGIN:VCALENDAR\n{}\nEND:VCALENDAR",rows.join("\n"));
            crate::ics::subscription_checked(&body,source,day.add(-1),day.add(3),&|t|t).unwrap()
        };
        let independent=moved.replace("SUMMARY:Moved","SUMMARY:Other feed");
        let second=read(2,&[&independent]);
        let take=|events:&[Event]| collect(&[],[("fixture-first",events),("fixture-second",&second[..])],
            &[],&cfg,at,at,Some,fixture_digest);
        let titles=|rows:Vec<Notice>|{
            let mut rows:Vec<_>=rows.into_iter().map(|n|(n.title,n.key.lead)).collect();
            rows.sort_unstable();
            rows
        };
        let original=take(&read(1,&[master,moved,sibling,other]));
        let (ledger,_,_)=Ledger::new(at-900).plan(at-900,&cfg,&original);
        assert_eq!(titles(ledger.notices(&original)),[("Moved".into(),15),("Other UID".into(),15),
            ("Other feed".into(),15),("Sibling".into(),15)]);

        for rows in [[cancel,master,moved,sibling,other],[master,moved,sibling,other,cancel]] {
            let recent=take(&read(1,&rows));
            assert_eq!(titles(ledger.notices(&recent)),[("Other UID".into(),15),("Other feed".into(),15),("Sibling".into(),15)]);
            let (started,_,_)=ledger.plan(at,&cfg,&recent);
            assert_eq!(titles(started.notices(&recent)),[("Other UID".into(),0),("Other feed".into(),0),("Sibling".into(),0)]);
        }
        let cancelled_only=read(1,&[moved,cancel]);
        let cancelled_only=collect(&[],[("fixture-first",&cancelled_only[..])],&[],&cfg,at,at,Some,fixture_digest);
        assert!(Ledger::new(at).plan(at,&cfg,&cancelled_only).1.is_none());

        let series_cancelled=take(&read(1,&[master,moved,sibling,cancel_master,other]));
        assert_eq!(titles(ledger.notices(&series_cancelled)),[("Other UID".into(),15),("Other feed".into(),15)]);
    }
    #[test]
    fn distant_wall_clock_jump_cannot_replay_aged_delivery() {
        let events=[candidate(1,10000)];
        let cfg=on(vec![5]);
        let (delivered,_,_)=Ledger::new(9000).plan(10000,&cfg,&events);
        let (pruned,_,_)=delivered.plan(10000+RETENTION+10,&cfg,&[]);
        assert!(pruned.stages.is_empty());
        assert_eq!(pruned.plan(10001,&cfg,&events).1,None);
    }
    #[test]
    fn dense_inventory_keeps_due_event_from_later_source() {
        let day=Date::new(2026,12,27);let now=day.at(0);
        let own:Vec<_>=(0..MAX_CANDIDATES+2).map(|i| OwnEvent{title:format!("Later {i}"),start:now+600+(i as i64),all_day:Some(false)}).collect();
        let event=Event{title:"Due".into(),place:String::new(),link:None,start:now,end:now+60,start_utc:Some(now),all_day:false,
            key:Some(crate::ics::EventKey{source:1,uid:"due".into(),occurrence:None})};
        let got=collect(&own,[("synthetic",std::slice::from_ref(&event))],&[],&on(vec![]),now,now,Some,fixture_digest);
        assert_eq!(got.len(),MAX_CANDIDATES);
        assert_eq!(Ledger::new(now).plan(now,&on(vec![]),&got).1.unwrap().title,"Due");
        // An event far away can have a phase due now, too.
        let far=Event{start:now+7*86400,start_utc:Some(now+7*86400),end:now+7*86400+60,..event};
        let cfg=on(vec![10080]);
        let got=collect(&own,[("synthetic",std::slice::from_ref(&far))],&[],&cfg,now,now,Some,fixture_digest);
        assert_eq!(Ledger::new(now).plan(now,&cfg,&got).1.unwrap().lead(),10080);

    }
    #[test]
    fn local_times_and_all_day_choose_exact_fold_and_skip_gap() {
        let fold=Date::new(2026,11,1);let local=|u|u-if u<fold.at(360){4*3600}else{5*3600};
        assert_eq!(resolve_wall(fold.at(70),|t|Some(local(t))),Some(fold.at(310)));
        let gap=Date::new(2026,3,8);let local=|u|u-if u<gap.at(420){5*3600}else{4*3600};
        assert_eq!(resolve_wall(gap.at(150),|t|Some(local(t))),None);
        let e=OwnEvent::on_day("Whole day".into(),gap,None);
        let got=collect(&[e],[],&[],&on(vec![]),gap.at(300),gap.at(0),|t|Some(local(t)),fixture_digest);
        assert_eq!(got[0].day,gap);assert_eq!(got[0].start,gap.at(300));
    }
}
