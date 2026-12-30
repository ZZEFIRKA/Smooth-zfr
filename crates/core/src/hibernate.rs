//! Optional explicit Hibernate entry. No native action or persisted session
//! receipt lives here; deny uncertain capabilities/policy and retired views.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Scope{Menu,Search}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Target{scope:Scope,serial:u64}
impl Target{pub fn scope(self)->Scope{self.scope}}
#[derive(Default)]
pub struct Offers{next:u64,menu:Option<Target>,search:Option<Target>}
impl Offers{
    pub fn target(&self,scope:Scope)->Option<Target>{match scope{Scope::Menu=>self.menu,Scope::Search=>self.search}}
    pub fn refresh(&mut self,scope:Scope,allowed:bool,renew:bool)->bool{
        let old=self.target(scope);
        // An ambient capability recheck may revoke, never grant or
        // recreate a receipt after the native view hides.
        if allowed&&!renew{return false;}
        let new=if allowed{
            self.next.checked_add(1).map(|serial|{self.next=serial;Target{scope,serial}})
        }else{None};
        match scope{Scope::Menu=>self.menu=new,Scope::Search=>self.search=new};
        old!=new
    }
    pub fn retire(&mut self,scope:Scope){self.refresh(scope,false,false);}
    pub fn retire_all(&mut self){self.retire(Scope::Menu);self.retire(Scope::Search);}
    /// One exact view/action may consume the receipt once. A later view
    /// reopening, policy revocation or opt-in change never resurrects it.
    pub fn consume(&mut self,target:Target)->bool{
        if self.target(target.scope)!=Some(target){return false;}
        self.retire_all();true
    }
}
/// Positive S4 and full hiberfile proof come from the documented API. An
/// unreadable/malformed policy is not the same as an absent policy value.
pub fn available(allowed:bool,full_s4:bool,no_close:bool,
    administrator:Option<Option<u32>>,native_menu:Option<Option<u32>>,hide_mdm:Option<Option<u32>>)->bool{
    if !allowed||!full_s4||no_close{return false;}
    if !matches!(hide_mdm,Some(None)|Some(Some(0))){return false;}
    match administrator{
        Some(Some(1))=>matches!(native_menu,Some(None)|Some(Some(0|1))),
        Some(None)=>native_menu==Some(Some(1)),
        _=>false,
    }
}
/// Require the full positive row rectangle within the currently painted
/// container; offscreen, clipped or nonfinite rows are not power targets.
pub fn full_row(container:[f32;4],row:[f32;4])->bool{
    let [x,y,w,h]=container;let [rx,ry,rw,rh]=row;
    if !container.into_iter().chain(row).all(f32::is_finite)||w<=0.||h<=0.||rw<=0.||rh<=0.{return false;}
    let edges=[x+w,y+h,rx+rw,ry+rh];
    edges.into_iter().all(f32::is_finite)&&rx>=x&&ry>=y&&rx+rw<=x+w&&ry+rh<=y+h
}
/// A logical view alone cannot authorize a consequential power action.
pub fn source_permitted(current:bool,non_gone:bool,show_visible:bool,input_visible:bool,
    exact_front:bool,interactive:Option<u32>,row_current:bool)->bool{
    current&&non_gone&&show_visible&&input_visible&&exact_front&&interactive.is_some_and(|s|s!=0)&&row_current
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn only_full_supported_and_permitted_native_action(){
        let good=(Some(None),Some(Some(1)),Some(None));
        assert!(available(true,true,false,good.0,good.1,good.2));
        for (allowed,full,denied) in [(false,true,false),(true,false,false),(true,true,true)]{
            assert!(!available(allowed,full,denied,good.0,good.1,good.2));
        }
        assert!(!available(true,true,false,Some(Some(0)),good.1,good.2));
        assert!(!available(true,true,false,None,good.1,good.2));
        assert!(!available(true,true,false,good.0,Some(None),good.2));
        assert!(!available(true,true,false,good.0,Some(Some(0)),good.2));
        assert!(!available(true,true,false,good.0,None,good.2));
        assert!(!available(true,true,false,good.0,good.1,Some(Some(1))));
        assert!(!available(true,true,false,good.0,good.1,None));
        assert!(available(true,true,false,Some(Some(1)),Some(None),Some(Some(0))));
    }
    #[test]
    fn clipped_hidden_or_noninteractive_source_cannot_authorize_power(){
        let glass=[0.,0.,100.,100.];assert!(full_row(glass,[5.,5.,90.,40.]));
        for row in [[-1.,5.,20.,20.],[0.,90.,50.,20.],[10.,10.,0.,10.],
            [10.,f32::NAN,20.,10.],[10.,10.,f32::INFINITY,10.]]{assert!(!full_row(glass,row));}
        assert!(source_permitted(true,true,true,true,true,Some(3),true));
        for (current,side,show,input,front,session,row) in [
            (false,true,true,true,true,Some(3),true),(true,false,true,true,true,Some(3),true),
            (true,true,false,true,true,Some(3),true),(true,true,true,false,true,Some(3),true),
            (true,true,true,true,false,Some(3),true),(true,true,true,true,true,None,true),
            (true,true,true,true,true,Some(0),true),(true,true,true,true,true,Some(3),false)]{
            assert!(!source_permitted(current,side,show,input,front,session,row));
        }
    }
    #[test]
    fn separate_views_and_consumption_never_replay_old_power_action(){
        let mut v=Offers::default();assert_eq!(v.target(Scope::Menu),None);
        assert!(v.refresh(Scope::Menu,true,true));let menu=v.target(Scope::Menu).unwrap();
        assert!(!v.refresh(Scope::Menu,true,false));
        assert!(v.refresh(Scope::Search,true,true));let search=v.target(Scope::Search).unwrap();
        assert_ne!(menu,search);
        assert!(v.refresh(Scope::Menu,true,true));let next=v.target(Scope::Menu).unwrap();
        assert!(!v.consume(menu));assert_eq!(v.target(Scope::Search),Some(search));
        assert!(v.refresh(Scope::Menu,false,false));assert!(!v.consume(next));
        assert!(!v.refresh(Scope::Menu,true,false)); // same window shown again is not a new user request
        assert_eq!(v.target(Scope::Menu),None);
        assert!(v.refresh(Scope::Menu,true,true));let current=v.target(Scope::Menu).unwrap();
        assert!(v.consume(current));assert!(!v.consume(current));assert!(!v.consume(search));
        assert_eq!(v.target(Scope::Search),None);
    }
}
