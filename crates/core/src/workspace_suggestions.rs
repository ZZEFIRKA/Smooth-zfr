//! Opt-in, local, preview-only workspace suggestions. A rule contains only
//! an exact logical display layout and the digest/name of an EXISTING saved
//! workspace; it has no executable, routing, pin or account payload.
use crate::{config::Config,workspace::{Workspace,valid_name}};
use serde::{Deserialize,Serialize};
use std::{collections::{HashMap,HashSet},fmt,sync::Arc};

pub const MAX_RULES:usize=12;
const MAX_DISPLAYS:usize=16;
const MAX_PROFILE_BYTES:usize=1<<20;
fn plain(s:&str)->bool{!s.trim().is_empty()&&s.len()<=128&&!s.chars().any(|c|c.is_control()||matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))}
fn profile_name(s:&str)->bool{valid_name(s)&&plain(s)}
fn valid_digest(s:&str)->bool{s.len()==64&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))}

/// The exact observed Windows logical display name, primary flag and geometry.
/// The persistent signature is not a hardware/EDID identity.
#[derive(Clone,PartialEq,Eq,Hash,Serialize,Deserialize)]
pub struct Display {
    pub name:String,pub primary:bool,pub x:i32,pub y:i32,pub w:i32,pub h:i32,pub scale_bits:u32,
}
impl Display{
    fn valid(&self)->bool{
        plain(&self.name)&&self.w>0&&self.h>0&&self.w<=32768&&self.h<=32768&&
            (0.5..=8.0).contains(&f32::from_bits(self.scale_bits))
    }
}
#[derive(Clone,PartialEq,Eq,Hash,Serialize,Deserialize)]
pub struct Signature(Vec<Display>);
impl fmt::Debug for Signature{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.debug_struct("DisplaySignature").field("count",&self.0.len()).finish_non_exhaustive()}
}
impl Signature{
    fn valid(&self)->bool{
        let d=&self.0;
        !d.is_empty()&&d.len()<=MAX_DISPLAYS&&d.iter().filter(|v|v.primary).count()==1&&
            d.iter().all(Display::valid)&&d.windows(2).all(|p|p[0].name<p[1].name)&&
            d.iter().map(|v|v.name.to_ascii_lowercase()).collect::<HashSet<_>>().len()==d.len()
    }
    pub fn count(&self)->usize{self.0.len()}
    pub fn displays(&self)->impl Iterator<Item=&Display>{self.0.iter()}
}
#[derive(Clone,PartialEq,Eq)]
pub struct Observation{signature:Signature,epoch:u64,handles:Vec<isize>}
impl Observation{
    /// Call with the FULL connected native set, not just visible overlays.
    /// Handles are transient proof and never serialized into a rule.
    pub fn new(epoch:u64,mut rows:Vec<(isize,Display)>)->Option<Self>{
        if epoch==u64::MAX||rows.len()>MAX_DISPLAYS||rows.iter().any(|(id,_)|*id==0)||
            rows.iter().map(|(id,_)|*id).collect::<HashSet<_>>().len()!=rows.len(){return None;}
        rows.sort_by(|a,b|a.1.name.cmp(&b.1.name));
        let (handles,displays)=rows.into_iter().unzip();let signature=Signature(displays);
        signature.valid().then_some(Self{signature,epoch,handles})
    }
    pub fn signature(&self)->&Signature{&self.signature}
}
impl fmt::Debug for Observation{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.debug_struct("DisplayObservation").field("count",&self.signature.count()).finish_non_exhaustive()}
}

fn fingerprint(profile:&Workspace,sha:&impl Fn(&[u8])->String)->Option<String>{
    if profile!=profile{return None;}
    let text=toml::to_string(profile).ok()?;
    if text.len()>MAX_PROFILE_BYTES{return None;}
    let bytes=[b"smooth-workspace-suggestion-v1\0".as_slice(),text.as_bytes()].concat();
    let digest=sha(&bytes);valid_digest(&digest).then_some(digest)
}
#[derive(Clone,PartialEq,Eq,Serialize,Deserialize)]
pub struct Rule{signature:Signature,workspace:String,digest:String}
impl Rule{
    fn valid(&self)->bool{self.signature.valid()&&profile_name(&self.workspace)&&valid_digest(&self.digest)}
    pub fn signature(&self)->&Signature{&self.signature}
    pub fn workspace(&self)->&str{&self.workspace}
    pub fn profile_current(&self,cfg:&Config,sha:&impl Fn(&[u8])->String)->bool{
        self.valid()&&cfg.workspaces.get(&self.workspace).and_then(|p|fingerprint(p,sha)).as_deref()==Some(self.digest.as_str())
    }
}
impl fmt::Debug for Rule{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.write_str("WorkspaceSuggestionRule(<redacted>)")}
}
#[derive(Clone,Debug,Default,PartialEq,Eq,Serialize,Deserialize)]
#[serde(default)]
pub struct Settings{pub enabled:bool,rules:Vec<Rule>}
impl Settings{
    pub fn is_default(&self)->bool{!self.enabled&&self.rules.is_empty()}
    pub fn rules(&self)->&[Rule]{&self.rules}
    pub fn repair(&mut self){
        let mut counts=HashMap::<Signature,usize>::new();
        for rule in self.rules.iter().filter(|r|r.valid()){*counts.entry(rule.signature.clone()).or_default()+=1;}
        self.rules.retain(|r|r.valid()&&counts.get(&r.signature)==Some(&1));self.rules.truncate(MAX_RULES);
    }
    pub fn matched(&self,obs:&Observation)->Option<&Rule>{
        let mut r=self.rules.iter().filter(|r|r.signature==obs.signature);
        let found=r.next()?;(r.next().is_none()&&found.valid()).then_some(found)
    }
    pub fn remove(&mut self,rule:&Rule)->bool{
        let before=self.rules.len();self.rules.retain(|r|r!=rule);before!=self.rules.len()
    }
    fn can_bind(&self,obs:&Observation)->bool{
        self.enabled&&(self.matched(obs).is_some()||(!self.rules.iter().any(|r|r.signature==obs.signature)&&self.rules.len()<MAX_RULES))
    }
}

#[derive(Clone,PartialEq)]
pub struct Binding{obs:Observation,revision:u64,expected:Option<Rule>,rule:Rule,profile:Arc<Workspace>}
impl Binding{
    pub fn new(cfg:&Config,obs:&Observation,name:&str,revision:u64,sha:&impl Fn(&[u8])->String)->Option<Self>{
        if !profile_name(name)||!revision_valid(revision)||!cfg.workspace_suggestions.can_bind(obs){return None;}
        let profile=cfg.workspaces.get(name)?;
        let rule=Rule{signature:obs.signature.clone(),workspace:name.into(),digest:fingerprint(profile,sha)?};
        let expected=cfg.workspace_suggestions.matched(obs).cloned();
        (expected.as_ref()!=Some(&rule)).then_some(Self{obs:obs.clone(),revision,expected,rule,profile:Arc::new(profile.clone())})
    }
    fn current(&self,cfg:&Config,obs:Option<&Observation>,revision:u64)->bool{
        revision_valid(revision)&&revision==self.revision&&obs==Some(&self.obs)&&cfg.workspace_suggestions.can_bind(&self.obs)&&
            cfg.workspace_suggestions.matched(&self.obs)==self.expected.as_ref()&&cfg.workspaces.get(&self.rule.workspace)==Some(self.profile.as_ref())
    }
    pub fn apply_proven(&self,cfg:&mut Config)->bool{
        if !self.current(cfg,Some(&self.obs),self.revision){return false;}
        let settings=&mut cfg.workspace_suggestions;
        if let Some(old)=&self.expected{settings.remove(old);}
        settings.rules.push(self.rule.clone());true
    }
}
#[derive(Clone,PartialEq,Eq)]
pub struct Dismissed{obs:Observation,rule:Rule}
impl Dismissed{
    pub fn current(obs:&Observation,rule:&Rule)->Self{Self{obs:obs.clone(),rule:rule.clone()}}
    /// A failed/incomplete scan is not evidence that the user changed
    /// displays. Keep a dismissal until a DIFFERENT proved observation.
    pub fn same_observation(&self,obs:&Observation)->bool{&self.obs==obs}
}
#[derive(Clone,PartialEq)]
pub struct Preview{obs:Observation,revision:u64,rule:Rule,before:Arc<Workspace>,target:Arc<Workspace>}
impl Preview{
    pub fn new(cfg:&Config,obs:&Observation,revision:u64,sha:&impl Fn(&[u8])->String)->Option<Self>{
        if !revision_valid(revision)||!cfg.workspace_suggestions.enabled{return None;}
        let rule=cfg.workspace_suggestions.matched(obs)?;
        if !rule.profile_current(cfg,sha){return None;}
        let target=cfg.workspaces.get(rule.workspace())?;
        let before=Workspace::capture(cfg);
        if &before==target||Workspace::exact_switch(cfg,rule.workspace()).is_none(){return None;}
        Some(Self{obs:obs.clone(),revision,rule:rule.clone(),before:Arc::new(before),target:Arc::new(target.clone())})
    }
    pub fn workspace(&self)->&str{self.rule.workspace()}
    pub fn summary(&self)->(crate::config::Edge,bool,usize){self.target.display_summary()}
    pub fn mount(&self)->crate::config::Mount{self.target.display_mount()}
    pub fn dismissed(&self)->Dismissed{Dismissed::current(&self.obs,&self.rule)}
    fn current(&self,cfg:&Config,obs:Option<&Observation>,revision:u64)->bool{
        revision_valid(revision)&&revision==self.revision&&obs==Some(&self.obs)&&cfg.workspace_suggestions.enabled&&
            cfg.workspace_suggestions.matched(&self.obs)==Some(&self.rule)&&cfg.workspaces.get(self.workspace())==Some(self.target.as_ref())&&
            &Workspace::capture(cfg)==self.before.as_ref()&&self.target!=self.before
    }
    /// Only after the current native observation and rendered explicit Apply
    /// have been proved. A scratch workspace switch catches incompatible
    /// saved data/repair; never apply an unpreviewed repaired layout.
    pub fn apply_proven(&self,cfg:&mut Config)->bool{
        if !self.current(cfg,Some(&self.obs),self.revision){return false;}
        let Some(next)=Workspace::exact_switch(cfg,self.workspace())else{return false;};
        *cfg=next;true
    }
}
fn revision_valid(rev:u64)->bool{rev!=0&&rev!=u64::MAX}
#[derive(Clone,PartialEq)]
pub enum Action{Toggle{before:bool,revision:u64},Bind(Binding),Apply(Preview),Dismiss(Preview),Remove{rule:Rule,revision:u64}}
impl fmt::Debug for Action{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.write_str(match self{Self::Toggle{..}=>"SuggestionToggle",Self::Bind(_)=>"SuggestionBind(<redacted>)",Self::Apply(_)=>"SuggestionApply(<redacted>)",Self::Dismiss(_)=>"SuggestionDismiss(<redacted>)",Self::Remove{..}=>"SuggestionRemove(<redacted>)"})}
}
impl Action{
    pub fn observation(&self)->Option<&Observation>{match self{Self::Bind(b)=>Some(&b.obs),Self::Apply(p)|Self::Dismiss(p)=>Some(&p.obs),_=>None}}
    pub fn current(&self,cfg:&Config,obs:Option<&Observation>,rev:u64,dismissed:Option<&Dismissed>)->bool{
        if !revision_valid(rev){return false;}
        match self{
            Self::Toggle{before,revision}=>*revision==rev&&*before==cfg.workspace_suggestions.enabled,
            Self::Bind(b)=>b.current(cfg,obs,rev),
            Self::Apply(p)|Self::Dismiss(p)=>p.current(cfg,obs,rev)&&dismissed!=Some(&p.dismissed()),
            Self::Remove{rule,revision}=>*revision==rev&&cfg.workspace_suggestions.rules().contains(rule),
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::config::{BatteryPin,Edge,IslandAnchor,Island,Lang,DisplayPanels};
    use std::hash::{DefaultHasher,Hash,Hasher};
    fn sha(bytes:&[u8])->String{let mut h=DefaultHasher::new();bytes.hash(&mut h);format!("{:064x}",h.finish())}
    fn screen(name:&str,primary:bool,x:i32,w:i32)->Display{Display{name:name.into(),primary,x,y:0,w,h:1080,scale_bits:1.0f32.to_bits()}}
    fn observed(epoch:u64)->Observation{Observation::new(epoch,vec![(1,screen("DISPLAY1",true,0,1920)),(2,screen("DISPLAY2",false,1920,2560))]).unwrap()}
    fn fixture()->Config{
        let mut c=Config::default();c.bar.edge=Edge::Top;c.bar.all_screens=false;c.bar.set_anchor(Island::Status,IslandAnchor::Left);c.repair();c.save_workspace("Docked".into());
        c.bar.edge=Edge::Bottom;c.bar.all_screens=true;c.bar.set_anchor(Island::Status,IslandAnchor::Right);
        c.bar.pins=Some(vec!["fixture-dock-pin".into()]);c.bar.start_pins=Some(vec!["fixture-start-pin".into()]);
        c.bar.battery_pins.push(BatteryPin{name:"Mouse".into(),id:Some("fixture-device".into())});
        c.bar.displays.insert("offline".into(),DisplayPanels::apps_and_time());
        c.general.elevated_input=true;c.general.show_app_audio_routing=true;c.general.language=Lang::Ru;
        c.feeds.calendars.push("https://example.test/fixture-private.ics".into());c.feeds.github="fixture-account".into();c.repair();c
    }
    fn bind(c:&mut Config,obs:&Observation,rev:u64){
        c.workspace_suggestions.enabled=true;
        let binding=Binding::new(c,obs,"Docked",rev,&sha).unwrap();assert!(binding.apply_proven(c));
    }
    #[test]
    fn full_exact_topology_is_order_independent_but_not_partial_ambiguous_or_unknown(){
        let both=observed(3);let reverse=Observation::new(3,vec![(2,screen("DISPLAY2",false,1920,2560)),(1,screen("DISPLAY1",true,0,1920))]).unwrap();assert_eq!(both,reverse);
        let one=Observation::new(3,vec![(1,screen("DISPLAY1",true,0,1920))]).unwrap();assert_ne!(both.signature(),one.signature());
        let renamed=Observation::new(3,vec![(1,screen("DISPLAY1",true,0,1920)),(2,screen("DISPLAY2",false,1919,2560))]).unwrap();assert_ne!(both,renamed);
        let mut bad=screen("DISPLAY2",false,1920,2560);bad.scale_bits=f32::NAN.to_bits();
        for rows in [vec![],vec![(0,screen("DISPLAY1",true,0,1920))],vec![(1,screen("DISPLAY1",true,0,1920)),(1,screen("DISPLAY2",false,1920,2560))],vec![(1,screen("DISPLAY1",true,0,1920)),(2,screen("display1",false,1920,2560))],vec![(1,screen("DISPLAY1",false,0,1920))],vec![(1,screen("DISPLAY1",true,0,1920)),(2,bad.clone())]]{assert!(Observation::new(3,rows).is_none());}
        assert!(Observation::new(u64::MAX,vec![(1,screen("DISPLAY1",true,0,1920))]).is_none());
    }
    #[test]
    fn default_off_binding_and_preview_never_apply_without_explicit_action(){
        let mut c=fixture();let obs=observed(4);let original=c.clone();
        assert!(c.workspace_suggestions.is_default());assert!(Binding::new(&c,&obs,"Docked",1,&sha).is_none());assert!(Preview::new(&c,&obs,1,&sha).is_none());assert_eq!(c,original);
        bind(&mut c,&obs,2);let bound=c.clone();let plan=Preview::new(&c,&obs,3,&sha).unwrap();assert_eq!(c,bound);
        assert_eq!(plan.workspace(),"Docked");assert_eq!(plan.summary().0,Edge::Top);
        assert!(Action::Apply(plan.clone()).current(&c,Some(&obs),3,None));
        assert!(plan.apply_proven(&mut c));assert_eq!(c.bar.edge,Edge::Top);assert!(!c.bar.all_screens);
        assert_eq!(c.bar.pins,bound.bar.pins);assert_eq!(c.bar.start_pins,bound.bar.start_pins);assert_eq!(c.bar.battery_pins,bound.bar.battery_pins);
        assert_eq!(c.bar.displays,bound.bar.displays);assert_eq!(c.feeds,bound.feeds);
        assert!(c.general.elevated_input&&c.general.show_app_audio_routing);assert_eq!(c.general.language,Lang::Ru);
        assert_eq!(c.workspace_suggestions,bound.workspace_suggestions);assert_eq!(c.workspaces,bound.workspaces);
        c.undo_workspace();assert_eq!(c,bound);
    }
    #[test]
    fn stale_topology_revision_target_current_layout_and_dismissal_fail_closed(){
        let mut c=fixture();let obs=observed(1);bind(&mut c,&obs,1);
        let plan=Preview::new(&c,&obs,2,&sha).unwrap();let act=Action::Apply(plan.clone());
        let before=c.clone();let reconnect=observed(2);let dismiss=plan.dismissed();
        assert!(dismiss.same_observation(&obs));assert!(!dismiss.same_observation(&reconnect));
        assert!(!act.current(&c,Some(&reconnect),2,None));assert!(!act.current(&c,Some(&obs),3,None));assert!(!act.current(&c,Some(&obs),2,Some(&dismiss)));
        let fresh=Preview::new(&c,&reconnect,3,&sha).unwrap();assert!(Action::Apply(fresh).current(&c,Some(&reconnect),3,Some(&dismiss)));
        c.bar.panel_gap=17;let edited=c.clone();assert!(!plan.apply_proven(&mut c));assert_eq!(c,edited);
        c=before.clone();c.save_workspace("Docked".into());assert!(Preview::new(&c,&obs,4,&sha).is_none());assert!(!plan.apply_proven(&mut c));
        c=before.clone();c.workspaces.remove("Docked");assert!(!act.current(&c,Some(&obs),2,None));
        c=before.clone();c.workspace_suggestions.enabled=false;assert!(Preview::new(&c,&obs,4,&sha).is_none());assert!(!plan.apply_proven(&mut c));assert_eq!(c.workspace_suggestions.rules().len(),1);
    }
    #[test]
    fn durable_rules_contain_only_workspace_digest_and_logical_geometry_and_repair_ambiguity(){
        let mut c=fixture();let obs=observed(2);bind(&mut c,&obs,3);let saved=c.workspace_suggestions.clone();
        let rules=toml::to_string(&saved).unwrap();for private in ["fixture-account","fixture-private","fixture-device","fixture-dock-pin","fixture-start-pin"]{assert!(!rules.contains(private));}
        let text=toml::to_string_pretty(&c).unwrap();let c2=Config::parse(&text);assert_eq!(c2.workspace_suggestions,saved);assert!(Preview::new(&c2,&obs,4,&sha).is_some());
        let mut duplicate=saved.clone();duplicate.rules.push(saved.rules[0].clone());duplicate.repair();assert!(duplicate.rules.is_empty());
        let mut wrong=saved.clone();wrong.rules[0].digest="not-a-digest".into();wrong.repair();assert!(wrong.rules.is_empty());
        let mut too_many=fixture();too_many.workspace_suggestions.enabled=true;
        for n in 0..MAX_RULES{let o=Observation::new(1,vec![(1,screen(&format!("DISPLAY{n}"),true,0,1920))]).unwrap();let b=Binding::new(&too_many,&o,"Docked",1,&sha).unwrap();assert!(b.apply_proven(&mut too_many));}
        assert_eq!(too_many.workspace_suggestions.rules().len(),MAX_RULES);assert!(Binding::new(&too_many,&obs,"Docked",1,&sha).is_none());
    }
}
