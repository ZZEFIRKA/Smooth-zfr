//! Explicit additional desktop shortcuts. Fixed Windows gestures remain
//! separate; no arbitrary keys, privileged relay or synthetic replay.
use serde::{Deserialize,Serialize};

#[derive(Clone,Copy,Debug,PartialEq,Eq,Hash,PartialOrd,Ord)]
pub enum Action{Start,Quick,Tray,Clips,Notifications,Sound}
impl Action{
    pub const ALL:[Self;6]=[Self::Start,Self::Quick,Self::Tray,Self::Clips,Self::Notifications,Self::Sound];
    const fn index(self)->usize{self as usize}
}

/// Only Ctrl+Shift plus an ASCII letter/digit or F1..F12. No Win,
/// Alt/AltGr, Escape, Tab, Delete, system/media keys or layout aliases.
#[derive(Clone,Copy,Debug,PartialEq,Eq,Hash)]
pub struct Chord(u8);
impl Chord{
    pub fn from_vk(vk:u16)->Option<Self>{
        matches!(vk,0x30..=0x39|0x41..=0x5a|0x70..=0x7b).then_some(Self(vk as u8))
    }
    pub fn parse(text:&str)->Option<Self>{
        if text.len()>40||!text.is_ascii(){return None;}
        let mut parts=text.split('+').map(str::trim);
        let a=parts.next()?;
        let b=parts.next()?;
        let target=parts.next()?;
        if parts.next().is_some(){return None;}
        let ctrl=|s:&str|s.eq_ignore_ascii_case("ctrl")||s.eq_ignore_ascii_case("control");
        if !(ctrl(a)&&b.eq_ignore_ascii_case("shift")||ctrl(b)&&a.eq_ignore_ascii_case("shift")){return None;}
        let key=target.to_ascii_uppercase();
        let vk=if key.len()==1{u16::from(key.as_bytes()[0])}
            else{
                let digits=key.strip_prefix('F')?;
                let n=digits.parse::<u16>().ok()?;
                if !(1..=12).contains(&n)||digits!=n.to_string(){return None;}
                0x6f+n
            };
        // A one-character ASCII p..z is normalized above, not a function VK.
        if key.len()==1&&!key.as_bytes()[0].is_ascii_alphanumeric(){return None;}
        Self::from_vk(vk)
    }
    pub fn label(self)->String{
        let target=if self.0>=0x70{format!("F{}",self.0-0x6f)}else{char::from(self.0).to_string()};
        format!("Ctrl+Shift+{target}")
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum BindError{Invalid,Duplicate}

/// Stored strings retain the user's other settings even if an individual
/// mapping is invalid. All authority comes from the strict canonical parser.
#[derive(Clone,Debug,Default,PartialEq,Eq,Serialize,Deserialize)]
#[serde(default)]
pub struct Bindings{
    start:String,quick:String,tray:String,clips:String,notifications:String,sound:String,
}
impl Bindings{
    pub fn text(&self,action:Action)->&str{
        match action{Action::Start=>&self.start,Action::Quick=>&self.quick,Action::Tray=>&self.tray,
            Action::Clips=>&self.clips,Action::Notifications=>&self.notifications,Action::Sound=>&self.sound}
    }
    fn text_mut(&mut self,action:Action)->&mut String{
        match action{Action::Start=>&mut self.start,Action::Quick=>&mut self.quick,Action::Tray=>&mut self.tray,
            Action::Clips=>&mut self.clips,Action::Notifications=>&mut self.notifications,Action::Sound=>&mut self.sound}
    }
    pub fn set(&mut self,action:Action,text:&str)->Result<(),BindError>{
        let text=text.trim();
        if text.is_empty(){self.text_mut(action).clear();return Ok(());}
        let chord=Chord::parse(text).ok_or(BindError::Invalid)?;
        if Action::ALL.into_iter().any(|a|a!=action&&Chord::parse(self.text(a))==Some(chord)){
            return Err(BindError::Duplicate);
        }
        *self.text_mut(action)=chord.label();
        Ok(())
    }
    pub fn effective(&self,allowed:impl Fn(Action)->bool)->Map{
        let raw=Action::ALL.map(|a|Chord::parse(self.text(a)));
        // A manually edited duplicate never arbitrarily selects either
        // function, even when one user's toggle is temporarily disabled.
        Map(Action::ALL.map(|a|raw[a.index()].filter(|v|allowed(a)&&raw.iter().filter(|x|**x==Some(*v)).count()==1)))
    }
    pub fn repair(&mut self){
        let map=self.effective(|_|true);
        for a in Action::ALL{
            *self.text_mut(a)=map.get(a).map(Chord::label).unwrap_or_default();
        }
    }
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub struct Map([Option<Chord>;6]);
impl Map{
    pub const EMPTY:Self=Self([None;6]);
    pub fn get(self,action:Action)->Option<Chord>{self.0[action.index()]}
    pub fn action(self,chord:Chord)->Option<Action>{
        Action::ALL.into_iter().find(|a|self.get(*a)==Some(chord))
    }
    pub fn any(self)->bool{self.0.iter().any(Option::is_some)}
}

/// Raw physical modifier observations plus a current positive Windows
/// modifier sample. A missed/unreadable sample never creates permission.
#[derive(Clone,Copy,Debug,Default)]
pub struct Sample{
    pub ctrl:bool,pub shift:bool,pub alt:bool,pub win:bool,pub target_down:bool,
    pub competing:bool,
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
enum Press{#[default] Idle,Native,Captured}
pub enum Decision<T>{Pass,Keep,Fire(T)}
#[derive(Debug)]
pub struct Capture{
    ctrl:u8,shift:u8,press:[Press;256],held:usize,
}
impl Default for Capture{
    fn default()->Self{Self{ctrl:0,shift:0,press:[Press::Idle;256],held:0}}
}
impl Capture{
    pub fn has_capture(&self)->bool{self.held!=0}
    /// Observe modifiers even for injected records, but revoke rather than
    /// learn physical authority from them. Never alter a physical target's
    /// held disposition in response to a simulated target event.
    pub fn modifier(&mut self,vk:u16,down:bool,injected:bool)->bool{
        let (bits,side)=match vk{
            0x11=>(&mut self.ctrl,1),0xa2=>(&mut self.ctrl,2),0xa3=>(&mut self.ctrl,4),
            0x10=>(&mut self.shift,1),0xa0=>(&mut self.shift,2),0xa1=>(&mut self.shift,4),
            _=>return false,
        };
        if injected{*bits=0;}else if down{*bits|=side;}else{*bits&=!side;}
        true
    }
    /// Only a new physical exact chord can invoke the supplied live
    /// authority check. The initial result owns autorepeat and matching
    /// release across map/game/foreground changes; no synthetic replay.
    pub fn event<T>(&mut self,vk:u16,down:bool,injected:bool,s:Sample,authorize:impl FnOnce(Chord)->Option<T>)->Decision<T>{
        if self.modifier(vk,down,injected)||injected{return Decision::Pass;}
        if !s.ctrl{self.ctrl=0;}
        if !s.shift{self.shift=0;}
        let Some(chord)=Chord::from_vk(vk)else{return Decision::Pass;};
        let slot=&mut self.press[vk as usize];
        if !down{
            if std::mem::take(slot)==Press::Captured{
                self.held-=1;
                // If Windows positively sees a native down (another hook
                // delivered it), its actual release must not be eaten.
                if !s.target_down{return Decision::Keep;}
            }
            return Decision::Pass;
        }
        match *slot{
            // Positive native down is evidence that Windows owns a press
            // now (e.g. another hook delivered it). Never eat its release.
            // A mere denied/zero sample is not such evidence.
            Press::Captured if s.target_down=>{*slot=Press::Native;self.held-=1;return Decision::Pass;},
            Press::Captured=>return Decision::Keep,
            Press::Native=>return Decision::Pass,
            Press::Idle=>{}
        }
        if !s.target_down&&self.ctrl!=0&&self.shift!=0&&s.ctrl&&s.shift&&!s.alt&&!s.win&&!s.competing{
            if let Some(action)=authorize(chord){
                *slot=Press::Captured;self.held+=1;
                return Decision::Fire(action);
            }
        }
        *slot=Press::Native;
        Decision::Pass
    }
    /// A native target was never captured if final current authority failed
    /// before the hook returned. Preserve its native repeat/up pairing.
    pub fn refuse_initial(&mut self,vk:u16){
        if let Some(slot)=self.press.get_mut(vk as usize){
            if *slot==Press::Captured{*slot=Press::Native;self.held-=1;}
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn canonical_safe_binding_and_reservations(){
        let k=Chord::parse(" Shift + control + k ").unwrap();
        assert_eq!(k.label(),"Ctrl+Shift+K");
        for input in ["Ctrl+Shift+F1","ctrl+shift+f12","Ctrl+Shift+0","Ctrl+Shift+Z"]{assert!(Chord::parse(input).is_some());}
        for input in ["Win+K","Alt+Tab","Ctrl+Alt+Del","Ctrl+Shift+Esc","Ctrl+Shift+Tab","Ctrl+K","Ctrl+Shift+F01",
            "Ctrl+Shift+F13","Ctrl+Shift+","Ctrl+Shift+К","Ctrl+Ctrl+K","Ctrl+Shift+K+L","Shift+F10","Ctrl+Shift+Space"]{
            assert!(Chord::parse(input).is_none(),"{input}");
        }
    }
    #[test]
    fn duplicate_or_invalid_changes_preserve_previous_binding(){
        let mut b=Bindings::default();assert!(!b.effective(|_|true).any());
        b.set(Action::Quick,"Ctrl+Shift+K").unwrap();
        b.set(Action::Start,"Ctrl+Shift+F2").unwrap();
        let before=b.clone();
        assert_eq!(b.set(Action::Start,"shift+ctrl+k"),Err(BindError::Duplicate));
        assert_eq!(b.set(Action::Start,"Ctrl+Alt+Delete"),Err(BindError::Invalid));
        assert_eq!(b,before);
        b.set(Action::Quick,"").unwrap();assert_eq!(b.text(Action::Quick),"");
        b.quick="ctrl+shift+f2".into(); // manually conflicting config
        b.clips="Ctrl+Shift+C".into();b.tray="bad".into();
        assert!(!b.effective(|a|a==Action::Start).any());
        b.repair();assert_eq!(b.text(Action::Start),"");assert_eq!(b.text(Action::Quick),"");
        assert_eq!(b.text(Action::Tray),"");assert_eq!(b.text(Action::Clips),"Ctrl+Shift+C");
    }
    fn exact()->Sample{Sample{ctrl:true,shift:true,..Default::default()}}
    fn modifiers(c:&mut Capture){c.modifier(0xa2,true,false);c.modifier(0xa0,true,false);}
    #[test]
    fn physical_target_fires_once_and_keeps_release_after_policy_or_modifiers_change(){
        let mut c=Capture::default();modifiers(&mut c);
        assert!(matches!(c.event(0x4b,true,false,exact(),|_|Some(7)),Decision::Fire(7)));
        assert!(c.has_capture());
        c.modifier(0xa2,false,false);c.modifier(0xa0,false,false);
        assert!(matches!(c.event(0x4b,true,false,Sample::default(),|_|Some(9)),Decision::Keep));
        assert!(matches!(c.event(0x4b,false,true,Sample::default(),|_|Some(9)),Decision::Pass));
        assert!(c.has_capture());
        assert!(matches!(c.event(0x4b,false,false,Sample::default(),|_|Some(9)),Decision::Keep));
        assert!(!c.has_capture());
    }
    #[test]
    fn positive_native_down_retires_capture_but_zero_never_does(){
        let mut c=Capture::default();modifiers(&mut c);
        assert!(matches!(c.event(0x4b,true,false,exact(),|_|Some(1)),Decision::Fire(1)));
        assert!(matches!(c.event(0x4b,true,false,Sample::default(),|_|None::<u8>),Decision::Keep));
        assert!(matches!(c.event(0x4b,true,false,Sample{target_down:true,..exact()},|_|Some(1)),Decision::Pass));
        assert!(!c.has_capture());
        assert!(matches!(c.event(0x4b,false,false,exact(),|_|Some(1)),Decision::Pass));
        modifiers(&mut c);
        assert!(matches!(c.event(0x4b,true,false,exact(),|_|Some(1)),Decision::Fire(1)));
        assert!(matches!(c.event(0x4b,false,false,Sample{target_down:true,..exact()},|_|Some(1)),Decision::Pass));
        assert!(!c.has_capture());
    }

    #[test]
    fn native_press_never_becomes_a_custom_repeat_after_binding_change(){
        let mut c=Capture::default();modifiers(&mut c);
        assert!(matches!(c.event(0x4b,true,false,exact(),|_|None::<u8>),Decision::Pass));
        assert!(matches!(c.event(0x4b,true,false,exact(),|_|Some(1)),Decision::Pass));
        c.event(0x4b,false,false,exact(),|_|Some(1));
        assert!(matches!(c.event(0x4b,true,false,exact(),|_|Some(1)),Decision::Fire(1)));
        c.refuse_initial(0x4b);assert!(!c.has_capture());
        assert!(matches!(c.event(0x4b,false,false,exact(),|_|Some(1)),Decision::Pass));
    }
    #[test]
    fn injected_unobserved_held_or_competing_input_never_acquires(){
        let mut c=Capture::default();
        for sample in [exact(),Sample{target_down:true,..exact()},Sample{alt:true,..exact()},Sample{win:true,..exact()},Sample{competing:true,..exact()}]{
            if sample.target_down||sample.alt||sample.win||sample.competing{modifiers(&mut c);}
            assert!(matches!(c.event(0x4b,true,false,sample,|_|Some(1)),Decision::Pass));
            c.event(0x4b,false,false,sample,|_|Some(1));
        }
        modifiers(&mut c);
        c.modifier(0xa2,true,true); // synthetic modifier invalidates its physical evidence
        assert!(matches!(c.event(0x4b,true,false,exact(),|_|Some(1)),Decision::Pass));
        c.event(0x4b,false,false,exact(),|_|Some(1));
        modifiers(&mut c);
        assert!(matches!(c.event(0x4b,true,true,exact(),|_|Some(1)),Decision::Pass));
        assert!(!c.has_capture());
    }
}
