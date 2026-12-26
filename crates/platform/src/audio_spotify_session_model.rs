//! Acquire only from verified audible Spotify. Retain the same local Windows
//! scalar through pause/mute/silence only while exact session observations remain
//! continuous. Never infer a new session or an active remote player from silence.
use std::time::{Duration, Instant};
const OBSERVATION_GAP:Duration=Duration::from_secs(4);
struct Bound<K>{key:K,ticket:u64,seen:Instant}
pub(super) struct Lease<K>{bound:Option<Bound<K>>,next:u64}
impl<K> Default for Lease<K>{fn default()->Self{Self{bound:None,next:0}}}
impl<K:Eq+Clone> Lease<K>{
    pub fn clear(&mut self){self.bound=None;}
    pub fn matches_key(&self,key:&K)->bool{self.bound.as_ref().is_some_and(|b|&b.key==key)}
    pub fn bound_key(&self,now:Instant)->Option<&K>{self.bound.as_ref().filter(|b|now.saturating_duration_since(b.seen)<=OBSERVATION_GAP).map(|b|&b.key)}
    pub fn ticket(&self)->Option<u64>{self.bound.as_ref().map(|b|b.ticket)}
    pub fn observe(&mut self,candidates:&[(K,bool,bool)],now:Instant)->Option<u64>{
        let [(key,audible,_)]=candidates else{self.clear();return None;};
        if let Some(b)=&mut self.bound{
            if &b.key==key&&now.saturating_duration_since(b.seen)<=OBSERVATION_GAP{
                b.seen=now;return Some(b.ticket);
            }
        }
        self.clear();
        // Fresh inactive, muted, or silent sessions are not proof of local
        // playback; a recently proved, continuously observed session is.
        if !*audible{return None;}
        self.next=self.next.checked_add(1)?;
        self.bound=Some(Bound{key:key.clone(),ticket:self.next,seen:now});
        Some(self.next)
    }
    pub fn authorize(&mut self,ticket:u64,candidates:&[(K,bool,bool)],now:Instant)->bool{
        let expected=self.bound.as_ref().is_some_and(|b|b.ticket==ticket&&matches!(candidates,[(candidate,_,_)] if &b.key==candidate)&&now.saturating_duration_since(b.seen)<=OBSERVATION_GAP);
        if !expected{
            if self.bound.as_ref().is_some_and(|b|b.ticket==ticket){self.clear();}
            return false;
        }
        self.observe(candidates,now)==Some(ticket)
    }
    pub fn confirmed_write(&mut self,ticket:u64,now:Instant){
        if let Some(b)=self.bound.as_mut().filter(|b|b.ticket==ticket){b.seen=now;}
    }
}
pub(super) fn scalar_percent(value: f32) -> Option<u8> {
    (value.is_finite() && (0.0..=1.0).contains(&value)).then(|| (value*100.0).round() as u8)
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum WriteError {Unavailable,Rejected,Readback}
/// Only the measured readback is returned. A successful set acknowledgment
/// cannot invent the requested level or claim that the mute bit changed.
pub fn write<R>(percent:u8,allowed:impl FnOnce()->bool,set:impl FnOnce(f32)->bool,read:impl FnOnce()->Option<R>)->Result<R,WriteError>{
    if percent>100||!allowed(){return Err(WriteError::Unavailable);}
    if !set(f32::from(percent)/100.0){return Err(WriteError::Rejected);}
    read().ok_or(WriteError::Readback)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Clone,Debug,PartialEq,Eq)]
    struct Key(u32,u64,&'static str,&'static str);
    fn key() -> Key { Key(42,100,"headphones","session-instance-A") }
    #[test] fn silence_is_not_local_proof_and_ambiguity_revokes() {
        let mut l=Lease::default(); let t=Instant::now(); let k=key();
        assert_eq!(l.observe(&[(k.clone(),false,false)],t),None);
        let id=l.observe(&[(k.clone(),true,false)],t).unwrap();
        assert!(!l.authorize(id,&[(k.clone(),true,false),(Key(43,101,"speaker","B"),false,false)],t));
        assert_eq!(l.observe(&[(k.clone(),false,false)],t),None);
        assert_ne!(l.observe(&[(k,true,false)],t),Some(id));
    }
    #[test] fn exact_identity_survives_continuous_pause_and_mute_but_not_gap() {
        let t=Instant::now();let mut l=Lease::default();let k=key();
        let id=l.observe(&[(k.clone(),true,false)],t).unwrap();
        for sec in [2,4,6,8,10] {
            assert_eq!(l.observe(&[(k.clone(),false,false)],t+Duration::from_secs(sec)),Some(id));
        }
        assert!(l.authorize(id,&[(k.clone(),false,true)],t+Duration::from_secs(12)));
        assert_eq!(l.bound_key(t+Duration::from_secs(16)),Some(&k));
        assert_eq!(l.bound_key(t+Duration::from_secs(17)),None);
        assert!(!l.authorize(id,&[(k.clone(),false,false)],t+Duration::from_secs(17)));
        assert_ne!(l.observe(&[(k,true,false)],t+Duration::from_secs(18)),Some(id));
    }
    #[test] fn pid_reuse_endpoint_instance_and_exit_do_not_retarget() {
        let t=Instant::now();
        for other in [Key(42,101,"headphones","session-instance-A"),Key(42,100,"speaker","session-instance-A"),Key(42,100,"headphones","B")] {
            let mut l=Lease::default(); let id=l.observe(&[(key(),true,false)],t).unwrap();
            assert!(!l.authorize(id,&[(other,true,false)],t));
            assert!(!l.authorize(id,&[(key(),true,false)],t));
        }
        let mut l=Lease::default();
        let id=l.observe(&[(key(),true,false)],t).unwrap();
        assert!(!l.authorize(id,&[],t));
        assert!(!l.authorize(id,&[(key(),true,false)],t));
    }
    #[test] fn reset_never_reissues_old_ticket() {
        let t=Instant::now(); let mut l=Lease::default();
        let id=l.observe(&[(key(),true,false)],t).unwrap(); l.clear();
        assert!(!l.authorize(id,&[(key(),true,false)],t));
        assert_ne!(l.observe(&[(key(),true,false)],t),Some(id));
    }
    #[test] fn measured_zero_can_be_raised_on_exact_continuous_session() {
        let t=Instant::now();let mut l=Lease::default();let k=key();
        assert_eq!(l.observe(&[(k.clone(),false,true)],t),None);
        let id=l.observe(&[(k.clone(),true,false)],t).unwrap();
        assert!(l.authorize(id,&[(k.clone(),true,false)],t));
        assert_eq!(write(0,||true,|level|level==0.0,||Some(0.0f32)).unwrap(),0.0);
        l.confirmed_write(id,t);
        for sec in [2,4,6,8,10]{assert_eq!(l.observe(&[(k.clone(),false,true)],t+Duration::from_secs(sec)),Some(id));}
        assert!(l.authorize(id,&[(k.clone(),false,true)],t+Duration::from_secs(11)));
        let readback=write(45,||true,|v|v==0.45,||Some(0.43f32)).unwrap();
        assert_eq!(scalar_percent(readback),Some(43));
        l.confirmed_write(id,t+Duration::from_secs(11));
        assert!(l.authorize(id,&[(k,false,false)],t+Duration::from_secs(12)));
    }
    #[test] fn continuously_observed_session_revokes_on_ambiguity_absence_or_expiry(){
        let t=Instant::now();let k=key();
        let armed=||{let mut l=Lease::default();let id=l.observe(&[(k.clone(),true,false)],t).unwrap();(l,id)};
        for candidates in [
            vec![],vec![(k.clone(),false,true),(Key(43,100,"speaker","B"),false,true)],
            vec![(Key(42,101,"headphones","session-instance-A"),false,true)],
            vec![(Key(42,100,"speaker","session-instance-A"),false,true)],
            vec![(Key(42,100,"headphones","session-instance-B"),false,true)]
        ]{
            let(mut l,id)=armed();
            assert!(!l.authorize(id,&candidates,t+Duration::from_secs(2)));
            assert!(!l.authorize(id,&[(k.clone(),false,true)],t+Duration::from_secs(3)));
        }
        let(mut l,id)=armed();
        assert!(!l.authorize(id,&[(k.clone(),true,false)],t+Duration::from_secs(5)));
        let(mut l,id)=armed();l.clear();assert!(!l.authorize(id,&[(k,false,true)],t+Duration::from_secs(2)));
    }
    #[test] fn setter_only_after_permission_and_returns_actual_readback() {
        use std::cell::Cell;
        let calls=Cell::new(0);
        assert_eq!(write(60,||false,|_|{calls.set(calls.get()+1);true},||Some(60)),Err(WriteError::Unavailable));
        assert_eq!(write(101,||true,|_|{calls.set(calls.get()+1);true},||Some(100)),Err(WriteError::Unavailable));
        assert_eq!(calls.get(),0);
        assert_eq!(write(60,||true,|level|{calls.set(calls.get()+1);assert_eq!(level,0.6);false},||panic!("rejected write cannot read back")),Err::<u8,_>(WriteError::Rejected));
        assert_eq!(write(60,||true,|_|true,||None::<u8>),Err(WriteError::Readback));
        assert_eq!(write(60,||true,|_|true,||Some((58,true))),Ok((58,true)));
        assert_eq!(calls.get(),1);
    }
    #[test] fn actual_scalar_is_validated_not_clipped() {
        assert_eq!(scalar_percent(0.3),Some(30)); assert_eq!(scalar_percent(0.756),Some(76));
        for x in [f32::NAN,f32::INFINITY,-0.1,1.01] { assert_eq!(scalar_percent(x),None); }
    }
}
