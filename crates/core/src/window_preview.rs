//! Exact app-window preview action receipts. Pure: the caller supplies the
//! currently observed catalog members and native frame identity. Neither a
//! title nor a raw HWND alone can authorize choosing/closing a window.
/// A lifecycle event retires the old accepted catalog observation even
/// when its numeric HWND/PID/metadata would compare equal to a later one.
/// Only the next accepted list can release this bounded known-row barrier.
#[derive(Default)]
pub struct RebindBarrier{known:std::collections::BTreeSet<isize>}
impl RebindBarrier{
    pub fn retire(&mut self,hwnd:isize,known:bool){if hwnd!=0&&known{self.known.insert(hwnd);}}
    pub fn blocked(&self,hwnd:isize)->bool{self.known.contains(&hwnd)}
    pub fn accepted_scan(&mut self)->bool{let changed=!self.known.is_empty();self.known.clear();changed}
}
#[derive(Clone,Debug,PartialEq,Eq,PartialOrd,Ord)]
pub struct Member{pub hwnd:isize,pub listed_pid:u32,pub window_monitor:isize,pub aumid:String,pub exe:String}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Scope{pub group:String,pub monitor:isize,pub own_only:bool,pub generation:u64,pub display_epoch:u64}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Native<B>{pub raw_pid:u32,pub raw_birth:u64,pub listed_birth:u64,pub birth:Option<B>}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Target<B>{pub scope:Scope,pub member:Member,pub native:Option<Native<B>>}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Kind{Activate,CloseButton,MiddleClose}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Command<B>{pub target:Target<B>,pub kind:Kind}
impl<B:Clone> Command<B>{
    /// A middle click on an existing window tile may close that *same* exact
    /// row. It does not get the separate close button's rendered receipt.
    pub fn middle_close(&self)->Option<Self>{(self.kind==Kind::Activate).then(||Self{target:self.target.clone(),kind:Kind::MiddleClose})}
    pub fn rendered(&self)->Self{Self{target:self.target.clone(),kind:if self.kind==Kind::MiddleClose{Kind::Activate}else{self.kind}}}
    pub fn activates(&self)->bool{self.kind==Kind::Activate}
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct View<B>{scope:Scope,rows:Vec<Target<B>>}
fn normalized(mut rows:Vec<Member>)->Option<Vec<Member>>{
    rows.sort_unstable();
    (!rows.windows(2).any(|p|p[0].hwnd==p[1].hwnd)).then_some(rows)
}
impl<B:Clone+PartialEq> View<B>{
    pub fn new(scope:Scope,rows:Vec<Member>,mut native:impl FnMut(&Member)->Option<Native<B>>)->Option<Self>{
        if scope.group.is_empty()||scope.monitor==0||scope.generation==0||scope.generation==u64::MAX||scope.display_epoch==u64::MAX{return None;}
        let rows=normalized(rows)?.into_iter().map(|member|{
            let proof=if member.hwnd!=0&&member.listed_pid!=0&&(!scope.own_only||member.window_monitor==scope.monitor){
                native(&member).filter(|n|n.raw_pid!=0&&n.raw_birth!=0&&n.listed_birth!=0
                    &&(n.raw_pid!=member.listed_pid||n.raw_birth==n.listed_birth))
            }else{None};
            Target{scope:scope.clone(),member,native:proof}
        }).collect();
        Some(Self{scope,rows})
    }
    pub fn matches_observation(&self,group:&str,monitor:isize,own_only:bool,display_epoch:u64,rows:Vec<Member>)->bool{
        self.scope.group==group&&self.scope.monitor==monitor&&self.scope.own_only==own_only&&self.scope.display_epoch==display_epoch
            &&normalized(rows).is_some_and(|new|new.iter().eq(self.rows.iter().map(|r|&r.member)))
    }
    pub fn target(&self,group:&str,monitor:isize,display_epoch:u64,member:&Member)->Option<Target<B>>{
        if self.scope.group!=group||self.scope.monitor!=monitor||self.scope.display_epoch!=display_epoch{return None;}
        self.rows.iter().find(|r|&r.member==member).cloned()
    }
    pub fn scope(&self)->&Scope{&self.scope}
    pub fn references(&self,hwnd:isize)->bool{self.rows.iter().any(|r|r.member.hwnd==hwnd)}
    pub fn contains(&self,target:&Target<B>)->bool{
        target.native.is_some()&&target.scope==self.scope&&self.rows.iter().any(|r|r==target)
    }
}
impl<B> Target<B>{
    /// A real action requires a complete native frame-thread lifetime; a
    /// process-only observation may still supply a descriptive preview.
    pub fn complete(&self)->bool{self.native.as_ref().is_some_and(|n|n.birth.is_some())}
    /// Still paint descriptive rows/thumbnail geometry if the exact native
    /// receipt was unavailable. This is a typed unavailable action, not a
    /// fallback to independently resolving a raw handle on click.
    pub fn unbound(group:String,monitor:isize,own_only:bool,display_epoch:u64,member:Member)->Self{
        Self{scope:Scope{group,monitor,own_only,generation:0,display_epoch},member,native:None}
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn row(pid:u32,m:isize)->Member{Member{hwnd:11,listed_pid:pid,window_monitor:m,aumid:"Same app/title".into(),exe:r"C:\Fixture\App.exe".into()}}
    fn scope(group:&str,monitor:isize,local:bool,generation:u64,epoch:u64)->Scope{Scope{group:group.into(),monitor,own_only:local,generation,display_epoch:epoch}}
    fn view(s:Scope,w:Member,raw:u32,birth:u64)->View<u64>{View::new(s,vec![w],|_|Some(Native{raw_pid:raw,raw_birth:birth,listed_birth:birth,birth:Some(birth)})).unwrap()}
    #[test]
    fn same_handle_same_label_recycled_pid_frame_or_birth_cannot_inherit_receipt(){
        let old=view(scope("app",1,true,7,9),row(3,1),2,17);
        let target=old.target("app",1,9,&row(3,1)).unwrap();assert!(old.contains(&target));
        for new in [view(scope("app",1,true,7,9),row(4,1),2,17),view(scope("app",1,true,7,9),row(3,1),8,17),
            view(scope("app",1,true,7,9),row(3,1),2,18),view(scope("app",1,true,8,9),row(3,1),2,17),
            view(scope("app",1,true,7,10),row(3,1),2,17),view(scope("other",1,true,7,9),row(3,1),2,17),
            view(scope("app",2,false,7,9),row(3,1),2,17),view(scope("app",1,false,7,9),row(3,1),2,17)]{assert!(!new.contains(&target));}
        let content_reused=View::new(scope("app",1,true,7,9),vec![row(3,1)],|_|Some(Native{raw_pid:2,raw_birth:17,listed_birth:18,birth:Some(17u64)})).unwrap();
        assert!(!content_reused.contains(&target));
        assert!(old.target("app",2,9,&row(3,1)).is_none());assert!(old.target("app",1,10,&row(3,1)).is_none());
    }
    #[test]
    fn unavailable_or_off_monitor_target_never_becomes_actionable(){
        let v:View<u64>=View::new(scope("app",1,true,7,9),vec![row(3,2)],|_|panic!("no native read outside scope")).unwrap();
        let unavailable=v.target("app",1,9,&row(3,2)).unwrap();assert!(unavailable.native.is_none()&&!v.contains(&unavailable));
        let good=view(scope("app",1,true,7,9),row(3,1),2,17);
        assert!(!good.contains(&Target::unbound("app".into(),1,true,9,row(3,1))));
        let unknown_birth:View<u64>=View::new(scope("app",1,true,7,9),vec![row(3,1)],|_|Some(Native{raw_pid:2,raw_birth:1,listed_birth:0,birth:None})).unwrap();
        assert!(!unknown_birth.contains(&unknown_birth.target("app",1,9,&row(3,1)).unwrap()));
        let process_only=View::<u64>::new(scope("app",1,true,7,9),vec![row(3,1)],|_|Some(Native{raw_pid:2,raw_birth:1,listed_birth:1,birth:None})).unwrap();
        assert!(!process_only.target("app",1,9,&row(3,1)).unwrap().complete());
        assert!(good.target("app",1,9,&row(3,1)).unwrap().complete());
        assert!(good.references(11)&&!good.references(22));
        let unresolved:View<u64>=View::new(scope("app",1,true,7,9),vec![row(3,1)],|_|None).unwrap();
        assert!(!unresolved.contains(&unresolved.target("app",1,9,&row(3,1)).unwrap()));
        assert!(View::<u64>::new(scope("app",1,true,7,9),vec![row(3,1),row(4,1)],|_|None).is_none());
    }
    #[test]
    fn only_a_rendered_activation_can_generate_a_middle_close_of_the_same_target(){
        let v=view(scope("app",1,true,7,9),row(3,1),2,17);let t=v.target("app",1,9,&row(3,1)).unwrap();
        let open=Command{target:t.clone(),kind:Kind::Activate};let close=Command{target:t,kind:Kind::CloseButton};
        assert_ne!(open,close);let middle=open.middle_close().unwrap();assert_eq!(middle.rendered(),open);assert_ne!(middle,close);
        assert!(close.middle_close().is_none()&&middle.middle_close().is_none());assert_eq!(close.rendered(),close);
    }
    #[test]
    fn retired_numeric_identity_is_not_rebound_from_the_previous_accepted_list(){
        let mut b=RebindBarrier::default();
        b.retire(11,true);b.retire(11,true);b.retire(12,false);b.retire(0,true);
        assert!(b.blocked(11)&&!b.blocked(12)&&!b.blocked(0));
        let old=view(scope("app",1,true,7,9),row(3,1),2,17);
        let receipt=old.target("app",1,9,&row(3,1)).unwrap();
        // Reopening, a same-title paint or seeing an identical Win struct
        // does not accept a new noncached catalog observation.
        assert!(old.matches_observation("app",1,true,9,vec![row(3,1)])&&b.blocked(11));
        assert!(b.accepted_scan()&&!b.blocked(11));assert!(!b.accepted_scan());
        let next=view(scope("app",1,true,8,9),row(3,1),2,18);
        assert!(!next.contains(&receipt));
    }
    #[test]
    fn membership_change_or_reopened_view_retires_old_receipts_not_z_order(){
        let mut second=row(4,1);second.hwnd=22;let first=row(3,1);
        let v=View::new(scope("app",1,true,7,9),vec![first.clone(),second.clone()],|w|Some(Native{raw_pid:w.listed_pid,raw_birth:1,listed_birth:1,birth:Some(1u64)})).unwrap();
        assert!(v.matches_observation("app",1,true,9,vec![second.clone(),first.clone()]));
        assert!(!v.matches_observation("app",1,true,9,vec![first.clone()]));
        assert!(!v.matches_observation("app",2,true,9,vec![second.clone(),first.clone()]));
        let old=v.target("app",1,9,&first).unwrap();let next=view(scope("app",1,true,8,9),first,3,1);assert!(!next.contains(&old));
    }
}
