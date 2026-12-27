//! Keyboard-accessible merging of existing *local layout* panels.
//! There is no native tray registration, activation, process or file access.
use crate::config::{Bar,Config,DisplayPanels,Island,IslandAnchor,IslandPosition,TrayGroup};
use crate::tray_keys::Keys;
use std::collections::{BTreeMap,HashSet};
use std::fmt;
use std::sync::Arc;

#[derive(Clone,PartialEq,Eq)]
pub struct Selection {
    group: TrayGroup,
    anchor: IslandAnchor,
    revision: u64,
}
impl fmt::Debug for Selection {
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result {
        f.debug_struct("PanelSelection").field("id",&self.id()).field("items",&self.count()).finish_non_exhaustive()
    }
}
impl Selection {
    pub fn bind(bar:&Bar,id:u16,revision:u64)->Option<Self>{
        if id==0||revision==0||revision==u64::MAX
            ||bar.order.iter().filter(|&&i|i==Island::TrayGroup(id)).count()!=1{return None;}
        let mut matches=bar.tray_groups.iter().filter(|g|g.id==id);
        let group=matches.next()?;
        if matches.next().is_some()||group.icons.is_empty()||group.icons.len()>12{return None;}
        let mut seen=HashSet::new();
        if group.icons.iter().any(|key|key.is_empty()||!seen.insert(key)){return None;}
        Some(Self { group:group.clone(),anchor:bar.anchor(Island::TrayGroup(id)),revision })
    }
    pub fn id(&self)->u16{self.group.id}
    pub fn count(&self)->usize{self.group.icons.len()}
    pub fn current(&self,bar:&Bar,revision:u64)->bool{
        Self::bind(bar,self.id(),revision).as_ref()==Some(self)
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Block {
    Stale, Same, Full, DifferentVisibility, Invalid,
}

/// Exact source and destination, including membership order and the layout
/// revision that was visible at preview time. A stale ID is not a group.
#[derive(Clone,PartialEq,Eq)]
pub struct Merge {
    source:Selection,
    destination:Selection,
}
impl fmt::Debug for Merge {
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result {
        f.debug_struct("PanelMerge").field("source",&self.source).field("destination",&self.destination).finish_non_exhaustive()
    }
}
impl Merge {
    pub fn preview(bar:&Bar,source:&Selection,dest:u16,revision:u64)->Result<Self,Block>{
        if !source.current(bar,revision){return Err(Block::Stale);}
        if source.id()==dest{return Err(Block::Same);}
        let destination=Selection::bind(bar,dest,revision).ok_or(Block::Invalid)?;
        if source.count()+destination.count()>12{return Err(Block::Full);}
        if source.group.icons.iter().any(|key|destination.group.icons.contains(key)){return Err(Block::Invalid);}
        // A saved/disconnected display is still part of the user's layout.
        // Do not make a visible item disappear or reveal a hidden item just
        // because the other group has a different display visibility rule.
        let source_island=Island::TrayGroup(source.id());
        let dest_island=Island::TrayGroup(dest);
        if bar.displays.values().any(|p|p.shows(source_island)!=p.shows(dest_island)
            // Compact profiles currently hide both groups. Their *latent*
            // individual hide rules must still match when compact is undone.
            ||p.hidden.contains(&source_island)!=p.hidden.contains(&dest_island)){
            return Err(Block::DifferentVisibility);
        }
        Ok(Self{source:source.clone(),destination})
    }
    pub fn source(&self)->&Selection{&self.source}
    pub fn destination(&self)->&Selection{&self.destination}
    pub fn count(&self)->usize{self.source.count()+self.destination.count()}
    pub fn current(&self,bar:&Bar,revision:u64)->bool{
        Self::preview(bar,&self.source,self.destination.id(),revision).ok().as_ref()==Some(self)
    }
    pub fn apply(&self,bar:&mut Bar,revision:u64)->Option<UndoDraft>{
        if !self.current(bar,revision){return None;}
        let before=Layout::capture(bar);
        // Existing mouse merge semantics, on a scratch local copy first.
        let mut candidate=bar.clone();
        if !candidate.merge_tray_groups(self.source.id(),self.destination.id()){return None;}
        let expected:Vec<_>=self.destination.group.icons.iter().chain(&self.source.group.icons).cloned().collect();
        if candidate.tray_group(self.source.id()).is_some()
            ||candidate.tray_group(self.destination.id()).is_none_or(|g|g.icons!=expected)
            ||candidate.anchor(Island::TrayGroup(self.destination.id()))!=self.destination.anchor{return None;}
        let after=Layout::capture(&candidate);
        // The inverse and forward transaction own only group membership,
        // shared island order and anchors. They never write the display
        // preferences, hidden flags or any unrelated configuration.
        // The helper normally runs on repaired Bar settings, but it also
        // cleans empty groups. Reject a malformed/incomplete snapshot if
        // that would remove a third group or any unrelated island/anchor.
        let mut exact=before.clone();
        let source=Island::TrayGroup(self.source.id());
        exact.groups.retain(|g|g.id!=self.source.id());
        exact.groups.iter_mut().find(|g|g.id==self.destination.id())?.icons=expected;
        exact.order.retain(|i|*i!=source);
        exact.positions.retain(|p|p.island!=source);
        if !before.same_guard(&after)||after!=exact{return None;}
        after.restore_layout(bar);
        Some(UndoDraft{before,after})
    }
    /// The actual Settings transaction is repaired before publishing. Do
    /// that same deterministic repair on a local Config first, and reject
    /// any surprising normalization or missing exact inverse.
    pub fn prepare_config(&self,cfg:&Config,preview_revision:u64,next_layout_revision:u64)->Option<(Config,Undo)>{
        let mut candidate=cfg.clone();
        let draft=self.apply(&mut candidate.bar,preview_revision)?;
        let exact=candidate.clone();
        candidate.repair();
        if candidate!=exact{return None;}
        let undo=draft.finish(&candidate.bar,next_layout_revision)?;
        Some((candidate,undo))
    }

}

/// All affected local layout values, plus read-only visibility proof.
/// Not serializable, never print the saved paths or internal tray identities.
#[derive(Clone,PartialEq)]
struct Layout {
    groups:Vec<TrayGroup>,
    order:Vec<Island>,
    positions:Vec<IslandPosition>,
    displays:BTreeMap<String,DisplayPanels>,
    hidden:Vec<String>,
    all_screens:bool,
    tray_order:Vec<String>,
}
impl Layout {
    fn capture(bar:&Bar)->Self{
        Self {groups:bar.tray_groups.clone(),order:bar.order.clone(),positions:bar.positions.clone(),
            displays:bar.displays.clone(),hidden:bar.hidden_controls.clone(),all_screens:bar.all_screens,tray_order:bar.tray_order.clone()}
    }
    fn matches(&self,bar:&Bar)->bool{
        self.groups==bar.tray_groups&&self.order==bar.order&&self.positions==bar.positions
            &&self.displays==bar.displays&&self.hidden==bar.hidden_controls&&self.all_screens==bar.all_screens&&self.tray_order==bar.tray_order
    }
    fn same_guard(&self,other:&Self)->bool{
        self.displays==other.displays&&self.hidden==other.hidden&&self.all_screens==other.all_screens&&self.tray_order==other.tray_order
    }
    fn restore_layout(&self,bar:&mut Bar){
        bar.tray_groups=self.groups.clone();
        bar.order=self.order.clone();
        bar.positions=self.positions.clone();
    }
}
#[derive(PartialEq)]
pub struct UndoDraft {before:Layout,after:Layout}
impl UndoDraft {
    /// Call only after the actual settings transaction/repair succeeded.
    pub fn finish(self,bar:&Bar,revision:u64)->Option<Undo>{
        (revision!=0&&revision!=u64::MAX&&self.after.matches(bar))
            .then_some(Undo{snapshots:Arc::new(self),revision})
    }
}
#[derive(Clone,PartialEq)]
pub struct Undo {snapshots:Arc<UndoDraft>,revision:u64}
impl fmt::Debug for Undo {
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result {
        f.debug_struct("PanelMergeUndo").finish_non_exhaustive()
    }
}
impl Undo {
    pub fn current(&self,bar:&Bar,revision:u64)->bool{
        revision==self.revision&&revision!=0&&revision!=u64::MAX&&self.snapshots.after.matches(bar)
    }
    pub fn apply(&self,bar:&mut Bar,revision:u64)->bool{
        if !self.current(bar,revision){return false;}
        self.snapshots.before.restore_layout(bar);true
    }
    pub fn prepare_config(&self,cfg:&Config,revision:u64)->Option<Config>{
        let mut candidate=cfg.clone();
        if !self.apply(&mut candidate.bar,revision){return None;}
        let exact=candidate.clone();candidate.repair();
        (candidate==exact).then_some(candidate)
    }

}

/// Two distinct legacy saved keys may currently resolve to one native icon.
/// Moving a winning alias across a third panel can unexpectedly move the
/// *live projection* there even though its raw membership was unchanged.
/// Reject only proved live collisions; never migrate or guess offline keys.
pub fn known_alias_collision(bar:&Bar,keys:&Keys,source:u16,destination:u16)->bool{
    let mut selected=HashSet::new();
    for group in bar.tray_groups.iter().filter(|g|g.id==source||g.id==destination){
        for saved in &group.icons{
            let key=keys.resolve(saved);
            if keys.index(key).is_some()&&!selected.insert(key){return true;}
        }
    }
    bar.tray_groups.iter().filter(|g|g.id!=source&&g.id!=destination)
        .any(|g|g.icons.iter().any(|saved|selected.contains(keys.resolve(saved))))
}

/// A change to tray/group layout, display profile or anchor scope retires
/// any previously rendered local merge/undo. Native tray registration churn
/// alone is deliberately irrelevant: the saved items can be disconnected.
pub fn layout_changed(old:&Bar,new:&Bar)->bool{
    old.tray_groups!=new.tray_groups||old.order!=new.order||old.positions!=new.positions
        ||old.displays!=new.displays||old.hidden_controls!=new.hidden_controls||old.all_screens!=new.all_screens
        ||old.status_order!=new.status_order||old.tray_order!=new.tray_order||old.edge!=new.edge
        ||old.edge_offset!=new.edge_offset||old.panel_gap!=new.panel_gap||old.panel_radius!=new.panel_radius
        ||old.apps_on!=new.apps_on||old.hide!=new.hide||old.reserve_space!=new.reserve_space||old.floating_panels!=new.floating_panels
        ||old.labels!=new.labels||old.magnify!=new.magnify||old.icon_size!=new.icon_size||old.player_width!=new.player_width
        ||old.split_controls!=new.split_controls||old.desktop_button!=new.desktop_button||old.show_hidden_tray!=new.show_hidden_tray
        ||old.battery_pins!=new.battery_pins||old.discord_enabled!=new.discord_enabled||old.discord_mode!=new.discord_mode
        ||old.discord_mic!=new.discord_mic||old.discord_ears!=new.discord_ears
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::config::{Config,DisplayPanels};
    fn fixture()->(Bar,u16,u16){
        let mut b=Bar::default();
        let a=b.place_tray_icon("path:C:/private/source.exe:1".into(),None,None).unwrap();
        b.place_tray_icon("control:clock".into(),Some(a),None).unwrap();
        let d=b.place_tray_icon("guid:missing-destination".into(),None,None).unwrap();
        b.place_tray_icon("legacy:inactive-alias".into(),Some(d),None).unwrap();
        b.set_anchor(Island::TrayGroup(a),IslandAnchor::Left);
        b.set_anchor(Island::TrayGroup(d),IslandAnchor::Right);
        (b,a,d)
    }

    #[test]
    fn exact_merge_appends_saved_items_preserves_hidden_and_undo_restores_both_ids(){
        let (mut b,a,d)=fixture();
        b.hidden_controls.push("control:clock".into());
        let mut p=DisplayPanels::default();p.hidden=vec![Island::TrayGroup(a),Island::TrayGroup(d)];
        b.displays.insert("offline".into(),p);
        b.tray_order.push("unrelated-tray".into());
        let before=b.clone();
        let selection=Selection::bind(&b,a,1).unwrap();
        let plan=Merge::preview(&b,&selection,d,1).unwrap();
        assert_eq!(plan.count(),4);
        assert!(!format!("{plan:?}").contains("private"));
        let undo=plan.apply(&mut b,1).unwrap().finish(&b,2).unwrap();
        assert!(b.tray_group(a).is_none());
        assert_eq!(b.tray_group(d).unwrap().icons,[ "guid:missing-destination","legacy:inactive-alias","path:C:/private/source.exe:1","control:clock"]);
        assert_eq!(b.anchor(Island::TrayGroup(d)),IslandAnchor::Right);
        assert_eq!(b.displays,before.displays);
        assert_eq!(b.hidden_controls,before.hidden_controls);
        assert_eq!(b.tray_order,before.tray_order);
        assert!(!format!("{undo:?}").contains("private"));
        b.wheel_audio=!before.wheel_audio;
        assert!(undo.current(&b,2));assert!(undo.apply(&mut b,2));
        let mut expected=before;expected.wheel_audio=b.wheel_audio;
        assert_eq!(b,expected);
    }

    #[test]
    fn stale_recycled_or_reordered_groups_cannot_act_and_undo_is_one_exact_revision(){
        let (mut b,a,d)=fixture();
        let selection=Selection::bind(&b,a,1).unwrap();
        let plan=Merge::preview(&b,&selection,d,1).unwrap();
        assert_eq!(Merge::preview(&b,&selection,a,1),Err(Block::Same));
        let saved=b.clone();b.tray_groups.iter_mut().find(|g|g.id==d).unwrap().icons.reverse();
        assert!(!plan.current(&b,1));assert!(plan.apply(&mut b,1).is_none());
        b=saved.clone();
        assert!(!plan.current(&b,2),"identical ABA group ids still retired");
        b.set_anchor(Island::TrayGroup(d),IslandAnchor::Center);
        assert!(!plan.current(&b,1));b=saved.clone();
        let draft=plan.apply(&mut b,1).unwrap();let inverse=draft.finish(&b,2).unwrap();
        let applied=b.clone();
        assert!(!inverse.current(&b,3));
        b.displays.insert("offline".into(),DisplayPanels::default());
        let changed=b.clone();assert!(!inverse.apply(&mut b,2));assert_eq!(b,changed);
        b=applied;assert!(inverse.apply(&mut b,2));assert_eq!(b,saved);
        assert!(!inverse.apply(&mut b,2));
    }

    #[test]
    fn full_or_visibility_different_or_ambiguous_destinations_are_rejected_without_writes(){
        let (mut b,a,d)=fixture();
        let source=Selection::bind(&b,a,1).unwrap();
        for n in 0..10{b.place_tray_icon(format!("item:{n}"),Some(d),None);}
        let before=b.clone();assert_eq!(Merge::preview(&b,&source,d,1),Err(Block::Full));assert_eq!(b,before);
        let (mut b,a,d)=fixture();let source=Selection::bind(&b,a,1).unwrap();
        b.displays.insert("offline".into(),DisplayPanels{hidden:vec![Island::TrayGroup(a)],..Default::default()});
        let before=b.clone();assert_eq!(Merge::preview(&b,&source,d,1),Err(Block::DifferentVisibility));assert_eq!(b,before);
        b.all_screens=false;assert_eq!(Merge::preview(&b,&source,d,1),Err(Block::DifferentVisibility));
        let (mut b,a,d)=fixture();let source=Selection::bind(&b,a,1).unwrap();
        b.tray_groups.push(b.tray_group(d).unwrap().clone());
        assert_eq!(Merge::preview(&b,&source,d,1),Err(Block::Invalid));
    }

    #[test]
    fn compact_offline_profile_keeps_latent_hidden_rules_and_invalid_third_group_is_never_cleaned(){
        let (mut b,a,d)=fixture();
        let source=Selection::bind(&b,a,1).unwrap();
        b.displays.insert("offline".into(),DisplayPanels{compact:true,hidden:vec![Island::TrayGroup(a)],..Default::default()});
        b.all_screens=false;
        assert_eq!(Merge::preview(&b,&source,d,1),Err(Block::DifferentVisibility));
        b.displays.get_mut("offline").unwrap().hidden.push(Island::TrayGroup(d));
        let plan=Merge::preview(&b,&source,d,1).unwrap();
        let saved=b.clone();let inverse=plan.apply(&mut b,1).unwrap().finish(&b,2).unwrap();
        assert_eq!(b.displays,saved.displays);
        assert!(inverse.apply(&mut b,2));assert_eq!(b,saved);

        // A non-repaired third group would normally be cleaned by the
        // shared mouse helper; our narrower keyboard transaction must leave
        // the entire input exactly intact instead.
        b.tray_groups.push(TrayGroup{id:100,icons:vec![]});
        b.order.push(Island::TrayGroup(100));
        b.positions.push(IslandPosition{island:Island::TrayGroup(100),anchor:IslandAnchor::Left});
        let before=b.clone();
        let plan=Merge::preview(&b,&source,d,1).unwrap();
        assert!(plan.apply(&mut b,1).is_none());
        assert_eq!(b,before);
    }

    #[test]
    fn exact_config_preflight_never_commits_a_repair_without_undo(){
        let (bar,a,d)=fixture();
        let mut c=Config{bar,..Config::default()};c.repair();
        let source=Selection::bind(&c.bar,a,1).unwrap();
        let plan=Merge::preview(&c.bar,&source,d,1).unwrap();
        let original=c.clone();
        let (after,undo)=plan.prepare_config(&c,1,2).unwrap();
        assert_eq!(c,original);
        assert!(undo.current(&after.bar,2));
        let restored=undo.prepare_config(&after,2).unwrap();assert_eq!(restored,original);
        assert!(plan.prepare_config(&c,1,u64::MAX).is_none());
        c.look.tint=2.0; // Repair would change an unrelated visual value.
        let malformed=c.clone();assert!(plan.prepare_config(&c,1,2).is_none());assert_eq!(c,malformed);
    }

    #[test]
    fn live_legacy_alias_conflicts_never_move_an_unrelated_projection(){
        use crate::tray_keys::Identity;
        let mut b=Bar::default();
        let a=b.place_tray_icon("c:\\app.exe:7".into(),None,None).unwrap();
        let d=b.place_tray_icon("guid:offline".into(),None,None).unwrap();
        let third=b.place_tray_icon("app:7".into(),None,None).unwrap();
        let keys=Keys::new([Identity::new(0,Some("C:/app.exe"),"App",7)]);
        assert!(known_alias_collision(&b,&keys,a,d));
        assert!(known_alias_collision(&b,&keys,a,third));
        assert!(!known_alias_collision(&b,&Keys::default(),a,d),"do not guess disconnected aliases");
        b.remove_tray_group(third);
        assert!(!known_alias_collision(&b,&keys,a,d));
    }

    #[test]
    fn repair_roundtrip_and_scope_changes_preserve_unrelated_profile(){
        let (b,a,d)=fixture();let mut c=Config{bar:b,..Config::default()};
        let before=c.clone();let source=Selection::bind(&c.bar,a,1).unwrap();
        let draft=Merge::preview(&c.bar,&source,d,1).unwrap().apply(&mut c.bar,1).unwrap();
        c.repair();let undo=draft.finish(&c.bar,2).unwrap();
        c.general.name="new unrelated user".into();c.look.font="local font".into();
        assert!(undo.apply(&mut c.bar,2));c.repair();
        let mut expected=before;expected.general.name=c.general.name.clone();expected.look.font=c.look.font.clone();
        assert_eq!(c,expected);
        let loaded=Config::parse(&toml::to_string(&c).unwrap());assert_eq!(loaded,c);
        assert!(!layout_changed(&c.bar,&expected.bar));
        let mut other=c.bar.clone();other.set_anchor(Island::TrayGroup(a),IslandAnchor::Right);
        assert!(layout_changed(&c.bar,&other));
    }
}
