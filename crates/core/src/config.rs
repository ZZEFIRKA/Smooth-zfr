//! Settings. One TOML file; anything missing or wrong falls back to its default.
use crate::color::Color;
use crate::feeds::Town;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// The established profile file; preview sidecars are not an upgrade source.
pub const PROFILE_FILE: &str = "config.toml";

pub use crate::start_geometry::{StartAt,StartSize};
pub use crate::secondary_calendar::SecondaryCalendar;

macro_rules! choice {
    ($(#[$m:meta])* $n:ident { $($v:ident),+ }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum $n { #[default] $($v),+ }
        impl $n { pub const ALL: &'static [$n] = &[$($n::$v),+]; }
    };
}

choice!(Edge { Bottom, Top });
choice!(Mount { Shared, Horizontal, Left, Right });
impl Mount {
    pub fn shared(&self)->bool{*self==Self::Shared}
    /// An invalid new orientation must not make the entire display/workspace
    /// value fail to decode and erase sibling configuration during recovery.
    /// The rollback preflight still checks exact raw TOML separately.
    pub(crate) fn from_profile<'de,D:serde::Deserializer<'de>>(d:D)->Result<Self,D::Error>{
        let value=toml::Value::deserialize(d)?;
        Ok(match value.as_str(){
            Some("horizontal")=>Self::Horizontal,Some("left")=>Self::Left,
            Some("right")=>Self::Right,_=>Self::Shared,
        })
    }
}
choice!(IslandAnchor { Center, Left, Right });
choice!(
    /// Existing idle agenda/ring by default; alternatives affect only truly
    /// idle content, not the pill's presence, priority, size or click action.
    IdlePill { Legacy, Greeting, Date, Weather, Words, Dot, Blank }
);
impl IdlePill {
    fn is_default(&self)->bool{*self==Self::Legacy}
    pub fn when_idle(self,upcoming:bool)->Self{if upcoming{Self::Legacy}else{self}}
    /// A short, single visible line. Do not copy markup, controls or bidi
    /// overrides into the resting desktop label.
    pub fn text(raw:&str)->String{
        raw.chars().filter(|&ch|!ch.is_control()&&!matches!(ch,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
            .take(64).collect::<String>().trim().to_owned()
    }
}

choice!(
    /// Existing open-app marker or one of two explicitly chosen alternatives.
    AppMarks { Dots, Lines, None }
);
impl AppMarks {
    fn is_default(&self) -> bool { *self == Self::Dots }
    /// Pure visual policy. An alert is not a running-window decoration and
    /// must remain visible even when ordinary marks are turned off. Dots
    /// preserve the old widths exactly, including background alerts.
    pub fn width(self, windows: usize, active: bool, alert: bool, size: f32) -> Option<f32> {
        if windows == 0 || (self == Self::None && !alert) { return None; }
        Some(if self == Self::Lines { size * if active || alert { 1.0 } else { 0.6 } }
            else if active { 16.0 } else if windows > 1 { 9.0 } else { 4.0 })
    }
}

choice!(
    /// Which open apps the bar of a screen shows, when there is one on every screen. `MainAndOwn`: all of them on the
    /// main one, elsewhere those with a window there. `Own`: on each those with a window there; pins stay on the main one.
    AppsOn { Everywhere, MainAndOwn, Own }
);
choice!(
    /// When the bar leaves by itself.
    Hide { Never, Covered, Always }
);
choice!(
    /// Which limit of an account stands for all of them.
    Number { Fullest, Session, Week }
);
choice!(
    /// What the numbers and rings of the AI limits stand for.
    Count { Left, Used }
);
choice!(
    /// Optional per-account compact presentation, independent of the
    /// existing detail setting so an older reader keeps the former style.
    BarLimits { Legacy, Apart, Marks }
);
choice!(
    /// How much of the AI limits the bar shows: only rings, one inside the other, or also words.
    Detail { Rings, Numbers, Names }
);
choice!(
    /// Which news of the agents in T3 Code the pill tells: none, only when one cannot go on alone, or also when one is done.
    Agents { Off, Needed, All }
);
choice!(
    /// Where an AI account is shown.
    Seat { Bar, Panel, Hidden }
);
choice!(
    /// What the disk island tells: the space that is left, or how busy the drive is.
    DiskShows { Free, Activity }
);
choice!(
    /// Visual format of the four existing bar metrics only.
    Meters { Full, Compact, Number }
);
choice!(GpuShows { Load, Memory });
fn gpu_load(show: &GpuShows) -> bool { *show == GpuShows::Load }
choice!(Glass { Live, Wallpaper, Solid });
choice!(Theme { Dark, Light, Auto });
choice!(MotionStyle { Springy, Calm, Instant });
choice!(MotionSpeed { Normal, Relaxed, Snappy });
choice!(Clock { Auto, H24, H12 });
choice!(
    /// The status-bar date only. Keep the existing compact weekday/day by default.
    DateShows { Day, Windows, Full, Off }
);
impl DateShows {
    fn is_default(&self) -> bool { *self == Self::Day }
}
choice!(
    /// Automatic app-window pictures when pointing; explicit app actions are separate.
    HoverPreviews { Always, Several, Never }
);
impl HoverPreviews {
    fn is_default(&self)->bool{*self==Self::Always}
    pub fn allows(self,count:usize)->bool{match self{Self::Always=>count>0,Self::Several=>count>1,Self::Never=>false}}
}
choice!(Units { Celsius, Fahrenheit });
// Existing enum order and disk codes are frozen. Additional reviewed LTR
// languages are appended so no previous preference or numeric index moves.
choice!(Lang { Auto, En, Pl, Ru, Cs, De, Es, Fr, It, Hu, Pt, Vi, Tr, Ja, ZhCn, ZhTw, Ko,
    Bg, Bn, Ca, Da, El, Et, Fi, Hi, Hr, Id, Kk, Lt, Lv, Nb, Nl, Ro, Sk, Sl, Sr, Sv, Th, Uk });
impl Lang {
    /// Stable stored language code, independent of the order of the menu.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto", Self::En => "en", Self::Pl => "pl", Self::Ru => "ru",
            Self::Cs => "cs", Self::De => "de", Self::Es => "es", Self::Fr => "fr",
            Self::It => "it", Self::Hu => "hu", Self::Pt => "pt", Self::Vi => "vi",
            Self::Tr => "tr", Self::Ja => "ja", Self::ZhCn => "zh-cn",
            Self::ZhTw => "zh-tw", Self::Ko => "ko",
            Self::Bg=>"bg", Self::Bn=>"bn", Self::Ca=>"ca", Self::Da=>"da", Self::El=>"el", Self::Et=>"et",
            Self::Fi=>"fi", Self::Hi=>"hi", Self::Hr=>"hr", Self::Id=>"id", Self::Kk=>"kk", Self::Lt=>"lt",
            Self::Lv=>"lv", Self::Nb=>"nb", Self::Nl=>"nl", Self::Ro=>"ro", Self::Sk=>"sk", Self::Sl=>"sl",
            Self::Sr=>"sr", Self::Sv=>"sv", Self::Th=>"th", Self::Uk=>"uk",
        }
    }
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|lang| lang.code().eq_ignore_ascii_case(code))
    }
    /// Explicit Smooth preferences take precedence over Windows' chosen language.
    /// A profile that already chose Auto may now resolve a newly supported system
    /// language; its stored setting remains Auto, not the detected language.
    pub fn resolve(self, system: Self) -> Self {
        match (self, system) {
            (Self::Auto, Self::Auto) => Self::En,
            (Self::Auto, other) => other,
            (other, _) => other,
        }
    }
}
choice!(Size { Normal, Small, Large, Larger });
choice!(Engine { Google, DuckDuckGo, Bing, Brave });

impl Size {
    pub fn factor(self) -> f32 {
        match self {
            Size::Small => 0.88,
            Size::Normal => 1.0,
            Size::Large => 1.14,
            Size::Larger => 1.3,
        }
    }
}

impl Engine {
    pub fn url(self, q: &str) -> String {
        let base = match self {
            Engine::Google => "https://www.google.com/search?q=",
            Engine::DuckDuckGo => "https://duckduckgo.com/?q=",
            Engine::Bing => "https://www.bing.com/search?q=",
            Engine::Brave => "https://search.brave.com/search?q=",
        };
        format!("{base}{}", crate::search::encode(q))
    }
    pub fn name(self) -> &'static str {
        match self {
            Engine::Google => "Google",
            Engine::DuckDuckGo => "DuckDuckGo",
            Engine::Bing => "Bing",
            Engine::Brave => "Brave",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Island {
    Status,
    Clipboard,
    Pill,
    Apps,
    Memory,
    Cpu,
    Disk,
    Network,
    Ai,
    Github,
    ScreenTime,
    Wallpaper,
    Gpu,
    /// A movable group of one or more notification-area icons.
    TrayGroup(u16),
}

/// Per-display presentation in the public 1.4 config format. A disconnected
/// display's entry stays saved; only a uniquely identified present display
/// may use it. No pins, account settings or native taskbar writes live here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayPanels {
    #[serde(default,skip_serializing_if="Mount::shared",deserialize_with="Mount::from_profile")]
    pub mount: Mount,
    pub hidden: Vec<Island>,
    pub time_only: bool,
    pub local_apps: bool,
    pub hide_start: bool,
    pub compact: bool,
    /// None follows the shared Status order; Some is an explicit display-local layout.
    #[serde(skip_serializing_if="Option::is_none")]
    pub status_order: Option<crate::status_order::Order>,
    /// Explicit local anchors for stable built-in islands. Center is a real
    /// override (unlike the shared positions list); detached IDs are excluded.
    #[serde(skip_serializing_if="Vec::is_empty")]
    pub anchor_overrides: Vec<IslandPosition>,
}
impl DisplayPanels {
    /// Main PR #7: mirror the complete strip (including Start and pins) by
    /// default. The shared AppsOn preference still applies.
    pub fn apps_and_time() -> Self {
        Self { compact:true, time_only:true, ..Self::default() }
    }
    pub fn shows(&self, i:Island)->bool {
        if self.compact { matches!(i, Island::Apps | Island::Status) }
        else { !self.hidden.contains(&i) }
    }
    pub fn only_time(&self)->bool { self.compact || self.time_only }
    pub fn anchor_override(&self,island:Island)->Option<IslandAnchor>{
        if !Island::ALL.contains(&island){return None;}
        self.anchor_overrides.iter().find(|p|p.island==island).map(|p|p.anchor)
    }
    pub fn set_anchor_override(&mut self,island:Island,anchor:Option<IslandAnchor>)->bool {
        if !Island::ALL.contains(&island)||self.anchor_override(island)==anchor{return false;}
        self.anchor_overrides.retain(|p|p.island!=island);
        if let Some(anchor)=anchor{self.anchor_overrides.push(IslandPosition{island,anchor});}
        true
    }
}

impl Island {
    pub const ALL: &'static [Island] =
        &[Island::Status, Island::Clipboard, Island::Pill, Island::Apps, Island::Memory, Island::Cpu, Island::Disk, Island::Network, Island::Ai, Island::Github, Island::ScreenTime, Island::Wallpaper, Island::Gpu];
    /// The pill and the apps are the bar itself; the rest can be switched off.
    pub fn fixed(self) -> bool {
        matches!(self, Island::Pill | Island::Apps | Island::Status)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub look: Look,
    pub workspaces: BTreeMap<String, crate::workspace::Workspace>,
    pub previous_workspace: Option<crate::workspace::Workspace>,
    #[serde(skip_serializing_if="crate::workspace_suggestions::Settings::is_default")]
    pub workspace_suggestions: crate::workspace_suggestions::Settings,
    pub saved_themes: BTreeMap<String, Appearance>,
    pub bar: Bar,
    pub home: Home,
    pub weather: WeatherCfg,
    pub search: SearchCfg,
    pub alerts: Alerts,
    pub games: Games,
    pub feeds: Feeds,
    pub ai: Ai,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    pub language: Lang,
    pub name: String,
    pub size: Size,
    /// A continuous override; old named sizes still work when it is not set.
    pub scale_percent: Option<u16>,
    pub replace_taskbar: bool,
    pub win_key: bool,
    /// Request a narrow, UAC-approved input helper only when elevated app support is needed.
    pub elevated_input: bool,
    pub alt_tab: bool,
    /// Optional switcher-only scope; old profiles stay all-displays.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub switch_this_screen: bool,
    pub media_keys: bool,
    /// Optional feedback for an actual, explicit Windows master-volume adjustment.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub volume_feedback:bool,
    /// Win+V opens our list of copied things.
    pub clips_key: bool,
    /// Explicit opt-ins; existing profiles keep Windows' new shortcuts.
    pub notifications_key: bool,
    pub sound_key: bool,
    pub sound_win_g: bool,
    pub panel_keys: [u8;3],
    /// Local Ctrl+Esc replacement only; native Start remains the default.
    pub ctrl_esc_key: bool,
    /// Optional local system-tools menu; old profiles keep native Win+X.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub system_tools_key: bool,
    /// Optional explicit Hibernate entry, only with current Windows permission.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub hibernate_menu:bool,
    /// Optional passive lock-key indicator on an already visible existing pill.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub lock_key_hint: bool,
    /// Existing measured keyboard language on an already visible pill only.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub layout_language_hint: bool,
    /// Explicit local-only extra shortcuts; Windows defaults are separate.
    pub shortcuts:crate::custom_shortcuts::Bindings,
    pub clock: Clock,
    /// Draw real seconds on current-time clocks, independently of agenda times.
    pub clock_seconds: bool,
    /// Optional addition: older profiles never gain an explicit date format key.
    #[serde(skip_serializing_if = "DateShows::is_default")]
    pub status_date: DateShows,
    /// Explicit Windows native digits for the live bar clock and date only.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub regional_clock_digits: bool,
    /// Simple mixer by default; only the per-app route controls are hidden.
    pub show_app_audio_routing: bool,
    /// Optional text in the existing Quick Main sliders, never mixer layout.
    #[serde(skip_serializing_if="quick_slider_percent_off")]
    pub quick_slider_percent: bool,
    /// Optional read-only Windows battery saver status in the Power header.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub quick_power_saver_status: bool,
    /// A separate optional draft/Apply brightness slider for measured displays.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub group_brightness: bool,
    /// Opt-in pause of the decorative media waveform when Windows reports
    /// saver active. Global preference, not part of themes/workspaces.
    #[serde(skip_serializing_if="pause_wave_on_saver_off")]
    pub pause_wave_on_saver:bool,
    /// Explicit order of the existing Quick tiles, omitted at the stock order.
    #[serde(skip_serializing_if="crate::quick_tile_order::Order::is_default")]
    pub quick_tile_order: crate::quick_tile_order::Order,
    pub week_starts_monday: bool,
    #[serde(skip_serializing_if="SecondaryCalendar::is_default")]
    pub secondary_calendar: SecondaryCalendar,
    /// Optional real month projection in standalone Calendar only.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub secondary_calendar_month: bool,
    pub welcomed: bool,
    /// Ask GitHub for new versions.
    pub resume_apps:bool,
    pub update_tips:bool,
    pub updates: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub theme: Theme,
    pub glass: Glass,
    /// 0.3 (clear) – 0.95 (nearly solid).
    pub tint: f32,
    pub background: String,
    pub liquid: bool,
    pub blur: u8,
    pub compact: bool,
    pub opacity: u8,
    pub shadow: bool,
    pub shadow_color: String,
    pub shadow_opacity: u8,
    pub outline: bool,
    pub outline_color: String,
    pub outline_opacity: u8,
    pub outline_width: u8,
    /// `#rrggbb`; empty follows the wallpaper.
    pub accent: String,
    pub font: String,
    pub style: MotionStyle,
    pub speed: MotionSpeed,
    pub marquee: bool,
    pub album_colour: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrayGroup {
    pub id: u16,
    pub icons: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IslandPosition {
    pub island: Island,
    pub anchor: IslandAnchor,
}

/// Explicit consent for one reviewed local portable executable. An old profile
/// has no approval; a path without its exact digest never enables the adapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadsetControlApproval {
    pub path: String,
    pub sha256: String,
}

/// An independently pinned wireless battery. Only migrated name-only
/// selections have no stable identity yet; new pins always carry one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatteryPin {
    pub name: String,
    pub id: Option<String>,
}

pub const APP_ICON_MIN: u16 = 16;
pub const APP_ICON_MAX: u16 = 32;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bar {
    /// The Windows display name, never a transient HMONITOR.
    pub displays: BTreeMap<String, DisplayPanels>,
    #[serde(default,skip_serializing_if="Mount::shared",deserialize_with="Mount::from_profile")]
    pub mount: Mount,
    pub edge: Edge,
    pub order: Vec<Island>,
    /// Optional pointer gesture lock. Explicit settings/menu layout edits
    /// remain available; old profiles omit this key entirely.
    #[serde(skip_serializing_if="bar_lock_off")]
    pub locked: bool,
    pub all_screens: bool,
    /// Only with a bar on every screen.
    pub apps_on: AppsOn,
    /// Open panels beside the bar without moving its islands.
    pub floating_panels: bool,
    pub hide: Hide,
    /// Only the decorative glow when the hidden bar is called; not input.
    #[serde(skip_serializing_if="edge_glow_on")]
    pub edge_glow: bool,
    /// Only while the bar never hides.
    pub reserve_space: bool,
    /// App icon size in device-independent pixels.

    pub magnify: bool,
    pub middle_click_closes: bool,
    /// A trailing open-only shortcut, never an app or a drop target.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub recycle_bin: bool,
    /// Existing exact launch route, optional Shift+physical mouse click only.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub shift_click_new_window:bool,
    /// Experimental direct touch only; old mouse/pointer promotion is default.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub experimental_touch:bool,
    pub labels: bool,
    pub disk: DiskShows,
    #[serde(skip_serializing_if="meters_full")]
    pub meters:Meters,
    /// Network throughput labels in decimal SI bits/second. No change to
    /// the measured interface, rate calculation, or polling policy.
    #[serde(skip_serializing_if="network_bits_off")]
    pub bits:bool,
    #[serde(skip_serializing_if = "crate::gpu::automatic")]
    pub gpu: crate::gpu::Selection,
    #[serde(skip_serializing_if = "gpu_load")]
    pub gpu_shows: GpuShows,
    /// Explicit custom dock app IDs. Native Windows taskbar following is opt-in.
    pub pins: Option<Vec<String>>,
    /// Local unpins of imported dock pins. These do not hide running windows.
    /// Ordinary custom pins are simply removed from `pins`.
    pub dock_unpinned: Vec<String>,
    pub icons: BTreeMap<String, String>,
    pub start_pins: Option<Vec<String>>,
    /// Follow the two native Windows layouts independently; local edits remain a fallback.
    pub native_start_pins: bool,
    pub native_taskbar_pins: bool,
    /// Deliberate edits made in Smooth, distinct from the observed native list.
    pub start_local_added: Vec<String>,
    pub start_local_hidden: Vec<String>,
    /// Last complete native observation: ordered fallback on cold restart,
    /// and evidence of a genuine new pin versus an old excluded/renamed pin.
    pub start_native_seen: Option<Vec<crate::pins::NativePinObservation>>,
    /// Native folder evidence only when the complete export itself supplied it.
    /// None means the export is flat; current known local folders still apply.
    pub start_native_folders_seen: Option<BTreeMap<String, Vec<String>>>,
    /// One-time v2 upgrade candidates. Captured only from the already-migrated
    /// profile; edits while an export is pending remove a candidate immediately.
    pub start_restore_v2_once: Option<Vec<String>>,
    /// New policy-3 user actions while the one-time import is still pending.
    /// Retain even when an older observation cannot identify a renamed pin.
    pub start_restore_v2_edits: Vec<crate::pins::StartRestoreEdit>,
    pub start_protect_legacy: bool,
    /// Project explicit Start app pins onto the Smooth bar; never write to Windows.
    pub follow_start_pins: bool,
    pub pin_policy_version:u8,
    pub folders: BTreeMap<String, Vec<String>>,
    pub avatar: String,
    /// Follow the current Windows account picture when no custom avatar was chosen.
    pub account_photo: bool,
    pub all_apps: bool,
    /// Retained for backwards-compatible config files. Clipboard no longer shows a badge.
    pub badge: bool,
    pub icon_size: u16,
    #[serde(skip_serializing_if="AppMarks::is_default")]
    pub app_marks: AppMarks,
    pub spotify_only: bool,
    #[serde(skip_serializing_if="switch_screen_off")]
    pub song_progress: bool,
    /// Optional buttons only over a composed native, non-Spotify music pill.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub native_media_hover: bool,
    #[serde(skip_serializing_if="IdlePill::is_default")]
    pub idle_pill: IdlePill,
    #[serde(skip_serializing_if="String::is_empty")]
    pub idle_pill_text: String,
    /// All independently selected device batteries, in the user's pin order.
    pub battery_pins: Vec<BatteryPin>,
    /// Migration-only old single battery fields. Clear after migration so
    /// explicitly unpinning the last device cannot resurrect it on restart.
    #[serde(skip_serializing_if="Option::is_none")]
    pub headset_battery: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub headset_battery_id: Option<String>,
    pub headsetcontrol: Option<HeadsetControlApproval>,
    pub folders_enabled: bool,
    pub rim_width:u16,pub rim_strength:u16,pub drag_delay:u64,pub player_width: u16,
    pub flat_bar: bool,
    /// Independent edge-to-edge backing beneath the islands.
    pub background: String,
    pub background_opacity: u8,
    pub background_blur: u8,
    pub background_fade: bool,
    pub background_frost:u8,
    pub panel_color:String,
    /// How far the islands sit from their configured screen edge, in DIPs.
    pub edge_offset: u8,
    pub panel_gap: u8,
    pub panel_radius: u8,
    pub tray_order: Vec<String>,
    #[serde(skip_serializing_if="crate::status_order::Order::is_empty")]
    pub status_order: crate::status_order::Order,
    /// Conditional, read-only virtual desktop position; old layouts omit it.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub virtual_desktop_indicator: bool,
    pub tray_groups: Vec<TrayGroup>,
    /// Missing entries keep the old centred layout.
    pub positions: Vec<IslandPosition>,
    pub wheel_audio:bool,
    pub discord_enabled:bool,
    pub discord_mode:u8,
    pub discord_placed:bool,
    pub discord_mic:bool,
    pub discord_ears:bool,
    /// A single movable Discord Voice item; individual controls and old positions remain intact.
    #[serde(skip_serializing_if="switch_screen_off")]
    pub discord_voice_grouped:bool,
    pub hidden_controls: Vec<String>,
    pub wireless_icons: bool,
    pub sharp_tray: bool,
    pub tray_toggle: bool,
    pub show_hidden_tray: bool,
    pub desktop_button: bool,
    pub split_controls: bool,
    pub classic_home: bool,
    pub switch_close: bool,
    pub preview_ms: u64,
    pub preview_size: u16,
    #[serde(skip_serializing_if="HoverPreviews::is_default")]
    pub hover_previews:HoverPreviews,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Home {
    pub center_rows:u8,
    pub media: bool,
    pub timer: bool,
    pub stash: bool,
    pub todo: bool,
    pub notifications: bool,
    pub calendar: bool,
    pub focus_minutes: i64,
    #[serde(skip_serializing_if="crate::timer_presets::is_default")]
    pub timer_presets:Vec<u16>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeatherCfg {
    pub temperature_only: bool,
    pub town: Option<Town>,
    pub units: Units,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchCfg {
    pub project_folders: Vec<String>,
    pub disabled_shortcuts: Vec<String>,
    pub engine: Engine,
    pub files: bool,
    pub recent: bool,
    #[serde(skip_serializing_if="start_folder_links_off")]
    pub start_folder_links: bool,
    /// User-selected exact launcher digests, only for the All apps list.
    #[serde(skip_serializing_if="BTreeMap::is_empty")]
    pub start_hidden_apps:crate::start_visibility::Hidden,
    #[serde(skip_serializing_if="StartSize::is_default")]
    pub start_size: StartSize,
    #[serde(skip_serializing_if="StartAt::is_default")]
    pub start_at: StartAt,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alerts {
    pub calendar_reminders: crate::calendar_reminders::Settings,
    pub messengers: BTreeMap<String, crate::messenger::Preview>,
    pub messenger_attention: bool,
    pub do_not_disturb: bool,
    pub in_pill: bool,
    pub codes: bool,
    pub mask_codes: bool,
    pub seconds: u32,
    pub agents: Agents,
    /// Screenshots wait in the pill for a moment, to be dragged somewhere.
    pub shots: bool,
    pub muted: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Games {
    pub step_aside: bool,
    pub panel_shortcuts: bool,
    pub exes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Feeds {
    pub github: String,
    pub calendars: Vec<String>,
    pub clipboard: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ai {
    /// Read what T3 Code knows.
    pub t3: bool,
    /// Read only the Smooth-owned Claude Code status-line output.
    pub claude: bool,
    pub claude_desktop: bool,
    pub codex: bool,
    /// Files and https addresses with numbers of one's own.
    pub sources: Vec<String>,
    pub number: Number,
    /// Display two separately evidenced windows, not two aliases of one reading.
    #[serde(skip_serializing_if="ai_both_off")]
    pub both: bool,
    pub count: Count,
    pub detail: Detail,
    #[serde(skip_serializing_if="ai_bar_limits_legacy")]
    pub bar_limits: BarLimits,
    /// Optional visual grouping in the full AI panel. Existing seats and
    /// individual observations remain independent; there is no new source.
    #[serde(skip_serializing_if="ai_grouped_off")]
    pub grouped:bool,
    pub warn: bool,
    /// By account. For the others see `usage::seats`.
    pub accounts: BTreeMap<String, Seat>,
}

fn switch_screen_off(value:&bool)->bool{!*value}
fn quick_slider_percent_off(value:&bool)->bool{!*value}
fn pause_wave_on_saver_off(value:&bool)->bool{!*value}
fn bar_lock_off(value:&bool)->bool{!*value}
fn meters_full(value:&Meters)->bool{*value==Meters::Full}
fn network_bits_off(value:&bool)->bool{!*value}
fn edge_glow_on(value:&bool)->bool{*value}
fn ai_both_off(value:&bool)->bool{!*value}
fn ai_grouped_off(value:&bool)->bool{!*value}
fn ai_bar_limits_legacy(value:&BarLimits)->bool{*value==BarLimits::Legacy}

impl Default for General {
    fn default() -> Self {
        Self {
            language: Lang::Auto,
            name: String::new(),
            size: Size::Normal,
            scale_percent: None,
            replace_taskbar: true,
            win_key: true,
            elevated_input: true,
            alt_tab: true,
            switch_this_screen:false,
            media_keys: true,
            volume_feedback:false,
            clips_key: true,
            notifications_key: false,
            sound_key: false,
            sound_win_g: false,
            panel_keys: [0,1,2],
            ctrl_esc_key: false,
            system_tools_key: false,
            hibernate_menu:false,
            lock_key_hint: false,
            layout_language_hint: false,
            shortcuts:Default::default(),
            clock: Clock::Auto,
            clock_seconds: false,
            status_date: DateShows::Day,
            regional_clock_digits: false,
            show_app_audio_routing: false,
            quick_slider_percent: false,
            quick_power_saver_status: false,
            group_brightness: false,
            pause_wave_on_saver:false,
            quick_tile_order: Default::default(),
            week_starts_monday: true,
            secondary_calendar:SecondaryCalendar::Off,
            secondary_calendar_month:false,
            welcomed: false,
            resume_apps:true,
            update_tips:true,
            updates: true,
        }
    }
}
impl General {
    pub fn interface_percent(&self) -> u16 {
        self.scale_percent.unwrap_or_else(|| (self.size.factor() * 100.0).round() as u16)
    }
    pub fn interface_scale(&self) -> f32 {
        self.interface_percent() as f32 / 100.0
    }
}
/// Only visual properties are shared by themes. Never snapshot pins, accounts or shortcuts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub look:Look,
    pub panel_color:String,
    pub flat_bar:bool,
    pub background:String,
    pub opacity:u8,
    pub blur:u8,
    pub fade:bool,
    pub frost:u8,
    pub rim_width:u16,
    pub rim_strength:u16,
}
impl Default for Appearance {
    fn default()->Self {Self::capture(&Config::default())}
}
impl Appearance {
    pub fn capture(cfg:&Config)->Self {
        let b=&cfg.bar;
        Self {look:cfg.look.clone(),panel_color:b.panel_color.clone(),flat_bar:b.flat_bar,background:b.background.clone(),
            opacity:b.background_opacity,blur:b.background_blur,fade:b.background_fade,frost:b.background_frost,rim_width:b.rim_width,rim_strength:b.rim_strength}
    }
    pub fn apply(&self,c:&mut Config){
        let b=&mut c.bar;
        c.look=self.look.clone();
        b.panel_color=self.panel_color.clone();
        b.flat_bar=self.flat_bar;
        b.background=self.background.clone();
        b.background_opacity=self.opacity;
        b.background_blur=self.blur;
        b.background_fade=self.fade;
        b.background_frost=self.frost.min(100);
        b.rim_width=self.rim_width;
        b.rim_strength=self.rim_strength;
    }
    pub fn preset(index:usize)->Self {
        let mut a=Self::default();
        let (panel,bg,accent,light)=match index {
            1=>("#15161a","#000000","#a4baff",false),
            2=>("#faf8f4","#e5e0d8","#78543d",true),
            3=>("#303134","#202124","#b9c4d5",false),
            4=>("#f6f8fa","#dce2e8","#375d83",true),
            5=>("#292623","#171513","#deb994",false),
            6=>("#f7f6ef","#deded0","#526447",true),
            7=>("#142127","#081013","#8cd7ca",false),
            8=>("#221d28","#100e13","#d1b4ee",false),
            9=>("#eef3fa","#dce4ef","#255684",true),
            10=>("#192332","#08182e","#99caff",false),
            11=>("#f2f6fa","#edf6ff","#285884",true),
            12=>("#1d1e22","#101116","#cccfe3",false),
            13=>("#292135","#2b1639","#e7adfa",false),
            14=>("#f5ece6","#ffe2cc","#964731",true),
            15=>("#132c2c","#052a28","#88e8ce",false),
            _=>return a,
        };
        a.look.theme=if light {Theme::Light} else {Theme::Dark};
        a.look.accent=accent.into();
        a.look.background=panel.into();
        a.look.liquid=false;
        a.look.shadow_opacity=22;
        a.panel_color=panel.into();
        a.background=bg.into();
        a.flat_bar=true;
        a.fade=false;
        (a.opacity,a.blur,a.frost,a.fade)=match index{
            10=>(34,14,32,true),
            11=>(44,19,58,false),
            12=>(18,5,8,true),
            13=>(40,24,44,true),
            14=>(48,12,34,false),
            15=>(30,9,24,true),
            _=>(100,0,0,false),
        };
        a
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;
    #[test]
    fn presets_keep_the_strip_opaque_and_unblurred(){
        for index in 1..=9 {
            let a=Appearance::preset(index);
            assert!(a.flat_bar && !a.fade);
            assert_eq!((a.opacity,a.blur),(100,0));
        }
    }
    #[test]
    fn frosted_presets_roundtrip_and_legacy_defaults_are_clear(){
        assert_eq!(Config::parse("[bar]\nbackground_blur=1").bar.background_frost,0);
        for i in 10..=15{
            let mut cfg=Config::default();
            let a=Appearance::preset(i);
            assert!(a.blur>0&&a.frost>0&&a.opacity<100);
            a.apply(&mut cfg);
            cfg.saved_themes.insert("Test".into(),a.clone());
            let saved=Config::parse(&toml::to_string(&cfg).unwrap());
            assert_eq!(Appearance::capture(&saved),a);
            assert_eq!(saved.saved_themes["Test"],a);
            Appearance::preset(1).apply(&mut cfg);
            assert_eq!(cfg.bar.background_frost,0);
        }
    }
    #[test]
    fn saved_theme_survives_reset_without_restoring_pins(){
        let mut c=Config::default();
        Appearance::preset(5).apply(&mut c);
        c.saved_themes.insert("Saved".into(),Appearance::capture(&c));
        let mut c=Config::parse(&toml::to_string(&c).unwrap());
        c.bar.start_pins=Some(vec!["app".into()]);
        Appearance::default().apply(&mut c);
        assert_eq!(Appearance::capture(&c),Appearance::default());
        c.saved_themes["Saved"].clone().apply(&mut c);
        assert_eq!(Appearance::capture(&c),Appearance::preset(5));
        assert_eq!(c.bar.start_pins.unwrap(),["app"]);
    }
}

impl Default for Look {
    fn default() -> Self {
        Self {
            theme: Theme::Auto,
            glass: Glass::Live,
            tint: 0.62,
            background: String::new(),
            liquid: true,
            blur: 8,
            compact: true,
            opacity: 100,
            shadow: true,
            shadow_color: String::new(),
            shadow_opacity: 52,
            outline: true,
            outline_color: String::new(),
            outline_opacity: 100,
            outline_width: 1,
            accent: String::new(),
            font: String::new(),
            style: MotionStyle::Springy,
            speed: MotionSpeed::Normal,
            marquee: true,
            album_colour: true,
        }
    }
}
impl Default for Bar {
    fn default() -> Self {
        use Island::*;
        Self {
            displays: BTreeMap::new(),
            mount: Mount::Shared,
            edge: Edge::Bottom,
            order: vec![Clipboard, Pill, Apps, Status],
            locked: false,
            all_screens: true,
            apps_on: AppsOn::Everywhere,
            floating_panels: true,
            hide: Hide::Never,
            edge_glow: true,
            reserve_space: true,

            magnify: true,
            middle_click_closes: false,
            recycle_bin: false,
            shift_click_new_window:false,
            experimental_touch:false,
            labels: true,
            disk: DiskShows::Free,
            meters:Meters::Full,
            bits:false,
            gpu: Default::default(),
            gpu_shows: GpuShows::Load,
            pins: None,
            dock_unpinned: vec![],
            icons: BTreeMap::new(),
            start_pins: None,
            native_start_pins: true,
            native_taskbar_pins: false,
            start_local_added: vec![],
            start_local_hidden: vec![],
            start_native_seen: None,
            start_native_folders_seen: None,
            start_restore_v2_once: None,
            start_restore_v2_edits: vec![],
            start_protect_legacy: false,
            follow_start_pins: false,
            pin_policy_version: 3,
            folders: BTreeMap::new(),
            avatar: String::new(),
            account_photo: true,
            all_apps: false,
            badge: false,
            icon_size: 28,
            app_marks: AppMarks::Dots,
            spotify_only: false,
            song_progress:false,
            native_media_hover:false,
            idle_pill:IdlePill::Legacy,
            idle_pill_text:String::new(),
            battery_pins: vec![],
            headset_battery: None,
            headset_battery_id: None,
            headsetcontrol: None,
            folders_enabled: true,
            rim_width:15,rim_strength:28,drag_delay:450,player_width: 254,
            flat_bar: true,
            background: String::new(),
            background_opacity: 100,
            background_blur: 0,
            background_fade: false,
            background_frost:0,
            panel_color:String::new(),
            edge_offset: 5,
            panel_gap: 8,
            panel_radius: 24,
            tray_order: vec![],
            status_order: Default::default(),
            virtual_desktop_indicator: false,
            tray_groups: vec![],
            positions: vec![IslandPosition{island:Status,anchor:IslandAnchor::Right}],
            wheel_audio:true,discord_enabled:true, discord_mode:0,discord_placed:false,discord_mic:false,discord_ears:true,discord_voice_grouped:false,
            hidden_controls: vec!["control:network".into(),"control:power".into()],
            wireless_icons: true,
            sharp_tray: true,
            tray_toggle: true,
            show_hidden_tray: true,
            desktop_button:false,
            split_controls: true,
            classic_home: false,
            switch_close: true,
            preview_ms: 80,
            preview_size: 184,
            hover_previews:HoverPreviews::Always,
        }
    }
}
impl Bar {
    /// This mode neither enables islands nor changes their order/anchors.
    /// The caller must pass its actual horizontal-axis proof; an independent
    /// vertical layout has no compact-format admission from this change.
    pub fn meters_for(&self,island:Island,horizontal:bool)->Meters{
        if horizontal&&matches!(island,Island::Cpu|Island::Memory|Island::Disk|Island::Network){self.meters}
        else{Meters::Full}
    }
    pub fn default_status_order(&self)->Vec<crate::status_order::Item>{
        use crate::status_order::Item;
        let mut order=Item::defaults(self.battery_pins.iter().map(|pin|Item::battery(pin.id.as_deref(),&pin.name)));
        if self.discord_voice_grouped {
            let at=order.iter().position(|item|*item==Item::DiscordMic).unwrap_or(order.len());
            order.insert(at,Item::DiscordVoice);
        }
        if self.virtual_desktop_indicator {
            let at=order.iter().position(|item|*item==Item::Clock).unwrap_or(order.len());
            order.insert(at,Item::VirtualDesktop);
        }
        order
    }
    fn repair_battery_pins(&mut self) {
        let name=self.headset_battery.take();
        let id=self.headset_battery_id.take();
        if self.battery_pins.is_empty() {
            if let Some(name)=name.filter(|n|!n.trim().is_empty()) {
                self.battery_pins.push(BatteryPin{name,id});
            }
        }
        // Identity, not a product name, distinguishes current pins. A
        // name-only legacy fallback remains unresolved until a complete
        // unique Bluetooth observation can bind it.
        let (mut ids,mut legacy)=(std::collections::HashSet::new(),std::collections::HashSet::new());
        self.battery_pins.retain(|p|!p.name.trim().is_empty() && match &p.id {
            Some(id)=>ids.insert(id.clone()),
            None=>legacy.insert(p.name.to_lowercase()),
        });
    }
    pub fn dock_pin_excluded(&self, id: &str) -> bool {
        self.dock_unpinned.iter().any(|h| h.eq_ignore_ascii_case(id))
    }
    pub fn exclude_dock_pin(&mut self, id: String) {
        if !self.dock_pin_excluded(&id) { self.dock_unpinned.push(id); }
    }
    pub fn allow_dock_pin(&mut self, id: &str) {
        self.dock_unpinned.retain(|h| !h.eq_ignore_ascii_case(id));
    }

    pub fn anchor(&self, island: Island) -> IslandAnchor {
        self.positions.iter().find(|p| p.island == island).map_or(IslandAnchor::Center, |p| p.anchor)
    }

    pub fn set_anchor(&mut self, island: Island, anchor: IslandAnchor) {
        self.positions.retain(|p| p.island != island);
        if anchor != IslandAnchor::Center {
            self.positions.push(IslandPosition { island, anchor });
        }
    }

    /// Look up an existing group, including icons whose program is not currently running.
    pub fn tray_group(&self, id: u16) -> Option<&TrayGroup> {
        self.tray_groups.iter().find(|g| g.id == id)
    }

    fn unused_tray_group_id(&self,id:u16)->bool {
        // A disconnected display may still hide an old detached panel. Do
        // not let recycling its numeric ID silently hide a new panel.
        self.tray_group(id).is_none() && !self.displays.values().any(|p|p.hidden.contains(&Island::TrayGroup(id)))
    }
    fn next_tray_group(&self) -> Option<u16> {
        (1..=u16::MAX).find(|id| self.unused_tray_group_id(*id))
    }

    /// Move an icon into another group (or make a new standalone panel), without duplicating it.
    pub fn place_tray_icon(&mut self, icon: String, target: Option<u16>, before: Option<&str>) -> Option<u16> {
        if icon.is_empty() || before.is_some_and(|b| b == icon) {
            return None;
        }
        let id = match target {
            Some(id) if self.tray_group(id).is_some() => id,
            Some(_) => return None,
            None => self.next_tray_group()?,
        };
        // Validate the destination before touching the original group.
        if self.tray_group(id).is_some_and(|g| g.icons.len() >= 12 && !g.icons.contains(&icon)) {
            return None;
        }
        if target.is_none() {
            self.tray_groups.push(TrayGroup { id, icons: vec![] });
            self.order.push(Island::TrayGroup(id));
        }
        for g in &mut self.tray_groups {
            g.icons.retain(|i| i != &icon);
        }
        let g = self.tray_groups.iter_mut().find(|g| g.id == id)?;
        let at = before.and_then(|b| g.icons.iter().position(|i| i == b)).unwrap_or(g.icons.len());
        g.icons.insert(at, icon);
        self.clean_tray_groups();
        Some(id)
    }

    pub fn remove_tray_icon(&mut self, id: u16, icon: &str) {
        if let Some(g) = self.tray_groups.iter_mut().find(|g| g.id == id) {
            g.icons.retain(|i| i != icon);
        }
        self.clean_tray_groups();
    }

    pub fn remove_tray_group(&mut self, id: u16) {
        self.tray_groups.retain(|g| g.id != id);
        self.clean_tray_groups();
    }

    /// Place all source items after the destination's items; a rejected merge leaves both panels intact.
    pub fn merge_tray_groups(&mut self, source: u16, dest: u16) -> bool {
        if source == dest {
            return false;
        }
        let Some(source_group) = self.tray_group(source) else { return false };
        let Some(dest_group) = self.tray_group(dest) else { return false };
        if source_group.icons.len() + dest_group.icons.len() > 12 {
            return false;
        }
        let icons = source_group.icons.clone();
        self.remove_tray_group(source);
        self.tray_groups.iter_mut().find(|g| g.id == dest).unwrap().icons.extend(icons);
        true
    }

    pub fn split_tray_group(&mut self, id: u16) {
        let Some(g) = self.tray_group(id).filter(|g| g.icons.len() > 1).cloned() else { return };
        let anchor = self.anchor(Island::TrayGroup(id));
        let Some(at) = self.order.iter().position(|i| *i == Island::TrayGroup(id)) else { return };
        let ids: Vec<_> = (1..=u16::MAX).filter(|id| self.unused_tray_group_id(*id)).take(g.icons.len() - 1).collect();
        if ids.len() + 1 != g.icons.len() {
            return;
        }
        // Keep the first item in the original panel, and place the rest next to it.
        self.tray_groups.iter_mut().find(|x| x.id == id).unwrap().icons.truncate(1);
        for (n, (new, icon)) in ids.into_iter().zip(g.icons.into_iter().skip(1)).enumerate() {
            let island = Island::TrayGroup(new);
            self.tray_groups.push(TrayGroup { id: new, icons: vec![icon] });
            self.order.insert((at + n + 1).min(self.order.len()), island);
            self.set_anchor(island, anchor);
        }
    }

    fn clean_tray_groups(&mut self) {
        self.tray_groups.retain(|g| !g.icons.is_empty());
        let exists = |i: Island| match i {
            Island::TrayGroup(id) => self.tray_groups.iter().any(|g| g.id == id),
            _ => true,
        };
        self.order.retain(|i| exists(*i));
        self.positions.retain(|p| exists(p.island));
    }
}

impl Default for Home {
    fn default() -> Self {
        Self { center_rows:7, media: true, timer: true, stash: true, todo: true, notifications: true, calendar: true, focus_minutes: 25, timer_presets:crate::timer_presets::defaults() }
    }
}
impl Default for WeatherCfg {
    fn default() -> Self {
        Self { town: None, units: Units::Celsius, temperature_only:false }
    }
}
fn start_folder_links_off(value: &bool) -> bool { !*value }
impl Default for SearchCfg {
    fn default() -> Self {
        Self { project_folders: vec![], disabled_shortcuts: vec![], engine: Engine::Google, files: true, recent: false, start_folder_links: false, start_hidden_apps:BTreeMap::new(),
            start_size:StartSize::Normal,start_at:StartAt::Legacy }
    }
}
impl Default for Alerts {
    fn default() -> Self {
        Self { calendar_reminders: Default::default(), messengers:BTreeMap::new(), messenger_attention:true, do_not_disturb: false, in_pill: true, codes: true, mask_codes: false, seconds: 6, agents: Agents::Off, shots: true, muted: vec![] }
    }
}
impl Default for Games {
    fn default() -> Self {
        Self { step_aside: true, panel_shortcuts: true, exes: vec![] }
    }
}
impl Default for Feeds {
    fn default() -> Self {
        Self { github: String::new(), calendars: vec![], clipboard: true }
    }
}

impl Default for Ai {
    fn default() -> Self {
        Self { t3: true, claude: true, claude_desktop: false, codex: true, sources: vec![], number: Number::Fullest, both:false, count: Count::Left, detail: Detail::Rings, bar_limits:BarLimits::Legacy, grouped:false, warn: true, accounts: BTreeMap::new() }
    }
}
impl Ai {
    /// Preserve the existing refresh policy for earlier AI changes, while
    /// purely new display options only repaint already loaded observations.
    pub fn refresh_after_edit(&self,previous:&Self)->bool{
        let mut previous=previous.clone();
        previous.both=self.both;
        previous.bar_limits=self.bar_limits;
        previous.grouped=self.grouped;
        &previous!=self
    }
    /// What to show for a limit of which this share, 0–1, is used.
    pub fn shown(&self, used: f32) -> f32 {
        match self.count {
            Count::Left => 1.0 - used,
            Count::Used => used,
        }
    }
}
/// Only fresh or recovered settings need an extra first-write proof. Raw
/// profile bytes are kept locally and never formatted or logged.
pub struct ConfigStartup {
    pub config: Config,
    pub migrate_dock: bool,
    pub first_write: Option<ConfigWriteLease>,
}
pub enum ConfigWriteLease { Missing, Recovered(Vec<u8>) }

impl Config {
    /// Index by physical Win+A, Win+B or Win+S/Q. Only a permutation of
    /// three equally privileged panel actions may be stored.
    pub fn panel_keys(&self)->[u8;3]{
        let keys=self.general.panel_keys;
        let mut sorted=keys;sorted.sort_unstable();
        if sorted==[0,1,2]{keys}else{[0,1,2]}
    }
    pub fn swap_panel_key(&mut self,action:u8,key:usize){
        let mut keys=self.panel_keys();
        if let Some(i)=keys.iter().position(|v|*v==action){
            if key<keys.len(){keys.swap(i,key);self.general.panel_keys=keys;}
        }
    }

    /// One bad value must not throw away the whole file, so each section is read on its own.
    pub fn parse(text: &str) -> Config {
        let Ok(t) = text.parse::<toml::Table>() else { return Config::default() };
        fn section<T: for<'a> Deserialize<'a> + Default + Serialize>(t: &toml::Table, k: &str) -> T {
            let Some(v) = t.get(k) else { return T::default() };
            if let Ok(x) = v.clone().try_into() {
                return x;
            }
            // Drop the keys that do not parse, keep the rest.
            let mut good = toml::Table::new();
            for (key, val) in v.as_table().into_iter().flatten() {
                let mut one = toml::Table::new();
                one.insert(key.clone(), val.clone());
                if toml::Value::Table(one).try_into::<T>().is_ok() {
                    good.insert(key.clone(), val.clone());
                }
            }
            toml::Value::Table(good).try_into().unwrap_or_default()
        }
        let mut c = Config {
            general: section(&t, "general"),
            look: section(&t, "look"),
            workspaces:section(&t,"workspaces"),
            previous_workspace:section(&t,"previous_workspace"),
            workspace_suggestions:section(&t,"workspace_suggestions"),
            saved_themes:section(&t,"saved_themes"),
            bar: section(&t, "bar"),
            home: section(&t, "home"),
            weather: section(&t, "weather"),
            search: section(&t, "search"),
            alerts: section(&t, "alerts"),
            games: section(&t, "games"),
            feeds: section(&t, "feeds"),
            ai: section(&t, "ai"),
        };
        // Native Start can be followed without turning Windows or Start into dock pins.
        // Legacy 1.1.1 defaulted to flattening its Start; 1.1.2 explicitly broke that migration.
        let policy = t.get("bar").and_then(|b| b.get("pin_policy_version")).and_then(toml::Value::as_integer).unwrap_or(0);
        if policy == 0 { c.bar.follow_start_pins = false; }
        // Retire the old fully-hidden-app list. On a custom bar, an excluded
        // stored pin becomes an ordinary unpin. If following an external pin
        // source, retain local pin exclusions only for that imported layout.
        // Never touch Start pins or groups as part of this dock migration.
        if let Some(old) = t.get("bar").and_then(|b| b.get("hidden_apps")).and_then(toml::Value::as_array) {
            let legacy: Vec<&str> = old.iter().filter_map(toml::Value::as_str).filter(|s| !s.is_empty()).collect();
            if let Some(pins) = &mut c.bar.pins {
                pins.retain(|id| !legacy.iter().any(|h| h.eq_ignore_ascii_case(id)));
            }
            if c.bar.native_taskbar_pins {
                // Native pins are read asynchronously, not written or guessed.
                // Preserve a conservative local idle-unpin override until the
                // user explicitly restores that pin.
                for h in legacy { c.bar.exclude_dock_pin(h.to_owned()); }
            } else if !c.bar.native_start_pins && c.bar.follow_start_pins {
                // We already know the saved projection source: only old
                // exclusions actually in that source need a local override.
                let projected: Vec<_> = c.bar.start_pins.as_deref().unwrap_or_default().iter()
                    .filter(|id| legacy.iter().any(|h| h.eq_ignore_ascii_case(id))).cloned().collect();
                for id in projected { c.bar.exclude_dock_pin(id); }
            }
        }
        if policy < 3 && c.bar.start_native_seen.is_none() {
            // Keep an older local list visible until the initial full import.
            // Its explicit unpins remain exclusions, but omission alone isn't
            // a deletion record when the older version imported native pins.
            c.bar.start_protect_legacy = c.bar.start_pins.is_some();
        }
        // v2 merged earlier inferred exclusions with explicit unpins, without
        // recording which was which. Restore that already-migrated profile's
        // present native candidates once, after an actual complete export.
        // Profiles skipping v2 retain their distinguishable explicit removals.
        if policy == 2 && c.bar.start_native_seen.is_some() && !c.bar.start_local_hidden.is_empty() {
            c.bar.start_restore_v2_once = Some(c.bar.start_local_hidden.clone());
        }
        if policy < 3 { c.bar.pin_policy_version = 3; }
        // A valid new list, including [], is authoritative over any old
        // single-pin fields left by a previous version. Never reimport them.
        if t.get("bar").and_then(|b|b.get("battery_pins"))
            .is_some_and(|v|v.clone().try_into::<Vec<BatteryPin>>().is_ok()) {
            c.bar.headset_battery=None;c.bar.headset_battery_id=None;
        }
        c.repair();
        c
    }
    pub fn repair(&mut self) {
        self.workspace_suggestions.repair();
        self.alerts.calendar_reminders.repair();
        self.general.shortcuts.repair();
        crate::start_visibility::repair(&mut self.search.start_hidden_apps);
        self.bar.repair_battery_pins();
        let mut seen_folders = std::collections::HashSet::new();
        self.search.project_folders.retain(|p| !p.is_empty() && seen_folders.insert(p.to_lowercase()));
        self.workspaces.retain(|name, _| crate::workspace::valid_name(name));
        if self.bar.start_restore_v2_once.is_none() {
            self.bar.start_restore_v2_edits.clear();
        } else {
            let mut latest = std::collections::HashSet::new();
            self.bar.start_restore_v2_edits.reverse();
            self.bar.start_restore_v2_edits.retain(|edit| !edit.key.is_empty() && latest.insert(edit.key.to_ascii_lowercase()));
            self.bar.start_restore_v2_edits.reverse();
        }
        let mut unpinned = std::collections::HashSet::new();
        self.bar.dock_unpinned.retain(|id| !id.is_empty() && unpinned.insert(id.to_ascii_lowercase()));
        let (mut ids, mut icons) = (std::collections::HashSet::new(), std::collections::HashSet::new());
        self.bar.tray_groups.retain_mut(|g| {
            if g.id == 0 || !ids.insert(g.id) {
                return false;
            }
            g.icons.retain(|i| !i.is_empty() && icons.insert(i.clone()));
            g.icons.truncate(12);
            !g.icons.is_empty()
        });
        self.bar.clean_tray_groups();
        let mut seen = std::collections::HashSet::new();
        self.bar.order.retain(|i| seen.insert(*i));
        for g in &self.bar.tray_groups {
            if seen.insert(Island::TrayGroup(g.id)) {
                self.bar.order.push(Island::TrayGroup(g.id));
            }
        }
        let mut positions = std::collections::HashSet::new();
        self.bar.positions.retain(|p| p.anchor != IslandAnchor::Center && positions.insert(p.island));
        // A numeric detached group may denote a different composition after
        // a workspace restore. Never allow it into the local anchor model.
        for profile in self.bar.displays.values_mut(){
            let mut seen=std::collections::HashSet::new();
            profile.anchor_overrides.retain(|p|Island::ALL.contains(&p.island)&&seen.insert(p.island));
        }
        for (must, at) in [(Island::Pill, self.bar.order.len() / 2), (Island::Status, 0), (Island::Apps, usize::MAX)] {
            if !self.bar.order.contains(&must) {
                self.bar.order.insert(at.min(self.bar.order.len()), must);
            }
        }
        self.look.tint = if self.look.tint.is_finite() { self.look.tint.clamp(0.3, 0.95) } else { 0.62 };
        if self.look.accent!="windows" && Color::parse(&self.look.accent).is_none(){self.look.accent.clear();}
        for hex in [ &mut self.look.background, &mut self.look.shadow_color, &mut self.look.outline_color, &mut self.bar.background, &mut self.bar.panel_color] {
            if !hex.is_empty() && Color::parse(hex).is_none() {
                hex.clear();
            }
        }
        self.general.scale_percent = self.general.scale_percent.map(|n| n.clamp(80, 140));
        self.look.blur = self.look.blur.min(30);
        self.look.opacity = self.look.opacity.min(100);
        self.look.shadow_opacity = self.look.shadow_opacity.min(100);
        self.look.outline_opacity = self.look.outline_opacity.min(100);
        self.look.outline_width = self.look.outline_width.clamp(1, 5);
        self.bar.icon_size = self.bar.icon_size.clamp(APP_ICON_MIN, APP_ICON_MAX);
        self.bar.player_width = self.bar.player_width.clamp(224, 320);
        self.bar.idle_pill_text=IdlePill::text(&self.bar.idle_pill_text);
        self.bar.background_opacity = self.bar.background_opacity.min(100);
        self.bar.background_blur = self.bar.background_blur.min(30);
        self.bar.background_frost=self.bar.background_frost.min(100);
        self.bar.edge_offset = self.bar.edge_offset.min(36);
        self.bar.panel_gap = self.bar.panel_gap.clamp(2, 24);
        self.bar.panel_radius = self.bar.panel_radius.min(24);
        self.bar.rim_width=self.bar.rim_width.min(40);self.bar.rim_strength=self.bar.rim_strength.min(100);self.bar.drag_delay=self.bar.drag_delay.min(2000);self.bar.preview_ms = self.bar.preview_ms.clamp(40, 1000);
        self.bar.preview_size = self.bar.preview_size.clamp(120, 260);
        if let Some(pins) = &self.bar.start_pins {
            let mut used = std::collections::HashSet::new();
            self.bar.folders.retain(|name, ids| {
                ids.retain(|id| pins.contains(id) && used.insert(id.clone()));
                !name.is_empty() && !ids.is_empty()
            });
        }
        self.alerts.seconds = self.alerts.seconds.clamp(2, 60);
        self.home.focus_minutes = self.home.focus_minutes.clamp(1, 240);
        crate::timer_presets::repair(&mut self.home.timer_presets);
    }
    fn fresh_profile() -> Config {
        let mut c=Config::default();
        c.general.notifications_key=true;
        if let Some(id)=c.bar.place_tray_icon("control:headset".into(),None,None) {
            let group=Island::TrayGroup(id);
            c.bar.set_anchor(group,IslandAnchor::Right);
            c.bar.order.retain(|i|*i!=group);
            let status=c.bar.order.iter().position(|i|*i==Island::Status).unwrap_or(c.bar.order.len());
            c.bar.order.insert(status,group);
        }
        c
    }
    /// Check that the stable settings decoder would retain the user's keys
    /// and values. Reviewed additive 1.9 options are only available in the
    /// source version and remain in the exact local backup.
    pub fn downgrade_profile(raw: Vec<u8>) -> bool {
        use toml::Value::{Array, Table};
        fn preserved(old: &toml::Value, again: &toml::Value) -> bool {
            match (old, again) {
                (Table(a), Table(b)) => a.iter().all(|(k, v)| b.get(k).is_some_and(|got| preserved(v, got))),
                (Array(a), Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(v, got)| preserved(v, got)),
                _ => old == again,
            }
        }
        fn remove_additive_status_slots(table:&mut toml::Table)->bool{
            let Some(value)=table.get_mut("status_order")else{return true;};
            let Some(rows)=value.as_array_mut()else{return false;};
            if !rows.iter().all(|v|v.as_str().is_some())
                ||["virtual-desktops","discord-voice","notes"].into_iter().any(|key|rows.iter().filter(|v|v.as_str()==Some(key)).count()>1){return false;}
            rows.retain(|v|!matches!(v.as_str(),Some("virtual-desktops"|"discord-voice"|"notes")));true
        }
        fn projected_status_slots(root:&mut toml::Table)->bool{
            if let Some(Table(bar))=root.get_mut("bar"){
                if let Some(extra)=bar.remove("virtual_desktop_indicator"){if extra.as_bool().is_none(){return false;}}
                if !remove_additive_status_slots(bar){return false;}
                if let Some(Table(displays))=bar.get_mut("displays"){
                    for (_,profile) in displays.iter_mut(){if let Table(p)=profile{if !remove_additive_status_slots(p){return false;}}}
                }
            }
            if let Some(Table(workspaces))=root.get_mut("workspaces"){
                for (_,workspace) in workspaces.iter_mut(){if let Table(w)=workspace{if !remove_additive_status_slots(w){return false;}}}
            }
            if let Some(Table(previous))=root.get_mut("previous_workspace"){if !remove_additive_status_slots(previous){return false;}}
            true
        }
        let read = crate::store::decode_text(raw);
        if read.bad_encoding { return false; }
        let Ok(mut original) = read.text.parse::<toml::Table>() else { return false; };
        if let Some(Table(general)) = original.get_mut("general") {
            if let Some(order) = general.remove("quick_tile_order") {
                if !crate::quick_tile_order::Order::valid_roll_back_value(order) { return false; }
            }
            if let Some(status_date) = general.remove("status_date") {
                if !matches!(status_date.as_str(), Some("day" | "windows" | "full" | "off")) { return false; }
            }
            // The earlier Gregorian-only reader cannot display these
            // reviewed secondary labels. Keep everything else in the exact
            // raw backup and reject unsupported/ill-typed calendar choices.
            if let Some(calendar)=general.remove("secondary_calendar"){
                if !matches!(calendar.as_str(),Some("off"|"persian"|"islamic"|"hebrew")){return false;}
            }
            for reviewed in ["switch_this_screen", "quick_slider_percent", "quick_power_saver_status", "system_tools_key", "lock_key_hint", "regional_clock_digits", "layout_language_hint", "pause_wave_on_saver", "volume_feedback", "group_brightness", "hibernate_menu", "secondary_calendar_month"] {
                if let Some(extra) = general.remove(reviewed) {
                    if extra.as_bool().is_none() { return false; }
                }
            }
        }
        // These global 1.9-only bar options have no meaning in 1.8.3.
        // Accept only their exact known booleans; never extend the frozen old shape or
        // drop an unknown nested layout field. The raw backup keeps the key.
        if let Some(Table(bar))=original.get_mut("bar"){
            for reviewed in ["locked","song_progress","bits","discord_voice_grouped","native_media_hover"]{
                if let Some(extra)=bar.remove(reviewed){if extra.as_bool().is_none(){return false;}}
            }
            // Idle appearance is strictly global and additive. Preserve the
            // exact raw backup; reject unreviewed shapes/malformed text.
            if let Some(idle)=bar.remove("idle_pill"){
                if !matches!(idle.as_str(),Some("legacy"|"greeting"|"date"|"weather"|"words"|"dot"|"blank")){return false;}
            }
            if let Some(text)=bar.remove("idle_pill_text"){
                if text.as_str().is_none_or(|s|IdlePill::text(s)!=s){return false;}
            }
            // Only this explicitly reviewed global visual choice is absent
            // from 1.8.3. Preserve the exact raw source in its existing backup.
            if let Some(marks)=bar.remove("app_marks"){
                if !matches!(marks.as_str(),Some("dots"|"lines"|"none")){return false;}
            }
            // The old application always had this decorative glow. The new
            // exact bool remains in its raw backup, never a schema rewrite.
            if let Some(glow)=bar.remove("edge_glow"){
                if glow.as_bool().is_none(){return false;}
            }
            // Old builds always used automatic previews. Keep the explicit
            // new policy in the exact backup, never rewrite other fields.
            if let Some(touch)=bar.remove("experimental_touch"){if touch.as_bool().is_none(){return false;}}
            if let Some(previews)=bar.remove("hover_previews"){
                if !matches!(previews.as_str(),Some("always"|"several"|"never")){return false;}
            }
            if let Some(shift)=bar.remove("shift_click_new_window"){if shift.as_bool().is_none(){return false;}}
            if let Some(recycle_bin)=bar.remove("recycle_bin"){if recycle_bin.as_bool().is_none(){return false;}}
            if let Some(meters)=bar.remove("meters"){
                if !matches!(meters.as_str(),Some("full"|"compact"|"number")){return false;}
            }
        }
        // A 1.8.3 reader keeps the earlier ai.detail and ai.number;
        // it cannot honor these source-only, strictly visual controls.
        // Only these reviewed exact scalar types may be projected out, while
        // retaining the untouched raw backup and frozen old schema.
        if let Some(Table(ai))=original.get_mut("ai"){
            if let Some(both)=ai.remove("both"){if both.as_bool().is_none(){return false;}}
            if let Some(grouped)=ai.remove("grouped"){if grouped.as_bool().is_none(){return false;}}
            if let Some(style)=ai.remove("bar_limits"){
                if !matches!(style.as_str(),Some("legacy"|"apart"|"marks")){return false;}
            }
        }
        if let Some(Table(home))=original.get_mut("home"){
            if let Some(presets)=home.remove("timer_presets"){
                let Some(values)=presets.as_array() else{return false;};
                let Some(minutes)=values.iter().map(|x|u16::try_from(x.as_integer()?).ok()).collect::<Option<Vec<_>>>() else{return false;};
                if !crate::timer_presets::valid(&minutes){return false;}
            }
        }
        if let Some(Table(search))=original.get_mut("search"){
            if let Some(places)=search.remove("start_folder_links"){
                if places.as_bool().is_none(){return false;}
            }
            if let Some(hidden)=search.remove("start_hidden_apps"){
                let Ok(list)=hidden.try_into::<crate::start_visibility::Hidden>()else{return false;};
                if !crate::start_visibility::valid(&list){return false;}
            }
            // Only these exact visual choices have no meaning in 1.8.3;
            // retain the raw profile backup and all old pins/folders/flags.
            if let Some(size)=search.remove("start_size"){
                if !matches!(size.as_str(),Some("normal"|"small"|"large")){return false;}
            }
            if let Some(at)=search.remove("start_at"){
                if !matches!(at.as_str(),Some("legacy"|"pill"|"middle"|"button")){return false;}
            }
        }
        // This is the actual disk encoder; Value::try_from promotes f32
        // to f64 and spuriously changes legacy values such as tint=0.62.
        let Ok(saved) = toml::to_string(&Self::parse(&read.text)) else { return false; };
        let Ok(mut saved) = saved.parse::<toml::Table>() else { return false; };
        // Exact additive slots have no meaning in 1.8.3. Never change any
        // other status item, array ordering, unknown key or raw backup.
        if !projected_status_slots(&mut original)||!projected_status_slots(&mut saved){return false;}
        let saved = Table(saved);
        let original = Table(original);
        crate::rollback_schema_183::config(&original) && preserved(&original, &saved)
    }

    /// Read-only callers never rename or back up the actual profile. Existing
    /// unreadable or malformed settings are an error, not a fresh install.
    pub fn load(path: &Path) -> std::io::Result<Config> {
        let Some(read)=crate::store::read_checked(path)? else {return Ok(Self::fresh_profile());};
        if read.bad_encoding || read.text.parse::<toml::Table>().is_err() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,"Invalid settings text"));
        }
        Ok(Config::parse(&read.text))
    }
    /// Only the real startup may recover proven malformed data and migrate the
    /// retired dock key. No read/access error can authorize a default profile.
    pub fn load_for_startup(path: &Path) -> std::io::Result<ConfigStartup> {
        let Some(read) = crate::store::read_checked(path)? else {
            return Ok(ConfigStartup{config:Self::fresh_profile(),migrate_dock:false,first_write:Some(ConfigWriteLease::Missing)});
        };
        let (old_dock, recovery) = match read.text.parse::<toml::Table>() {
            Ok(table) => {
                if read.bad_encoding {
                    crate::store::backup_exact(path,"bad",&read.raw)?;
                    if std::fs::read(path)?!=read.raw {return Err(std::io::Error::other("Settings changed during recovery"));}
                }
                (table.get("bar").and_then(|b| b.get("hidden_apps")).is_some(),read.bad_encoding)
            },
            Err(_) => {
                crate::store::backup_exact(path,"broken.toml",&read.raw)?;
                if std::fs::read(path)?!=read.raw {return Err(std::io::Error::other("Settings changed during recovery"));}
                (false,true)
            }
        };
        Ok(ConfigStartup{config:Config::parse(&read.text),migrate_dock:old_dock,
            first_write:recovery.then(||ConfigWriteLease::Recovered(read.raw))})
    }
    /// First write after a proven fresh/malformed profile. Check the original
    /// immediately after flushing the staged candidate. A replaced/repaired
    /// original is not permission to overwrite it with a stale new layout.
    /// Returns false for a changed/missing identity; an I/O error also prevents
    /// the write. Normal valid-profile saves retain their previous behavior.
    pub fn save_first(&self,path:&Path,lease:&ConfigWriteLease)->std::io::Result<bool> {
        use std::io::{Error,ErrorKind};
        let text=toml::to_string_pretty(self).map_err(Error::other)?;
        let mut changed=false;
        let result=crate::store::write_atomic_with(path,text.as_bytes(),|tmp,dest| {
            let conflict=||Error::other("Settings changed before the first save");
            match lease {
                ConfigWriteLease::Missing => {
                    match std::fs::symlink_metadata(dest) {
                        Ok(_)=>{changed=true;return Err(conflict());},
                        Err(e) if e.kind()==ErrorKind::NotFound=>{},
                        Err(e)=>return Err(e),
                    }
                    // A hard link of the flushed sibling creates the final
                    // name without replacing a late-created file. Unsupported
                    // filesystems fail closed; never fall back to a truncation.
                    match std::fs::hard_link(tmp,dest) {
                        Ok(())=>{let _=std::fs::remove_file(tmp);Ok(())},
                        Err(e) if e.kind()==ErrorKind::AlreadyExists=>{changed=true;Err(conflict())},
                        Err(e)=>Err(e),
                    }
                },
                ConfigWriteLease::Recovered(expected) => {
                    match std::fs::symlink_metadata(dest) {
                        Ok(meta) if meta.file_type().is_file()=>{},
                        Ok(_)=>{changed=true;return Err(conflict());},
                        Err(e) if e.kind()==ErrorKind::NotFound=>{changed=true;return Err(conflict());},
                        Err(e)=>return Err(e),
                    }
                    match std::fs::read(dest) {
                        Ok(bytes) if &bytes==expected=>std::fs::rename(tmp,dest),
                        Ok(_)=>{changed=true;Err(conflict())},
                        Err(e) if e.kind()==ErrorKind::NotFound=>{changed=true;Err(conflict())},
                        Err(e)=>Err(e),
                    }
                }
            }
        });
        if changed {Ok(false)}else{result.map(|_|true)}
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::store::write_atomic(path, text.as_bytes())
    }
}

#[cfg(test)]
#[test]
fn old_profile_does_not_guess_or_silently_discard_mount_orientation(){
    let raw=b"[bar]\nedge=\"top\"\n[bar.displays.other]\ncompact=true\nhide_start=true\n";
    let cfg=Config::parse(std::str::from_utf8(raw).unwrap());
    assert_eq!(cfg.bar.mount,Mount::Shared);assert_eq!(cfg.bar.displays["other"].mount,Mount::Shared);
    assert!(!toml::to_string(&cfg).unwrap().contains("mount ="));
    assert!(Config::downgrade_profile(raw.to_vec()));
    for value in ["\"left\"","\"right\"","\"horizontal\"","\"mystery\"","5"]{
        assert!(!Config::downgrade_profile(format!("[bar]\nmount={value}\n").into_bytes()));
        assert!(!Config::downgrade_profile(format!("[bar.displays.other]\nmount={value}\n").into_bytes()));
    }
    let mut next=cfg.clone();next.bar.mount=Mount::Left;next.save_workspace("Side".into());next.bar.mount=Mount::Shared;
    assert!(!Config::downgrade_profile(toml::to_string(&next).unwrap().into_bytes()));
}
#[cfg(test)]
#[test]
fn malformed_mount_never_removes_unrelated_display_or_workspace_settings(){
    let raw="[bar]\nedge=\"top\"\nmount=\"invalid\"\npins=[\"keep\"]\n[bar.displays.alpha]\nmount={old=7}\nhide_start=true\n[bar.displays.beta]\nmount=\"right\"\nlocal_apps=true\n";
    let c=Config::parse(raw);
    assert_eq!(c.bar.mount,Mount::Shared);
    assert_eq!(c.bar.edge,Edge::Top);
    assert_eq!(c.bar.pins,Some(vec!["keep".into()]));
    assert_eq!(c.bar.displays.len(),2);
    assert_eq!(c.bar.displays["alpha"].mount,Mount::Shared);
    assert!(c.bar.displays["alpha"].hide_start);
    assert_eq!(c.bar.displays["beta"].mount,Mount::Right);
    assert!(c.bar.displays["beta"].local_apps);
    assert!(!Config::downgrade_profile(raw.as_bytes().to_vec()));
    let mut cfg=c;
    cfg.bar.mount=Mount::Left;cfg.save_workspace("Existing".into());
    let saved=toml::to_string(&cfg).unwrap();
    let damaged=saved.replace("mount = \"left\"","mount = 7");
    assert_ne!(saved,damaged);
    let next=Config::parse(&damaged);
    assert_eq!(next.workspaces["Existing"].display_mount(),Mount::Shared);
    assert_eq!(next.workspaces["Existing"].display_summary(),cfg.workspaces["Existing"].display_summary());
    assert_eq!(next.bar.displays,cfg.bar.displays);
    assert!(!Config::downgrade_profile(damaged.into_bytes()));
}

#[cfg(test)]
#[test]
fn older_stable_profile_rejects_loss_except_the_reviewed_additive_status_date() {
    let keep = b"# exact fixture\n[general]\nupdates = false\n[bar]\nhidden_controls = [\"control:network\"]\n";
    assert!(Config::downgrade_profile(keep.to_vec()));
    for variant in ["day", "windows", "full", "off"] {
        let data = format!("[general]\nupdates = false\nstatus_date = \"{variant}\"\n");
        assert!(Config::downgrade_profile(data.into_bytes()));
    }
    assert!(Config::downgrade_profile(b"[general]\nswitch_this_screen = true\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[general]\nswitch_this_screen = 5\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[general]\nstatus_date = 5\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[general]\nunreviewed = true\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[".to_vec()));
}

#[cfg(test)]
#[test]
fn master_volume_feedback_is_default_off_and_strictly_additive(){
    let old=Config::parse("[general]\nmedia_keys=false\n");
    assert!(!old.general.volume_feedback);
    assert!(!toml::to_string(&old).unwrap().contains("volume_feedback"));
    let mut next=old.clone();next.general.volume_feedback=true;
    let raw=toml::to_string(&next).unwrap();let round=Config::parse(&raw);
    assert!(round.general.volume_feedback&&!round.general.media_keys);
    assert!(Config::downgrade_profile(raw.into_bytes()));
    assert!(!Config::downgrade_profile(b"[general]\nvolume_feedback=1\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[bar]\nvolume_feedback=true\n".to_vec()));
}

#[test]
fn quick_power_saver_status_is_default_off_and_strictly_additive() {
    let old = Config::parse("[general]\nmedia_keys=false\npause_wave_on_saver=true\n[bar]\nspotify_only=true\n");
    assert!(!old.general.quick_power_saver_status);
    assert!(!toml::to_string(&old).unwrap().contains("quick_power_saver_status"));
    let mut next = old.clone();
    next.general.quick_power_saver_status = true;
    let raw = toml::to_string(&next).unwrap();
    let mut round = Config::parse(&raw);
    assert!(round.general.quick_power_saver_status);
    round.general.quick_power_saver_status = false;
    assert_eq!(round, old);
    assert!(Config::downgrade_profile(raw.into_bytes()));
    for invalid in [
        "[general]\nquick_power_saver_status=1\n",
        "[bar]\nquick_power_saver_status=true\n",
        "[bar.displays.fixture]\nquick_power_saver_status=true\n",
    ] {
        assert!(!Config::downgrade_profile(invalid.as_bytes().to_vec()));
    }
}

#[test]
fn native_pill_hover_is_opt_in_and_does_not_change_old_bar_settings(){
    let old=Config::parse("[bar]\nplayer_width=254\nspotify_only=true\n");
    assert!(!old.bar.native_media_hover);
    assert!(!toml::to_string(&old).unwrap().contains("native_media_hover ="));
    let mut enabled=old.clone();enabled.bar.native_media_hover=true;
    let encoded=toml::to_string(&enabled).unwrap();
    let next=Config::parse(&encoded);assert!(next.bar.native_media_hover&&next.bar.spotify_only);
    assert_eq!(next.bar.player_width,254);
    assert!(Config::downgrade_profile(encoded.into_bytes()));
    assert!(!Config::downgrade_profile(b"[bar]\nnative_media_hover=1\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[bar.displays.fixture]\nnative_media_hover=true\n".to_vec()));
}

#[cfg(test)]
#[test]
fn media_pill_progress_is_opt_in_and_reviewed_for_old_stable_rollback(){
    let old=Config::parse("[bar]\nplayer_width=254\n");
    assert!(!old.bar.song_progress);
    assert!(!toml::to_string(&old).unwrap().contains("song_progress ="));
    let mut enabled=old.clone();enabled.bar.song_progress=true;
    let encoded=toml::to_string(&enabled).unwrap();
    assert!(Config::parse(&encoded).bar.song_progress);
    assert!(Config::downgrade_profile(encoded.into_bytes()));
    assert!(Config::downgrade_profile(b"[bar]\nsong_progress=false\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[bar]\nsong_progress=0\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[bar.displays.fixture]\nsong_progress=true\n".to_vec()));
}

#[cfg(test)]
#[test]
fn quick_timer_presets_preserve_old_defaults_and_only_reviewed_global_values(){
    use crate::timer_presets::{self,DEFAULT};
    let old=Config::parse("[home]\nfocus_minutes=45\n");
    assert_eq!(old.home.timer_presets,DEFAULT);
    assert!(!toml::to_string(&old).unwrap().contains("timer_presets"));
    for values in [vec![],vec![3,8],vec![1440,7,30]]{
        let mut edited=old.clone();edited.home.timer_presets=values.clone();
        let text=toml::to_string_pretty(&edited).unwrap();let next=Config::parse(&text);
        assert_eq!(next.home.timer_presets,values);assert_eq!(next.home.focus_minutes,45);
        assert!(Config::downgrade_profile(text.into_bytes()));
    }
    let malformed=Config::parse("[home]\ntimer_presets=[0,5,5,1441,1440]\n");
    assert_eq!(malformed.home.timer_presets,vec![5,1440]);assert!(timer_presets::valid(&malformed.home.timer_presets));
    for raw in ["[home]\ntimer_presets=3\n","[home]\ntimer_presets=[5,5]\n","[home]\ntimer_presets=[0]\n","[home]\ntimer_presets=[1441]\n","[home.child]\ntimer_presets=[]\n"]{
        assert!(!Config::downgrade_profile(raw.as_bytes().to_vec()));
    }
}

#[cfg(test)]
#[test]
fn idle_pill_options_are_additive_typed_and_keep_upcoming_agenda(){
    let old=Config::parse("[bar]\nplayer_width=254\n");
    assert_eq!(old.bar.idle_pill,IdlePill::Legacy);
    assert!(old.bar.idle_pill_text.is_empty());
    assert!(!toml::to_string(&old).unwrap().contains("idle_pill"));
    for &mode in IdlePill::ALL{
        assert_eq!(mode.when_idle(true),IdlePill::Legacy);
        assert_eq!(mode.when_idle(false),mode);
        let mut choice=old.clone();choice.bar.idle_pill=mode;choice.bar.idle_pill_text="Back at two".into();
        let serialized=toml::to_string(&choice).unwrap();
        let parsed=Config::parse(&serialized);
        assert_eq!(parsed.bar.idle_pill,mode);assert_eq!(parsed.bar.idle_pill_text,"Back at two");
        assert_eq!(parsed.bar.player_width,254);
        assert!(Config::downgrade_profile(serialized.into_bytes()));
    }
    assert_eq!(IdlePill::text("\n  hi\u{202e} there\r  "),"hi there");
    assert_eq!(IdlePill::text(&"я".repeat(80)).chars().count(),64);
    assert!(!Config::downgrade_profile(b"[bar]\nidle_pill=7\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[bar]\nidle_pill=\"invisible\"\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[bar]\nidle_pill_text=44\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[bar.displays.fixture]\nidle_pill=\"dot\"\n".to_vec()));
}

#[cfg(test)]
#[test]
fn older_stable_profile_allows_only_the_reviewed_typed_global_layout_lock(){
    let raw=b"# retain these bytes in rollback backup\n[bar]\nlocked = true\nhidden_controls = [\"control:network\"]\n";
    assert!(Config::downgrade_profile(raw.to_vec()));
    assert!(Config::downgrade_profile(b"[bar]\nlocked = false\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[bar]\nlocked = \"yes\"\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[bar]\nlocked = 1\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[bar]\nlocked = true\nunreviewed = true\n".to_vec()));
    assert!(!Config::downgrade_profile(b"[bar.displays.test]\nlocked = true\n".to_vec()));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn claude_owned_feed_opt_out_survives_main_profile_roundtrip() {
        assert!(Config::default().ai.claude);
        assert!(Config::parse("[ai]\nt3=false\n").ai.claude);
        let c=Config::parse("[ai]\nclaude=false\nt3=true\ncodex=false\n");
        assert!(!c.ai.claude && c.ai.t3 && !c.ai.codex);
        let serialized=toml::to_string_pretty(&c).unwrap();
        assert!(!Config::parse(&serialized).ai.claude);
    }
    #[test]
    fn old_hidden_list_is_retired_and_only_imported_pin_overrides_remain() {
        let text = "[bar]\npin_policy_version=2\npins=['Keep','Old']\nhidden_apps=['OLD','other','OTHER','neverProjected']\nstart_pins=['Keep','Old','other']\n[bar.folders]\nGroup=['Old','other']\n";
        let manual = Config::parse(text);
        assert_eq!(manual.bar.pins.as_deref().unwrap(), ["Keep"]);
        assert!(manual.bar.dock_unpinned.is_empty());
        assert_eq!(manual.bar.start_pins.as_deref().unwrap(), ["Keep", "Old", "other"]);
        assert_eq!(manual.bar.folders["Group"], ["Old", "other"]);
        let saved = toml::to_string_pretty(&manual).unwrap();
        assert!(!saved.contains("hidden_apps"));
        assert_eq!(manual, Config::parse(&saved));
        for (source, expected, after) in [
            ("native_taskbar_pins=true\n", vec!["OLD", "other", "neverProjected"], vec!["other", "neverProjected"]),
            ("native_start_pins=false\nfollow_start_pins=true\n", vec!["Old", "other"], vec!["other"]),
        ] {
            let source_cfg = text.replacen("[bar]\n", &format!("[bar]\n{source}"), 1);
            let mut imported = Config::parse(&source_cfg);
            assert_eq!(imported.bar.pins.as_deref().unwrap(), ["Keep"]);
            assert_eq!(imported.bar.dock_unpinned, expected);
            imported.bar.allow_dock_pin("old");
            let restored = Config::parse(&toml::to_string_pretty(&imported).unwrap());
            assert_eq!(restored.bar.dock_unpinned, after);
            assert_eq!(restored.bar.folders, manual.bar.folders);
        }
        assert_eq!(Config::parse("[bar]\ndock_unpinned=['one','ONE','']\n").bar.dock_unpinned, ["one"]);
        // Only the running shell persists a migration, not a read-only caller.
        let p = std::env::temp_dir().join(format!("smooth-retired-dock-{}.toml", std::process::id()));
        std::fs::write(&p, text).unwrap();
        let startup = Config::load_for_startup(&p).unwrap();
        assert!(startup.migrate_dock);
        assert!(startup.first_write.is_none());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), text);
        startup.config.save(&p).unwrap();
        assert!(!Config::load_for_startup(&p).unwrap().migrate_dock);
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn elevated_input_is_available_on_existing_profiles_but_opt_out_is_persistent() {
        assert!(Config::default().general.elevated_input);
        assert!(Config::parse("[general]\nwin_key=true\n").general.elevated_input);
        let c = Config::parse("[general]\nelevated_input=false\n");
        assert!(!c.general.elevated_input);
        assert!(!Config::parse(&toml::to_string_pretty(&c).unwrap()).general.elevated_input);
    }
    #[test]
    fn new_system_shortcuts_are_explicit_opt_ins_on_default_and_existing_profiles() {
        let c=Config::parse("[general]\nwin_key=true\n");
        assert!(!c.general.notifications_key && !c.general.sound_key && !c.general.ctrl_esc_key);
        assert!(!Config::default().general.notifications_key && !Config::default().general.sound_key && !Config::default().general.ctrl_esc_key);
        let c=Config::parse("[general]\nnotifications_key=true\nsound_key=true\nctrl_esc_key=true\n");
        let c=Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert!(c.general.notifications_key && c.general.sound_key && c.general.ctrl_esc_key);
    }
    #[test]
    fn per_app_audio_routing_controls_are_hidden_by_default_and_opt_in_persists() {
        assert!(!Config::default().general.show_app_audio_routing);
        assert!(!Config::parse("[general]\nwin_key=true\n").general.show_app_audio_routing);
        let c=Config::parse("[general]\nshow_app_audio_routing=true\n");
        assert!(c.general.show_app_audio_routing);
        assert!(Config::parse(&toml::to_string_pretty(&c).unwrap()).general.show_app_audio_routing);
    }
    #[test]
    fn extra_shortcuts_are_empty_by_default_and_round_trip_without_changing_native_toggles(){
        use crate::custom_shortcuts::Action;
        let mut c=Config::parse("[general]\nwin_key=false\nnotifications_key=false\n");
        assert!(!c.general.shortcuts.effective(|_|true).any());
        c.general.shortcuts.set(Action::Quick,"shift+ctrl+k").unwrap();
        c.general.shortcuts.set(Action::Notifications,"Ctrl+Shift+F2").unwrap();
        let restored=Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(restored.general.shortcuts,c.general.shortcuts);
        assert!(!restored.general.win_key&&!restored.general.notifications_key);
        let invalid=Config::parse("[general]\nwin_key=false\n[general.shortcuts]\nstart=\"Ctrl+Shift+Esc\"\nquick=\"Ctrl+Shift+K\"\ntray=\"ctrl+shift+k\"\nsound=\"Ctrl+Shift+F5\"\n");
        assert_eq!(invalid.general.shortcuts.text(Action::Start),"");
        assert_eq!(invalid.general.shortcuts.text(Action::Quick),"");
        assert_eq!(invalid.general.shortcuts.text(Action::Tray),"");
        assert_eq!(invalid.general.shortcuts.text(Action::Sound),"Ctrl+Shift+F5");
        assert!(!invalid.general.win_key);
    }
    #[test]
    fn all_apps_visibility_omits_default_and_preserves_every_other_setting(){
        let old=Config::parse("[bar]\nstart_pins=['pinned']\npins=['dock']\nstart_local_hidden=['user-unpin']\n[bar.folders]\nGroup=['pinned']\n");
        assert!(old.search.start_hidden_apps.is_empty());assert!(!toml::to_string_pretty(&old).unwrap().contains("start_hidden_apps"));
        let mut next=old.clone();next.search.start_hidden_apps.insert("app".into(),"a".repeat(64));
        let text=toml::to_string_pretty(&next).unwrap();assert_eq!(Config::parse(&text),next);assert!(Config::downgrade_profile(text.as_bytes().to_vec()));
        assert!(!Config::downgrade_profile(text.replace(&"a".repeat(64),"not-a-digest").into_bytes()));
        assert!(!Config::downgrade_profile(b"[bar]\nstart_hidden_apps={app='not-a-digest'}\n".to_vec()));
        next.search.start_hidden_apps.clear();assert_eq!(next,old);
    }
    #[test]
    fn start_folder_links_are_opt_in_and_keep_the_existing_start_layout() {
        let old=Config::parse("[search]\nrecent=false\n[bar]\nall_apps=false\nstart_local_hidden=[\"example\"]\n");
        assert!(!old.search.start_folder_links);
        assert!(!toml::to_string(&old).unwrap().contains("start_folder_links"));
        let mut next=old.clone();next.search.start_folder_links=true;
        let raw=toml::to_string(&next).unwrap();
        assert_eq!(Config::parse(&raw),next);
        assert!(Config::downgrade_profile(raw.into_bytes()));
        assert!(!Config::downgrade_profile(b"[search]\nstart_folder_links=7\n".to_vec()));
        assert_eq!(next.bar,old.bar);
    }
    #[test]
    fn app_marks_are_additive_only_and_rollback_accepts_exact_enum() {
        let old=Config::parse("[bar]\nall_screens=false\nicon_size=31\nstart_local_hidden=[\"fixture\"]\n");
        assert_eq!(old.bar.app_marks,AppMarks::Dots);
        assert!(!toml::to_string(&old).unwrap().contains("app_marks"));
        for marks in AppMarks::ALL {
            let mut cfg=old.clone();cfg.bar.app_marks=*marks;
            let raw=toml::to_string(&cfg).unwrap();
            assert_eq!(Config::parse(&raw),cfg);
            assert!(Config::downgrade_profile(raw.into_bytes()));
            cfg.bar.app_marks=AppMarks::Dots;
            assert_eq!(cfg,old);
        }
        for raw in ["[bar]\napp_marks=4\n","[bar]\napp_marks=\"unknown\"\n",
            "[bar.displays.fixture]\napp_marks=\"lines\"\n"]{
            assert!(!Config::downgrade_profile(raw.as_bytes().to_vec()));
        }
    }
    #[test]
    fn app_marks_keep_old_widths_and_attention_without_ordinary_marks(){
        for size in [16.0,28.0,32.0] {
            for windows in 0..=3 {for active in [false,true] {for alert in [false,true] {
                let old=(windows>0).then_some(if active{16.0}else if windows>1{9.0}else{4.0});
                assert_eq!(AppMarks::Dots.width(windows,active,alert,size),old);
                assert_eq!(AppMarks::None.width(windows,active,alert,size),if alert{old}else{None});
                assert_eq!(AppMarks::Lines.width(windows,active,alert,size),
                    (windows>0).then_some(size*if active||alert{1.0}else{0.6}));
            }}}
        }
    }
    #[test]
    fn edge_glow_keeps_the_old_profile_and_hide_mode_by_default(){
        let old=Config::parse("[bar]\nhide=\"always\"\nall_screens=false\n");
        assert!(old.bar.edge_glow);
        assert!(!toml::to_string(&old).unwrap().contains("edge_glow"));
        let mut cfg=old.clone();cfg.bar.edge_glow=false;
        let raw=toml::to_string(&cfg).unwrap();
        assert_eq!(Config::parse(&raw),cfg);
        assert!(Config::downgrade_profile(raw.into_bytes()));
        cfg.bar.edge_glow=true;assert_eq!(cfg,old);
        assert!(!Config::downgrade_profile(b"[bar]\nedge_glow=3\n".to_vec()));
        assert!(!Config::downgrade_profile(b"[bar.displays.fixture]\nedge_glow=false\n".to_vec()));
    }
    #[test]
    fn quick_tile_order_is_additive_only_and_exact_for_a_stable_profile() {
        use crate::quick_tile_order::{Tile, DEFAULT};
        let old=Config::parse("[general]\nwin_key=false\nshow_app_audio_routing=true\n[bar]\nall_screens=false\n");
        assert!(!toml::to_string(&old).unwrap().contains("quick_tile_order"));
        assert_eq!(old.general.quick_tile_order.effective(),DEFAULT);
        let mut reordered=old.clone();
        assert!(reordered.general.quick_tile_order.move_tile(DEFAULT,Tile::Quiet,true));
        let raw=toml::to_string(&reordered).unwrap();
        assert_eq!(Config::parse(&raw),reordered);
        assert!(Config::downgrade_profile(raw.into_bytes()));
        for invalid in ["[\"quiet\", \"focus\"]","[\"quiet\", \"hidden-action\"]","true"]{
            let raw=format!("[general]\nwin_key=false\nquick_tile_order={invalid}");
            let cfg=Config::parse(&raw);
            assert!(!cfg.general.win_key);
            assert_eq!(cfg.general.quick_tile_order.effective(),DEFAULT);
            assert!(!Config::downgrade_profile(raw.into_bytes()));
        }
        let current=reordered.general.quick_tile_order.effective();
        reordered.general.quick_tile_order.reset(current);
        assert_eq!(reordered,old);
    }
    #[test]
    fn seconds_on_current_clock_is_opt_in_and_round_trips_without_changing_hour_format() {
        assert!(!Config::default().general.clock_seconds);
        for (choice, hour_format) in [("auto", Clock::Auto), ("h24", Clock::H24), ("h12", Clock::H12)] {
            let old = Config::parse(&format!("[general]\nclock=\"{choice}\"\n"));
            assert!(!old.general.clock_seconds);
            assert_eq!(old.general.clock, hour_format);
            let mut enabled = old;
            enabled.general.clock_seconds = true;
            let loaded = Config::parse(&toml::to_string_pretty(&enabled).unwrap());
            assert!(loaded.general.clock_seconds);
            assert_eq!(loaded.general.clock, hour_format);
        }
        assert!(!Config::parse("[general]\nclock_seconds=false\n").general.clock_seconds);
        assert!(!Config::parse("[general]\nclock_seconds=\"invalid\"\n").general.clock_seconds);
    }
    #[test]
    fn bar_drag_lock_is_opt_in_and_preserves_old_layout_and_workspace_edits() {
        let mut original=Config::default();
        original.bar.start_pins=Some(vec!["start-app".into()]);
        original.bar.dock_unpinned.push("excluded-app".into());
        original.bar.pins=Some(vec!["dock-app".into()]);
        original.bar.hidden_controls.push("control:weather".into());
        original.bar.place_tray_icon("control:clock".into(),None,None);
        original.bar.edge=Edge::Top;
        original.save_workspace("Old arrangement".into());
        original.bar.edge=Edge::Bottom;
        let baseline=Config::parse(&toml::to_string_pretty(&original).unwrap());
        let old_text=toml::to_string_pretty(&baseline).unwrap();
        assert!(!baseline.bar.locked&&!old_text.contains("locked ="));
        let mut chosen=baseline.clone();chosen.bar.locked=true;
        let text=toml::to_string_pretty(&chosen).unwrap();
        assert!(text.contains("locked = true"));
        assert_eq!(Config::parse(&text),chosen);
        let mut invalid=old_text.parse::<toml::Table>().unwrap();
        invalid.get_mut("bar").unwrap().as_table_mut().unwrap().insert("locked".into(),toml::Value::String("invalid".into()));
        assert_eq!(Config::parse(&toml::to_string_pretty(&invalid).unwrap()),baseline);
        let mut switched=chosen.clone();
        // Deliberate profile selection is allowed even with dragging locked,
        // and cannot silently turn this global guard back off.
        switched.switch_workspace("Old arrangement");
        assert!(switched.bar.locked);assert_eq!(switched.bar.edge,Edge::Top);
        switched.undo_workspace();assert!(switched.bar.locked);assert_eq!(switched.bar.edge,Edge::Bottom);
        let mut returned=Config::parse(&text);returned.bar.locked=false;
        assert_eq!(returned,baseline);assert_eq!(toml::to_string_pretty(&returned).unwrap(),old_text);
    }
    #[test]
    fn group_brightness_is_opt_in_and_does_not_change_the_existing_profile(){
        let old=Config::default();let raw=toml::to_string_pretty(&old).unwrap();assert!(!raw.contains("group_brightness"));
        let mut next=Config::parse(&raw);assert!(!next.general.group_brightness);next.general.group_brightness=true;
        let raw=toml::to_string_pretty(&next).unwrap();assert!(raw.contains("group_brightness = true"));
        assert_eq!(Config::parse(&raw),next);assert!(Config::downgrade_profile(raw.into_bytes()));
        assert!(!Config::downgrade_profile(b"[general]\ngroup_brightness=3\n".to_vec()));
        assert!(!Config::downgrade_profile(b"[bar.displays.fake]\ngroup_brightness=true\n".to_vec()));
        next.general.group_brightness=false;assert_eq!(next,old);
    }
    #[test]
    fn quick_slider_percent_is_opt_in_and_does_not_change_sound_or_panel_preferences() {
        let mut original = Config::default();
        original.bar.split_controls = false;
        original.bar.hidden_controls.push("control:weather".into());
        original.general.show_app_audio_routing = true;
        let old_text = toml::to_string_pretty(&original).unwrap();
        assert!(!old_text.contains("quick_slider_percent"));
        let baseline = Config::parse(&old_text);
        assert!(!baseline.general.quick_slider_percent);
        let mut chosen = baseline.clone();
        chosen.general.quick_slider_percent = true;
        let text = toml::to_string_pretty(&chosen).unwrap();
        assert!(text.contains("quick_slider_percent = true"));
        assert_eq!(Config::parse(&text), chosen);
        let mut invalid = old_text.parse::<toml::Table>().unwrap();
        invalid.get_mut("general").unwrap().as_table_mut().unwrap().insert("quick_slider_percent".into(), toml::Value::String("invalid".into()));
        assert_eq!(Config::parse(&toml::to_string_pretty(&invalid).unwrap()), baseline);
        let mut returned = Config::parse(&text);
        returned.general.quick_slider_percent = false;
        assert_eq!(returned, baseline);
        assert_eq!(toml::to_string_pretty(&returned).unwrap(), toml::to_string_pretty(&baseline).unwrap());
    }
    #[test]
    fn regional_clock_digits_are_opt_in_and_never_change_existing_profile() {
        let old="[general]\nlanguage=\"ru\"\nclock_seconds=true\n[bar]\nall_screens=false\n";
        let baseline=Config::parse(old);assert!(!baseline.general.regional_clock_digits);
        let original=toml::to_string(&baseline).unwrap();assert!(!original.contains("regional_clock_digits"));
        let mut changed=baseline.clone();changed.general.regional_clock_digits=true;
        let text=toml::to_string(&changed).unwrap();assert!(text.contains("regional_clock_digits = true"));
        assert_eq!(Config::parse(&text),changed);
        changed.general.regional_clock_digits=false;assert_eq!(changed,baseline);
        // New selected languages themselves cannot silently downgrade. An
        // otherwise supported old-language profile keeps its raw bool backup.
        assert!(Config::downgrade_profile(b"[general]\nlanguage=\"ru\"\nregional_clock_digits = true\n".to_vec()));
        assert!(!Config::downgrade_profile(b"[general]\nregional_clock_digits = 5\n".to_vec()));
        assert!(!Config::downgrade_profile(b"[general]\nlanguage=\"bn\"\nregional_clock_digits = true\n".to_vec()));
    }
    #[test]
    fn status_date_is_additive_and_only_an_explicit_choice_is_saved() {
        let mut old = Config::default();
        old.general.clock = Clock::H12;
        old.general.clock_seconds = true;
        old.general.show_app_audio_routing = true;
        old.bar.hidden_controls.push("control:weather".into());
        old.bar.start_pins = Some(vec!["first".into(), "second".into()]);
        old.search.recent = false;
        old.look.theme = Theme::Dark;
        let old_text = toml::to_string_pretty(&old).unwrap();
        assert!(!old_text.contains("status_date"));
        let baseline = Config::parse(&old_text);
        assert_eq!(baseline.general.status_date, DateShows::Day);
        for (&mode, encoded) in DateShows::ALL.iter().zip(["day", "windows", "full", "off"]) {
            let mut changed = baseline.clone();
            changed.general.status_date = mode;
            let text = toml::to_string_pretty(&changed).unwrap();
            assert_eq!(text.contains(&format!("status_date = \"{encoded}\"")), mode != DateShows::Day);
            assert_eq!(Config::parse(&text), changed);
        }
        let mut bad = old_text.parse::<toml::Table>().unwrap();
        bad.get_mut("general").unwrap().as_table_mut().unwrap().insert("status_date".into(), toml::Value::String("bad-date".into()));
        assert_eq!(Config::parse(&toml::to_string_pretty(&bad).unwrap()), baseline);
    }
    #[test]
    fn headset_battery_selection_is_opt_in_and_persists() {
        assert!(Config::parse("[bar]\n").bar.battery_pins.is_empty());
        let old=Config::parse("[bar]\nheadset_battery='Headphones'\n");
        assert_eq!(old.bar.battery_pins,vec![BatteryPin{name:"Headphones".into(),id:None}]);
        assert_eq!(old.bar.headset_battery,None);
        let mut parsed=Config::parse("[bar]\nheadset_battery='Headphones'\nheadset_battery_id='container:sample'\n");
        assert_eq!(parsed.bar.battery_pins,vec![BatteryPin{name:"Headphones".into(),id:Some("container:sample".into())}]);
        parsed.bar.battery_pins.extend((0..40).map(|id|BatteryPin{name:"Device".into(),id:Some(format!("receiver:{id}"))}));
        let expected=parsed.bar.battery_pins.clone();
        assert_eq!(Config::parse(&toml::to_string_pretty(&parsed).unwrap()).bar.battery_pins,expected);
        assert!(Config::parse("[bar]\nbattery_pins=[]\nheadset_battery='Old'\nheadset_battery_id='container:sample'\n").bar.battery_pins.is_empty());
        parsed.bar.battery_pins.clear();
        assert!(Config::parse(&toml::to_string_pretty(&parsed).unwrap()).bar.battery_pins.is_empty());
    }

    #[test]
    fn headsetcontrol_approval_is_atomic_and_never_migrated_from_legacy() {
        let old = Config::parse("[bar]\nheadset_battery='Headphones'\nwireless_icons=true\n");
        assert_eq!(old.bar.headsetcontrol, None);
        let malformed = Config::parse("[bar]\nheadset_battery='Headphones'\n[bar.headsetcontrol]\npath='C:/headsetcontrol.exe'\n");
        assert_eq!(malformed.bar.headsetcontrol, None);
        assert_eq!(malformed.bar.battery_pins,vec![BatteryPin{name:"Headphones".into(),id:None}]);
        let mut cfg = old;
        cfg.bar.headsetcontrol = Some(HeadsetControlApproval {
            path: r"C:\Tools\headsetcontrol.exe".into(),
            sha256: "7655c4f43206a7e53891e86134d5f5b54009c00ec98fd6d6d7095ed218399c96".into(),
        });
        let parsed = Config::parse(&toml::to_string_pretty(&cfg).unwrap());
        assert_eq!(parsed.bar.headsetcontrol, cfg.bar.headsetcontrol);
        cfg.bar.headsetcontrol = None;
        assert!(Config::parse(&toml::to_string_pretty(&cfg).unwrap()).bar.headsetcontrol.is_none());
    }

    #[test]
    fn older_profiles_preserve_custom_dock_and_stop_legacy_flattening() {
        let c = Config::parse("[bar]\npins = ['native']\nstart_pins = ['custom']\nfollow_start_pins = true\n");
        assert!(!c.bar.follow_start_pins);
        assert!(c.bar.native_start_pins);
        assert!(!c.bar.native_taskbar_pins, "an old explicit dock remains custom");
        assert_eq!(c.bar.pins.as_deref(), Some(&["native".to_string()][..]));
        assert_eq!(c.bar.start_pins.as_deref(), Some(&["custom".to_string()][..]));
        let mut c = c;
        c.bar.follow_start_pins = true;
        let roundtrip = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert!(roundtrip.bar.follow_start_pins);
        assert!(!roundtrip.bar.native_taskbar_pins);
        assert_eq!(roundtrip.bar.pins, c.bar.pins);
        assert_eq!(roundtrip.bar.start_pins, c.bar.start_pins);
    }
    #[test]
    fn legacy_profile_and_observed_exclusions_migrate_only_once_and_per_profile() {
        let old = "[bar]\npin_policy_version=1\nstart_pins=['keep']\npins=['dock']\n";
        let mut c = Config::parse(old);
        assert_eq!(c.bar.pin_policy_version, 3);
        assert!(c.bar.start_protect_legacy);
        assert!(c.bar.start_native_seen.is_none());
        let obs = crate::pins::NativePinObservation { raw: "oldLink".into(), aliases: vec!["oldLink".into(), "gone".into()], target: "oldApp".into(), arguments: "--x".into() };
        c.bar.start_native_seen = Some(vec![obs]);
        c.bar.start_local_hidden = vec!["oldLink".into()];
        c.bar.start_protect_legacy = false;
        let restored = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(restored.bar.start_native_seen, c.bar.start_native_seen);
        assert_eq!(restored.bar.start_local_hidden, c.bar.start_local_hidden);
        assert!(!restored.bar.start_protect_legacy);
        assert_eq!(restored.bar.start_pins, c.bar.start_pins);
        let other = Config::parse("[bar]\npin_policy_version=1\n");
        assert!(other.bar.start_native_seen.is_none());
        assert!(!other.bar.start_protect_legacy);
        assert!(other.bar.start_local_hidden.is_empty());
        let empty = Config::parse("[bar]\nstart_pins=[]\n");
        assert!(empty.bar.start_protect_legacy, "an older empty layout is the fallback until the complete import");
    }
    #[test]
    fn policy3_only_queues_completed_v2_exclusions_and_persists_pending_once() {
        let older = Config::parse("[bar]\npin_policy_version=1\nstart_pins=['keep']\nstart_local_hidden=['explicit']\n");
        assert!(older.bar.start_protect_legacy);
        assert!(older.bar.start_restore_v2_once.is_none());
        assert_eq!(older.bar.start_local_hidden, ["explicit"]);
        let unfinished = Config::parse("[bar]\npin_policy_version=2\nstart_pins=['keep']\nstart_local_hidden=['explicit']\n");
        assert!(unfinished.bar.start_protect_legacy);
        assert!(unfinished.bar.start_restore_v2_once.is_none());
        let mut old = Config::default();
        old.bar.pin_policy_version = 2;
        old.bar.start_native_seen = Some(vec![]);
        old.bar.start_local_hidden = vec!["ambiguous".into()];
        let mut imported = Config::parse(&toml::to_string_pretty(&old).unwrap());
        assert_eq!(imported.bar.pin_policy_version, 3);
        assert_eq!(imported.bar.start_restore_v2_once, Some(vec!["ambiguous".into()]));
        let restarted = Config::parse(&toml::to_string_pretty(&imported).unwrap());
        assert_eq!(restarted.bar.start_restore_v2_once, imported.bar.start_restore_v2_once);
        imported.bar.start_restore_v2_once = None;
        imported.bar.start_local_hidden = vec!["newUnpin".into()];
        imported.bar.start_native_folders_seen = Some(BTreeMap::from([("Known".into(), vec!["p".into()])]));
        let after = Config::parse(&toml::to_string_pretty(&imported).unwrap());
        assert!(after.bar.start_restore_v2_once.is_none());
        assert_eq!(after.bar.start_local_hidden, ["newUnpin"]);
        assert_eq!(after.bar.start_native_folders_seen, imported.bar.start_native_folders_seen);
    }
    #[test]
    fn smooth_start_local_pin_overrides_are_persisted() {
        let mut c = Config::default();
        c.bar.start_local_added = vec!["local".into()];
        c.bar.start_local_hidden = vec!["native".into()];
        c.bar.start_pins = Some(vec!["local".into()]);
        let restored = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(restored.bar.start_local_added, c.bar.start_local_added);
        assert_eq!(restored.bar.start_local_hidden, c.bar.start_local_hidden);
        assert_eq!(restored.bar.start_pins, c.bar.start_pins);
        assert!(restored.bar.native_start_pins);
        assert!(!restored.bar.native_taskbar_pins);
    }
    #[test]
    fn new_profiles_follow_native_and_explicit_opt_in_survives_migration() {
        assert!(!Config::default().bar.native_taskbar_pins);
        assert!(!Config::parse("[bar]\nstart_pins = ['local']\n").bar.native_taskbar_pins);
        let c = Config::parse("[bar]\npins = ['custom']\nnative_taskbar_pins = true\nnative_start_pins = false\nfollow_start_pins = true\npin_policy_version = 1\n");
        assert!(c.bar.native_taskbar_pins);
        assert!(!c.bar.native_start_pins);
        assert!(c.bar.follow_start_pins, "an explicit setting in the new source schema is retained");
        assert_eq!(c.bar.pins.unwrap(), ["custom"]);
    }
    #[test]
    fn private_folders_survive_restart_and_unpin() {
        let mut c = Config::default();
        c.bar.start_pins = Some(vec!["a".into(), "b".into()]);
        c.bar.folders.insert("Art".into(), vec!["b".into(), "missing".into(), "b".into()]);
        c.repair();
        assert_eq!(c.bar.folders["Art"], ["b"]);
        let mut c = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(c.bar.folders["Art"], ["b"]);
        c.bar.start_pins = Some(vec!["a".into()]);
        c.repair();
        assert!(c.bar.folders.is_empty());
    }
    #[test]
    fn appearance_preserves_legacy_scale_and_custom_colours() {
        let mut c = Config::parse("[general]\nsize = \"larger\"\n[look]\nbackground = \"#465179\"\n[bar]\nbackground = \"#365170\"\n");
        assert_eq!(c.general.interface_percent(), 130);
        c.general.scale_percent = Some(125);
        c.look.compact = !c.look.compact;
        c.look.shadow_opacity = 250;
        c.bar.edge_offset = 75;
        c.bar.panel_gap = 0;
        c.bar.panel_radius = 255;
        c.repair();
        let c = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(c.general.interface_percent(), 125);
        assert_eq!(c.look.background, "#465179");
        assert_eq!(c.bar.background, "#365170");
        assert_eq!(c.look.shadow_opacity, 100);
        assert_eq!(c.bar.edge_offset, 36);
        assert_eq!((c.bar.panel_gap, c.bar.panel_radius),(2,24));
    }
    #[test]
    fn language_choice_persists_and_auto_resolves() {
        let read = |lang: &str| Config::parse(&format!("[general]\nlanguage = {lang:?}")).general.language;
        assert_eq!(read("ru"), Lang::Ru);
        let mut c = Config::default();
        assert_eq!(c.general.language, Lang::Auto);
        c.general.language = Lang::Ru;
        assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
        assert_eq!(read("pl"), Lang::Pl);
        assert_eq!(read("en"), Lang::En);
        assert_eq!(read("unknown"), Lang::Auto);
        assert_eq!(Lang::Auto.resolve(Lang::Ru), Lang::Ru);
        assert_eq!(Lang::Auto.resolve(Lang::Pl), Lang::Pl);
        assert_eq!(Lang::Auto.resolve(Lang::Auto), Lang::En);
        assert_eq!(Lang::En.resolve(Lang::Ru), Lang::En);
        assert_eq!(Lang::Ru.resolve(Lang::Pl), Lang::Ru);
    }

    #[test]
    fn every_locale_serializes_and_preserves_old_config_codes() {
        use std::collections::BTreeSet;
        let mut seen = BTreeSet::new();
        assert_eq!(Lang::ALL.len(),39); // Auto, 16 established + 22 LTR additions.
        let old=["auto","en","pl","ru","cs","de","es","fr","it","hu","pt","vi","tr","ja","zh-cn","zh-tw","ko"];
        assert_eq!(Lang::ALL[..old.len()].iter().map(|l|l.code()).collect::<Vec<_>>(),old);
        assert_eq!(Lang::from_code("ar"),None);assert_eq!(Lang::from_code("fa"),None);
        for &lang in Lang::ALL {
            assert!(seen.insert(lang.code()));
            assert_eq!(Lang::from_code(lang.code()), Some(lang));
            let original = format!("[general]\nlanguage = \"{}\"", lang.code());
            let mut cfg = Config::parse(&original);
            assert_eq!(cfg.general.language, lang, "legacy or new exact code");
            let saved = toml::to_string_pretty(&cfg).unwrap();
            assert!(saved.contains(&format!("language = \"{}\"", lang.code())));
            assert_eq!(Config::parse(&saved).general.language, lang);
            cfg.general.language = Lang::Auto;
            assert_eq!(cfg.general.language.resolve(lang), if lang == Lang::Auto { Lang::En } else { lang });
        }
        assert_eq!(Lang::from_code("ZH-TW"), Some(Lang::ZhTw));
        assert_eq!(Lang::from_code("unsupported"), None);
    }
    #[test]
    fn newly_supported_windows_locale_only_affects_auto_and_cannot_silently_downgrade(){
        let explicit=Config::parse("[general]\nlanguage=\"ru\"\n");
        let automatic=Config::parse("[general]\nlanguage=\"auto\"\n");
        for &lang in &Lang::ALL[17..]{
            assert_eq!(explicit.general.language.resolve(lang),Lang::Ru);
            assert_eq!(automatic.general.language.resolve(lang),lang);
            // Old 1.8.3 cannot decode a newly chosen enum value. Keep its
            // frozen profile guard fail-closed rather than rewriting language.
            let raw=format!("[general]\nlanguage=\"{}\"\n",lang.code());
            assert!(!Config::downgrade_profile(raw.into_bytes()));
        }
        assert_eq!(Config::parse(&toml::to_string(&explicit).unwrap()).general.language,Lang::Ru);
        assert_eq!(Config::parse(&toml::to_string(&automatic).unwrap()).general.language,Lang::Auto);
        assert!(Config::downgrade_profile(b"[general]\nlanguage=\"ru\"\n".to_vec()));
        assert!(Config::downgrade_profile(b"[general]\nlanguage=\"auto\"\n".to_vec()));
    }
    #[test]
    fn middle_click_keeps_the_old_default_and_remembers_the_choice() {
        let mut c = Config::parse("[bar]\nmagnify = false");
        assert!(!c.bar.middle_click_closes);
        c.bar.middle_click_closes = true;
        let saved = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert!(saved.bar.middle_click_closes);
        assert!(!saved.bar.magnify);
    }

    #[test]
    fn round_trip() {
        let mut c = Config::default();
        c.bar.icons.insert("app".into(), "C:\\x.png".into());
        c.weather.town = Some(Town { name: "Łódź".into(), region: "PL".into(), lat: 51.7, lon: 19.4 });
        c.bar.pins = Some(vec!["a".into()]);
        assert!(Config::parse("[bar]\nall_screens = false").bar.floating_panels);
        c.bar.floating_panels = true;
        assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
    }

    #[test]
    fn background_panels_round_trip_split_move_and_remove() {
        let mut c = Config::default();
        let a = c.bar.place_tray_icon("one".into(), None, None).unwrap();
        let b = c.bar.place_tray_icon("two".into(), None, None).unwrap();
        c.bar.set_anchor(Island::TrayGroup(a), IslandAnchor::Left);
        assert_eq!(c.bar.place_tray_icon("two".into(), Some(a), Some("one")), Some(a));
        assert!(c.bar.tray_group(b).is_none());
        assert_eq!(c.bar.tray_group(a).unwrap().icons, ["two", "one"]);
        assert_eq!(c.bar.place_tray_icon("two".into(), Some(99), None), None);
        assert_eq!(c.bar.tray_group(a).unwrap().icons, ["two", "one"]);
        let mut loaded = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(loaded.bar.order, c.bar.order);
        assert_eq!(loaded.bar.tray_groups, c.bar.tray_groups);
        assert_eq!(loaded.bar.anchor(Island::TrayGroup(a)), IslandAnchor::Left);
        loaded.bar.split_tray_group(a);
        assert_eq!(loaded.bar.tray_group(a).unwrap().icons, ["two"]);
        let one = loaded.bar.tray_groups.iter().find(|g| g.id != a).unwrap().id;
        assert_eq!(loaded.bar.anchor(Island::TrayGroup(one)), IslandAnchor::Left);
        assert!(loaded.bar.merge_tray_groups(one, a));
        assert!(loaded.bar.tray_group(one).is_none());
        assert_eq!(loaded.bar.tray_group(a).unwrap().icons, ["two", "one"]);
        loaded.bar.split_tray_group(a);
        loaded.bar.remove_tray_icon(one, "one");
        assert!(loaded.bar.tray_group(one).is_none());
        loaded.bar.remove_tray_group(a);
        assert!(loaded.bar.tray_groups.is_empty());
        assert_eq!(loaded.bar.positions,Bar::default().positions);
        assert_eq!(loaded.bar.anchor(Island::Status),IslandAnchor::Right);
    }
    #[test]
    fn old_switcher_profiles_keep_existing_choices_and_omit_the_new_default() {
        let old="[general]\nname = \"Ola\"\nalt_tab = false\nclock_seconds = true\n[bar]\nall_screens = false";
        let c=Config::parse(old);
        assert!(!c.general.alt_tab && !c.general.switch_this_screen && c.general.clock_seconds);
        assert!(!c.bar.all_screens);
        let serialized=toml::to_string_pretty(&c).unwrap();
        assert!(!serialized.contains("switch_this_screen"),"no new stored key for old profiles");
        let mut opted=c.clone();opted.general.switch_this_screen=true;
        let text=toml::to_string_pretty(&opted).unwrap();
        assert!(text.contains("switch_this_screen = true"));
        assert_eq!(Config::parse(&text),opted);
        assert_eq!(Config::parse(&text.replace("switch_this_screen = true","switch_this_screen = \"invalid\"")),c);
    }
    #[test]
    fn hibernate_is_opt_in_and_old_profile_preserves_power_and_shortcuts(){
        let old=Config::parse("[general]\nwin_key=false\nsound_win_g=true\n[bar]\nall_screens=false");
        assert!(!old.general.hibernate_menu);
        assert!(!toml::to_string_pretty(&old).unwrap().contains("hibernate_menu"));
        let mut next=old.clone();next.general.hibernate_menu=true;
        let raw=toml::to_string_pretty(&next).unwrap();assert_eq!(Config::parse(&raw),next);
        assert_eq!(Config::parse(&raw.replace("hibernate_menu = true","hibernate_menu = 2")),old);
        assert!(Config::downgrade_profile(raw.clone().into_bytes()));
        assert!(!Config::downgrade_profile(raw.replace("hibernate_menu = true","hibernate_menu = 2").into_bytes()));
        next.general.hibernate_menu=false;assert_eq!(old,next);
    }
    #[test]
    fn system_tools_opt_in_never_rewrites_existing_win_bindings() {
        let c=Config::parse("[general]\nwin_key=false\nsound_key=true\nsound_win_g=true\npanel_keys=[1,0,2]\n");
        assert!(!c.general.system_tools_key&&!c.general.win_key&&c.general.sound_win_g);
        assert!(!toml::to_string_pretty(&c).unwrap().contains("system_tools_key"));
        let mut next=c.clone();next.general.system_tools_key=true;
        let text=toml::to_string_pretty(&next).unwrap();
        assert_eq!(Config::parse(&text),next);
        assert_eq!(Config::parse(&text.replace("system_tools_key = true","system_tools_key = 3")),c);
    }
    #[test]
    fn measured_language_hint_is_opt_in_and_does_not_change_old_layout_or_bindings(){
        let old=Config::parse("[general]\nwin_key=false\n[bar]\nall_screens=false\n");
        assert!(!old.general.layout_language_hint);
        assert!(!toml::to_string(&old).unwrap().contains("layout_language_hint"));
        let mut next=old.clone();next.general.layout_language_hint=true;
        let raw=toml::to_string(&next).unwrap();assert_eq!(Config::parse(&raw),next);
        assert!(Config::downgrade_profile(raw.into_bytes()));
        next.general.layout_language_hint=false;assert_eq!(old,next);
        assert!(!Config::downgrade_profile(b"[general]\nlayout_language_hint=4\n".to_vec()));
        assert!(!Config::downgrade_profile(b"[bar.displays.fixture]\nlayout_language_hint=true\n".to_vec()));
    }
    #[test]
    fn lock_key_hint_opt_in_is_omitted_and_never_rewrites_existing_bindings_or_order(){
        let old="[general]\nwin_key=false\nalt_tab=false\n[bar]\nall_screens=false\n";
        let c=Config::parse(old);
        assert!(!c.general.lock_key_hint&&!c.general.win_key&&!c.general.alt_tab&&!c.bar.all_screens);
        assert!(!toml::to_string_pretty(&c).unwrap().contains("lock_key_hint"));
        let mut next=c.clone();next.general.lock_key_hint=true;
        let text=toml::to_string_pretty(&next).unwrap();
        assert_eq!(Config::parse(&text),next);
        assert!(Config::downgrade_profile(text.as_bytes().to_vec()));
        assert!(!Config::downgrade_profile(text.replace("lock_key_hint = true","lock_key_hint = 5").into_bytes()));
        assert_eq!(Config::parse(&text.replace("lock_key_hint = true","lock_key_hint = 5")),c);
    }
    #[test]
    fn virtual_desktop_is_opt_in_ordered_and_old_layout_is_unchanged(){
        use crate::status_order::Item::*;
        let mut c=Config::parse("[bar]\nstatus_order=[\"clock\",\"weather\"]\nall_screens=false\n");
        let old=c.clone();let before=c.bar.default_status_order();
        assert!(!before.contains(&VirtualDesktop));
        assert!(!toml::to_string_pretty(&old).unwrap().contains("virtual_desktop_indicator"));
        c.bar.virtual_desktop_indicator=true;
        let default=c.bar.default_status_order();
        assert!(default.contains(&VirtualDesktop));
        let visible=c.bar.status_order.complete(&default);
        assert!(c.bar.status_order.move_before(&default,&visible,&VirtualDesktop,Some(&Weather)));
        let moved=c.bar.status_order.clone();
        c.save_workspace("desktops fixture".into());
        let mut display=DisplayPanels::default();display.status_order=Some(moved.clone());c.bar.displays.insert("fixture".into(),display);
        let text=toml::to_string_pretty(&c).unwrap();assert_eq!(Config::parse(&text),c);
        assert!(Config::downgrade_profile(text.as_bytes().to_vec()));
        assert!(!Config::downgrade_profile(text.replace("virtual_desktop_indicator = true","virtual_desktop_indicator = 1").into_bytes()));
        c.bar.virtual_desktop_indicator=false;
        assert!(!c.bar.default_status_order().contains(&VirtualDesktop));
        assert_eq!(c.bar.status_order,moved); // preserve an explicitly learned slot on re-enable
        assert!(!Config::downgrade_profile(b"[bar]\nstatus_order=[\"virtual-desktops\",\"virtual-desktops\"]\n".to_vec()));
        assert!(!Config::downgrade_profile(b"[bar]\nstatus_order=[\"virtual-desktops\",\"unknown\"]\n".to_vec()));
        assert!(!Config::downgrade_profile(b"[bar.displays.fixture]\nvirtual_desktop_indicator=true\n".to_vec()));
    }
    #[test]
    fn notes_order_roundtrips_and_only_its_exact_slot_is_projected_on_rollback(){
        use crate::status_order::Item::*;
        let raw="[bar]\nstatus_order=['clock','tray']\nhidden_controls=['control:notes']\n[bar.displays.second]\nstatus_order=['sound','clock']\n";
        let old=Config::parse(raw);
        let mut c=old.clone();
        let default=c.bar.default_status_order();
        assert_eq!(c.bar.status_order.complete(&default).first(),Some(&Notes));
        assert!(Config::downgrade_profile(raw.as_bytes().to_vec()));
        assert!(!toml::to_string(&old).unwrap().contains("\"notes\""));
        let mut order=c.bar.status_order.clone();
        assert!(order.move_before(&default,&[Notes,Clock,Tray],&Notes,None));
        c.bar.status_order=order.clone();
        c.bar.displays.get_mut("second").unwrap().status_order=Some(order.clone());
        c.save_workspace("Notes layout".into());
        c.previous_workspace=Some(crate::workspace::Workspace::capture(&c));
        let saved=toml::to_string_pretty(&c).unwrap();
        assert_eq!(Config::parse(&saved),c);
        assert!(Config::downgrade_profile(saved.as_bytes().to_vec()));
        let mut loaded=Config::parse(&saved);
        loaded.bar.status_order=Default::default();loaded.switch_workspace("Notes layout");
        assert_eq!(loaded.bar.status_order,order);
        loaded.previous_workspace=Some(crate::workspace::Workspace::capture(&c));
        loaded.bar.status_order=Default::default();loaded.undo_workspace();
        assert_eq!(loaded.bar.status_order,order);
        assert_eq!(c.bar.hidden_controls,old.bar.hidden_controls);
        assert!(!Config::downgrade_profile(b"[bar]\nstatus_order=['notes','notes']\n".to_vec()));
        assert!(!Config::downgrade_profile(b"[bar.displays.second]\nstatus_order=['notes','unknown']\n".to_vec()));
        assert!(!Config::downgrade_profile(b"[bar.displays.second]\nstatus_order=['notes',1]\n".to_vec()));
    }
    #[test]
    fn experimental_touch_defaults_off_and_only_the_known_bool_downgrades(){
        let old=Config::parse("[bar]\npreview_ms=220\nall_screens=false\n");
        assert!(!old.bar.experimental_touch);
        assert!(!toml::to_string_pretty(&old).unwrap().contains("experimental_touch"));
        let mut next=old.clone();next.bar.experimental_touch=true;
        let text=toml::to_string_pretty(&next).unwrap();assert_eq!(Config::parse(&text),next);assert!(Config::downgrade_profile(text.as_bytes().to_vec()));
        assert!(!Config::downgrade_profile(text.replace("experimental_touch = true","experimental_touch = 1").into_bytes()));
        assert!(!Config::downgrade_profile(b"[bar.displays.fixture]\nexperimental_touch=true\n".to_vec()));
        next.bar.experimental_touch=false;assert_eq!(next,old);
    }
    #[test]
    fn combined_experiments_roundtrip_without_rewriting_stock_or_older_profiles(){
        let old=Config::parse("[bar]\npreview_ms=220\npins=[\"sample-app\"]\n[bar.displays.second]\nstatus_order=[\"clock\",\"tray\"]\n");
        assert!(!old.bar.experimental_touch&&!old.bar.order.contains(&Island::Gpu));
        assert_eq!(old.bar.mount,Mount::Shared);
        let stock=toml::to_string_pretty(&old).unwrap();
        assert!(!["experimental_touch","gpu_shows","mount =","meters ="].into_iter().any(|key|stock.contains(key)));
        assert!(Config::downgrade_profile(stock.into_bytes()));
        let mut next=old.clone();
        next.bar.experimental_touch=true;next.bar.mount=Mount::Left;
        next.bar.order.push(Island::Gpu);next.bar.meters=Meters::Number;
        let saved=toml::to_string_pretty(&next).unwrap();
        assert_eq!(Config::parse(&saved),next);
        assert!(!Config::downgrade_profile(saved.into_bytes()));
        assert_eq!(next.bar.pins,old.bar.pins);
        assert_eq!(next.bar.displays,old.bar.displays);
        assert_eq!(next.bar.meters_for(Island::Cpu,false),Meters::Full);
        assert_eq!(next.bar.meters_for(Island::Cpu,true),Meters::Number);
        assert_eq!(next.bar.meters_for(Island::Gpu,true),Meters::Full);
    }
    #[test]
    fn f13_and_experiments_preserve_rich_saved_profiles_without_widening_rollback(){
        let mut f12=Config::parse(r#"
[general]
win_key=false
sound_key=true
sound_win_g=true
clock_seconds=true
group_brightness=true
volume_feedback=true
pause_wave_on_saver=true
hibernate_menu=true
secondary_calendar="hebrew"
[bar]
pins=["keep-app"]
dock_unpinned=["old-app"]
hidden_controls=["control:network"]
bits=true
[bar.displays.alpha]
hide_start=true
status_order=["clock","tray"]
[bar.displays.beta]
local_apps=true
[search]
start_size="large"
start_at="button"
"#);
        let id=f12.bar.place_tray_icon("keep-tray".into(),None,None).unwrap();
        f12.bar.set_anchor(Island::TrayGroup(id),IslandAnchor::Left);
        f12.save_workspace("Existing".into());
        let ordinary=toml::to_string_pretty(&f12).unwrap();
        assert_eq!(Config::parse(&ordinary),f12);
        assert!(f12.general.volume_feedback&&f12.general.group_brightness&&f12.general.hibernate_menu&&f12.bar.bits);
        assert!(f12.general.clock_seconds&&f12.general.sound_win_g&&!f12.general.win_key);
        assert!(!["experimental_touch","gpu_shows","mount ="].into_iter().any(|key|ordinary.contains(key)));
        assert!(Config::downgrade_profile(ordinary.into_bytes()));

        let mut touch=f12.clone();touch.bar.experimental_touch=true;
        let typed=toml::to_string_pretty(&touch).unwrap();
        assert_eq!(Config::parse(&typed),touch);
        assert!(Config::downgrade_profile(typed.as_bytes().to_vec()));
        assert!(!Config::downgrade_profile(typed.replace("experimental_touch = true","experimental_touch = 7").into_bytes()));

        let mut side=touch.clone();side.bar.displays.get_mut("alpha").unwrap().mount=Mount::Left;
        let mounted=toml::to_string_pretty(&side).unwrap();
        assert_eq!(Config::parse(&mounted),side);
        assert!(!Config::downgrade_profile(mounted.as_bytes().to_vec()));
        let invalid=mounted.replace(r#"mount = "left""#,"mount = 7");
        assert_ne!(invalid,mounted);
        assert_eq!(Config::parse(&invalid),touch,"invalid optional mount must not lose sibling or ordinary F12 fields");
        assert!(!Config::downgrade_profile(invalid.into_bytes()));

        let mut gpu=touch;gpu.bar.order.push(Island::Gpu);
        let gpu_text=toml::to_string_pretty(&gpu).unwrap();
        assert_eq!(Config::parse(&gpu_text),gpu);
        assert!(!Config::downgrade_profile(gpu_text.into_bytes()));
        assert_eq!(gpu.bar.pins,f12.bar.pins);
        assert_eq!(gpu.workspaces,f12.workspaces);
    }
    #[test]
    fn hover_previews_default_is_unchanged_and_only_exact_choices_downgrade(){
        use HoverPreviews::*;
        let old=Config::parse("[bar]\npreview_ms=220\npreview_size=200\nlabels=false\n");
        assert_eq!(old.bar.hover_previews,Always);
        assert!(!toml::to_string_pretty(&old).unwrap().contains("hover_previews"));
        for (choice,allowed) in [(Always,[false,true,true]),(Several,[false,false,true]),(Never,[false,false,false])]{
            assert_eq!([0,1,2].map(|count|choice.allows(count)),allowed);
            let mut selected=old.clone();selected.bar.hover_previews=choice;
            let encoded=toml::to_string_pretty(&selected).unwrap();
            assert_eq!(Config::parse(&encoded),selected);
            assert!(Config::downgrade_profile(encoded.into_bytes()));
            selected.bar.hover_previews=Always;assert_eq!(selected,old);
        }
        assert!(!Config::downgrade_profile(b"[bar]\nhover_previews=\"unknown\"\n".to_vec()));
        assert!(!Config::downgrade_profile(b"[bar]\nhover_previews=false\n".to_vec()));
        assert!(!Config::downgrade_profile(b"[bar.displays.fixture]\nhover_previews=\"never\"\n".to_vec()));
    }
    #[test]
    fn recycle_bin_is_optional_and_backward_compatible(){
        let old:Config=toml::from_str("[bar]\nmiddle_click_closes=true\n").unwrap();
        assert!(!old.bar.recycle_bin&&old.bar.middle_click_closes);
        assert!(!toml::to_string(&old).unwrap().contains("recycle_bin"));
        let mut next=old.clone();next.bar.recycle_bin=true;
        let text=toml::to_string(&next).unwrap();
        assert!(Config::downgrade_profile(text.into_bytes()));
        assert!(!Config::downgrade_profile(b"[bar]\nrecycle_bin=1\n".to_vec()));
        next.bar.recycle_bin=false;assert_eq!(next,old);
    }
    #[test]
    fn shift_click_new_window_opt_in_is_omitted_and_pin_layout_is_unchanged(){
        let old=Config::parse("[bar]\nmiddle_click_closes=true\npins=[\"a\",\"b\"]\n");
        assert!(!old.bar.shift_click_new_window&&old.bar.middle_click_closes);
        assert!(!toml::to_string_pretty(&old).unwrap().contains("shift_click_new_window"));
        let mut next=old.clone();next.bar.shift_click_new_window=true;
        let text=toml::to_string_pretty(&next).unwrap();assert_eq!(Config::parse(&text),next);assert!(Config::downgrade_profile(text.as_bytes().to_vec()));
        assert!(!Config::downgrade_profile(text.replace("shift_click_new_window = true","shift_click_new_window = 1").into_bytes()));
        assert!(!Config::downgrade_profile(b"[bar.displays.fake]\nshift_click_new_window=true\n".to_vec()));
        next.bar.shift_click_new_window=false;assert_eq!(next,old);
    }
    #[test]
    fn one_bad_value_costs_one_value() {
        let c = Config::parse("[look]\ntint = \"lots\"\nglass = \"solid\"\n[general]\nname = \"Ola\"\nsize = \"gigantic\"\n[bar]\norder = [\"cpu\", \"cpu\"]\n");
        assert_eq!((c.look.glass, c.look.tint, c.general.name.as_str(), c.general.size), (Glass::Solid, 0.62, "Ola", Size::Normal));
        for must in [Island::Pill, Island::Apps, Island::Status] {
            assert_eq!(c.bar.order.iter().filter(|i| **i == must).count(), 1);
        }
        assert_eq!(Config::parse("not toml ["), Config::default());
    }
    #[test]
    fn limits_count_down_unless_told_otherwise() {
        let ai = |s: &str| Config::parse(s).ai;
        assert_eq!((ai("").shown(0.25), ai("[ai]\ncount = \"used\"\n").shown(0.25)), (0.75, 0.25));
    }
    #[test]
    fn a_broken_file_is_kept() {
        let p = std::env::temp_dir().join(format!("smooth-{}.toml", std::process::id()));
        std::fs::write(&p, "[look\ntint = 0.5").unwrap();
        assert!(Config::load(&p).is_err(), "read-only caller does not recover a corrupt profile");
        let copy = p.with_extension("broken.toml");
        assert!(!copy.exists());
        assert_eq!(Config::load_for_startup(&p).unwrap().config, Config::default());
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "[look\ntint = 0.5");
        let _ = (std::fs::remove_file(p), std::fs::remove_file(copy));
    }
    #[test]
    fn config_missing_corrupt_backup_failure_and_valid_unpins_are_distinct() {
        let root=std::env::temp_dir().join(format!("smooth-config-safe-{}",std::process::id()));
        std::fs::create_dir(&root).unwrap();let p=root.join("config.toml");
        let fresh=Config::load_for_startup(&p).unwrap();assert!(!fresh.migrate_dock);assert!(fresh.config.bar.start_local_hidden.is_empty());assert!(matches!(fresh.first_write,Some(ConfigWriteLease::Missing)));assert!(!p.exists());
        let mut stored=Config::default();stored.bar.start_pins=Some(vec!["Kept".into()]);stored.bar.start_local_hidden=vec!["NativeUnpinned".into()];
        stored.save(&p).unwrap();assert_eq!(Config::load_for_startup(&p).unwrap().config.bar.start_local_hidden,stored.bar.start_local_hidden);
        let bad=b"[bar\n";std::fs::write(&p,bad).unwrap();
        let backup=p.with_extension("broken.toml");std::fs::write(&backup,b"prior recovery").unwrap();
        assert!(Config::load(&p).is_err());assert_eq!(std::fs::read(&backup).unwrap(),b"prior recovery");
        assert_eq!(Config::load_for_startup(&p).unwrap().config,Config::default());
        assert_eq!(std::fs::read(root.join("config.broken.toml.1")).unwrap(),bad);assert_eq!(std::fs::read(&p).unwrap(),bad);
        for n in 2..128 {std::fs::write(root.join(format!("config.broken.toml.{n}")),b"existing").unwrap();}
        assert!(Config::load_for_startup(&p).is_err(),"without a safe backup, do not start defaults");assert_eq!(std::fs::read(&p).unwrap(),bad);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn late_valid_profile_and_repaired_profile_are_not_overwritten_by_first_save() {
        let root=std::env::temp_dir().join(format!("smooth-config-first-write-{}",std::process::id()));
        std::fs::create_dir(&root).unwrap();let p=root.join("config.toml");
        let fresh=Config::load_for_startup(&p).unwrap();let mut valid=Config::default();valid.bar.start_local_hidden=vec!["KeptUnpin".into()];
        valid.save(&p).unwrap();let bytes=std::fs::read(&p).unwrap();
        assert!(!fresh.config.save_first(&p,fresh.first_write.as_ref().unwrap()).unwrap());assert_eq!(std::fs::read(&p).unwrap(),bytes);
        std::fs::write(&p,b"[bar\n").unwrap();let recovered=Config::load_for_startup(&p).unwrap();assert!(matches!(recovered.first_write.as_ref(),Some(ConfigWriteLease::Recovered(_))));
        valid.save(&p).unwrap();let bytes=std::fs::read(&p).unwrap();
        assert!(!recovered.config.save_first(&p,recovered.first_write.as_ref().unwrap()).unwrap());assert_eq!(std::fs::read(&p).unwrap(),bytes);
        std::fs::write(&p,b"[bar\n").unwrap();let recovered=Config::load_for_startup(&p).unwrap();
        assert!(recovered.config.save_first(&p,recovered.first_write.as_ref().unwrap()).unwrap());assert!(Config::load(&p).is_ok());
        std::fs::remove_file(&p).unwrap();let fresh=Config::load_for_startup(&p).unwrap();
        assert!(fresh.config.save_first(&p,fresh.first_write.as_ref().unwrap()).unwrap());assert!(Config::load(&p).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn dangling_existing_settings_link_is_not_a_missing_profile() {
        use std::os::unix::fs::symlink;
        let root=std::env::temp_dir().join(format!("smooth-config-dangling-{}",std::process::id()));
        std::fs::create_dir(&root).unwrap();let p=root.join("config.toml");symlink(root.join("absent.toml"),&p).unwrap();
        assert!(Config::load_for_startup(&p).is_err());assert!(Config::load(&p).is_err());
        assert!(std::fs::symlink_metadata(&p).unwrap().file_type().is_symlink());assert!(!p.with_extension("bad").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn unreadable_valid_profile_is_not_renamed_or_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let root=std::env::temp_dir().join(format!("smooth-config-locked-{}",std::process::id()));
        std::fs::create_dir(&root).unwrap();let p=root.join("config.toml");
        let mut stored=Config::default();stored.bar.start_local_hidden=vec!["NativeUnpinned".into()];stored.save(&p).unwrap();
        let bytes=std::fs::read(&p).unwrap();std::fs::set_permissions(&p,std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(&p).is_err(){
            assert!(Config::load_for_startup(&p).is_err());assert!(Config::load(&p).is_err());
            assert!(p.exists());assert!(!p.with_extension("bad").exists());assert!(!p.with_extension("broken.toml").exists());
        } // Some privileged test runners can read a mode-000 file; injected retry still covers the I/O path.
        std::fs::set_permissions(&p,std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(),bytes);assert_eq!(Config::load(&p).unwrap().bar.start_local_hidden,stored.bar.start_local_hidden);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn values_are_clamped() {
        let c = Config::parse("[look]\ntint = 9.0\naccent = \"red\"\n[alerts]\nseconds = 0\n");
        assert_eq!((c.look.tint, c.look.accent.as_str(), c.alerts.seconds), (0.95, "", 2));
        assert_eq!(Config::parse("[look]\naccent = \"windows\"\n").look.accent, "windows");
    }
}

#[cfg(test)]
#[test]
fn start_new_geometry_is_omitted_by_default_and_rolls_back_only_reviewed_choices(){
    let old=Config::parse("[search]\nrecent=false\n[bar]\nall_apps=false\nstart_local_hidden=[\"fixture\"]\n");
    assert_eq!(old.search.start_size,StartSize::Normal);assert_eq!(old.search.start_at,StartAt::Legacy);
    let raw=toml::to_string(&old).unwrap();assert!(!raw.contains("start_size"));assert!(!raw.contains("start_at"));
    for size in [StartSize::Normal,StartSize::Small,StartSize::Large] {for at in [StartAt::Legacy,StartAt::Pill,StartAt::Middle,StartAt::Button] {
        let mut next=old.clone();next.search.start_size=size;next.search.start_at=at;
        let encoded=toml::to_string(&next).unwrap();assert_eq!(Config::parse(&encoded),next);
        assert!(Config::downgrade_profile(encoded.into_bytes()));
        next.search.start_size=StartSize::Normal;next.search.start_at=StartAt::Legacy;assert_eq!(next,old);
    }}
    for invalid in ["[search]\nstart_size=5\n","[search]\nstart_at=\"unknown\"\n","[search]\nstart_at=true\n","[bar.displays.fixture]\nstart_size=\"large\"\n"]{
        assert!(!Config::downgrade_profile(invalid.as_bytes().to_vec()));
    }
}

#[cfg(test)]
#[test]
fn secondary_calendar_is_omitted_and_never_changes_existing_gregorian_settings(){
    let old=Config::parse("[general]\nweek_starts_monday=false\n[alerts.calendar_reminders]\nenabled=true\n");
    assert_eq!(old.general.secondary_calendar,SecondaryCalendar::Off);
    assert!(!toml::to_string(&old).unwrap().contains("secondary_calendar"));
    for calendar in [SecondaryCalendar::Off,SecondaryCalendar::Persian,SecondaryCalendar::Islamic,SecondaryCalendar::Hebrew]{
        let mut next=old.clone();next.general.secondary_calendar=calendar;
        let text=toml::to_string(&next).unwrap();assert_eq!(Config::parse(&text),next);
        assert!(Config::downgrade_profile(text.into_bytes()));
        next.general.secondary_calendar=SecondaryCalendar::Off;assert_eq!(next,old);
    }
    for raw in ["[general]\nsecondary_calendar=5\n","[general]\nsecondary_calendar=\"chinese\"\n","[home]\nsecondary_calendar=\"persian\"\n"]{assert!(!Config::downgrade_profile(raw.as_bytes().to_vec()));}
}

#[cfg(test)]
#[test]
fn secondary_month_is_opt_in_and_old_profile_check_accepts_only_a_boolean(){
    let old=Config::parse(r#"[general]
secondary_calendar="hebrew"
week_starts_monday=false
[alerts.calendar_reminders]
enabled=true
"#);
    assert!(!old.general.secondary_calendar_month);
    assert!(!toml::to_string(&old).unwrap().contains("secondary_calendar_month"));
    let mut next=old.clone();next.general.secondary_calendar_month=true;
    let text=toml::to_string(&next).unwrap();
    assert_eq!(Config::parse(&text),next);
    assert!(Config::downgrade_profile(text.into_bytes()));
    next.general.secondary_calendar_month=false;
    assert_eq!(next,old);
    assert!(!Config::downgrade_profile(b"[general]\nsecondary_calendar_month=1".to_vec()));
}
