//! Ephemeral presentation history, scoped to one transport. Nothing here is an
//! authority for discovery, pinning, or a battery reading for another device.
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

pub(crate) const FRESH: Duration = Duration::from_secs(90);
const RETAIN: Duration = Duration::from_secs(5 * 60);
const CAP: usize = 512;

#[derive(Clone, Copy)]
pub(crate) enum Report<T> { Read(T), NoLevel, Invalidate }

struct Entry<T,W> { value: T, witness: W, observed: Instant }

pub(crate) struct History<T,W> {
    last: Option<Instant>,
    values: HashMap<String,Entry<T,W>>,
}
impl<T,W> Default for History<T,W> {
    fn default() -> Self { Self { last: None, values: HashMap::new() } }
}

impl<T: Copy,W: PartialEq> History<T,W> {
    pub(crate) fn last(&self) -> Option<Instant> { self.last }
    pub(crate) fn accept<'a>(&mut self, started: Instant, now: Instant, complete: bool,
        rows: impl IntoIterator<Item=(&'a str,W,Report<T>)>) -> bool {
        if started>now || self.last.is_some_and(|last|last>=started) { return false; }
        self.last=Some(started);
        self.expire(now);
        let mut seen=HashSet::new();
        for (id,witness,report) in rows {
            if id.is_empty() || id.len()>2048 { continue; }
            if !seen.insert(id) || matches!(report,Report::Invalidate) {
                self.values.remove(id);
                continue;
            }
            if self.values.get(id).is_some_and(|e|e.witness!=witness) { self.values.remove(id); }
            if let Report::Read(value)=report {
                if now.duration_since(started)<RETAIN && (self.values.len()<CAP || self.values.contains_key(id)) {
                    self.values.insert(id.to_owned(),Entry{value,witness,observed:started});
                }
            }
        }
        if complete { self.values.retain(|id,_|seen.contains(id.as_str())); }
        true
    }
    /// `present` is live, unambiguous transport evidence, never inferred from this cache.
    /// No row (enumeration gap) gets a fraction of the retention time and is never live.
    pub(crate) fn get(&self, id: &str, present: bool, raw: Option<T>, now: Instant) -> Option<(T,bool)> {
        if let Some(raw)=raw {
            if self.last.is_none_or(|stamp| now.checked_duration_since(stamp).is_some_and(|age|age<FRESH)) {
                return Some((raw,false));
            }
        }
        let v=self.values.get(id)?;
        let age=now.checked_duration_since(v.observed)?;
        (age<if present { RETAIN } else { FRESH }).then_some((v.value,true))
    }
    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&T)->bool) -> bool {
        let n=self.values.len();
        self.values.retain(|_,entry|keep(&entry.value));
        n!=self.values.len()
    }
    pub(crate) fn expire(&mut self,now:Instant) {
        self.values.retain(|_,e|now.checked_duration_since(e.observed).is_some_and(|age|age<RETAIN));
    }
    pub(crate) fn next(&self,now:Instant)->Option<Instant>{
        self.values.values().flat_map(|e|[FRESH,RETAIN].into_iter().filter_map(move|ttl|e.observed.checked_add(ttl)))
            .chain(self.last.and_then(|t|t.checked_add(FRESH))).filter(|t|*t>now).min()
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn missing_polls_do_not_extend_observation_or_cross_an_identity(){
        let mut h=History::default();let t=Instant::now();
        h.accept(t,t,true,[("left",1,Report::Read(0u8)),("right",1,Report::Read(100))]);
        let now=t+Duration::from_secs(10);h.accept(now,now,false,[("left",1,Report::NoLevel)]);
        assert_eq!(h.get("left",true,None,now),Some((0,true)));
        assert_eq!(h.get("wrong",true,None,now),None);
        assert_eq!(h.get("right",false,None,t+FRESH),None);
        let near=t+RETAIN-Duration::from_secs(1);h.accept(near,near,false,[("left",1,Report::NoLevel)]);
        assert_eq!(h.get("left",true,None,t+RETAIN),None);
    }
    #[test] fn conflict_replacement_disconnect_and_complete_removal_clear_immediately(){
        let mut h=History::default();let t=Instant::now();
        h.accept(t,t,true,[("dup",1,Report::Read(62)),("off",1,Report::Read(35)),("gone",1,Report::Read(30)),("swap",1,Report::Read(22))]);
        let n=t+Duration::from_secs(1);
        h.accept(n,n,true,[("dup",1,Report::Read(33)),("dup",1,Report::NoLevel),("dup",1,Report::Read(44)),
          ("off",1,Report::Invalidate),("swap",2,Report::NoLevel)]);
        for id in ["dup","off","gone","swap"]{assert_eq!(h.get(id,false,None,n),None);}
    }
    #[test] fn delayed_or_replayed_snapshot_cannot_renew_or_replace_a_measurement(){
        let mut h=History::default();let t=Instant::now();let n=t+Duration::from_secs(2);
        h.accept(n,n,true,[("x",(),Report::Read(70))]);
        assert!(!h.accept(t,n,true,[("x",(),Report::Read(12))]));
        assert!(!h.accept(n,n+FRESH,true,[("x",(),Report::Read(70))]));
        assert_eq!(h.get("x",true,Some(70),n+FRESH),Some((70,true)));
        assert_eq!(h.get("x",true,Some(70),n+RETAIN),None);
    }
    #[test] fn can_revoke_one_provider_without_removing_unrelated_entries(){
        let mut h=History::default();let t=Instant::now();
        h.accept(t,t,true,[("adapter",(),Report::Read(1)),("native",(),Report::Read(2))]);
        assert!(h.retain(|v|*v!=1));
        assert_eq!(h.get("adapter",false,None,t),None);assert_eq!(h.get("native",false,None,t),Some((2,true)));
    }
}
