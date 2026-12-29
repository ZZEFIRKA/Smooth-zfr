//! How much of an AI plan is used up, read from what the tools leave on this PC.
use crate::config::{Ai, Number, Seat};
use crate::date::{Date, DAY};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// What is limited, when it is not simply everything: a model, a feature.
    pub label: String,
    /// Per cent; -1 for an explicitly present but unmeasured window.
    pub used: f32,
    /// Unix seconds; 0 for a reported measurement without a rolling boundary, -1 if a required boundary is unknown.
    pub resets_at: i64,
    pub length: i64,
}

/// One account somewhere.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// Stays the same from one reading to the next, whoever did the reading.
    pub id: String,
    pub name: String,
    /// Whose service it is; may be the same as the name.
    pub maker: String,
    pub windows: Vec<Window>,
    /// When the numbers were written, Unix seconds.
    pub seen: i64,
    /// How often a limit can still be reset by hand.
    pub spare: u32,
}

/// A read-only bar presentation of a provider window. No inference of
/// reset, balance, account identity or missing percentage is made here.
#[derive(Clone,Copy,Debug,PartialEq)]
pub enum LimitSample {
    Absent,
    Unmeasured,
    Measured(f32),
}
impl LimitSample {
    pub fn from_window(w:&Window,now:i64)->Self{
        w.measured(now).map_or(Self::Unmeasured,Self::Measured)
    }
    pub fn used(self)->Option<f32>{
        match self{Self::Measured(v)=>Some(v),_=>None}
    }
}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct LimitPair {
    pub session:LimitSample,
    pub week:LimitSample,
}

/// Something worth telling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    NearlyOut,
    Fresh,
}
const NEARLY: f32 = 90.0;

/// What happened between two readings of the same limit, in per cent.
pub fn turn(was: f32, is: f32) -> Option<Turn> {
    match (was >= NEARLY, is >= NEARLY) {
        (false, true) => Some(Turn::NearlyOut),
        (true, false) if is < was / 2.0 => Some(Turn::Fresh),
        _ => None,
    }
}

/// Last actual measurement compared for a notification; a reset timestamp is not
/// itself a new observation of the account.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observation {
    pub seen: i64,
    pub used: f32,
}
pub fn observe(previous: Option<Observation>, seen: i64, w: &Window, now: i64) -> Option<(Observation, Option<Turn>)> {
    if seen <= 0 || seen > now.saturating_add(300) || previous.is_some_and(|p| seen <= p.seen) {
        return None;
    }
    let used = w.measured(now)?;
    Some((Observation { seen, used }, previous.and_then(|p| turn(p.used, used))))
}

impl Window {
    /// An actual observed historical number, not a current rolling quota.
    pub fn observed(&self) -> Option<f32> {
        (self.used.is_finite() && (0.0..=100.0).contains(&self.used)).then_some(self.used)
    }
    /// The last observed percentage is usable until its reported reset boundary.
    /// A clock crossing that boundary is NOT a fresh provider measurement.
    pub fn measured(&self, now: i64) -> Option<f32> {
        (self.used.is_finite() && (0.0..=100.0).contains(&self.used)
            && (self.resets_at == 0 || (self.resets_at > 0 && now < self.resets_at))).then_some(self.used)
    }
    /// How much of its time has gone by, 0–1.
    pub fn gone(&self, now: i64) -> Option<f32> {
        let left = self.resets_at - now;
        (self.length > 0 && left > 0 && left <= self.length).then_some(1.0 - left as f32 / self.length as f32)
    }
    /// In how many seconds it will be used up, if things go on like this and that is before the reset.
    pub fn runs_out(&self, now: i64) -> Option<i64> {
        let used = self.measured(now)?;
        let left = self.resets_at - now;
        let gone = self.length - left;
        // The first moments of a window say little about the rest.
        if left <= 0 || gone <= self.length / 20 || used <= 1.0 {
            return None;
        }
        let empty = ((100.0 - used) * gone as f32 / used) as i64;
        (empty < left).then_some(empty.max(0))
    }
}

pub const CLAUDE_HISTORY: &str = "local-history:claude-desktop";
pub const CODEX_HISTORY: &str = "local-history:codex";

impl Plan {
    /// Local history is not proof of the current signed-in account.
    pub fn historical(&self) -> bool {
        matches!(self.id.as_str(), CLAUDE_HISTORY | CODEX_HISTORY)
    }
    /// Optional compact pair: a uniquely reported aggregate short rolling
    /// session (a positive sub-day duration), and an exactly seven-day
    /// window. Do not assign arbitrary monthly/model-specific/unknown
    /// duration limits to either slot or duplicate a single reading.
    pub fn bar_pair(&self,now:i64)->LimitPair{
        fn one<'a>(mut windows:impl Iterator<Item=&'a Window>,now:i64)->LimitSample{
            let Some(w)=windows.next()else{return LimitSample::Absent;};
            if windows.next().is_some(){LimitSample::Unmeasured}else{LimitSample::from_window(w,now)}
        }
        if self.historical(){return LimitPair{session:LimitSample::Absent,week:LimitSample::Absent};}
        let whole=||self.windows.iter().filter(|w|w.label.is_empty());
        LimitPair{
            session:one(whole().filter(|w|w.length>0&&w.length<DAY),now),
            week:one(whole().filter(|w|w.length==7*DAY),now),
        }
    }
    /// The one number that stands for the whole plan.
    pub fn main(&self, which: Number, now: i64) -> Option<Window> {
        // A limit on everything says more than one on a single model.
        let whole: Vec<_> = self.windows.iter().filter(|w| w.label.is_empty()).collect();
        let from = if whole.is_empty() { self.windows.iter().collect() } else { whole };
        let from = from.into_iter();
        // For Fullest an unknown reading can be the limiting window; do not
        // imply that a known lower percentage represents the whole account.
        match which {
            Number::Fullest => from.max_by(|a, b| match (a.measured(now), b.measured(now)) {
                (Some(a), Some(b)) => a.total_cmp(&b),
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, None) => std::cmp::Ordering::Equal,
            }),
            Number::Session => from.min_by_key(|w| w.length),
            Number::Week => from.min_by_key(|w| (w.length - 7 * DAY).abs()),
        }.cloned()
    }
}

/// Where each account is shown. Unless told otherwise, the first account of each of the first three
/// services is on the bar.
pub fn seats(cfg: &Ai, plans: &[Plan]) -> Vec<Seat> {
    let mut makers: Vec<&str> = vec![];
    plans
        .iter()
        .map(|p| {
            if p.historical() {
                // Icon-only bar rings cannot convey the history caveat.
                let legacy = if p.id == CODEX_HISTORY { "codex" } else { "claude" };
                let saved = cfg.accounts.get(&p.id).or_else(||cfg.accounts.get(legacy));
                return if saved == Some(&Seat::Hidden) { Seat::Hidden } else { Seat::Panel };
            }
            let first = !makers.contains(&p.maker.as_str());
            if first {
                makers.push(&p.maker);
            }
            cfg.accounts.get(&p.id).copied().or_else(||
                ((matches!(p.id.as_str(),"t3:claudeAgent"|"t3:claude") && cfg.accounts.get("claude")==Some(&Seat::Hidden))
                    || (p.id=="t3:claudeAgent" && cfg.accounts.get("claudeAgent")==Some(&Seat::Hidden)))
                    .then_some(Seat::Hidden))
                .unwrap_or(if first && makers.len() <= 3 { Seat::Bar } else { Seat::Panel })
        })
        .collect()
}

/// Pure presentation grouping of the already visible panel rows. Exact
/// producer-supplied maker names only (no casefold, substring, guesses or
/// account merging). Local-history rows are explicitly unverified accounts
/// and remain their own cards, as do missing/ambiguous service names.
/// First appearance of each service and account order within it are stable.
pub fn panel_groups<'a>(cfg:&Ai,plans:&'a [Plan])->Vec<Vec<&'a Plan>>{
    fn shareable(p:&Plan)->bool{
        !p.historical()&&!p.maker.trim().is_empty()&&!p.maker.chars().any(char::is_control)
    }
    let mut groups:Vec<Vec<&Plan>>=vec![];
    for (p,seat) in plans.iter().zip(seats(cfg,plans)){
        if seat==Seat::Hidden{continue;}
        if cfg.grouped&&shareable(p){
            if let Some(group)=groups.iter_mut().find(|g|shareable(g[0])&&g[0].maker==p.maker){
                group.push(p);continue;
            }
        }
        groups.push(vec![p]);
    }
    groups
}

/// The same account can be read in more than one way: keep the newest numbers, in the order of first sight.
pub fn merge(all: Vec<Plan>) -> Vec<Plan> {
    let mut out: Vec<Plan> = vec![];
    for p in all {
        match out.iter_mut().find(|o| o.id == p.id) {
            Some(o) if p.seen > o.seen => *o = p,
            Some(_) => {}
            None => out.push(p),
        }
    }
    out
}

fn num(v: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|k| v.get(k)).and_then(|x| x.as_f64().or_else(|| x.as_str()?.parse().ok()))
}
/// Whole seconds, within reason: what is read may be anything.
fn secs(n: f64) -> i64 {
    n.clamp(0.0, 1e11) as i64
}
fn length(minutes: Option<f64>) -> i64 {
    secs(minutes.unwrap_or(0.0) * 60.0)
}
/// A moment as Unix seconds, or written out: `2026-12-26T17:50:51.000Z`.
fn moment(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_f64() {
        // Some count in thousandths.
        return Some(secs(if n > 1e11 { n / 1000.0 } else { n }));
    }
    let s = v.as_str()?;
    let day = Date::parse(s.get(..10)?)?;
    let part = |r: std::ops::Range<usize>| s.get(r).and_then(|x| x.parse::<i64>().ok());
    let mut t = day.days() * DAY;
    if s.len() > 10 {
        t += part(11..13)? * 3600 + part(14..16)? * 60 + part(17..19).unwrap_or(0);
    }
    // `+02:00` at the end.
    let zone = s.len().checked_sub(6).and_then(|i| s.get(i..)).filter(|z| s.len() > 19 && z.starts_with(['+', '-']) && z.as_bytes()[3] == b':');
    if let Some(z) = zone {
        let away = z.get(1..3)?.parse::<i64>().ok()? * 3600 + z.get(4..6)?.parse::<i64>().ok()? * 60;
        t -= if z.starts_with('-') { -away } else { away };
    }
    Some(t)
}

/// What Claude Code passes to a status line command on stdin.
pub fn claude(json: &str, seen: i64) -> Option<Plan> {
    let v: Value = serde_json::from_str(json).ok()?;
    let limits = v.get("rate_limits")?;
    let win = |k: &str, length: i64| {
        let w = limits.get(k)?;
        Some(Window { label: String::new(), used: num(w, &["used_percentage"])? as f32, resets_at: secs(num(w, &["resets_at"])?), length })
    };
    let windows: Vec<_> = [win("five_hour", 5 * 3600), win("seven_day", 7 * DAY)].into_iter().flatten().collect();
    (!windows.is_empty()).then(|| Plan { id: "claude".into(), name: "Claude".into(), maker: "Claude".into(), windows, seen, spare: 0 })
}

/// A bounded batch of local session tails can report the newest actual
/// observation, but cannot establish which account is currently signed in.
/// Never splice windows from separate records or use file modification time
/// as a quota event. Conflicting readings at the same timestamp are ambiguous.
fn history_stamp(v:&Value)->Option<i64>{
    if let Some(n)=v.as_f64(){
        if !n.is_finite()||n<=0.0{return None;}
        let seconds=if n>1e11{n/1000.0}else{n};
        return (seconds>0.0 && seconds<=1e11).then_some(seconds as i64);
    }
    chrono::DateTime::parse_from_rfc3339(v.as_str()?).ok().map(|t|t.timestamp()).filter(|&t|t>0)
}
pub fn newest_codex<T>(files: &[(i64, T)], signed_in: Option<i64>, now: i64, read: impl Fn(&T) -> Option<Vec<u8>>) -> Option<Plan> {
    let mut best: Option<Plan> = None;
    let mut tied = false;
    for (_, file) in files.iter().take(12) {
        let Some(bytes) = read(file) else { continue };
        if bytes.len() > 512 << 10 { continue; }
        let Ok(text) = std::str::from_utf8(&bytes) else { continue };
        for l in text.lines().filter(|l| l.contains("rate_limits")) {
            let Ok(value)=serde_json::from_str::<Value>(l) else{continue};
            let Some(seen)=value.get("timestamp").and_then(history_stamp) else{continue};
            let Some(plan) = codex(l, 0).filter(|p|p.seen==seen) else { continue };
            if plan.seen <= 0 || plan.seen > now.saturating_add(300)
                || signed_in.is_some_and(|t| plan.seen <= t) { continue; }
            match best.as_ref() {
                Some(p) if p.seen > plan.seen => {}
                Some(p) if p.seen == plan.seen => tied |= p != &plan,
                _ => {best = Some(plan); tied = false;}
            }
        }
    }
    if tied { return None; }
    let mut plan = best?;
    plan.id = CODEX_HISTORY.into();
    Some(plan)
}

/// Desktop history may contain observations from several organizations.
/// Without a proved current account, accept only one explicitly identified
/// organization in a single history; the caller checks there is one file.
/// A timestamp never proves renewal, and no reset is borrowed from Code/T3.
pub fn claude_app(json: &str, now: i64) -> Option<Plan> {
    let v: Value = serde_json::from_str(json).ok()?;
    let mut org: Option<&str> = None;
    let mut best: Option<(i64, &Value)> = None;
    let mut tied = false;
    for sample in v.get("samples")?.as_array()? {
        let Some(usage) = sample.get("u").filter(|u| u.get("fh").is_some() || u.get("sd").is_some()) else { continue };
        let account = sample.get("org")?.as_str().filter(|o| !o.is_empty() && o.len() <= 256 && !o.chars().any(char::is_control))?;
        if org.is_some_and(|old| old != account) { return None; }
        org = Some(account);
        let at = num(sample, &["t"]).filter(|n| n.is_finite() && *n > 0.0)?;
        let seen = secs(at / 1000.0);
        if seen <= 0 || seen > now.saturating_add(300) { return None; }
        match best {
            Some((t,_)) if t > seen => {},
            Some((t,old)) if t == seen => tied |= old != usage,
            _ => {best = Some((seen,usage)); tied = false;}
        }
    }
    if tied { return None; }
    let (seen,last) = best?;
    let win = |k: &str, length: i64| {
        last.get(k)?;
        let used = num(last, &[k]).filter(|v| v.is_finite() && (0.0..=100.0).contains(v)).unwrap_or(-1.0) as f32;
        Some(Window { label: String::new(), used, resets_at: -1, length })
    };
    let windows: Vec<_> = [win("fh", 5 * 3600), win("sd", 7 * DAY)].into_iter().flatten().collect();
    (!windows.is_empty()).then(|| Plan { id: CLAUDE_HISTORY.into(), name: "Claude Desktop".into(), maker: "Claude".into(), windows, seen, spare: 0 })
}

/// The last limits recorded in a Codex session file (one JSON object per line).
pub fn codex(jsonl: &str, seen: i64) -> Option<Plan> {
    jsonl.lines().rev().filter(|l| l.contains("rate_limits")).find_map(|l| {
        let v: Value = serde_json::from_str(l).ok()?;
        if v.get("type").is_some_and(|t| t != "event_msg") || v.pointer("/payload/type").is_some_and(|t| t != "token_count") {
            return None;
        }
        let limits = v.pointer("/payload/rate_limits").or_else(|| v.get("rate_limits"))?;
        // Extra limits (for example, a single model) can follow the plan in the same session.
        if limits.get("limit_id").and_then(Value::as_str).is_some_and(|id| !id.is_empty() && id != "codex") {
            return None;
        }
        // Later unrelated log entries can touch the file without a quota reading.
        let event_seen = v.get("timestamp").and_then(moment).filter(|t| *t > 0);
        let seen = event_seen.unwrap_or(seen);
        let mut windows = vec![];
        for k in ["primary", "secondary"] {
            let Some(w) = limits.get(k).filter(|w| w.is_object()) else { continue };
            // Keep the slot when a row exists but its percentage is missing.
            // Otherwise Session/Fullest can silently display the weekly value.
            let used = num(w, &["used_percent", "usedPercent"]).filter(|v| v.is_finite() && (0.0..=100.0).contains(v)).unwrap_or(-1.0);
            let long = num(w, &["window_minutes", "windowDurationMins"]).map(|m| length(Some(m))).unwrap_or(if k == "primary" { 5 * 3600 } else { 7 * DAY });
            // Codex reports rolling windows. Without a valid boundary we cannot
            // keep an old observation looking fresh indefinitely.
            let resets_at = num(w, &["resets_at", "resetsAt", "reset_at"]).filter(|t| t.is_finite() && *t > 0.0)
                .map(|n| secs(if n > 1e11 { n / 1000.0 } else { n }))
                .or_else(|| { let at = event_seen?; num(w, &["resets_in_seconds"]).filter(|t| t.is_finite() && *t >= 0.0).map(|t| at.saturating_add(secs(t))) })
                .filter(|t| *t > 0).unwrap_or(-1);
            windows.push(Window { label: String::new(), used: used as f32, resets_at, length: long });
        }
        (!windows.is_empty()).then(|| Plan { id: "codex".into(), name: "Codex".into(), maker: "Codex".into(), windows, seen, spare: 0 })
    })
}

/// One of the files in which T3 Code keeps what it knows about a provider.
pub fn t3(json: &str) -> Option<Plan> {
    let v: Value = serde_json::from_str(json).ok()?;
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default();
    if v.get("enabled").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let limits = v.get("usageLimits")?;
    let windows: Vec<_> = limits
        .get("windows")?
        .as_array()?
        .iter()
        .filter_map(|w| {
            let label = w.get("label").and_then(Value::as_str).unwrap_or_default();
            Some(Window {
                label: if ["", "Session", "Weekly", "Monthly", "Overall"].contains(&label) { String::new() } else { label.into() },
                used: num(w, &["usedPercent"])? as f32,
                resets_at: w.get("resetsAt").and_then(moment).unwrap_or(0),
                length: length(num(w, &["windowDurationMins"])),
            })
        })
        .collect();
    let (driver, instance) = (text("driver"), text("instanceId"));
    let maker = match driver {
        "claudeAgent" => "Claude".into(),
        "opencode" => "OpenCode".into(),
        d => crate::i18n::capital(d),
    };
    // A T3 Claude account is not evidence that the Code status-line
    // account is the same. Reserve built-in history identities as well.
    let raw = if instance.is_empty(){driver}else{instance};
    let id = if matches!(raw,"claude"|"claudeAgent"|CLAUDE_HISTORY|CODEX_HISTORY){
        format!("t3:{raw}")
    }else{raw.to_string()};
    if windows.is_empty() || id.is_empty() {
        return None;
    }
    Some(Plan {
        id,
        name: if text("displayName").is_empty() { maker.clone() } else { text("displayName").into() },
        maker,
        windows,
        seen: limits.get("checkedAt").and_then(moment).unwrap_or(0),
        spare: limits.pointer("/resetCredits/availableCount").and_then(Value::as_u64).unwrap_or(0) as u32,
    })
}

/// Numbers somebody writes down for us: one account, a list of them, or `{"accounts": […]}`.
/// `{"name": "…", "windows": [{"label": "…", "used": 42, "of": 100, "resets_at": …, "minutes": 10080}]}`
pub fn own(json: &str, from: &str, seen: i64) -> Vec<Plan> {
    if let Some(p) = t3(json) {
        return vec![p];
    }
    let Ok(v) = serde_json::from_str::<Value>(json) else { return vec![] };
    let list = match v.get("accounts").unwrap_or(&v) {
        Value::Array(a) => a.clone(),
        one => vec![one.clone()],
    };
    let plan = |v: &Value| {
        let name = v.get("name")?.as_str()?.to_string();
        let one = |w: &Value| {
            let of = num(w, &["of"]).filter(|o| *o > 0.0).unwrap_or(100.0);
            Some(Window {
                label: w.get("label").and_then(Value::as_str).unwrap_or_default().into(),
                used: (num(w, &["used"])? / of * 100.0).clamp(0.0, 100.0) as f32,
                resets_at: w.get("resets_at").and_then(moment).unwrap_or(0),
                length: length(num(w, &["minutes"])),
            })
        };
        let windows: Vec<_> = v.get("windows")?.as_array()?.iter().filter_map(one).collect();
        let seen = v.get("seen").and_then(moment).unwrap_or(seen);
        (!windows.is_empty()).then(|| Plan { id: format!("{from}#{name}"), maker: name.clone(), name, windows, seen, spare: 0 })
    };
    list.iter().filter_map(plan).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn win(used: f32, resets_at: i64, length: i64) -> Window {
        Window { label: String::new(), used, resets_at, length }
    }
    #[test]
    fn reads_claude() {
        let p = claude(r#"{"model":{},"rate_limits":{"five_hour":{"used_percentage":34,"resets_at":1000},"seven_day":{"used_percentage":58.5,"resets_at":2000}}}"#, 5).unwrap();
        assert_eq!(p.windows, [win(34.0, 1000, 18000), win(58.5, 2000, 7 * DAY)]);
        assert_eq!(claude(r#"{"rate_limits":{}}"#, 0), None);
        assert_eq!(claude("nope", 0), None);
    }
    const APP: &str = r#"{"version":2,"samples":[{"t":100000000,"org":"a","u":{"fh":9,"sd":28}},{"t":101000000,"org":"a","u":{"fh":12,"sd":28}},{"t":99000000,"u":{}}]}"#;
    #[test]
    fn reads_only_unambiguous_claude_desktop_history_without_inventing_renewal() {
        let p = claude_app(APP, 101_000).unwrap();
        assert_eq!((p.id.as_str(), p.seen), (CLAUDE_HISTORY, 101_000));
        assert!(p.historical());
        assert_eq!(p.windows, [win(12.0, -1, 18000), win(28.0, -1, 7 * DAY)]);
        let old = claude_app(APP, 101_000 + 7 * DAY).unwrap();
        assert_eq!(old.windows[0].observed(), Some(12.0));
        assert_eq!(old.windows[0].measured(101_000 + 7 * DAY), None);
        for bad in ["", "[]", "{}", r#"{"samples":[]}"#, r#"{"samples":[{"t":1,"u":{}}]}"#,
            &APP.replace(r#""org":"a","u":{"fh":12"#,r#""org":"b","u":{"fh":12"#),
            &APP.replace(r#""org":"a","u":{"fh":12"#,r#""u":{"fh":12"#),
            &APP.replace("100000000","101000000")] {
            assert_eq!(claude_app(bad, 101_000), None, "{bad}");
        }
        assert!(claude_app(APP, 1).is_none());
    }
    #[test]
    fn independent_claude_sources_never_borrow_reset_times() {
        let line = claude(r#"{"rate_limits":{"five_hour":{"used_percentage":5,"resets_at":110000}}}"#,95_000).unwrap();
        let app = claude_app(APP, 101_000).unwrap();
        for all in [vec![line.clone(),app.clone()],vec![app.clone(),line.clone()]] {
            let m = merge(all);
            assert_eq!(m.len(),2);
            assert_eq!(m.iter().find(|p|p.id==CLAUDE_HISTORY).unwrap().windows[0].resets_at,-1);
        }
        let t = t3(r#"{"driver":"claudeAgent","instanceId":"claudeAgent","usageLimits":{"windows":[{"label":"Weekly","usedPercent":3}]}}"#).unwrap();
        let distinct=merge(vec![line,app,t]);
        assert_eq!(distinct.len(),3);
        let mut cfg=Ai::default();cfg.accounts.insert("claude".into(),Seat::Hidden);
        assert_eq!(seats(&cfg,&distinct),[Seat::Hidden,Seat::Hidden,Seat::Hidden]);
        cfg.accounts.insert(CLAUDE_HISTORY.into(),Seat::Panel);
        assert_eq!(seats(&cfg,&distinct),[Seat::Hidden,Seat::Panel,Seat::Hidden]);
        let empty=t3(r#"{"driver":"claudeAgent","usageLimits":{"windows":[{"label":"Weekly","usedPercent":3}]}}"#).unwrap();
        let mut old=Ai::default();old.accounts.insert("claudeAgent".into(),Seat::Hidden);
        assert_eq!(seats(&old,&[empty.clone()]),[Seat::Hidden]);
        old.accounts.insert("t3:claudeAgent".into(),Seat::Panel);
        assert_eq!(seats(&old,&[empty]),[Seat::Panel]);
    }
    #[test]
    fn codex_history_compares_actual_readings_not_file_time_or_mixed_windows() {
        let a = br#"{"timestamp":90,"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":91,"resets_at":null}}}}"#;
        let b = br#"{"timestamp":100,"type":"event_msg","payload":{"type":"token_count","rate_limits":{"secondary":{"used_percent":30,"resets_at":200}}}}"#;
        let files = [(999,0),(101,1)];
        let p = newest_codex(&files,None,110,|i|Some([a.as_slice(),b.as_slice()][*i].to_vec())).unwrap();
        assert_eq!((p.id.as_str(),p.seen,p.windows.len()),(CODEX_HISTORY,100,1));
        assert_eq!(p.windows[0].observed(),Some(30.0));
        let bad = br#"{"payload":{"rate_limits":{"primary":{"used_percent":1,"resets_at":200}}}}"#;
        assert!(newest_codex(&[(999,0)],None,110,|_|Some(bad.to_vec())).is_none());
        let tie = br#"{"timestamp":100,"payload":{"rate_limits":{"primary":{"used_percent":12,"resets_at":200}}}}"#;
        assert!(newest_codex(&files,None,110,|i|Some([tie.as_slice(),b.as_slice()][*i].to_vec())).is_none());
        assert!(newest_codex(&files,Some(100),110,|i|Some([a.as_slice(),b.as_slice()][*i].to_vec())).is_none());
        let mut cfg=Ai::default();cfg.accounts.insert(CODEX_HISTORY.into(),Seat::Bar);
        assert_eq!(seats(&cfg,&[p.clone()]),[Seat::Panel]);
        cfg.accounts.insert(CODEX_HISTORY.into(),Seat::Hidden);
        assert_eq!(seats(&cfg,&[p]),[Seat::Hidden]);
    }
    #[test]
    fn reads_the_last_codex_line() {
        let f = "{\"payload\":{\"type\":\"token_count\",\"rate_limits\":{\"primary\":{\"used_percent\":10.0,\"window_minutes\":300,\"resets_at\":50}}}}\n{\"x\":1}\n{\"timestamp\":100,\"payload\":{\"rate_limits\":{\"primary\":{\"used_percent\":46.0,\"window_minutes\":300,\"resets_at\":99},\"secondary\":{\"used_percent\":61.0,\"window_minutes\":10080,\"resets_in_seconds\":10}}}}\nbroken rate_limits";
        assert_eq!(codex(f, 100).unwrap().windows, [win(46.0, 99, 18000), win(61.0, 110, 7 * DAY)]);
    }
    #[test]
    fn codex_reads_actual_event_time_and_keeps_a_valid_independent_window() {
        let f = r#"{"timestamp":"1970-01-01T00:00:05Z","payload":{"rate_limits":{"primary":{"window_minutes":300},"secondary":{"used_percent":60,"window_minutes":10080,"resets_in_seconds":20}}}}"#;
        let p = codex(f, 100).unwrap();
        assert_eq!(p.seen, 5, "last token-count event, not later file modification");
        assert_eq!(p.windows.len(), 2, "a present malformed primary remains visible as unknown");
        assert_eq!(p.main(Number::Fullest, 10).unwrap().measured(10), None);
        assert_eq!(p.main(Number::Session, 10).unwrap().measured(10), None);
        assert_eq!(p.main(Number::Week, 10).unwrap(), win(60.0, 25, 7 * DAY));
        assert_eq!(p.main(Number::Week, 100).unwrap().measured(100), None);
    }
    #[test]
    fn codex_missing_reset_cannot_leave_a_rolling_quota_valid_forever() {
        let f = r#"{"timestamp":"1970-01-01T00:00:05Z","payload":{"rate_limits":{"primary":{"used_percent":12,"window_minutes":300},"secondary":{"used_percent":60,"window_minutes":10080,"resets_in_seconds":200}}}}"#;
        let p = codex(f, 100).unwrap();
        assert_eq!(p.main(Number::Fullest, 100).unwrap().measured(100), None);
        assert_eq!(p.main(Number::Session, 100).unwrap().measured(100), None);
        assert_eq!(p.main(Number::Week, 100).unwrap().measured(100), Some(60.0));
    }
    #[test]
    fn codex_relative_reset_needs_the_event_time_not_the_file_modification() {
        for stamp in ["", r#""timestamp":"invalid","#] {
            let f = format!(r#"{{{}"payload":{{"rate_limits":{{"primary":{{"used_percent":12,"resets_in_seconds":200}},"secondary":{{"used_percent":60,"resets_at":500}}}}}}}}"#, stamp);
            let p = codex(&f, 100).unwrap();
            assert_eq!(p.main(Number::Session, 100).unwrap().measured(100), None);
            assert_eq!(p.main(Number::Week, 100).unwrap().measured(100), Some(60.0));
        }
    }
    const T3: &str = r#"{"displayName":"Work","driver":"cursor","instanceId":"cursor_work","enabled":true,"auth":{"x":1},"usageLimits":{"checkedAt":"1970-01-02T00:00:10.500Z","windows":[
        {"id":"a","kind":"monthly","label":"Other Models","usedPercent":100,"resetsAt":"1970-01-03T01:00:00.000Z","windowDurationMins":44640},
        {"id":"t","kind":"monthly","label":"Overall","usedPercent":66.6,"resetsAt":"1970-01-03T01:00:00.000Z","windowDurationMins":44640}],"resetCredits":{"availableCount":2}}}"#;
    #[test]
    fn reads_t3_code() {
        let p = t3(T3).unwrap();
        assert_eq!((p.id.as_str(), p.name.as_str(), p.maker.as_str(), p.seen, p.spare), ("cursor_work", "Work", "Cursor", DAY + 10, 2));
        assert_eq!(p.windows[1], win(66.6, 2 * DAY + 3600, 44640 * 60));
        assert_eq!(p.main(Number::Fullest, 0).unwrap().used, 66.6, "one model being used up is not the whole plan");
        assert_eq!(t3(r#"{"driver":"claudeAgent","instanceId":"claudeAgent","usageLimits":{"windows":[{"label":"Weekly","usedPercent":3}]}}"#).unwrap().id, "t3:claudeAgent");
        for bad in ["", "[]", "{}", r#"{"driver":"x","usageLimits":{"windows":[],"unavailable":{}}}"#, &T3.replace("true", "false")] {
            assert_eq!(t3(bad), None, "{bad}");
        }
    }
    #[test]
    fn reads_what_people_write() {
        let p = own(r#"[{"name":"Budget","windows":[{"label":"Tokens","used":5,"of":20,"resets_at":"1970-01-02","minutes":60}]},{"name":"empty","windows":[]},7]"#, "f", 9);
        assert_eq!((p.len(), p[0].id.as_str(), p[0].windows[0].used, p[0].windows[0].resets_at, p[0].seen), (1, "f#Budget", 25.0, DAY, 9));
        assert_eq!(own(r#"{"accounts":[{"name":"A","windows":[{"used":300}]}]}"#, "f", 0)[0].windows[0].used, 100.0);
        assert_eq!(own(T3, "f", 0)[0].id, "cursor_work");
        assert!(own("{", "f", 0).is_empty() && own("{}", "f", 0).is_empty());
    }
    #[test]
    fn knows_moments() {
        let m = |s: &str| moment(&Value::String(s.into()));
        assert_eq!(m("1970-01-01T02:00:00+02:00"), Some(0));
        assert_eq!(m("1970-01-01T00:00:05.250Z"), Some(5));
        assert_eq!(moment(&serde_json::json!(1_700_000_000_000i64)), Some(1_700_000_000));
        assert_eq!((m("soon"), m("1970-01-01T"), m("ąęśćżźółnń")), (None, None, None));
    }
    #[test]
    fn the_newest_reading_counts() {
        let p = |id: &str, seen| Plan { id: id.into(), seen, ..Default::default() };
        let m = merge(vec![p("a", 1), p("b", 5), p("a", 3), p("b", 2)]);
        assert_eq!(m.iter().map(|p| (p.id.as_str(), p.seen)).collect::<Vec<_>>(), [("a", 3), ("b", 5)]);
    }
    #[test]
    fn one_account_of_each_service_is_on_the_bar() {
        let p = |id: &str, maker: &str| Plan { id: id.into(), maker: maker.into(), ..Default::default() };
        let all = [p("a", "A"), p("a2", "A"), p("b", "B"), p("c", "C"), p("d", "D")];
        let mut cfg = Ai::default();
        assert_eq!(seats(&cfg, &all), [Seat::Bar, Seat::Panel, Seat::Bar, Seat::Bar, Seat::Panel]);
        cfg.accounts = [("a".to_string(), Seat::Hidden), ("a2".to_string(), Seat::Bar)].into();
        assert_eq!(seats(&cfg, &all)[..2], [Seat::Hidden, Seat::Bar]);
    }
    #[test]
    fn expired_cached_usage_is_unknown_not_a_recovered_quota() {
        let old = win(96.0, 100, 18000);
        let (before, none) = observe(None, 80, &old, 90).unwrap();
        assert_eq!(none, None);
        assert_eq!(old.measured(99), Some(96.0));
        assert_eq!(old.measured(100), None);
        // Even a cache file touched later cannot prove its expired number reset.
        assert_eq!(observe(Some(before), 101, &old, 101), None);
        let measured = win(7.0, 200, 18000);
        assert_eq!(observe(Some(before), 80, &measured, 110), None, "not a new provider reading");
        let (after, changed) = observe(Some(before), 105, &measured, 110).unwrap();
        assert_eq!(after.used, 7.0);
        assert_eq!(changed, Some(Turn::Fresh), "actual observed decrease, not inferred recovery");
        assert_eq!(observe(Some(after), 99, &old, 110), None, "older file must not rewind notifications");
    }
    #[test]
    fn invalid_usage_is_unknown_and_fullest_preserves_unknown_windows() {
        for value in [f32::NAN, f32::INFINITY, -1.0, 101.0] {
            assert_eq!(win(value, 200, 18000).measured(100), None);
        }
        let p = Plan { windows: vec![win(97.0, 100, 18000), win(30.0, 200, 7 * DAY)], ..Default::default() };
        assert_eq!(p.main(Number::Fullest, 99).unwrap().used, 97.0);
        assert_eq!(p.main(Number::Fullest, 100).unwrap().measured(100), None);
        assert_eq!(p.main(Number::Session, 100).unwrap().measured(100), None);
        assert_eq!(p.main(Number::Week, 100).unwrap().measured(100), Some(30.0));
    }
    #[test]
    fn predicts() {
        let w = win(80.0, 18000, 18000);
        assert!(w.runs_out(9000).is_some_and(|s| (s - 2250).abs() < 3));
        assert_eq!((w.measured(18000), win(80.0, 0, 0).measured(5)), (None, Some(80.0)));
        assert_eq!((w.gone(9000), w.gone(-1), w.gone(18000)), (Some(0.5), None, None));
        assert_eq!((win(30.0, 7 * DAY, 7 * DAY).runs_out(5 * DAY), win(9.0, 18000, 18000).runs_out(10), win(50.0, 0, 0).runs_out(5)), (None, None, None));
    }
    #[test]
    fn codex_keeps_usage_without_reset_time() {
        let older = r#"{"payload":{"rate_limits":{"primary":{"used_percent":12,"resets_at":400},"secondary":{"used_percent":22,"resets_at":800}}}}"#;
        let latest = r#"{"payload":{"rate_limits":{"primary":{"used_percent":91,"window_minutes":300,"resets_at":null},"secondary":{"used_percent":53,"window_minutes":10080,"resets_at":900}}}}"#;
        let plan = codex(&format!("{older}\n{latest}"), 100).unwrap();
        assert_eq!(plan.windows, [win(91.0, -1, 18000), win(53.0, 900, 7 * DAY)]);
        assert_eq!(plan.windows[0].measured(1000), None);
        assert_eq!(plan.windows[0].observed(), Some(91.0));
        assert_eq!(plan.windows[0].runs_out(100), None);
    }
    #[test]
    fn says_it_once() {
        assert_eq!([turn(89.0, 91.0), turn(91.0, 95.0), turn(95.0, 89.0), turn(95.0, 0.0), turn(0.0, 10.0)], [Some(Turn::NearlyOut), None, None, Some(Turn::Fresh), None]);
    }
    #[test]
    fn paired_bar_limits_never_relabel_or_duplicate_an_unrelated_window(){
        let mut model=win(99.0,200,7*DAY);model.label="Specific model".into();
        let other=win(80.0,200,30*DAY);
        let daily=win(70.0,200,DAY);
        let unknown=win(60.0,0,0);
        let p=Plan{windows:vec![model,other,daily,unknown,win(40.0,200,18000)],..Default::default()};
        assert_eq!(p.bar_pair(100),LimitPair{session:LimitSample::Measured(40.0),week:LimitSample::Absent});
        let p=Plan{windows:vec![win(23.0,300,7*DAY)],..Default::default()};
        assert_eq!(p.bar_pair(100),LimitPair{session:LimitSample::Absent,week:LimitSample::Measured(23.0)});
    }
    #[test]
    fn paired_bar_limits_respect_exact_reset_and_disambiguation(){
        let short=win(0.0,100,18000);let week=win(100.0,200,7*DAY);
        let mut p=Plan{windows:vec![week.clone(),short.clone()],..Default::default()};
        assert_eq!(p.bar_pair(99),LimitPair{session:LimitSample::Measured(0.0),week:LimitSample::Measured(100.0)});
        assert_eq!(p.bar_pair(100),LimitPair{session:LimitSample::Unmeasured,week:LimitSample::Measured(100.0)});
        assert_eq!(p.bar_pair(200),LimitPair{session:LimitSample::Unmeasured,week:LimitSample::Unmeasured});
        p.windows.push(win(5.0,300,14400));
        assert_eq!(p.bar_pair(70).session,LimitSample::Unmeasured);
        p.windows=vec![win(f32::NAN,300,18000),win(50.0,-1,7*DAY)];
        assert_eq!(p.bar_pair(100),LimitPair{session:LimitSample::Unmeasured,week:LimitSample::Unmeasured});
        p.id=CODEX_HISTORY.into();
        assert_eq!(p.bar_pair(100),LimitPair{session:LimitSample::Absent,week:LimitSample::Absent});
    }
    #[test]
    fn optional_ai_display_does_not_change_old_detail_seats_or_default_encoding(){
        use crate::config::{BarLimits,Config,Detail};
        let raw="[ai]\ndetail = 'names'\nnumber = 'week'\ncount = 'used'\n[ai.accounts]\n'private' = 'hidden'\n";
        let cfg=Config::parse(raw);
        assert!(!cfg.ai.both);assert_eq!(cfg.ai.bar_limits,BarLimits::Legacy);
        assert_eq!(cfg.ai.detail,Detail::Names);
        let encoded=toml::to_string(&cfg).unwrap();
        let keys=encoded.parse::<toml::Table>().unwrap();
        let ai=keys["ai"].as_table().unwrap();
        assert!(!ai.contains_key("both")&&!ai.contains_key("bar_limits"));
        let mut opt=cfg.clone();opt.ai.both=true;opt.ai.bar_limits=BarLimits::Marks;
        let encoded=toml::to_string(&opt).unwrap();
        assert_eq!(Config::parse(&encoded),opt);
        assert!(Config::downgrade_profile(encoded.as_bytes().to_vec()));
        assert!(!Config::downgrade_profile(encoded.replace("bar_limits = \"marks\"","bar_limits = \"future\"").into_bytes()));
        assert!(!Config::downgrade_profile(encoded.replace("both = true","both = 'true'").into_bytes()));
        assert_eq!(opt.ai.detail,cfg.ai.detail);assert_eq!(opt.ai.number,cfg.ai.number);
        assert_eq!(opt.ai.accounts,cfg.ai.accounts);
        assert!(!opt.ai.refresh_after_edit(&cfg.ai));
        let mut source_changed=opt.ai.clone();source_changed.codex=!cfg.ai.codex;
        assert!(source_changed.refresh_after_edit(&cfg.ai));
        let p=Plan{id:"private".into(),..Default::default()};
        assert_eq!(seats(&opt.ai,&[p]),[Seat::Hidden]);
    }

    #[test]
    fn grouped_panel_uses_exact_existing_service_rows_without_merging_or_moving_history(){
        let mut cfg=Ai::default();
        let p=|id:&str,name:&str,maker:&str,used|Plan{id:id.into(),name:name.into(),maker:maker.into(),
            windows:vec![win(used,200,18000)],..Default::default()};
        let plans=vec![p("a1","Account","Claude",40.0),p("b","Personal","Codex",20.0),
            p("a2","Account","Claude",0.0),p(CLAUDE_HISTORY,"Recorded","Claude",99.0),
            p("unknown1","Unknown","",1.0),p("unknown2","Unknown","",2.0),
            p("different","Case-distinct","claude",50.0),p("hidden","Hidden","Claude",75.0)];
        cfg.accounts.insert("hidden".into(),Seat::Hidden);
        let id_groups=|c:&Ai|panel_groups(c,&plans).iter().map(|g|g.iter().map(|p|p.id.clone()).collect::<Vec<_>>()).collect::<Vec<_>>();
        let original=plans.clone();
        let separate=id_groups(&cfg);
        assert_eq!(separate.len(),7);assert!(separate.iter().all(|g|g.len()==1));
        assert_eq!(separate.concat(),original[..7].iter().map(|p|p.id.clone()).collect::<Vec<_>>());
        cfg.grouped=true;
        let grouped=panel_groups(&cfg,&plans);
        assert_eq!(grouped.iter().map(|g|g.len()).collect::<Vec<_>>(),[2,1,1,1,1,1]);
        assert_eq!(grouped[0].iter().map(|p|p.id.as_str()).collect::<Vec<_>>(),["a1","a2"]);
        assert_eq!(grouped[0][0].windows[0].used,40.0);
        assert_eq!(grouped[0][1].windows[0].used,0.0);
        assert_eq!(grouped[2][0].id,CLAUDE_HISTORY);
        assert_eq!(plans,original);
        assert!(!grouped.iter().flatten().any(|p|p.id=="hidden"));
    }
    #[test]
    fn grouping_is_a_visual_only_default_omitted_rollback_option(){
        use crate::config::Config;
        let cfg=Config::parse("[ai]\nnumber='week'\ndetail='names'\n[ai.accounts]\n'keep'='panel'\n");
        assert!(!cfg.ai.grouped);
        let old=toml::to_string(&cfg).unwrap();
        assert!(!old.parse::<toml::Table>().unwrap()["ai"].as_table().unwrap().contains_key("grouped"));
        let mut grouped=cfg.clone();grouped.ai.grouped=true;
        let new=toml::to_string(&grouped).unwrap();
        assert_eq!(Config::parse(&new),grouped);
        assert!(Config::downgrade_profile(new.as_bytes().to_vec()));
        assert!(!Config::downgrade_profile(new.replace("grouped = true","grouped = 'true'").into_bytes()));
        assert!(!grouped.ai.refresh_after_edit(&cfg.ai));
        let mut source=grouped.ai.clone();source.t3=!source.t3;assert!(source.refresh_after_edit(&cfg.ai));
        assert_eq!(grouped.ai.accounts,cfg.ai.accounts);
        assert_eq!(grouped.ai.detail,cfg.ai.detail);
    }

}
