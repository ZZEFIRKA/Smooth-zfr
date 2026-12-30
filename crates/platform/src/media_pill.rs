//! A visual-only hover may lend one exact native media session a short,
//! revocable click receipt. It never grants a Spotify or a polling lease.
use std::{sync::atomic::{AtomicU64,Ordering::SeqCst},time::{Duration,Instant}};
static EPOCH:AtomicU64=AtomicU64::new(0);
pub fn retire()->u64{EPOCH.fetch_add(1,SeqCst).wrapping_add(1)}
pub fn current(epoch:u64)->bool{epoch!=0&&EPOCH.load(SeqCst)==epoch}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum PillButton{Prev,Play,Pause,Next}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct PillTicket{source:u64,epoch:u64,button:PillButton,issued:Instant}
impl PillTicket{
    pub fn new(source:u64,epoch:u64,button:PillButton)->Option<Self>{
        (source!=0&&current(epoch)).then_some(Self{source,epoch,button,issued:Instant::now()})
    }
    pub(super) fn button(self)->PillButton{self.button}
    pub(super) fn matches(self,source:u64)->bool{
        exact(self.source,source,self.epoch,EPOCH.load(SeqCst),self.issued,Instant::now())
    }
}
fn exact(expected:u64,source:u64,receipt:u64,epoch:u64,issued:Instant,now:Instant)->bool{
    expected!=0&&expected==source&&receipt!=0&&receipt==epoch
        &&now.checked_duration_since(issued).is_some_and(|age|age<=Duration::from_secs(2))
}

/// A command needs the selected live object, not the ordinary read-only
/// observer's first-row fallback. Unknown/current-not-in-list is not proof
/// that the old object is still selected; duplicates are equally ambiguous.
pub(super) fn strict_selection<T:Eq>(expected:&T,all:&[T],chosen:Option<&T>)->Option<bool>{
    let chosen=chosen?;
    if all.iter().filter(|v|*v==chosen).count()!=1{return None;}
    Some(chosen==expected)
}
/// An explicit source pick is a name only, not a native object receipt.
/// Resolve it only when every ID is known, the matching ID is unambiguous,
/// and the exact existing spelling matches the pick. Case variants cannot
/// lend an otherwise ambiguous provider control.
pub(super) fn unique_pick<'a,T>(all:&'a[T],picked:&str,mut id:impl FnMut(&T)->Option<String>)->Option<&'a T>{
    if picked.trim().is_empty(){return None;}
    let mut matched=None;
    for value in all{
        let source=id(value)?;
        if source.trim().is_empty(){return None;}
        if source.eq_ignore_ascii_case(picked){
            if matched.is_some()||source!=picked{return None;}
            matched=Some(value);
        }
    }
    matched
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Mode{Prev,Next,Play,Pause}
/// Only an actual explicit Play/Pause capability can honor the rendered
/// intention. A toggle-only player cannot lend another direction.
pub(super) fn mode(button:PillButton,playing:Option<bool>,prev:bool,next:bool,play:bool,pause:bool)->Option<Mode>{
    match (button,playing){
        (PillButton::Prev,Some(_)) if prev=>Some(Mode::Prev),
        (PillButton::Next,Some(_)) if next=>Some(Mode::Next),
        (PillButton::Play,Some(false)) if play=>Some(Mode::Play),
        (PillButton::Pause,Some(true)) if pause=>Some(Mode::Pause),
        _=>None,
    }
}
#[test]
fn old_hover_and_session_cannot_redirect_a_delayed_button(){
    let now=Instant::now();
    assert!(exact(2,2,7,7,now,now));
    assert!(!exact(2,3,7,7,now,now));
    assert!(!exact(2,2,7,8,now,now));
    assert!(!exact(2,2,7,7,now,now+Duration::from_secs(3)));
    assert!(!exact(2,2,0,0,now,now));
}
#[test]
fn pause_and_play_never_invert_an_old_rendered_phase(){
    use PillButton::*;
    let m=|button,phase|mode(button,phase,true,true,true,true);
    assert_eq!(m(Pause,Some(true)),Some(Mode::Pause));
    assert_eq!(m(Play,Some(false)),Some(Mode::Play));
    assert_eq!(m(Pause,Some(false)),None);
    assert_eq!(m(Play,Some(true)),None);
    assert_eq!(m(Next,None),None);
    assert_eq!(mode(Pause,Some(true),true,true,false,false),None);
    assert_eq!(mode(Pause,Some(false),true,true,false,false),None);
    assert_eq!(mode(Prev,Some(false),false,true,true,true),None);
}

#[test]
fn exact_selection_never_lends_the_observers_first_row_fallback(){
    let all=[1,2];
    assert_eq!(strict_selection(&1,&all,Some(&1)),Some(true));
    assert_eq!(strict_selection(&1,&all,Some(&2)),Some(false));
    // Native current C arrived after the session list, or the provider's
    // GetCurrentSession failed. Neither may fall back to the old first A.
    assert_eq!(strict_selection(&1,&all,Some(&3)),None);
    assert_eq!(strict_selection(&1,&all,None),None);
    assert_eq!(strict_selection(&1,&[1,1],Some(&1)),None);
    assert_eq!(strict_selection(&1,&[],Some(&1)),None);
    let id=|v:&i32|Some(match *v{1=>"exact",2=>"other",3=>"exact",4=>"Exact",_=>return None}.to_owned());
    assert_eq!(unique_pick(&all,"exact",id),Some(&1));
    assert_eq!(unique_pick(&all,"missing",id),None);
    assert_eq!(unique_pick(&[1,3],"exact",id),None);
    assert_eq!(unique_pick(&[1,4],"exact",id),None);
    assert_eq!(unique_pick(&[1,5],"exact",id),None);
    let replacement=[3];let picked=unique_pick(&replacement,"exact",id);
    assert_eq!(strict_selection(&1,&replacement,picked),Some(false));
}
