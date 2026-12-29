//! Graphics cards: how busy they are and who works them, from how long each of their engines ran for each program.
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

/// DXGI model signature, not a serial number. LUIDs identify an actual
/// adapter within a Windows boot; a saved preference matches only a unique
/// currently enumerated model, never a particular physical device across boots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Adapter(pub [u32; 4]);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Selection {
    #[default]
    Automatic,
    Card(Adapter),
}
pub fn automatic(selection: &Selection) -> bool {
    *selection == Selection::Automatic
}

/// A fixed choice must still identify precisely one card. Identical signatures
/// are ambiguous, including after a hardware change.
pub fn selected<T: Copy>(selection: Selection, auto: Option<T>, cards: impl Iterator<Item = (Adapter, T)>) -> Option<T> {
    let Selection::Card(key) = selection else { return auto };
    let mut matched = cards.filter_map(|(id, value)| (id == key).then_some(value));
    let first = matched.next()?;
    matched.next().is_none().then_some(first)
}

/// Which currently measured card represents an automatic aggregate view.
/// Unknown load is neither zero nor evidence of sleeping hardware.
#[derive(Default)]
pub struct Choice {
    now: Option<u64>,
    usual: HashMap<u64, f32>,
}
impl Choice {
    pub fn next(&mut self, cards: &[(u64, Option<f32>)]) -> Option<u64> {
        self.usual = cards.iter().filter_map(|(id, v)|{
            let v=v.filter(|v|v.is_finite()&&(0.0..=1.0).contains(v))?;
            Some((*id,self.usual.get(id).map_or(v,|was|was*0.7+v*0.3)))
        }).collect();
        let usual = |id: u64| self.usual[&id];
        let best = cards.iter().map(|c| c.0).filter(|id|self.usual.contains_key(id))
            .reduce(|a,b|if usual(b)>usual(a){b}else{a});
        let Some(best)=best else{self.now=None;return None;};
        let stays=|now:&u64|self.usual.get(now).is_some_and(|v|usual(best)<if *v<0.01{0.01}else{v+0.1});
        self.now=Some(self.now.filter(stays).unwrap_or(best));
        self.now
    }
}

/// Runtime-only binding of the saved model preference to its first exactly
/// identified LUID. Retained across panel/visibility leases in this process;
/// a disappeared, replaced or ambiguous match cannot silently rebind until
/// the user explicitly changes the selection (e.g. Automatic then model).
#[derive(Clone,Default)]
pub struct FixedChoice{
    mode:Selection,
    bound:Option<u64>,
    blocked:bool,
}
impl FixedChoice{
    pub fn mode(&mut self,mode:Selection){
        if self.mode!=mode{self.mode=mode;self.bound=None;self.blocked=false;}
    }
    pub fn resolve(&mut self,mode:Selection,auto:Option<u64>,cards:impl Iterator<Item=(Adapter,u64)>)->Option<u64>{
        self.mode(mode);
        if mode==Selection::Automatic{return auto;}
        if self.blocked{return None;}
        let candidate=selected(mode,None,cards);
        match (self.bound,candidate){
            (None,Some(id))=>{self.bound=Some(id);Some(id)},
            (Some(old),Some(id)) if old==id=>Some(id),
            _=>{self.blocked=true;None},
        }
    }
}

/// How busy each card was lately. Another one can stand for all at any time, and it has its own past.
#[derive(Default)]
pub struct Past(HashMap<u64, VecDeque<f32>>);
impl Past {
    /// One more reading of all cards. Of each the last `n` are kept, and nothing of one that is gone.
    pub fn next(&mut self, cards: impl Iterator<Item = (u64, f32)>, n: usize) {
        let mut was = std::mem::take(&mut self.0);
        for (id, load) in cards.filter(|(_,v)|v.is_finite()&&(0.0..=1.0).contains(v)) {
            let mut loads = was.remove(&id).unwrap_or_default();
            loads.push_back(load);
            while loads.len() > n {
                loads.pop_front();
            }
            self.0.insert(id, loads);
        }
    }
    pub fn of(&self, card: u64) -> &VecDeque<f32> {
        static NONE: VecDeque<f32> = VecDeque::new();
        self.0.get(&card).unwrap_or(&NONE)
    }
}

#[test]
fn gpu_defaults_preserve_the_old_profile() {
    use crate::config::{Config, Island, PROFILE_FILE};
    let c = Config::parse("[bar]\norder=['cpu','clipboard','pill','apps','status']");
    assert_eq!(PROFILE_FILE, "config.toml");
    assert!(!c.bar.order.contains(&Island::Gpu));
    let text = toml::to_string(&c).unwrap();
    assert!(!text.contains("gpu"));
    let mut chosen = c;
    chosen.bar.gpu = Selection::Card(Adapter([1, 2, 3, 4]));
    chosen.bar.order.push(Island::Gpu);
    assert_eq!(Config::parse(&toml::to_string(&chosen).unwrap()).bar.gpu, chosen.bar.gpu);
}

#[test]
fn fixed_adapter_never_silently_switches() {
    let a = Adapter([1, 2, 3, 4]);
    let b = Adapter([4, 3, 2, 1]);
    assert_eq!(selected(Selection::Card(a), Some(2), [(b, 2), (a, 1)].into_iter()), Some(1));
    assert_eq!(selected(Selection::Card(a), Some(2), [(b, 2)].into_iter()), None);
    assert_eq!(selected(Selection::Card(a), Some(2), [(a, 2), (a, 1)].into_iter()), None);
    assert_eq!(selected(Selection::Automatic, Some(2), [(b, 2), (a, 1)].into_iter()), Some(2));
}

#[test]
fn automatic_choice_does_not_invent_zero_and_unknown_retires_smoothed_value(){
    let mut c=Choice::default();
    assert_eq!(c.next(&[(1,None),(2,None)]),None);
    assert_eq!(c.next(&[(1,Some(0.9)),(2,Some(0.0))]),Some(1));
    assert_eq!(c.next(&[(1,None),(2,Some(0.0))]),Some(2));
    assert_eq!(c.next(&[(1,Some(f32::NAN)),(2,None)]),None);
    assert_eq!(c.next(&[(1,Some(0.0)),(2,Some(0.3))]),Some(2));
}
#[test]
fn fixed_choice_requires_explicit_reselection_after_identity_loss(){
    let a=Adapter([1,2,3,4]);let b=Adapter([4,3,2,1]);let mode=Selection::Card(a);
    let mut f=FixedChoice::default();
    assert_eq!(f.resolve(mode,Some(2),[(a,1),(b,2)].into_iter()),Some(1));
    // Same model on a different live LUID is not the selected adapter.
    assert_eq!(f.resolve(mode,Some(2),[(a,3),(b,2)].into_iter()),None);
    assert_eq!(f.resolve(mode,Some(2),[(a,1),(b,2)].into_iter()),None);
    f.mode(Selection::Automatic);
    assert_eq!(f.resolve(mode,None,[(a,3)].into_iter()),Some(3));
    assert_eq!(f.resolve(mode,None,[(a,3),(a,4)].into_iter()),None);
    assert_eq!(f.resolve(mode,None,[(a,3)].into_iter()),None);
}
#[test]
fn existing_island_accessibility_identity_and_old_rollback_schema_are_unchanged(){
    use crate::{accessibility::{encode,Part,Surface},config::{Config,Island}};
    let old=[Island::Status,Island::Clipboard,Island::Pill,Island::Apps,Island::Memory,
        Island::Cpu,Island::Disk,Island::Network,Island::Ai,Island::Github,Island::ScreenTime,Island::Wallpaper];
    assert_eq!(&Island::ALL[..old.len()],&old);
    for (i,island) in old.into_iter().enumerate(){
        assert_eq!(encode(Surface::Bar(island),Part::Chrome(0)),Some((4+i)<<20));
    }
    let raw=toml::to_string(&Config::default()).unwrap();
    assert!(Config::downgrade_profile(raw.into_bytes()));
    let mut cfg=Config::default();cfg.bar.order.push(Island::Gpu);
    assert!(!Config::downgrade_profile(toml::to_string(&cfg).unwrap().into_bytes()),
        "1.8.3 cannot decode an opted-in GPU island; never drop old neighboring order");
    cfg.bar.order.retain(|i|*i!=Island::Gpu);cfg.bar.gpu=Selection::Card(Adapter([1,2,3,4]));
    assert!(!Config::downgrade_profile(toml::to_string(&cfg).unwrap().into_bytes()));
}
