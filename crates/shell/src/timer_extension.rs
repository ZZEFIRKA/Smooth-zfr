//! An extension is a deliberate action on one current, process-local
//! countdown. It cannot create a timer or alter its paused/focus phase.
use std::time::{Duration,Instant};
const EXTRA:u64=300;
const MAX:i64=24*60*60;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Countdown {
    pub total:i64,
    pub ends:Instant,
    pub paused:Option<Duration>,
    pub focus:bool,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Extension {
    revision:u64,
    timer:Countdown,
}
impl Countdown {
    pub fn target(self,revision:u64,now:Instant)->Option<Extension>{
        if !(1..=MAX-EXTRA as i64).contains(&self.total){return None;}
        let remaining=self.paused.unwrap_or_else(||self.ends.saturating_duration_since(now));
        if remaining.is_zero()||remaining>Duration::from_secs(self.total as u64){return None;}
        if self.paused.is_none(){self.ends.checked_add(Duration::from_secs(EXTRA))?;}
        else{remaining.checked_add(Duration::from_secs(EXTRA))?;}
        Some(Extension{revision,timer:self})
    }
    pub fn extended(self,revision:u64,receipt:Extension,now:Instant)->Option<Self>{
        if self.target(revision,now)!=Some(receipt){return None;}
        let mut next=self;
        let extra=Duration::from_secs(EXTRA);
        next.total=self.total.checked_add(EXTRA as i64)?;
        if let Some(value)=self.paused{next.paused=Some(value.checked_add(extra)?);}
        else{next.ends=self.ends.checked_add(extra)?;}
        Some(next)
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn timer(now:Instant)->Countdown{Countdown{total:900,ends:now+Duration::from_secs(700),paused:None,focus:true}}
    #[test]
    fn extend_existing_running_countdown_only_once_without_restarting_it(){
        let now=Instant::now();
        let old=timer(now);
        let receipt=old.target(3,now).unwrap();
        let next=old.extended(3,receipt,now+Duration::from_secs(10)).unwrap();
        assert_eq!(next.total,1200);
        assert_eq!(next.ends,old.ends+Duration::from_secs(300));
        assert!(next.focus&&next.paused.is_none());
        assert!(next.extended(4,receipt,now).is_none());
        assert!(old.extended(4,receipt,now).is_none()); // replacement or same geometry with new generation
        assert!(old.extended(3,receipt,old.ends).is_none());
    }
    #[test]
    fn paused_countdown_remains_paused_and_cannot_reuse_running_receipt(){
        let now=Instant::now();
        let old=timer(now);
        let running=old.target(2,now).unwrap();
        let paused=Countdown{paused:Some(Duration::from_secs(7)),..old};
        assert!(paused.extended(2,running,now).is_none());
        let target=paused.target(3,now).unwrap();
        let next=paused.extended(3,target,now+Duration::from_secs(1000)).unwrap();
        assert_eq!(next.paused,Some(Duration::from_secs(307)));
        assert_eq!(next.ends,paused.ends);
        assert!(next.focus);
    }
    #[test]
    fn expired_stopwatch_bad_remaining_or_over_bound_never_acquires_extension(){
        let now=Instant::now();
        let old=timer(now);
        for t in [Countdown{total:0,..old},Countdown{total:MAX-299,..old},
            Countdown{ends:now,..old},Countdown{paused:Some(Duration::ZERO),..old},
            Countdown{paused:Some(Duration::from_secs(901)),..old}]{
            assert!(t.target(1,now).is_none());
        }
        let last=Countdown{total:MAX-300,..old};
        let next=last.extended(2,last.target(2,now).unwrap(),now).unwrap();
        assert_eq!(next.total,MAX);
        assert!(next.target(3,now).is_none());
    }
}
