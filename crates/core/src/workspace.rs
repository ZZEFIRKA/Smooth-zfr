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
    edge: Edge,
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
    pub fn capture(c: &Config) -> Self {
        let b = &c.bar;
        Self {
            appearance: Appearance::capture(c),
            order: b.order.clone(),
            positions: b.positions.clone(),
            groups: b.tray_groups.clone(),
            hidden: b.hidden_controls.clone(),
            edge: b.edge,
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
        b.edge = self.edge;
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
