//! Everything the interface can show, and everything it can ask for.
use smooth_compose::Bitmap;
use smooth_core::agents::{Agent, Phase};
use smooth_core::color::{Color, Palette};
use smooth_core::config::{Agents, Config, Island, Lang};
#[cfg(test)] use smooth_core::config::AppsOn;
use smooth_core::date::Date;
use smooth_core::edit::TextBox;
use smooth_core::feeds::{TownChoice, TownSearch, Weather};
use smooth_core::ics::{Event, EventKey, HiddenEvent};
use smooth_core::release::{Release, Version};
use smooth_core::stash::{Sort, Stash};
use smooth_core::store::{OwnEvent, ScreenTime, Todo};
use smooth_core::tasks::Task;
use smooth_core::usage::Plan;
use smooth_platform as os;
use smooth_platform::image::Pixels;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Something that can be shown in a piece of glass.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Island(Island),
    Home,
    Music,
    Notebook,
    Calendar,
    Start,
    Code,
    /// What was copied, to choose from.
    Clips,
    /// The screenshot that was just taken.
    Shot,
    /// A new version, and what is new in it.
    Update,
    Switcher,
    Quick(Quick),
    Widget(Island),
    Weather,
    /// The windows of one app.
    Windows(String),
    /// One of them, taken from there by the pointer.
    Carried(isize),
    Menu(Menu),
    AppVolume(String,String),
    Tip(String),
    Settings(Page),
    Welcome(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quick {
    Tray,
    Main,
    Wifi,
    Bluetooth,
    Sound,
    Power,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Menu {
    App(String),
    AppRecent(u64),
    DiscordVoice(String, os::wins::WindowBirth),
    StartApp(String),
    Folder(String),
    MoveTo(String),
    /// Asks first: many uninstallers do not.
    Uninstall(String),
    File(String),
    Bar,
    Power,
    SystemTools,
    TimerPresets(u64),
    MetricLocation(crate::metric_location::Row),
    Stash(u64),
    /// A program that may have nothing but its icon in the notification area.
    Tray(u32),
    TrayGroup(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Look,
    Bar,
    Panels,
    Home,
    Search,
    Alerts,
    Keys,
    Ai,
    Feeds,
    Privacy,
    About,
}
impl Page {
    pub const ALL: [Page; 12] = [Page::General, Page::Look, Page::Bar, Page::Panels, Page::Home, Page::Search, Page::Alerts, Page::Keys, Page::Ai, Page::Feeds, Page::Privacy, Page::About];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Stash,
    Todo,
    Notes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Rank {
    Relevant,
    Frequent,
    Newest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Field {
    SettingsSearch,
    IdlePillText,
    CustomShortcut(smooth_core::custom_shortcuts::Action),
    PaletteCode,
    WorkspaceName,
    ThemeName,
    SpotifyClient,
    Search,
    MusicFilter,
    NoteSearch, NoteTitle, NoteBody, NotePrompt,
    FolderName,
    Background,
    Todo,
    Agenda,
    CalendarLead,
    TimerPresetMinutes,
    Timer,
    WifiPassword,
    Town,
    Github,
    Calendar,
    /// A file or address with limits.
    Limits,
    Name,
    Font,
    Filter,
    /// The search in what was copied.
    Clips,
}

/// Which settings popover is expanded within the settings panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsChoice {
    Messengers,
    TrayApps,
    MergeTrayPanels,
    PinReview,
    PaletteShare,
    PortableSettings,
    Diagnostics,
    Projects,
    Integrations,
    Workspaces,
    WorkspaceSuggestions,
    StatusOrder,
    DisplayAnchors,
    Themes,
    Language,
    StatusDate,
    SecondaryCalendar,
    IdlePill,
    TimerPresets,
    QuickTileOrder,
    Colour(ColourSetting),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColourSetting {
    Panel,
    Glass,
    Accent,
    Shadow,
    Outline,
    Bar,
}

impl ColourSetting {
    const ALL: [Self; 6] = [Self::Panel, Self::Glass, Self::Accent, Self::Shadow, Self::Outline, Self::Bar];

    pub fn stored(self, c: &Config) -> &str {
        match self {
            Self::Glass => &c.look.background,
            Self::Accent => &c.look.accent,
            Self::Shadow => &c.look.shadow_color,
            Self::Outline => &c.look.outline_color,
            Self::Panel=>&c.bar.panel_color,
            Self::Bar => &c.bar.background,
        }
    }
    pub fn put(self, c: &mut Config, v: String) {
        *match self {
            Self::Glass => &mut c.look.background,
            Self::Accent => &mut c.look.accent,
            Self::Shadow => &mut c.look.shadow_color,
            Self::Outline => &mut c.look.outline_color,
            Self::Panel=>&mut c.bar.panel_color,
            Self::Bar => &mut c.bar.background,
        } = v;
    }
    pub fn automatic(self, s: &State) -> Color {
        match self {
            Self::Glass => Palette::new(s.pal.dark, s.pal.accent, s.cfg.look.tint).solid,
            Self::Accent => s.accent,
            Self::Shadow => Color::BLACK,
            Self::Outline => s.pal.rim.alpha(1.0),
            Self::Panel=>if s.cfg.bar.flat_bar {s.bar_colour()} else {s.pal.solid},
            Self::Bar => s.bar_colour_default(),
        }
    }
    pub fn color(self, s: &State) -> Color {
        Color::parse(self.stored(&s.cfg)).unwrap_or_else(|| self.automatic(s))
    }
    pub fn channels(self,s:&State)->(f32,f32,f32) {
        if let Some(edit) = &s.colour_edits[self as usize] {
            if self.stored(&s.cfg) == edit.hex { return edit.hsl; }
        }
        self.color(s).hsl()
    }
    pub fn adjust(self,s:&mut State,axis:usize,v:f32)->String {
        let mut hsl=self.channels(s);
        let value=v.clamp(0.,1.);
        match axis {0=>hsl.0=value*360.,1=>hsl.1=value,_=>hsl.2=value}
        let hex=Color::from_hsl(hsl.0,hsl.1,hsl.2).hex();
        // RGB cannot encode every HSL choice (black, grey or rounding).
        // Keep the precision local to this picker, not just the last picker.
        s.colour_edits[self as usize] = Some(ColourEdit { hex: hex.clone(), hsl });
        hex
    }
}

struct ColourEdit {
    hex: String,
    hsl: (f32, f32, f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingSlider {
    Scale,
    Blur,
    GlassOpacity,
    ShadowOpacity,
    OutlineOpacity,
    OutlineWidth,
    BarTransparency,
    BarBlur,
    BarFrost,
    PanelGap,
    PanelRadius,
    EdgeOffset,
    IconSize,
    PlayerWidth,
    PreviewSize,
    BarOutlineWidth,
    BarOutlineOpacity,
    PreviewDelay,
}

impl SettingSlider {
    pub fn range(self) -> (u16, u16, &'static str) {
        match self {
            Self::Scale => (80, 140, "%"),
            Self::Blur | Self::BarBlur => (0, 30, " px"),
            Self::GlassOpacity | Self::ShadowOpacity | Self::OutlineOpacity | Self::BarTransparency | Self::BarFrost => (0, 100, "%"),
            Self::OutlineWidth => (1, 5, " px"),
            Self::PanelGap => (2, 24, " px"),
            Self::PanelRadius => (0, 24, " px"),
            Self::EdgeOffset => (0, 36, " px"),
            Self::IconSize => (smooth_core::config::APP_ICON_MIN, smooth_core::config::APP_ICON_MAX, " px"),
            Self::PlayerWidth => (224, 320, " px"),
            Self::PreviewSize => (120, 260, " px"),
            Self::BarOutlineWidth => (0, 40, " px"),
            Self::BarOutlineOpacity => (0, 100, "%"),
            Self::PreviewDelay => (40, 1000, " ms"),
        }
    }
    pub fn get(self, s: &State) -> u16 {
        let c = &s.cfg;
        match self {
            Self::Scale => s.settings_scale.unwrap_or_else(|| c.general.interface_percent()),
            Self::Blur => c.look.blur.into(),
            Self::GlassOpacity => c.look.opacity.into(),
            Self::ShadowOpacity => c.look.shadow_opacity.into(),
            Self::OutlineOpacity => c.look.outline_opacity.into(),
            Self::OutlineWidth => c.look.outline_width.into(),
            Self::BarTransparency => 100-u16::from(c.bar.background_opacity.min(100)),
            Self::BarBlur => c.bar.background_blur.into(),
            Self::BarFrost=>c.bar.background_frost.into(),
            Self::PanelGap => c.bar.panel_gap.into(),
            Self::PanelRadius => c.bar.panel_radius.into(),
            Self::EdgeOffset => c.bar.edge_offset.into(),
            Self::IconSize => c.bar.icon_size,
            Self::PlayerWidth => c.bar.player_width,
            Self::PreviewSize => c.bar.preview_size,
            Self::BarOutlineWidth => c.bar.rim_width,
            Self::BarOutlineOpacity => c.bar.rim_strength,
            Self::PreviewDelay => c.bar.preview_ms as u16,
        }
    }
    pub fn put(self, c: &mut Config, n: u16) {
        let small = n as u8;
        match self {
            Self::Scale => c.general.scale_percent = Some(n),
            Self::Blur => c.look.blur = small,
            Self::GlassOpacity => c.look.opacity = small,
            Self::ShadowOpacity => c.look.shadow_opacity = small,
            Self::OutlineOpacity => c.look.outline_opacity = small,
            Self::OutlineWidth => c.look.outline_width = small,
            Self::BarTransparency => c.bar.background_opacity = 100-small.min(100),
            Self::BarBlur => c.bar.background_blur = small,
            Self::BarFrost=>c.bar.background_frost = small.min(100),
            Self::PanelGap => c.bar.panel_gap = small,
            Self::PanelRadius => c.bar.panel_radius = small,
            Self::EdgeOffset => c.bar.edge_offset = small,
            Self::IconSize => c.bar.icon_size = n,
            Self::PlayerWidth => c.bar.player_width = n,
            Self::PreviewSize => c.bar.preview_size = n,
            Self::BarOutlineWidth => c.bar.rim_width = n,
            Self::BarOutlineOpacity => c.bar.rim_strength = n,
            Self::PreviewDelay => c.bar.preview_ms = u64::from(n),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Slide {
    Mic,
    Volume,
    Brightness(os::power::Target),
    BrightnessGroup(crate::brightness_group::Target),
    App(String),
    SpotifyVolume(crate::spotify_volume::Source),
    Seek(u64),
    Tint,
    Setting(SettingSlider),
    Colour(ColourSetting, usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    Lock,
    Sleep,
    Hibernate(smooth_core::hibernate::Target),
    SignOut,
    Restart,
    ShutDown,
}

/// A change to the settings.
pub type Change = Rc<dyn Fn(&mut Config)>;

/// Immutable identity of a particular Wi-Fi password prompt. A new prompt
/// for the same SSID and adapter gets a fresh serial; no password is part of it.
#[derive(Clone,PartialEq,Eq)]
pub struct WifiPrompt {pub ssid:String,pub adapter:u64,pub serial:u64}
impl std::fmt::Debug for WifiPrompt {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.debug_struct("WifiPrompt").field("adapter",&self.adapter).field("serial",&self.serial).finish_non_exhaustive()}
}
impl WifiPrompt {
    pub fn matches(&self,net:&os::net::Net)->bool{net.wifi==Some(true)&&net.wifi_adapter==Some(self.adapter)&&net.networks.iter().any(|w|w.ssid==self.ssid&&!w.connected)}
}

/// A Sound choice is bound to the current visible mixer generation, not
/// supplied by a row index/friendly name or an earlier expanded dropdown.
#[derive(Clone, PartialEq, Eq)]
pub enum SoundChoice {
    EndpointMenu(os::audio::EndpointKind, bool),
    Endpoint(os::audio::EndpointKind, String),
    AppMenu(String, bool),
    AppRoute(String, Option<String>),
}
#[derive(Clone, PartialEq, Eq)]
pub struct SoundEdit { pub generation: u64, pub choice: SoundChoice }
impl std::fmt::Debug for SoundEdit {
    fn fmt(&self, f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        let kind=match &self.choice {
            SoundChoice::EndpointMenu(..)=>"endpoint menu",
            SoundChoice::Endpoint(..)=>"endpoint",
            SoundChoice::AppMenu(..)=>"app menu",
            SoundChoice::AppRoute(..)=>"app route",
        };
        f.debug_struct("SoundEdit").field("generation",&self.generation).field("kind",&kind).finish()
    }
}

// The old event store has no persistent row ID. An ephemeral inventory/view
// generation plus the exact stored record makes even identical replacements
// distinct, without changing the profile format.
#[derive(Clone, PartialEq)]
pub struct AgendaEdit {
    generation: u64,
    day: Date,
    month: bool,
    page: usize,
    target: AgendaTarget,
}
#[derive(Clone, PartialEq)]
enum AgendaTarget {
    Own(usize, OwnEvent),
    Feed(EventKey, (i64, i64, Option<i64>, bool)),
}
impl std::fmt::Debug for AgendaEdit {
    fn fmt(&self, f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        f.debug_struct("AgendaEdit")
            .field("kind",&if self.deletes_own() {"delete own"}else{"hide feed"}).finish_non_exhaustive()
    }
}
impl AgendaEdit {
    pub fn deletes_own(&self)->bool {matches!(self.target,AgendaTarget::Own(..))}
}
pub(crate) enum AgendaEffect {DeleteOwn(usize), HideFeed(HiddenEvent)}

/// What happens when something is clicked.
#[derive(Clone)]
pub enum Act {
    ShowDesktop,
    OpenRecycleBin,
    SystemTool(os::system_tools::Tool),
    /// A fixed Task Manager affordance in one exact metrics popup.
    MetricTaskManager(Island),
    MetricFileLocation(crate::metric_location::Row),
    Discord(crate::discord::Voice,bool),
    SwitchLayout,
    None,
    CancelMenu,
    Open(What),
    Toggle(What),
    Close,
    App(String),
    /// Bring its window forward or start it, without treating it as a toggle.
    FocusApp(String),
    Windows(String),
    Launch(String),
    Admin(String),
    NewWindow(String),
    /// A one-shot explicit read of one exact app's official Recent labels.
    ReadAppRecent(smooth_core::recent_labels::Target),
    Pin(String),
    RefreshPinSnapshot,
    EditWindowsStart,
    EnableElevatedInput,
    ResetShortcut(smooth_core::custom_shortcuts::Action),
    Unpin(String),
    SpotifyLogin,
    SpotifyDisconnect,
    Spotify(crate::spotify::Command,Option<crate::spotify_volume::ProviderKey>),
    SpotifyVolume(crate::spotify_volume::Source, u8),
    BatteryPin(crate::views::device_battery::Edit),
    StartPin(String, bool),
    StartListVisibility(smooth_core::start_visibility::Edit),
    Folder(Option<String>),
    NameFolder(String, bool),
    MoveTo(String, Option<String>),
    Ungroup(String),
    RemoveGroup(String),
    Uninstall(String),
    ChooseIcon(String),
    ChooseAvatar,
    ResetAvatar,
    ResetIcon(String),
    CloseApp(String),
    EndTask(String),
    EndProcess(u32),
    Window(isize),
    CloseWindow(isize),
    Media(os::media::Cmd),
    PillTransport(crate::pill_hover::Target),
    Timer(i64),
    OpenTimerPresets(u64),
    TimerPreset(smooth_core::timer_presets::Start),
    TimerPresetEdit(smooth_core::timer_presets::Edit),
    Stopwatch,
    ForecastDay(smooth_core::feeds::ForecastDay),
    ForecastWeek(smooth_core::feeds::ForecastWeek),
    Focus,
    TimerPause,
    TimerExtend(TimerExtension),
    TimerStop,
    Tab(Tab),
    /// Copy it and put it where the user was writing.
    Paste(u64),
    StashCopy(u64),
    StashColourCopy(smooth_core::clipboard_colour::Target),
    StashQr(crate::clips::QrTarget, bool),
    StashOcr(smooth_core::image_ocr::Target, smooth_core::image_ocr::Command),
    StashPin(u64),
    /// Explicit desired state from a particular rendered clipboard row.
    StashSetPinned(u64,bool),
    StashDelete(u64),
    StashClear,
    /// Clear only the exact complete unpinned history set shown in Win+V.
    StashClearSnapshot(Vec<u64>),
    Sort(Sort),
    /// Draw on a picture.
    Edit(String),
    TodoDone(usize),
    TodoDelete(usize),
    NoteOpen(os::notify::NoteKey, Option<u64>),
    /// Show a thread of T3 Code.
    Agent(String),
    NoteDismiss(os::notify::NoteKey, Option<u64>),
    ClearCenter(Option<u64>, Vec<os::notify::NoteKey>, Vec<smooth_core::calendar_reminders::NoticeKey>,Vec<(i64,String)>),
    NotesClear(u64, Vec<os::notify::NoteKey>),
    CopyCode(u64),
    Day(Date),
    Month,
    AgendaEdit(AgendaEdit),
    EventRestore(EventKey),
    CalendarRefresh,
    LocalCalendar(crate::calendar_file::Action),
    OpenCalendarEventLink(smooth_core::calendar_links::Target),
    CalendarReminderEnabled(bool),
    CalendarReminderLead(u16,bool),
    CalendarNotice(smooth_core::calendar_reminders::NoticeKey),
    CalendarNoticeDismiss(smooth_core::calendar_reminders::NoticeKey),
    CalendarRemove(smooth_core::calendar_sync::CalendarTarget),
    CenterPage(usize),
    AgendaPage(usize),
    Field(Field),
    WifiPasswordField(WifiPrompt),
    Rank(Rank),
    Submit(Field),
    WifiPasswordSubmit(WifiPrompt),
    Slide(Slide),
    Result(crate::search_identity::Invocation),
    Session(Session),
    ScanWifi,
    Wifi(bool),
    Bluetooth(bool),
    Connect(u64, String, bool),
    Disconnect(u64, String),
    MuteMic,
    SoundControl(SoundEdit),
    DiskActivitySelect(crate::disk_activity_choice::Edit),
    ApplyBrightnessGroup(crate::brightness_group::Apply),
    GpuSelect(smooth_core::gpu::Select),
    ShowAppAudioRouting(bool),
    Mute,
    MuteApp(String, bool),
    Mode(os::power::Mode),
    Plan(u128),
    Tray(usize),
    TrayMenu(usize),
    CopyPalette,
    CopyTheme,
    ApplyPalette(smooth_core::palette_code::Transfer),
    PortableSettings(crate::settings_file::Command),
    UndoPalette(smooth_core::palette_code::Transfer),
    DiagnosticsReset,
    DiagnosticsRefresh,
    ChooseProject,
    OpenProject(String, crate::projects::Target),
    ApplyWorkspace(String),
    WorkspaceSuggestion(smooth_core::workspace_suggestions::Action),
    UndoWorkspace,
    SaveWorkspace,
    ClearSettingsSearch,
    SaveTheme,
    AdvancedLook,
    TrayPin(String),
    TrayUnpin(u16, String),
    TraySplit(u16),
    TrayRemove(u16),
    PanelMergeSelect(smooth_core::panel_merge::Selection),
    PanelMergeBack(smooth_core::panel_merge::Selection),
    PanelMerge(smooth_core::panel_merge::Merge),
    PanelMergeUndo(smooth_core::panel_merge::Undo),
    Wallpaper(String),
    ScreenDay(i64),
    Url(String),
    OpenStartFolder(os::apps::StartFolder),
    Reveal(String),
    Copy(String),
    CopySetting(String),
    Town(TownChoice),
    Set(Change),
    DisplayProfile(smooth_core::display_profiles::Edit),
    StatusSelect(smooth_core::display_profiles::StatusTarget,smooth_core::status_order::Item),
    StatusMove(smooth_core::display_profiles::StatusTarget,smooth_core::status_order::Step),
    SettingsChoice(SettingsChoice),
    SettingsLanguage(Lang),
    SettingsColour(ColourSetting, String),
    ApplyAppearance(Rc<smooth_core::config::Appearance>),
    SettingsHue(ColourSetting),
    SettingsGrip,
    HeadsetControlSettings,
    ChooseHeadsetControl,
    ApproveHeadsetControl,
    RemoveHeadsetControl,
    Autostart(bool),
    ClaudeSetup,
    /// Ask for a new version now.
    Book(crate::notebook::Action),
    RemoveReminder(i64,String),
    RefreshTray,
    RestoreApps(bool, u64),
    ReleaseTour(bool),
    SwitchDev,
    LookForUpdate,
    LookForRollback,
    ConfirmRollback(u64),
    CancelRollback(u64),
    Update,
    ColorPicker,
    Quit,
    RestartExplorer,
}

#[derive(Clone, Debug, PartialEq)]
pub enum IconRef {
    Glyph(char),
    App(String),
    /// A surface that already honored explicitly selected custom app icons.
    /// Carry the original ID, not its resolved picture path.
    AppWithChoice(String),
    File(String),
}

#[derive(Clone)]
pub struct Hit {
    pub title: String,
    pub sub: String,
    pub icon: IconRef,
    pub act: Act,
    pub identity: Option<crate::search_identity::Target>,
    pub kind: &'static str,
    /// Further things to do: glyph, name, action.
    pub more: Vec<(char, &'static str, Act)>,
    pub score: i32,
}

#[path="timer_extension.rs"]
mod timer_extension;
pub use timer_extension::Extension as TimerExtension;

#[derive(Clone, Debug)]
pub struct Timer {
    /// Countdown duration; zero only for an explicitly started stopwatch.
    pub total: i64,
    /// When a countdown ends, or when the stopwatch began.
    pub ends: Instant,
    /// Frozen remaining/elapsed duration while paused.
    pub paused: Option<Duration>,
    pub focus: bool,
}
impl Timer {
    pub fn stopwatch(now: Instant) -> Self {
        Self { total: 0, ends: now, paused: None, focus: false }
    }
    pub fn counts_up(&self) -> bool { self.total == 0 }
    fn countdown(&self)->timer_extension::Countdown{
        timer_extension::Countdown{total:self.total,ends:self.ends,paused:self.paused,focus:self.focus}
    }
    pub fn extension(&self,revision:u64,now:Instant)->Option<TimerExtension>{
        self.countdown().target(revision,now)
    }
    pub fn extend(&mut self,revision:u64,target:TimerExtension,now:Instant)->bool{
        let Some(next)=self.countdown().extended(revision,target,now)else{return false;};
        self.total=next.total;self.ends=next.ends;self.paused=next.paused;
        true
    }
    fn value_at(&self, now: Instant) -> Duration {
        self.paused.unwrap_or_else(|| if self.counts_up() {
            now.saturating_duration_since(self.ends)
        } else {
            self.ends.saturating_duration_since(now)
        })
    }
    pub fn left(&self) -> Duration { self.value_at(Instant::now()) }
    pub fn toggle_pause(&mut self, now: Instant) {
        if let Some(value) = self.paused {
            let at = if self.counts_up() { now.checked_sub(value) } else { now.checked_add(value) };
            if let Some(at) = at {
                self.ends = at;
                self.paused = None;
            }
        } else {
            self.paused = Some(self.value_at(now));
        }
    }
    pub fn over(&self) -> bool { !self.counts_up() && self.paused.is_none() && self.left().is_zero() }
    pub fn shown(&self) -> (String, f32) {
        let v = self.left();
        let f = v.as_secs_f32();
        let (seconds, ring) = if self.counts_up() {
            (v.as_secs() as i64, (v.as_secs() % 60) as f32 / 60.0)
        } else {
            (f.ceil() as i64, f / self.total.max(1) as f32)
        };
        (smooth_core::date::countdown(seconds), ring)
    }
    pub fn next_tick(&self, now: Instant) -> Option<u64> {
        if self.paused.is_some() { return None; }
        let v = self.value_at(now);
        let millis = v.subsec_millis() as u64;
        Some(if self.counts_up() { 1002 - millis }
            else if millis > 988 || v.is_zero() { 1 } else { millis + 2 })
    }
}

#[test]
fn stopwatch_monotonic_pause_resume_and_tick_do_not_expire() {
    let now = Instant::now();
    let mut watch = Timer::stopwatch(now);
    assert_eq!(watch.next_tick(now), Some(1002));
    assert!(!watch.over());
    assert!(!watch.focus);
    watch.toggle_pause(now + Duration::from_millis(1500));
    assert_eq!(watch.value_at(now + Duration::from_secs(8)), Duration::from_millis(1500));
    assert_eq!(watch.next_tick(now + Duration::from_secs(8)), None);
    assert_eq!(watch.shown().0, "0:01");
    assert!(!watch.over());
    watch.toggle_pause(now + Duration::from_secs(8));
    assert_eq!(watch.value_at(now + Duration::from_millis(9250)), Duration::from_millis(2750));
    assert_eq!(watch.next_tick(now + Duration::from_millis(9250)), Some(252));
    let timer = Timer { total: 10, ends: now, paused: None, focus: true };
    assert!(timer.over());
    assert_eq!(timer.next_tick(now), Some(1));
}

/// Something the pill says for a few seconds.
#[derive(Clone, Debug)]
pub struct Toast {
    pub note: os::notify::Note,
    /// Present only for a notification obtained under this Windows listener grant.
    pub native_lease: Option<u64>,
    pub until: Instant,
    /// Where a click leads.
    pub to: To,
}
#[derive(Clone, Debug, PartialEq)]
pub enum To {
    /// Whoever sent it.
    Sender,
    /// Content-free native taskbar activity, not launch authority.
    Activity,
    /// A thread of T3 Code.
    Thread(String),
    Calendar(smooth_core::calendar_reminders::NoticeKey),
    Tour,
    Update,
}

/// What is known about new versions.
#[derive(Clone, Debug, Default)]
pub struct Update {
    /// The newest one, which may be the one that is running.
    pub release: Option<Release>,
    pub stage: Stage,
    /// When GitHub answered last, in local time.
    pub looked: Option<i64>,
    /// A manual request may join (but never duplicate) an automatic check.
    pub check_requested: bool,
    pub rollback: RollbackView,
    pub rollback_ticket: u64,
    pub rollback_probe: Option<u64>,
    pub rollback_retry: Option<Instant>,
}
#[derive(Clone, Debug, Default)]
pub enum RollbackView {
    #[default]
    Closed,
    Checking { ticket: u64, display: isize },
    Confirm { ticket: u64, display: isize, since: Instant, offer: crate::update::RollbackOffer },
    Unavailable(String),
}
impl RollbackView {
    pub fn pending(&self) -> bool { matches!(self, Self::Checking { .. } | Self::Confirm { .. }) }
    pub fn ticket(&self) -> Option<u64> {
        match self {
            Self::Checking { ticket, .. } | Self::Confirm { ticket, .. } => Some(*ticket),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Stage {
    #[default]
    Rest,
    Looking,
    Fetching(f32),
    /// In place; this copy is about to end.
    Ready,
    Failed(String),
    CheckFailed(String),
}
impl Update {
    /// A version newer than this one.
    pub fn newer(&self) -> Option<&Release> {
        if matches!(self.stage, Stage::CheckFailed(_)) { return None; }
        self.release.as_ref().filter(|r| r.version > Version::own())
    }
    pub fn installing(&self) -> bool {
        matches!(self.stage, Stage::Fetching(_) | Stage::Ready)
    }
    /// Manual clicks during an automatic check join its single request.
    pub fn can_begin_check(&mut self, asked: bool) -> bool {
        if self.stage == Stage::Looking {
            self.check_requested |= asked;
            return false;
        }
        !self.installing() && !self.rollback.pending()
    }
    pub fn busy(&self) -> bool {
        self.installing() || self.stage == Stage::Looking || self.rollback.pending()
    }
}

#[test]
fn manual_check_joins_existing_request_without_launching_another() {
    let mut update = Update::default();
    assert!(update.can_begin_check(false));
    update.stage = Stage::Looking;
    assert!(!update.can_begin_check(false));
    assert!(!update.check_requested);
    assert!(!update.can_begin_check(true));
    assert!(update.check_requested);
    assert!(!update.can_begin_check(true));
    update.stage = Stage::Fetching(0.5);
    assert!(!update.can_begin_check(true));
    update.stage = Stage::Rest;
    assert!(update.can_begin_check(true));
}

#[derive(Clone, PartialEq)]
pub struct Code {
    pub id: u64,
    pub digits: String,
    pub from: String,
    pub copied: bool,
    pub until: Instant,
}

impl Code {
    pub fn copyable(&self, id: u64, now: Instant) -> bool { self.id == id && !self.copied && self.until > now }
}
#[test]
fn a_code_click_cannot_copy_a_newer_or_expired_offer() {
    let now = Instant::now();
    let code = Code { id: 2, digits: "synthetic-auth".into(), from: "fixture".into(), copied: false, until: now + Duration::from_secs(1) };
    assert!(!code.copyable(1, now));
    assert!(code.copyable(2, now));
    assert!(!code.copyable(2, code.until));
    assert!(!Code { copied: true, ..code.clone() }.copyable(2, now));
    assert!(!format!("{code:?}").contains("synthetic-auth"));
}
impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Code").field("copied", &self.copied).field("until", &self.until).finish_non_exhaustive()
    }
}

/// A screenshot the pill has on offer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub id: u64,
    pub until: Instant,
    /// Its picture is still on the way there.
    pub away: bool,
}

/// What the pill is showing while closed; the first that applies.
#[derive(Clone, Debug, PartialEq)]
pub enum Pill {
    Resume,
    /// Agents that wait or work, when there is nothing else to tell.
    Agents,
    Volume,
    LockKey(os::keys::LockKind,bool),
    LayoutLanguage(String),
    Toast,
    Shot,
    Code,
    Timer,
    Media,
    Next(smooth_core::calendar_entries::Upcoming),
    Idle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ElevatedInputStatus {
    #[default]
    Idle,
    Asking,
    Ready,
    Declined,
    Stopping,
}

pub struct State {
    pub cfg: Config,
    /// Latest config is visible but a normal atomic write could not finish.
    pub config_save_pending: bool,
    pub elevated_input_status: ElevatedInputStatus,
    pub(crate) ctrl_esc_gate: crate::input_policy::CtrlEscGate,
    pub book:crate::notebook::Book,
    pub discord_speaking:bool,
    pub discord:Option<crate::discord::Voice>,
    pub discord_hover:Option<isize>,
    pub layout_code:String,
    pub layout_hint:smooth_core::idle_poll::LayoutHint,
    pub look: os::util::SystemLook,
    pub pal: Palette,
    /// Taken from the wallpaper.
    pub accent: Color,
    pub previous_palette: Option<smooth_core::palette_code::Transfer>,
    pub settings_file:crate::settings_file::State,
    pub theme_share_revisions: smooth_core::palette_code::Revisions,
    pub diagnostics: crate::diagnostics::Diagnostics,
    pub choosing_project: bool,
    pub advanced_look:bool,
    colour_edits: [Option<ColourEdit>; ColourSetting::ALL.len()],
    pub settings_choice: Option<SettingsChoice>,
    pub status_selected: Option<smooth_core::status_order::Item>,
    pub workspace_observation:Option<smooth_core::workspace_suggestions::Observation>,
    pub workspace_suggestion_dismissed:Option<smooth_core::workspace_suggestions::Dismissed>,
    pub workspace_suggestion_revision:u64,
    pub panel_merge_source: Option<smooth_core::panel_merge::Selection>,
    pub panel_merge_undo: Option<smooth_core::panel_merge::Undo>,
    pub panel_merge_revision:u64,
    pub panel_merge_preview_revision:u64,
    pub settings_scale: Option<u16>,
    /// Centre of the moved settings panel as a fraction of its monitor.
    pub settings_at: Option<(isize, f32, f32)>,
    /// Local time in seconds.
    pub now: i64,
    pub now_utc: i64,
    /// Cache only the explicitly requested regional date, not the clock.
    /// The bounded refresh also picks up changes to Windows' regional format.
    status_short_date: RefCell<Option<(Date, i64, Option<String>)>>,
    /// Current exact Windows observation for an explicit local display option.
    pub(crate) regional_clock_digits: Option<smooth_core::clock_digits::RegionalClockDigits>,
    pub desktop_index: Option<os::desktop_index::Reading>,
    pub user: String,
    /// Only enabled by the real interactive shell, never by demo/off-screen rendering.
    pub current_user_picture: bool,
    pub pin_drag: Option<(String, f32, f32)>,
    pub folder: Option<String>,
    pub naming: Option<(String, bool)>,

    pub apps: Vec<os::apps::App>,
    /// An actual failed or incomplete catalogue read cannot authorize
    /// persisted pin/history repair; positive rows still serve search.
    pub catalog_partial:bool,
    /// A complete native sample independently authorizes native taskbar aliases.
    pub catalog_native_partial:bool,
    /// Deny-only duplicate evidence survives incomplete samples, even if
    /// duplicate rows were filtered out of the visible cold catalogue.
    pub catalog_ambiguous:HashSet<String>,
    pub wins: Vec<os::wins::Win>,
    /// Window → app id.
    pub owner: HashMap<isize, String>,
    pub names: HashMap<String, String>,
    pub active: isize,
    pub attention: HashSet<isize>,
    pub tasks: Vec<Task>,
    pub recent_label_view:smooth_core::recent_labels::Session,
    pub hibernate_offers:smooth_core::hibernate::Offers,
    pub order: Vec<String>,
    pub taskbar_pins: Vec<String>,
    pub native_pin_status: smooth_core::pins::ReadStatus,
    /// A bad refresh cannot erase the last complete native layout.
    pub native_taskbar_loaded: bool,
    pub native_start_status: smooth_core::pins::ReadStatus,
    pub native_start: Option<smooth_core::pins::NativeStart>,
    pub native_start_view: Option<smooth_core::pins::StartLayout>,
    /// The same pins as Windows keeps them: the id and the program.
    pub shortcuts: Vec<(String, String)>,
    /// Ephemeral proof from the same complete Taskband read, not config.
    pub browser_profiles: os::apps::BrowserProfiles,
    pub icons: RefCell<HashMap<String, Option<Rc<Bitmap>>>>,
    pub wanted: RefCell<HashSet<String>>,

    pub music_offset: [usize; 3],
    /// In-memory presentation lease for an actually captured Web track rail.
    pub(crate) music_scroll_extent:Option<crate::ui::MusicScrollExtent>,
    pub spotify: crate::spotify::Snapshot,
    pub spotify_pending: Option<crate::spotify::ActionTicket>,
    /// A mutation's result belongs to the shown view, not a periodic read.
    pub spotify_action_note: Option<String>,
    pub spotify_volume: crate::spotify_volume::Edit,
    pub track: Option<os::media::Track>,
    /// A pending native seek is visual only until a valid release.
    pub(crate) seek_preview: Option<crate::seek_preview::Preview>,
    /// Ephemeral exact selected native media session, never saved.
    pub media_source: u64,
    pub(crate) pill_media_hover:Option<crate::pill_hover::Hover>,
    pub players: Vec<os::media::Player>,
    pub cover: Option<(Arc<Pixels>, Rc<Bitmap>, Option<Color>)>,
    pub levels: [f32; os::audio::BANDS],
    pub sound: os::audio::Sound,
    pub sound_endpoint_menu: Option<os::audio::EndpointKind>,
    pub app_output_menu: Option<String>,
    /// Transient mixer control generation; never persisted.
    pub sound_control_generation: u64,
    pub net: os::net::Net,
    /// None until the first receiver scan (or after its readings expire).
    pub radio_devices: Option<Vec<os::radio_battery::Device>>,
    pub(crate) battery_history: crate::views::device_battery::Memory,
    /// Ephemeral generation for rendered device-pin edits, never persisted.
    pub(crate) battery_edit_generation:u64,
    pub headsetcontrol_status: crate::headsetcontrol::Status,
    pub battery: Option<os::power::Battery>,
    /// Saver observation from the existing system power read, not a battery
    /// percentage or a guessed power-plan/AC state.
    pub power_saver:Option<bool>,
    pub screens: Vec<os::power::Screen>,
    /// Existing worker readbacks, never the individual held slider preview.
    pub(crate) brightness_measured: Vec<os::power::Screen>,
    pub brightness_epoch: u64,
    pub(crate) brightness_group: crate::brightness_group::Session,
    pub mode: Option<os::power::Mode>,
    /// Only a current verified pane snapshot may expose editable choices.
    pub power_choices_ready: bool,
    pub plans: Vec<os::power::Plan>,
    pub in_use: os::privacy::InUse,

    pub stats: os::stats::Stats,
    pub(crate) disk_choice:crate::disk_activity_choice::Session,
    pub gpu: os::gpu::Reading,
    pub gpu_past: smooth_core::gpu::Past,
    pub(crate) gpu_select_revision:u64,
    pub(crate) gpu_select_lease:Option<u64>,
    /// A proved local Settings choice for this process only, never saved.
    pub(crate) gpu_explicit:Option<(smooth_core::gpu::Adapter,smooth_core::gpu_metrics::AdapterId)>,
    pub cpu: VecDeque<f32>,
    pub traffic: VecDeque<(f32, f32)>,
    pub top: Vec<os::stats::Process>,
    pub(crate) top_location_scope:Option<(u64,bool)>,

    pub reminders:Vec<(i64,String)>,
    pub notes: Vec<os::notify::Note>,
    pub notes_denied: bool,
    pub notes_lease: Option<u64>,
    pub toast: Option<Toast>,
    /// The threads of T3 Code, once they are known.
    pub agents: Option<Vec<Agent>>,
    pub code: Option<Code>,
    pub shot: Option<Shot>,
    pub volume_until: Option<Instant>,
    pub lock_key_hint: Option<(os::keys::LockHintEvent,Instant)>,
    pub tray: Vec<os::tray::Icon>,
    pub tray_paths:Vec<String>,
    pub tray_keys: smooth_core::tray_keys::Keys,
    pub tray_access_generation: u64,

    pub weather: Option<Weather>,
    pub weather_detail: smooth_core::feeds::ForecastDetail,
    pub towns: TownSearch,
    pub calendar_busy:bool,
    agenda_edit_generation:u64,
    pub cleared_calendar:Vec<smooth_core::calendar_reminders::NoticeKey>,
    pub calendar_notices: Vec<smooth_core::calendar_reminders::Notice>,
    pub calendar_sources:Vec<Option<smooth_core::calendar_sync::CopyKind>>,
    pub events: Vec<Event>,
    pub local_calendar: crate::calendar_file::Preview,
    pub hidden_events: Vec<HiddenEvent>,
    pub own: Vec<OwnEvent>,
    pub todos: Vec<Todo>,
    pub stash: Stash,
    pub screen: ScreenTime,
    pub accounts: Vec<Plan>,
    pub found: crate::jobs::Found,
    pub github: Vec<(Date, u8, u32)>,
    pub resume:crate::resume::Session,
    pub tour:bool,
    pub update: Update,
    pub wallpaper: Option<Rc<Bitmap>>,
    pub wallpapers: Vec<String>,
    pub recent: Vec<(String, String)>,
    pub timer: Option<Timer>,
    /// Process-local only, never persisted to the old timer JSON.
    pub timer_revision:u64,

    // The interface itself.
    pub tab: Tab,
    pub day: Date,
    pub month: bool,
    pub center_page: usize,
    pub agenda_page: usize,
    pub drafts: BTreeMap<Field, TextBox>,
    pub field: Option<Field>,
    pub browsing: bool,
    pub rank: Rank,
    pub opens: HashMap<String, u64>,
    pub results: Vec<Hit>,
    /// Changes on a new query/rank/browsing session, not async reorder.
    pub search_generation: u64,
    /// What the list of copied things shows, and which part of them.
    pub clips: Vec<u64>,
    pub(crate) clip_qr: Option<crate::clips::QrPreview>,
    pub(crate) clip_ocr: smooth_core::image_ocr::Session,
    pub sort: Sort,
    /// Which of them, in search or the clipboard list.
    pub selected: usize,
    pub screen_day: i64,
    pub wifi_ask: Option<WifiPrompt>,
    pub wifi_prompt_serial: u64,
    pub switch: Vec<isize>,
    /// Independent Alt+Tab selection; no-selection is valid while the gesture stays open.
    pub switch_selected: usize,
    pub monitor: isize,
    /// The main one of the screens with a bar.
    pub main: isize,
    pub(crate) display_profiles: smooth_core::display_profiles::Topology,
    /// Ephemeral exact side admission per composed monitor. Requested Mount
    /// stays in config; an unfit side keeps the old horizontal layout.
    pub(crate) side_layouts:BTreeMap<isize,crate::layout::SideLayout>,
    pub(crate) side_layout_revision:u64,
    pub claude_ready: bool,
    pub autostart: bool,
}

pub(crate) fn unresolved_window(id: &str) -> bool { id.starts_with("smooth:unresolved-window:") }

fn cached_native_start(bar: &smooth_core::config::Bar) -> Option<smooth_core::pins::StartLayout> {
    if bar.start_protect_legacy && bar.start_native_seen.is_none() { return None; }
    let seen = bar.start_native_seen.as_deref()?;
    Some(smooth_core::pins::observed_start_layout(seen,
        bar.start_native_folders_seen.as_ref().unwrap_or(&bar.folders),
        &bar.start_local_added, &bar.start_local_hidden))
}

impl State {
    pub(crate) fn disk_activity_enabled(&self)->bool{
        self.cfg.bar.order.contains(&Island::Disk)&&self.cfg.bar.disk==smooth_core::config::DiskShows::Activity
    }
    pub(crate) fn disk_activity_rows(&self)->impl Iterator<Item=os::stats::ActivityVolume>+'_ {
        self.stats.disks.iter().filter_map(|d|d.activity_identity.filter(|id|id.letter()==d.letter&&d.busy.is_some_and(|v|v.is_finite()&&(0.0..=1.0).contains(&v))))
    }
    pub(crate) fn disk_activity_edit(&self,monitor:isize,pick:crate::disk_activity_choice::Pick)->Option<crate::disk_activity_choice::Edit>{
        if !self.disk_activity_enabled()||self.display_profiles.pending()||self.display_profiles.key(monitor).is_none(){return None;}
        self.disk_choice.bind(monitor,pick,self.disk_activity_rows())
    }
    pub(crate) fn disk_activity_edit_current(&self,edit:crate::disk_activity_choice::Edit)->bool{
        self.disk_activity_edit(edit.monitor,edit.pick)==Some(edit)
    }
    pub(crate) fn disk_activity_selected(&self)->Option<os::stats::ActivityVolume>{
        if !self.disk_activity_enabled(){return None;}
        match self.disk_choice.selected(){crate::disk_activity_choice::Pick::First=>None,crate::disk_activity_choice::Pick::Volume(target)=>Some(target)}
    }
    pub(crate) fn disk_bar_sample(&self)->Option<&os::stats::Disk>{
        if self.disk_activity_selected().is_none(){return self.stats.disks.first();}
        let target=self.disk_choice.visible_volume(self.disk_activity_rows())?;
        self.stats.disks.iter().find(|d|d.activity_identity==Some(target)&&d.letter==target.letter()
            &&d.busy.is_some_and(|v|v.is_finite()&&(0.0..=1.0).contains(&v)))
    }
    pub(crate) fn group_brightness_target(&self,monitor:isize)->Option<crate::brightness_group::Target>{
        if !self.cfg.general.group_brightness||self.display_profiles.pending(){return None;}
        let visible=self.display_profiles.entries().iter().map(|(id,_)|self.display_profiles.key(*id).map(|name|(*id,name.to_owned()))).collect::<Option<Vec<_>>>()?;
        self.brightness_group.target(monitor,visible,self.brightness_epoch,&self.brightness_measured)
    }
    pub(crate) fn group_brightness_apply_current(&self,apply:&crate::brightness_group::Apply)->bool{
        self.group_brightness_target(apply.target.monitor).is_some_and(|target|self.brightness_group.apply_current(&target,apply))
    }
    pub fn pause_wave_for_saver(&self)->bool{
        smooth_core::saver_decoration::pause_wave(self.cfg.general.pause_wave_on_saver,self.power_saver)
    }
    pub fn retire_timer_actions(&mut self){self.timer_revision=self.timer_revision.wrapping_add(1);}
    pub fn timer_preset(&self,minutes:u16,menu:bool)->Option<smooth_core::timer_presets::Start>{
        smooth_core::timer_presets::Start::bind(&self.cfg.home.timer_presets,self.cfg.home.timer,self.timer.is_some(),self.timer_revision,minutes,menu)
    }
    pub fn timer_preset_current(&self,target:smooth_core::timer_presets::Start)->bool{
        self.timer_preset(target.minutes,target.menu)==Some(target)
    }
    pub fn timer_preset_menu_current(&self,revision:u64)->bool{
        let values=&self.cfg.home.timer_presets;
        self.cfg.home.timer&&self.timer.is_none()&&self.timer_revision==revision&&smooth_core::timer_presets::valid(values)&&smooth_core::timer_presets::uses_menu(values)
    }
    pub fn timer_extension(&self,now:Instant)->Option<TimerExtension>{
        self.timer.as_ref()?.extension(self.timer_revision,now)
    }
    pub(crate) fn retire_gpu_select(&mut self){self.gpu_select_revision=self.gpu_select_revision.saturating_add(1);}
    pub(crate) fn gpu_select(&self,monitor:isize,pick:smooth_core::gpu::Pick)->Option<smooth_core::gpu::Select>{
        if !self.cfg.bar.order.contains(&Island::Gpu)||self.display_profiles.pending()||self.display_profiles.key(monitor).is_none(){return None;}
        smooth_core::gpu::Select::bind(self.gpu_select_revision,monitor,self.gpu_select_lease,self.cfg.bar.gpu,pick,self.gpu.cards.iter().map(|c|(c.id,c.key)))
    }
    pub(crate) fn gpu_select_current(&self,edit:smooth_core::gpu::Select)->bool{
        self.gpu_select(edit.monitor,edit.pick)==Some(edit)
    }
    pub(crate) fn gpu_explicit_id(&self)->Option<smooth_core::gpu_metrics::AdapterId>{
        self.gpu_explicit.filter(|(key,_)|self.cfg.bar.gpu==smooth_core::gpu::Selection::Card(*key)).map(|(_,id)|id)
    }
    pub fn gpu_top_reset(&mut self) {
        self.retire_gpu_select();
        self.gpu=Default::default();
        self.gpu_past=Default::default();
    }

    pub(crate) fn retire_battery_edits(&mut self){
        self.battery_edit_generation=self.battery_edit_generation.saturating_add(1);
    }
    pub fn bar_colour_default(&self) -> Color {
        use smooth_core::color::rgb;
        if self.pal.dark { Color::BLACK } else { rgb(0xe8eaf3) }
    }
    pub fn bar_colour(&self) -> Color {
        Color::parse(&self.cfg.bar.background).unwrap_or_else(|| self.bar_colour_default())
    }
    pub fn island_palette(&self) -> Palette {
        let custom=Color::parse(&self.cfg.bar.panel_color);
        if !self.cfg.bar.flat_bar && custom.is_none() {return self.pal;}
        let base=custom.unwrap_or_else(||self.bar_colour());
        let dark = base.contrast(Color::WHITE) >= base.contrast(Color::BLACK);
        let mut p = Palette::new(dark, self.pal.accent, self.cfg.look.tint);
        p.solid = base;
        p.tint = (base, base);
        p
    }
    pub fn new(cfg: Config, look: os::util::SystemLook) -> State {
        let accent = smooth_core::color::rgb(0x7aa2f7);
        let now_utc=os::util::now();
        let now=os::util::to_local(now_utc);
        let native_start_view = cached_native_start(&cfg.bar);
        State {
            book:Default::default(),discord_speaking:false,discord:None,discord_hover:None,
            layout_code:os::util::layout_code(),
            layout_hint:Default::default(),
            pal: Palette::new(true, accent, cfg.look.tint),
            cfg,
            config_save_pending:false,
            elevated_input_status: ElevatedInputStatus::Idle,
            ctrl_esc_gate: Default::default(),
            look,
            accent,
            previous_palette: None,
            settings_file:Default::default(),
            theme_share_revisions: Default::default(),
            diagnostics: Default::default(),
            choosing_project: false,
            advanced_look:false,
            colour_edits: Default::default(),
            settings_choice: None,
            status_selected: None,
            workspace_observation:None,
            workspace_suggestion_dismissed:None,
            workspace_suggestion_revision:1,
            panel_merge_source:None,
            panel_merge_undo:None,
            panel_merge_revision:1,
            panel_merge_preview_revision:1,
            settings_scale: None,
            settings_at: None,
            now,
            now_utc,
            status_short_date: Default::default(),
            regional_clock_digits: None,
            desktop_index: None,
            user: String::new(),
            current_user_picture: false,
            pin_drag: None,
            folder: None,
            naming: None,
            apps: vec![],
            catalog_partial:false,
            catalog_native_partial:false,
            catalog_ambiguous:HashSet::new(),
            wins: vec![],
            owner: Default::default(),
            names: Default::default(),
            active: 0,
            attention: Default::default(),
            agents: None,
            tasks: vec![],
            recent_label_view:Default::default(),
            hibernate_offers:Default::default(),
            order: vec![],
            taskbar_pins: vec![],
            native_pin_status: Default::default(),
            native_taskbar_loaded: false,
            native_start_status: Default::default(),
            native_start: None,
            native_start_view,
            shortcuts: vec![],
            browser_profiles: os::apps::BrowserProfiles::default(),
            icons: Default::default(),
            wanted: Default::default(),
            music_offset: [0; 3],music_scroll_extent:None,
            spotify: Default::default(),
            spotify_pending:None,spotify_action_note:None,
            spotify_volume: Default::default(),
            track: None,
            seek_preview: None,
            media_source: 0,
            pill_media_hover:None,
            players: vec![],
            cover: None,
            levels: Default::default(),
            sound: Default::default(),
            sound_endpoint_menu: None,
            app_output_menu: None,
            sound_control_generation: 1,
            net: Default::default(),
            radio_devices: None,
            battery_history: Default::default(),
            battery_edit_generation:1,
            headsetcontrol_status: Default::default(),
            battery: None,
            power_saver:None,
            screens: vec![],
            brightness_measured: vec![],
            brightness_epoch: 0,
            brightness_group: Default::default(),
            mode: None,
            power_choices_ready: false,
            plans: vec![],
            in_use: Default::default(),
            stats: Default::default(),
            disk_choice: Default::default(),
            gpu: Default::default(),
            gpu_past: Default::default(),
            gpu_select_revision:1,
            gpu_select_lease:None,
            gpu_explicit:None,
            cpu: Default::default(),
            traffic: Default::default(),
            top: vec![],
            top_location_scope:None,
            reminders:vec![],
            notes: vec![],
            notes_denied: false,
            notes_lease: None,
            toast: None,
            code: None,
            shot: None,
            volume_until: None,
            lock_key_hint: None,
            tray: vec![],
            tray_paths:vec![],
            tray_keys: Default::default(),
            tray_access_generation: 1,
            weather: None,
            weather_detail: Default::default(),
            towns: Default::default(),
            events: vec![],
            local_calendar: Default::default(),
            calendar_busy:false,calendar_sources:vec![],cleared_calendar:vec![],calendar_notices:vec![],
            agenda_edit_generation:1,
            hidden_events: vec![],
            own: vec![],
            todos: vec![],
            stash: Default::default(),
            screen: Default::default(),
            accounts: vec![],
            found: Default::default(),
            github: vec![],
            resume:Default::default(),
            tour:false,
            update: Update::default(),
            wallpaper: None,
            wallpapers: vec![],
            recent: vec![],
            timer: None,
            timer_revision:0,
            tab: Tab::Stash,
            day: Date::of(now),
            month: false,
            center_page: 0,
            agenda_page: 0,
            drafts: Default::default(),
            field: None,
            browsing: false,
            rank: Rank::Relevant,
            opens: HashMap::new(),
            results: vec![],
            search_generation: 0,
            clips: vec![],
            clip_qr: None,
            clip_ocr: Default::default(),
            sort: Sort::All,
            selected: 0,
            screen_day: 0,
            wifi_ask: None,
            wifi_prompt_serial: 0,
            switch: vec![],
            switch_selected: crate::switch_session::NO_SELECTION,
            monitor: 0,
            main: 0,
            display_profiles: Default::default(),
            side_layouts:Default::default(),
            side_layout_revision:0,
            claude_ready: false,
            autostart: false,
        }
    }
    pub fn today(&self) -> Date {
        Date::of(self.now)
    }
    pub fn h24(&self) -> bool {
        use smooth_core::config::Clock;
        match self.cfg.general.clock {
            Clock::Auto => self.look.h24,
            Clock::H24 => true,
            Clock::H12 => false,
        }
    }
    pub fn clock(&self, minutes: i64) -> String {
        smooth_core::date::clock(minutes, self.h24())
    }
    pub fn begin_wifi_prompt(&mut self,adapter:u64,ssid:String)->Option<WifiPrompt>{
        let serial=self.wifi_prompt_serial.checked_add(1)?;
        let prompt=WifiPrompt{ssid,adapter,serial};
        if !prompt.matches(&self.net){return None;}
        self.wifi_prompt_serial=serial;self.wifi_ask=Some(prompt.clone());Some(prompt)
    }
    pub fn wifi_prompt_current(&self,prompt:&WifiPrompt)->bool{self.wifi_ask.as_ref()==Some(prompt)&&prompt.matches(&self.net)}
    pub fn invalidate_tray_access(&mut self) {self.tray_access_generation=self.tray_access_generation.wrapping_add(1);}
    pub fn field_for_action(&self,act:&Act)->Option<Field>{
        match act{
            Act::Field(f) if *f!=Field::WifiPassword=>Some(*f),
            Act::WifiPasswordField(prompt) if self.wifi_prompt_current(prompt)=>Some(Field::WifiPassword),
            _=>None,
        }
    }
    /// Only the live clock uses the seconds preference; event times use clock().
    pub fn current_clock(&self) -> String {
        smooth_core::date::wall_clock(self.now, self.h24(), self.cfg.general.clock_seconds)
    }
    pub(crate) fn bar_digits(&self)->Option<smooth_core::clock_digits::RegionalClockDigits>{
        if !self.cfg.general.regional_clock_digits{return None;}
        let language=self.cfg.general.language.resolve(self.look.language);
        self.regional_clock_digits.filter(|set|set.matches(language))
    }
    pub(crate) fn bar_number_text(&self,text:String)->String{
        if let Some(set)=self.bar_digits(){set.show(&text)}else{text}
    }
    pub(crate) fn bar_clock(&self)->String{self.bar_number_text(self.current_clock())}
    pub fn status_date(&self) -> String {
        let day = self.today();
        let date=smooth_core::date::status_date(day, self.cfg.general.status_date, || {
            let mut cache = self.status_short_date.borrow_mut();
            if let Some((cached_day, at, value)) = cache.as_ref() {
                // The sample is stable throughout measurement and painting.
                if *cached_day == day && self.now_utc.checked_sub(*at).is_some_and(|age| (0..30).contains(&age)) {
                    return value.clone();
                }
            }
            let value = os::util::system_short_date(day);
            *cache = Some((day, self.now_utc, value.clone()));
            value
        });
        self.bar_number_text(date)
    }
    pub fn invalidate_status_date(&self) -> bool {
        use smooth_core::config::DateShows;
        self.status_short_date.borrow_mut().take();
        matches!(self.cfg.general.status_date, DateShows::Windows | DateShows::Full)
    }
    pub fn retire_workspace_suggestion_edits(&mut self){
        self.workspace_suggestion_revision=self.workspace_suggestion_revision.saturating_add(1);
    }
    pub fn observe_workspace_topology(&mut self,next:Option<smooth_core::workspace_suggestions::Observation>)->bool {
        if self.workspace_observation==next{return false;}
        if let Some(obs)=next.as_ref(){
            if self.workspace_suggestion_dismissed.as_ref().is_some_and(|d|!d.same_observation(obs)){self.workspace_suggestion_dismissed=None;}
        }
        // Unknown/partial observations freeze suggestions and retire old
        // UI actions, but cannot undo the user's manual dismissal.
        self.workspace_observation=next;
        self.retire_workspace_suggestion_edits();true
    }
    /// Manual profile selection/undo wins until the native topology changes
    /// or the user deliberately binds/enables the feature again.
    pub fn dismiss_current_workspace_suggestion(&mut self){
        use smooth_core::workspace_suggestions::Dismissed;
        if let Some(obs)=&self.workspace_observation{if let Some(rule)=self.cfg.workspace_suggestions.matched(obs){
            self.workspace_suggestion_dismissed=Some(Dismissed::current(obs,rule));
        }}
        self.retire_workspace_suggestion_edits();
    }
    pub fn retire_panel_merge(&mut self){
        self.panel_merge_revision=self.panel_merge_revision.saturating_add(1);
        self.clear_panel_merge_source();
        self.panel_merge_undo=None;
    }
    pub fn clear_panel_merge_source(&mut self){
        self.panel_merge_preview_revision=self.panel_merge_preview_revision.saturating_add(1);
        self.panel_merge_source=None;
    }
    pub fn select_panel_merge_source(&mut self,id:u16){
        self.clear_panel_merge_source();
        self.panel_merge_source=smooth_core::panel_merge::Selection::bind(&self.cfg.bar,id,self.panel_merge_preview_revision);
    }
    pub(crate) fn clear_colour_edit(&mut self, key: ColourSetting) {
        self.colour_edits[key as usize] = None;
    }
    pub(crate) fn clear_colour_edits(&mut self) {
        self.colour_edits = Default::default();
    }
    /// A theme/import/workspace may change the glass colour without reopening
    /// Settings. Never let a passive exact-colour field write the old value back.
    pub(crate) fn reconcile_glass_colour_draft(&mut self, before: &str) -> bool {
        let now = &self.cfg.look.background;
        if now == before { return false; }
        let Some(draft) = self.drafts.get_mut(&Field::Background) else { return false; };
        // Do not discard text or composition in a live, genuinely modified editor.
        if self.field == Some(Field::Background) && (draft.text != before || draft.preedit.is_some()) {
            return false;
        }
        if draft.text == *now && draft.preedit.is_none() { return false; }
        draft.set(now);
        true
    }
    pub(crate) fn retain_current_colour_edits(&mut self) {
        // Retire changed RGB values at each settings transaction, even if a
        // later transaction changes the value back to the same hex.
        for key in ColourSetting::ALL {
            let edit = &mut self.colour_edits[key as usize];
            if edit.as_ref().is_some_and(|e| key.stored(&self.cfg) != e.hex) {
                *edit = None;
            }
        }
    }

    pub fn retire_theme_share(&mut self) {
        self.settings_file.retire_view();
        self.theme_share_revisions.retire_all();
        self.previous_palette=None;
    }
    pub fn theme_share_changed(&mut self, previous:&Config) {
        if previous!=&self.cfg{self.settings_file.configuration_changed();}
        if previous.bar.displays!=self.cfg.bar.displays||previous.bar.all_screens!=self.cfg.bar.all_screens
            ||previous.previous_workspace!=self.cfg.previous_workspace {
            self.retire_theme_share();
        } else {
            self.theme_share_revisions.changed(previous,&self.cfg);
            if self.previous_palette.as_ref().is_some_and(|undo|!undo.current(&self.cfg,self.theme_share_revisions.get(undo.full()))) {
                self.previous_palette=None;
            }
        }
    }
    pub fn draft(&self, f: Field) -> &str {
        self.drafts.get(&f).map_or("", |t| t.text.as_str())
    }
    /// Which of the listed clips to begin with: the one copied last. Those kept for good stand above
    /// it. In a search the best is always the first.
    pub fn newest(&self) -> usize {
        let kept = |id: &u64| self.stash.get(*id).is_some_and(|i| i.pinned);
        self.clips.iter().position(|id| !kept(id)).filter(|_| self.draft(Field::Clips).trim().is_empty()).unwrap_or(0)
    }
    /// The picture for an app or file, or nothing yet; a missing one is asked for.
    pub fn icon(&self, key: &str) -> Option<Rc<Bitmap>> {
        if !self.face_authorized(key) || unresolved_window(key) { return None; }
        // Use the ordinary local browser icon, not an arbitrary .lnk icon
        // reference which could be remote. Profile IDs stay distinct in UI.
        let browser_key;
        let key = if self.browser_profiles.claimed(key) {
            match self.browser_launch(key) {
                os::apps::ProfileLaunch::Ready(p) => {
                    browser_key = format!("{}{}", crate::icons::BROWSER, p.executable());
                    browser_key.as_str()
                },
                _ => return None,
            }
        } else { key };
        let icons = self.icons.borrow();
        match icons.get(key) {
            Some(i) => i.clone(),
            None => {
                self.wanted.borrow_mut().insert(key.to_string());
                None
            }
        }
    }
    /// The existing custom-aware bar/Start/search paths keep the selected
    /// setting, but show the same exact app's own icon while it is missing.
    pub(crate) fn app_icon(&self,id:&str)->Option<Rc<Bitmap>>{
        let chosen=self.cfg.bar.icons.get(id).map(String::as_str);
        if chosen.is_some()&&(unresolved_window(id)||!self.catalog_id_unambiguous(id)){return None;}
        crate::icons::app_icon_with_choice(id,chosen,|key|self.icon(key))
    }
    /// The app behind a notification. Some programs send theirs under a name of their own.
    /// Keep the original Windows identity for permission checks and dismissal.
    /// Redact before requesting an avatar, presenting an accessible label or detecting codes.
    pub fn display_note<'a>(&self,n:&'a os::notify::Note)->std::borrow::Cow<'a,os::notify::Note>{
        if self.cfg.alerts.mask_codes && smooth_core::codes::find(&format!("{}\n{}",n.title,n.body)).is_some(){
            let mut shown=n.clone();
            shown.title=n.app.clone();
            shown.body="******".into();
            return std::borrow::Cow::Owned(shown);
        }
        std::borrow::Cow::Borrowed(n)
    }
    pub fn present_note(&self, n:&mut os::notify::Note)->bool {
        use smooth_core::messenger::{mode,Preview};
        let Some((app,preview))=mode(&self.cfg.alerts.messengers,&n.aumid,&n.app) else{return true;};
        if preview!=Preview::Message {
            n.title=app.into();
            n.body=smooth_core::i18n::tr("New activity").into();
            n.face=None;
            n.link=None;
        }
        preview!=Preview::Off
    }
    /// A canonical messenger name is presentation only. Keep the original
    /// Windows app name and AUMID for existing sender resolution.
    pub fn note_label<'a>(&self, n: &'a os::notify::Note) -> &'a str {
        smooth_core::messenger::identify(&n.aumid, &n.app).map_or(n.app.as_str(), |app| app)
    }
    pub fn sender(&self, n: &os::notify::Note) -> String {
        let (id, name) = (&n.aumid, &n.app);
        let under = |a: &str| id.strip_prefix(a).is_some_and(|r| r.starts_with('.'));
        let app = self.apps.iter().find(|a| a.id == *id).or_else(|| self.apps.iter().filter(|a| under(&a.id)).max_by_key(|a| a.id.len()));
        app.or_else(|| self.apps.iter().find(|a| !name.is_empty() && a.name == *name)).map_or(id, |a| &a.id).clone()
    }
    /// Notification and agent buttons represent a destination, not a taskbar toggle.
    /// Include windows hidden from the bar, and prefer the active matching window.
    pub fn focus_app_window(&self, id: &str) -> Option<isize> {
        if id.is_empty() {
            return None;
        }
        self.wins.iter()
            .filter(|w| {
                if self.known_browser_profile(id) { return self.browser_window_live(id, w); }
                self.owner.get(&w.hwnd).is_some_and(|a| a.eq_ignore_ascii_case(id)) || w.aumid.eq_ignore_ascii_case(id) || w.exe.eq_ignore_ascii_case(id)
            })
            .min_by_key(|w| (w.hwnd != self.active, w.minimized))
            .map(|w| w.hwnd)
    }

    pub fn app_name(&self, id: &str) -> String {
        if unresolved_window(id) {
            if let Some(w) = self.wins.iter().find(|w| self.owner.get(&w.hwnd).is_some_and(|owner| owner == id)) { return w.title.clone(); }
            // A retiring pane can still hold an old neutral task key. Its
            // accessible label is not an executable name or a raw HWND/PID.
            return smooth_core::i18n::tr("Open window").into();
        }
        if let Some(p) = self.browser_profiles.display(id) {
            return format!("{} ({})", os::util::file_stem(p.shortcut()), p.label());
        }
        if let Some(a) = self.app(id) {
            return a.name.clone();
        }
        self.names.get(id).cloned().unwrap_or_else(|| os::util::file_stem(id))
    }
    pub fn known_browser_profile(&self, id: &str) -> bool {
        self.browser_profiles.claimed(id) || self.apps.iter().any(|a| a.id.eq_ignore_ascii_case(id) && a.browser_profile_hint())
    }
    pub fn browser_drag_blocked(&self, w: &os::wins::Win) -> bool {
        if self.known_browser_profile(&w.aumid) { return true; }
        if !os::apps::profile_browser_executable(&w.exe) { return false; }
        match os::wins::exact_window_identity(w.hwnd, w.pid) {
            Some((id, _)) => self.known_browser_profile(&id),
            None => self.browser_profiles.has_browser_executable(&w.exe),
        }
    }
    pub fn browser_launch(&self, id: &str) -> os::apps::ProfileLaunch<'_> {
        use os::apps::ProfileLaunch;
        if unresolved_window(id) { return ProfileLaunch::Blocked; }
        match self.browser_profiles.launch_for(id, self.native_pin_status, &self.apps) {
            ProfileLaunch::NotProfile if self.apps.iter().any(|a| a.id.eq_ignore_ascii_case(id) && a.browser_profile_hint()) => ProfileLaunch::Blocked,
            ProfileLaunch::NotProfile if !id.contains(":\\") && !id.starts_with("steam:")
                && !self.apps.iter().any(|a| a.id.eq_ignore_ascii_case(id))
                && (self.pins().iter().any(|p| p.eq_ignore_ascii_case(id))
                    || self.start_layout().pins.iter().any(|p| p.eq_ignore_ascii_case(id)))
                && !self.shortcuts.iter().any(|(p, target)| p.eq_ignore_ascii_case(id) && !target.is_empty()) => ProfileLaunch::Blocked,
            other => other,
        }
    }
    /// A profile action never uses the ordinary executable/owner heuristic.
    pub fn browser_window_live(&self, id: &str, w: &os::wins::Win) -> bool {
        let os::apps::ProfileLaunch::Ready(proof) = self.browser_launch(id) else { return false; };
        proof.matches_window(&w.aumid, &w.exe)
            && os::wins::exact_window_identity(w.hwnd, w.pid).is_some_and(|(a, e)| proof.matches_window(&a, &e))
    }
    pub fn browser_window_owner(&self, w: &os::wins::Win) -> Option<String> {
        if !self.browser_profiles.claimed(&w.aumid) || !self.browser_window_live(&w.aumid, w) { return None; }
        let proof = self.browser_profiles.window_for(&w.aumid, &w.exe, self.native_pin_status, &self.apps)?;
        Some(self.effective_pins().into_iter().find(|p| p.eq_ignore_ascii_case(proof.id())).unwrap_or_else(|| proof.id().into()))
    }
    pub fn profile_end_task_blocked(&self, id: &str) -> bool {
        unresolved_window(id) || self.known_browser_profile(id) || self.wins.iter().any(|w|
            self.owner.get(&w.hwnd).is_some_and(|a| a.eq_ignore_ascii_case(id))
                && self.wins.iter().any(|other| other.pid == w.pid && self.known_browser_profile(&other.aumid)))
    }
    pub(crate) fn hibernate_target(&self,scope:smooth_core::hibernate::Scope)->Option<smooth_core::hibernate::Target>{
        if self.cfg.general.hibernate_menu{self.hibernate_offers.target(scope)}else{None}
    }
    pub fn app(&self, id: &str) -> Option<&os::apps::App> {
        self.apps.iter().find(|a| a.id == id)
    }
    /// Repeated raw launcher IDs may describe different commands. Keep
    /// presentation rows intact, but never let first-match pick an action.
    pub fn observe_catalog_authority(&mut self,observed:HashSet<String>,partial:bool,native_complete:bool){
        if partial{self.catalog_ambiguous.extend(observed);}
        else{self.catalog_ambiguous=observed;}
        // Even a complete list may contain conflicting raw launchers.
        // Never rewrite a saved pin or alias to an ambiguous action ID.
        let conflict=!self.catalog_ambiguous.is_empty();
        self.catalog_partial=partial||conflict;
        self.catalog_native_partial=!native_complete||conflict;
    }
    pub fn catalog_id_unambiguous(&self,id:&str)->bool{
        !self.catalog_ambiguous.contains(&id.to_ascii_lowercase()) &&
            self.apps.iter().filter(|a|a.id.eq_ignore_ascii_case(id)).take(2).count()<=1
    }
    pub fn app_action(&self,id:&str)->Option<&os::apps::App>{
        self.catalog_id_unambiguous(id).then(||self.app(id)).flatten()
    }
    /// Never collapse different windows under a conflict-bearing launcher
    /// identity (including a raw AUMID omitted from a partial catalogue).
    /// The existing neutral running-only item still supports window actions.
    pub fn catalog_window_owner(&self,hwnd:isize,aumid:&str,owner:String)->String{
        if !self.catalog_id_unambiguous(aumid)||!self.catalog_id_unambiguous(&owner){
            format!("smooth:unresolved-window:{hwnd}")
        }else{owner}
    }
    pub fn pins(&self) -> &[String] {
        if self.cfg.bar.native_taskbar_pins && self.native_taskbar_loaded {
            &self.taskbar_pins
        } else {
            self.cfg.bar.pins.as_deref().unwrap_or_default()
        }
    }
    /// Legacy projection is only a custom Smooth bar option. A native taskbar never receives
    /// Start pins (nor the installed catalog), even while waiting for a refreshed snapshot.
    pub fn effective_pins(&self) -> Vec<String> {
        let known: Vec<_> = self.apps.iter().map(|a| a.id.as_str()).collect();
        smooth_core::pins::project(self.pins(), self.cfg.bar.start_pins.as_deref(), &known,
            !self.cfg.bar.native_taskbar_pins && !self.cfg.bar.native_start_pins && self.cfg.bar.follow_start_pins)
            .into_iter().filter(|id| !unresolved_window(id)).collect()
    }
    /// Ordinary user dock pin/unpin. This is a config transaction, not an
    /// Explorer or Start write. Native following only restores/excludes a
    /// currently imported pin and preserves the independent custom fallback.
    pub fn change_dock_pin(&self, cfg: &mut Config, id: &str, on: bool) -> bool {
        if on && unresolved_window(id) { return false; }
        if cfg.bar.native_taskbar_pins {
            if !self.pins().iter().any(|p| p.eq_ignore_ascii_case(id)) { return false; }
            if on { cfg.bar.allow_dock_pin(id); }
            else { cfg.bar.exclude_dock_pin(id.into()); }
        } else {
            let mut pins = self.pins().to_vec();
            if on {
                if !pins.iter().any(|p| p.eq_ignore_ascii_case(id)) { pins.push(id.into()); }
                cfg.bar.allow_dock_pin(id);
            } else {
                pins.retain(|p| !p.eq_ignore_ascii_case(id));
                if self.following_start_pin(id) { cfg.bar.exclude_dock_pin(id.into()); }
            }
            cfg.bar.pins = Some(pins);
        }
        true
    }

    /// Only imported pins have local exclusions; independent custom pins are
    /// preserved even if an old native/projection override has the same ID.
    pub fn dock_pin_excluded(&self, id: &str) -> bool {
        self.cfg.bar.dock_pin_excluded(id) && (self.cfg.bar.native_taskbar_pins
            || self.following_start_pin(id) && !self.pins().iter().any(|p| p.eq_ignore_ascii_case(id)))
    }
    pub fn active_dock_unpins(&self) -> Vec<String> {
        self.cfg.bar.dock_unpinned.iter().filter(|id| self.dock_pin_excluded(id)).cloned().collect()
    }
    pub fn following_start_pin(&self, id: &str) -> bool {
        !self.cfg.bar.native_taskbar_pins && !self.cfg.bar.native_start_pins && self.cfg.bar.follow_start_pins
            && self.cfg.bar.start_pins.as_ref().is_some_and(|pins| pins.iter().any(|pin| pin.eq_ignore_ascii_case(id)))
            && self.apps.iter().any(|app| app.id.eq_ignore_ascii_case(id))
    }
    pub fn uses_native_start(&self) -> bool {
        self.cfg.bar.native_start_pins && self.native_start_view.is_some()
    }
    pub fn start_layout(&self) -> smooth_core::pins::StartLayout {
        if self.cfg.bar.native_start_pins {
            if let Some(layout) = &self.native_start_view { return layout.clone(); }
        }
        smooth_core::pins::StartLayout {
            pins: self.cfg.bar.start_pins.clone().unwrap_or_default(),
            folders: self.cfg.bar.folders.clone(),
        }
    }
    /// A cold start can receive the export before the installed catalogue.
    /// Until then actions on cached tiles must use their saved exact identities.
    pub fn using_cached_start(&self) -> bool {
        self.catalog_partial || self.native_start.is_none() || self.apps.is_empty() && self.cfg.bar.start_native_seen.is_some()
    }
    pub fn local_start_folders(&self) -> bool {
        !self.uses_native_start() || if self.using_cached_start() {
            self.cfg.bar.start_native_folders_seen.is_none()
        } else {
            self.native_start.as_ref().is_none_or(|s| s.folders.is_none())
        }
    }
    /// All exact aliases of a visible native pin, so local folder moves do not leave
    /// another copy behind under the original .lnk identifier.
    pub fn start_aliases(&self, id: &str) -> Vec<String> {
        if let Some(source) = self.native_start.as_ref().filter(|_| !self.using_cached_start()) {
            let apps: Vec<_> = self.apps.iter().map(|a| a.pin_identity()).collect();
            if let Some(record) = smooth_core::pins::NativePinObservation::for_edit(&source.observations(&apps), id) {
                return record.edit_aliases();
            }
        }
        if let Some(record) = self.cfg.bar.start_native_seen.as_ref().and_then(|seen| smooth_core::pins::NativePinObservation::for_edit(seen, id)) {
            return record.edit_aliases();
        }
        vec![id.to_owned()]
    }
    pub fn native_start_pin_key(&self, id: &str) -> Option<String> {
        if let Some(source) = self.native_start.as_ref().filter(|_| !self.using_cached_start()) {
            let apps: Vec<_> = self.apps.iter().map(|a| a.pin_identity()).collect();
            if let Some(record) = smooth_core::pins::NativePinObservation::for_edit(&source.observations(&apps), id) {
                return Some(record.raw.clone());
            }
            // A complete fresh snapshot can prove the pin is not currently native.
            if self.native_start_status == smooth_core::pins::ReadStatus::Read { return None; }
        }
        self.cfg.bar.start_native_seen.as_ref()
            .and_then(|seen| smooth_core::pins::NativePinObservation::for_edit(seen, id)).map(|pin| pin.raw.clone())
    }
    pub fn change_start_pin(&self, cfg: &mut smooth_core::config::Config, id: &str, on: bool) {
        if on && unresolved_window(id) { return; }
        let aliases = self.start_aliases(id);
        let current_native_known = !self.using_cached_start() && self.native_start_status == smooth_core::pins::ReadStatus::Read;
        let native_history_known = self.cfg.bar.start_native_seen.is_some() || current_native_known;
        // Raw native history identifies an exclusion; explicit Pin is stored
        // independently regardless of whether a last native read was positive.
        let native_key = self.native_start_pin_key(id);
        self.record_start_restore_edit(cfg, id, &aliases, native_key.as_deref(), on);
        // Manual fallback is never seeded with the entire live Windows layout.
        let mut pins = cfg.bar.start_pins.take().unwrap_or_default();
        smooth_core::pins::change_local_start(&mut pins, &mut cfg.bar.start_local_added,
            &mut cfg.bar.start_local_hidden, id, &aliases, on,
            native_key.as_deref().or_else(|| (!on && !native_history_known).then_some(id)));
        cfg.bar.start_pins = Some(pins);
        if !on {
            for members in cfg.bar.folders.values_mut() {
                members.retain(|p| !p.eq_ignore_ascii_case(id) && !aliases.iter().any(|a| a.eq_ignore_ascii_case(p)));
            }
        }
    }
    fn record_start_restore_edit(&self, cfg: &mut Config, id: &str, aliases: &[String], native_key: Option<&str>, on: bool) {
        if let Some(pending) = &mut cfg.bar.start_restore_v2_once {
            // A post-upgrade action is new user intent, even if Windows has
            // not yet returned a complete read. Never undo it in migration.
            let same = |x: &str| x.eq_ignore_ascii_case(id)
                || aliases.iter().any(|alias| alias.eq_ignore_ascii_case(x))
                || native_key.is_some_and(|key| key.eq_ignore_ascii_case(x));
            pending.retain(|x| !same(x));
            // Alias churn may conceal a pending-era edit from the old history.
            // Preserve its latest exact action across restart, and resolve it
            // against the first complete new observation instead of guessing.
            cfg.bar.start_restore_v2_edits.retain(|edit| !same(&edit.key));
            let launch = self.apps.iter().find(|app| app.id.eq_ignore_ascii_case(id)).map(|app| app.pin_identity())
                .filter(|pin| !pin.target.is_empty() && self.apps.iter().map(|app| app.pin_identity())
                    .filter(|other| other.target.eq_ignore_ascii_case(&pin.target) && other.arguments == pin.arguments).take(2).count() == 1);
            let (target, arguments) = launch.map(|pin| (pin.target, pin.arguments)).unwrap_or_default();
            cfg.bar.start_restore_v2_edits.push(smooth_core::pins::StartRestoreEdit {
                key: native_key.unwrap_or(id).to_owned(), on, target, arguments,
            });
        }
    }

    /// A successful uninstall is explicit user intent even when a stale native
    /// link is still hidden in a pending restoration queue.
    pub fn note_uninstalled_start(&self, cfg: &mut Config, id: &str) {
        if self.start_layout().pins.iter().any(|p| p.eq_ignore_ascii_case(id))
            || cfg.bar.start_pins.as_ref().is_some_and(|p| p.iter().any(|p| p.eq_ignore_ascii_case(id))) {
            self.change_start_pin(cfg, id, false);
        } else if cfg.bar.start_restore_v2_once.is_some() {
            // Do not create/seed a manual layout for an unpinned search result.
            self.record_start_restore_edit(cfg, id, &self.start_aliases(id),
                self.native_start_pin_key(id).as_deref(), false);
        }
    }

    /// Derive the persisted history update only from a complete ordered native
    /// read and the installed catalog. App applies it via the normal save path.
    pub fn reconciled_start_config(&self) -> Option<smooth_core::config::Config> {
        if self.catalog_partial || !self.cfg.bar.native_start_pins || self.native_start_status != smooth_core::pins::ReadStatus::Read
            || self.apps.is_empty() { return None; }
        let source = self.native_start.as_ref()?;
        let apps: Vec<_> = self.apps.iter().map(|a| a.pin_identity()).collect();
        let mut proposed = self.cfg.clone();
        let bar = &mut proposed.bar;
        let former = bar.start_restore_v2_once.as_ref().and_then(|_| bar.start_native_seen.clone());
        let previous_hidden = if bar.start_restore_v2_once.is_some() { bar.start_local_hidden.clone() } else { Vec::new() };
        let current = source.observations(&apps);
        // Folder-only or native-derived fallback slots may use a proven raw
        // link even when there is no independent local addition. Preserve
        // that exact membership without creating a local pin on native removal.
        let raw_alias_changes = smooth_core::pins::exact_raw_start_alias_changes(
            bar.start_pins.iter().flatten().chain(bar.folders.values().flatten()),
            &current, bar.start_native_seen.as_deref().unwrap_or_default());
        let local_alias_changes = smooth_core::pins::reconcile_start_history(current,
            bar.start_pins.as_deref().unwrap_or_default(), &mut bar.start_local_added,
            &mut bar.start_local_hidden, &mut bar.start_native_seen, &mut bar.start_protect_legacy);
        if let Some(current) = &bar.start_native_seen {
            smooth_core::pins::restore_v2_start_once(current, former.as_deref(), &mut bar.start_local_hidden,
                &previous_hidden, &mut bar.start_restore_v2_once, &mut bar.start_restore_v2_edits);
        }
        bar.start_native_folders_seen = source.folders.clone();
        // The same proven local identity remap applies to its saved fallback
        // slot and folder membership. Otherwise a manual-mode unpin could
        // leave behind another copy under the former catalogue id.
        for (old, new) in local_alias_changes.into_iter().chain(raw_alias_changes) {
            if let Some(pins) = &mut bar.start_pins {
                if pins.iter().any(|p| p.eq_ignore_ascii_case(&old)) {
                    smooth_core::pins::coalesce_local_alias(pins, &new, std::slice::from_ref(&old));
                }
            }
            for members in bar.folders.values_mut() {
                if members.iter().any(|p| p.eq_ignore_ascii_case(&old)) {
                    smooth_core::pins::coalesce_local_alias(members, &new, std::slice::from_ref(&old));
                }
            }
        }
        (proposed != self.cfg).then_some(proposed)
    }
    pub fn rebuild_native_start(&mut self) {
        // Until the first complete observation and identity reconciliation, keep
        // the saved local layout visible; never flash previously removed apps.
        if self.cfg.bar.start_protect_legacy && self.cfg.bar.start_native_seen.is_none() {
            self.native_start_view = None;
            return;
        }
        // The shell initially receives native pins and the app catalogue on
        // different workers. Rebuild from the last complete resolved observation
        // before a usable fresh source exists, including any intervening local edits.
        // Never treat those cached identities as a complete read for reconciliation.
        if self.catalog_partial {
            if let Some(cached)=cached_native_start(&self.cfg.bar){self.native_start_view=Some(cached);}
            return;
        }
        let proposed = self.reconciled_start_config();
        let bar = proposed.as_ref().map_or(&self.cfg.bar, |c| &c.bar);
        let cached = cached_native_start(bar);
        if self.native_start.is_none() || self.apps.is_empty() && cached.is_some() {
            self.native_start_view = cached;
        } else {
            // A legacy profile with no cache may still have local groups: wait
            // for exact launcher IDs rather than briefly flattening those groups.
            if self.apps.is_empty() && !bar.folders.is_empty() { return; }
            let apps: Vec<_> = self.apps.iter().map(|a| a.pin_identity()).collect();
            self.native_start_view = self.native_start.as_ref().map(|layout| layout.layout_with_local_overrides(&apps, &bar.folders, &bar.start_local_added, &bar.start_local_hidden));
        }
        if self.uses_native_start() && self.folder.as_ref().is_some_and(|name| !self.native_start_view.as_ref().unwrap().folders.contains_key(name)) {
            self.folder = None;
            self.naming = None;
        }
    }
    /// Preserve the last complete read, including an intentionally empty layout.
    pub fn accept_native_start(&mut self, snapshot: Option<smooth_core::pins::NativeStart>, status: smooth_core::pins::ReadStatus) {
        use smooth_core::pins::ReadStatus;
        self.native_start_status = if status == ReadStatus::Read && snapshot.is_none() { ReadStatus::Partial } else { status };
        if self.native_start_status == ReadStatus::Read {
            if let Some(snapshot) = snapshot { self.native_start = Some(snapshot); }
        }
        self.rebuild_native_start();
    }
    #[cfg(test)]
    pub fn accept_native_taskbar(&mut self, pins: Vec<(String, String)>, status: smooth_core::pins::ReadStatus) {
        self.accept_native_taskbar_profiles(pins, status, os::apps::BrowserProfiles::default());
    }
    pub fn accept_native_taskbar_profiles(&mut self, pins: Vec<(String, String)>, status: smooth_core::pins::ReadStatus, mut profiles: os::apps::BrowserProfiles) {
        self.native_pin_status = status;
        if status == smooth_core::pins::ReadStatus::Read {
            profiles.retain_claims(&self.browser_profiles);
            self.browser_profiles = profiles;
            self.native_taskbar_loaded = true;
            self.shortcuts = pins;
            self.rebuild_native_taskbar();
        } else {
            self.browser_profiles.observe_incomplete(&profiles);
        }
    }
    pub fn rebuild_native_taskbar(&mut self) {
        if !self.native_taskbar_loaded { return; }
        if self.catalog_native_partial {
            // Keep the last resolved native view. At cold start use only
            // the actual native shortcut IDs, never a partial alias guess.
            if self.taskbar_pins.is_empty(){self.taskbar_pins=self.shortcuts.iter().map(|(id,_)|id.clone()).collect();}
            return;
        }
        let apps: Vec<_> = self.apps.iter().filter(|a| !a.browser_profile_hint() && !self.browser_profiles.claimed(&a.id) && !self.browser_profiles.claimed(&a.native.shortcut)).map(|a| a.pin_identity()).collect();
        let source = smooth_core::pins::NativeStart {
            pins: self.shortcuts.iter().map(|(id, target)| smooth_core::pins::NativePin { id: id.clone(), target: if self.browser_profiles.claimed(id) { String::new() } else { target.clone() }, ..Default::default() }).collect(),
            folders: None,
        };
        self.taskbar_pins = source.resolved(&apps).into_iter().map(|(id, _)| id).collect();
    }
    pub fn app_audio_routing(&self) -> bool {
        self.cfg.general.show_app_audio_routing && self.sound.routing && !self.sound.incomplete_outputs
    }
    pub fn sound_edit(&self, choice: SoundChoice) -> Act {
        Act::SoundControl(SoundEdit { generation: self.sound_control_generation, choice })
    }
    pub fn sound_session(&self, exe: &str) -> Option<&os::audio::Session> {
        if exe.is_empty() { return None; }
        let mut rows=self.sound.sessions.iter().filter(|s|s.exe.eq_ignore_ascii_case(exe));
        let row=rows.next()?;
        (rows.next().is_none() && row.exe == exe).then_some(row)
    }
    pub fn sound_control_current(&self, edit: &SoundEdit) -> bool {
        if edit.generation != self.sound_control_generation || edit.generation == u64::MAX { return false; }
        match &edit.choice {
            SoundChoice::EndpointMenu(kind, open) =>
                *open != (self.sound_endpoint_menu == Some(*kind)) &&
                self.sound.endpoints(*kind).iter().any(|d|self.sound.endpoint(*kind,&d.id).is_some()),
            SoundChoice::Endpoint(kind,id) =>
                !self.sound.endpoints_incomplete(*kind) && self.sound_endpoint_menu == Some(*kind) &&
                self.sound.endpoint(*kind,id).is_some(),
            SoundChoice::AppMenu(exe,open) =>
                self.app_audio_routing() && self.sound_session(exe).is_some() &&
                    *open != (self.app_output_menu.as_ref() == Some(exe)),
            SoundChoice::AppRoute(exe,output) => self.app_audio_routing() &&
                self.sound_session(exe).is_some_and(|s| s.output.as_ref() != output.as_ref()) &&
                match output {
                    None => true, // explicit reset button, even if old device is disconnected
                    Some(id) => self.app_output_menu.as_ref() == Some(exe) &&
                        self.sound.endpoint(os::audio::EndpointKind::Output,id).is_some(),
                },
        }
    }
    pub fn retire_sound_controls(&mut self) {
        self.sound_control_generation = self.sound_control_generation.saturating_add(1);
        self.sound_endpoint_menu = None;
        self.app_output_menu = None;
    }
    /// Ignore scalar/mute refreshes for control identity; changes to actual
    /// endpoint lists/defaults and visible app-route rows retire old actions.
    pub fn sound_controls_changed(&self, next: &os::audio::Sound) -> bool {
        self.sound.devices != next.devices || self.sound.inputs != next.inputs ||
            self.sound.incomplete_outputs != next.incomplete_outputs || self.sound.incomplete_inputs != next.incomplete_inputs ||
            self.sound.device != next.device || self.sound.input != next.input ||
            self.cfg.general.show_app_audio_routing &&
                (self.sound.routing != next.routing ||
                 !self.sound.sessions.iter().map(|s|(&s.exe,&s.output))
                     .eq(next.sessions.iter().map(|s|(&s.exe,&s.output))))
    }

    pub fn spotify_action_pending(&self)->bool{
        self.spotify_pending.is_some_and(|t|t.view==crate::spotify::view_epoch())
    }
    /// A closed pill may show actual configured Connect metadata when GSMTC
    /// is absent. This is not a fabricated native track or seek target.
    pub fn pill_connect(&self)->Option<&crate::spotify::ConnectPlayer>{
        if self.track.is_some()||self.spotify.control_view!=crate::spotify::view_epoch()||!self.spotify.fresh_player(Instant::now()){
            return None;
        }
        self.spotify.connect_selected(false).filter(|d|!d.title.trim().is_empty())
    }
    /// Progress always belongs to the provider whose title the pill draws:
    /// native GSMTC first, otherwise the exact actual Connect player. A
    /// cached remote result or another computer/device cannot fill a native
    /// player's missing timeline.
    pub fn pill_progress(&self,now:Instant)->Option<os::media::ProgressObservation>{
        if !self.cfg.bar.song_progress{return None;}
        if let Some(track)=&self.track{
            return (self.media_source!=0&&!track.title.trim().is_empty())
                .then_some(track.pill_progress).flatten().filter(|p|p.fraction(now).is_some());
        }
        let q=&self.spotify;
        let view=crate::spotify::view_epoch();
        if q.control_view!=view||!q.provider.is_some_and(|p|p.web&&p.view==view)
            ||!q.web_action_ready(now)||q.auth!=crate::spotify_web::connection()||crate::spotify_web::login_pending(){return None;}
        let player=self.pill_connect()?;
        if player.id.is_empty()||player.uri.as_ref().is_none_or(|uri|uri.is_empty()){return None;}
        let (position,duration)=player.progress?;
        os::media::ProgressObservation::measured_web(position,duration,q.player_observed_at?)
            .filter(|p|p.fraction(now).is_some())
    }
    /// One actual selected Web track, display-only. Exact bound view/account,
    /// active device, track URI and original GET age guard local progression.
    /// A native metadata fallback or stale/held observation cannot lend it rate.
    pub(crate) fn spotify_panel_progress(&self,now:Instant)->Option<crate::spotify::progress::Frame>{
        let q=&self.spotify;let native=self.track.is_some();
        let d=q.connect_selected(native).filter(|_|!native||q.web_action_ready(now))?;
        let (position,duration)=d.progress?;let view=crate::spotify::view_epoch();
        let live=q.control_view==view&&q.provider.is_some_and(|p|p.web&&p.view==view)&&q.auth.is_some()
            &&q.auth==crate::spotify_web::connection()&&!crate::spotify_web::login_pending()
            &&!d.id.trim().is_empty()&&q.web_action_ready(now)&&!self.spotify_action_pending();
        crate::spotify::progress::web_frame(position,duration,d.uri.as_deref(),d.playing&&q.playing,live,q.player_progress_stamp,now)
    }
    pub(crate) fn native_panel_position(&self,t:&os::media::Track,now:Instant)->f64{
        if self.seek_preview_current(){return self.native_seek_position(t);}
        t.pill_progress.map(|p|p.position(now).unwrap_or_else(||p.sampled_position())).unwrap_or_else(||self.native_seek_position(t))
    }
    pub(crate) fn native_panel_wake(&self,now:Instant)->Option<Instant>{
        let t=self.track.as_ref()?;
        if self.media_source==0||self.seek_preview_current(){return None;}
        // Unlike the historical display fallback, the new visual-only wake
        // requires the actual existing native passive timeline/rate proof.
        t.pill_progress.and_then(|p|p.next_paint(now))
    }
    pub fn spotify_control(&self)->Option<&(crate::spotify_volume::Source,u8)>{
        if self.external_media()||self.spotify.control_view!=crate::spotify::view_epoch()
            ||!self.spotify.provider.is_some_and(|p|p.web&&p.view==self.spotify.control_view)
            ||!self.spotify.web_action_ready(Instant::now())
            ||!crate::spotify::current_volume_proof(&self.spotify)
            ||self.spotify.volume_deadline().is_none_or(|t|t<=Instant::now()){return None;}
        let web=self.spotify.connect_selected(self.track.is_some());
        self.spotify.volume.as_ref().filter(|(source,_)|matches!(source,crate::spotify_volume::Source::Web(id,_) if web.is_some_and(|d|d.id==*id)
            &&self.spotify.auth.is_some_and(|a|!crate::spotify::web_volume_denied(a,id))))
            .filter(|(source,_)|crate::spotify::accepts(source))
    }
    /// Last real Spotify scalar is visible but never a writable control.
    /// No system/session/master volume can populate this field.
    pub fn spotify_reported_volume(&self)->Option<(u8,bool)>{
        let q=&self.spotify;
        if self.external_media()||q.control_view!=crate::spotify::view_epoch()
            ||!q.provider.is_some_and(|p|p.web==q.web&&p.view==q.control_view){return None;}
        if q.web {
            // The header can still name an exact previously measured Connect
            // device while the track footer uses native GSMTC metadata. Its
            // scalar remains read-only, scoped to the same worker-bound auth,
            // view/provider and original age. Do not borrow the native track's
            // volume or create a writable Connect lease from cached data.
            if q.auth.is_none()||!q.connect.as_ref().is_some_and(|d|!d.id.trim().is_empty()&&!d.name.trim().is_empty()){return None;}
        }else if q.native_target.is_none(){return None;}
        let value=q.read_only_volume?;
        let seen=q.read_only_volume_at?;
        let now=Instant::now();
        crate::spotify::fresh_observation(seen,now,std::time::Duration::from_secs(20))
            .then_some((value,q.volume_report_stale||q.transient_player||q.web&&(!q.fresh_player(now)||!q.web_action_ready(now))
                ||now.saturating_duration_since(seen)>std::time::Duration::from_secs(13)))
    }
    fn seek_receipt(source:u64,t:&os::media::Track)->crate::seek_preview::Receipt<'_>{
        crate::seek_preview::Receipt{source,app:&t.app,title:&t.title,artist:&t.artist,duration:t.duration,
            observed_at:t.at,playing:t.playing,can_seek:t.can_seek}
    }
    pub(crate) fn preview_native_seek(&mut self,expected:u64,fraction:f32){
        self.seek_preview=self.track.as_ref().filter(|_|expected==self.media_source)
            .and_then(|t|crate::seek_preview::Preview::new(Self::seek_receipt(expected,t),fraction,Instant::now()));
    }
    pub(crate) fn seek_preview_current(&self)->bool{
        self.seek_preview.as_ref().is_some_and(|p|self.track.as_ref().is_some_and(|t|p.matches(Self::seek_receipt(self.media_source,t))))
    }
    pub(crate) fn seek_preview_replaced(&self,source:u64,next:Option<&os::media::Track>)->bool{
        self.seek_preview.as_ref().is_some_and(|p|
            // Exactly the same equality used by App::media_event: a newer
            // sample of unchanged content/timeline keeps the old observation.
            (source!=self.media_source||self.track.as_ref()!=next)
            &&next.is_none_or(|t|!p.matches(Self::seek_receipt(source,t))))
    }
    pub(crate) fn take_native_seek(&mut self,expected:u64)->Option<f64>{
        let p=self.seek_preview.take()?;
        let t=self.track.as_ref().filter(|_|expected==self.media_source)?;
        p.target(Self::seek_receipt(expected,t))
    }
    pub(crate) fn native_seek_position(&self,t:&os::media::Track)->f64{
        self.seek_preview.as_ref().and_then(|p|p.shown(Self::seek_receipt(self.media_source,t),Instant::now())).unwrap_or_else(||t.now())
    }
    pub fn external_media(&self) -> bool {
        !self.cfg.bar.spotify_only && self.track.as_ref().is_some_and(|t| !os::media::spotify_source(&t.app))
    }
    /// Current profile is keyed by a unique present Windows display name.
    pub fn panels(&self, monitor:isize)->Option<&smooth_core::config::DisplayPanels> {
        self.display_profiles.profile(&self.cfg.bar,monitor)
    }
    pub fn bar_shows(&self,monitor:isize,island:Island)->bool {
        self.display_profiles.shows(&self.cfg.bar,monitor,island)
    }
    pub fn hide_start(&self,monitor:isize)->bool { self.panels(monitor).is_some_and(|p|p.hide_start) }
    pub fn time_only(&self,monitor:isize)->bool { self.panels(monitor).is_some_and(|p|p.only_time()) }
    /// A single scope for rendering, hover, activation, task close and drag.
    pub(crate) fn own_only(&self, monitor: isize) -> bool {
        self.display_profiles.own_only(&self.cfg.bar,monitor,self.main)
    }
    /// The app buttons of one screen.
    pub fn tasks_on(&self, monitor: isize) -> Vec<Task> {
        if !self.own_only(monitor) {
            return self.tasks.clone();
        }
        smooth_core::tasks::only(&self.tasks, self.display_profiles.keep_local_pins(&self.cfg.bar,monitor,self.main), |h| self.wins.iter().any(|w| w.hwnd == h && w.monitor == monitor))
    }
    /// The same logical scope as the rendered app tile. Never fall back to another monitor.
    pub fn windows_on(&self, id: &str, monitor: isize) -> Vec<&os::wins::Win> {
        let Some(task) = self.tasks.iter().find(|t| t.id == id) else { return vec![] };
        task.windows.iter().filter_map(|h| self.wins.iter().find(|w| w.hwnd == *h))
            .filter(|w| !self.own_only(monitor) || w.monitor == monitor)
            .collect()
    }
    /// One actual currently installed explicit AppUserModelID, never an
    /// inferred executable path, browser-profile link, guessed name or args.
    pub(crate) fn app_recent_target(&self,id:&str,monitor:isize)->Option<smooth_core::recent_labels::Target>{
        use smooth_core::recent_labels as recent;
        if self.catalog_partial||self.catalog_native_partial||unresolved_window(id)||self.known_browser_profile(id)||
            !self.tasks_on(monitor).iter().any(|t|t.id==id){return None;}
        let app=self.app_action(id)?;
        if !recent::exact_aumid(&app.id,&app.native.id,&app.native.model,&app.native.arguments){return None;}
        let identity=app.catalog_identity();let fields=identity.each_ref().map(String::as_str);
        let proof=os::util::sha256(&recent::identity_bytes(&fields));recent::Target::new(app.id.clone(),proof)
    }
    /// New opt-in Shift-click only: a current complete native catalog row
    /// proves an ordinary launcher, never an inferred executable from HWND.
    /// Existing launch, middle click, keyboard and window focus stay intact.
    pub(crate) fn shift_click_launcher(&self,id:&str,monitor:isize)->Option<[String;5]>{
        if !self.cfg.bar.shift_click_new_window||self.catalog_native_partial||unresolved_window(id)||self.known_browser_profile(id)
            ||!self.tasks_on(monitor).iter().any(|t|t.id==id)||!matches!(self.browser_launch(id),os::apps::ProfileLaunch::NotProfile){return None;}
        let app=self.app_action(id)?;
        let p=&app.native;
        if app.browser_profile_hint()||!smooth_core::shift_click::ordinary_launcher(id,&p.id,&p.model,&p.target,&p.arguments){return None;}
        Some(app.catalog_identity())
    }
    /// Only automatic hover eligibility. Explicit chooser/Window/drag and
    /// Alt+Tab actions must continue to use the unchanged task membership.
    pub(crate) fn hover_previewed(&self,id:&str,monitor:isize)->bool{
        let policy=self.cfg.bar.hover_previews;
        policy!=smooth_core::config::HoverPreviews::Never&&policy.allows(self.windows_on(id,monitor).len())
    }
    pub(crate) fn discord_on_task(&self,id:&str,monitor:isize)->Option<crate::discord::Voice> {
        if unresolved_window(id)||!self.catalog_id_unambiguous(id){return None;}
        let voice=self.discord?;
        voice.instance?;
        let controls=(self.cfg.bar.discord_mic&&voice.muted.is_some())||(self.cfg.bar.discord_ears&&voice.deaf.is_some());
        crate::discord::task_member(self.cfg.bar.discord_enabled,controls,(voice.hwnd,voice.pid),
            self.windows_on(id,monitor).into_iter().map(|w|(w.hwnd,w.pid))).then_some(voice)
    }
    pub fn pill(&self) -> Pill {
        let now = Instant::now();
        let toast = self.toast.as_ref().map(|t| t.until).filter(|t| *t > now);
        let shot = self.shot.map(|s| s.until).filter(|t| *t > now);
        if self.volume_until.is_some_and(|t| t > now) {
            Pill::Volume
        } else if shot.is_some() && shot > toast {
            // Of these two whichever came last.
            Pill::Shot
        } else if toast.is_some() {
            Pill::Toast
        } else if self.code.as_ref().is_some_and(|c| c.until > now) {
            Pill::Code
        } else if self.cfg.general.resume_apps && !self.resume.ids.is_empty(){
            Pill::Resume
        } else if self.timer.is_some() {
            Pill::Timer
        } else if let Some((event,_))=self.lock_key_hint.filter(|(event,until)|self.cfg.general.lock_key_hint&&*until>now&&os::keys::lock_hint_valid(event.sample.revision)){
            Pill::LockKey(event.kind,event.sample.on)
        } else if let Some(code)=self.layout_hint.active(now).filter(|_|self.cfg.general.layout_language_hint){
            Pill::LayoutLanguage(code.into())
        } else if self.track.is_some()||self.pill_connect().is_some() {
            Pill::Media
        } else if let Some(i) = self.next_event() {
            Pill::Next(i)
        } else if !self.busy_agents().is_empty() {
            Pill::Agents
        } else {
            Pill::Idle
        }
    }
    /// T3 Code, if it is installed.
    pub fn t3(&self) -> Option<&os::apps::App> {
        self.apps.iter().find(|a| a.name.starts_with("T3 Code"))
    }
    /// The agents that wait for the user, or else those at work, if that is of interest.
    pub fn busy_agents(&self) -> Vec<&Agent> {
        let all = || self.agents.iter().flatten();
        let waiting: Vec<_> = all().filter(|a| a.phase.waits()).collect();
        if waiting.is_empty() && self.cfg.alerts.agents == Agents::All {
            all().filter(|a| a.phase == Phase::Working).collect()
        } else {
            waiting
        }
    }
    /// Does a program want the user?
    pub fn alert(&self, t: &Task) -> bool {
        t.windows.iter().any(|w| self.attention.contains(w)) || !t.windows.is_empty() && self.t3().is_some_and(|a| a.id == t.id) && self.agents.iter().flatten().any(|a| a.phase.waits())
    }
    fn event_visible(&self, e: &Event) -> bool {
        e.key.as_ref().is_none_or(|key| !self.hidden_events.iter().any(|h| &h.key == key))
    }
    /// Retain the absolute and displayed clock from one sample.
    pub fn set_now(&mut self,utc:i64)->bool { let local=os::util::to_local(utc);let changed=self.now!=local;self.now=local;self.now_utc=utc;changed }
    fn next_event(&self)->Option<smooth_core::calendar_entries::Upcoming> {smooth_core::calendar_entries::next(&self.events,&self.own,&self.hidden_events,self.now,self.now_utc)}
    /// Visible events touching this day, including events created in Smooth.
    pub fn agenda(&self, day: Date) -> Vec<AgendaEvent<'_>> {
        let (a, b) = (day.at(0), day.add(1).at(0));
        let mut v: Vec<_> = self
            .events
            .iter()
            .chain(self.local_calendar.events.iter().flatten())
            .filter(|e| e.start < b && e.end.max(e.start + 1) > a && self.event_visible(e))
            .map(|e| AgendaEvent {
                start: if e.all_day { a } else { e.start },
                end: if e.all_day { b } else { e.end },
                all_day: e.all_day,
                title: &e.title,
                place: &e.place,
                own: None,
                key: e.key.as_ref(),
                source_event: Some(e),
            })
            .collect();
        v.extend(self.own.iter().enumerate().filter(|(_, e)| e.start >= a && e.start < b).map(|(i, e)| AgendaEvent {
            start: e.start,
            end: if e.is_all_day(){b}else{e.start},
            all_day: e.is_all_day(),
            title: &e.title,
            place: "",
            own: Some(i),
            key: None,
            source_event: None,
        }));
        v.sort_by(|a, b| (a.start, a.title).cmp(&(b.start, b.title)));
        v
    }
    pub(crate) fn replace_calendar_events(&mut self,mut events:Vec<Event>) {
        events.sort_by(|a,b|(a.start,&a.title).cmp(&(b.start,&b.title)));
        // A periodic refresh of identical data must not discard keyboard
        // focus or a gesture on the same row.
        if self.events!=events {
            self.events=events;
            self.retire_agenda_edits();
        }
    }
    pub(crate) fn retire_agenda_edits(&mut self) {
        self.agenda_edit_generation=self.agenda_edit_generation.wrapping_add(1);
    }
    pub(crate) fn agenda_edit(&self, page:usize, row:&AgendaEvent<'_>)->Option<AgendaEdit> {
        let target=if let Some(index)=row.own {
            AgendaTarget::Own(index,self.own.get(index)?.clone())
        }else{
            let event=row.source_event?;
            AgendaTarget::Feed(row.key?.clone(),agenda_event_time(event))
        };
        Some(AgendaEdit{generation:self.agenda_edit_generation,day:self.day,month:self.month,page,target})
    }
    pub(crate) fn agenda_effect(&self,edit:&AgendaEdit)->Option<AgendaEffect> {
        if edit.generation!=self.agenda_edit_generation || edit.day!=self.day || edit.month!=self.month {return None;}
        use crate::views::home::AGENDA_PAGE;
        let rows=self.agenda(self.day);
        let page=self.agenda_page.min(rows.len().div_ceil(AGENDA_PAGE).saturating_sub(1));
        if edit.page!=page {return None;}
        let current=rows.iter().skip(page*AGENDA_PAGE).take(AGENDA_PAGE);
        match &edit.target {
            AgendaTarget::Own(index,expected)=>{
                if self.own.get(*index)!=Some(expected)||!current.into_iter().any(|row|row.own==Some(*index)){return None;}
                Some(AgendaEffect::DeleteOwn(*index))
            }
            AgendaTarget::Feed(key,timing)=>{
                if !current.into_iter().any(|row|row.key==Some(key)&&row.source_event.is_some_and(|e|agenda_event_time(e)==*timing)){return None;}
                // Only an unambiguous currently subscribed occurrence may
                // be hidden. A local preview is never a mutation target.
                let mut matching=self.events.iter().filter(|e|e.key.as_ref()==Some(key));
                let event=matching.next()?;
                if agenda_event_time(event)!=*timing||matching.next().is_some(){return None;}
                let when=Date::of(event.start).key();
                Some(AgendaEffect::HideFeed(HiddenEvent{key:key.clone(),label:format!("{} ({when})",event.title)}))
            }
        }
    }
    pub(crate) fn face_authorized(&self, key: &str) -> bool {
        let Some(path) = key.strip_prefix(crate::icons::FACE) else { return true; };
        self.notes_lease.is_some() && !self.notes_denied
            && (self.notes.iter().any(|n| n.face.as_ref().is_some_and(|f| f.path == path))
                || self.toast.as_ref().is_some_and(|t| t.native_lease == self.notes_lease
                    && t.note.face.as_ref().is_some_and(|f| f.path == path)))
    }
    pub(crate) fn icon_result_authorized(&self, key: &str, lease: Option<u64>) -> bool {
        if key.starts_with(crate::icons::FACE) {
            lease.is_some() && lease == self.notes_lease && self.face_authorized(key)
        } else { lease.is_none() }
    }
    pub(crate) fn revoke_native_notes(&mut self) {
        self.notes_denied = true;
        self.notes_lease = None;
        self.notes.clear();
        if self.toast.as_ref().is_some_and(|t| t.native_lease.is_some()) { self.toast = None; }
        self.icons.borrow_mut().retain(|key, _| !key.starts_with(crate::icons::FACE));
        self.wanted.borrow_mut().retain(|key| !key.starts_with(crate::icons::FACE));
    }
    pub fn unread(&self) -> usize {
        self.notes.len()
    }
}

fn agenda_event_time(event:&Event)->(i64,i64,Option<i64>,bool) {
    (event.start,event.end,event.start_utc,event.all_day)
}

pub struct AgendaEvent<'a> {
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub title: &'a str,
    pub place: &'a str,
    pub own: Option<usize>,
    pub key: Option<&'a EventKey>,
    pub source_event: Option<&'a Event>,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn agenda_fixture()->State {
        let mut st=State::new(Config::default(),os::util::SystemLook{
            dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En,
        });
        st.day=Date::new(2026,12,30);
        st.month=true;
        st
    }
    #[test]
    fn agenda_delete_rejects_replaced_shifted_and_identical_aba_rows() {
        let mut st=agenda_fixture();
        let same=OwnEvent::on_day("Private appointment".into(),st.day,Some(540));
        let other=OwnEvent::on_day("Replacement".into(),st.day,Some(540));
        st.own=vec![same.clone(),same.clone(),other.clone()];
        let action=|st:&State,row:usize|st.agenda_edit(0,&st.agenda(st.day)[row]).unwrap();
        let first=action(&st,0);
        let second=action(&st,1);
        assert!(matches!(st.agenda_effect(&first),Some(AgendaEffect::DeleteOwn(0))));
        assert!(matches!(st.agenda_effect(&second),Some(AgendaEffect::DeleteOwn(1))));
        assert_ne!(first,second);
        assert!(!format!("{first:?}").contains("Private appointment"));
        st.own[0]=other;
        assert!(st.agenda_effect(&first).is_none());
        st.own.remove(0);
        assert!(st.agenda_effect(&second).is_none());
        // Its old index now again contains an exactly equal record, but this
        // new inventory is not the one that authorized the original press.
        st.own.insert(0,same);
        st.retire_agenda_edits();
        assert!(st.agenda_effect(&first).is_none());
        assert!(st.agenda_effect(&second).is_none());
        assert!(matches!(st.agenda_effect(&action(&st,0)),Some(AgendaEffect::DeleteOwn(0))));
    }

    #[test]
    fn agenda_page_and_gregorian_view_reject_old_ui_automation_and_pointer_receipts() {
        use crate::search_identity::{activation_key,press_key};
        use crate::ui::Role;
        use crate::uia::Ask;
        let mut st=agenda_fixture();
        let day=st.day;
        st.own=(0..5).map(|i|OwnEvent::on_day("Same title".into(),day,Some(i))).collect();
        let target=st.agenda_edit(0,&st.agenda(day)[0]).unwrap();
        let before=Act::AgendaEdit(target.clone());
        let ask=Ask::Press(activation_key(&before,None),Role::Button);
        assert!(ask.matches(&activation_key(&before,None),Role::Button));
        st.agenda_page=1;
        assert!(st.agenda_effect(&target).is_none());
        let next=Act::AgendaEdit(st.agenda_edit(1,&st.agenda(day)[4]).unwrap());
        assert!(!ask.matches(&activation_key(&next,None),Role::Button));
        assert_ne!(press_key(&before,&Act::None,None),press_key(&next,&Act::None,None));
        st.agenda_page=0;
        st.day=day.add(1);
        assert!(st.agenda_effect(&target).is_none());
        st.day=day;
        st.month=false;
        assert!(st.agenda_effect(&target).is_none());
        st.month=true;
        st.retire_agenda_edits();
        let new=Act::AgendaEdit(st.agenda_edit(0,&st.agenda(day)[0]).unwrap());
        assert!(!ask.matches(&activation_key(&new,None),Role::Button));
        assert!(st.agenda_effect(&target).is_none());
    }

    #[test]
    fn agenda_hide_requires_a_unique_current_subscribed_occurrence() {
        let mut st=agenda_fixture();
        let day=st.day;
        let key=EventKey{source:7,uid:"Private series".into(),occurrence:Some(day.at(660))};
        let event=Event{title:"Private series title".into(),place:String::new(),link:None,
            start:day.at(660),end:day.at(690),start_utc:None,all_day:false,key:Some(key.clone())};
        st.replace_calendar_events(vec![event.clone()]);
        let edit=st.agenda_edit(0,&st.agenda(day)[0]).unwrap();
        assert!(matches!(st.agenda_effect(&edit),Some(AgendaEffect::HideFeed(row)) if row.key==key));
        assert!(!format!("{edit:?}").contains("Private"));
        st.replace_calendar_events(vec![event.clone()]);
        assert!(matches!(st.agenda_effect(&edit),Some(AgendaEffect::HideFeed(_))));
        st.events.push(event.clone());
        assert!(st.agenda_effect(&edit).is_none());
        st.events.truncate(1);
        st.events[0].end+=60;
        assert!(st.agenda_effect(&edit).is_none());
        st.events[0]=event;
        st.hidden_events.push(HiddenEvent{key:key.clone(),label:"already hidden".into()});
        assert!(st.agenda_effect(&edit).is_none());
        st.hidden_events.clear();
        st.events[0].key.as_mut().unwrap().occurrence=Some(day.at(661));
        assert!(st.agenda_effect(&edit).is_none());
    }

    #[test]
    fn recent_item_read_requires_exact_current_catalog_task_identity(){
        let mut st=State::new(Config::default(),os::util::SystemLook{dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En});
        let id="Vendor.App";
        let app=os::apps::App{id:id.into(),name:"Example".into(),native:smooth_core::pins::NativePin{id:id.into(),model:id.into(),target:r"C:\Apps\example.exe".into(),..Default::default()},..Default::default()};
        st.apps.push(app.clone());
        assert!(st.app_recent_target(id,1).is_none());
        st.tasks.push(Task{id:id.into(),pinned:true,windows:vec![]});
        let before=st.app_recent_target(id,1).unwrap();
        assert_eq!(before.aumid(),id);
        assert!(st.app_recent_target("vendor.app",1).is_none());
        st.apps[0].native.target=r"C:\Apps\replaced.exe".into();
        assert_ne!(st.app_recent_target(id,1).unwrap(),before);
        st.apps[0].native.arguments="--profile other".into();assert!(st.app_recent_target(id,1).is_none());
        st.apps[0]=app.clone();st.apps[0].native.model="Other.App".into();assert!(st.app_recent_target(id,1).is_none());
        st.apps[0]=app.clone();st.catalog_native_partial=true;assert!(st.app_recent_target(id,1).is_none());
        st.catalog_native_partial=false;st.apps.push(app);assert!(st.app_recent_target(id,1).is_none());
    }
    #[test]
    fn local_calendar_preview_is_in_the_agenda_but_not_merged_into_saved_or_remote_events() {
        let mut st=State::new(Config::default(),os::util::SystemLook{dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En});
        let day = Date::new(2026, 12, 25);
        st.local_calendar.finished(Some(vec![Event {
            title: "Preview".into(), place: "Local".into(), link: None,
            start:day.at(0),end:day.add(2).at(0),start_utc:None,all_day:true,key:None,
        }]));
        for date in [day,day.add(1)] {
            let agenda=st.agenda(date);
            assert_eq!(agenda.len(),1);
            assert_eq!(agenda[0].title,"Preview");
            assert!(agenda[0].own.is_none()&&agenda[0].key.is_none());
        }
        assert!(st.agenda(day.add(2)).is_empty());
        assert!(st.events.is_empty()&&st.own.is_empty());
        st.local_calendar.clear();
        assert!(st.agenda(day).is_empty());
    }
    #[test]
    fn shift_click_ordinary_launcher_requires_the_actual_current_task_and_native_catalog(){
        use smooth_core::{config::AppsOn,tasks::Task,pins::NativePin};
        let mut st=State::new(Config::default(),os::util::SystemLook{dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En});
        st.cfg.bar.all_screens=true;st.cfg.bar.apps_on=AppsOn::Own;st.main=1;st.display_profiles.replace(vec![(1,"first".into()),(2,"second".into())]);
        let id="known";
        let target=r"C:\Fixture\known.exe";
        st.apps=vec![os::apps::App{id:id.into(),target:target.into(),native:NativePin{id:id.into(),model:id.into(),target:target.into(),..Default::default()},..Default::default()}];
        let w=os::wins::Win{hwnd:10,pid:1,monitor:1,title:"Fixture".into(),aumid:id.into(),exe:target.into(),minimized:false,extent:(100,100)};
        st.wins=vec![w];st.tasks=vec![Task{id:id.into(),windows:vec![10],pinned:false}];
        assert!(st.shift_click_launcher(id,1).is_none());
        st.cfg.bar.shift_click_new_window=true;
        assert!(st.shift_click_launcher(id,1).is_some());assert!(st.shift_click_launcher(id,2).is_none());
        assert!(st.shift_click_launcher("unknown",1).is_none());assert!(st.shift_click_launcher("smooth:unresolved-window:10",1).is_none());
        st.catalog_native_partial=true;assert!(st.shift_click_launcher(id,1).is_none());st.catalog_native_partial=false;
        st.apps[0].native.arguments="--unsafe-wrapper".into();assert!(st.shift_click_launcher(id,1).is_none());st.apps[0].native.arguments.clear();
        st.apps.push(st.apps[0].clone());assert!(st.shift_click_launcher(id,1).is_none());
        assert_eq!(st.tasks_on(1)[0].id,id);assert_eq!(st.windows_on(id,1)[0].hwnd,10);
    }
    #[test]
    fn hover_preview_policy_counts_exact_display_members_without_changing_explicit_windows(){
        use smooth_core::{config::{AppsOn,HoverPreviews::*},tasks::Task};
        let mut st=State::new(Config::default(),os::util::SystemLook{dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En});
        st.cfg.bar.all_screens=true;st.cfg.bar.apps_on=AppsOn::Own;st.main=1;
        st.display_profiles.replace(vec![(1,"first".into()),(2,"second".into())]);
        let window=|hwnd,pid,monitor|os::wins::Win{hwnd,pid,monitor,title:"fixture".into(),aumid:String::new(),exe:String::new(),minimized:false,extent:(100,100)};
        st.wins=vec![window(10,1,1),window(20,2,2)];
        st.tasks=vec![Task{id:"fixture".into(),windows:vec![10,20],pinned:true}];
        assert!(st.hover_previewed("fixture",1));assert!(st.hover_previewed("fixture",2));
        st.cfg.bar.hover_previews=Several;
        assert!(!st.hover_previewed("fixture",1));assert!(!st.hover_previewed("fixture",2));
        assert_eq!(st.windows_on("fixture",2).iter().map(|w|w.hwnd).collect::<Vec<_>>(),[20]);
        st.cfg.bar.apps_on=AppsOn::Everywhere;
        assert!(st.hover_previewed("fixture",1));assert!(st.hover_previewed("fixture",2));
        st.cfg.bar.hover_previews=Never;
        assert!(!st.hover_previewed("fixture",1));assert!(!st.hover_previewed("fixture",2));
        assert_eq!(st.windows_on("fixture",1).iter().map(|w|w.hwnd).collect::<Vec<_>>(),[10,20]);
        assert!(!st.hover_previewed("missing",1));
    }
    #[test]
    fn exact_glass_colour_draft_follows_theme_without_overwriting_live_text() {
        let mut st=State::new(Config::default(),os::util::SystemLook{dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En});
        st.cfg.look.background="#223344".into();
        st.drafts.insert(Field::Background,TextBox::new("#223344"));
        st.drafts.insert(Field::ThemeName,TextBox::new("My theme"));
        let before=st.cfg.look.background.clone();
        let mut appearance=smooth_core::config::Appearance::capture(&st.cfg);
        appearance.look.background="#abcdef".into();
        appearance.apply(&mut st.cfg);
        st.cfg.repair();
        assert!(st.reconcile_glass_colour_draft(&before));
        assert_eq!(st.draft(Field::Background),"#abcdef");
        assert_eq!(st.draft(Field::ThemeName),"My theme");

        // A no-op settings transaction leaves the editor and its caret alone.
        let draft=st.drafts.get_mut(&Field::Background).unwrap();
        draft.caret=1;
        assert!(!st.reconcile_glass_colour_draft("#abcdef"));
        assert_eq!(st.drafts[&Field::Background].caret,1);
        // Do not discard live manual text when applying a background update.
        st.field=Some(Field::Background);
        st.drafts.get_mut(&Field::Background).unwrap().set("#789012");
        st.cfg.look.background="#123456".into();
        assert!(!st.reconcile_glass_colour_draft("#abcdef"));
        assert_eq!(st.draft(Field::Background),"#789012");
        // Source-of-truth empty means Automatic, not a stale explicit colour.
        st.field=None;
        st.cfg.look.background.clear();
        assert!(st.reconcile_glass_colour_draft("#123456"));
        assert_eq!(st.draft(Field::Background),"");
    }
    #[test]
    fn hsl_edits_keep_other_axes_even_at_black_and_grey(){
        let mut st=State::new(Config::default(),os::util::SystemLook{dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En});
        let k=ColourSetting::Panel;
        k.put(&mut st.cfg,"#000000".into());
        for (axis,value,expected) in [(0,0.75,(270.,0.,0.)),(1,0.25,(270.,0.25,0.)),(2,0.5,(270.,0.25,0.5)),(1,0.,(270.,0.,0.5))]{
            let hex=k.adjust(&mut st,axis,value);
            k.put(&mut st.cfg,hex);
            assert_eq!(k.channels(&st),expected);
        }
    }
    #[test]
    fn hsl_edits_are_independent_across_colour_pickers() {
        let mut st=State::new(Config::default(),os::util::SystemLook{dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En});
        let panel = ColourSetting::Panel;
        let bar = ColourSetting::Bar;
        panel.put(&mut st.cfg, "#000000".into());
        bar.put(&mut st.cfg, "#000000".into());
        let before = st.cfg.clone();
        let adjust = |st: &mut State, key: ColourSetting, axis, value| {
            let hex = key.adjust(st, axis, value);
            key.put(&mut st.cfg, hex);
            st.retain_current_colour_edits();
        };
        adjust(&mut st, panel, 0, 0.75);
        adjust(&mut st, panel, 1, 0.25);
        adjust(&mut st, bar, 0, 0.5);
        adjust(&mut st, bar, 1, 0.75);
        assert!(st.cfg == before, "latent hue/saturation must not modify the RGB profile");
        assert_eq!(panel.channels(&st), (270., 0.25, 0.));
        assert_eq!(bar.channels(&st), (180., 0.75, 0.));

        // Re-selecting the same black swatch authoritatively resets just Bar.
        st.clear_colour_edit(bar);
        bar.put(&mut st.cfg, "#000000".into());
        st.retain_current_colour_edits();
        assert_eq!(bar.channels(&st), (0., 0., 0.));
        adjust(&mut st, panel, 2, 0.5);
        assert_eq!(panel.channels(&st), (270., 0.25, 0.5));
        assert_ne!(panel.stored(&st.cfg), "#808080", "raising lightness must use the chosen violet");
    }
    #[test]
    fn hsl_edit_intent_retires_on_rgb_aba_and_context_replacement() {
        let mut st=State::new(Config::default(),os::util::SystemLook{dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En});
        let panel = ColourSetting::Panel;
        let bar = ColourSetting::Bar;
        for (key, hue) in [(panel, 0.75), (bar, 0.5)] {
            key.put(&mut st.cfg, "#000000".into());
            let hex = key.adjust(&mut st, 0, hue);
            key.put(&mut st.cfg, hex);
            st.retain_current_colour_edits();
        }
        panel.put(&mut st.cfg, "#ffffff".into());
        st.retain_current_colour_edits();
        panel.put(&mut st.cfg, "#000000".into());
        st.retain_current_colour_edits();
        assert_eq!(panel.channels(&st), (0., 0., 0.));
        assert_eq!(bar.channels(&st), (180., 0., 0.));

        // A theme or workspace transaction can replace the full context
        // without changing the saved hex. Its old transient intent must go.
        let before = st.cfg.clone();
        st.clear_colour_edits();
        assert!(st.cfg == before);
        assert_eq!(bar.channels(&st), (0., 0., 0.));
    }
    #[test]
    fn mixer_actions_bind_exact_flow_id_generation_and_explicit_routing_opt_in(){
        use os::audio::{Device,EndpointKind,Session};
        let mut st=State::new(Config::default(),os::util::SystemLook{dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En});
        let d=|id:&str|Device{id:id.into(),name:"same name".into(),headphones:false};
        st.sound.devices=vec![d("speaker-a"),d("speaker-b")];
        st.sound.inputs=vec![d("mic-a")];
        st.sound.device="speaker-b".into();st.sound.input="mic-a".into();
        st.sound.routing=true;
        st.sound.sessions=vec![Session{exe:"app.exe".into(),volume:0.5,muted:false,playing:true,output:Some("speaker-b".into())}];
        let edit=|st:&State,choice|match st.sound_edit(choice){Act::SoundControl(e)=>e,_=>unreachable!()};
        let menu=edit(&st,SoundChoice::EndpointMenu(EndpointKind::Output,true));
        let route=edit(&st,SoundChoice::AppMenu("app.exe".into(),true));
        assert!(st.sound_control_current(&menu));
        assert!(!st.sound_control_current(&route));
        assert_eq!(st.sound.sessions[0].output.as_deref(),Some("speaker-b"));
        st.retire_sound_controls();st.sound_endpoint_menu=Some(EndpointKind::Output);
        assert!(!st.sound_control_current(&menu));
        let a=edit(&st,SoundChoice::Endpoint(EndpointKind::Output,"speaker-a".into()));
        let b=edit(&st,SoundChoice::Endpoint(EndpointKind::Output,"speaker-b".into()));
        let wrong=edit(&st,SoundChoice::Endpoint(EndpointKind::Input,"speaker-a".into()));
        assert!(st.sound_control_current(&a)&&st.sound_control_current(&b));
        assert!(!st.sound_control_current(&wrong));
        let key=|e:SoundEdit|crate::search_identity::activation_key(&Act::SoundControl(e),None);
        assert_ne!(key(a.clone()),key(b));
        let mut incoming=st.sound.clone();incoming.volume=0.25;incoming.sessions[0].muted=true;
        assert!(!st.sound_controls_changed(&incoming));
        incoming.devices[0].id="replacement".into();
        assert!(st.sound_controls_changed(&incoming));
        st.retire_sound_controls();st.sound=incoming;
        st.sound_endpoint_menu=Some(EndpointKind::Output);
        assert!(!st.sound_control_current(&a));
        let replacement=edit(&st,SoundChoice::Endpoint(EndpointKind::Output,"replacement".into()));
        assert!(st.sound_control_current(&replacement));
        assert_ne!(key(a),key(replacement));
        st.cfg.general.show_app_audio_routing=true;st.retire_sound_controls();
        let route=edit(&st,SoundChoice::AppMenu("app.exe".into(),true));
        assert!(st.sound_control_current(&route));
        st.retire_sound_controls();st.app_output_menu=Some("app.exe".into());
        let target=edit(&st,SoundChoice::AppRoute("app.exe".into(),Some("replacement".into())));
        assert!(st.sound_control_current(&target));
        st.cfg.general.show_app_audio_routing=false;st.retire_sound_controls();
        assert!(!st.sound_control_current(&target));
        assert_eq!(st.sound.sessions[0].output.as_deref(),Some("speaker-b"));
    }
    #[test]
    fn cached_pin_cannot_launch_a_known_duplicate_omitted_from_cold_partial_catalogue(){
        let mut st=State::new(Config::default(),os::util::SystemLook{dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En});
        assert!(st.apps.is_empty());
        st.observe_catalog_authority(HashSet::from(["same".into()]),true,false);
        assert!(!st.catalog_id_unambiguous("SAME"));
        assert!(st.catalog_id_unambiguous("unknown-manual-pin"));
        assert_eq!(st.catalog_window_owner(22,"SAME","fallback.exe".into()),"smooth:unresolved-window:22");
        assert_eq!(st.catalog_window_owner(23,"","same".into()),"smooth:unresolved-window:23");
        assert_eq!(st.catalog_window_owner(24,"other","ordinary.exe".into()),"ordinary.exe");
        st.observe_catalog_authority(HashSet::new(),true,true);
        assert!(!st.catalog_id_unambiguous("same"));
        assert!(st.catalog_partial&&st.catalog_native_partial);
        // Full enumerations are still not repair authority if identities conflict.
        st.observe_catalog_authority(HashSet::from(["same".into()]),false,true);
        assert!(st.catalog_partial&&st.catalog_native_partial);
        assert!(!st.catalog_id_unambiguous("same"));
        st.observe_catalog_authority(HashSet::new(),false,true);
        assert!(st.catalog_id_unambiguous("same"));
        assert!(!st.catalog_partial&&!st.catalog_native_partial);
    }
    #[test]
    fn native_taskbar_alias_survives_unavailable_steam_without_persisted_repairs(){
        use smooth_core::pins::ReadStatus;
        let mut st=State::new(Config::default(),os::util::SystemLook{dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En});
        st.cfg.bar.native_taskbar_pins=true;
        st.catalog_partial=true;
        st.catalog_native_partial=true;
        let exe=r"C:\Mock\tool.exe";
        st.apps.push(os::apps::App{id:"Current".into(),target:exe.into(),..Default::default()});
        let before=st.cfg.clone();
        st.accept_native_taskbar(vec![(r"C:\Mock\tool.lnk".into(),exe.into())],ReadStatus::Read);
        assert_eq!(st.taskbar_pins,[r"C:\Mock\tool.lnk"]);
        st.catalog_native_partial=false;
        st.rebuild_native_taskbar();
        assert_eq!(st.taskbar_pins,["Current"]);
        assert_eq!(st.cfg,before);
        assert!(st.reconciled_start_config().is_none());
    }
    #[test]
    fn unresolved_window_is_never_an_idle_pin() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: false, animations: false, h24: true, language: smooth_core::config::Lang::En });
        st.cfg.bar.native_start_pins = false;
        st.cfg.bar.native_taskbar_pins = false;
        let id = "smooth:unresolved-window:45";
        let before = st.cfg.clone();
        let mut cfg = before.clone();
        assert!(!st.change_dock_pin(&mut cfg, id, true));
        st.change_start_pin(&mut cfg, id, true);
        assert_eq!(cfg, before);
        st.cfg.bar.pins = Some(vec![id.into(), "other".into()]);
        assert_eq!(st.effective_pins(), vec!["other"]);
        assert!(st.icon(id).is_none() && !st.wanted.borrow().contains(id));
    }
    #[test]
    fn selected_app_icon_falls_back_to_exact_original_without_old_pixels_or_repeat_loads(){
        let mut st=State::new(Config::default(),os::util::SystemLook{dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En});
        let id="fixture.app";let other="other.app";let old=r"C:\Pictures\old.png";let next=r"C:\Pictures\new.ico";
        st.apps=vec![os::apps::App{id:id.into(),name:"Same name".into(),..Default::default()},os::apps::App{id:other.into(),name:"Same name".into(),..Default::default()}];
        let native=Bitmap::new(1,1,vec![1,2,3,255]);let custom=Bitmap::new(1,1,vec![4,5,6,255]);let wrong=Bitmap::new(1,1,vec![7,8,9,255]);
        st.icons.borrow_mut().extend([(id.into(),Some(native.clone())),(old.into(),Some(custom.clone())),(other.into(),Some(wrong.clone()))]);
        st.cfg.bar.icons.insert(id.into(),old.into());
        assert!(Rc::ptr_eq(&st.app_icon(id).unwrap(),&custom));assert!(st.wanted.borrow().is_empty());
        let chosen=st.cfg.bar.icons.clone();st.icons.borrow_mut().remove(old);
        assert!(Rc::ptr_eq(&st.app_icon(id).unwrap(),&native));assert!(st.wanted.borrow().contains(old));assert_eq!(st.cfg.bar.icons,chosen);
        // Negative/inflight cache entries use the old loader policy. They do
        // not start a new poll or continue to show an earlier chosen bitmap.
        st.wanted.borrow_mut().clear();st.icons.borrow_mut().insert(old.into(),None);
        assert!(Rc::ptr_eq(&st.app_icon(id).unwrap(),&native));assert!(st.wanted.borrow().is_empty());
        st.icons.borrow_mut().insert(old.into(),Some(custom.clone()));st.cfg.bar.icons.insert(id.into(),next.into());
        assert!(Rc::ptr_eq(&st.app_icon(id).unwrap(),&native));assert!(st.wanted.borrow().contains(next));assert!(!st.wanted.borrow().contains(old));
        st.wanted.borrow_mut().clear();st.icons.borrow_mut().insert(next.into(),None);st.icons.borrow_mut().remove(id);
        assert!(st.app_icon(id).is_none());assert!(st.wanted.borrow().contains(id));assert!(!st.wanted.borrow().contains(other));
        assert_eq!(st.cfg.bar.icons[id],next);assert_eq!(st.app_name(id),"Same name");
        // An ambiguous raw catalogue ID grants neither selected nor own
        // fallback artwork for another launcher sharing that ID.
        st.wanted.borrow_mut().clear();st.apps.push(os::apps::App{id:id.into(),name:"Another launcher".into(),..Default::default()});
        assert!(st.app_icon(id).is_none());assert!(st.wanted.borrow().is_empty());assert_eq!(st.cfg.bar.icons[id],next);
        st.apps.pop();st.cfg.bar.icons.remove(id);st.icons.borrow_mut().insert(id.into(),Some(native.clone()));
        assert!(Rc::ptr_eq(&st.app_icon(id).unwrap(),&native));
    }
    #[test]
    fn unresolved_saved_pin_does_not_fall_back_to_generic_app_launch() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: false, animations: false, h24: true, language: smooth_core::config::Lang::En });
        st.cfg.bar.native_start_pins = false;
        st.cfg.bar.native_taskbar_pins = false;
        st.cfg.bar.pins = Some(vec!["Chrome.Profile".into(), "Chrome".into()]);
        st.cfg.bar.exclude_dock_pin("Chrome.Profile".into());
        st.apps.push(os::apps::App { id: "Chrome".into(), ..Default::default() });
        assert!(matches!(st.browser_launch("Chrome.Profile"), os::apps::ProfileLaunch::Blocked));
        assert!(matches!(st.browser_launch("Chrome"), os::apps::ProfileLaunch::NotProfile));
        let before = st.cfg.clone();
        st.accept_native_taskbar_profiles(vec![], smooth_core::pins::ReadStatus::Partial, Default::default());
        assert_eq!(st.cfg, before);
        assert!(st.cfg.bar.dock_pin_excluded("Chrome.Profile"));
    }
    #[test]
    fn a_hidden_subscription_event_is_not_in_the_agenda_or_next_pill() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En });
        let d = Date::new(2026, 12, 24);
        st.now = d.at(11 * 60);
        let key = EventKey { source: 1, uid: "a".into(), occurrence: None };
        st.events = vec![Event { title: "Preview".into(), place: String::new(), link:None, start: d.at(690), end: d.at(720), start_utc: None, all_day: false, key: Some(key.clone()) }];
        st.own = vec![OwnEvent::on_day("Preview".into(),d,Some(690))];
        assert_eq!(st.agenda(d).len(), 2);
        assert_eq!(st.next_event(), Some(smooth_core::calendar_entries::Upcoming::Synced(0)));
        st.hidden_events.push(HiddenEvent { key, label: "Preview".into() });
        let v = st.agenda(d);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].own, Some(0));
        assert_eq!(st.next_event(), Some(smooth_core::calendar_entries::Upcoming::Own(0)));
        st.hidden_events.clear();
        assert_eq!(st.agenda(d).len(), 2);
    }
    #[test]
    fn notification_focus_never_uses_an_unrelated_active_app() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En });
        let win = |hwnd, aumid: &str, minimized| os::wins::Win {
            hwnd, title: String::new(), aumid: aumid.into(), exe: String::new(), pid: 1, minimized, extent: (800, 600), monitor: 1,
        };
        st.wins = vec![win(11, "other", false), win(12, "codex", true), win(13, "codex", false)];
        st.active = 11;
        assert!(st.tasks.is_empty());
        assert_eq!(st.focus_app_window("Codex"), Some(13));
        st.active = 13;
        assert_eq!(st.focus_app_window("codex"), Some(13));
        st.active = 11;
        st.wins.pop();
        assert_eq!(st.focus_app_window("codex"), Some(12));
        assert_eq!(st.focus_app_window("missing-app"), None);
    }
    #[test]
    fn transparent_tint_keeps_independent_blur() {
        let mut c=Config::default();
        SettingSlider::BarBlur.put(&mut c,18);
        SettingSlider::BarTransparency.put(&mut c,100);
        assert_eq!((c.bar.background_opacity,c.bar.background_blur),(0,18));
        SettingSlider::BarBlur.put(&mut c,0);
        assert_eq!(c.bar.background_opacity,0);
    }
    #[test]
    fn a_second_screen_shows_what_is_on_it() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En });
        st.main = 1;
        for (hwnd, id, monitor) in [(10, "a", 1), (11, "a", 2), (12, "b", 1)] {
            st.wins.push(os::wins::Win { extent:(1920,1080), hwnd, title: "x".into(), aumid: id.into(), exe: String::new(), pid: 1, minimized: false, monitor });
            st.owner.insert(hwnd, id.into());
        }
        let task = |id: &str, windows: &[isize], pinned| Task { id: id.into(), windows: windows.to_vec(), pinned };
        st.tasks = vec![task("pin", &[], true), task("a", &[10, 11], false), task("b", &[12], false)];
        let shown = |st: &State, m| st.tasks_on(m).iter().map(|t| format!("{}{}", t.id, t.windows.len())).collect::<Vec<_>>().join(" ");
        let windows = |st: &State, id, m| st.windows_on(id, m).iter().map(|w| w.hwnd).collect::<Vec<_>>();
        assert_eq!((shown(&st, 1), shown(&st, 2)), ("pin0 a2 b1".into(), "pin0 a2 b1".into()));
        st.display_profiles.replace(vec![(1,"first".into()),(2,"second".into())]);
        st.cfg.bar.displays.insert("second".into(),smooth_core::config::DisplayPanels::apps_and_time());
        assert_eq!(shown(&st,2),shown(&st,1),"PR #7 mirroring includes pins and remote windows");
        assert_eq!(windows(&st,"a",2),[10,11]);
        st.cfg.bar.displays.get_mut("second").unwrap().local_apps=true;
        assert_eq!(shown(&st,2),"a1");
        assert_eq!(windows(&st,"a",2),[11]);
        assert!(windows(&st,"b",2).is_empty());
        st.cfg.bar.displays.get_mut("second").unwrap().hide_start=true;
        assert!(st.hide_start(2));assert!(!st.hide_start(1));assert!(st.time_only(2));
        assert!(!st.bar_shows(2,Island::Pill));assert!(st.bar_shows(1,Island::Pill));
        st.cfg.bar.all_screens=false;
        assert_eq!(shown(&st,2),shown(&st,1));assert!(!st.hide_start(2));
        st.cfg.bar.all_screens=true;
        st.cfg.bar.displays.clear();
        st.cfg.bar.apps_on = AppsOn::MainAndOwn;
        assert_eq!((shown(&st, 1), shown(&st, 2)), ("pin0 a2 b1".into(), "a1".into()));
        assert_eq!((windows(&st, "a", 1), windows(&st, "a", 2)), (vec![10, 11], vec![11]));
        assert!(windows(&st, "b", 2).is_empty(), "a hidden remote window is not a local target");
        st.cfg.bar.apps_on = AppsOn::Own;
        assert_eq!((shown(&st, 1), shown(&st, 2)), ("pin0 a1 b1".into(), "a1".into()));
        // With a single bar nothing may go missing.
        st.cfg.bar.all_screens = false;
        assert_eq!(shown(&st, 1), "pin0 a2 b1");
    }
    #[test]
    fn a_holiday_lasts_all_day() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En });
        let d = Date::new(2026, 12, 24);
        st.events = vec![Event { title: "Holiday".into(), place: String::new(), link:None, start: d.at(0), end: d.add(2).at(0), start_utc: None, all_day: true, key: None }];
        for day in [d, d.add(1)] {
            let v = st.agenda(day);
            assert_eq!((v.len(), v[0].start, v[0].end), (1, day.at(0), day.add(1).at(0)));
        }
        assert!(st.agenda(d.add(2)).is_empty());
    }
    #[test]
    fn private_messenger_preview_preserves_identity_without_message_data() {
        let mut st=State::new(Config::default(),os::util::SystemLook{dark:true,transparency:true,animations:false,h24:true,language:smooth_core::config::Lang::En});
        let mut n=os::notify::Note{id:9,arrival_ticks:10,at:1,app:"Telegram Desktop".into(),aumid:"Telegram.TelegramDesktop".into(),title:"Example".into(),body:"Login code 123456".into(),link:Some("https://example.org".into()),face:Some(smooth_core::toast::Face{path:"fixture-face".into(),round:true})};
        let key=n.key();
        assert!(st.present_note(&mut n));
        assert_eq!(n.body,"Login code 123456");
        st.cfg.alerts.mask_codes=true;
        assert_eq!(st.display_note(&n).body,"******");
        assert_eq!(n.body,"Login code 123456");
        assert_eq!(n.key(),key);
        st.cfg.alerts.mask_codes=false;
        st.cfg.alerts.messengers.insert("Telegram".into(),smooth_core::messenger::Preview::App);
        assert!(st.present_note(&mut n));
        assert!(n.link.is_none() && n.face.is_none() && !n.body.contains("123456"));
        assert_eq!(n.title,"Telegram");
        assert_eq!(n.key(),key);
        assert_eq!(n.app,"Telegram Desktop");
        assert_eq!(st.note_label(&n),"Telegram");
        st.cfg.alerts.messengers.insert("Telegram".into(),smooth_core::messenger::Preview::Off);
        assert!(!st.present_note(&mut n));
    }
    #[test]
    fn revoked_notifications_clear_native_cache_and_late_faces_but_keep_local_toast() {
        let mut st = State::new(Config::default(), os::util::SystemLook {
            dark: true, transparency: true, animations: false, h24: true, language: smooth_core::config::Lang::En,
        });
        let native = os::notify::Note { link:None, id: 7, app: "Fixture".into(), aumid: "fixture.native".into(),
            title: "Synthetic title".into(), body: "Synthetic body".into(), at: 1, arrival_ticks: 116444736010000000,
            face: Some(smooth_core::toast::Face { path: "synthetic-face".into(), round: false }) };
        st.notes_lease = Some(42);
        st.notes = vec![native.clone()];
        st.toast = Some(Toast { note: native.clone(), native_lease: Some(42), until: Instant::now(), to: To::Sender });
        let face_key = format!("{}synthetic-face", crate::icons::FACE);
        assert!(st.face_authorized(&face_key));
        st.icons.borrow_mut().insert(face_key.clone(), None);
        st.icons.borrow_mut().insert("synthetic-generic".into(), None);
        st.wanted.borrow_mut().insert(face_key.clone());
        st.revoke_native_notes();
        assert!(st.notes_denied && st.notes.is_empty() && st.notes_lease.is_none() && st.toast.is_none());
        assert!(!st.face_authorized(&face_key));
        assert!(!st.icons.borrow().contains_key(&face_key));
        assert!(!st.wanted.borrow().contains(&face_key));
        assert!(st.icons.borrow().contains_key("synthetic-generic"));
        // An old result already posted by a separate loader thread may arrive
        // after the same face path becomes visible under a completely new grant.
        st.notes_denied = false;
        st.notes_lease = Some(43);
        st.notes = vec![native];
        assert!(st.face_authorized(&face_key));
        assert!(!st.icon_result_authorized(&face_key, Some(42)));
        assert!(!st.icon_result_authorized(&face_key, None));
        assert!(st.icon_result_authorized(&face_key, Some(43)));
        assert!(st.icon_result_authorized("synthetic-generic", None));
        let local = os::notify::Note { link:None, id: 0, app: "Smooth".into(), aumid: String::new(),
            title: "Local result".into(), body: String::new(), at: 1, arrival_ticks: 0, face: None };
        st.toast = Some(Toast { note: local, native_lease: None, until: Instant::now(), to: To::Sender });
        st.revoke_native_notes();
        assert!(st.toast.is_some_and(|t| t.native_lease.is_none()));
    }

}
