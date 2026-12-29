//! Optional Shift+left-click on an exact native task launcher. No command
//! construction, executable guessing, permission request or app grouping.
/// WM_LBUTTONDOWN/UP wParam records Shift and Control at the input message.
/// Other mouse buttons and Alt/Win describe different gestures.
const SHIFT:usize=0x0004;
const OTHER:usize=0x0008|0x0002|0x0010|0x0020|0x0040;
pub fn requested(flags:usize,alt_or_win:bool)->bool{flags&SHIFT!=0&&flags&OTHER==0&&!alt_or_win}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Chord {Ordinary,ShiftMouse,UnprovedShift}
pub fn chord(flags:usize,alt_or_win:bool,hardware_class_mouse:bool)->Chord{
    if !requested(flags,alt_or_win){Chord::Ordinary}
    else if hardware_class_mouse{Chord::ShiftMouse}else{Chord::UnprovedShift}
}

fn usable(s:&str)->bool{!s.is_empty()&&s.len()<=4096&&!s.chars().any(char::is_control)&&s.trim()==s}
fn local_file(path:&str,extensions:&[&str])->bool{
    if !usable(path)||!path.as_bytes().first().is_some_and(|b|b.is_ascii_alphabetic())||path.get(1..3)!=Some(":\\"){
        return false;
    }
    let body=&path[3..];
    !body.contains(['/',':','*','?','"','<','>','|'])&&body.split('\\').all(|part|!part.is_empty()&&part!="."&&part!="..")
        &&extensions.iter().any(|ext|body.to_ascii_lowercase().ends_with(ext))
}
/// A catalog row is proof of its existing exact launcher ID, not authority to
/// launch the target path independently. Special/arguments/browser-profile
/// rows and network/URI/unknown identities are intentionally unsupported.
pub fn ordinary_launcher(id:&str,native_id:&str,model:&str,target:&str,args:&str)->bool{
    if !usable(id)||id!=native_id||!args.is_empty()||id.to_ascii_lowercase().starts_with("smooth:"){return false;}
    let local_id=local_file(id,&[".lnk",".exe"]);
    if !local_id&&id.contains([':', '/', '\\','*','?','"','<','>','|']){return false;}
    let package=!local_id&&id.split_once('!').is_some_and(|(family,app)|!family.is_empty()&&!app.is_empty()&&!app.contains('!')&&model.eq_ignore_ascii_case(id));
    local_file(target,&[".exe"])||package&&target.is_empty()
}

/// The exact app, its observed launcher identity and current display-input
/// scope when the mouse was pressed. A matching label is NOT sufficient.
#[derive(Clone,PartialEq,Eq)]
pub struct Proof {pub id:String,pub launcher:[String;5],pub monitor:isize,pub input:isize,pub epoch:u64}
impl Proof{pub fn valid(&self)->bool{self.id==self.launcher[0]&&usable(&self.id)&&self.monitor!=0&&self.input!=0&&self.epoch!=u64::MAX}}
#[derive(Default)]
pub enum Press { #[default] Ordinary, PlainApp, Armed(Proof), Refused }
#[derive(Debug,PartialEq,Eq)]
pub enum Decision {Ordinary,Launch(String),Cancel}
impl Press {
    pub fn begin(enabled:bool,app_button:bool,modifier:Chord,proof:Option<Proof>)->Self{
        if !enabled||!app_button{return Self::Ordinary;}
        match modifier{
            Chord::Ordinary=>Self::PlainApp,
            Chord::ShiftMouse=>proof.filter(Proof::valid).map_or(Self::Refused,Self::Armed),
            Chord::UnprovedShift=>Self::Refused,
        }
    }
    pub fn retire(&mut self){match self{Self::Armed(_)=>*self=Self::Refused,Self::PlainApp=>*self=Self::Ordinary,_=>{}}}
    pub fn moved(&mut self){if matches!(self,Self::Armed(_)){*self=Self::Refused;}}
    pub fn armed(&self)->bool{matches!(self,Self::Armed(_))}
    pub fn finish(self,modifier:Chord,current:Option<Proof>,near:bool,captured:bool)->Decision{
        match self{
            Self::Ordinary=>Decision::Ordinary,
            Self::PlainApp if modifier==Chord::Ordinary=>Decision::Ordinary,
            Self::Armed(p) if modifier==Chord::ShiftMouse&&near&&captured&&current.as_ref()==Some(&p)=>Decision::Launch(p.id),
            _=>Decision::Cancel,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn p()->Proof{Proof{id:"known".into(),launcher:["known".into(),"model".into(),"link".into(),r"C:\Apps\Known.exe".into(),String::new()],monitor:2,input:20,epoch:7}}
    #[test]
    fn exact_message_modifier_not_an_inferred_or_injected_gesture(){
        assert_eq!(chord(SHIFT|1,false,true),Chord::ShiftMouse);assert_eq!(chord(SHIFT,false,true),Chord::ShiftMouse);
        assert_eq!(chord(SHIFT,false,false),Chord::UnprovedShift);assert_eq!(chord(1,false,true),Chord::Ordinary);
        for other in [8,2,16,32,64]{assert_eq!(chord(SHIFT|other,false,true),Chord::Ordinary);}
        assert_eq!(chord(SHIFT,true,true),Chord::Ordinary);
    }
    #[test]
    fn off_and_nonapp_keep_identical_ordinary_actions(){
        for (enabled,app) in [(false,true),(true,false),(false,false)]{
            for m in [Chord::Ordinary,Chord::ShiftMouse,Chord::UnprovedShift]{
                assert_eq!(Press::begin(enabled,app,m,Some(p())).finish(m,None,false,false),Decision::Ordinary);
            }
        }
        assert_eq!(Press::begin(true,true,Chord::Ordinary,None).finish(Chord::Ordinary,None,true,true),Decision::Ordinary);
        assert_eq!(Press::begin(true,true,Chord::Ordinary,None).finish(Chord::ShiftMouse,Some(p()),true,true),Decision::Cancel);
    }
    #[test]
    fn exact_candidate_shift_both_ends_capture_and_click_distance(){
        let arm=||Press::begin(true,true,Chord::ShiftMouse,Some(p()));
        assert_eq!(arm().finish(Chord::ShiftMouse,Some(p()),true,true),Decision::Launch("known".into()));
        assert_eq!(arm().finish(Chord::Ordinary,Some(p()),true,true),Decision::Cancel);
        assert_eq!(arm().finish(Chord::UnprovedShift,Some(p()),true,true),Decision::Cancel);
        assert_eq!(arm().finish(Chord::ShiftMouse,Some(p()),false,true),Decision::Cancel);
        assert_eq!(arm().finish(Chord::ShiftMouse,Some(p()),true,false),Decision::Cancel);
        assert_eq!(Press::begin(true,true,Chord::ShiftMouse,None).finish(Chord::ShiftMouse,Some(p()),true,true),Decision::Cancel);
        let mut moved=arm();moved.moved();assert_eq!(moved.finish(Chord::ShiftMouse,Some(p()),true,true),Decision::Cancel);
        let mut retired=arm();retired.retire();assert_eq!(retired.finish(Chord::ShiftMouse,Some(p()),true,true),Decision::Cancel);
    }
    #[test]
    fn same_visible_name_cannot_inherit_a_changed_launcher_or_display(){
        let arm=||Press::begin(true,true,Chord::ShiftMouse,Some(p()));
        let mut other=p();other.launcher[3]=r"C:\Apps\Other.exe".into();
        for next in [other,Proof{monitor:3,..p()},Proof{input:21,..p()},Proof{epoch:8,..p()},Proof{id:"other".into(),..p()}]{
            assert_eq!(arm().finish(Chord::ShiftMouse,Some(next),true,true),Decision::Cancel);
        }
        assert_eq!(arm().finish(Chord::ShiftMouse,None,true,true),Decision::Cancel);
    }
    #[test]
    fn only_observed_ordinary_native_launchers_are_candidates(){
        let exe=r"C:\Apps\Known.exe";
        assert!(ordinary_launcher("known","known","model",exe,""));
        let lnk=r"C:\Start\Known.lnk";assert!(ordinary_launcher(lnk,lnk,"",exe,""));
        let pkg="Family!App";assert!(ordinary_launcher(pkg,pkg,pkg,"",""));
        assert!(!ordinary_launcher(pkg,pkg,"different","",""));
        assert!(!ordinary_launcher("known","other","model",exe,""));
        assert!(!ordinary_launcher("steam://rungameid/1","steam://rungameid/1","",exe,""));
        assert!(!ordinary_launcher("smooth:unresolved-window:1","smooth:unresolved-window:1","",exe,""));
        assert!(!ordinary_launcher("known","known","model",exe,"--profile-directory=other"));
        for invalid in ["",r"\\server\path.exe",r"C:\..\other.exe",r"C:\other.exe:stream",r"C:\file.lnk","https://example.invalid"]{
            assert!(!ordinary_launcher("known","known","model",invalid,""));
        }
    }
}
