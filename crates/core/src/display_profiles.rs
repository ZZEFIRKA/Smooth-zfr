//! Runtime proof of a named display profile and an exact rendered settings edit.
//! No native enumeration or file operations; callers supply the current topology.
use crate::config::{AppsOn, Bar, DisplayPanels, Island};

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
        Some(Edit{monitor,generation:self.generation,previous:bar.displays.get(&name).cloned(),name,next})
    }
    pub fn valid(&self,bar:&Bar,edit:&Edit)->bool {
        !self.pending && bar.all_screens && self.generation==edit.generation && self.key(edit.monitor)==Some(edit.name.as_str()) &&
            bar.displays.get(&edit.name)==edit.previous.as_ref()
    }
    pub fn apply(&self,bar:&mut Bar,edit:Edit)->bool {
        if !self.valid(bar,&edit){return false;}
        edit.apply_proven(bar)
    }
}
impl Edit {
    /// Only call after current topology, expected old profile and actual UI
    /// action have been re-proved in the same synchronous UI handler.
    pub fn apply_proven(self,bar:&mut Bar)->bool {
        if !bar.all_screens || bar.displays.get(&self.name)!=self.previous.as_ref(){return false;}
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
