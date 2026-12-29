//! Frozen encoded shapes from ZZEFIRKA/Smooth-zfr v1.8.3 (a296e11).
//! Independent of the current Config and store types. A new typed member in
//! the current version is NOT enough to make it an old compatible member.
//! Current typed parsing/value retention is a separate, additional check.
use serde_json::Value as J;
use toml::Value as T;

#[derive(Clone, Copy)]
enum Shape {
    Atom,
    Words(&'static str),
    Fields(&'static str, &'static [(&'static str, Shape)]),
    List(&'static Shape),
    Dict(&'static Shape),
    Choice(&'static [Shape]),
    Status,
}
use Shape::*;

fn word(words: &str, value: &str) -> bool { words.split_ascii_whitespace().any(|k| k == value) }
fn field(plain: &str, nested: &[(&str, Shape)], key: &str) -> Option<Shape> {
    nested.iter().find_map(|(name, spec)| (*name == key).then_some(*spec))
        .or_else(|| word(plain, key).then_some(Atom))
}
fn status(value: &str) -> bool {
    word("weather desktop discord-mic discord-ears discord layout tray power more-batteries headset-fallback network sound clock", value)
        || ["battery:", "battery-name:"].iter().any(|p| value.strip_prefix(p)
            .is_some_and(|s| !s.trim().is_empty() && s.len() <= 2048 && !s.chars().any(char::is_control)))
}
impl Shape {
    fn toml(self, value: &T) -> bool {
        match self {
            Atom => !matches!(value, T::Table(_) | T::Array(_)),
            Words(s) => value.as_str().is_some_and(|v| word(s, v)),
            Status => value.as_str().is_some_and(status),
            Fields(s, sub) => value.as_table().is_some_and(|v|
                v.iter().all(|(k, it)| field(s, sub, k).is_some_and(|spec| spec.toml(it)))),
            List(s) => value.as_array().is_some_and(|v| v.iter().all(|it| s.toml(it))),
            Dict(s) => value.as_table().is_some_and(|v| v.values().all(|it| s.toml(it))),
            Choice(s) => s.iter().any(|spec| spec.toml(value)),
        }
    }
    fn json(self, value: &J) -> bool {
        match self {
            Atom => !value.is_object() && !value.is_array(),
            Words(s) => value.as_str().is_some_and(|v| word(s, v)),
            Status => value.as_str().is_some_and(status),
            Fields(s, sub) => value.as_object().is_some_and(|v|
                v.iter().all(|(k, it)| field(s, sub, k).is_some_and(|spec| spec.json(it)))),
            List(s) => value.as_array().is_some_and(|v| v.iter().all(|it| s.json(it))),
            Dict(s) => value.as_object().is_some_and(|v| v.values().all(|it| s.json(it))),
            Choice(s) => s.iter().any(|spec| spec.json(value)),
        }
    }
}

const ANCHOR: Shape = Words("center left right");
const EDGE: Shape = Words("bottom top");
const HIDE: Shape = Words("never covered always");
const ISLAND: Shape = Choice(&[
    Words("status clipboard pill apps memory cpu disk network ai github screen-time wallpaper"),
    Fields("tray-group", &[]),
]);
const POSITION: Shape = Fields("", &[("island", ISLAND), ("anchor", ANCHOR)]);
const GROUP: Shape = Fields("id", &[("icons", List(&Atom))]);
const PANEL: Shape = Fields("time_only local_apps hide_start compact", &[
    ("hidden", List(&ISLAND)), ("status_order", List(&Status)), ("anchor_overrides", List(&POSITION)),
]);
const HOME: Shape = Fields("center_rows media timer stash todo notifications calendar focus_minutes", &[]);
const GENERAL: Shape = Fields(
    "name scale_percent replace_taskbar win_key elevated_input alt_tab media_keys clips_key notifications_key sound_key sound_win_g ctrl_esc_key clock_seconds show_app_audio_routing week_starts_monday welcomed resume_apps update_tips updates",
    &[
        ("language", Words("auto en pl ru cs de es fr it hu pt vi tr ja zh-cn zh-tw ko")),
        ("size", Words("normal small large larger")), ("clock", Words("auto h24 h12")),
        ("panel_keys", List(&Atom)),
        ("shortcuts", Fields("start quick tray clips notifications sound", &[])),
    ],
);
const LOOK: Shape = Fields(
    "tint background liquid blur compact opacity shadow shadow_color shadow_opacity outline outline_color outline_opacity outline_width accent font marquee album_colour",
    &[
        ("theme", Words("dark light auto")), ("glass", Words("live wallpaper solid")),
        ("style", Words("springy calm instant")), ("speed", Words("normal relaxed snappy")),
    ],
);
const APPEARANCE: Shape = Fields(
    "panel_color flat_bar background opacity blur fade frost rim_width rim_strength",
    &[("look", LOOK)],
);
const WORKSPACE: Shape = Fields(
    "offset gap radius reserve screens labels magnify icons player split seconds",
    &[
        ("appearance", APPEARANCE), ("order", List(&ISLAND)), ("positions", List(&POSITION)),
        ("groups", List(&GROUP)), ("hidden", List(&Atom)), ("status_order", List(&Status)),
        ("edge", EDGE), ("hide", HIDE),
    ],
);
const SUGGESTIONS: Shape = Fields("enabled", &[("rules", List(&Fields("workspace digest", &[
    ("signature", List(&Fields("name primary x y w h scale_bits", &[]))),
])))]);
const BAR: Shape = Fields(
    "all_screens floating_panels reserve_space magnify middle_click_closes labels native_start_pins native_taskbar_pins start_protect_legacy follow_start_pins pin_policy_version avatar account_photo all_apps badge icon_size spotify_only headset_battery headset_battery_id folders_enabled rim_width rim_strength drag_delay player_width flat_bar background background_opacity background_blur background_fade background_frost panel_color edge_offset panel_gap panel_radius wheel_audio discord_enabled discord_mode discord_placed discord_mic discord_ears wireless_icons sharp_tray tray_toggle show_hidden_tray desktop_button split_controls classic_home switch_close preview_ms preview_size",
    &[
        ("displays", Dict(&PANEL)), ("edge", EDGE), ("order", List(&ISLAND)),
        ("apps_on", Words("everywhere main-and-own own")), ("hide", HIDE), ("disk", Words("free activity")),
        ("pins", List(&Atom)), ("dock_unpinned", List(&Atom)), ("icons", Dict(&Atom)),
        ("start_pins", List(&Atom)), ("start_local_added", List(&Atom)), ("start_local_hidden", List(&Atom)),
        ("start_native_seen", List(&Fields("raw target arguments", &[("aliases", List(&Atom))]))),
        ("start_native_folders_seen", Dict(&List(&Atom))), ("start_restore_v2_once", List(&Atom)),
        ("start_restore_v2_edits", List(&Fields("key on target arguments", &[]))),
        ("folders", Dict(&List(&Atom))), ("battery_pins", List(&Fields("name id", &[]))),
        ("headsetcontrol", Fields("path sha256", &[])), ("tray_order", List(&Atom)),
        ("status_order", List(&Status)), ("tray_groups", List(&GROUP)), ("positions", List(&POSITION)),
        ("hidden_controls", List(&Atom)),
    ],
);
const CONFIG: Shape = Fields("", &[
    ("general", GENERAL), ("look", LOOK), ("saved_themes", Dict(&APPEARANCE)),
    ("workspaces", Dict(&WORKSPACE)), ("previous_workspace", WORKSPACE),
    ("workspace_suggestions", SUGGESTIONS), ("bar", BAR), ("home", HOME),
    ("weather", Fields("temperature_only", &[("units", Words("celsius fahrenheit")),
        ("town", Fields("name region lat lon", &[]))])),
    ("search", Fields("files recent", &[("engine", Words("google duck-duck-go bing brave")),
        ("project_folders", List(&Atom)), ("disabled_shortcuts", List(&Atom))])),
    ("alerts", Fields("messenger_attention do_not_disturb in_pill codes mask_codes seconds shots", &[
        ("agents", Words("off needed all")), ("messengers", Dict(&Words("message app off"))),
        ("muted", List(&Atom)), ("calendar_reminders", Fields("enabled", &[("before_minutes", List(&Atom))])),
    ])),
    ("games", Fields("step_aside panel_shortcuts", &[("exes", List(&Atom))])),
    ("feeds", Fields("github clipboard", &[("calendars", List(&Atom))])),
    ("ai", Fields("t3 claude claude_desktop codex warn", &[("sources", List(&Atom)),
        ("number", Words("fullest session week")), ("count", Words("left used")),
        ("detail", Words("rings numbers names")), ("accounts", Dict(&Words("bar panel hidden"))),
    ])),
]);

pub(crate) fn config(value: &T) -> bool { CONFIG.toml(value) }

const CLIP_ITEM: Shape = Fields("id at pinned", &[
    ("kind", Fields("Text Image", &[("Files", List(&Atom)), ("Code", Fields("code from", &[]))])),
    ("picture", Fields("w h bytes shot", &[])),
]);
pub(crate) fn owned(kind: crate::owned_data::Kind, value: &J) -> bool {
    use crate::owned_data::Kind;
    let shape = match kind {
        Kind::Todos => List(&Fields("text done", &[("day", Fields("y m d", &[]))])),
        Kind::Events => List(&Fields("title start all_day", &[])),
        Kind::HiddenEvents => List(&Fields("label", &[("key", Fields("source uid occurrence", &[]))])),
        Kind::Stash => Fields("next", &[("items", List(&CLIP_ITEM))]),
        Kind::Screen => Fields("", &[("days", Dict(&Dict(&Atom)))]),
        Kind::Opens => Dict(&Atom),
        Kind::Timer => Fields("total left at paused focus", &[]),
    };
    shape.json(value)
}

pub fn reminder_ledger(value: &J) -> bool {
    Fields("armed_at history_floor", &[("stages", Dict(&Fields("lead at", &[])))]).json(value)
}
pub fn note_preferences(value: &J) -> bool {
    Fields("A B W H FontSize", &[("Colors", Dict(&Atom)),
        ("Styles", Dict(&Fields("body", &[("runs", List(&List(&Atom)))])))]).json(value)
}
pub fn resume_list(value: &J) -> bool {
    value.as_array().is_some_and(|v| v.iter().all(J::is_string))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn settings(raw: &str) -> T { T::Table(raw.parse::<toml::Table>().unwrap()) }
    #[test]
    fn a_real_legacy_config_with_layout_and_app_overrides_is_accepted() {
        use crate::config::{Appearance, BatteryPin, Config, DisplayPanels, Engine, Island, IslandAnchor, IslandPosition, Seat};
        let mut cfg = Config::default();
        for engine in Engine::ALL {
            cfg.search.engine = *engine;
            cfg.general.clock = crate::config::Clock::H24;
            cfg.bar.pins = Some(vec!["Example".into()]);
            cfg.bar.folders.insert("User defined".into(), vec!["Example".into()]);
            cfg.bar.battery_pins = vec![BatteryPin { name: "Peripheral".into(), id: Some("example".into()) }];
            cfg.bar.displays.insert("Display.A".into(), DisplayPanels { hidden: vec![Island::Ai],
                anchor_overrides: vec![IslandPosition { island: Island::Apps, anchor: IslandAnchor::Right }],
                ..DisplayPanels::default() });
            cfg.ai.accounts.insert("example".into(), Seat::Panel);
            cfg.bar.place_tray_icon("control:clock".into(), None, None);
            cfg.repair();
            cfg.save_workspace("Local layout".into());
            cfg.saved_themes.insert("Theme".into(), Appearance::capture(&cfg));
            let original = toml::to_string(&cfg).unwrap();
            assert!(config(&settings(&original)), "encoded old config schema for {engine:?}");
            assert!(Config::downgrade_profile(original.into_bytes()), "old data retained for {engine:?}");
        }
    }

    #[test]
    fn newly_typed_keys_cannot_amend_the_frozen_target() {
        let good = r#"
[general.shortcuts]
sound = "Ctrl+Shift+F1"
[bar.displays."DISPLAY2"]
hidden = ["ai"]
status_order = ["clock", "battery:locally owned"]
[[bar.displays."DISPLAY2".anchor_overrides]]
island = "status"
anchor = "right"
[saved_themes."Night".look]
opacity = 72
"#;
        assert!(config(&settings(&good)));
        for newer in [
            good.replace("anchor = \"right\"", "anchor = \"right\"\nunknown = 1"),
            good.replace("hidden = [\"ai\"]", "hidden = [\"gpu\"]"),
            good.replace("sound = ", "new_action = "),
            good.replace("opacity = 72", "new_frost = 72"),
        ] { assert!(!config(&settings(&newer)), "{newer}"); }
        assert!(!owned(crate::owned_data::Kind::Stash, &serde_json::json!({"next": 1,
            "items": [{"id": 0, "at": 1, "pinned": false, "kind": {"Text": "fixture"}, "unreviewed": true}]})));
        assert!(!note_preferences(&serde_json::json!({"Vault": "/not-an-old-owned-option"})));
        assert!(!reminder_ledger(&serde_json::json!({"armed_at": 1,"history_floor": 0,
            "stages": {"digest":{"lead": 2,"at":3,"future":4}}})));
        assert!(!resume_list(&serde_json::json!([{"command": "ignored"}])));
    }
}
