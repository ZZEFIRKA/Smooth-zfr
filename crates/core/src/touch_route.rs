//! One coherent native or handled touch stream per active contact group.
//! No pointer action is inferred from coordinates or a later reused pointer ID.
use std::collections::BTreeMap;
pub type Key=(isize,u32);
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Route{Native,Direct}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Ticket{pub key:Key,pub serial:u64}
#[derive(Clone,Copy)]
struct Contact{route:Route,down:bool,ended:bool}
#[derive(Default)]
pub struct Routes{on:bool,next:u64,contacts:BTreeMap<Key,Contact>,active:Option<Ticket>,complete:Option<Ticket>,last_direct:Option<isize>}
impl Routes{
    pub fn enabled(&self)->bool{self.on}
    pub fn configure(&mut self,on:bool)->Option<Ticket>{
        if self.on==on{return None;}
        self.on=on;self.retire()
    }
    pub fn retire(&mut self)->Option<Ticket>{self.complete=None;self.active.take()}
    pub fn route(&mut self,key:Key,allow_new:bool)->Route{
        if let Some(c)=self.contacts.get(&key){return c.route;}
        let route=self.contacts.values().find(|c|!c.ended).map_or(if self.on&&allow_new{Route::Direct}else{Route::Native},|c|c.route);
        if route==Route::Direct{self.last_direct=Some(key.0);}else{self.last_direct=None;}
        if self.contacts.len()>=64{self.contacts.retain(|_,c|!c.ended);}
        if self.contacts.len()<64{self.contacts.insert(key,Contact{route,down:false,ended:false});}
        route
    }
    pub fn down(&mut self,key:Key,primary:bool)->(Route,Option<Ticket>,Option<Ticket>){
        if self.contacts.get(&key).is_some_and(|c|c.ended){self.contacts.remove(&key);}
        let route=self.route(key,true);
        if route==Route::Native{if let Some(c)=self.contacts.get_mut(&key){c.down=true;}return(route,None,None);}
        let fresh=self.contacts.get(&key).is_some_and(|c|!c.down);
        if let Some(c)=self.contacts.get_mut(&key){c.down=true;}
        let only=self.contacts.values().filter(|c|c.down&&!c.ended).count()==1;
        let lost=self.retire();
        if self.on&&fresh&&only&&primary&&lost.is_none(){
            if let Some(serial)=self.next.checked_add(1){self.next=serial;let t=Ticket{key,serial};self.active=Some(t);return(route,lost,Some(t));}
        }
        (route,lost,None)
    }
    pub fn move_ticket(&self,key:Key)->Option<Ticket>{self.active.filter(|t|t.key==key&&self.on)}
    /// Terminal pointer notification consumes the original route, never
    /// changes from handled to DefWindowProc or vice versa mid-contact.
    pub fn end(&mut self,key:Key,up:bool,forget:bool)->(Option<Route>,Option<(Ticket,bool)>){
        let route=self.contacts.get(&key).map(|c|c.route);
        if let Some(c)=self.contacts.get_mut(&key){c.down=false;c.ended=true;}
        if forget{self.contacts.remove(&key);}
        let ended=self.active.filter(|t|t.key==key).map(|t|{
            self.active=None;let completed=up&&self.on;
            if completed{self.complete=Some(t);}else{self.complete=None;}
            (t,completed)
        });
        (route,ended)
    }
    pub fn live(&self,ticket:Ticket)->bool{self.on&&self.active==Some(ticket)}
    pub fn completed(&self,ticket:Ticket)->bool{self.on&&self.complete==Some(ticket)}
    pub fn forget_window(&mut self,input:isize)->Option<Ticket>{
        self.contacts.retain(|k,_|k.0!=input);
        if self.last_direct==Some(input){self.last_direct=None;}
        if self.complete.is_some_and(|t|t.key.0==input){self.complete=None;}
        if self.active.is_some_and(|t|t.key.0==input){self.active.take()}else{None}
    }
    /// Only known handled touch promotion, never ordinary mouse or a
    /// native-route contact that began before the experimental opt-in.
    pub fn direct_mouse_promotion(&self,input:isize)->bool{
        !self.contacts.values().any(|c|c.route==Route::Native&&!c.ended)
            &&(self.contacts.iter().any(|(k,c)|k.0==input&&c.route==Route::Direct&&!c.ended)
                ||self.on&&self.last_direct==Some(input))
    }
}
/// A synchronous touch tap started with no native mouse capture. Its
/// cleanup may release only the actual original input, not a new owner.
pub fn can_finish_tap(origin:isize,capture:isize)->bool{origin!=0&&(capture==0||capture==origin)}
pub fn owns_tap_capture(origin:isize,capture:isize)->bool{origin!=0&&origin==capture}
/// A native keyboard subscription is scoped to the particular editor and
/// activation, not just to a possibly reused input HWND.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct EditorLease<E>{pub input:isize,pub token:u64,pub editor:E}
impl<E:Copy+Eq> EditorLease<E>{
    pub fn current(self,foreground:isize,editor:Option<E>,eligible:bool)->bool{
        self.input!=0&&self.token!=0&&eligible&&self.input==foreground&&editor==Some(self.editor)
    }
    pub fn callback(self,input:isize,token:u64)->bool{self.input==input&&self.token!=0&&self.token==token}
}
/// Retain the already-proved editor lease while a reported docked
/// keyboard leaves too little room to render its panel. Only one exact
/// hide request may be submitted per subscription, never a polling loop.
#[derive(Default)]
pub struct KeyboardRoom{blocked:bool,hide_requested:bool}
impl KeyboardRoom{
    pub fn report(&mut self,blocked:bool){self.blocked=blocked;}
    pub fn scope(&self,topology_current:bool,actual_editor:bool,docked:bool,docked_blocked:bool,same_logical_panel:bool)->bool{
        topology_current&&if self.blocked&&docked_blocked{docked&&same_logical_panel}
        else{actual_editor||(self.hide_requested&&docked&&same_logical_panel)}
    }
    pub fn take_hide_request(&mut self,exact_current:bool)->bool{
        if !self.blocked||self.hide_requested||!exact_current{return false;}
        self.hide_requested=true;true
    }
    pub fn hide_requested(&self)->bool{self.hide_requested}
    /// The logical lease may outlive room restoration while the actual
    /// editor is still uncomposed. It does not grant editor commands.
    pub fn commands_awaiting_editor(&self,same_logical_editor:bool,actual_editor:bool)->bool{
        self.hide_requested&&same_logical_editor&&!actual_editor
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn one_shot_cleanup_releases_origin_even_when_grab_is_empty_but_not_foreign(){
        let origin=12;assert!(can_finish_tap(origin,0));assert!(!owns_tap_capture(origin,0));
        // A rejected exact field may own capture while Grab is None.
        assert!(can_finish_tap(origin,origin));assert!(owns_tap_capture(origin,origin));
        assert!(!can_finish_tap(origin,99));assert!(!owns_tap_capture(origin,99));
        assert!(!can_finish_tap(0,0));assert!(!owns_tap_capture(0,0));
    }
    #[test]
    fn keyboard_lease_never_survives_editor_focus_or_subscription_replacement(){
        let old=EditorLease{input:4,token:6,editor:1};
        assert!(old.current(4,Some(1),true));assert!(old.callback(4,6));
        assert!(!old.current(5,Some(1),true));assert!(!old.current(4,Some(2),true));
        assert!(!old.current(4,None,true));assert!(!old.current(4,Some(1),false));
        let next=EditorLease{token:7,..old};assert!(!next.callback(4,6));assert!(next.callback(4,7));
    }
    #[test]
    fn constrained_keyboard_retains_only_exact_panel_and_requests_hide_once(){
        let mut room=KeyboardRoom::default();
        assert!(room.scope(true,true,false,false,false));
        assert!(!room.scope(true,false,true,true,true)); // no prior exact rendered editor
        assert!(!room.take_hide_request(true));room.report(true);
        // A confirmed tiny Showing event intentionally retires the rendered map.
        assert!(room.scope(true,false,true,true,true));
        assert!(!room.scope(false,false,true,true,true)); // topology epoch retired
        assert!(!room.scope(true,true,true,true,false)); // another logical editor
        assert!(!room.scope(true,false,false,false,true)); // not docked
        assert!(!room.take_hide_request(false));assert!(room.take_hide_request(true));assert!(room.hide_requested());
        // A denied or failed native call never unclips or submits again.
        assert!(!room.take_hide_request(true));
        assert!(room.scope(true,false,true,true,true)); // wait for exact Hiding
        room.report(false);
        assert!(room.scope(true,false,true,false,true)); // remaining docked, next rendered frame not ready
        assert!(!room.scope(true,false,false,false,true));
        assert!(room.commands_awaiting_editor(true,false)); // no Enter/IME before actual frame
        assert!(!room.commands_awaiting_editor(true,true)); // same actual field restored
        assert!(!room.commands_awaiting_editor(false,false)); // different panel/screen/editor
        assert!(!KeyboardRoom::default().commands_awaiting_editor(true,false)); // normal/default input
        room.report(true);assert!(!room.take_hide_request(true));
        assert!(room.scope(true,false,true,true,true));
    }
    #[test]
    fn native_hiding_does_not_release_same_batch_invisible_editor_commands(){
        let mut room=KeyboardRoom::default();room.report(true);assert!(room.take_hide_request(true));
        let old=EditorLease{input:4,token:6,editor:1};
        let mut native=Some((old,room));
        let recovery=native.take().unwrap(); // accepted exact Hiding detaches native callback
        assert!(native.is_none());
        let waiting=|input,field,front|recovery.1.commands_awaiting_editor(recovery.0.current(input,field,true),front);
        assert!(waiting(4,Some(1),false)); // queued Enter/IME before actual paint
        assert!(!waiting(4,Some(1),true)); // actual editor has returned
        assert!(!waiting(5,Some(1),false)); // unrelated HWND/field
        assert!(!waiting(4,Some(2),false));
    }
    #[test]
    fn mode_is_fixed_for_the_contact_and_concurrent_group(){
        let mut r=Routes::default();assert_eq!(r.down((1,1),true).0,Route::Native);
        r.configure(true);assert_eq!(r.down((1,2),false).0,Route::Native);assert!(!r.direct_mouse_promotion(1));
        r.end((1,1),true,true);r.end((1,2),true,true);
        let (_,_,t)=r.down((1,3),true);let t=t.unwrap();assert!(r.live(t));
        assert_eq!(r.configure(false),Some(t));assert!(!r.live(t));assert!(r.direct_mouse_promotion(1));
        assert_eq!(r.down((1,4),false).0,Route::Direct);assert!(!r.completed(t));
        assert_eq!(r.end((1,3),true,false).0,Some(Route::Direct));r.end((1,4),true,true);
        assert!(!r.direct_mouse_promotion(1));assert_eq!(r.down((1,5),true).0,Route::Native);
    }
    #[test]
    fn multi_touch_cancels_primary_and_does_not_transfer_actions(){
        let mut r=Routes::default();r.configure(true);let t=r.down((1,1),true).2.unwrap();
        let (mode,lost,next)=r.down((1,2),false);assert_eq!(mode,Route::Direct);assert_eq!(lost,Some(t));assert!(next.is_none());
        assert!(r.move_ticket((1,1)).is_none());assert!(r.end((1,1),true,true).1.is_none());
        assert!(r.end((1,2),true,true).1.is_none());let later=r.down((1,3),true).2.unwrap();assert_ne!(t,later);
    }
    #[test]
    fn only_a_proved_up_completes_the_exact_latest_ticket(){
        let mut r=Routes::default();r.configure(true);let t=r.down((1,1),true).2.unwrap();
        assert_eq!(r.end((1,1),false,false).1,Some((t,false)));assert!(!r.completed(t));
        let later=r.down((1,1),true).2.unwrap();assert_ne!(t,later);assert_eq!(r.end((1,1),true,false).1,Some((later,true)));
        assert!(r.completed(later));assert!(!r.completed(t));let new=r.down((2,2),true).2.unwrap();
        assert!(!r.completed(later));assert!(r.live(new));assert_eq!(r.forget_window(2),Some(new));assert!(!r.live(new));
    }
    #[test]
    fn duplicate_down_cancel_and_destroy_never_complete_an_old_contact(){
        let mut r=Routes::default();r.configure(true);let t=r.down((9,7),true).2.unwrap();
        assert_eq!(r.down((9,7),true),(Route::Direct,Some(t),None));
        assert!(r.end((9,7),true,false).1.is_none());assert!(!r.completed(t));
        let later=r.down((9,7),true).2.unwrap();assert_ne!(later,t);
        assert_eq!(r.forget_window(9),Some(later));assert!(r.end((9,7),true,true).1.is_none());
        assert!(!r.live(later));assert!(!r.completed(later));
    }
    #[test]
    fn unknown_move_stays_native_until_a_fresh_unmixed_down(){
        let mut r=Routes::default();r.configure(true);assert_eq!(r.route((1,1),false),Route::Native);
        assert_eq!(r.down((1,1),true).0,Route::Native);r.end((1,1),true,true);
        assert_eq!(r.route((1,2),true),Route::Direct);assert!(r.down((1,2),true).2.is_some());
    }
}
