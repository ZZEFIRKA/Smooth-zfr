//! Runtime proof of a named display profile and an exact rendered settings edit.
//! No native enumeration or file operations; callers supply the current topology.
use crate::config::{AppsOn, Bar, DisplayPanels, Island, IslandAnchor};
use crate::status_order::Order;
use std::sync::Arc;

#[derive(Default, Debug)]
pub struct Topology {
    entries: Vec<(isize,String)>,
    generation: u64,
    pending: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    monitor: isize,
    name: String,
    generation: u64,
    previous: Option<DisplayPanels>,
    next: Option<DisplayPanels>,
}

/// Exact current order scope for a rendered Status edit. Monitor handles are
/// only valid within one proved topology; local persistence uses its name.
/// Shared scope also works on a present display without a unique name.
#[derive(Clone,PartialEq,Eq)]
pub struct StatusTarget {
    monitor:isize, name:Option<String>, generation:u64, all_screens:bool,
    independent:bool, previous:Arc<Order>,
}
impl std::fmt::Debug for StatusTarget {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        f.debug_struct("StatusTarget").field("independent",&self.independent).finish_non_exhaustive()
    }
}
impl StatusTarget {
    pub fn monitor(&self)->isize{self.monitor}
    pub fn independent(&self)->bool{self.independent}
    pub fn previous(&self)->&Order{&self.previous}
    /// Call only after status_current() re-proves the current topology and
    /// actual rendered action in the same synchronous UI handler.
    pub fn apply_proven(self,bar:&mut Bar,next:Order)->bool {
        if bar.all_screens!=self.all_screens||next==*self.previous{return false;}
        let local=if bar.all_screens{self.name.as_ref().and_then(|name|bar.displays.get_mut(name)).and_then(|p|p.status_order.as_mut())}else{None};
        if local.is_some()!=self.independent{return false;}
        let order=local.unwrap_or(&mut bar.status_order);
        if order!=self.previous.as_ref(){return false;}
        *order=next;true
    }
}

/// A local grip lease binds the complete current display profile and stable
/// built-in island before capture. It cannot change a shared anchor/order.
#[derive(Clone,PartialEq)]
pub struct LocalAnchorTarget { proof:Edit, island:Island }
impl std::fmt::Debug for LocalAnchorTarget {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        f.debug_struct("LocalAnchorTarget").field("island",&self.island).finish_non_exhaustive()
    }
}
impl LocalAnchorTarget {
    pub fn monitor(&self)->isize{self.proof.monitor}
    pub fn island(&self)->Island{self.island}
    /// The caller still owes current topology, screen geometry and capture.
    pub fn apply_proven(self,bar:&mut Bar,anchor:IslandAnchor)->bool {
        if !bar.order.contains(&self.island){return false;}
        let Some(mut next)=self.proof.previous.clone()else{return false;};
        if next.compact||!next.shows(self.island)||next.anchor_override(self.island).is_none()||
            !next.set_anchor_override(self.island,Some(anchor)){return false;}
        Edit{next:Some(next),..self.proof}.apply_proven(bar)
    }
}

impl Topology {
    /// The topology can stay the same while the Settings sheet retires.
    /// A later identical sheet must not inherit its queued UIA commands.
    pub fn retire_edits(&mut self) {
        if let Some(g)=self.generation.checked_add(1) {self.generation=g;}
        else {self.entries.clear();}
    }
    /// Keep the last presentation for the retiring scene, but freeze edits
    /// until a new current topology has actually been proved.
    pub fn invalidate(&mut self) {self.retire_edits();self.pending=true;}
    pub fn pending(&self)->bool {self.pending}
    pub fn replace(&mut self, entries: Vec<(isize,String)>) {
        self.retire_edits();
        if self.generation!=u64::MAX {self.entries=entries;self.pending=false;}
        else {self.entries.clear();self.pending=true;}
    }
    pub fn entries(&self)->&[(isize,String)] { &self.entries }
    pub fn key(&self, monitor:isize)->Option<&str> {
        if monitor==0 || self.generation==0 || self.generation==u64::MAX {return None;}
        let mut rows=self.entries.iter().filter(|(id,_)|*id==monitor);
        let (_,name)=rows.next()?;
        if rows.next().is_some() || name.trim().is_empty() || name.chars().any(char::is_control) {return None;}
        // Case variants are not a second Windows display identity.
        (self.entries.iter().filter(|(_,n)|n.eq_ignore_ascii_case(name)).count()==1).then_some(name.as_str())
    }
    pub fn matches(&self, entries:&[(isize,String)])->bool {
        !self.pending && self.entries.len()==entries.len() && self.entries.iter().all(|v|entries.iter().filter(|e|*e==v).count()==1)
    }
    pub fn profile<'a>(&self,bar:&'a Bar,monitor:isize)->Option<&'a DisplayPanels> {
        if !bar.all_screens{return None;}
        bar.displays.get(self.key(monitor)?)
    }
    /// Same effective order for bar measurement, paint, drag and settings.
    /// A disconnected/unnamed/disabled profile never steals the shared order.
    pub fn status_order<'a>(&self,bar:&'a Bar,monitor:isize)->&'a Order {
        self.profile(bar,monitor).and_then(|p|p.status_order.as_ref()).unwrap_or(&bar.status_order)
    }
    pub fn status_target(&self,bar:&Bar,monitor:isize)->Option<StatusTarget>{
        if self.pending||self.generation==0||self.generation==u64::MAX||monitor==0||self.entries.iter().filter(|(id,_)|*id==monitor).count()!=1{return None;}
        let independent=self.profile(bar,monitor).is_some_and(|p|p.status_order.is_some());
        Some(StatusTarget{monitor,name:self.key(monitor).map(str::to_owned),generation:self.generation,
            all_screens:bar.all_screens,independent,previous:Arc::new(self.status_order(bar,monitor).clone())})
    }
    pub fn status_current(&self,bar:&Bar,target:&StatusTarget)->bool{
        !self.pending&&self.generation==target.generation&&bar.all_screens==target.all_screens&&
        self.entries.iter().filter(|(id,_)|*id==target.monitor).count()==1&&self.key(target.monitor)==target.name.as_deref()&&
        self.profile(bar,target.monitor).is_some_and(|p|p.status_order.is_some())==target.independent&&
        self.status_order(bar,target.monitor)==target.previous()
    }
    pub fn island_anchor(&self,bar:&Bar,monitor:isize,island:Island)->IslandAnchor {
        let profile=self.profile(bar,monitor);
        if profile.is_some_and(|p|p.compact){
            if island==Island::Status{IslandAnchor::Right}else{IslandAnchor::Center}
        }else{profile.and_then(|p|p.anchor_override(island)).unwrap_or_else(||bar.anchor(island))}
    }
    /// A shared drag may compare only neighbors whose rendered side is the
    /// same shared side. A local-left/global-right panel must not be a fake
    /// next neighbor for another display's shared order.
    pub fn shared_neighbor_anchor(&self,bar:&Bar,monitor:isize,island:Island)->Option<IslandAnchor>{
        if !self.shows(bar,monitor,island)||self.profile(bar,monitor).is_some_and(|p|p.compact){return None;}
        let raw=bar.anchor(island);
        (self.island_anchor(bar,monitor,island)==raw).then_some(raw)
    }
    pub fn local_anchor_target(&self,bar:&Bar,monitor:isize,island:Island)->Option<LocalAnchorTarget>{
        let profile=self.profile(bar,monitor)?;
        if profile.compact||!profile.shows(island)||!bar.order.contains(&island)||profile.anchor_override(island).is_none(){return None;}
        let proof=self.edit(bar,monitor,Some(profile.clone()))?;
        Some(LocalAnchorTarget{proof,island})
    }
    pub fn local_anchor_current(&self,bar:&Bar,target:&LocalAnchorTarget)->bool{
        self.valid(bar,&target.proof)&&bar.order.contains(&target.island)&&
            self.profile(bar,target.monitor()).is_some_and(|p|!p.compact&&p.shows(target.island)&&p.anchor_override(target.island).is_some())
    }
    pub fn shows(&self,bar:&Bar,monitor:isize,island:Island)->bool {
        bar.order.contains(&island) && self.profile(bar,monitor).is_none_or(|p|p.shows(island))
    }
    pub fn own_only(&self,bar:&Bar,monitor:isize,main:isize)->bool {
        self.profile(bar,monitor).is_some_and(|p|p.local_apps) || bar.all_screens &&
            (bar.apps_on==AppsOn::Own || bar.apps_on==AppsOn::MainAndOwn && monitor!=main)
    }
    pub fn keep_local_pins(&self,bar:&Bar,monitor:isize,main:isize)->bool {
        monitor==main && !self.profile(bar,monitor).is_some_and(|p|p.local_apps)
    }
    pub fn edit(&self,bar:&Bar,monitor:isize,next:Option<DisplayPanels>)->Option<Edit> {
        if self.pending || !bar.all_screens{return None;}
        let name=self.key(monitor)?.to_owned();
        let edit=Edit{monitor,generation:self.generation,previous:bar.displays.get(&name).cloned(),name,next};
        edit.initial_order_current(bar).then_some(edit)
    }
    pub fn preset(&self,bar:&Bar,monitor:isize,compact:bool)->Option<Edit> {
        let next=if let Some(current)=self.profile(bar,monitor) {
            let mut next=current.clone();
            if next.compact!=compact {
                // Compact hides non-Apps/Status islands independently of the
                // saved list. Keep that list and the explicit app/Start scope
                // when changing modes; Shared is the explicit profile reset.
                next.compact=compact;
                // Preserve preset clock semantics: a legacy compact entry's
                // true flag cannot distinguish the preset from a custom edit.
                next.time_only=compact;
            }
            next
        }else if compact {DisplayPanels::apps_and_time()}else{DisplayPanels::default()};
        self.edit(bar,monitor,Some(next))
    }
    pub fn valid(&self,bar:&Bar,edit:&Edit)->bool {
        !self.pending && bar.all_screens && self.generation==edit.generation && self.key(edit.monitor)==Some(edit.name.as_str()) &&
            bar.displays.get(&edit.name)==edit.previous.as_ref()&&edit.initial_order_current(bar)
    }
    pub fn apply(&self,bar:&mut Bar,edit:Edit)->bool {
        if !self.valid(bar,&edit){return false;}
        edit.apply_proven(bar)
    }
}
impl Edit {
    fn initial_order_current(&self,bar:&Bar)->bool {
        // Turning independent order on explicitly snapshots the CURRENT
        // shared value. A queued switch cannot resurrect an old shared order.
        self.previous.as_ref().is_some_and(|p|p.status_order.is_some())||
            self.next.as_ref().and_then(|p|p.status_order.as_ref()).is_none_or(|o|o==&bar.status_order)
    }
    /// Only call after current topology, expected old profile and actual UI
    /// action have been re-proved in the same synchronous UI handler.
    pub fn apply_proven(self,bar:&mut Bar)->bool {
        if !bar.all_screens || bar.displays.get(&self.name)!=self.previous.as_ref()||!self.initial_order_current(bar){return false;}
        if let Some(next)=self.next {bar.displays.insert(self.name,next);}
        else {bar.displays.remove(&self.name);}
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    #[test]
    fn explicit_builtin_anchor_edits_only_one_display_and_never_its_status_order(){
        use IslandAnchor::*;let mut c=Config::default();let mut t=Topology::default();
        c.bar.set_anchor(Island::Status,Right);t.replace(vec![(1,"main".into()),(2,"other".into())]);
        let mut profile=DisplayPanels::default();profile.hide_start=true;profile.status_order=Some(c.bar.status_order.clone());
        assert!(profile.set_anchor_override(Island::Status,Some(Center)));
        assert!(!profile.set_anchor_override(Island::TrayGroup(9),Some(Left))); // unstable group IDs
        let e=t.edit(&c.bar,2,Some(profile)).unwrap();assert!(t.apply(&mut c.bar,e));
        let before=c.clone();assert_eq!(t.island_anchor(&c.bar,1,Island::Status),Right);assert_eq!(t.island_anchor(&c.bar,2,Island::Status),Center);
        assert!(t.local_anchor_target(&c.bar,1,Island::Status).is_none());
        let drag=t.local_anchor_target(&c.bar,2,Island::Status).unwrap();assert!(t.local_anchor_current(&c.bar,&drag));
        assert!(drag.clone().apply_proven(&mut c.bar,Left));assert!(!t.local_anchor_current(&c.bar,&drag));
        assert_eq!(t.island_anchor(&c.bar,2,Island::Status),Left);assert_eq!(t.island_anchor(&c.bar,1,Island::Status),Right);
        assert_eq!(t.shared_neighbor_anchor(&c.bar,1,Island::Status),Some(Right));
        assert_eq!(t.shared_neighbor_anchor(&c.bar,2,Island::Status),None,"local-left is not a shared-right neighbor");
        let mut expected=before.clone();expected.bar.displays.get_mut("other").unwrap().set_anchor_override(Island::Status,Some(Left));
        assert_eq!(expected,c); // global order, anchor, pins, profile status order and settings untouched
        let stale=t.local_anchor_target(&c.bar,2,Island::Status).unwrap();
        let mut reset=c.bar.displays["other"].clone();assert!(reset.set_anchor_override(Island::Status,None));
        let e=t.edit(&c.bar,2,Some(reset)).unwrap();assert!(t.apply(&mut c.bar,e));
        assert!(!t.local_anchor_current(&c.bar,&stale));assert_eq!(t.island_anchor(&c.bar,2,Island::Status),Right);
        assert!(c.bar.displays["other"].hide_start&&c.bar.displays["other"].status_order.is_some());
    }
    #[test]
    fn dormant_local_anchors_roundtrip_and_survive_compact_reconnect_and_workspace(){
        use crate::config::{Edge,IslandPosition};use IslandAnchor::*;
        let mut c=Config::default();let mut t=Topology::default();
        t.replace(vec![(1,"main".into()),(2,"other".into())]);
        let mut p=DisplayPanels::default();p.set_anchor_override(Island::Status,Some(Center));p.set_anchor_override(Island::Apps,Some(Left));
        p.anchor_overrides.push(IslandPosition{island:Island::Status,anchor:Right});
        p.anchor_overrides.push(IslandPosition{island:Island::TrayGroup(42),anchor:Right});
        c.bar.displays.insert("other".into(),p);c.repair();
        assert_eq!(c.bar.displays["other"].anchor_overrides.len(),2);
        let text=toml::to_string_pretty(&c).unwrap();let mut c=Config::parse(&text);
        let saved=c.bar.displays.clone();assert_eq!(saved["other"].anchor_override(Island::Status),Some(Center));
        let stale=t.local_anchor_target(&c.bar,2,Island::Status).unwrap();
        c.bar.displays.get_mut("other").unwrap().compact=true;
        assert_eq!(t.island_anchor(&c.bar,2,Island::Status),Right);assert_eq!(t.island_anchor(&c.bar,2,Island::Apps),Center);
        assert!(t.local_anchor_target(&c.bar,2,Island::Status).is_none());assert!(!t.local_anchor_current(&c.bar,&stale));
        assert_eq!(t.shared_neighbor_anchor(&c.bar,2,Island::Status),None,"compact forced anchors are not shared placement neighbors");
        c.bar.displays.get_mut("other").unwrap().compact=false;assert_eq!(c.bar.displays,saved);
        t.invalidate();assert!(!t.local_anchor_current(&c.bar,&stale));
        t.replace(vec![(30,"main".into())]);assert_eq!(c.bar.displays,saved);
        t.replace(vec![(40,"other".into()),(30,"main".into())]);assert_eq!(t.island_anchor(&c.bar,40,Island::Status),Center);assert!(!t.local_anchor_current(&c.bar,&stale));
        c.bar.all_screens=false;assert_eq!(t.island_anchor(&c.bar,40,Island::Status),c.bar.anchor(Island::Status));c.bar.all_screens=true;
        c.save_workspace("one".into());c.bar.edge=Edge::Top;c.bar.set_anchor(Island::Status,Left);
        c.switch_workspace("one");assert_eq!(c.bar.displays,saved);c.undo_workspace();assert_eq!(c.bar.displays,saved);
        t.replace(vec![(40,"other".into()),(41,"OTHER".into())]);assert_eq!(t.island_anchor(&c.bar,40,Island::Status),c.bar.anchor(Island::Status));
        assert!(t.local_anchor_target(&c.bar,40,Island::Status).is_none());assert_eq!(c.bar.displays,saved);
    }
    #[test]
    fn effective_local_anchors_feed_bounded_layout_and_keep_shared_order(){
        use crate::layout::{anchored_row,grow,Item};use IslandAnchor::*;
        let mut b=Bar::default();let mut t=Topology::default();t.replace(vec![(1,"main".into()),(2,"other".into())]);
        b.set_anchor(Island::Status,Right);let mut p=DisplayPanels::default();p.set_anchor_override(Island::Status,Some(Left));b.displays.insert("other".into(),p);
        let items=[Item{kind:Island::Status,w:60.},Item{kind:Island::Pill,w:100.},Item{kind:Island::Apps,w:120.}];
        for width in [640.,1024.,3440.] {
            let main=anchored_row(&items,width,8.,8.,|i|t.island_anchor(&b,1,i));
            let local=anchored_row(&items,width,8.,8.,|i|t.island_anchor(&b,2,i));
            let a=main.iter().find(|p|p.kind==Island::Status).unwrap();let v=local.iter().find(|p|p.kind==Island::Status).unwrap();
            assert_eq!(a.x+a.w,width-8.);assert_eq!(v.x,8.);
            let grown=grow(&local,Island::Status,230.,0.,width,8.,8.);
            let g=grown.iter().find(|p|p.kind==Island::Status).unwrap();assert_eq!(g.x,8.);
            assert!(grown.iter().all(|p|p.x>=8.&&p.x+p.w<=width-8.));assert!(grown.windows(2).all(|pair|pair[0].x+pair[0].w<=pair[1].x));
        }
    }
    #[test]
    fn independent_status_order_preserves_shared_pins_and_disconnected_scope(){
        use crate::status_order::{Item::*,Step,Direction};
        use crate::config::BatteryPin;
        let mut b=Bar::default();let mut t=Topology::default();
        b.battery_pins=["receiver:one","receiver:two"].into_iter().map(|id|BatteryPin{id:Some(id.into()),name:"Same".into()}).collect();
        let a=Battery("receiver:one".into());let second=Battery("receiver:two".into());
        let visible=[Weather,Tray,a.clone(),second.clone(),Clock];
        let d=b.default_status_order();
        t.replace(vec![(1,"first".into()),(2,"second".into())]);
        let target=t.status_target(&b,1).unwrap();assert!(!target.independent());
        let local=t.edit(&b,2,Some(DisplayPanels{status_order:Some(b.status_order.clone()),..Default::default()})).unwrap();
        assert!(t.apply(&mut b,local));
        let target2=t.status_target(&b,2).unwrap();assert!(target2.independent());
        let before=b.clone();let mut order=target2.previous().clone();
        let step=Step::new(&visible,&a,Direction::Later).unwrap();assert!(order.apply_step(&d,&visible,&step));
        assert!(target2.clone().apply_proven(&mut b,order.clone()));
        assert!(!t.status_current(&b,&target2)&&t.status_current(&b,&target));
        assert_eq!(b.status_order,before.status_order);assert_eq!(b.battery_pins,before.battery_pins);
        assert!(t.status_order(&b,2).complete(&d).iter().filter(|k|visible.contains(k)).eq([Weather,Tray,second.clone(),a.clone(),Clock].iter()));
        let mut shared=target.previous().clone();assert!(shared.move_before(&d,&visible,&Clock,Some(&Weather)));
        assert!(target.apply_proven(&mut b,shared.clone()));assert_eq!(t.status_order(&b,2),&order);
        let stale=t.status_target(&b,2).unwrap();t.invalidate();assert!(!t.status_current(&b,&stale));
        t.replace(vec![(31,"first".into())]);assert_eq!(t.status_order(&b,31),&shared);assert_eq!(b.displays["second"].status_order.as_ref(),Some(&order));
        t.replace(vec![(99,"second".into()),(31,"first".into())]);assert_eq!(t.status_order(&b,99),&order);assert!(!t.status_current(&b,&stale));
        b.all_screens=false;assert_eq!(t.status_order(&b,99),&shared);assert_eq!(b.displays["second"].status_order.as_ref(),Some(&order));
        b.all_screens=true;assert_eq!(t.status_order(&b,99),&order);
        let stale=t.status_target(&b,99).unwrap();let mut reset=b.displays["second"].clone();reset.status_order=None;
        let reset=t.edit(&b,99,Some(reset)).unwrap();assert!(t.apply(&mut b,reset));assert_eq!(t.status_order(&b,99),&shared);assert!(!t.status_current(&b,&stale));
    }
    #[test]
    fn opt_in_uses_current_shared_order_and_ambiguous_names_stay_shared(){
        use crate::status_order::Item::*;
        let mut t=Topology::default();let mut b=Bar::default();t.replace(vec![(1,"display".into()),(2,"other".into())]);
        let opt_in=t.edit(&b,2,Some(DisplayPanels{status_order:Some(b.status_order.clone()),..Default::default()})).unwrap();
        let d=b.default_status_order();assert!(b.status_order.move_before(&d,&[Weather,Clock],&Clock,Some(&Weather)));
        assert!(!t.valid(&b,&opt_in));assert!(!opt_in.apply_proven(&mut b));assert!(b.displays.is_empty());
        b.displays.insert("display".into(),DisplayPanels{status_order:Some(Order::default()),..Default::default()});
        t.replace(vec![(1,"display".into()),(2,"DISPLAY".into())]);
        assert_eq!(t.status_order(&b,1),&b.status_order);assert_eq!(t.status_order(&b,2),&b.status_order);
        assert!(!t.status_target(&b,1).unwrap().independent());assert!(t.edit(&b,1,None).is_none());
        assert_eq!(b.displays["display"].status_order,Some(Order::default()));
    }
    #[test]
    fn jsonless_toml_and_workspace_undo_keep_explicit_display_order_and_pin_promotion(){
        use crate::config::{BatteryPin,Edge};
        use crate::status_order::Item::*;
        let mut c=Config::default();let legacy=BatteryPin{id:None,name:"Mouse".into()};c.bar.battery_pins.push(legacy.clone());
        let d=c.bar.default_status_order();let mut order=Order::default();
        let old=LegacyBattery("mouse".into());assert!(order.move_before(&d,&[Weather,old.clone(),Clock],&old,Some(&Weather)));
        c.bar.displays.insert("offline".into(),DisplayPanels{status_order:Some(order),hide_start:true,..Default::default()});
        c.bar.displays.insert("empty-local".into(),DisplayPanels{status_order:Some(Order::default()),..Default::default()});
        c.bar.displays.insert("inherited".into(),DisplayPanels::apps_and_time());
        c.save_workspace("one".into());
        assert!(c.promote_battery_pin(&legacy,"device:exact".into()));
        let d=c.bar.default_status_order();assert_eq!(c.bar.displays["offline"].status_order.as_ref().unwrap().complete(&d).first(),Some(&Battery("device:exact".into())));
        let saved=c.bar.displays.clone();let text=toml::to_string_pretty(&c).unwrap();let mut c=Config::parse(&text);
        assert_eq!(c.bar.displays,saved);assert_eq!(c.bar.displays["empty-local"].status_order,Some(Order::default()));assert_eq!(c.bar.displays["inherited"].status_order,None);
        c.bar.edge=Edge::Top;c.switch_workspace("one");assert_eq!(c.bar.displays,saved);c.undo_workspace();assert_eq!(c.bar.displays,saved);
    }
    #[test]
    fn main_14_profiles_roundtrip_without_overwriting_local_choices() {
        let mut c=Config::parse("[bar.displays.primary]\ncompact=true\ntime_only=true\nlocal_apps=true\nhide_start=true\n[bar.displays.offline]\ncompact=false\nhidden=['disk']\n");
        c.repair();
        let saved=c.bar.displays.clone();
        assert_eq!(saved.len(),2);
        assert!(saved["primary"].local_apps&&saved["primary"].hide_start);
        let round=Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(round.bar.displays,saved);
        assert!(Config::parse("[bar]\nall_screens=true\n").bar.displays.is_empty());
        let p=DisplayPanels::apps_and_time();
        assert!(p.shows(Island::Apps)&&p.shows(Island::Status)&&p.only_time());
        assert!(!p.shows(Island::Pill)&&!p.shows(Island::Disk)&&!p.hide_start&&!p.local_apps);
    }
    #[test]
    fn topology_names_survive_reordering_but_stale_edits_never_replay() {
        let mut t=Topology::default();let mut b=Bar::default();
        t.replace(vec![(1,"primary".into()),(2,"secondary".into())]);
        let old=t.edit(&b,2,Some(DisplayPanels::apps_and_time())).unwrap();
        assert!(t.apply(&mut b,old.clone()));
        assert!(!t.valid(&b,&old),"expected old profile changed");
        let old=t.edit(&b,2,None).unwrap();
        t.replace(vec![(30,"secondary".into()),(20,"primary".into())]);
        assert!(!t.valid(&b,&old));assert!(t.profile(&b,30).is_some());assert!(t.profile(&b,2).is_none());
        assert!(!t.own_only(&b,30,20));
        let mut p=DisplayPanels::apps_and_time();p.local_apps=true;p.hide_start=true;
        let fresh=t.edit(&b,30,Some(p)).unwrap();assert!(t.apply(&mut b,fresh));
        assert!(t.own_only(&b,30,20));assert!(!t.keep_local_pins(&b,30,20));
        assert!(!t.own_only(&b,20,20));
        b.all_screens=false;
        assert!(t.profile(&b,30).is_none());assert!(!t.own_only(&b,30,20));
        assert!(b.displays["secondary"].hide_start,"saved choice survives single-screen mode");
    }
    #[test]
    fn reopening_the_same_settings_sheet_never_revives_its_old_edits() {
        let mut t=Topology::default();let mut b=Bar::default();
        t.replace(vec![(2,"secondary".into())]);
        b.displays.insert("secondary".into(),DisplayPanels::apps_and_time());
        let mut next=DisplayPanels::apps_and_time();next.hide_start=true;
        let old=t.edit(&b,2,Some(next.clone())).unwrap();
        t.retire_edits();
        assert!(t.profile(&b,2).is_some());assert!(!t.valid(&b,&old));
        assert!(!t.apply(&mut b,old));
        assert!(!b.displays["secondary"].hide_start);
        let fresh=t.edit(&b,2,Some(next)).unwrap();assert!(t.apply(&mut b,fresh));
        assert!(b.displays["secondary"].hide_start);
    }
    #[test]
    fn display_change_freezes_old_edit_even_when_geometry_returns_identically() {
        let mut t=Topology::default();let b=Bar::default();
        let entries=vec![(2,"same-display".into())];t.replace(entries.clone());
        let old=t.edit(&b,2,Some(DisplayPanels::apps_and_time())).unwrap();
        t.invalidate();assert!(t.pending());assert!(!t.valid(&b,&old));
        assert!(!t.matches(&entries));assert!(t.edit(&b,2,None).is_none());
        t.replace(entries.clone());assert!(!t.pending());assert!(t.matches(&entries));
        assert!(!t.valid(&b,&old));assert!(t.edit(&b,2,None).is_some());
    }
    #[test]
    fn duplicate_blank_or_unknown_displays_fall_back_to_shared() {
        let mut t=Topology::default();let mut b=Bar::default();
        b.displays.insert("D".into(),DisplayPanels::apps_and_time());
        t.replace(vec![(1,"D".into()),(2,"d".into()),(3," ".into()),(4,"N".into()),(4,"M".into())]);
        for id in [0,1,2,3,4,99] {assert!(t.profile(&b,id).is_none());assert!(t.edit(&b,id,None).is_none());}
        assert!(t.shows(&b,1,Island::Pill));assert!(b.displays.contains_key("D"));
        t.replace(vec![(5,"D".into())]);assert!(t.profile(&b,5).is_some());
        assert!(!t.shows(&b,5,Island::Pill));assert!(t.shows(&b,5,Island::Status));
    }
    #[test]
    fn removed_hidden_tray_id_is_not_reused_for_an_unrelated_new_panel() {
        let mut b=Bar::default();
        let old=b.place_tray_icon("fixture-one".into(),None,None).unwrap();
        b.displays.insert("offline".into(),DisplayPanels{hidden:vec![Island::TrayGroup(old)],..Default::default()});
        b.remove_tray_group(old);
        let new=b.place_tray_icon("fixture-two".into(),None,None).unwrap();
        assert_ne!(old,new);assert!(b.displays["offline"].shows(Island::TrayGroup(new)));
        assert!(b.displays["offline"].hidden.contains(&Island::TrayGroup(old)));
    }
    #[test]
    fn shared_scope_and_saved_workspace_preserve_display_profiles() {
        let mut t=Topology::default();let mut c=Config::default();
        t.replace(vec![(1,"first".into()),(2,"second".into())]);
        c.bar.apps_on=AppsOn::MainAndOwn;
        c.bar.displays.insert("second".into(),DisplayPanels::apps_and_time());
        assert!(!t.own_only(&c.bar,1,1));assert!(t.own_only(&c.bar,2,1));
        c.save_workspace("fixture".into());
        c.bar.displays.get_mut("second").unwrap().hide_start=true;
        c.bar.edge=crate::config::Edge::Top;
        c.switch_workspace("fixture");
        assert!(c.bar.displays["second"].hide_start);
        c.undo_workspace();assert!(c.bar.displays["second"].hide_start);
    }
    #[test]
    fn display_presets_keep_hidden_islands_and_explicit_app_scope_after_restart() {
        use crate::config::{Config,Mount};
        let mut t=Topology::default();
        t.replace(vec![(1,"primary".into()),(2,"secondary".into())]);
        let mut c=Config::default();
        let mut original=DisplayPanels{
            mount:Mount::Right,hidden:vec![Island::Pill,Island::Status],
            hide_start:true,local_apps:true,status_order:Some(c.bar.status_order.clone()),
            ..Default::default()
        };
        use crate::status_order::Item::{Clock,Weather};
        assert!(original.status_order.as_mut().unwrap().move_before(
            &c.bar.default_status_order(),&[Weather,Clock],&Clock,Some(&Weather)));
        assert!(original.set_anchor_override(Island::Apps,Some(IslandAnchor::Left)));
        c.bar.displays.insert("secondary".into(),original.clone());
        c.bar.displays.insert("offline".into(),DisplayPanels{hide_start:true,..Default::default()});
        c.repair();
        let before=c.bar.clone();

        let compact=t.preset(&c.bar,2,true).unwrap();
        assert!(t.apply(&mut c.bar,compact));
        let current=&c.bar.displays["secondary"];
        assert_eq!(current.hidden,original.hidden);
        assert!(current.compact&&current.only_time()&&current.shows(Island::Status));
        assert!(!current.shows(Island::Pill)&&current.shows(Island::Apps));
        assert!(current.hide_start&&t.own_only(&c.bar,2,1));

        c=Config::parse(&toml::to_string(&c).unwrap());
        assert_eq!(c.bar.displays["secondary"].hidden,original.hidden);
        t.replace(vec![(3,"secondary".into()),(4,"primary".into())]);
        // An explicitly changed control in compact still takes effect when
        // returning to Custom, not the value from before the mode change.
        let mut current=c.bar.displays["secondary"].clone();
        current.hide_start=false;
        let change=t.edit(&c.bar,3,Some(current)).unwrap();
        assert!(t.apply(&mut c.bar,change));
        let custom=t.preset(&c.bar,3,false).unwrap();
        assert!(t.apply(&mut c.bar,custom));
        original.hide_start=false;
        assert_eq!(c.bar.displays["secondary"],original);
        assert!(!t.shows(&c.bar,3,Island::Status));
        let mut expected=before;
        expected.displays.insert("secondary".into(),original);
        assert_eq!(c.bar,expected);

        let reset=t.edit(&c.bar,3,None).unwrap();
        assert!(t.apply(&mut c.bar,reset));
        let fresh=t.preset(&c.bar,3,true).unwrap();
        assert!(t.apply(&mut c.bar,fresh));
        assert_eq!(c.bar.displays["secondary"],DisplayPanels::apps_and_time());
        let full=t.preset(&c.bar,3,false).unwrap();
        assert!(t.apply(&mut c.bar,full));
        assert_eq!(c.bar.displays["secondary"],DisplayPanels::default());
        assert!(!c.bar.displays["secondary"].only_time());
    }
}
