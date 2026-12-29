//! Explicit All apps display exclusions only. This never edits Start pins,
//! Windows pin snapshots, search results, the dock, or running applications.
use std::collections::{BTreeMap,BTreeSet};
pub type Hidden=BTreeMap<String,String>;
const MAX_HIDDEN:usize=1024;
fn id_valid(id:&str)->bool{!id.is_empty()&&id.len()<=4096&&!id.chars().any(char::is_control)}
fn proof_valid(proof:&str)->bool{proof.len()==64&&proof.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))}
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct Target{id:String,proof:String}
impl Target{
    pub fn new(id:String,proof:String)->Option<Self>{(id_valid(&id)&&proof_valid(&proof)).then_some(Self{id,proof})}
    pub fn id(&self)->&str{&self.id}
    pub fn hidden(&self,list:&Hidden)->bool{list.get(&self.id)==Some(&self.proof)}
}
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct Edit{target:Target,hide:bool}
impl Edit{
    pub fn target(&self)->&Target{&self.target}
    pub fn hides(&self)->bool{self.hide}
    pub fn offered(list:&Hidden,target:Target,all_apps:bool)->Option<Self>{
        let hidden=target.hidden(list);
        if hidden{return Some(Self{target,hide:false});}
        // A changed identity is visible, but may be explicitly hidden anew.
        if !all_apps||list.len()>=MAX_HIDDEN&&!list.keys().any(|id|id.eq_ignore_ascii_case(target.id())){return None;}
        Some(Self{target,hide:true})
    }
    pub fn apply(&self,list:&mut Hidden,current:Option<&Target>,all_apps:bool)->bool{
        if current!=Some(&self.target)||Self::offered(list,self.target.clone(),all_apps).as_ref()!=Some(self){return false;}
        if self.hide{list.retain(|id,_|!id.eq_ignore_ascii_case(self.target.id()));list.insert(self.target.id.clone(),self.target.proof.clone());}
        else{list.remove(self.target.id());}
        true
    }
}
/// A digest is stored, not command lines, paths, display names or usage data.
/// Length framing keeps identity tuples unambiguous.
pub fn identity_bytes(fields:&[&str])->Option<Vec<u8>>{
    if fields.len()!=5||!id_valid(fields[0])||fields[1..4].iter().all(|s|s.is_empty())||fields.iter().any(|s|s.len()>32768){return None;}
    let mut out=b"smooth-zfr:all-apps:1\0".to_vec();
    for field in fields{out.extend_from_slice(&(field.len() as u32).to_le_bytes());out.extend_from_slice(field.as_bytes());}
    Some(out)
}
pub fn valid(list:&Hidden)->bool{
    let mut ids=BTreeSet::new();list.len()<=MAX_HIDDEN&&list.iter().all(|(id,proof)|id_valid(id)&&proof_valid(proof)&&ids.insert(id.to_ascii_lowercase()))
}
pub fn repair(list:&mut Hidden){
    let mut ids=BTreeSet::new();let mut count=0;
    list.retain(|id,proof|{if count>=MAX_HIDDEN||!id_valid(id)||!proof_valid(proof)||!ids.insert(id.to_ascii_lowercase()){return false;}count+=1;true});
}
#[cfg(test)]
mod tests{
    use super::*;
    fn target(id:&str,n:char)->Target{Target::new(id.into(),n.to_string().repeat(64)).unwrap()}
    #[test]
    fn explicit_choices_only_exact_identity_and_no_replay(){
        let mut list=Hidden::new();let a=target("a",'a');let changed=target("a",'b');let b=target("b",'a');
        assert!(Edit::offered(&list,a.clone(),false).is_none());
        let hide=Edit::offered(&list,a.clone(),true).unwrap();assert!(hide.hides());
        assert!(!hide.apply(&mut list,Some(&b),true));assert!(!hide.apply(&mut list,Some(&changed),true));
        assert!(hide.apply(&mut list,Some(&a),true));assert!(a.hidden(&list));assert!(!changed.hidden(&list));
        assert!(!hide.apply(&mut list,Some(&a),true));
        let show=Edit::offered(&list,a.clone(),false).unwrap();assert!(!show.hides());
        let replace=Edit::offered(&list,changed.clone(),true).unwrap();assert!(replace.apply(&mut list,Some(&changed),true));
        assert!(!show.apply(&mut list,Some(&a),true));assert!(!a.hidden(&list));assert!(changed.hidden(&list));
        let show=Edit::offered(&list,changed.clone(),false).unwrap();assert!(show.apply(&mut list,Some(&changed),false));assert!(list.is_empty());
        let old_case=target("EXAMPLE",'a');let new_case=target("example",'b');
        let hide=Edit::offered(&list,old_case.clone(),true).unwrap();assert!(hide.apply(&mut list,Some(&old_case),true));
        assert!(!new_case.hidden(&list));let explicit=Edit::offered(&list,new_case.clone(),true).unwrap();
        assert!(explicit.apply(&mut list,Some(&new_case),true));assert!(valid(&list));assert_eq!(list.len(),1);assert!(new_case.hidden(&list));
    }
    #[test]
    fn digest_only_valid_bounded_case_unambiguous_preference(){
        let mut list=Hidden::from([("example".into(),"a".repeat(64)),("EXAMPLE".into(),"b".repeat(64)),("bad".into(),"not-a-digest".into())]);
        assert!(!valid(&list));repair(&mut list);assert!(valid(&list));assert_eq!(list.len(),1);
        assert!(Target::new("bad\n".into(),"a".repeat(64)).is_none());
        assert!(Target::new("good".into(),"A".repeat(64)).is_none());
        let mut full=(0..MAX_HIDDEN).map(|i|(format!("a{i}"),"a".repeat(64))).collect::<Hidden>();
        assert!(valid(&full));let new=target("unrelated",'b');assert!(Edit::offered(&full,new,true).is_none());
        let first=target("a0",'a');let show=Edit::offered(&full,first.clone(),false).unwrap();assert!(show.apply(&mut full,Some(&first),false));
    }
    #[test]
    fn framing_prevents_ambiguous_launcher_tuples_and_unproved_identity(){
        assert!(identity_bytes(&["a","","","",""]).is_none());
        assert_ne!(identity_bytes(&["a","b","cd","",""]),identity_bytes(&["a","bc","d","",""]));
        assert_ne!(identity_bytes(&["a","app","shortcut","p","x"]),identity_bytes(&["a","app","shortcut","p","y"]));
    }
}
