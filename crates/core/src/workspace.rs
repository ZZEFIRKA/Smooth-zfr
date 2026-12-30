//! A local layout is an allowlist of presentation preferences. Never restore
//! pins, device permissions, account connections or hotkeys with a layout.
use crate::config::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub appearance: Appearance,
    pub order: Vec<Island>,
    positions: Vec<IslandPosition>,
    groups: Vec<TrayGroup>,
    hidden: Vec<String>,
    #[serde(default,skip_serializing_if="crate::status_order::Order::is_empty")]
    status_order: crate::status_order::Order,
    edge: Edge,
    /// A shared physical mount, never the individual display overrides. Old saved layouts remain horizontal.
    #[serde(default,skip_serializing_if="Mount::shared",deserialize_with="Mount::from_profile")]
    mount:Mount,
    offset: u8,
    gap: u8,
    radius: u8,
    hide: Hide,
    reserve: bool,
    screens: bool,
    labels: bool,
    magnify: bool,
    icons: u16,
    player: u16,
    split: bool,
    seconds: bool,
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.trim() == name && name.chars().count() <= 40 && !name.chars().any(char::is_control)
}
impl Workspace {
    /// A preview may describe layout only, never raw saved group/app keys.
    pub fn display_summary(&self)->(Edge,bool,usize){(self.edge,self.screens,self.order.len())}
    pub fn display_mount(&self)->Mount{self.mount}
    /// Reversible preflight for an explicit suggested profile. Reject old
    /// malformed layouts that would be repaired into another presentation,
    /// or any change outside the existing Workspace allowlist + undo slot.
    pub(crate) fn exact_switch(c:&Config,name:&str)->Option<Config>{
        let target=c.workspaces.get(name)?;let before=Self::capture(c);
        if target==&before{return None;}
        let mut next=c.clone();next.switch_workspace(name);
        if &Self::capture(&next)!=target{return None;}
        let mut reverted=next.clone();before.restore(&mut reverted);
        reverted.previous_workspace=c.previous_workspace.clone();
        (reverted==*c).then_some(next)
    }
    pub fn capture(c: &Config) -> Self {
        let b = &c.bar;
        Self {
            appearance: Appearance::capture(c),
            order: b.order.clone(),
            positions: b.positions.clone(),
            groups: b.tray_groups.clone(),
            hidden: b.hidden_controls.clone(),
            status_order: b.status_order.clone(),
            edge: b.edge,
            mount:b.mount,
            offset: b.edge_offset,
            gap: b.panel_gap,
            radius: b.panel_radius,
            hide: b.hide,
            reserve: b.reserve_space,
            screens: b.all_screens,
            labels: b.labels,
            magnify: b.magnify,
            icons: b.icon_size,
            player: b.player_width,
            split: b.split_controls,
            seconds: c.general.clock_seconds,
        }
    }

    fn restore(self, c: &mut Config) {
        self.appearance.apply(c);
        let b = &mut c.bar;
        b.order = self.order;
        b.positions = self.positions;
        b.tray_groups = self.groups;
        b.hidden_controls = self.hidden;
        b.status_order = self.status_order;
        b.edge = self.edge;
        b.mount=self.mount;
        b.edge_offset = self.offset;
        b.panel_gap = self.gap;
        b.panel_radius = self.radius;
        b.hide = self.hide;
        b.reserve_space = self.reserve;
        b.all_screens = self.screens;
        b.labels = self.labels;
        b.magnify = self.magnify;
        b.icon_size = self.icons;
        b.player_width = self.player;
        b.split_controls = self.split;
        c.general.clock_seconds = self.seconds;
        c.repair();
    }
}

impl Config {
    /// Caller proved the legacy name's unique, current Bluetooth identity.
    /// Layouts never add a pin, but remember its position across that upgrade.
    pub fn promote_battery_pin(&mut self, old:&BatteryPin, id:String)->bool {
        if old.id.is_some() || id.is_empty(){return false;}
        let Some(pin)=self.bar.battery_pins.iter_mut().find(|pin|*pin==old)else{return false;};
        use crate::status_order::Item;
        let legacy=Item::battery(None,&pin.name);
        let exact=Item::battery(Some(&id),&pin.name);
        pin.id=Some(id);
        self.bar.status_order.promote(&legacy,&exact);
        // Every named display keeps the same pin slot, even while disconnected.
        for order in self.bar.displays.values_mut().filter_map(|p|p.status_order.as_mut()){order.promote(&legacy,&exact);}
        for workspace in self.workspaces.values_mut().chain(self.previous_workspace.iter_mut()){
            workspace.status_order.promote(&legacy,&exact);
        }
        true
    }
    pub fn save_workspace(&mut self, name: String) {
        if valid_name(&name) {
            self.workspaces.insert(name, Workspace::capture(self));
        }
    }

    pub fn switch_workspace(&mut self, name: &str) {
        let Some(next) = self.workspaces.get(name).cloned() else { return };
        let current = Workspace::capture(self);
        if next != current {
            self.previous_workspace = Some(current);
            next.restore(self);
        }
    }

    pub fn undo_workspace(&mut self) {
        if let Some(old) = self.previous_workspace.take() {
            old.restore(self);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn workspace_mount_is_explicit_and_never_touches_individual_displays_or_pins(){
        use crate::config::{Config,Mount,DisplayPanels,Island};
        let mut cfg=Config::default();
        // Pre-side layout serializes exactly without a new default key.
        cfg.save_workspace("Old".into());
        let old=toml::to_string(&cfg.workspaces["Old"]).unwrap();assert!(!old.contains("mount"));
        let original:super::Workspace=toml::from_str(&old).unwrap();assert_eq!(original.display_mount(),Mount::Shared);
        cfg.bar.mount=Mount::Left;
        let mut display=DisplayPanels::apps_and_time();display.mount=Mount::Right;display.hidden.push(Island::Pill);
        cfg.bar.displays.insert("other".into(),display);
        cfg.bar.start_pins=Some(vec!["fixture-start".into()]);cfg.bar.pins=Some(vec!["fixture-dock".into()]);
        let displays=cfg.bar.displays.clone();let pins=cfg.bar.pins.clone();let start=cfg.bar.start_pins.clone();
        cfg.save_workspace("Side".into());
        let side=toml::to_string(&cfg.workspaces["Side"]).unwrap();assert!(side.contains("mount = \"left\""));
        cfg.switch_workspace("Old");assert_eq!(cfg.bar.mount,Mount::Shared);
        cfg.switch_workspace("Side");assert_eq!(cfg.bar.mount,Mount::Left);
        assert_eq!(cfg.bar.displays,displays);assert_eq!(cfg.bar.pins,pins);assert_eq!(cfg.bar.start_pins,start);
        cfg.undo_workspace();assert_eq!(cfg.bar.mount,Mount::Shared);assert_eq!(cfg.bar.displays,displays);
    }
    use super::*;
    #[test]
    fn layout_roundtrip_preserves_live_pins_and_permissions() {
        let mut c = Config::default();
        c.bar.place_tray_icon("control:clock".into(), None, None);
        c.bar.pins = Some(vec!["old".into()]);
        c.general.elevated_input = true;
        c.repair();
        let original = Workspace::capture(&c);
        c.save_workspace("Работа.1".into());
        c.bar = Bar::default();
        c.bar.pins = Some(vec!["new".into()]);
        c.general.elevated_input = false;
        c.look.accent = "#112233".into();
        c.bar.edge = Edge::Top;
        c.repair();
        let edited = Workspace::capture(&c);
        let mut c = Config::parse(&toml::to_string(&c).unwrap());
        c.switch_workspace("Работа.1");
        assert_eq!(Workspace::capture(&c), original);
        assert_eq!(c.bar.pins, Some(vec!["new".into()]));
        assert!(!c.general.elevated_input);
        c.switch_workspace("Работа.1");
        c.switch_workspace("gone");
        let mut c = Config::parse(&toml::to_string(&c).unwrap());
        c.undo_workspace();
        assert_eq!(Workspace::capture(&c), edited);
        assert!(c.previous_workspace.is_none());
    }
    #[test]
    fn rejected_names_never_overwrite_an_existing_entry() {
        let mut c = Config::default();
        for name in ["", " padded ", "line\nbreak", &"x".repeat(41)] {
            c.save_workspace(name.into());
        }
        assert!(c.workspaces.is_empty());
    }
}
