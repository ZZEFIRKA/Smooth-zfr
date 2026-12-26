//! Seed the private profile once from a local export. Never log personal settings.
use smooth_core::config::{Config, Glass, Island};
use smooth_platform::util::data_dir;
use std::{collections::BTreeMap, io::Read};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dest = data_dir().join("config.toml");
    if dest.exists() {
        return Err("Smooth-zfr profile already exists".into());
    }
    let mut json = String::new();
    std::io::stdin().read_to_string(&mut json)?;
    let layout: serde_json::Value = serde_json::from_str(&json)?;
    let pins: Vec<String> = serde_json::from_value(layout["pins"].clone())?;
    let folders: BTreeMap<String, Vec<String>> = serde_json::from_value(layout["folders"].clone())?;
    std::fs::create_dir_all(data_dir())?;
    let mut cfg = Config::default();
    cfg.bar.start_pins = Some(pins.clone());
    cfg.bar.folders = folders.clone();
    cfg.bar.avatar = layout["avatar"].as_str().unwrap_or("").into();
    cfg.look.glass = Glass::Live;
    cfg.look.background = "#101723".into();
    cfg.look.tint = 0.48;
    cfg.look.compact = true;
    cfg.look.liquid = true;
    cfg.general.welcomed = true;
    cfg.bar.order.retain(|i| *i != Island::Clipboard);
    let index = cfg.bar.order.iter().position(|i| *i == Island::Pill).unwrap_or(0);
    cfg.bar.order.insert(index, Island::Clipboard);
    cfg.repair();
    assert_eq!(cfg.bar.folders, folders);
    assert!(pins.iter().all(|s| !s.is_empty()));
    cfg.save(&dest)?;
    assert_eq!(cfg, Config::load(&dest)?);
    println!("{} pins in {} folders and at top level", pins.len(), folders.len());
    Ok(())
}
