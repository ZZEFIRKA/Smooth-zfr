//! Immutable receipt for the additive grouped app-click chooser. No launch,
//! pin, enumeration, native calls or mutation of the taskbar projection.
#[derive(Clone,Copy,Debug,PartialEq,Eq,PartialOrd,Ord)]
pub(crate) struct Window {pub hwnd:isize,pub pid:u32,pub monitor:isize}
#[derive(Clone,Debug,PartialEq,Eq)]
pub(crate) struct Receipt {
    id:String,monitor:isize,revision:u64,display_epoch:u64,own_only:bool,pinned:bool,windows:Vec<Window>,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Decision {Legacy,List}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Popup {Open,Close}
pub(crate) fn list_popup(already_open:bool,soft:bool)->Popup{if already_open&&!soft{Popup::Close}else{Popup::Open}}
impl Receipt {
    /// Both the rendered task's membership and the exact filtered live-list
    /// snapshot must agree. Order of windows is not authority for opening a
    /// chooser; normal foreground changes must not change its group identity.
    pub(crate) fn new(id:&str,monitor:isize,revision:u64,display_epoch:u64,own_only:bool,pinned:bool,expected:&[isize],observed:impl IntoIterator<Item=Window>)->Option<Self>{
        if id.is_empty()||monitor==0||revision==0||revision==u64::MAX||display_epoch==u64::MAX{return None;}
        let mut windows:Vec<_>=observed.into_iter().collect();windows.sort_unstable();
        if windows.iter().any(|w|w.hwnd==0||w.pid==0||own_only&&w.monitor!=monitor)
            ||windows.windows(2).any(|w|w[0].hwnd==w[1].hwnd){return None;}
        let mut expected=expected.to_vec();expected.sort_unstable();
        if expected!=windows.iter().map(|w|w.hwnd).collect::<Vec<_>>()||expected.is_empty()&&!pinned{return None;}
        Some(Self{id:id.into(),monitor,revision,display_epoch,own_only,pinned,windows})
    }
    pub(crate) fn id(&self)->&str{&self.id}
    pub(crate) fn monitor(&self)->isize{self.monitor}
    pub(crate) fn windows(&self)->&[Window]{&self.windows}
    pub(crate) fn decision(&self)->Decision{if self.windows.len()>1{Decision::List}else{Decision::Legacy}}
}
#[cfg(test)]
mod tests {
    use super::*;
    fn win(hwnd:isize,pid:u32,monitor:isize)->Window{Window{hwnd,pid,monitor}}
    #[test]
    fn exact_membership_ignores_only_z_order_and_proves_local_windows(){
        let a=Receipt::new("app",1,7,9,true,false,&[11,22],[win(11,3,1),win(22,4,1)]).unwrap();
        let reordered=Receipt::new("app",1,7,9,true,false,&[22,11],[win(22,4,1),win(11,3,1)]).unwrap();
        assert_eq!(a,reordered);assert_eq!(a.decision(),Decision::List);
        assert!(Receipt::new("app",1,7,9,true,false,&[11,22],[win(11,3,1),win(22,4,2)]).is_none());
        assert!(Receipt::new("app",1,7,9,true,false,&[11,22],[win(11,3,1)]).is_none());
        assert!(Receipt::new("app",1,7,9,true,false,&[11,11],[win(11,3,1),win(11,4,1)]).is_none());
        assert!(Receipt::new("app",1,7,9,true,false,&[11,22],[win(11,0,1),win(22,4,1)]).is_none());
        assert_eq!(Receipt::new("app",1,7,9,false,false,&[11,22],[win(11,3,1),win(22,4,2)]).unwrap().decision(),Decision::List);
    }
    #[test]
    fn one_running_unpinned_window_and_idle_pin_keep_the_legacy_route(){
        assert_eq!(Receipt::new("running",1,7,9,true,false,&[11],[win(11,3,1)]).unwrap().decision(),Decision::Legacy);
        assert_eq!(Receipt::new("pin",1,7,9,true,true,&[],[]).unwrap().decision(),Decision::Legacy);
        assert!(Receipt::new("removed",1,7,9,true,false,&[],[]).is_none());
        assert!(Receipt::new("pin",0,7,9,true,true,&[],[]).is_none());
    }
    #[test]
    fn first_click_promotes_hover_second_explicit_click_closes(){
        assert_eq!(list_popup(false,false),Popup::Open);assert_eq!(list_popup(false,true),Popup::Open);
        assert_eq!(list_popup(true,true),Popup::Open);assert_eq!(list_popup(true,false),Popup::Close);
    }
    #[test]
    fn displayed_scope_pid_generation_and_pin_state_are_exact(){
        let make=|id:&str,monitor,revision,epoch,own,pinned,pid|Receipt::new(id,monitor,revision,epoch,own,pinned,&[11],[win(11,pid,1)]);
        let original=make("app",1,7,9,false,false,3).unwrap();
        for changed in [make("other",1,7,9,false,false,3),make("app",2,7,9,false,false,3),make("app",1,8,9,false,false,3),
            make("app",1,7,10,false,false,3),make("app",1,7,9,true,false,3),make("app",1,7,9,false,true,3),make("app",1,7,9,false,false,4)]{
            assert_ne!(changed,Some(original.clone()));
        }
        assert!(make("app",1,u64::MAX,9,false,false,3).is_none());assert!(make("app",1,7,u64::MAX,false,false,3).is_none());
    }
}
