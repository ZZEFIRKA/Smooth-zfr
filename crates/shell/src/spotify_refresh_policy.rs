//! One exact priority read, one lower-rate full library refresh. No provider
//! identity, network, mutation, or persisted preference lives in this model.
use std::time::{Duration,Instant};
pub const PLAYER_MS:u64=12_000;
const LIBRARY_INTERVAL:Duration=Duration::from_secs(48);
const COLD_RETRY:Duration=Duration::from_secs(24);
#[derive(Default)]
pub struct Cadence{last_library:Option<Instant>}
impl Cadence{
    pub fn reset(&mut self){self.last_library=None;}
    pub fn mark_library(&mut self,now:Instant){self.last_library=Some(now);}
    pub fn library_due(&mut self,now:Instant,visible_music:bool,ready:bool)->bool{
        let interval=if ready{LIBRARY_INTERVAL}else{COLD_RETRY};
        if !visible_music||self.last_library.is_some_and(|last|now.saturating_duration_since(last)<interval){return false;}
        self.mark_library(now);true
    }
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct PlayerDemand<Auth>{pub view:u64,pub auth:Auth}
/// Give an incomplete collection exactly one longer cold bootstrap per
/// still-current provider/view, always with the usual initial player GET.
/// An already in-flight HTTP call is not cancelable, but no new page begins
/// outside this bounded scheduling window. User commands are not delayed by
/// this allowance and a retired view/account cannot inherit it.
const COLD_BUDGET:Duration=Duration::from_secs(45);
pub struct Bootstrap<Auth>{attempted:Option<PlayerDemand<Auth>>}
impl<Auth:Copy+Eq> Bootstrap<Auth>{
    pub const fn new()->Self{Self{attempted:None}}
    pub fn begin(&mut self,scope:Option<PlayerDemand<Auth>>,cold_automatic:bool,now:Instant)->Option<Instant>{
        let scope=scope?;
        if !cold_automatic||self.attempted==Some(scope){return None;}
        self.attempted=Some(scope);Some(now+COLD_BUDGET)
    }
}
/// A pending actual player read preempts only automatic library work of the
/// very same provider/account/view. Explicit navigation and the priority read
/// itself retain their existing current-source proof.
pub fn yield_library<Auth:Copy+Eq>(automatic:bool,player:bool,current:Option<PlayerDemand<Auth>>,pending:Option<PlayerDemand<Auth>>)->bool{
    automatic&&!player&&current.is_some()&&current==pending
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn full_library_is_not_a_second_poll_on_every_player_tick(){
        let t=Instant::now();let mut c=Cadence::default();c.mark_library(t);
        for elapsed in [0,12,24,36]{assert!(!c.library_due(t+Duration::from_secs(elapsed),true,true));}
        assert!(!c.library_due(t+Duration::from_secs(48),false,true));
        assert!(c.library_due(t+Duration::from_secs(48),true,true));assert!(!c.library_due(t+Duration::from_secs(48),true,true));
        c.reset();assert!(c.library_due(t+Duration::from_secs(50),true,true));
        // Preempted first-time collection remains eligible to retry after
        // at least one dedicated player tick, without a tight retry loop.
        let mut cold=Cadence::default();cold.mark_library(t);
        assert!(!cold.library_due(t+Duration::from_secs(12),true,false));
        assert!(cold.library_due(t+Duration::from_secs(24),true,false));
        assert!(!cold.library_due(t+Duration::from_secs(36),true,false));
    }
    #[test]
    fn cold_collection_gets_one_bounded_progress_opportunity_despite_recurring_player_ticks(){
        let t=Instant::now();let a=PlayerDemand{view:3,auth:11};let b=PlayerDemand{view:4,auth:11};
        let mut boot=Bootstrap::new();let end=boot.begin(Some(a),true,t).unwrap();
        for elapsed in [12,24,36]{assert!(t+Duration::from_secs(elapsed)<end);assert!(boot.begin(Some(a),true,t+Duration::from_secs(elapsed)).is_none());}
        assert_eq!(end,t+Duration::from_secs(45));
        assert!(boot.begin(Some(a),true,end).is_none()); // later periodic reads can yield
        assert!(boot.begin(Some(b),false,end).is_none());
        assert_eq!(boot.begin(Some(b),true,end),Some(end+Duration::from_secs(45)));
    }
    #[test]
    fn exact_scheduled_player_yields_only_automatic_same_scope_library_work(){
        let a=PlayerDemand{view:3,auth:11};let b=PlayerDemand{view:4,auth:11};let c=PlayerDemand{view:3,auth:12};
        assert!(yield_library(true,false,Some(a),Some(a)));
        assert!(!yield_library(true,true,Some(a),Some(a)));
        assert!(!yield_library(false,false,Some(a),Some(a)));
        assert!(!yield_library(true,false,Some(a),Some(b)));assert!(!yield_library(true,false,Some(a),Some(c)));
        assert!(!yield_library(true,false,Some(a),None));assert!(!yield_library(true,false,None,Some(a)));
    }
}
