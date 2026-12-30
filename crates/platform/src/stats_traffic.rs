//! Pure rate calculation. Interface counters are comparable only within the
//! same observed interface lifetime and a recent monotonic sample interval.
use std::time::{Duration,Instant};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Interface {pub luid:u64,pub guid:u128}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Sample {pub interface:Interface,pub rx:u64,pub tx:u64}
#[derive(Default)]
pub(super) struct Counter {previous:Option<(Sample,Instant)>}
impl Counter {
    pub fn observe(&mut self,sample:Option<Sample>,now:Instant)->Option<(f64,f64)>{
        // Never turn a failed read into counters of zero. An invalid identity
        // similarly cannot become a baseline for a later observation.
        let Some(sample)=sample.filter(|s|s.interface.luid!=0&&s.interface.guid!=0) else{self.previous=None;return None;};
        let previous=self.previous.replace((sample,now));
        let (old,at)=previous?;
        if old.interface!=sample.interface{return None;}
        let elapsed=now.checked_duration_since(at)?;
        if elapsed<Duration::from_millis(100)||elapsed>Duration::from_secs(5){return None;}
        // A rollback of either counter invalidates the interval for both
        // directions, rather than mixing one epoch with another.
        let rx=sample.rx.checked_sub(old.rx)?;
        let tx=sample.tx.checked_sub(old.tx)?;
        let seconds=elapsed.as_secs_f64();
        Some((rx as f64/seconds,tx as f64/seconds))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample(luid:u64,guid:u128,rx:u64,tx:u64)->Sample{Sample{interface:Interface{luid,guid},rx,tx}}
    #[test]
    fn adjacent_same_interface_counts_including_known_idle(){
        let mut c=Counter::default();let t=Instant::now();
        assert_eq!(c.observe(Some(sample(1,10,100,100)),t),None);
        assert_eq!(c.observe(Some(sample(1,10,300,140)),t+Duration::from_secs(2)),Some((100.0,20.0)));
        assert_eq!(c.observe(Some(sample(1,10,300,140)),t+Duration::from_secs(4)),Some((0.0,0.0)));
    }
    #[test]
    fn vpn_route_switch_and_luid_reuse_rebase_instead_of_spike(){
        let mut c=Counter::default();let t=Instant::now();
        assert_eq!(c.observe(Some(sample(1,10,100,100)),t),None);
        assert_eq!(c.observe(Some(sample(2,20,9_000_000_000,800)),t+Duration::from_secs(1)),None);
        assert_eq!(c.observe(Some(sample(2,20,9_000_000_100,825)),t+Duration::from_secs(2)),Some((100.0,25.0)));
        assert_eq!(c.observe(Some(sample(2,21,20_000_000_000,20_000)),t+Duration::from_secs(3)),None);
        assert_eq!(c.observe(Some(sample(2,21,20_000_000_060,20_050)),t+Duration::from_secs(4)),Some((60.0,50.0)));
    }
    #[test]
    fn missing_and_invalid_identity_never_reappear_as_zero(){
        let t=Instant::now();let mut c=Counter::default();
        c.observe(Some(sample(1,10,100,100)),t);
        for (i,bad) in [None,Some(sample(0,10,0,0)),Some(sample(1,0,0,0))].into_iter().enumerate(){
            let at=t+Duration::from_secs(2*i as u64+1);
            assert_eq!(c.observe(bad,at),None);
            assert_eq!(c.observe(Some(sample(1,10,99_000,98_000)),at+Duration::from_secs(1)),None);
        }
        assert_eq!(c.observe(Some(sample(1,10,99_000,98_000)),t+Duration::from_secs(7)),Some((0.0,0.0)));
    }
    #[test]
    fn both_directions_reset_on_either_counter_rollback(){
        let t=Instant::now();
        for reset in [sample(1,10,2,20_000),sample(1,10,20_000,2)]{
            let mut c=Counter::default();c.observe(Some(sample(1,10,500,500)),t);
            assert_eq!(c.observe(Some(reset),t+Duration::from_secs(1)),None);
            assert_eq!(c.observe(Some(sample(1,10,reset.rx+50,reset.tx+100)),t+Duration::from_secs(2)),Some((50.0,100.0)));
        }
    }
    #[test]
    fn gap_duplicate_or_regressing_time_rebases(){
        let t=Instant::now();let mut c=Counter::default();
        c.observe(Some(sample(1,10,100,100)),t);
        assert_eq!(c.observe(Some(sample(1,10,1000,1000)),t),None);
        assert_eq!(c.observe(Some(sample(1,10,5000,5000)),t+Duration::from_secs(10)),None);
        assert_eq!(c.observe(Some(sample(1,10,8000,8000)),t+Duration::from_secs(9)),None);
        assert_eq!(c.observe(Some(sample(1,10,8010,8020)),t+Duration::from_secs(10)),Some((10.0,20.0)));
    }
}
