//! Medium UI only. A fixed local action and exact configured chord are the
//! entire payload; nothing is encoded in the elevated helper protocol.
use smooth_core::custom_shortcuts::{Action,Chord,Map};
use std::sync::{Mutex,atomic::{AtomicBool,Ordering::SeqCst}};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct CustomEvent{
    pub action:Action,pub chord:Chord,generation:u64,
    pub(super) hwnd:isize,pub(super) pid:u32,pub(super) at:u32,
}
#[derive(Clone,Copy)]
struct Published{map:Map,generation:u64}
impl Published{
    fn replace(&mut self,map:Map){
        if self.map==map{return;}
        if let Some(generation)=self.generation.checked_add(1){*self=Self{map,generation};}
        else{self.map=Map::EMPTY;}
    }
    fn permits(self,event:CustomEvent)->bool{
        self.generation==event.generation&&self.map.get(event.action)==Some(event.chord)
    }
}
static POLICY:Mutex<Published>=Mutex::new(Published{map:Map::EMPTY,generation:0});
pub(super) static HELD:AtomicBool=AtomicBool::new(false);

/// One exact publication, not independently changing modifier/action bits.
/// The low-level hook tries its short read; contention means native input.
pub fn configure_custom(map:Map){
    let Ok(mut p)=POLICY.lock()else{return;};
    p.replace(map); // no wrap/ABA
}
pub(super) fn candidate(chord:Chord,at:u32,origin:impl FnOnce()->Option<(isize,u32)>)->Option<CustomEvent>{
    let p=*POLICY.try_lock().ok()?;
    let action=p.map.action(chord)?;
    let (hwnd,pid)=origin()?;
    let event=CustomEvent{action,chord,generation:p.generation,hwnd,pid,at};
    current(event).then_some(event)
}
pub(super) fn current(event:CustomEvent)->bool{
    POLICY.try_lock().is_ok_and(|p|p.permits(event))
}
pub(super) fn set_held(held:bool){HELD.store(held,SeqCst);}
pub(super) fn held()->bool{HELD.load(SeqCst)}


#[test]
fn old_publication_never_uses_new_map_and_helper_does_not_authorize_custom_input(){
    use smooth_core::custom_shortcuts::Bindings;
    let mut b=Bindings::default();b.set(Action::Quick,"Ctrl+Shift+K").unwrap();
    let map=b.effective(|_|true);
    let mut p=Published{map:Map::EMPTY,generation:0};p.replace(map);
    let event=CustomEvent{action:Action::Quick,chord:map.get(Action::Quick).unwrap(),
        generation:p.generation,hwnd:10,pid:20,at:1};
    assert!(p.permits(event));p.replace(map);assert!(p.permits(event));
    p.replace(Map::EMPTY);p.replace(map);assert!(!p.permits(event));
    let helper=crate::elevated_input::Policy{win:true,alone:false,clips:true,notifications:true,sound:true,sound_g:false};
    assert!(!helper.allows(crate::keys::Key::Custom(event)));
}
