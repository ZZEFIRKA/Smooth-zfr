//! Explicit session-only disk activity selector. No disk API, persistence or
//! provider demand. Exact logical-volume + mount identity, not a drive letter.
use smooth_platform::stats::ActivityVolume;

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub enum Pick {#[default] First,Volume(ActivityVolume)}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Edit {revision:u64,pub monitor:isize,pub scope:Option<u64>,expected:Pick,pub pick:Pick}
pub struct Session {revision:u64,scope:Option<u64>,selected:Pick}
impl Default for Session {fn default()->Self{Self{revision:1,scope:None,selected:Pick::First}}}
fn exact(target:ActivityVolume,rows:impl Iterator<Item=ActivityVolume>)->bool {
    let (mut pair,mut letter,mut id)=(0,0,0);
    for t in rows {pair+=usize::from(t==target);letter+=usize::from(t.letter()==target.letter());id+=usize::from(t.same_volume(target));}
    (pair,letter,id)==(1,1,1)
}
impl Session {
    pub fn retire(&mut self){self.revision=self.revision.saturating_add(1);}
    pub fn update_scope(&mut self,scope:Option<u64>){
        let scope=scope.filter(|s|*s!=0&&*s!=u64::MAX);
        if self.scope!=scope{self.scope=scope;self.retire();}
    }
    pub fn clear_selection(&mut self){self.selected=Pick::First;self.retire();}
    pub fn selected(&self)->Pick{self.selected}
    pub fn visible_volume(&self,rows:impl Iterator<Item=ActivityVolume>)->Option<ActivityVolume>{
        let Pick::Volume(target)=self.selected else{return None;};
        (self.scope.is_some()&&exact(target,rows)).then_some(target)
    }
    pub fn bind(&self,monitor:isize,pick:Pick,rows:impl Iterator<Item=ActivityVolume>)->Option<Edit>{
        if monitor==0||self.revision==u64::MAX||self.selected==pick{return None;}
        if let Pick::Volume(target)=pick{if self.scope.is_none()||!exact(target,rows){return None;}}
        Some(Edit{revision:self.revision,monitor,scope:self.scope,expected:self.selected,pick})
    }
    pub fn current(&self,edit:Edit,rows:impl Iterator<Item=ActivityVolume>)->bool{self.bind(edit.monitor,edit.pick,rows)==Some(edit)}
    pub fn apply(&mut self,edit:Edit,rows:impl Iterator<Item=ActivityVolume>)->bool{
        if !self.current(edit,rows){return false;}
        self.selected=edit.pick;self.retire();true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn volume(letter:char,last:char)->ActivityVolume{
        let name=format!(r"\\?\Volume{{c4fe346d-151a-4daf-a0ec-43229a267b9{last}}}\");
        ActivityVolume::from_observed_name(letter,&name.encode_utf16().chain([0]).collect::<Vec<_>>()).unwrap()
    }
    #[test]
    fn no_scope_no_selection_and_default_never_invents_a_volume(){
        let a=volume('C','1');let mut s=Session::default();assert_eq!(s.selected(),Pick::First);assert!(s.visible_volume([a].into_iter()).is_none());
        assert!(s.bind(11,Pick::Volume(a),[a].into_iter()).is_none());assert!(s.bind(11,Pick::First,[a].into_iter()).is_none());
        s.update_scope(Some(0));assert!(s.bind(11,Pick::Volume(a),[a].into_iter()).is_none());
        s.update_scope(Some(7));let edit=s.bind(11,Pick::Volume(a),[a].into_iter()).unwrap();assert!(s.apply(edit,[a].into_iter()));
        assert_eq!(s.visible_volume([a].into_iter()),Some(a));assert!(!s.apply(edit,[a].into_iter()));
    }
    #[test]
    fn selected_volume_disappears_or_letter_is_reused_and_never_uses_another_disk(){
        let a=volume('C','1');let replacement=volume('C','2');let moved=volume('D','1');let unrelated=volume('E','3');
        let mut s=Session::default();s.update_scope(Some(3));let edit=s.bind(11,Pick::Volume(a),[a,unrelated].into_iter()).unwrap();assert!(s.apply(edit,[a,unrelated].into_iter()));
        assert!(s.visible_volume([replacement,unrelated].into_iter()).is_none());assert!(s.visible_volume([moved,unrelated].into_iter()).is_none());
        assert!(s.visible_volume([a,moved].into_iter()).is_none());assert!(s.visible_volume([a,replacement].into_iter()).is_none());
        assert_eq!(s.selected(),Pick::Volume(a));
        let reset=s.bind(11,Pick::First,std::iter::empty()).unwrap();assert!(s.apply(reset,std::iter::empty()));assert_eq!(s.selected(),Pick::First);
    }
    #[test]
    fn view_scope_and_catalog_guards_reject_stale_apply_but_keep_explicit_session_preference(){
        let a=volume('C','1');let b=volume('D','2');let mut s=Session::default();s.update_scope(Some(8));
        let edit=s.bind(11,Pick::Volume(a),[a,b].into_iter()).unwrap();
        assert!(!s.current(edit,[volume('C','3'),b].into_iter()));s.retire();assert!(!s.current(edit,[a,b].into_iter()));
        let edit=s.bind(11,Pick::Volume(a),[a,b].into_iter()).unwrap();assert!(s.apply(edit,[b,a].into_iter()));
        let old=s.bind(11,Pick::Volume(b),[a,b].into_iter()).unwrap();s.update_scope(None);
        assert!(!s.current(old,[a,b].into_iter()));assert!(s.visible_volume([a,b].into_iter()).is_none());assert_eq!(s.selected(),Pick::Volume(a));
        s.update_scope(Some(9));assert!(!s.current(old,[a,b].into_iter()));assert_eq!(s.visible_volume([a,b].into_iter()),Some(a));
        s.clear_selection();assert_eq!(s.selected(),Pick::First);
    }
}
