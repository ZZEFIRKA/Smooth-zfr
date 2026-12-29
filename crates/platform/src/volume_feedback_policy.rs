//! Optional system-volume cue authority; no audio or Windows APIs here.
use std::sync::atomic::{AtomicU64,Ordering::SeqCst};
use std::time::{Duration,Instant};
const DEADLINE:Duration=Duration::from_millis(450);
const MIN_INTERVAL:Duration=Duration::from_millis(350);

#[derive(Default)]
pub(super) struct Policy(AtomicU64);
impl Policy {
    pub const fn new()->Self{Self(AtomicU64::new(0))}
    pub fn configure(&self,on:bool){
        let _=self.0.fetch_update(SeqCst,SeqCst,|old|{
            if old==u64::MAX||old&1==u64::from(on){None}
            else{Some((old&!1).checked_add(2).map(|rev|rev|u64::from(on)).unwrap_or(u64::MAX))}
        });
    }
    pub fn token(&self)->Option<u64>{let t=self.0.load(SeqCst);(t!=u64::MAX&&t&1==1).then_some(t)}
    pub fn current(&self,t:u64)->bool{self.token()==Some(t)}
}
pub(super) fn fresh(sent:Instant,now:Instant)->bool{now.checked_duration_since(sent).is_some_and(|age|age<DEADLINE)}
pub(super) fn fresh_tick(sent:u32,now:u32)->bool{now.wrapping_sub(sent)<DEADLINE.as_millis() as u32}
pub(super) fn due(last:Option<Instant>,now:Instant)->bool{
    last.is_none_or(|t|now.checked_duration_since(t).is_some_and(|elapsed|elapsed>=MIN_INTERVAL))
}
pub(super) fn same_epoch(captured:u64,current:u64)->bool{captured!=u64::MAX&&captured==current}
pub(super) fn same_endpoint(expected:&str,console:Option<&str>,multimedia:Option<&str>)->bool{
    !expected.is_empty()&&console==Some(expected)&&multimedia==Some(expected)
}
/// The optional cue worker may only use the original accepted readback,
/// not a later unrelated change that happens to be near the request.
pub(super) fn readback_unchanged(original:f32,actual:Option<f32>)->bool{
    original.is_finite()&&actual.is_some_and(|v|v.is_finite()&&(original-v).abs()<=0.0001)
}
/// A successful setter alone is not evidence that the hardware changed.
/// Require the actual finite unmuted scalar to have moved toward, and near,
/// the requested value. Large hardware rounding or ambiguous reads stay silent.
pub(super) fn changed(before:Option<f32>,requested:f32,after:Option<f32>,muted:Option<bool>,accepted:bool)->bool{
    let (Some(before),Some(after))=(before,after)else{return false;};
    accepted&&muted==Some(false)&&[before,requested,after].into_iter().all(|v|v.is_finite()&&(0.0..=1.0).contains(&v))
        &&after>0.001&&(after-before).abs()>0.0001&&(requested-before).abs()>0.0001
        &&(after-before).signum()==(requested-before).signum()&&(after-requested).abs()<=0.01
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn revocation_and_reenable_never_adopt_an_old_cue(){
        let p=Policy::new();assert!(p.token().is_none());p.configure(true);let a=p.token().unwrap();
        p.configure(true);assert!(p.current(a));p.configure(false);assert!(!p.current(a));
        p.configure(true);assert_ne!(p.token(),Some(a));assert!(!p.current(a));
    }
    #[test]
    fn only_a_real_unmuted_change_can_chime(){
        assert!(changed(Some(0.3),0.4,Some(0.405),Some(false),true));
        assert!(changed(Some(0.4),0.3,Some(0.3),Some(false),true));
        for (before,wanted,actual,muted,accepted) in [
            (Some(0.3),0.4,Some(0.3),Some(false),true),(Some(0.3),0.4,Some(0.2),Some(false),true),
            (Some(0.3),0.4,Some(0.5),Some(false),true),(Some(0.3),0.4,Some(0.4),Some(true),true),
            (Some(0.3),0.0,Some(0.0),Some(false),true),(Some(0.3),0.4,Some(0.4),None,true),
            (None,0.4,Some(0.4),Some(false),true),(Some(0.3),0.4,None,Some(false),true),
            (Some(0.3),0.4,Some(0.4),Some(false),false),(Some(f32::NAN),0.4,Some(0.4),Some(false),true),
            (Some(0.3),f32::INFINITY,Some(0.4),Some(false),true),(Some(1.0),1.0,Some(1.0),Some(false),true),
        ]{assert!(!changed(before,wanted,actual,muted,accepted));}
    }
    #[test]
    fn only_same_known_default_roles_and_current_generation_can_cue(){
        assert!(same_endpoint("speaker",Some("speaker"),Some("speaker")));
        assert!(!same_endpoint("speaker",Some("headset"),Some("speaker")));
        assert!(!same_endpoint("speaker",Some("speaker"),None));
        assert!(!same_endpoint("",Some(""),Some("")));
        assert!(same_epoch(4,4));assert!(!same_epoch(4,5));
        assert!(!same_epoch(u64::MAX,u64::MAX));
    }
    #[test]
    fn a_later_unrelated_volume_change_cannot_authorize_the_old_cue(){
        assert!(readback_unchanged(0.4,Some(0.4)));
        assert!(!readback_unchanged(0.4,Some(0.401)));
        assert!(!readback_unchanged(0.4,None));
        assert!(!readback_unchanged(0.4,Some(f32::NAN)));
    }
    #[test]
    fn delayed_and_held_events_have_no_replay_or_sound_storm(){
        let now=Instant::now();assert!(fresh(now,now));assert!(!fresh(now,now+DEADLINE));
        assert!(!fresh(now+Duration::from_millis(1),now));assert!(due(None,now));
        assert!(fresh_tick(u32::MAX-5,10));assert!(!fresh_tick(500,499));assert!(!fresh_tick(100,550));
        assert!(!due(Some(now),now+MIN_INTERVAL-Duration::from_millis(1)));assert!(due(Some(now),now+MIN_INTERVAL));
    }
}
