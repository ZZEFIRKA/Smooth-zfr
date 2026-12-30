//! The optional group slider edits a local desired value only. A second,
//! exact Apply action grants one bounded set of already measured displays.
use smooth_platform::power::{Group,GroupRequest,GroupResult,Screen};

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Target {view:u64,pub monitor:isize,pub group:Group,visible:Vec<(isize,String)>}
impl Target {
    pub fn visible_count(&self)->usize{self.visible.len()}
    pub fn names(&self)->Option<Vec<&str>>{
        self.group.targets().iter().map(|t|self.visible.iter().find(|(id,_)|*id==t.monitor).map(|(_,name)|name.as_str())).collect()
    }
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Apply {pub target:Target,pub percent:u8}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Feedback {Pending,Done{reached:usize,readback:usize,total:usize},Interrupted}
struct Pending {target:Target,request:GroupRequest}
pub struct Session {view:u64,next:u64,draft:Option<Apply>,pending:Option<Pending>,feedback:Option<Feedback>}
impl Default for Session {fn default()->Self {Self{view:1,next:0,draft:None,pending:None,feedback:None}}}
impl Session {
    pub fn retire_view(&mut self){self.view=self.view.saturating_add(1);self.draft=None;self.feedback=None;}
    pub fn invalidate(&mut self){
        let interrupted=self.pending.take().is_some();self.retire_view();
        if interrupted{self.feedback=Some(Feedback::Interrupted);}
    }
    /// A desktop may have screens without brightness capability or with no
    /// visible Smooth bar. The group is eligible only when every currently
    /// measured target is part of the proved visible topology, not a secretly
    /// added/off-panel target. Non-supported visible screens are only counted.
    pub fn target(&self,monitor:isize,mut visible:Vec<(isize,String)>,epoch:u64,screens:&[Screen])->Option<Target>{
        if self.view==u64::MAX||monitor==0||!visible.iter().any(|(id,_)|*id==monitor){return None;}
        visible.sort_unstable_by_key(|(id,_)|*id);
        if visible.iter().any(|(id,name)|*id==0||name.trim().is_empty()||name.chars().any(char::is_control)||
            visible.iter().filter(|(_,other)|other.eq_ignore_ascii_case(name)).count()!=1)
            ||visible.windows(2).any(|p|p[0].0==p[1].0){return None;}
        let group=Group::from_screens(epoch,screens)?;
        if !group.targets().iter().all(|t|visible.binary_search_by_key(&t.monitor,|(id,_)|*id).is_ok()){return None;}
        Some(Target{view:self.view,monitor,group,visible})
    }
    pub fn preview(&mut self,current:&Target,target:&Target,value:f32)->bool{
        if current!=target||self.view!=target.view||!value.is_finite()||self.pending.is_some(){return false;}
        let next=Apply{target:target.clone(),percent:(value.clamp(0.0,1.0)*100.0).round() as u8};
        if self.draft.as_ref()==Some(&next){return false;}
        self.draft=Some(next);self.feedback=None;true
    }
    pub fn draft(&self,target:&Target)->Option<&Apply>{self.draft.as_ref().filter(|d|&d.target==target&&d.target.view==self.view)}
    pub fn apply_current(&self,current:&Target,apply:&Apply)->bool{
        current==&apply.target&&self.draft(current)==Some(apply)&&self.pending.is_none()
    }
    pub fn begin(&mut self,current:&Target,apply:&Apply,lease:u64)->Option<GroupRequest>{
        if !self.apply_current(current,apply)||lease==0||lease==u64::MAX{return None;}
        let next=self.next.checked_add(1).filter(|n|*n!=u64::MAX)?;
        let request=GroupRequest{group:apply.target.group.clone(),serial:next,lease,percent:apply.percent};
        self.next=next;self.pending=Some(Pending{target:apply.target.clone(),request:request.clone()});
        self.draft=None;self.feedback=None;Some(request)
    }
    pub fn feedback(&self)->Option<Feedback>{if self.pending.is_some(){Some(Feedback::Pending)}else{self.feedback}}
    pub fn reconcile(&mut self,epoch:u64,screens:&[Screen]){
        if self.draft.as_ref().is_some_and(|d|!d.target.group.current(epoch,screens)){self.draft=None;}
    }
    pub fn finish(&mut self,result:GroupResult){
        if self.pending.as_ref().is_none_or(|p|p.request!=result.request){return;}
        let Some(pending)=self.pending.take() else{return;};
        if pending.target.view==self.view{
            self.feedback=Some(Feedback::Done{reached:result.reached,readback:result.readback,total:result.request.group.len()});
        }
    }
    pub fn failed_send(&mut self,request:&GroupRequest){
        if self.pending.as_ref().is_some_and(|p|&p.request==request){self.pending=None;self.feedback=Some(Feedback::Interrupted);}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn visible(ids:&[isize])->Vec<(isize,String)>{ids.iter().map(|id|(*id,format!("DISPLAY{id}"))).collect()}
    fn screens()->Vec<Screen>{vec![Screen{monitor:1,ticket:10,level:0.25},Screen{monitor:2,ticket:20,level:0.8}]}
    #[test]
    fn exact_visible_supported_group_never_adds_unknown_or_hidden_screens(){
        let s=Session::default();let rows=screens();
        assert!(s.target(1,visible(&[1]),3,&rows).is_none());assert!(s.target(1,visible(&[1,3]),3,&rows).is_none());
        assert!(s.target(4,visible(&[1,2]),3,&rows).is_none());assert!(s.target(1,visible(&[1,1,2]),3,&rows).is_none());
        let t=s.target(1,visible(&[3,1,2]),3,&rows).unwrap();assert_eq!(t.visible_count(),3);assert_eq!(t.group.len(),2);
        assert_eq!(t,s.target(1,visible(&[2,3,1]),3,&rows).unwrap());assert_ne!(t,s.target(2,visible(&[1,2,3]),3,&rows).unwrap());
        assert_eq!(t.names(),Some(vec!["DISPLAY1","DISPLAY2"]));
        let mut renamed=visible(&[1,2,3]);renamed[0].1="DISPLAY4".into();assert_ne!(t,s.target(1,renamed,3,&rows).unwrap());
    }
    #[test]
    fn slider_preview_is_not_a_write_and_exact_apply_is_one_shot(){
        let mut s=Session::default();let rows=screens();let t=s.target(1,visible(&[1,2]),3,&rows).unwrap();
        assert!(s.draft(&t).is_none());assert!(s.preview(&t,&t,0.65));
        assert!(s.feedback().is_none());assert_eq!(rows[0].level,0.25);assert_eq!(rows[1].level,0.8);
        let edit=s.draft(&t).unwrap().clone();let stale=Apply{percent:70,..edit.clone()};
        assert!(s.begin(&t,&stale,7).is_none());assert!(s.begin(&t,&edit,0).is_none());
        let req=s.begin(&t,&edit,7).unwrap();assert_eq!((req.percent,req.lease),(65,7));
        assert!(!s.preview(&t,&t,0.9));assert!(s.begin(&t,&edit,7).is_none());
        assert_eq!(s.feedback(),Some(Feedback::Pending));
        let other=GroupRequest{serial:req.serial+1,..req.clone()};s.finish(GroupResult{request:other,reached:2,readback:2});
        assert_eq!(s.feedback(),Some(Feedback::Pending));
        s.finish(GroupResult{request:req,reached:1,readback:2});assert_eq!(s.feedback(),Some(Feedback::Done{reached:1,readback:2,total:2}));
        assert!(s.draft(&t).is_none());assert!(s.begin(&t,&edit,7).is_none());
    }
    #[test]
    fn stale_view_new_display_or_cable_and_late_results_retire_draft(){
        let mut s=Session::default();let mut rows=screens();let t=s.target(1,visible(&[1,2]),3,&rows).unwrap();
        s.preview(&t,&t,0.5);let edit=s.draft(&t).unwrap().clone();s.retire_view();
        let current=s.target(1,visible(&[1,2]),3,&rows).unwrap();assert_ne!(current,t);assert!(s.begin(&current,&edit,7).is_none());
        s.preview(&current,&current,0.5);rows[1].ticket=99;s.reconcile(3,&rows);
        assert!(s.draft(&current).is_none());let other=s.target(1,visible(&[1,2]),3,&rows).unwrap();assert_ne!(current,other);
        s.preview(&other,&other,0.8);let edit=s.draft(&other).unwrap().clone();let req=s.begin(&other,&edit,7).unwrap();
        s.invalidate();assert_eq!(s.feedback(),Some(Feedback::Interrupted));
        s.finish(GroupResult{request:req,reached:2,readback:2});assert_eq!(s.feedback(),Some(Feedback::Interrupted));
    }
}
