//! One monotonic Spotify Web API retry hold for the exact authorized account.
//! Reads, writes, volume and collection warmup consult one permit ledger.
use std::time::{Duration,Instant};

#[derive(Clone,Copy,Debug,PartialEq,Eq,PartialOrd,Ord)]
enum Deadline { At(Instant), Forever }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Permit<Auth> {auth:Auth, serial:u64}
#[derive(Clone,Copy)]
struct Limit<Auth> {auth:Auth, received:Instant, deadline:Deadline}

pub struct RateHold<Auth> {
    last:Option<Limit<Auth>>,
    serial:u64,
}

impl<Auth:Copy+Eq> RateHold<Auth>{
    pub const fn new()->Self{Self{last:None,serial:0}}
    pub fn clear(&mut self){
        self.last=None;
        self.serial=0;
    }
    pub fn record(&mut self,authority:Auth,source:Auth,now:Instant,seconds:i64)->bool{
        if authority!=source{return false;}
        // No wall-clock wake can shorten this receipt. Saturated durations
        // or an Instant overflow remain blocked until explicit auth change.
        let delay=Duration::from_secs(seconds.max(1) as u64)
            .checked_add(Duration::from_secs(1));
        let next=delay.and_then(|d|now.checked_add(d)).map_or(Deadline::Forever,Deadline::At);
        let previous=self.last.filter(|l|l.auth==source);
        let serial=self.serial.checked_add(1);
        let deadline=if serial.is_none(){Deadline::Forever}
            else{previous.map_or(next,|l|l.deadline.max(next))};
        self.serial=serial.unwrap_or(u64::MAX);
        self.last=Some(Limit{auth:source,received:previous.map_or(now,|l|l.received.max(now)),deadline});
        true
    }
    pub fn remaining(&self,auth:Auth,now:Instant)->Option<i64>{
        match self.last.filter(|l|l.auth==auth)?.deadline{
            Deadline::Forever=>Some(i64::MAX),
            Deadline::At(until) if until>now=>{
                let d=until.duration_since(now);
                Some(i64::try_from(d.as_secs()).unwrap_or(i64::MAX)
                    .saturating_add(i64::from(d.subsec_nanos()!=0)))
            }
            Deadline::At(_)=>None,
        }
    }
    pub fn permit(&self,auth:Auth,now:Instant)->std::result::Result<Permit<Auth>,i64>{
        match self.remaining(auth,now){
            Some(seconds)=>Err(seconds),
            None=>Ok(Permit{auth,serial:self.serial}),
        }
    }
    /// An earlier GET cannot re-arm controls if any 429 arrived meanwhile,
    /// even if its server wait has already elapsed.
    pub fn current(&self,auth:Auth,permit:Permit<Auth>,now:Instant)->bool{
        permit.auth==auth&&permit.serial==self.serial&&self.remaining(auth,now).is_none()
    }
    /// Before restoring UI action authority, the actual measured proof must
    /// itself have begun after the last applicable rate-limit receipt.
    pub fn observation_current(&self,auth:Auth,seen:Option<Instant>,now:Instant)->bool{
        let Some(last)=self.last.filter(|l|l.auth==auth)else{return true;};
        self.remaining(auth,now).is_none()&&seen.is_some_and(|at|at>last.received&&at<=now)
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn full_deadline_covers_all_workers_and_is_never_shortened(){
        let now=Instant::now();
        let mut h=RateHold::new();
        let auth=7;
        let player=h.permit(auth,now).unwrap();
        let volume=h.permit(auth,now).unwrap();
        assert!(h.record(auth,auth,now,3600));
        assert!(h.permit(auth,now+Duration::from_secs(120)).is_err());
        assert!(!h.current(auth,player,now));
        assert!(!h.current(auth,volume,now));
        let later=now+Duration::from_secs(10);
        assert!(h.record(auth,auth,later,3));
        assert!(h.remaining(auth,now+Duration::from_secs(3600)).is_some());
        let release=now+Duration::from_secs(3601);
        assert!(h.permit(auth,release).is_ok());
        assert!(!h.current(auth,player,release));
        assert!(!h.observation_current(auth,Some(now),release));
        assert!(h.observation_current(auth,Some(release),release));
    }
    #[test]
    fn unauthorized_late_receipt_neither_erases_nor_poison_new_account(){
        let now=Instant::now();
        let mut h=RateHold::new();
        assert!(h.record(2,2,now,500));
        assert!(!h.record(3,2,now,5000));
        let new=h.permit(3,now).unwrap();
        assert!(h.current(3,new,now));
        assert!(h.record(3,3,now,7));
        h.clear();
        assert!(h.permit(4,now).is_ok());
        assert!(!h.current(4,new,now));
    }
    #[test]
    fn overflow_and_missing_fresh_observation_fail_closed(){
        let now=Instant::now();
        let mut h=RateHold::new();
        assert!(h.record(1,1,now,i64::MAX));
        assert!(h.remaining(1,now+Duration::from_secs(86_400)).is_some());
        assert!(!h.observation_current(1,Some(now+Duration::from_secs(1)),now+Duration::from_secs(2)));
        h.clear();
        assert!(h.record(1,1,now,1));
        assert!(!h.observation_current(1,None,now+Duration::from_secs(10)));
    }
}
