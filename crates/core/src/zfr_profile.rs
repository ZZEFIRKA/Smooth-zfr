//! One-way import into config-zfr.toml. The 1.8 profile remains available to older builds.
use crate::{
    config::{Config, Island, StartButton, Wheel},
    start::{Folder, Pin, StartPins},
};
use std::collections::{BTreeMap, HashSet};

pub fn migrate(text: &str) -> Config {
    let mut cfg = Config::parse(text);
    cfg.search.windows_start = false;
    let defaults = Config::default().bar;
    let bar = &mut cfg.bar;
    bar.start_button = StartButton::Smooth;
    // 0.6 had separate anchors and detached status groups. Use the new layout for all three zones.
    bar.order = defaults.order;
    bar.left = defaults.left;
    bar.right = defaults.right;
    let Ok(data) = text.parse::<toml::Table>() else { return cfg };
    let Some(old) = data.get("bar").and_then(|b| b.as_table()) else { return cfg };
    if let Some(all)=old.get("all_apps").and_then(|v|v.as_bool()){
        cfg.search.all_apps=all;
        if !all { cfg.search.start_size=crate::config::StartSize::Large; }
    }
    if old.get("wheel_audio").and_then(|v| v.as_bool()) == Some(true) {
        bar.wheel = Wheel::Volume;
    }
    if let Some(displays) = old.get("displays").and_then(|v| v.as_table()) {
        for (name, display) in displays {
            for item in display.get("hidden").and_then(|v| v.as_array()).into_iter().flatten() {
                if let Ok(island) = item.clone().try_into::<Island>() {
                    let screen = bar.screens.entry(name.clone()).or_default();
                    if !screen.without.contains(&island) {
                        screen.without.push(island);
                    }
                }
            }
        }
    }
    let groups: BTreeMap<String, Vec<String>> = old.get("folders").and_then(|v| v.clone().try_into().ok()).unwrap_or_default();
    if !groups.is_empty() && old.get("folders_enabled").and_then(|v| v.as_bool()) != Some(false) {
        let mut seen = HashSet::new();
        let mut pins = bar.start_pins.take().unwrap_or_else(|| StartPins::from_bar(bar.pins.as_deref().unwrap_or_default()));
        let mut next = 1;
        pins.0.retain_mut(|pin| {
            let Pin::App(id) = pin else { return true };
            let Some((name, apps)) = groups.iter().find(|(_, a)| a.contains(id)) else { return true };
            if !seen.insert(name) {
                return false;
            }
            *pin = Pin::Folder(Folder { id: next, name: name.clone(), apps: apps.clone() });
            next += 1;
            true
        });
        pins.repair();
        if !pins.0.is_empty() {
            bar.start_pins = Some(pins);
        }
    }
    cfg.repair();
    cfg
}
#[test]
fn old_folders_and_screens_round_trip() {
    let cfg = migrate(
        r#"[bar]
start_pins=["a","c","b"]
wheel_audio=true
all_apps=false
[bar.folders]
Tools=["a","b"]
[bar.displays.external]
hidden=["cpu","clipboard"]
"#,
    );
    let restored = Config::parse(&cfg.text().unwrap());
    assert_eq!(restored.bar.screens["external"].without, [Island::Cpu]);
    let pins = restored.bar.start_pins.unwrap();
    assert_eq!(pins.0.len(), 2);
    assert_eq!(pins.folders().next().unwrap().apps, ["a", "b"]);
    assert_eq!(restored.bar.order, Config::default().bar.order);
    assert!(!restored.search.all_apps);
    assert_eq!(restored.search.start_size,crate::config::StartSize::Large);
    assert_eq!(restored.bar.wheel, Wheel::Volume);
}
