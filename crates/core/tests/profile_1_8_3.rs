//! Frozen synthetic v1.8.3 profile exercised through the real startup and save paths.
//! The fixture is independent of today's serializers/defaults; never regenerate it during a port.
use smooth_core::{
    config::{AppsOn, Config, Edge, Hide, Island, IslandAnchor, Lang, Theme, PROFILE_FILE},
    custom_shortcuts::Action,
    status_order::Item,
};

const PROFILE: &str = include_str!("fixtures/profile_1_8_3.toml");

struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Self {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "smooth-profile-1-8-3-{}-{stamp}", std::process::id()
        ));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let mut path = self.0.join("config.toml");
        let _ = std::fs::remove_file(&path);
        path.set_file_name("config-zfr.toml");
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_dir(&self.0);
    }
}

#[test]
fn existing_profile_is_not_a_fresh_install() {
    let dir = Scratch::new();
    let stable = dir.0.join("config.toml");
    let sidecar = dir.0.join("config-zfr.toml");
    let rejected = "[general]\nlanguage = 'en'\n[bar]\norder = ['cpu', 'memory']\n";
    std::fs::write(&stable, PROFILE).unwrap();
    std::fs::write(&sidecar, rejected).unwrap();
    let path = dir.0.join(PROFILE_FILE);

    let startup = Config::load_for_startup(&path).unwrap();
    assert!(!startup.migrate_dock && startup.first_write.is_none());
    assert_eq!(std::fs::read_to_string(&stable).unwrap(), PROFILE);
    assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), rejected);
    let cfg = startup.config;

    assert_eq!(cfg.general.language, Lang::Ru);
    assert_eq!(cfg.general.interface_percent(), 117);
    assert_eq!(cfg.look.theme, Theme::Light);
    assert_eq!(cfg.look.accent, "#985432");
    assert_eq!((cfg.bar.background_blur, cfg.bar.background_frost), (3, 37));
    assert_eq!(cfg.saved_themes["Studio"].look.accent, "#446688");
    assert_eq!(cfg.workspaces["Travel"].display_summary(), (Edge::Bottom, false, 3));
    assert_eq!(cfg.bar.edge, Edge::Top);
    assert_eq!(cfg.bar.apps_on, AppsOn::Own);
    assert_eq!(cfg.bar.hide, Hide::Covered);
    assert_eq!(cfg.bar.order, [Island::Status, Island::TrayGroup(7), Island::Apps, Island::Pill]);
    assert_eq!(cfg.bar.anchor(Island::TrayGroup(7)), IslandAnchor::Left);
    assert_eq!(cfg.bar.tray_groups[0].icons, ["control:headset", "app:sample"]);
    assert_eq!(cfg.bar.hidden_controls, ["control:network", "control:weather", "control:voice"]);
    assert_eq!(cfg.bar.status_order.complete(&[]), [Item::Clock, Item::Sound, Item::Tray]);
    let second = &cfg.bar.displays[r"\\.\DISPLAY2"];
    assert_eq!(second.hidden, [Island::Clipboard, Island::Memory]);
    assert!(second.local_apps && second.hide_start && !second.compact);
    assert_eq!(second.anchor_override(Island::Status), Some(IslandAnchor::Center));
    assert_eq!(second.status_order.as_ref().unwrap().complete(&[]), [Item::Sound, Item::Clock]);
    assert_eq!(cfg.bar.displays[r"\\.\DISPLAY3"].hidden, [Island::Network]);

    assert_eq!(cfg.panel_keys(), [2, 0, 1]);
    assert_eq!(cfg.general.shortcuts.text(Action::Sound), "Ctrl+Shift+F8");
    assert_eq!(cfg.general.shortcuts.text(Action::Start), "Ctrl+Shift+K");
    assert!(cfg.general.sound_win_g && cfg.general.clock_seconds);
    assert!(cfg.general.show_app_audio_routing && cfg.bar.spotify_only);
    assert!(!cfg.bar.discord_enabled && !cfg.bar.tray_toggle && !cfg.bar.show_hidden_tray);
    assert_eq!(cfg.bar.player_width, 308);
    assert!(cfg.home.media && !cfg.home.stash && !cfg.home.todo);
    assert!(!cfg.search.recent && !cfg.bar.all_apps);
    assert_eq!(cfg.bar.pins.as_deref().unwrap(), ["LocalDock"]);
    assert_eq!(cfg.bar.start_pins.as_deref().unwrap(), ["Work", "Play"]);
    assert_eq!(cfg.bar.folders["Desk"], ["Play", "Work"]);
    assert_eq!(cfg.bar.start_local_hidden, ["NativeUnpin"]);
    assert_eq!(cfg.bar.dock_unpinned, ["DockUnpin"]);
    assert_eq!(cfg.bar.pin_policy_version, 3);
    assert_eq!(cfg.bar.battery_pins[0].name, "Sample mouse");
    assert!(cfg.alerts.calendar_reminders.enabled);
    assert_eq!(cfg.alerts.calendar_reminders.before_minutes, [5, 37, 1440]);

    // Saving an unrelated setting must not flatten the saved presentation.
    let mut changed = cfg;
    changed.general.week_starts_monday = false;
    changed.save(&path).unwrap();
    let restarted = Config::load_for_startup(&path).unwrap();
    assert!(!restarted.migrate_dock && restarted.first_write.is_none());
    assert_eq!(restarted.config, changed);
    assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), rejected);
}

#[test]
fn explicitly_empty_controls_and_pins_stay_empty() {
    let cfg = Config::parse(r#"
[bar]
pin_policy_version = 3
order = ["pill", "apps", "status"]
start_pins = []
pins = []
all_apps = false
hidden_controls = ["control:weather", "control:headset", "control:network", "control:power"]
tray_groups = []
battery_pins = []
headset_battery = "Retired device"
headset_battery_id = "retired"
[search]
recent = false
[home]
media = false
"#);
    assert_eq!(cfg.bar.order, [Island::Pill, Island::Apps, Island::Status]);
    assert_eq!(cfg.bar.hidden_controls, ["control:weather", "control:headset", "control:network", "control:power"]);
    assert!(cfg.bar.tray_groups.is_empty() && cfg.bar.battery_pins.is_empty());
    assert_eq!(cfg.bar.start_pins.as_deref(), Some([].as_slice()));
    assert_eq!(cfg.bar.pins.as_deref(), Some([].as_slice()));
    assert!(!cfg.bar.all_apps && !cfg.search.recent && !cfg.home.media);
    assert_eq!(Config::parse(&toml::to_string(&cfg).unwrap()), cfg);
}
