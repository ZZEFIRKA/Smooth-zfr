//! Runtime proof of a named display profile and an exact rendered settings edit.
//! No native enumeration or file operations; callers supply the current topology.
use crate::config::{AppsOn, Bar, DisplayPanels, Island};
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
}
