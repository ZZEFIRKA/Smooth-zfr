//! Explicit, ephemeral, display-only Windows app Recent list. No file paths,
//! executable commands, custom task data, automatic history or open actions.
pub const MAX_LABELS:usize=5;
/// Explicit local tracking preference and both administrator restrictions.
/// A nonzero administrator value overrides even an explicitly enabled
/// user setting. A configured smaller maximum can only reduce the limit.
pub fn label_limit(tracking:Option<u32>,no_history:u32,no_menu:u32,max_recent:u32)->Option<usize>{
    (tracking==Some(1)&&no_history==0&&no_menu==0).then_some(
        if max_recent==0{MAX_LABELS}else{MAX_LABELS.min(max_recent as usize)})
}
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct Target{aumid:String,proof:String}
pub fn exact_aumid(id:&str,native_id:&str,model:&str,arguments:&str)->bool{
    id==native_id&&id==model&&arguments.is_empty()&&!id.is_empty()&&id.len()<=128&&
        id.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'_'|b'-'|b'!'))&&
        id.bytes().next().is_some_and(|b|b.is_ascii_alphanumeric())&&id.bytes().last().is_some_and(|b|b.is_ascii_alphanumeric())&&
        id.matches('!').count()<=1
}
/// Already-observed catalog identity's digest, not a document path or
/// remotely sourced command. Kept only in memory to revoke stale results.
pub fn identity_bytes(fields:&[&str;5])->Vec<u8>{
    let mut out=b"smooth-zfr:recent-labels:1\0".to_vec();
    for field in fields{out.extend_from_slice(&(field.len() as u64).to_le_bytes());out.extend_from_slice(field.as_bytes());}
    out
}
impl Target{
    pub fn new(id:String,proof:String)->Option<Self>{
        (exact_aumid(&id,&id,&id,"")&&proof.len()==64&&proof.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))).then_some(Self{aumid:id,proof})
    }
    pub fn aumid(&self)->&str{&self.aumid}
}
/// Labels only; a namespace-provided absolute/relative path, URL, bidi/control
/// text or unusually large string must not appear as a recent-item label.
pub fn label(raw:&str)->Option<String>{
    if raw.chars().any(char::is_control){return None;}
    let s=raw.trim();
    if s.is_empty()||s.chars().count()>128||s.chars().any(|c|c.is_control()||matches!(c,'/'|'\\'|':'|'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')){return None;}
    Some(s.to_owned())
}
#[derive(Clone,Eq,PartialEq)]
pub enum Read{Disabled,Unavailable,Labels(Vec<String>)}
impl Read{
    pub fn labels(items:impl IntoIterator<Item=String>)->Self{
        let mut out=Vec::new();for raw in items.into_iter().take(MAX_LABELS){if let Some(v)=label(&raw){if !out.contains(&v){out.push(v);}}}
        Self::Labels(out)
    }
    /// A subsequent policy observation may only discard or shorten labels.
    pub fn restricted(self,limit:Option<usize>)->Self{
        let Some(n)=limit else{return Self::Disabled;};
        match self{Self::Labels(v)=>Self::labels(v.into_iter().take(n.min(MAX_LABELS))),other=>other}
    }
}
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct Request{pub target:Target,pub serial:u64,pub monitor:isize,pub input:isize,pub epoch:u64}
#[derive(Default)]
pub struct Session{next:u64,active:Option<(Request,Option<Read>)>}
impl Session{
    pub fn begin(&mut self,target:Target,monitor:isize,input:isize,epoch:u64)->Option<Request>{
        if monitor==0||input==0||epoch==u64::MAX{return None;}
        let serial=self.next.checked_add(1)?;self.next=serial;
        let request=Request{target,serial,monitor,input,epoch};self.active=Some((request.clone(),None));Some(request)
    }
    pub fn retire(&mut self){self.active=None;}
    pub fn active(&self,serial:u64,monitor:isize)->Option<(&Request,Option<&Read>)>{
        let (r,out)=self.active.as_ref()?;(r.serial==serial&&r.monitor==monitor).then_some((r,out.as_ref()))
    }
    /// Revocation is terminal for this explicit menu. Re-enabling Windows
    /// does not restore prior labels or trigger any read; only a new click can.
    pub fn enforce_privacy(&mut self,limit:Option<usize>)->bool{
        let Some((_,out))=self.active.as_mut()else{return false;};
        if limit.is_none(){
            if matches!(out,Some(Read::Disabled)){return false;}
            *out=Some(Read::Disabled);return true;
        }
        let Some(Read::Labels(names))=out else{return false;};
        let n=limit.unwrap().min(MAX_LABELS);
        if names.len()<=n{return false;}
        names.truncate(n);true
    }
    pub fn accept(&mut self,request:&Request,current:bool,limit:Option<usize>,result:Read)->bool{
        let Some((r,out))=self.active.as_mut()else{return false;};
        if !current||r!=request||out.is_some(){return false;}
        *out=Some(result.restricted(limit));true
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn target(id:&str,proof:char)->Target{Target::new(id.into(),proof.to_string().repeat(64)).unwrap()}
    #[test]
    fn admin_recent_policy_overrides_user_and_revokes_without_replay(){
        assert_eq!(label_limit(None,0,0,0),None);
        assert_eq!(label_limit(Some(0),0,0,0),None);
        assert_eq!(label_limit(Some(2),0,0,0),None);
        assert_eq!(label_limit(Some(1),1,0,0),None);
        assert_eq!(label_limit(Some(1),0,2,0),None);
        assert_eq!(label_limit(Some(1),0,0,0),Some(5));
        assert_eq!(label_limit(Some(1),0,0,2),Some(2));
        assert_eq!(label_limit(Some(1),0,0,500),Some(5));
        let a=target("A.App",'a');let mut view=Session::default();
        let pending=view.begin(a.clone(),2,9,7).unwrap();
        assert!(view.enforce_privacy(None)); // restriction during native read
        assert!(!view.accept(&pending,true,Some(5),Read::Labels(vec!["late".into()])));
        assert!(!view.enforce_privacy(Some(5))); // policy re-enabled, no replay/read
        assert!(view.active(pending.serial,2).unwrap().1==Some(&Read::Disabled));
        let denied=view.begin(a.clone(),2,9,7).unwrap();
        assert!(view.accept(&denied,true,None,Read::Labels(vec!["old".into()])));
        assert!(view.active(denied.serial,2).unwrap().1==Some(&Read::Disabled));
        let shown=view.begin(a,2,9,7).unwrap();
        assert!(view.accept(&shown,true,Some(5),Read::Labels(vec!["first".into(),"second".into()])));
        assert!(view.enforce_privacy(Some(1)));
        assert!(view.active(shown.serial,2).unwrap().1==Some(&Read::Labels(vec!["first".into()])));
        assert!(view.enforce_privacy(None));assert!(!view.enforce_privacy(Some(5)));
        assert!(view.active(shown.serial,2).unwrap().1==Some(&Read::Disabled));
        view.retire();assert!(view.active(shown.serial,2).is_none());
    }
    #[test]
    fn only_explicit_current_model_not_launcher_path_or_profile_command(){
        assert!(exact_aumid("Vendor.App","Vendor.App","Vendor.App",""));
        assert!(exact_aumid("Vendor.Package_x1!App","Vendor.Package_x1!App","Vendor.Package_x1!App",""));
        for id in ["",r"C:\Apps\app.lnk","steam:1","https://x","invalid model","vendor!app!other"]{assert!(!exact_aumid(id,id,id,""));}
        assert!(!exact_aumid("A","A","B",""));assert!(!exact_aumid("A","B","A",""));assert!(!exact_aumid("A","A","A","--profile other"));
        assert_ne!(identity_bytes(&["a","b","cd","",""]),identity_bytes(&["a","bc","d","",""]));
    }
    #[test]
    fn display_labels_are_bounded_no_path_commands_or_spoofing(){
        assert_eq!(label("Документ 1.txt"),Some("Документ 1.txt".into()));
        for x in [r"C:\Private\secret.txt",r"\\server\share", "https://site.test/a", "a/b", "file:target", "evil\u{202e}txt", "x\n", ""]{assert!(label(x).is_none());}
        assert!(label(&"a".repeat(129)).is_none());
        assert!(Read::labels(["One".into(),"One".into(),"Two".into(),"/path".into(),"Three".into(),"ignored".into()])==Read::Labels(vec!["One".into(),"Two".into(),"Three".into()]));
    }
    #[test]
    fn only_one_exact_current_menu_result_and_no_history_after_retirement(){
        let a=target("A.App",'a');let changed=target("A.App",'b');let mut view=Session::default();assert!(view.active(1,2).is_none());
        let old=view.begin(a.clone(),2,9,7).unwrap();assert!(view.active(old.serial,2).unwrap().1.is_none());
        let next=view.begin(a,2,9,7).unwrap();assert_ne!(old,next);
        assert!(!view.accept(&old,true,Some(5),Read::Disabled));assert!(!view.accept(&next,false,Some(5),Read::Disabled));
        for stale in [Request{target:changed,..next.clone()},Request{monitor:5,..next.clone()},Request{input:3,..next.clone()},Request{epoch:8,..next.clone()}]{assert!(!view.accept(&stale,true,Some(5),Read::Disabled));}
        assert!(view.accept(&next,true,Some(5),Read::Labels(vec!["file".into(),"/unsafe".into()])));assert!(view.active(next.serial,2).unwrap().1==Some(&Read::Labels(vec!["file".into()])));
        assert!(!view.accept(&next,true,Some(5),Read::Disabled));view.retire();assert!(view.active(next.serial,2).is_none());assert!(!view.accept(&next,true,Some(5),Read::Unavailable));
    }
}
