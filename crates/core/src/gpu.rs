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

/// Exact, process-local receipt for an explicit adapter choice from Settings.
/// The identity is never serialized; Config retains only the model signature.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Pick {Automatic,Card{ id:crate::gpu_metrics::AdapterId,key:Adapter }}
impl Pick {
    pub fn selection(self)->Selection{match self{Self::Automatic=>Selection::Automatic,Self::Card{key,..}=>Selection::Card(key)}}
    pub fn explicit(self)->Option<(Adapter,crate::gpu_metrics::AdapterId)>{match self{Self::Automatic=>None,Self::Card{id,key}=>Some((key,id))}}
}
#[derive(Clone,Copy,PartialEq,Eq)]
pub struct Select {revision:u64,pub monitor:isize,pub lease:Option<u64>,expected:Selection,pub pick:Pick}
impl std::fmt::Debug for Select {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {f.write_str("GpuSelect(<local receipt>)")}
}
impl Select {
    pub fn bind(revision:u64,monitor:isize,lease:Option<u64>,expected:Selection,pick:Pick,
        cards:impl Iterator<Item=(crate::gpu_metrics::AdapterId,Adapter)>)->Option<Self>{
        if revision==0||revision==u64::MAX||monitor==0||lease.is_some_and(|l|l==0||l==u64::MAX)||expected==pick.selection(){return None;}
        if let Pick::Card{id,key}=pick{
            if lease.is_none(){return None;}
            let (mut ids,mut keys,mut exact)=(0,0,0);
            for (at,model) in cards {
                ids+=usize::from(at==id);keys+=usize::from(model==key);exact+=usize::from(at==id&&model==key);
            }
            if (ids,keys,exact)!=(1,1,1){return None;}
        }
        Some(Self{revision,monitor,lease,expected,pick})
    }
    pub fn current(self,revision:u64,monitor:isize,lease:Option<u64>,expected:Selection,
        cards:impl Iterator<Item=(crate::gpu_metrics::AdapterId,Adapter)>)->bool{
        Self::bind(revision,monitor,lease,expected,self.pick,cards)==Some(self)
    }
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
    explicit:Option<u64>,
    bound:Option<u64>,
    blocked:bool,
}
impl FixedChoice{
    pub fn mode(&mut self,mode:Selection,explicit:Option<u64>){
        let explicit=if mode==Selection::Automatic{None}else{explicit};
        if self.mode!=mode||self.explicit!=explicit{
            self.mode=mode;self.explicit=explicit;self.bound=explicit;self.blocked=false;
        }
    }
    pub fn resolve(&mut self,mode:Selection,explicit:Option<u64>,auto:Option<u64>,cards:impl Iterator<Item=(Adapter,u64)>)->Option<u64>{
        self.mode(mode,explicit);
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
    assert_eq!(f.resolve(mode,None,Some(2),[(a,1),(b,2)].into_iter()),Some(1));
    // Same model on a different live LUID is not the selected adapter.
    assert_eq!(f.resolve(mode,None,Some(2),[(a,3),(b,2)].into_iter()),None);
    assert_eq!(f.resolve(mode,None,Some(2),[(a,1),(b,2)].into_iter()),None);
    f.mode(Selection::Automatic,None);
    assert_eq!(f.resolve(mode,None,None,[(a,3)].into_iter()),Some(3));
    assert_eq!(f.resolve(mode,None,None,[(a,3),(a,4)].into_iter()),None);
    assert_eq!(f.resolve(mode,None,None,[(a,3)].into_iter()),None);
}
#[test]
fn exact_gpu_selection_rejects_recycled_names_views_and_ambiguous_live_signatures(){
    use crate::gpu_metrics::AdapterId;
    let x=AdapterId::from_windows(0,1).unwrap();let y=AdapterId::from_windows(0,2).unwrap();
    let a=Adapter([1,2,3,4]);let b=Adapter([4,3,2,1]);let pick=Pick::Card{id:x,key:a};
    let cards=[(x,a),(y,b)];let edit=Select::bind(7,11,Some(9),Selection::Automatic,pick,cards.into_iter()).unwrap();
    let current=|revision,monitor,lease,expected,cards:Vec<_>|edit.current(revision,monitor,lease,expected,cards.into_iter());
    assert!(current(7,11,Some(9),Selection::Automatic,vec![(y,b),(x,a)]));
    assert!(!current(8,11,Some(9),Selection::Automatic,cards.to_vec()));
    assert!(!current(7,22,Some(9),Selection::Automatic,cards.to_vec()));
    assert!(!current(7,11,Some(10),Selection::Automatic,cards.to_vec()));
    assert!(!current(7,11,None,Selection::Automatic,cards.to_vec()));
    assert!(!current(7,11,Some(9),Selection::Automatic,vec![(x,b),(y,a)]));
    assert!(!current(7,11,Some(9),Selection::Automatic,vec![(x,a),(y,a)]));
    assert!(!current(7,11,Some(9),Selection::Automatic,vec![(x,a),(x,b)]));
    assert!(!current(7,11,Some(9),Selection::Card(b),cards.to_vec()));
    let auto=Select::bind(7,11,None,Selection::Card(a),Pick::Automatic,std::iter::empty()).unwrap();
    assert!(auto.current(7,11,None,Selection::Card(a),std::iter::empty()));
    assert!(!auto.current(8,11,None,Selection::Card(a),std::iter::empty()));
    assert!(Select::bind(u64::MAX,11,Some(9),Selection::Automatic,pick,cards.into_iter()).is_none());
}
#[test]
fn explicit_luid_cannot_bind_a_same_model_replacement_before_the_next_sample(){
    let a=Adapter([1,2,3,4]);let mode=Selection::Card(a);let mut f=FixedChoice::default();
    assert_eq!(f.resolve(mode,Some(11),None,[(a,22)].into_iter()),None);
    assert_eq!(f.resolve(mode,Some(11),None,[(a,11)].into_iter()),None,"loss blocks until another explicit selection");
    f.mode(Selection::Automatic,None);
    assert_eq!(f.resolve(mode,Some(22),None,[(a,22)].into_iter()),Some(22));
    assert_eq!(f.resolve(mode,Some(22),None,[(a,33)].into_iter()),None);
    assert_eq!(f.resolve(mode,Some(22),None,[(a,22)].into_iter()),None);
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
