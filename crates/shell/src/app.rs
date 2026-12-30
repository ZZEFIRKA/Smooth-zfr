//! The program: one thread that waits, hears what happened, changes the state and repaints
//! what the change touched. Between events it sleeps.
use crate::icons::FACE;
use crate::input_policy::HookPolicy;
use crate::jobs::{self, Link, Loader, Msg};
use crate::overlay::{in_the_middle, Overlay, Panel, Scene, Shown, Side, Slot};
use crate::state::*;
use crate::surface::{Place, Poke, LEAP};
use crate::update::Answer;
use crate::views::topic;
use crate::win::{self, Call, Ev};
use smooth_compose::{Bitmap, Gfx};
use smooth_core::agents::{Agent, Phase};
use smooth_core::color::{Color, Palette};
use smooth_core::config::{Agents, Config, Edge, Glass, Hide, Island, MotionSpeed, MotionStyle, Seat, Theme};
use smooth_core::edit::TextBox;
use smooth_core::i18n::tr;
use smooth_core::owned_data::{Kind as DataKind, OwnedData};
use smooth_core::idle_poll::{self, pin_refresh_request, LayoutLabel, PinDemand, TimerDemand};
use smooth_core::release::{Memory, News, Version};
use smooth_core::store::{self, KeptTimer};
use smooth_core::tray_menu::{self, Foreground, MenuFocus};
use smooth_core::usage::{self, Turn};
use smooth_core::{rect, Rect};
use smooth_motion::{Motion, Speed, Style};
use smooth_platform as os;
use smooth_platform::{audio, elevated_input, keys, media, net, notify, power, taskbar, tray, util, wins};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};
use windows::core::Result;
#[path = "tray_popup.rs"]
pub(crate) mod tray_popup;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Changes that revoke the original voice-widget geometry/visibility.
fn discord_voice_source_changed(old:&smooth_core::config::Bar,new:&smooth_core::config::Bar)->bool{
    let hidden=|b:&smooth_core::config::Bar|b.hidden_controls.iter().any(|k|k=="control:voice");
    let groups=|b:&smooth_core::config::Bar|b.tray_groups.iter().filter(|g|g.icons.iter().any(|k|k=="control:voice")).map(|g|(g.id,g.icons.clone())).collect::<Vec<_>>();
    old.discord_enabled!=new.discord_enabled||old.discord_mic!=new.discord_mic||old.discord_ears!=new.discord_ears
        ||old.discord_mode!=new.discord_mode||old.discord_voice_grouped!=new.discord_voice_grouped
        ||hidden(old)!=hidden(new)||groups(old)!=groups(new)||old.all_screens!=new.all_screens
        ||old.displays!=new.displays||old.order!=new.order||old.status_order!=new.status_order
        ||old.positions!=new.positions||old.edge!=new.edge||old.mount!=new.mount
}
#[test]
fn discord_origin_retirement_covers_voice_hide_mode_and_group_without_other_control_toggles(){
    let old=smooth_core::config::Bar::default();let mut new=old.clone();
    new.discord_mode=2;assert!(discord_voice_source_changed(&old,&new));new=old.clone();
    new.discord_voice_grouped=true;assert!(discord_voice_source_changed(&old,&new));new=old.clone();
    new.hidden_controls.push("control:voice".into());assert!(discord_voice_source_changed(&old,&new));new=old.clone();
    new.hidden_controls.push("control:weather".into());assert!(!discord_voice_source_changed(&old,&new));
}
/// The one legacy first-time detachment may happen only after a real
/// enabled control is recognized and no layout preference was already made.
/// Grouped Voice opts in to a new presentation, not an automatic move.
fn initial_discord_placement(b:&smooth_core::config::Bar,recognized:bool)->Option<bool>{
    if !recognized||b.discord_placed{return None;}
    let custom=b.discord_voice_grouped||!b.status_order.is_empty()
        ||b.displays.values().any(|p|p.status_order.as_ref().is_some_and(|o|!o.is_empty()))
        ||b.hidden_controls.iter().any(|k|k=="control:voice")
        ||b.tray_groups.iter().any(|g|g.icons.iter().any(|k|k=="control:voice"));
    Some(b.discord_mode==0&&!custom)
}
#[test]
fn discord_first_recognized_voice_never_overrides_custom_or_grouped_layout(){
    use smooth_core::{config::Config,status_order::Item};
    let mut c=Config::default();assert_eq!(initial_discord_placement(&c.bar,false),None);
    assert_eq!(initial_discord_placement(&c.bar,true),Some(true));
    c.bar.discord_voice_grouped=true;assert_eq!(initial_discord_placement(&c.bar,true),Some(false));
    c.bar.discord_voice_grouped=false;c.bar.hidden_controls.push("control:voice".into());
    assert_eq!(initial_discord_placement(&c.bar,true),Some(false));
    c.bar.hidden_controls.retain(|k|k!="control:voice");
    let d=c.bar.default_status_order();assert!(c.bar.status_order.move_before(&d,&[Item::Weather,Item::DiscordEars],&Item::DiscordEars,Some(&Item::Weather)));
    assert_eq!(initial_discord_placement(&c.bar,true),Some(false));
    c.bar.discord_placed=true;assert_eq!(initial_discord_placement(&c.bar,true),None);
}
fn f13_overlay_retirements(shown:&Shown,monitors:&[isize])->(bool,bool,bool){
    let changed=|p:&Panel|monitors.contains(&p.monitor);
    let disk=shown.panel.as_ref().is_some_and(|p|matches!(p.what,What::Settings(_))&&changed(p));
    let power=shown.menu.as_ref().is_some_and(|p|p.what==What::Menu(Menu::Power)&&changed(p));
    let search=shown.panel.as_ref().is_some_and(|p|p.what==What::Start&&changed(p));
    (disk,power,search)
}
#[test]
fn experimental_viewport_retires_only_the_affected_disk_or_hibernate_view(){
    let panel=|what,monitor|Panel{what,monitor,from:rect(0.,0.,1.,1.)};
    let mut shown=Shown{panel:Some(panel(What::Start,9)),menu:Some(panel(What::Menu(Menu::Power),4)),..Default::default()};
    assert_eq!(f13_overlay_retirements(&shown,&[9]),(false,false,true));
    assert_eq!(f13_overlay_retirements(&shown,&[4]),(false,true,false));
    assert_eq!(f13_overlay_retirements(&shown,&[3]),(false,false,false));
    shown.panel=Some(panel(What::Settings(Page::Bar),9));
    assert_eq!(f13_overlay_retirements(&shown,&[4,9]),(true,true,false));
}
/// Things that happen at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tick {BookSave, DragRestore, TouchHold, TouchFling,
    Outside,
    Minute,
    /// Live wall-clock seconds, separate from timer/music and minute workers.
    ClockSecond,
    DesktopIndex,
    Spotify,
    SpotifyVolumeExpiry,
    SpotifyVolumeDrag,
    MediaRefresh,
    /// Visual-only progress repaint or expiry; never requests media.
    PillProgress,
    PillMediaHover,
    MusicProgress,
    LostTrack,
    Inbox,
    Second,
    Stats,
    /// Something the pill shows has run out.
    Pill,
    StashCodes,
    WaveIdle,
    Windows,
    /// Is anything covering a screen?
    Look,
    Cover,
    StripCheck,
    Tip,
    /// The pointer left a preview.
    Unhover,
    /// Nothing has come of what was started.
    Passing,
    FocusRequest,
    /// Put what was chosen where the user was writing.
    Paste,
    /// The picture of a screenshot reaches the pill.
    Land,
    /// What is being dragged hangs straight again.
    Level,
    Reveal,
    /// Recheck a currently proved native move/size; no window enumeration.
    MoveSizeCheck,
    MoveSizeProbe,
    /// Is the window on the pointer still wanted there?
    Haul,
    /// Icons of what is being started hop again.
    Hop,
    Switcher,
    Apps,
    Files,
    Towns,
    Rescan,
    RadioBattery,
    BatteryReadAge,
    Pins,
    NativeStartEditor,
    Weather,
    Calendars,
    CalendarReminders,
    Github,
    Limits,
    Agents,
    /// Is there a new version?
    Update,
    /// What an update has left behind can go.
    Clean,
    Save,
    Restyle,
    StripStyle,
    Discord,
    GamePointer,
    KeyboardLayout,
    Display,
    Trim,
    /// The second click of a double click on a tray icon did not come.
    TrayClick,
    TrayToggle,
    /// Give a tray app time to take focus or finish exiting.
    TrayMenu,
    TrayPopup,
    TrayHandoff,
}

#[derive(Clone)]
struct TrayMenu {
    window: isize,
    uid: u32,
    pid: u32,
    callback: tray::CallbackIdentity,
    key: Option<String>,
    index:usize,
    registration:u64,
    generation: u64,
    monitor: isize,
    input: isize,
    in_panel: bool,
    focus: MenuFocus,
}

/// A current-time panel may be floating near the bar, centered, or grown
/// from an island. Use the same placement rules as Overlay and require the
/// exact rendered panel on the intended monitor, not merely an occupied slot.
fn clock_panel_visible<'a>(panel: &Panel, monitor: isize, surface: impl Fn(Slot) -> Option<&'a What>) -> bool {
    if panel.monitor != monitor || !matches!(panel.what, What::Home | What::Calendar) { return false; }
    // Home can be attached to its island or float. Only these current surfaces
    // are eligible, never a retiring visual or a replaced page.
    [Slot::Pop, Slot::Bar(Island::Pill)].into_iter().any(|slot| surface(slot) == Some(&panel.what))
}

/// A named display edit requires the actual current Settings sheet, not
/// merely an old Sheet visual still animating after close or navigation.
fn display_profile_sheet(panel:Option<&Panel>,monitor:isize,slot:Slot,rendered:Option<&What>,ready:bool,menu:bool)->bool {
    ready && !menu && slot==Slot::Sheet && panel.is_some_and(|p|
        p.monitor==monitor && matches!(p.what,What::Settings(_)) && rendered==Some(&p.what))
}

#[cfg(test)]
#[test]
fn display_edit_rejects_retiring_or_unrelated_settings_surfaces() {
    let p=Panel{what:What::Settings(Page::Bar),monitor:11,from:Rect::default()};
    let other=What::Settings(Page::General);
    assert!(display_profile_sheet(Some(&p),11,Slot::Sheet,Some(&p.what),true,false));
    assert!(!display_profile_sheet(None,11,Slot::Sheet,Some(&p.what),true,false));
    assert!(!display_profile_sheet(Some(&p),12,Slot::Sheet,Some(&p.what),true,false));
    assert!(!display_profile_sheet(Some(&p),11,Slot::Pop,Some(&p.what),true,false));
    assert!(!display_profile_sheet(Some(&p),11,Slot::Sheet,Some(&other),true,false));
    assert!(!display_profile_sheet(Some(&p),11,Slot::Sheet,Some(&p.what),false,false));
    assert!(!display_profile_sheet(Some(&p),11,Slot::Sheet,Some(&p.what),true,true));
    // Settings search can legitimately expose the exact Bar control from
    // another Settings page. The action itself is separately re-proved.
    let search=Panel{what:other,monitor:11,from:Rect::default()};
    assert!(display_profile_sheet(Some(&search),11,Slot::Sheet,Some(&search.what),true,false));
}

#[cfg(test)]
mod clock_tests {
    use super::*;

    #[test]
    fn actual_floating_clock_panel_keeps_seconds_when_status_clock_is_hidden() {
        for what in [What::Home, What::Calendar] {
            let panel = Panel { what: what.clone(), monitor: 12, from: Rect::default() };
            // No bar-clock surfaces are present. A live matching Pop alone
            // enables seconds, but a Sheet/replaced panel cannot stand in.
            assert!(clock_panel_visible(&panel, 12, |slot| (slot == Slot::Pop).then_some(&what)));
            assert!(clock_panel_visible(&panel, 12, |slot| (slot == Slot::Bar(Island::Pill)).then_some(&what)));
            assert!(!clock_panel_visible(&panel, 12, |slot| (slot == Slot::Sheet).then_some(&what)));
            let other = What::Start;
            assert!(!clock_panel_visible(&panel, 12, |slot| (slot == Slot::Pop).then_some(&other)));
            assert!(!clock_panel_visible(&panel, 13, |slot| (slot == Slot::Pop).then_some(&what)));
            assert!(!clock_panel_visible(&panel, 12, |_| None));
        }
        let no_clock = Panel { what: What::Start, monitor: 12, from: Rect::default() };
        assert!(!clock_panel_visible(&no_clock, 12, |_| Some(&no_clock.what)));
    }
}

/// After this many failures the taskbar comes back while we keep trying.
const GIVE_BACK: u32 = 3;
/// How long a login code is offered.
const CODE: Duration = Duration::from_secs(45);
/// How often to look for a new version, in milliseconds.
const LOOK: u64 = 6 * 60 * 60_000;

#[derive(Debug)]
struct NativeEditorWatch {
    started: Instant,
    seen: bool,
}
fn native_editor_finished(seen: &mut bool, elapsed: Duration, native_foreground: bool) -> bool {
    if native_foreground { *seen = true; }
    // Observe the real Start window leaving the foreground. If the shortcut
    // did not open it, or it remains open for several minutes, stop watching;
    // ordinary live polling and opening Smooth Start still refresh the source.
    (!native_foreground && (*seen || elapsed >= Duration::from_secs(8)))
        || elapsed >= Duration::from_secs(180)
}

#[test]
fn native_edit_followup_refresh_is_coalesced_even_if_native_follow_is_disabled() {
    let mut queued = false;
    assert_eq!(pin_refresh_request(true, &mut queued, true, false), None);
    assert!(queued);
    assert_eq!(pin_refresh_request(true, &mut queued, true, false), None);
    assert_eq!(pin_refresh_request(false, &mut queued, false, false), Some(true));
    assert!(!queued);
    assert_eq!(pin_refresh_request(false, &mut queued, false, false), None);
    assert_eq!(pin_refresh_request(false, &mut queued, false, true), Some(false));
}
fn native_start_host(path: &std::path::Path, windows: &std::path::Path) -> bool {
    let Some(parent) = path.parent() else { return false };
    let Some(package) = parent.file_name().and_then(|s| s.to_str()) else { return false };
    path.file_name().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("StartMenuExperienceHost.exe"))
        && package.to_ascii_lowercase().starts_with("microsoft.windows.startmenuexperiencehost_")
        && parent.parent().is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(&windows.join("SystemApps").to_string_lossy()))
}

#[test]
fn native_start_watch_is_bounded_and_refreshes_only_after_closure_or_timeout() {
    let mut seen = false;
    assert!(!native_editor_finished(&mut seen, Duration::from_millis(250), false));
    assert!(!seen);
    assert!(!native_editor_finished(&mut seen, Duration::from_secs(1), true));
    assert!(seen);
    assert!(!native_editor_finished(&mut seen, Duration::from_secs(30), true));
    assert!(native_editor_finished(&mut seen, Duration::from_secs(31), false));
    let mut unseen = false;
    assert!(native_editor_finished(&mut unseen, Duration::from_secs(8), false));
    assert!(!unseen);
    assert!(native_editor_finished(&mut seen, Duration::from_secs(180), true));
}

#[test]
fn native_start_host_path_is_restricted_to_windows_systemapps() {
    use std::path::Path;
    let root = Path::new(r"C:\Windows");
    assert!(native_start_host(Path::new(r"c:\WINDOWS\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe"), root));
    assert!(!native_start_host(Path::new(r"C:\Other\SystemApps\Microsoft.Windows.StartMenuExperienceHost_demo\StartMenuExperienceHost.exe"), root));
    assert!(!native_start_host(Path::new(r"C:\Windows\SystemApps\OtherPackage\StartMenuExperienceHost.exe"), root));
    assert!(!native_start_host(Path::new(r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_demo\Other.exe"), root));
}

/// Unknown or changing foreground is not proof that the native editor
/// closed. The ordinary bounded watcher still uses the positive observation.
fn native_start_foreground_proof() -> Option<bool> {
    let root=std::env::var_os("SystemRoot")?;
    let front=wins::foreground();
    if front==0{return None;}
    let pid=wins::pid(util::hwnd(front));
    if pid==0{return None;}
    let path=util::process_path(pid)?;
    let native=native_start_host(std::path::Path::new(&path),std::path::Path::new(&root));
    (wins::foreground()==front && wins::pid(util::hwnd(front))==pid).then_some(native)
}
fn native_start_foreground() -> bool {native_start_foreground_proof()==Some(true)}


/// A pointer opening a panel does not need a foreground window, except when the panel
/// immediately accepts text (Start or the clipboard search). The switcher uses its own key hook.
fn takes_keyboard(what: &What, keyboard: bool) -> bool {
    !matches!(what, What::Switcher) && (keyboard || matches!(what, What::Start | What::Notebook | What::Clips | What::Welcome(_)))
}

/// In a game, the input HWND is deliberately hidden on every screen with no requested panel.
/// Only a keyboard request for a panel or menu on this monitor may reveal it early.
fn game_input_hidden(game: bool, covered: bool, panel: bool, menu: bool, cargo: bool) -> bool {
    game && covered && !panel && !menu && !cargo
}

struct SwitchFocusReturn {
    scope:crate::switch_session::CancelFocus,
    holder:wins::WindowBirth,
    source:wins::WindowBirth,
    raw:isize,
    monitor:isize,
}

/// Settings are intentionally left open when the user switches apps.
fn transient_panel(panel: Option<&What>) -> bool {
    panel.is_some_and(|p| !matches!(p, What::Settings(_) | What::Welcome(_) | What::Switcher))
}

fn monitor_point(origin: (i32, i32), size: (i32, i32), at: (i32, i32)) -> Option<(i32, i32)> {
    let x = at.0.checked_sub(origin.0)?;
    let y = at.1.checked_sub(origin.1)?;
    (x >= 0 && x < size.0 && y >= 0 && y < size.1).then_some((x, y))
}

fn receiver_battery_deadline(started: Instant, now: Instant) -> Option<Instant> {
    started.checked_add(Duration::from_secs(90)).filter(|expires| *expires > now)
}

#[test]
fn delayed_receiver_reading_expires_from_scan_start_not_delivery() {
    let started = Instant::now();
    let deliver_after_close = started + Duration::from_secs(89);
    assert_eq!(receiver_battery_deadline(started, deliver_after_close), Some(started + Duration::from_secs(90)));
    assert!(receiver_battery_deadline(started, started + Duration::from_secs(90)).is_none());
    assert!(receiver_battery_deadline(started, started + Duration::from_secs(120)).is_none());
}

fn new_outside_press(previous: u8, down: u8, inside: bool, dragging: bool) -> bool {
    down & !previous != 0 && !inside && !dragging
}

/// Settings is an intentional long-lived sheet, not a transient popup.
/// Preserve its session through overlay recreation without going through the
/// normal open/prepare path (which resets drafts and may commit the old caret).
type SettingsResume = smooth_core::settings_display::Session<Page,Field>;

/// Suspension is not a completed slider gesture or an edit blur. Keep the
/// exact text/caret/selection in drafts without modifying persisted Config.
fn suspend_settings_edit(st:&mut State) {
    st.settings_scale=None;
    st.field=None;
    st.settings_choice=None;
}
fn apply_settings_resume(st:&mut State, ready:&smooth_core::settings_display::Restored<Page,Field>) {
    st.monitor=ready.placement.monitor;
    st.settings_at=ready.placement.anchor.map(|(x,y)|(ready.placement.monitor,x,y));
    st.field=ready.field;
}

#[test]
fn settings_rebuild_keeps_uncommitted_draft_caret_and_cancels_provisional_scale() {
    use smooth_core::settings_display::{self,Display,Saved,Session};
    let mut st=State::new(Config::default(),util::SystemLook{dark:true,transparency:true,animations:false,h24:true,language:smooth_core::config::Lang::En});
    st.cfg.general.name="Saved".into();
    let draft=TextBox{text:"Uncommitted name".into(),caret:3,anchor:9,preedit:None};
    st.drafts.insert(Field::Name,draft.clone());
    st.field=Some(Field::Name);
    st.settings_scale=Some(137);
    let cfg=st.cfg.clone();
    let session=Session{page:Page::General,placement:Saved{display:Display{id:2,name:"DISPLAY2".into(),primary:false},
        anchor:Some((0.85,0.75)),scroll:179.0},field:st.field,had_keyboard:true,previous_foreground:44,previous_pid:7};
    suspend_settings_edit(&mut st);
    assert_eq!(st.settings_scale,None);
    assert_eq!(st.field,None);
    assert_eq!(st.cfg,cfg);
    assert_eq!(st.drafts.get(&Field::Name),Some(&draft));
    let new_displays=[Display{id:7,name:"DISPLAY2".into(),primary:false}];
    let ready=settings_display::finish(&session,&new_displays,44,7,false,true).unwrap();
    apply_settings_resume(&mut st,&ready);
    assert_eq!(st.monitor,7);
    assert_eq!(st.settings_at,Some((7,0.85,0.75)));
    assert_eq!(st.field,Some(Field::Name));
    assert_eq!(st.drafts.get(&Field::Name),Some(&draft));
    assert_eq!(st.cfg,cfg);
    let passive=settings_display::finish(&session,&new_displays,91,9,false,true).unwrap();
    apply_settings_resume(&mut st,&passive);
    assert_eq!(st.field,None);
    assert_eq!(st.drafts.get(&Field::Name),Some(&draft));
    assert_eq!(st.cfg,cfg);
}

#[derive(Clone,Copy,PartialEq,Eq)]
enum ConfigFlush { Scheduled, Explicit, Final }

/// What must be written to disk.
#[derive(Default)]
pub struct Unsaved {
    pub config: bool,
    pub todos: bool,
    pub own: bool,
    pub stash: bool,
    pub screen: bool,
    pub opens: bool,
}

/// Something is being started. Until its window comes, the keyboard stays where it was, and that may be
/// with us. Windows lets the new window have it only sometimes: not after the next key, and that is
/// already the release of Enter; and not if a program hands the work to a copy that is running, as browsers do.
struct Passing {
    /// Who had the keyboard at the start, and who gets it back if nothing comes.
    holder: isize,
    before: isize,
    /// The windows that were open then.
    known: Vec<isize>,
}

/// A recent *explicit* user request, separate from a generic URL/file launch. In particular,
/// an unsolicited dialog from another process cannot consume this request or get the focus.
struct FocusRequest {
    serial: u64,
    holder: isize,
    previous: isize,
    target: FocusTarget,
    profile: Option<os::apps::BrowserProfile>,
    /// A denied tray callback gets only the normal, exact-owner path; never
    /// goes through the initial compatibility/synthetic activation branch.
    tray: Option<TrayFocusLease>,
    completed_switch: Option<crate::switch_session::FocusLease>,
    until: Instant,
    attempts: u8,
}

struct TrayFocusLease {
    key: tray_popup::ClickKey,
    owner: tray::PopupOwner,
    window: wins::TrayWindow,
    catalog:CatalogFocus,
    app_id:String,
    executable:String,
    holder:isize,
    stamp:u32,
    previous:Option<wins::TrayReturn>,
}

/// The exact native denied result, never merely a failed foreground grant,
/// and only an actual pointer left click (not a right/double/key/UIA action).
fn tray_denied_click(c:tray::Click,d:tray::Delivery,keyboard:bool)->bool {
    !keyboard&&c==tray::Click::Left&&d==tray::Delivery::AccessDenied
}
fn tray_attempt_current(initial:bool,holder:isize,input:isize,foreground:isize,same_input:bool)->bool {
    same_input&&holder!=0&&foreground==holder&&(initial||holder==input)
}
fn tray_ordinary_executable(exe:&str,id:&str)->bool {
    if exe.is_empty()||id.is_empty()||id.starts_with("smooth:unresolved-window:"){return false;}
    let Some(name)=exe.rsplit(['\\','/']).next() else{return false;};
    // No browser-profile guess from a global tray icon. Reject ordinary
    // browser hosts as well as the separately checked profile catalog.
    !["chrome.exe","msedge.exe","msedgewebview2.exe","brave.exe","firefox.exe","opera.exe","opera_gx.exe",
        "vivaldi.exe","chromium.exe","waterfox.exe","librewolf.exe","thorium.exe","floorp.exe","arc.exe",
        "iexplore.exe","yandex.exe","browser.exe"].iter().any(|e|name.eq_ignore_ascii_case(e))
}

/// A task or search result may identify a hosted Store app by its content
/// PID, while activation must use the frame HWND's actual owning PID. Keep
/// both identities, plus the monitor if the rendered task was monitor-local.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CatalogFocus {
    listed_pid: u32,
    raw_pid: u32,
    monitor: Option<isize>,
}
impl CatalogFocus {
    fn new(listed_pid: u32, raw_pid: u32, monitor: Option<isize>) -> Option<Self> {
        (listed_pid != 0 && raw_pid != 0 && monitor != Some(0)).then_some(Self { listed_pid, raw_pid, monitor })
    }
    fn accepts(self, listed_matches: bool, raw_pid: u32, monitor_matches: bool) -> bool {
        listed_matches && raw_pid == self.raw_pid && (self.monitor.is_none() || monitor_matches)
    }
    fn live(self, handle: isize) -> bool {
        let listed_matches = wins::matches_listed_pid(handle, self.listed_pid);
        let monitor_matches = self.monitor.is_some_and(|monitor| wins::on_monitor(handle, monitor));
        self.accepts(listed_matches, wins::pid(util::hwnd(handle)), monitor_matches)
    }
}

/// A live window with unreadable executable and AUMID is still a task.
fn task_window_owner(st: &State, w: &wins::Win, apps: &[(&str, &str)]) -> String {
    if w.aumid.is_empty() && w.exe.is_empty() {
        // An empty shared ID would merge unrelated windows into one blank
        // tile. Listed PID is already in this enumeration's window receipt:
        // a recycled HWND now belonging to another listed process must not
        // resolve an old tile. This is not a launcher or usage identity.
        return format!("smooth:unresolved-window:{}:{}", w.hwnd, w.pid);
    }
    let id = if st.known_browser_profile(&w.aumid) {
        // Keep ambiguous profiles available as neutral running-only items,
        // not as a guessed browser-wide application.
        st.browser_window_owner(w).unwrap_or_else(|| format!("smooth:unresolved-window:{}", w.hwnd))
    } else {
        smooth_core::tasks::match_app(&w.aumid, &w.exe, apps).map(|i| &st.apps[i])
            .filter(|a| !st.browser_profiles.claimed(&a.id) && !a.browser_profile_hint())
            .map(|a| a.id.clone()).unwrap_or_else(|| if !w.exe.is_empty() { w.exe.clone() } else { w.aumid.clone() })
    };
    st.catalog_window_owner(w.hwnd, &w.aumid, id)
}

/// The screen-time store can only attribute time to an actual app ID.
fn task_usage_owner(owner: Option<&String>) -> String {
    owner.filter(|id| !unresolved_window(id)).cloned().unwrap_or_default()
}

enum FocusTarget {
    Window { handle: isize, pid: u32, catalog: Option<CatalogFocus> },
    App { id: String, known: Vec<isize>, flashed: Option<isize> },
}

impl FocusRequest {
    fn still_ours(&self, foreground: isize) -> bool {
        foreground != 0 && (foreground == self.holder || foreground == self.previous)
    }

    fn focused_holder(&self, foreground: isize) -> Option<isize> {
        (foreground != 0 && self.holder == foreground).then_some(foreground)
    }
}

fn launched_window_matches(id: &str, known: &[isize], flashed: Option<isize>, handle: isize, owner: &str, aumid: &str, exe: &str) -> bool {
    (flashed == Some(handle) || !known.contains(&handle))
        && [owner, aumid, exe].into_iter().any(|identity| !identity.is_empty() && id.eq_ignore_ascii_case(identity))
}

pub struct Services {
    pub audio: Sender<audio::Cmd>,
    pub media: Sender<media::Cmd>,
    media_refresh: media::RefreshGate,
    pub net: Sender<net::Cmd>,
    pub radio_devices: crate::headsetcontrol::Worker,
    pub notes: Option<notify::Worker>,
    pub note_dismissals: notify::Dismissals,
    notes_generation: smooth_core::notification_access::DemandEpoch,
    notes_prompted: bool,
    pub light: power::Controller,
    power_reader: jobs::PowerReader,
    pub stats: Sender<jobs::StatsRequest>,
    pub clips: jobs::ClipboardWorker,
    pub loader: Loader,
}

/// How it was started.
#[derive(Clone, Copy, Default)]
pub struct Run {
    /// Beside the Windows taskbar: no keys taken, nothing hidden.
    pub trial: bool,
    /// Never take the keyboard; for automatic checks.
    pub hands_off: bool,
    /// Only on these screens: the first is bit 0. None of them means whatever the settings say.
    pub screens: u32,
}

impl Run {
    /// A trial or hands-off diagnostic copy must not replace executables,
    /// consume the normal update memory, or launch a background update check.
    fn updates_allowed(self) -> bool { crate::update::runtime_updates_allowed(self.trial, self.hands_off) }
    /// Both a trial and a hands-off diagnostic must never install a keyboard hook.
    fn hook_keys_allowed(self) -> bool { !self.trial && !self.hands_off }
}

#[test]
fn updater_is_disabled_in_trial_and_hands_off_modes() {
    for (trial, hands_off, allowed) in [(false, false, true), (true, false, false),
        (false, true, false), (true, true, false)] {
        let run = Run { trial, hands_off, screens: 0 };
        assert_eq!(run.updates_allowed(), allowed);
        assert_eq!(run.hook_keys_allowed(), allowed);
    }
}

pub struct App {
    pub gfx: Rc<Gfx>,
    pub st: State,
    pub motion: Motion,
    pub run: Run,
    pub link: Link,
    rx: Receiver<Msg>,
    host: isize,
    pub to: Services,
    pub screens: Vec<Overlay>,
    pub shown: Shown,
    pub dirty: u32,
    timers: Vec<(Tick, Instant)>,
    pub unsaved: Unsaved,
    config_first_write: Option<smooth_core::config::ConfigWriteLease>,
    config_save_blocked: bool,
    config_retry: smooth_core::config_persistence::Retry,
    lister: wins::Lister,
    walls: HashMap<isize, Rc<Bitmap>>,
    /// How full each limit was at the last look: account, limit, length.
    used_up: HashMap<(String, String, i64), usage::Observation>,
    claude_access: jobs::ClaudeAccess,
    codex_access: jobs::ClaudeAccess,
    /// When T3 Code last wrote something.
    agents_at: Option<(u64, std::time::SystemTime)>,
    /// Continuous, successfully composed visible player demand (global media
    /// source; not whichever application happens to receive foreground).
    discord_at:Option<Instant>,
    spotify_visible:bool,
    spotify_transition:Option<media::RefreshTarget>,
    spotify_initial_queue:Option<u64>,
    spotify_library:crate::spotify::Cadence,
    // The pointer and the keyboard.
    pub hover: Option<(isize, Slot, Option<Place>)>,
    pub(crate) pill_hover_candidate:Option<crate::pill_hover::Candidate>,
    /// Where it is, on which input window.
    pub pointer: Option<(isize, f32, f32)>,
    /// Where the last event had it, on the desktop.
    pub last: (i32, i32),
    /// Parts of a volume wheel step not used yet.
    pub turned: i32,
    /// A separate short-lived wheel accumulator for Home's exact date grid.
    pub(crate) calendar_wheel: crate::input::CalendarWheel,
    pub(crate) touch: crate::input::TouchState,
    pub grab: crate::input::Grab,
    pub focus_tray: bool,
    pub(crate) status_focus_next: Option<crate::input::StatusFocus>,
    pub(crate) panel_merge_focus_next:Option<crate::input::PanelMergeFocus>,
    pub focus: Option<(isize, Slot, Place)>,
    pub focus_search: Option<crate::search_identity::PressKey>,
    pub search_menu_guard: Option<crate::search_identity::MenuGuard>,
    /// The panel was opened by pointing, so it leaves with the pointer and never takes the keyboard.
    pub soft: bool,
    /// Whose keyboard it was before a panel took it.
    before: isize,
    click_activation: Option<(isize, isize)>,
    /// A tray's physical borrow carries the original native window identity.
    click_tray_activation: Option<tray_popup::TrayBorrow>,
    tray_release:Option<win::NativeTrayUp>,
    tray_handoff: Option<tray_popup::TrayHandoff>,
    explorer_bar: Option<(isize, u32)>,
    active: bool,
    pub space_used:bool,
    pub last_ime:Option<(isize,i32,i32,i32)>,
    outside_buttons: u8,
    tray_menu: Option<TrayMenu>,
    bar_popup: Option<tray_popup::BarPopup>,
    passing: Option<Passing>,
    focus_request: Option<FocusRequest>,
    focus_serial: u64,
    elevated_broker: Option<elevated_input::Broker>,
    elevated_serial: u64,
    elevated_attempted: bool,
    elevated_probe: elevated_input::ForegroundProbe,
    elevated_owns_win: bool,
    elevated_dispatch: Option<(keys::Key,isize)>,
    // The world outside.
    /// Screens covered by something that is full screen, and those where a window reaches the bar.
    pub covered: Vec<isize>,
    reached: Vec<isize>,
    /// The screen where the pointer called the bar back.
    pub revealed: Option<isize>,
    native_move_size: bool,
    move_size_probes:u8,
    pub game: bool,
    bubble:(isize,smooth_core::bubble::Bubble),
    pub(crate) visible: bool,
    stats_scope: crate::stats_scope::Visibility,
    pub(crate) metric_dispatch:crate::metric_location::Dispatch,
    gpu_lease: std::sync::Arc<std::sync::atomic::AtomicU64>,
    power_scope: crate::power_scope::Visibility,
    desktop_index_scope: os::desktop_index::Demand,
    level_feed: crate::level_feed::LevelFeed,
    used: (String, i64),
    /// The last notification shown, and when.
    said: (String, Instant),
    messenger_hint_serial: i64,
    /// How many times in a row the screens could not be set up.
    failed: u32,
    pub(crate) last_tray_open:Option<tray_popup::TrayToggle>,
    pub(crate) tray_click: Option<(tray_popup::ClickKey, Instant)>,
    /// Apps being started, how many windows each had before, and how many hops are left.
    starting: Vec<(String, usize, u32)>,
    pub(crate) switch_session: crate::switch_session::SwitchSession,
    switch_return: Option<SwitchFocusReturn>,
    // What was copied; see `clips`.
    pub pasting: Option<crate::clips::Pasting>,
    pub flight: Option<crate::clips::Flight>,
    pub shots: smooth_core::stash::ShotOffers,
    /// The last version of a screenshot that is being drawn on.
    pub sketch: Option<u64>,
    /// What is being dragged into another program.
    pub taking: Option<crate::clips::Taking>,pub(crate) drag_hover:crate::drop_policy::HoverGesture,pub settings_y:Option<f32>,
    settings_resume: Option<SettingsResume>,
    settings_restore_field: Option<Field>,
    settings_restoring: bool,
    settings_restore_keyboard: Option<(isize,u32)>,
    /// Bring what is selected into view after the next painting.
    pub reveal: bool,
    apps_at: Option<Instant>,
    apps_generation: u64,
    apps_inflight: Option<u64>,
    _apps_watch: Option<os::apps::Watch>,
    pub(crate) files_turn: Option<u64>,
    radio_expires_at: Option<Instant>,
    headsetcontrol: crate::headsetcontrol::Consent,
    pins_pending: bool,
    pins_force_queued: bool,
    pins_at: Option<Instant>,
    pin_comparison: bool,
    keyboard_label: LayoutLabel,
    start_pending: bool,
    start_force_queued: bool,
    native_editor: Option<NativeEditorWatch>,
    start_read_at: Option<Instant>,
    start_stamp: Vec<(u64, Option<std::time::SystemTime>)>,
    weather_refresh: smooth_core::calendar_sync::Refresh,
    calendar_refresh: smooth_core::calendar_sync::Refresh,
    local_calendar_refresh: smooth_core::calendar_sync::Refresh,
    calendar_snapshot: smooth_core::calendar_sync::Snapshot<smooth_core::ics::Event>,
    calendar_reminders: crate::calendar_alerts::Runtime,
    /// A saved timer that could not be consumed is never overwritten later.
    timer_store_blocked: bool,
    /// How long to wait before each further look at them, the next one last.
    apps_again: Vec<u64>,
    /// About updates, from one run to the next.
    memory: Memory,
    /// The pins the order of the apps was made for.
    pins_were: Vec<String>,
    quit: bool,
}

pub fn file(name: &str) -> PathBuf {
    util::data_dir().join(name)
}

fn import_calendar(dir:&std::path::Path,path:&std::path::Path,own:&mut Vec<smooth_core::store::OwnEvent>)->bool {
    use std::io::Read;
    let Ok(files)=std::fs::read_dir(dir) else{return false};
    let mut next=own.clone();let mut accepted=vec![];
    for file in files.flatten().take(4096) {
        if accepted.len()>=128 {break;}
        let f=file.path();
        if f.extension().is_none_or(|ext|ext!="json") || !file.file_type().is_ok_and(|t|t.is_file()){continue;}
        let Ok(file)=std::fs::File::open(&f) else{continue};let mut bytes=vec![];
        if file.take(4097).read_to_end(&mut bytes).is_err() || bytes.len()>4096 {continue;}
        let Ok(e)=serde_json::from_slice::<smooth_core::store::OwnEvent>(&bytes) else{continue};
        if !e.valid_inbox(){continue;}
        if !next.iter().any(|v|v.same_entry(&e)){next.push(e);}
        accepted.push(f);
    }
    // No acknowledgement or visible imported change until the entire batch
    // is saved; a failed write leaves the queue for later retry.
    if accepted.is_empty() || store::save(path,&next).is_err(){return false;}
    let changed=next!=*own;*own=next;
    for f in accepted {let _=std::fs::remove_file(f);}
    changed
}
#[test]
fn pointer_popups_are_passive_but_keyboard_and_text_still_activate() {
    for what in [What::Home, What::Music, What::Calendar, What::Quick(Quick::Main), What::Quick(Quick::Sound), What::Quick(Quick::Tray), What::Menu(Menu::Bar), What::Settings(Page::Look)] {
        assert!(!takes_keyboard(&what, false), "{what:?}");
        assert!(takes_keyboard(&what, true), "{what:?}");
    }
    assert!(takes_keyboard(&What::Start, false));
    assert!(takes_keyboard(&What::Clips, false));
    assert!(!takes_keyboard(&What::Switcher, true));
    assert!(transient_panel(Some(&What::Music)));
    assert!(!transient_panel(Some(&What::Settings(Page::Look))));
    assert!(!transient_panel(Some(&What::Switcher)));
}
#[test]
fn fullscreen_keyboard_requests_reveal_only_the_requested_screen() {
    assert!(game_input_hidden(true, true, false, false, false));
    assert!(!game_input_hidden(true, false, false, false, false), "the uncovered dock stays clickable");
    assert!(!game_input_hidden(true, true, true, false, false), "explicit Start may wake its display");
    assert!(!game_input_hidden(true, true, false, true, false));
    assert!(!game_input_hidden(true, true, false, false, true));
    assert!(!game_input_hidden(false, true, false, false, false));
}

#[test]
fn hosted_catalog_focus_keeps_content_frame_and_monitor_leases_distinct() {
    // ApplicationFrameWindow PID 11 hosts Store content PID 22. Its tile
    // must focus HWND owner 11, never mistake content PID for frame PID.
    let local = CatalogFocus::new(22, 11, Some(2)).unwrap();
    assert!(local.accepts(true, 11, true));
    assert!(!local.accepts(true, 22, true), "content is not the raw owner");
    assert!(!local.accepts(false, 11, true), "same frame, different content on retry");
    assert!(!local.accepts(true, 99, true), "same content, replaced frame on retry");
    assert!(!local.accepts(true, 11, false), "window moved off the local bar");
    assert!(!local.accepts(true, 0, true), "destroyed frame");
    let everywhere = CatalogFocus::new(22, 11, None).unwrap();
    assert!(everywhere.accepts(true, 11, false), "default Everywhere and global search can focus another monitor");
    assert!(!everywhere.accepts(false, 11, true));
    assert!(!everywhere.accepts(true, 99, true));
    let ordinary = CatalogFocus::new(33, 33, Some(1)).unwrap();
    assert!(ordinary.accepts(true, 33, true));
    assert!(CatalogFocus::new(0, 11, None).is_none());
    assert!(CatalogFocus::new(22, 0, None).is_none());
    assert!(CatalogFocus::new(22, 11, Some(0)).is_none());
}

#[test]
fn unreadable_task_owners_keep_distinct_live_tiles_and_never_become_app_ids() {
    use smooth_core::{config::AppsOn, tasks};
    let mut st = State::new(Config::default(), os::util::SystemLook {
        dark: true, transparency: false, animations: false, h24: true, language: smooth_core::config::Lang::En,
    });
    st.cfg.bar.native_start_pins = false;
    st.cfg.bar.native_taskbar_pins = false;
    st.cfg.bar.follow_start_pins = false;
    st.cfg.bar.pins = Some(vec!["known".into()]);
    st.cfg.bar.all_screens = true;
    st.main = 1;
    st.display_profiles.replace(vec![(1, "primary".into()), (2, "secondary".into())]);
    st.apps.push(os::apps::App { id: "known".into(), target: r"C:\Fixture\known.exe".into(), ..Default::default() });
    let config = st.cfg.clone();
    let window = |hwnd, pid, monitor, title: &str, aumid: &str, exe: &str| wins::Win {
        hwnd, pid, monitor, title: title.into(), aumid: aumid.into(), exe: exe.into(),
        minimized: false, extent: (800, 600),
    };
    let publish = |st: &mut State, list: Vec<wins::Win>| {
        let apps: Vec<_> = st.apps.iter().map(|a| (a.id.as_str(), a.target.as_str())).collect();
        let pairs: Vec<_> = list.iter().map(|w| (w.hwnd, task_window_owner(st, w, &apps))).collect();
        let pins = st.effective_pins();
        let unpinned = st.active_dock_unpins();
        st.tasks = tasks::arrange(&mut st.order, &pins, &pairs, &unpinned);
        st.owner = pairs.into_iter().collect();
        st.wins = list;
    };
    let first = window(10, 100, 1, "First fixture", "", "");
    let second = window(20, 200, 2, "Second fixture", "", "");
    let known_a = window(30, 300, 1, "Known A", "known", "");
    let known_b = window(40, 300, 2, "Known B", "", r"C:\Fixture\known.exe");
    publish(&mut st, vec![first.clone(), second.clone(), known_a.clone(), known_b.clone()]);
    let a = st.owner[&10].clone();
    let b = st.owner[&20].clone();
    assert!(unresolved_window(&a) && unresolved_window(&b));
    assert_ne!(a, b);
    assert_eq!(st.app_name(&a), first.title);
    assert_eq!(st.app_name(&b), second.title);
    assert_eq!((st.owner[&30].as_str(), st.owner[&40].as_str()), ("known", "known"));

    let handles = |st: &State, id: &str, monitor| {
        st.windows_on(id, monitor).iter().map(|w| w.hwnd).collect::<Vec<_>>()
    };
    for monitor in [1, 2] {
        assert_eq!(st.tasks_on(monitor).len(), 3);
        assert_eq!(handles(&st, &a, monitor), [10]);
        assert_eq!(handles(&st, &b, monitor), [20]);
        assert_eq!(handles(&st, "known", monitor), [30, 40]);
    }
    st.cfg.bar.apps_on = AppsOn::Own;
    assert_eq!(st.tasks_on(1).len(), 2);
    assert_eq!(st.tasks_on(2).len(), 2);
    assert_eq!(handles(&st, &a, 1), [10]);
    assert!(handles(&st, &a, 2).is_empty());
    assert_eq!(handles(&st, &b, 2), [20]);
    assert!(handles(&st, &b, 1).is_empty());
    assert_eq!(handles(&st, "known", 2), [40]);
    assert!(!st.tasks.iter().find(|t| t.id == b).unwrap().pinned);
    assert!(matches!(st.browser_launch(&b), os::apps::ProfileLaunch::Blocked));
    assert_eq!(task_usage_owner(st.owner.get(&20)), "");
    assert_eq!(task_usage_owner(st.owner.get(&40)), "known");
    let mut proposed = st.cfg.clone();
    assert!(!st.change_dock_pin(&mut proposed, &b, true));
    st.change_start_pin(&mut proposed, &b, true);
    assert_eq!(proposed, st.cfg);

    // Reuse before an empty poll: old tile ID cannot target the new process.
    // An unobserved, same-PID reuse is not proved by this window receipt.
    let replacement = window(20, 201, 2, "Replacement fixture", "", "");
    publish(&mut st, vec![first, replacement, known_a.clone(), known_b.clone()]);
    let next = st.owner[&20].clone();
    assert_ne!(next, b);
    assert_eq!(st.app_name(&next), "Replacement fixture");
    assert!(handles(&st, &b, 2).is_empty());
    assert_eq!(crate::views::title(&st, &What::Windows(b)), tr("Open window"));
    assert_eq!(handles(&st, &next, 2), [20]);
    publish(&mut st, vec![known_a, known_b]);
    assert!(handles(&st, &next, 2).is_empty());
    assert_eq!(crate::views::title(&st, &What::Windows(next)), tr("Open window"));
    assert_eq!(st.tasks_on(2).len(), 1);
    st.cfg.bar.apps_on = config.bar.apps_on;
    assert_eq!(st.cfg, config);
}

#[test]
fn denied_tray_fallback_rejects_other_delivery_click_and_focus_paths() {
    use tray::{Click,Delivery,Failure};
    assert!(tray_denied_click(Click::Left,Delivery::AccessDenied,false));
    for delivery in [Delivery::Stale,Delivery::Invalid,Delivery::Failed,Delivery::Queued,
        Delivery::Partial{accepted:1,reason:Failure::AccessDenied}] {
        assert!(!tray_denied_click(Click::Left,delivery,false));
    }
    for c in [Click::Right,Click::Double,Click::Middle]{assert!(!tray_denied_click(c,Delivery::AccessDenied,false));}
    assert!(!tray_denied_click(Click::Left,Delivery::AccessDenied,true));
    assert!(tray_attempt_current(true,42,10,42,true));
    assert!(!tray_attempt_current(false,42,10,42,true)); // one ordinary immediate attempt, never delayed
    assert!(tray_attempt_current(false,10,10,10,true)); // actual borrowed source input
    assert!(!tray_attempt_current(false,10,10,42,true)); // returned to game/unrelated window
    assert!(!tray_attempt_current(false,10,10,10,false)); // any subsequent input revokes
    assert!(!tray_attempt_current(true,0,10,0,true));
    assert!(tray_ordinary_executable(r"C:\Programs\vpn.exe","vpn"));
    for exe in [r"C:\Apps\CHROME.EXE",r"C:\Apps\Firefox.exe",r"C:\Apps\msedge.exe",""]{
        assert!(!tray_ordinary_executable(exe,"app"));
    }
    assert!(!tray_ordinary_executable("app.exe","smooth:unresolved-window:1"));
}

#[test]
fn a_launch_can_follow_its_own_window_only_while_the_user_has_not_switched_away() {
    let r = FocusRequest {
        serial: 1, holder: 11, previous: 12, target: FocusTarget::Window { handle: 21, pid: 30, catalog: None }, profile: None,tray:None,completed_switch:None,
        until: Instant::now(), attempts: 0,
    };
    assert!(r.still_ours(11));
    assert!(r.still_ours(12), "closing Smooth may briefly hand back to the fullscreen app");
    assert!(!r.still_ours(13));
    assert!(!r.still_ours(0));
    assert_eq!(r.focused_holder(11), Some(11), "keep only the actual holder during async handoff");
    assert_ne!(r.focused_holder(11), Some(22), "don't reveal another covered monitor");
    assert_eq!(r.focused_holder(12), None, "permit hiding again after the holder loses focus");
    let candidate = |h, flash, owner, aumid, exe| launched_window_matches("Requested", &[22], flash, h, owner, aumid, exe);
    assert!(candidate(21, None, "requested", "", ""));
    assert!(candidate(21, None, "", "requested", ""));
    assert!(!candidate(22, None, "requested", "", ""), "do not switch to a stale old window");
    assert!(candidate(22, Some(22), "requested", "", ""), "a matching process may reuse an existing window");
    assert!(!candidate(22, Some(22), "different", "", ""), "unrelated flash cannot consume a launch");
    assert!(!candidate(21, None, "different", "", ""), "even if created first");
}

#[test]
fn outside_press_uses_its_monitor_origin_and_not_a_held_button() {
    assert_eq!(monitor_point((-1920, -100), (1920, 1080), (-1, 979)), Some((1919, 1079)));
    assert_eq!(monitor_point((0, 0), (1920, 1080), (-1, 20)), None);
    assert_eq!(monitor_point((1920, 100), (3440, 1440), (2020, 200)), Some((100, 100)));
    assert!(new_outside_press(0, 1, false, false));
    assert!(new_outside_press(1, 3, false, false)); // a right click also counts
    assert!(!new_outside_press(1, 1, false, false));
    assert!(!new_outside_press(0, 1, true, false));
    assert!(!new_outside_press(0, 1, false, true));
}

#[test]
fn calendar_inbox_deduplicates() {
    let root = std::env::temp_dir().join(format!("smooth-calendar-test-{}", std::process::id()));
    let dir = root.join("calendar-inbox");
    let path = root.join("events.json");
    let mut own = vec![];
    for i in 0..2 {
        store::save(&dir.join(format!("{i}.json")), &smooth_core::store::OwnEvent { start: 1800000000, title: "Appointment".into(), all_day: None }).unwrap();
    }
    assert!(import_calendar(&dir, &path, &mut own));
    assert_eq!(own.len(), 1);
    assert_eq!(store::load::<Vec<smooth_core::store::OwnEvent>>(&path)[0].title, "Appointment");
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
    std::fs::remove_dir(root).unwrap();
}

#[test]
fn calendar_inbox_distinguishes_midnight_and_does_not_ack_failed_save() {
    use smooth_core::{date::Date,store::OwnEvent};
    let root=std::env::temp_dir().join(format!("smooth-calendar-kind-test-{}",std::process::id()));
    let dir=root.join("calendar-inbox");let path=root.join("events.json");let day=Date::new(2027,6,5);
    let timed=OwnEvent::on_day("Reset".into(),day,Some(0));let whole=OwnEvent::on_day("Reset".into(),day,None);let mut own=vec![];
    for(i,e)in[timed.clone(),whole.clone(),timed.clone()].iter().enumerate(){store::save(&dir.join(format!("{i}.json")),e).unwrap();}
    std::fs::create_dir(&path).unwrap();assert!(!import_calendar(&dir,&path,&mut own));assert!(own.is_empty());assert_eq!(std::fs::read_dir(&dir).unwrap().count(),3);
    std::fs::remove_dir(&path).unwrap();assert!(import_calendar(&dir,&path,&mut own));assert_eq!(own.len(),2);assert!(own.contains(&timed)&&own.contains(&whole));
    assert_eq!(store::load::<Vec<OwnEvent>>(&path),own);assert_eq!(std::fs::read_dir(&dir).unwrap().count(),0);
    std::fs::remove_file(path).unwrap();std::fs::remove_dir(dir).unwrap();std::fs::remove_dir(root).unwrap();
}
#[test]
#[ignore = "requires Windows PowerShell; synthetic isolated bridge profile only"]
fn local_calendar_command() {
    use std::os::windows::process::CommandExt;use std::process::Stdio;
    let root=std::env::temp_dir().join(format!("smooth-bridge-{}",std::process::id()));let dir=root.join("explicit-profile");let path=dir.join("events.json");
    let script=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../smooth-calendar/Calendar.ps1");
    let ps=PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");let mut own=vec![];
    for(when,title,flag,expected)in[("2027-06-05 14:30","Check","-Timed",false),("2027-06-05 00:00","Reset","-Timed",false),("2027-06-05","Reset","-AllDay",true)]{
        let cmd=std::process::Command::new(&ps).env("LOCALAPPDATA",root.join("do-not-use")).env("SMOOTH_HOME",&dir)
            .args(["-NoProfile","-NonInteractive","-File"]).arg(&script).args(["-When",when,"-Title",title,flag]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0).spawn().unwrap();
        for _ in 0..120{if import_calendar(&dir.join("calendar-inbox"),&path,&mut own){break;}std::thread::sleep(Duration::from_millis(75));}
        let result=cmd.wait_with_output().unwrap();assert!(result.status.success());assert!(String::from_utf8_lossy(&result.stdout).contains("Saved"));
        assert_eq!(own.last().unwrap().title,title);assert_eq!(own.last().unwrap().is_all_day(),expected);
    }
    assert_eq!(own.len(),3);assert_eq!(own[0].start,smooth_core::date::Date::new(2027,6,5).at(870));assert_eq!(own[1].start,own[2].start);assert!(!root.join("do-not-use").exists());
    std::fs::remove_file(path).unwrap();std::fs::remove_dir(dir.join("calendar-inbox")).unwrap();std::fs::remove_dir(dir).unwrap();std::fs::remove_dir(root).unwrap();
}
fn owned_data_notice(kind: DataKind) -> String {
    tr("Smooth could not safely open {}. Your existing data was not changed. Check file access or repair the file, then try again.")
        .replace("{}",tr(kind.label()))
}

fn owned_data_error(kind: DataKind) -> windows::core::Error {
    smooth_core::i18n::set_language(util::system_look().language);
    windows::core::Error::new(windows::Win32::Foundation::E_FAIL, owned_data_notice(kind))
}

/// One startup gate for mutable state and the one-shot timer. No writes,
/// workers, window creation or takeover may precede successful preflight.
fn owned_data_preflight(root: &std::path::Path, run: Run) -> std::result::Result<(OwnedData,Option<crate::kept_timer::Snapshot>),DataKind> {
    let data=OwnedData::load(root)?;
    let kept=crate::kept_timer::Snapshot::load(&root.join(DataKind::Timer.file()),run.updates_allowed())
        .map_err(|_|DataKind::Timer)?;
    Ok((data,kept))
}

#[cfg(test)]
#[test]
fn busy_startup_calendar_cannot_acknowledge_or_replace_existing_events() {
    use std::{fs,os::windows::fs::OpenOptionsExt};
    use smooth_core::store::OwnEvent;
    let root=std::env::temp_dir().join(format!("smooth-calendar-startup-gate-{}",std::process::id()));
    fs::create_dir(&root).unwrap();
    let path=root.join(DataKind::Events.file());
    let inbox=root.join("calendar-inbox");fs::create_dir(&inbox).unwrap();
    let keep=OwnEvent{title:"Existing".into(),start:1800000000,all_day:Some(false)};
    let queued=OwnEvent{title:"New".into(),start:1800003600,all_day:Some(false)};
    store::save(&path,&vec![keep.clone()]).unwrap();
    let request=inbox.join("request.json");store::save(&request,&queued).unwrap();
    let before=fs::read(&path).unwrap();let request_before=fs::read(&request).unwrap();
    let lock=fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
    assert_eq!(owned_data_preflight(&root,Run::default()).err(),Some(DataKind::Events));
    drop(lock);
    assert_eq!(fs::read(&path).unwrap(),before);
    assert_eq!(fs::read(&request).unwrap(),request_before);
    assert!(!path.with_extension("bad").exists());
    let (mut data,kept)=owned_data_preflight(&root,Run::default()).unwrap();
    assert!(kept.is_none());assert_eq!(data.own,vec![keep.clone()]);
    assert!(import_calendar(&inbox,&path,&mut data.own));
    assert_eq!(data.own,vec![keep,queued]);
    assert!(!request.exists());
    fs::remove_dir_all(root).unwrap();
}

impl App {
    pub fn new(run: Run) -> Result<App> {
        // A failed/invalid read must not start a writer seeded with an
        // apparent empty list, even if the file becomes readable later.
        let (data,kept)=owned_data_preflight(&util::data_dir(),run).map_err(owned_data_error)?;
        let _ = std::fs::create_dir_all(util::data_dir());
        let smooth_core::config::ConfigStartup {config:cfg,migrate_dock,first_write} = Config::load_for_startup(&file(smooth_core::config::PROFILE_FILE)).map_err(|_| {
            // Do not start the shell, native pin import or a default settings
            // writer when the existing profile could not be read/preserved.
            smooth_core::i18n::set_language(util::system_look().language);
            windows::core::Error::new(windows::Win32::Foundation::E_FAIL,tr("Smooth could not safely read or preserve settings. Your existing settings were not changed. Check file access and free space, then try again."))
        })?;
        media::SPOTIFY_ONLY.store(cfg.bar.spotify_only, std::sync::atomic::Ordering::Relaxed);
        // No optional timeline properties before a real media pill is composed.
        media::PILL_PROGRESS.store(false,std::sync::atomic::Ordering::Relaxed);
        let look = util::system_look();
        win::register()?;
        let host = win::host()?;
        let (link, rx) = Link::new(host);
        let gfx = Gfx::new()?;
        gfx.shared.set_family(&cfg.look.font);
        let mut st = State::new(cfg, look);
        if !os::apps::start_pin_json_supported(){
            // The local fallback/last complete cache and user's preferences
            // remain exactly as loaded. This is not a native empty export.
            st.native_start_status=smooth_core::pins::ReadStatus::Unavailable;
        }
        // Runtime starts before the first authoritative catalogue arrived.
        st.catalog_partial=true;
        st.catalog_native_partial=true;
        st.user = util::user_name();
        st.current_user_picture = !run.hands_off;
        st.todos = data.todos;
        st.own = data.own;
        st.hidden_events = data.hidden_events;
        st.stash = data.stash;
        st.screen = data.screen;
        st.opens = data.opens;
        // Never resurrect old notification login codes (including previously
        // pinned ones). Rewrite only the well-formed stash with those entries
        // removed; the rest of the clipboard history is preserved.
        let migrate_codes = st.stash.discard_codes() && !run.trial && !run.hands_off;
        let migrate_codes = migrate_codes && store::save(&file("stash.json"), &st.stash).is_err();
        let power_sample=power::power_sample();
        st.battery=power_sample.battery;
        st.power_saver=power_sample.saver;
        let claude_access=jobs::ClaudeAccess::new((st.cfg.ai.claude||st.cfg.ai.claude_desktop)&&!run.hands_off);
        let codex_access=jobs::ClaudeAccess::new(st.cfg.ai.codex&&!run.hands_off);
        st.claude_ready = st.cfg.ai.claude && !run.hands_off && crate::install::claude_ready();
        st.autostart = crate::install::autostart();
        let media_refresh=media::RefreshGate::default();
        let gpu_lease = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let to = Services {
            audio: audio::start(link.post(Msg::Sound)),
            media: media::start_with_refresh(link.post(Msg::Track), link.post(Msg::Players), media_refresh.clone()),
            media_refresh,
            net: net::start(link.post(Msg::Net)),
            radio_devices: crate::headsetcontrol::Worker::start(&link),
            notes: None,
            note_dismissals: Default::default(),
            notes_generation: Default::default(),
            notes_prompted: false,
            light: power::brightness(link.post(Msg::Screens)),
            power_reader: jobs::PowerReader::new(&link),
            stats: jobs::stats(&link, gpu_lease.clone()),
            clips: jobs::clips(&link, st.cfg.feeds.clipboard && !run.hands_off),
            loader: Loader::new(&link),
        };
        let mut a = App {
            gfx,
            st,
            motion: Motion::default(),
            run,
            link,
            rx,
            host,
            to,
            screens: vec![],
            shown: Shown::default(),
            dirty: topic::ALL,
            timers: vec![],
            unsaved: Unsaved { config: migrate_dock && !run.trial && !run.hands_off, stash: migrate_codes, ..Default::default() },
            config_first_write:first_write,config_save_blocked:false,config_retry:Default::default(),
            lister: wins::Lister::default(),
            walls: HashMap::new(),
            used_up: HashMap::new(),
            claude_access,
            codex_access,
            agents_at: None,
            discord_at:None,spotify_visible:false,spotify_transition:None,spotify_initial_queue:None,spotify_library:Default::default(),
            hover: None,
            pill_hover_candidate:None,
            pointer: None,
            last: (0, 0),
            turned: 0,
            calendar_wheel: Default::default(),
            touch: Default::default(),
            grab: crate::input::Grab::None,
            focus_tray: false,
            status_focus_next: None,
            panel_merge_focus_next:None,
            focus: None,
            focus_search: None,
            search_menu_guard: None,
            soft: false,
            before: 0,
            click_activation: None,
            click_tray_activation:None,
            tray_release:None,
            tray_handoff:None,
            passing: None,
            focus_request: None,
            focus_serial: 0,
            elevated_broker: None,
            elevated_serial: 0,
            elevated_attempted: false,
            elevated_probe: elevated_input::ForegroundProbe::default(),
            elevated_owns_win: false,
            elevated_dispatch: None,
            explorer_bar: None,
            active: false,
            space_used:false,
            last_ime:None,
            outside_buttons: 0,
            tray_menu: None,
            bar_popup: None,
            covered: vec![],
            reached: vec![],
            revealed: None,
            native_move_size: false,
            move_size_probes:0,
            game: false,
            bubble:Default::default(),
            visible: true,
            stats_scope: crate::stats_scope::Visibility::default(),
            metric_dispatch:Default::default(),
            gpu_lease,
            power_scope: Default::default(),
            desktop_index_scope: Default::default(),
            level_feed: Default::default(),
            used: (String::new(), util::now()),
            said: (String::new(), Instant::now()),
            messenger_hint_serial: 0,
            failed: 0,
            last_tray_open:None,
            tray_click: None,
            starting: vec![],
            switch_session: Default::default(),
            switch_return: None,
            pasting: None,
            flight: None,
            shots: Default::default(),
            sketch: None,
            taking: None,drag_hover:Default::default(),settings_y:None,
            settings_resume: None,settings_restore_field:None,settings_restoring:false,settings_restore_keyboard:None,
            reveal: false,
            apps_at: None,
            apps_generation: 0,
            apps_inflight: None,
            _apps_watch: None,
            files_turn: None,
            radio_expires_at: None,
            headsetcontrol: Default::default(),
            pins_pending: false,
            pins_force_queued: false,
            pins_at: None,
            pin_comparison: false,
            keyboard_label: LayoutLabel::default(),
            start_pending: false,
            start_force_queued: false,
            native_editor: None,
            start_read_at: None,
            start_stamp: vec![],
            weather_refresh: Default::default(),
            calendar_refresh: Default::default(),
            local_calendar_refresh: Default::default(),
            calendar_snapshot: Default::default(),
            calendar_reminders: Default::default(),
            timer_store_blocked: false,
            apps_again: vec![],
            memory: store::load(&crate::update::memory_file()),
            pins_were: vec![],
            quit: false,
        };
        a.update_drop_access();
        a.tidy();
        a.look();
        a.refresh_regional_clock_digits();
        a.windows();
        a.build()?;
        a.take_over();
        // Everything else arrives while the bar is already there.
        wins::watch(a.link.post(Msg::Windows));
        os::privacy::watch(a.link.post(Msg::InUse));
        if !a.run.hands_off && !a.run.trial && a.visible {
            a._apps_watch = os::apps::watch(a.link.post(|()| Msg::AppsChanged));
        }
        a.refresh_apps();
        a.after(Tick::Pins, 0);
        a.configure_headsetcontrol();
        a.after(Tick::RadioBattery, 0);
        if !run.hands_off && !run.trial { a.after(Tick::Discord,400); }
        if a.unsaved.config || a.unsaved.stash { a.after(Tick::Save, 400); }
        a.wallpaper();
        a.power();
        a.calendar_inventory_changed();
        let now = Instant::now();
        for t in [Tick::Inbox, Tick::Minute, Tick::Weather, Tick::Calendars, Tick::Github, Tick::Limits, Tick::Agents, Tick::Look] {
            a.at(t, now);
        }
        a.arrived(kept);
        if !a.st.cfg.general.welcomed && !run.hands_off {
            a.open(What::Welcome(0), None, None);
        }
        Ok(a)
    }

    // Time.

    /// Do this at `when`; an earlier appointment is kept.
    pub fn at(&mut self, t: Tick, when: Instant) {
        match self.timers.iter_mut().find(|x| x.0 == t) {
            Some(x) => x.1 = x.1.min(when),
            None => self.timers.push((t, when)),
        }
    }
    pub fn after(&mut self, t: Tick, ms: u64) {
        self.at(t, Instant::now() + Duration::from_millis(ms));
    }
    /// Do this `ms` from now, however often it was asked for before.
    pub fn later(&mut self, t: Tick, ms: u64) {
        self.cancel(t);
        self.after(t, ms);
    }
    pub fn cancel(&mut self, t: Tick) {
        self.timers.retain(|x| x.0 != t);
    }
    pub fn waiting(&self, t: Tick) -> bool {
        self.timers.iter().any(|x| x.0 == t)
    }

    pub fn main_loop(&mut self) {
        while !self.quit {
            let next = self.settle();
            // The compositor sends what was changed from inside `GetMessageW`. Waiting in any
            // other way, however similar, leaves its changes lying around until something else happens.
            unsafe {
                let mut m = MSG::default();
                let due = next.is_some_and(|t| t <= Instant::now());
                if !due {
                    let ms = next.map_or(60_000, |t| t.saturating_duration_since(Instant::now()).as_millis().min(60_000) as u32 + 1);
                    SetTimer(Some(util::hwnd(self.host)), 1, ms, None);
                    if !GetMessageW(&mut m, None, 0, 0).as_bool() {
                        self.mark_quitting();
                    }
                    // Without this the key that wakes us up types nothing.
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                // A continuously busy queue must not starve keyboard input or rendering.
                for _ in 0..128 {
                    if !PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool(){break;}
                    if m.message == WM_QUIT {
                        self.mark_quitting();
                    }
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            for i in 0..128 {
                let Some(e)=win::next() else {break};
                self.event(e);
                if i==127 {win::nudge(self.host);}
            }
            self.link.awake();
            let work=Instant::now();
            for i in 0..64 {
                let Ok(m)=self.rx.try_recv() else {break};
                self.message(m);
                if i==63 || work.elapsed()>=Duration::from_millis(5) {
                    win::nudge(self.host);
                    break;
                }
            }
            let now = Instant::now();
            let due: Vec<Tick> = self.timers.iter().filter(|t| t.1 <= now).map(|t| t.0).collect();
            for t in due {
                self.cancel(t);
                self.tick(t);
            }
        }
        self.leave();
    }

    /// Repaint what changed and find out when something happens next.
    fn discord_demand(&self)->bool{
        self.visible&&!self.quit&&!self.run.hands_off&&!self.run.trial&&self.st.cfg.bar.discord_enabled
    }
    pub(crate) fn discord_fresh(&self)->bool{
        self.discord_demand()&&self.discord_at.is_some_and(|at|at.elapsed()<=Duration::from_secs(3))
    }
    fn stop_discord(&mut self){
        crate::discord::stop();self.discord_at=None;
        if self.st.discord.take().is_some(){self.st.discord_hover=None;self.st.discord_speaking=false;self.dirty|=topic::ALL;}
    }
    fn settle(&mut self) -> Option<Instant> {
        self.sync_pill_hover(false);
        self.retire_stale_app_recent();
        self.sync_media_refresh(false);
        self.sync_power_scope(false);
        self.sync_notification_demand();
        if self.dirty != 0 {
            self.aside();
            self.sync_stats_scope(false);
            let dirty = std::mem::take(&mut self.dirty);
            let started = Instant::now();
            self.refresh(dirty);
            self.st.diagnostics.record(started.elapsed());
        }
        let now = Instant::now();
        let mut next = None::<Instant>;
        for s in &mut self.screens {
            if let Some(t) = s.tick(now) {
                next = Some(next.map_or(t, |n| n.min(t)));
            }
        }
        self.timers.iter().map(|t| t.1).chain(next).min()
    }

    fn refresh(&mut self, mut dirty: u32) {
        if self.prepare_side_layouts(){self.reserve_current();dirty|=topic::ALL;}
        let mut failed = false;
        let target=self.settings_restoring.then(||self.shown.panel.as_ref()
            .filter(|p|matches!(p.what,What::Settings(_))).map(|p|p.monitor)).flatten();
        let mut settings_composed=false;
        for s in &mut self.screens {
            let ok=s.refresh(&self.st,self.motion,&self.shown,dirty).is_ok();
            if target==Some(s.m.id){settings_composed=ok;}
            failed|=!ok;
        }
        // The graphics device can be taken away at any time: a driver update, a crash, sleep.
        if failed { self.st.diagnostics.graphics_errors += 1; }
        if failed && self.gfx.recover() {
            for s in &mut self.screens { s.invalidate_thumbs(); }
            self.restyle();
            let mut restored = true;
            settings_composed=false;
            for s in &mut self.screens {
                let ok=s.refresh(&self.st,self.motion,&self.shown,topic::ALL).is_ok();
                restored &= ok;
                if target==Some(s.m.id){settings_composed=ok;}
            }
            if restored { self.st.diagnostics.graphics_restored += 1; }
            failed = !restored;
        }
        if self.settings_restoring {
            self.restore_settings_scroll(settings_composed);
        } else if let Some(y)=self.settings_y.take() {
            // Normal filter/page scroll restoration remains unchanged.
            for screen in &mut self.screens {
                let _=screen.with(&self.st,self.motion,Slot::Sheet,|cx,s|{
                    if matches!(s.what,What::Settings(_)){let _=s.page.restore_y(cx,&s.what,y);}
                });
            }
        }
let wanted: Vec<String> = self.st.wanted.borrow_mut().drain().collect();
        self.take_off();
        if std::mem::take(&mut self.reveal) {
            if let Some((n, slot)) = self.front() {
                let _ = self.screens[n].with(&self.st, self.motion, slot, |cx, s| {
                    let what = s.what.clone();
                    s.page.reveal(cx, &what)
                });
            }
        }
        if !wanted.is_empty() {
            self.thin_out();
        }
        for k in wanted {
            if !self.st.face_authorized(&k) { continue; }
            // Remember that it is on its way, or it would be asked for with every repaint.
            if self.st.icons.borrow_mut().insert(k.clone(), None).is_none() {
                self.to.loader.load(k);
            }
        }
        // A body-only transition may reuse location numbers with different
        // controls. Drop pressed/hovered/focused indices of only that surface
        // before any action can be delivered to its replacement.
        let swapped: Vec<_> = self.screens.iter_mut().flat_map(|s| {
            let input = s.input;
            s.swapped().into_iter().map(move |slot| (input, slot))
        }).collect();
        if self.hover.is_some_and(|(w, slot, _)| swapped.contains(&(w, slot))) {
            self.hover = None;
            self.shown.tip = None;
            self.cancel(Tick::Tip);
        }
        if self.focus.is_some_and(|(w, slot, _)| swapped.contains(&(w, slot))) {
            self.show_focus(None);
        }
        if matches!(&self.grab,crate::input::Grab::Scrollbar{win,slot,..} if swapped.contains(&(*win,*slot))){
            self.cancel_scrollbar_drag();
        }else if matches!(&self.grab,crate::input::Grab::Press{win,slot,..} if swapped.contains(&(*win,*slot))){
            self.let_go();win::capture(None);
        }
        self.retire_stale_scrollbar();
        self.check_focus();
        self.demand(!failed);
        crate::uia::publish(self);
    }

    /// Per-monitor visibility, rather than the global fullscreen/game flag:
    /// an exposed second monitor can still have a visible detached clock.
    fn clock_seconds_visible(&self) -> bool {
        if !self.st.cfg.general.clock_seconds || !self.visible || self.run.trial || self.run.hands_off {
            return false;
        }
        let panel = self.shown.panel.as_ref().is_some_and(|p| self.screens.iter().any(|s|
            clock_panel_visible(p, s.m.id, |slot| {
                if !s.profile_inputs_ready() || matches!(slot,Slot::Bar(i) if !self.st.bar_shows(s.m.id,i)){return None;}
                s.surface(slot).map(|surface| &surface.what)
            })));
        panel || self.screens.iter().filter(|s| s.side == Side::Here && s.profile_inputs_ready()).any(|s|
            self.st.cfg.bar.order.iter().copied().any(|island|
                crate::views::bar::clock_island_on(&self.st, island,s.m.id) &&
                s.surface(Slot::Bar(island)).is_some_and(|surface| surface.what == What::Island(island))))
    }

    /// The actual rendered control (including a detached tray group) is the
    /// only consumer of input-language labels. Covered/removed bars need no poll.
    fn keyboard_layout_visible(&self) -> bool {
        self.visible && !self.run.hands_off && self.screens.iter().any(|screen|
            screen.profile_inputs_ready() && screen.bar.iter().any(|(island, surface)| screen.side.shows(*island)
                && self.st.bar_shows(screen.m.id,*island) && !(*island==Island::Status && self.st.time_only(screen.m.id))
                && surface.what == What::Island(*island)
                && surface.page.has_action(|a| matches!(a, Act::SwitchLayout))))
    }

    /// Only the existing keyboard observer and an already composed normal
    /// pill can grant this hint; never add a poll or show a hidden pill.
    fn layout_hint_allowed(&self,layout_visible:bool)->bool{
        layout_visible&&self.st.cfg.general.layout_language_hint&&self.visible&&!self.run.hands_off
            &&!self.run.trial&&!self.quit&&!self.game&&!self.native_move_size&&self.native_editor.is_none()
            &&self.display_focus_current()&&!matches!(self.st.field,Some(Field::CustomShortcut(_)))
            &&self.screens.iter().any(|s|s.side==Side::Here&&s.profile_inputs_ready()&&!self.covered.contains(&s.m.id)
                &&self.st.bar_shows(s.m.id,Island::Pill)&&s.surface(Slot::Bar(Island::Pill)).is_some_and(|p|p.what==What::Island(Island::Pill)))
    }
    fn clear_layout_hint(&mut self){if self.st.layout_hint.reset(){self.dirty|=topic::PILL;}}

    /// The comparison might be open through Settings search on another page.
    /// Check the actual composed refresh control; an unrelated search cannot
    /// accidentally start recurring Taskband COM reads.
    fn pin_comparison_visible(&self) -> bool {
        if !self.visible || self.run.hands_off { return false; }
        let Some(panel) = self.shown.panel.as_ref().filter(|p| matches!(p.what, What::Settings(_))) else { return false; };
        self.screens.iter().find(|s| s.m.id == panel.monitor && s.profile_inputs_ready())
            .and_then(|s| s.surface(Slot::Sheet)).is_some_and(|s|
                s.what == panel.what && s.page.has_action(|a| matches!(a, Act::RefreshPinSnapshot)))
    }

    fn pin_demand(&self) -> PinDemand {
        if self.run.hands_off { return PinDemand::default(); }
        let bar = &self.st.cfg.bar;
        PinDemand {
            native_start: bar.native_start_pins,
            start_export_unavailable: !os::apps::start_pin_json_supported(),
            native_taskbar: bar.native_taskbar_pins,
            comparison: self.pin_comparison_visible(),
            // One initial alias read for fully custom layouts. It is not a
            // reason to keep polling an otherwise unused Windows taskbar.
            initial_alias: !bar.native_start_pins && !bar.native_taskbar_pins && self.pins_at.is_none(),
        }
    }

    fn demand_pins(&mut self) {
        let demand = self.pin_demand();
        let opened = demand.comparison && !self.pin_comparison;
        self.pin_comparison = demand.comparison;
        if opened {
            self.refresh_pin_snapshot();
        }
        if demand.interval(self.panel() == Some(&What::Start)).is_some() || demand.initial_alias {
            if !self.waiting(Tick::Pins) { self.after(Tick::Pins, 0); }
        } else {
            self.cancel(Tick::Pins);
        }
    }

    fn sync_stats_scope(&mut self, grant: bool) {
        use smooth_core::config::DiskShows;
        if self.game||!self.local_anchor_inputs_current(){self.metric_dispatch.retire();}
        let visible = self.visible && !self.run.hands_off;
        let disk_bar = visible && self.st.cfg.bar.order.contains(&Island::Disk) && self.screens.iter().any(|s|
            s.profile_inputs_ready() && self.st.bar_shows(s.m.id,Island::Disk) && s.side.shows(Island::Disk) &&
            s.surface(Slot::Bar(Island::Disk)).is_some_and(|p| p.what == What::Island(Island::Disk)));
        // Both actual arranged surface and current panel intent must agree.
        // A disappearing/old surface is not a consumer of a new result.
        let widget = self.shown.panel.as_ref().filter(|p| visible && self.screens.iter().any(|s|
            s.m.id == p.monitor && s.profile_inputs_ready() && s.surface(Slot::Pop).is_some_and(|surface| surface.what == p.what)));
        let disk_widget = widget.is_some_and(|p| p.what == What::Widget(Island::Disk));
        let activity = !self.run.trial && (disk_bar && self.st.cfg.bar.disk == DiskShows::Activity || disk_widget);
        let top = widget.and_then(|p| match &p.what {
            What::Widget(Island::Memory) => Some((p.monitor, true)),
            What::Widget(Island::Cpu) => Some((p.monitor, false)),
            _ => None,
        });
        let old = self.stats_scope.current();
        self.stats_scope.revise(disk_bar || disk_widget, activity, top, grant);
        let native_visible=|h|unsafe{IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()};
        let gpu_panel=widget.filter(|p|p.what==What::Widget(Island::Gpu)&&self.screens.iter().any(|s|
            s.m.id==p.monitor&&native_visible(s.show)&&native_visible(s.input))).map(|p|p.monitor);
        let enabled = visible && !self.run.trial && !self.quit && !self.game
            && win::display_inputs_current() && !self.st.display_profiles.pending()
            && self.st.cfg.bar.order.contains(&Island::Gpu);
        let gpu_bar = enabled && self.screens.iter().any(|s|
            s.profile_inputs_ready() && native_visible(s.show)&&native_visible(s.input)
            && self.st.bar_shows(s.m.id,Island::Gpu) && s.side.shows(Island::Gpu) &&
            s.surface(Slot::Bar(Island::Gpu)).is_some_and(|p| p.what == What::Island(Island::Gpu)));
        let gpu = (enabled && (gpu_bar || gpu_panel.is_some())).then_some((gpu_panel, os::gpu::Demand {
            selected: self.st.cfg.bar.gpu,
            explicit:self.st.gpu_explicit_id(),
            details: gpu_panel.is_some(),
        }));
        self.stats_scope.revise_gpu(gpu, grant);
        let scope = self.stats_scope.current();
        if old != scope { self.apply_stats_scope(old, scope, grant); }
    }

    fn apply_stats_scope(&mut self, old: crate::stats_scope::Scope, scope: crate::stats_scope::Scope, grant: bool) {
        if old.capacity != scope.capacity { self.st.stats.disks.clear(); }
        if old.activity != scope.activity || old.capacity != scope.capacity {
            for d in &mut self.st.stats.disks {d.busy=None;d.activity_identity=None;}
            self.st.disk_choice.update_scope(scope.activity);
            self.st.disk_choice.retire();
            if self.st.disk_activity_enabled(){self.dirty|=topic::DISK_TARGETS;}
        }
        if old.top != scope.top {
            self.metric_dispatch.retire();
            self.st.top.clear();self.st.top_location_scope=scope.top;
        }
        if old.gpu != scope.gpu {
            self.gpu_lease.store(scope.gpu.map_or(0, |(lease,_)| lease), std::sync::atomic::Ordering::Release);
            self.st.gpu_select_lease=scope.gpu.map(|(lease,_)|lease);
            self.dirty |= topic::GPU_CARDS;
            // The new lease cannot present samples or chart points from
            // its retired surface/identity while the worker establishes a
            // new baseline, even if the preferred model is unchanged.
            self.st.gpu_top_reset();
        }
        self.dirty |= topic::STATS;
        let _ = self.to.stats.send(jobs::StatsRequest::Visibility(scope));
        if grant && (scope.capacity.is_some() || scope.top.is_some() || scope.gpu.is_some()) { self.later(Tick::Stats, 0); }
    }

    pub(crate) fn gpu_select_scope_current(&mut self,edit:smooth_core::gpu::Select)->bool{
        if self.quit||!self.visible{return false;}
        // Revoke only; Settings cannot grant a graphics provider demand.
        self.sync_stats_scope(false);
        self.st.gpu_select_current(edit)&&edit.lease.is_none_or(|lease|
            self.stats_scope.current().gpu.is_some_and(|(current,_)|current==lease)
            &&self.gpu_lease.load(std::sync::atomic::Ordering::Acquire)==lease)
    }

    fn clear_stats_scope(&mut self) {
        let old = self.stats_scope.current();
        self.stats_scope.revise(false, false, None, false);
        self.stats_scope.revise_gpu(None, false);
        let scope = self.stats_scope.current();
        if old != scope { self.apply_stats_scope(old, scope, false); }
    }

    /// Exact rendered and still visible Power panel. Other Quick pages do
    /// not consume a scheme enumeration. Never grant a trial/offscreen read.
    fn power_target(&self) -> Option<crate::power_scope::Target> {
        if !self.visible || self.run.hands_off || self.run.trial || self.quit
            || self.shown.menu.is_some() || self.waiting(Tick::Display) { return None; }
        let panel=self.shown.panel.as_ref().filter(|p|p.what==What::Quick(Quick::Power))?;
        let screen=self.screens.iter().find(|s|s.m.id==panel.monitor && s.side!=Side::Gone)?;
        let grows=crate::overlay::grows_from(&self.st,&panel.what)==Some(Island::Status);
        let profile_shows=self.st.bar_shows(screen.m.id,Island::Status);
        let owner=screen.surface(Slot::Bar(Island::Status));
        let pop=screen.surface(Slot::Pop).is_some_and(|s|s.what==panel.what);
        let attached=owner.is_some_and(|s|s.what==panel.what);
        let pane=crate::power_scope::profile_pane(grows,profile_shows,owner.is_some(),screen.profile_inputs_ready(),pop,attached,screen.side.shows(Island::Status))?;
        let visible=|h|unsafe{IsWindowVisible(util::hwnd(h)).as_bool() && !IsIconic(util::hwnd(h)).as_bool()};
        if !visible(screen.show) || !visible(screen.input){return None;}
        Some(crate::power_scope::Target{monitor:screen.m.id,input:screen.input,show:screen.show,pane})
    }
    fn update_power_reader(&mut self) {
        self.to.power_reader.request(self.power_scope.current());
        // Keep the last actually read mode for the batteryless bar icon;
        // the pane itself waits for its own new snapshot before offering it.
        self.st.power_choices_ready=false;
        self.st.plans.clear();
        self.dirty|=topic::POWER;
    }
    fn sync_power_scope(&mut self, grant:bool) {
        let target=self.power_target();
        if self.power_scope.revise(target,grant){self.update_power_reader();}
    }
    fn clear_power_scope(&mut self) {
        if self.power_scope.revise(None,false){self.update_power_reader();}
    }
    /// Existing explicit setters/readback remain synchronous and exactly
    /// targeted. Before either, reject vanished choices and retire any older
    /// query, including one already inside a native read.
    pub(crate) fn begin_power_action(&mut self)->bool {
        self.sync_power_scope(false);
        if !self.st.power_choices_ready || self.power_scope.current().is_none(){return false;}
        self.to.power_reader.request(None);
        if self.power_scope.renew().is_none(){
            self.update_power_reader();return false;
        }
        true
    }

    /// The closed pill can show a song even when it currently has no title.
    /// Use the actual composed surface, current profile and native visibility;
    /// temporary full-screen alert pills need no supplemental media polling.
    fn media_refresh_target(&self) -> Option<media::RefreshTarget> {
        if !self.visible || self.run.trial || self.run.hands_off || self.quit
            || self.waiting(Tick::Display) || !win::display_inputs_current() || self.st.display_profiles.pending() { return None; }
        let visible=|h|unsafe{IsWindowVisible(util::hwnd(h)).as_bool() && !IsIconic(util::hwnd(h)).as_bool()};
        self.screens.iter().find_map(|s| {
            if s.side==Side::Gone || !s.profile_inputs_ready() {return None;}
            let shows=self.st.bar_shows(s.m.id,Island::Pill) && s.side.shows(Island::Pill);
            let owner=s.surface(Slot::Bar(Island::Pill));
            let pill=shows && s.side==Side::Here && owner.is_some_and(|p|p.what==What::Island(Island::Pill));
            let panel=self.shown.panel.as_ref().filter(|p|p.monitor==s.m.id);
            let pop=s.surface(Slot::Pop);
            let home=panel.is_some_and(|p|p.what==What::Home && self.st.cfg.home.media);
            let grows=crate::overlay::grows_from(&self.st,&What::Home)==Some(Island::Pill);
            let home_attached=home && grows && shows && owner.is_some_and(|p|p.what==What::Home);
            // Home can fall back to a floating Pop when its owner isn't present.
            let home_pop=home && (!grows || !shows || owner.is_none()) && pop.is_some_and(|p|p.what==What::Home);
            let music_pop=panel.is_some_and(|p|p.what==What::Music) && pop.is_some_and(|p|p.what==What::Music);
            if !(pill||home_attached||home_pop||music_pop) {return None;}
            let consumer=media::visible_consumer(true,visible(s.show)&&visible(s.input),pill,home_attached,home_pop,music_pop)?;
            Some(media::RefreshTarget{display_epoch:win::display_epoch(),monitor:s.m.id,input:s.input,show:s.show,
                consumer,spotify_only:self.st.cfg.bar.spotify_only})
        })
    }
    fn sync_media_refresh(&mut self, composed:bool) {
        let target=self.media_refresh_target();
        let changed=self.to.media_refresh.revise(target,composed);
        let active=self.to.media_refresh.active();
        // The actual timeline properties were already read; an open native
        // Music footer also needs its optional real rate evidence, independent
        // of the user-visible optional pill line.
        let music=self.music_progress_surface_visible();
        let wants_progress=active&&(self.pill_progress_surface_visible()&&self.st.pill()==Pill::Media||music&&self.st.track.is_some());
        if !music{self.cancel(Tick::MusicProgress);}
        let previously=media::PILL_PROGRESS.swap(wants_progress,std::sync::atomic::Ordering::Relaxed);
        if changed||previously&&!wants_progress{self.retire_pill_progress();}
        if !active{self.cancel(Tick::MediaRefresh);}
        else if composed && (changed || !self.waiting(Tick::MediaRefresh)){self.later(Tick::MediaRefresh,0);}
        self.sync_spotify_demand(target.is_some(),composed);
    }
    fn retire_pill_progress(&mut self){
        if let Some(track)=&mut self.st.track{
            if track.pill_progress.take().is_some(){
                if self.st.cfg.bar.song_progress{self.dirty|=topic::PILL;}
                self.dirty|=topic::MEDIA_PROGRESS;
            }
        }
        self.cancel(Tick::PillProgress);self.cancel(Tick::MusicProgress);
    }
    fn clear_media_refresh(&mut self) {
        self.to.media_refresh.revise(None,false);
        media::PILL_PROGRESS.store(false,std::sync::atomic::Ordering::Relaxed);
        self.retire_pill_progress();
        self.cancel(Tick::MediaRefresh);
    }
    fn refresh_media(&mut self) {
        self.sync_media_refresh(false);
        if !self.to.media_refresh.active(){return;}
        if let Some(lease)=self.to.media_refresh.request() {
            if self.to.media.send(media::Cmd::Refresh(lease)).is_err(){self.to.media_refresh.finish(lease);}
        }
        // A slow native call has one slot; another tick never queues behind it.
        self.after(Tick::MediaRefresh,4000);
    }

    fn desktop_index_consumer(&self)->bool{
        self.st.cfg.bar.virtual_desktop_indicator&&self.visible&&!self.run.hands_off&&!self.run.trial&&!self.quit&&!self.game
            &&self.display_focus_current()&&self.screens.iter().any(|s|s.side==Side::Here&&s.profile_inputs_ready()
                &&!self.covered.contains(&s.m.id)&&self.st.bar_shows(s.m.id,Island::Status)&&!self.st.time_only(s.m.id)
                &&s.surface(Slot::Bar(Island::Status)).is_some_and(|p|p.what==What::Island(Island::Status)
                    &&p.page.out.spots.iter().any(|spot|spot.status==Some(smooth_core::status_order::Item::VirtualDesktop))))
    }
    fn revoke_desktop_index(&mut self){
        self.desktop_index_scope.revise(false);self.cancel(Tick::DesktopIndex);
        if self.st.desktop_index.take().is_some(){self.dirty|=topic::CLOCK;}
    }
    fn sync_desktop_index(&mut self,composed:bool){
        if !composed||!self.desktop_index_consumer(){self.revoke_desktop_index();return;}
        self.desktop_index_scope.revise(true);
        if !self.waiting(Tick::DesktopIndex){self.after(Tick::DesktopIndex,0);}
    }
    fn refresh_desktop_index(&mut self){
        if !self.desktop_index_consumer(){self.revoke_desktop_index();return;}
        if self.st.desktop_index.is_some_and(|r|r.position().is_none()){
            self.st.desktop_index=None;self.dirty|=topic::CLOCK;
        }
        if let Some(lease)=self.desktop_index_scope.request(){
            if !os::desktop_index::request(lease,self.desktop_index_scope.guard(lease),self.link.post(Msg::DesktopIndex)){self.desktop_index_scope.finish(lease);}
        }
        self.after(Tick::DesktopIndex,1200);
    }
    /// Start and stop whatever costs something, depending on what is on show.
    fn pill_progress_surface_visible(&self)->bool{
        if !self.visible||self.run.hands_off||self.run.trial||self.quit||!self.display_focus_current()
            ||!self.st.cfg.bar.song_progress{return false;}
        let visible=|h|unsafe{IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()};
        self.screens.iter().any(|s|s.side==Side::Here&&s.profile_inputs_ready()&&self.st.bar_shows(s.m.id,Island::Pill)
            &&s.surface(Slot::Bar(Island::Pill)).is_some_and(|p|p.what==What::Island(Island::Pill))
            &&visible(s.show)&&visible(s.input))
    }
    fn sync_pill_progress(&mut self,composed:bool){
        let now=Instant::now();
        let wake=(composed&&self.pill_progress_surface_visible()&&self.st.pill()==Pill::Media)
            .then(||self.st.pill_progress(now).and_then(|p|p.next_paint(now))).flatten();
        if let Some(wake)=wake{self.at(Tick::PillProgress,wake);}
        else{self.cancel(Tick::PillProgress);}
    }

    /// Only the currently composed visible Music pop may schedule a local
    /// elapsed repaint. Never wake the hidden/displaced popup or a different
    /// monitor, trial view, keyboard-obscured pane or stale display receipt.
    fn music_progress_surface_visible(&self)->bool{
        !self.run.hands_off&&!self.run.trial&&!self.quit&&self.spotify_music_composed()
            &&self.shown.panel.as_ref().and_then(|p|self.screen(p.monitor)).is_some_and(|s|!s.touch_workspace_blocked())
    }
    fn sync_music_progress(&mut self,composed:bool){
        let now=Instant::now();
        let wake=if composed&&self.music_progress_surface_visible(){
            let web=!self.st.external_media()&&self.st.spotify.connect_selected(self.st.track.is_some()).is_some();
            if web{self.st.spotify_panel_progress(now).and_then(|p|p.next)}else{self.st.native_panel_wake(now)}
        }else{None};
        if let Some(wake)=wake{self.at(Tick::MusicProgress,wake);}else{self.cancel(Tick::MusicProgress);}
    }

    fn demand(&mut self, composed: bool) {
        self.sync_desktop_index(composed);
        self.sync_notification_demand();
        if composed { self.sync_stats_scope(true); self.sync_power_scope(true); self.sync_media_refresh(true); }
        else { self.clear_stats_scope(); self.clear_power_scope(); self.clear_media_refresh(); self.revoke_spotify_demand(); self.reset_spotify_control(); }
        self.sync_pill_progress(composed);self.sync_music_progress(composed);
        let layout_visible=self.keyboard_layout_visible();
        if !composed||!self.layout_hint_allowed(layout_visible){self.clear_layout_hint();}
        match idle_poll::layout_timer(layout_visible, self.waiting(Tick::KeyboardLayout)) {
            TimerDemand::Cancel => self.cancel(Tick::KeyboardLayout),
            TimerDemand::Keep => {},
            TimerDemand::Now => self.after(Tick::KeyboardLayout, 0),
        }
        self.demand_pins();
        if self.clock_seconds_visible() {
            if !self.waiting(Tick::ClockSecond) {
                // Refresh immediately after enabling or revealing a clock.
                // The tick itself then aligns to the next real wall-clock boundary.
                self.after(Tick::ClockSecond, 0);
            }
        } else {
            self.cancel(Tick::ClockSecond);
        }
        let current_display=win::display_inputs_current()&&!self.st.display_profiles.pending();
        let widget = match self.shown.panel.as_ref().filter(|_|current_display).map(|p| &p.what) {
            Some(What::Widget(i)) => Some(*i),
            _ => None,
        };
        let measured = |i: &Island| matches!(i, Island::Memory | Island::Cpu | Island::Network);
        let bar=self.visible && !self.game && self.screens.iter().any(|s| s.side==Side::Here &&
            s.profile_inputs_ready() && s.bar.iter().any(|(i,p)| measured(i) && self.st.bar_shows(s.m.id,*i) && p.what==What::Island(*i)));
        let scope = self.stats_scope.current();
        let stats = self.visible && !self.run.hands_off && (scope.capacity.is_some() || scope.top.is_some() || scope.gpu.is_some()
            || widget.is_some_and(|i| measured(&i)) || bar);
        if stats && !self.waiting(Tick::Stats) {
            // Real numbers as soon as possible: the processor's load needs two looks.
            self.after(
                Tick::Stats,
                if self.st.cpu.len() < 2 {
                    250
                } else if widget.is_some() {
                    1000
                } else {
                    2000
                },
            );
        } else if !stats {
            self.cancel(Tick::Stats);
        }
        // The second hand: a running timer, or a song that is being looked at.
        let home = self.shown.panel.as_ref().is_some_and(|p| matches!(p.what, What::Home | What::Music));
        let playing = self.st.track.as_ref().is_some_and(|t| t.playing);
        let timer = self.st.timer.as_ref().and_then(|t| t.next_tick(Instant::now()));
        if let Some(delay) = timer {
            self.after(Tick::Second, delay);
        } else if home && playing {
            self.after(Tick::Second, 1000);
        }
        // When does what the pill shows run out?
        let now = Instant::now();
        let ends = [self.st.volume_until, self.st.toast.as_ref().map(|t| t.until), self.st.code.as_ref().map(|c| c.until), self.st.shot.map(|s| s.until),self.st.lock_key_hint.map(|(_,until)|until),self.st.layout_hint.deadline()];
        if let Some(t) = ends.into_iter().flatten().filter(|t| *t > now).min() {
            self.cancel(Tick::Pill);
            self.at(Tick::Pill, t);
        }
        let dance = self.visible && !self.game && playing && !self.motion.reduced
            && !self.st.pause_wave_for_saver()
            && (!self.st.cfg.general.pause_wave_on_saver||composed)
            && self.screens.iter().any(|s| s.has_wave(&self.st));
        if let Some(generation) = self.level_feed.transition(dance) {
            self.cancel(Tick::WaveIdle);
            let idle = [0.0; audio::BANDS];
            self.st.levels = idle;
            for s in &self.screens {
                s.levels(&idle, if dance { Duration::ZERO } else { Duration::from_millis(250) });
            }
            if dance {
                let link = self.link.clone();
                audio::listen_for(self.st.track.as_ref().map(|t|t.app.clone()).unwrap_or_default(),std::sync::Arc::new(move |values| link.send(Msg::Levels(generation, Instant::now(), values))));
            } else {
                audio::stop_listening();
            }
        }
    }

    fn tick(&mut self, t: Tick) {
        match t {
            Tick::DragRestore=>self.restore_drag_target(),Tick::Outside => self.outside(),
            Tick::CalendarReminders => self.tick_calendar_reminders(),
            Tick::Inbox => {
                if import_calendar(&file("calendar-inbox"), &file("events.json"), &mut self.st.own) {
                    self.st.retire_agenda_edits();
                    self.calendar_inventory_changed();
                    self.dirty |= topic::AGENDA;
                }
                self.after(Tick::Inbox, 3000);
            }
            Tick::MediaRefresh => self.refresh_media(),
            Tick::PillProgress=>{
                // Even if proof expired or the pill's current content has
                // changed, erase the old line from the composed surface.
                if self.pill_progress_surface_visible(){self.dirty|=topic::PILL;}
            }
            Tick::MusicProgress=>{
                // Presentation only; demand re-arms the next exact second or
                // expiry after the actual Music composition. No HTTP/UIA or
                // native media request is issued by this tick.
                if self.music_progress_surface_visible(){self.dirty|=topic::MEDIA_PROGRESS;}
            }
            Tick::LostTrack => {
                let prior=self.st.spotify.connect_selected(self.st.track.is_some()).is_some();
                let external=self.st.external_media();
                self.cancel_native_seek();
                self.st.track = None;
                self.st.cover = None;
                if self.spotify_visible && (external || prior!=self.st.spotify.connect_selected(false).is_some()){
                    // Old remote/native controls cannot survive a source transition.
                    self.reset_spotify_control();self.prime_spotify();self.later(Tick::Spotify,0);
                }else if self.spotify_visible&&!self.st.spotify.web{
                    self.prime_spotify();
                }
                self.dirty |= topic::MEDIA;
            }
            Tick::Spotify => {
                self.sync_media_refresh(false);
                if self.spotify_visible && self.spotify_transition.is_none() && self.media_refresh_target().is_some(){
                    self.prime_spotify();
                    let music=self.panel()==Some(&What::Music)&&self.spotify_initial_queue.is_none()&&self.spotify_music_composed();
                    if crate::spotify_web::connection().is_none(){
                        // Preserve the native desktop-only read path; it has
                        // no Web Player GET and no remote polling authority.
                        if music{crate::spotify::request(&self.link,crate::spotify::Command::Read);}
                    }else if self.spotify_library.library_due(Instant::now(),music,self.st.spotify.ready){
                        // This existing full read fetches and publishes the
                        // actual player FIRST, before any collection pages.
                        // Do not duplicate its player GET with another poll.
                        crate::spotify::request(&self.link,crate::spotify::Command::Read);
                    }else{crate::spotify::request_player(&self.link);}
                    self.after(Tick::Spotify,crate::spotify::PLAYER_MS);
                }
            }
            Tick::SpotifyVolumeExpiry=>{
                if self.spotify_visible{
                    let now=Instant::now();
                    let q=&mut self.st.spotify;
                    if q.volume_deadline().is_none_or(|t|t<=now){
                        if q.volume.take().is_some(){q.volume_report_stale=true;}
                        q.volume_observed_at=None;
                    }
                    if q.read_only_volume_at.is_none_or(|t|!crate::spotify::fresh_observation(t,now,Duration::from_secs(20))){
                        q.read_only_volume=None;q.read_only_volume_at=None;q.volume_report_stale=false;
                    }
                    self.sync_spotify_control();
                    self.dirty|=topic::MEDIA;
                }
            }
            Tick::SpotifyVolumeDrag => self.tick_spotify_volume_drag(),
            Tick::Discord => {
                if self.discord_demand(){
                    if !self.discord_fresh(){
                        // A stalled provider must not retain an authoritative
                        // writable toggle. Keep the descriptive widget, with
                        // unavailable state, until a fresh exact read arrives.
                        if let Some(v)=self.st.discord.as_mut(){
                            if v.muted.take().is_some()|v.deaf.take().is_some()|v.call{
                                v.call=false;self.st.discord_speaking=false;self.dirty|=topic::ALL;
                            }
                        }
                    }
                    crate::discord::probe(&self.link,None,self.st.cfg.bar.discord_mode==2);
                }
                self.after(Tick::Discord,if self.st.discord.is_some(){1400}else{3200});
            }
            Tick::TouchHold => self.touch_hold(),
            Tick::TouchFling => self.touch_fling(),
            Tick::GamePointer => self.update_game_pointer(),
            Tick::KeyboardLayout => {
                if self.keyboard_layout_visible() {
                    let now=Instant::now();
                    let show=self.layout_hint_allowed(true);
                    let (lang,proof)=util::keyboard_language_sample(show);
                    if let Some(label) = self.keyboard_label.sample(lang, now, util::layout_label) {
                        let code = label.unwrap_or_else(|| "—".into());
                        if self.st.layout_code != code {
                            self.st.layout_code = code;
                            self.dirty |= topic::CLOCK;
                        }
                    }
                    if self.st.layout_hint.observe(proof&&show,lang,&self.st.layout_code,now){self.dirty|=topic::PILL;}
                    self.after(Tick::KeyboardLayout, 250);
                }else{self.clear_layout_hint();}
            }
            Tick::BookSave => {self.book_save();}
            Tick::Minute => {
                let previous=self.st.now;
                if !self.run.trial && !self.run.hands_off && self.visible {
                    crate::spotify_web::maintain_library();
                }
                self.st.set_now(util::now());
                let now=self.st.now;
                if !self.run.hands_off && !self.run.trial && self.st.cfg.home.notifications && !self.st.cfg.alerts.calendar_reminders.enabled {
                    let mut due=None;
                    for e in &self.st.own {
                        if e.start>previous.min(now-now.rem_euclid(60)-1).max(now-3600) && e.start<=now && e.title.starts_with("✎ ") && !e.is_all_day(){
                            let item=(e.start,e.title.clone());
                            if !self.st.reminders.contains(&item){self.st.reminders.insert(0,item);due=Some(e.title.clone());}
                        }
                    }
                    if let Some(title)=due{
                        self.st.reminders.truncate(50);
                        self.dirty|=topic::NOTES;
                        if self.st.cfg.alerts.in_pill && !self.quiet(){self.say(tr("Notes"),&title);}
                    }
                }
                self.dirty |= topic::CLOCK | topic::AGENDA;
                self.power();
                self.screen_time();
                self.retry_session();
                if !self.st.cfg.bar.battery_pins.is_empty()&&self.battery_control_visible(){
                    let _=self.to.net.send(net::Cmd::BluetoothDevices);
                }
                self.after(Tick::Minute, (60 - self.st.now.rem_euclid(60)) as u64 * 1000 + 20);
            }
            Tick::ClockSecond => {
                if self.clock_seconds_visible() {
                    // One wall-time sample drives both the displayed second and
                    // the next boundary. Do not sample either side of a rollover.
                    let sampled = Instant::now();
                    let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default();
                    if self.st.set_now(wall.as_secs() as i64) {
                        self.dirty |= topic::CLOCK_SECONDS;
                    }
                    if let Some(ms) = smooth_core::date::wall_clock_delay(self.st.cfg.general.clock_seconds, true, wall.subsec_millis()) {
                        self.at(Tick::ClockSecond, sampled + Duration::from_millis(ms));
                    }
                }
            }
            Tick::Second => {
                if self.st.timer.as_ref().is_some_and(Timer::over) {
                    self.timer_done();
                }
                self.dirty |= topic::TIMER | if self.shown.panel.as_ref().is_some_and(|p| matches!(p.what, What::Home | What::Music)) { topic::MEDIA } else { 0 };
            }
            Tick::Stats => {
                self.sync_stats_scope(false);
                if self.visible && !self.run.hands_off && win::display_inputs_current()&&!self.st.display_profiles.pending() {
                    let _ = self.to.stats.send(jobs::StatsRequest::Sample(self.stats_scope.current()));
                }
            }
            Tick::Pill => {
                let now = Instant::now();
                if self.st.lock_key_hint.is_some_and(|(_,until)|until<=now){self.st.lock_key_hint=None;}
                self.st.layout_hint.expire(now);
                if self.st.toast.as_ref().is_some_and(|t| t.until <= now) {
                    self.st.toast = None;
                }
                if self.st.code.as_ref().is_some_and(|c| c.until <= now) {
                    self.st.code = None;
                    if self.soft && self.panel() == Some(&What::Code) {
                        self.close(false);
                    }
                }
                self.shot_expires();
                self.dirty |= topic::PILL | topic::NOTES;
            }
            Tick::WaveIdle => {
                if self.level_feed.expire(Instant::now()) {
                    let idle = [0.0; audio::BANDS];
                    self.st.levels = idle;
                    for s in &self.screens { s.levels(&idle, Duration::from_millis(250)); }
                } else if let Some(at) = self.level_feed.deadline() {
                    self.at(Tick::WaveIdle, at);
                }
            }
            Tick::StashCodes => self.expire_code_offers(),
            Tick::Paste => self.go_on_pasting(),
            Tick::Land => self.land(),
            Tick::Level => self.level(),
            Tick::Windows => {
                self.windows();
                self.look_around();
            }
            Tick::Passing => {
                if !self.display_focus_current(){self.cancel_focus_for_new_switch();return;}
                if let Some(p) = self.passing.take() {
                    let ours = self.screens.iter().any(|s| s.input == p.holder);
                    if ours && wins::foreground() == p.holder && self.shown.panel.is_none() && wins::exists(p.before) {
                        wins::activate(p.before);
                    }
                }
            }
            Tick::FocusRequest => {
                if self.focus_request.as_ref().is_some_and(|p| matches!(p.target, FocusTarget::App { .. })) {
                    self.windows();
                }
                self.try_focus_request(false);
            }
            Tick::Haul => self.haul(),
            Tick::DesktopIndex=>self.refresh_desktop_index(),
            Tick::Look => {
                self.look_around();
                if self.st.cfg.bar.experimental_touch{self.sync_touch_policy();}
                if self.failed < GIVE_BACK && keys::needs_start() {
                    self.take_keys();
                }
                self.after(Tick::Look, 2000);
            }
            Tick::Cover => {
                if !self.run.trial && taskbar::replacing() {
                    // Foreground changes also happen while the fullscreen window is temporarily
                    // inactive or reclassified; the native bar still belongs to this takeover.
                    taskbar::cover_or_retry();
                    self.after(Tick::Cover, 500);
                }
            }
            Tick::StripCheck => self.recheck_strips(),
            Tick::Tip => self.show_tip(),
            Tick::PillMediaHover=>self.sync_pill_hover(true),
            Tick::Unhover => {
                if self.soft {
                    self.close(false);
                }
            }
            Tick::MoveSizeCheck => {if self.observe_native_move_size(){self.aside();}}
            Tick::MoveSizeProbe => {
                if self.move_size_probes==0{return;}
                self.move_size_probes-=1;
                if self.observe_native_move_size(){self.aside();}
                if self.move_size_probes>0&&!self.native_move_size&&self.native_move_enabled(){
                    self.after(Tick::MoveSizeProbe,40);
                }
            }
            Tick::Reveal => {
                if self.observe_native_move_size(){self.aside();}
                if self.native_move_size{return;}
                if let Some(s) = self.screens.iter().find(|s| s.side != Side::Here && !self.covered.contains(&s.m.id) && self.at_edge(s)) {
                    self.revealed = Some(s.m.id);
                    self.look_around();
                }
            }
            Tick::Hop => self.hop(),
            Tick::Switcher => self.open_switcher(),
            Tick::Apps => {
                if self.apps_inflight.is_some() {
                    self.after(Tick::Apps, 1200);
                    return;
                }
                self.apps_at = None;
                self.refresh_apps();
                if let Some(ms) = self.apps_again.pop() {
                    self.after(Tick::Apps, ms);
                }
            }
            Tick::Files => {
                let q = self.st.draft(Field::Search).trim().to_string();
                if self.file_search_visible() && self.st.rank == Rank::Relevant && self.st.cfg.search.files && !q.starts_with('>') && q.chars().nth(1).is_some() {
                    self.files_turn = Some(jobs::files(&self.link, q));
                }
            }
            Tick::Towns => {
                // This was scheduled by an explicit edit. Preserve the existing
                // debounce even if the user closes Settings before it fires.
                if !self.quit && self.st.cfg.weather.town.is_none() {
                    let q = self.st.draft(Field::Town).trim().to_owned();
                    if let Some(id) = self.st.towns.begin(&q) {
                        jobs::towns(&self.link, id, &q);
                    }
                }
            }
            Tick::Pins => {
                self.poll_pin_snapshot(false, false);
                if let Some(ms) = self.pin_demand().interval(self.panel() == Some(&What::Start)) {
                    self.after(Tick::Pins, ms);
                }
            }
            Tick::BatteryReadAge => {
                let now=Instant::now();
                self.st.battery_history.expire(now);
                // Only presentation changes. Expiring a number must never
                // remove a pin or change live discovery/control permissions.
                self.dirty|=topic::NET;
                if let Some(next)=self.st.battery_history.next(now){self.at(Tick::BatteryReadAge,next);}
            }
            Tick::RadioBattery => {
                // Never keep a disconnected or stalled receiver's last charge indefinitely.
                if self.radio_expires_at.is_some_and(|at| at <= Instant::now()) {
                    self.radio_expires_at = None;
                    if self.st.radio_devices.take().is_some() {
                        self.retire_battery_edits();
                        self.dirty |= topic::NET;
                    }
                }
                let open = win::display_inputs_current()&&!self.st.display_profiles.pending() && self.panel() == Some(&What::Quick(Quick::Bluetooth));
                if open || self.radio_battery_pinned() {
                    self.to.radio_devices.request(&self.headsetcontrol, true);
                    self.after(Tick::RadioBattery, if open { 15_000 } else { 30_000 });
                }
                if let Some(expires) = self.radio_expires_at {
                    self.at(Tick::RadioBattery, expires);
                }
            }
            Tick::NativeStartEditor => self.watch_native_start_editor(),
            Tick::Rescan => {
                let cmd = match self.panel() {
                    Some(What::Quick(Quick::Wifi)) => net::Cmd::Scan,
                    Some(What::Quick(Quick::Bluetooth)) => net::Cmd::BluetoothDevices,
                    _ => return,
                };
                let _ = self.to.net.send(cmd);
                self.after(Tick::Rescan, 10_000);
            }
            Tick::Weather => {
                if let Some(t) = &self.st.cfg.weather.town {
                    if let Some(ticket) = self.weather_refresh.begin() {
                        jobs::weather(&self.link, ticket, t);
                    }
                    self.after(Tick::Weather, 30 * 60_000);
                }
            }
            Tick::Calendars => {
                let urls = self.st.cfg.feeds.calendars.clone();
                if !self.run.hands_off && !urls.is_empty() {
                    if let Some(ticket) = self.calendar_refresh.begin() {
                        self.st.calendar_busy=true;
                        self.dirty|=topic::VIEW;
                        jobs::calendars(&self.link, ticket, urls);
                    }
                    self.after(Tick::Calendars, 5 * 60_000);
                }
            }
            Tick::Github => {
                if !self.st.cfg.feeds.github.is_empty() {
                    jobs::github(&self.link, &self.st.cfg.feeds.github);
                    self.after(Tick::Github, 60 * 60_000);
                }
            }
            Tick::Limits => {
                jobs::limits(&self.link, &self.st.cfg.ai, &self.claude_access,&self.codex_access);
                self.after(Tick::Limits, if self.st.cfg.bar.order.contains(&Island::Ai) { 60_000 } else { 600_000 });
            }
            Tick::Agents if self.st.cfg.alerts.agents != Agents::Off => {
                let now = smooth_platform::agents::root().and_then(|r| smooth_platform::agents::stamp(&r));
                if now != self.agents_at {
                    self.agents_at = now;
                    jobs::agents(&self.link);
                }
                self.after(Tick::Agents, 2000);
            }
            Tick::Agents => {
                (self.agents_at, self.st.agents) = (None, None);
                self.dirty |= topic::APPS | topic::PILL;
            }
            Tick::Update => {
                if self.st.cfg.general.updates { self.check_update(false); }
            }
            Tick::Clean if !self.run.updates_allowed() => {},
            Tick::Clean if self.st.update.busy() => self.after(Tick::Clean, 5000),
            Tick::Clean => crate::update::clean(),
            Tick::Save => self.save(),
            Tick::Restyle => self.restyle(),
            Tick::StripStyle => {
                for screen in &self.screens { let _=screen.style_base(&self.st); }
            }
            Tick::Display => self.rebuild(),
            Tick::Trim => {
                if self.shown.panel.is_none() {
                    self.thin_out();
                    self.gfx.trim();
                    util::give_back();
                }
            }
            Tick::TrayClick => self.tray_click = None,
            Tick::TrayToggle => self.tick_tray_toggle(),
            Tick::TrayMenu => self.tray_foreground(true),
            Tick::TrayPopup => { self.tray_popup_input(); }
            Tick::TrayHandoff => { self.tray_handoff_input(); }
        }
    }

    // What the system says.

    fn event(&mut self, e: Ev) {
        match e {
            Ev::ClickActivation(input,previous,intent,proof)=>{
                self.cancel_pending_tray_toggle();
                self.cancel_tray_loan();
                if intent==win::ClickIntent::Tray && !proof.is_some_and(|p|p.previous.hwnd()==previous&&p.down.input==input){return;}
                if win::display_inputs_current()&&!self.run.hands_off&&previous!=0&&wins::exists(previous)&&
                    self.screens.iter().any(|s|s.input==input)&&!self.screens.iter().any(|s|s.input==previous){
                    self.focus_request=None;self.cancel(Tick::FocusRequest);
                    if intent==win::ClickIntent::Tray {
                        self.click_activation=None;self.before=0;self.click_tray_activation=proof;
                        self.passing=None;self.cancel(Tick::Passing);
                    }else{self.before=previous;self.click_activation=Some((input,previous));}
                    os::shell_trace::note("click.borrow",[input as i64,previous as i64,wins::foreground() as i64,0,0]);
                }
            }
            Ev::Active(h, on) => {
                self.sync_touch_keyboard_scope();
                if !on&&(self.tray_handoff.as_ref().is_some_and(|p|p.input()==h)||self.click_tray_activation.is_some_and(|p|p.down.input==h)){self.cancel_tray_loan();}
                if !self.screens.iter().any(|s| s.input == h) {
                    return;
                }
                // Old WM_ACTIVATE messages may arrive after moving between Smooth's monitors.
                // An intentional return of the keyboard has already reset active.
                let front_is_ours = self.has_keyboard();
                if on && !front_is_ours {
                    return;
                }
                let lost = !on && self.active && !front_is_ours;
                self.last_ime=None;
                self.active = front_is_ours;
                if self.tray_menu.is_some(){self.tray_foreground(false);return;}
                if lost {
                    self.reset_touch();
                    if !self.soft && transient_panel(self.panel()) && !matches!(self.panel(), Some(What::Music | What::Quick(Quick::Tray))) {
                        self.close(false);
                    } else {
                        self.close_menu();
                    }
                }
            }
            Ev::Shell(code, h) => self.shell(code, h),
            Ev::OverlayRetired(h)=>{
                if let Some(monitor)=self.screens.iter().find(|s|s.input==h||s.show==h).map(|s|s.m.id){
                    self.retire_f13_overlay_authority(&[monitor]);
                    if self.shown.menu.as_ref().is_some_and(|p|p.monitor==monitor&&matches!(p.what,What::Menu(Menu::AppRecent(_)))){
                        self.close_menu();
                    }
                }
            }
            Ev::OverlayVisibility(h) => {
                self.status_overlay_lost(h);
                // The native event retires its exact view even if the
                // same physical HWND has already been shown again.
                let owner=|p:&Panel|self.screen(p.monitor).is_some_and(|s|s.input==h||s.show==h);
                let quick=self.shown.panel.as_ref().is_some_and(|p|p.what==What::Quick(Quick::Main)&&owner(p));
                let recent=self.shown.menu.as_ref().is_some_and(|p|matches!(p.what,What::Menu(Menu::AppRecent(_)))&&owner(p));
                if quick{self.retire_brightness_group_view();}
                if recent{self.close_menu();}
                if let Some(monitor)=self.screens.iter().find(|s|s.input==h||s.show==h).map(|s|s.m.id){
                    self.retire_f13_overlay_authority(&[monitor]);
                }
                if self.battery_edit_panel()&&self.shown.panel.as_ref().and_then(|p|self.screen(p.monitor))
                    .is_some_and(|s|s.input==h||s.show==h){self.retire_battery_edits();}
                // A reported hide retires its exact window lease even if it
                // was already shown again before this queued event arrived.
                if self.power_scope.current().is_some_and(|l|l.target.input==h || l.target.show==h){
                    self.clear_power_scope();
                }
                if self.visible && self.screens.iter().any(|s| s.input == h || s.show == h) {
                    // A shell action may alter either HWND independently of our logical side.
                    // Re-read coverage before restoring anything and coalesce our own hide events.
                    self.after(Tick::Windows, 60);
                }
            }
            Ev::Clipboard => {
                if self.st.cfg.feeds.clipboard { self.to.clips.request(); }
            }
            Ev::Settings(what) => {
                // A Windows privacy setting can have changed while the
                // transient read-only Recent labels were shown. Drop the
                // view, not a background read, and never cache its labels.
                if self.shown.menu.as_ref().is_some_and(|p|matches!(p.what,What::Menu(Menu::AppRecent(_)))){self.close_menu();}
                self.refresh_open_hibernate();
                if self.st.invalidate_status_date() { self.dirty |= topic::VIEW | topic::CLOCK; }
                // SPI_SETDESKWALLPAPER
                if what == 0x14 {
                    self.wallpaper();
                }
                let look = util::system_look();
                if look != self.st.look || self.st.cfg.look.accent=="windows" {
                    self.st.look = look;
                    self.look();
                    self.restyle();
                    self.wallpaper();
                }
                self.refresh_regional_clock_digits();
                self.after(Tick::Display, 400);
            }
            Ev::Display => {
                self.invalidate_display_topology();
                self.invalidate_brightness();
                self.after(Tick::Display, 400);
            }
            Ev::Resumed => {
                self.refresh_regional_clock_digits();
                self.invalidate_display_topology();
                self.invalidate_brightness();
                self.after(Tick::Display, 800);
                self.after(Tick::Cover, 0);
                self.after(Tick::Minute, 0);
                self.calendar_inventory_changed();
                for t in [Tick::Weather, Tick::Calendars, Tick::Github] {
                    self.later(t, 8000);
                }
                let _ = self.to.net.send(net::Cmd::Refresh);
            }
            Ev::Visible(on) => {
                if !on { self.cancel_unsubmitted_auto_elevation(); }
                if self.visible!=on {self.st.retire_agenda_edits();self.dirty|=topic::AGENDA;}
                if !on {self.st.disk_choice.retire();}
                if !on&&self.st.cfg.general.hibernate_menu{self.retire_hibernate_offers();}
                if !on {self.retire_brightness_group_view();self.st.retire_gpu_select();}
                if !on { self.reset_touch(); self.clear_layout_hint(); self.reset_weather_detail(); self.st.retire_timer_actions(); self.local_calendar_refresh.invalidate(); self.retire_clip_ocr(); }
                if !on && self.st.clip_qr.take().is_some() { self.dirty |= topic::CLIP_SELECTION; }
                if !on {self.cancel_scrollbar_drag();self.cancel_status_drag();self.retire_rollback_preview();}
                if self.visible!=on{self.retire_battery_edits();}
                self.screen_time();
                self.visible = on;
                if !on{self.stop_discord();}else if self.discord_demand(){self.after(Tick::Discord,0);}
                self.sync_touch_policy();
                if !on {self.clear_calendar_toast();self.revoke_desktop_index();}
                self.sync_media_refresh(false);
                self.sync_power_scope(false);
                self.sync_discrete_shortcuts();
                self.sync_stats_scope(false);
                self.sync_notification_demand();
                self.update_drop_access();
                if on {
                    self.after(Tick::Cover, 0);
                    if self.strip_check_allowed() { self.after(Tick::StripCheck, 600); }
                } else {
                    self.cancel(Tick::StripCheck);
                    self.cancel_file_search();
                    self.focus_request = None;
                    self.cancel(Tick::FocusRequest);
                }
                self.dirty |= topic::CLOCK;
            }
            Ev::Power => {self.power();self.refresh_open_hibernate();},
            Ev::Explorer => {
                // Our own tray also broadcasts TaskbarCreated, once per top-level
                // window. Do not remove and re-register a healthy appbar each time.
                // Explorer can also recreate a secondary tray without changing the primary.
                self.after(Tick::Cover, 0);
                let current = taskbar::primary_identity();
                if current == self.explorer_bar { return; }
                self.explorer_bar = current;
                // A new taskbar knows nothing about the old one, nor about our strips.
                if !self.run.trial {
                    taskbar::cover_again();
                }
                for s in &mut self.screens {
                    s.forget_strip();
                }
                self.reserve();
            }
            Ev::Strip(show) => {
                if self.strip_check_allowed() && self.screens.iter().any(|s| s.show == show && s.has_strip()) {
                    self.after(Tick::StripCheck, 400);
                }
            }
            Ev::Ending => {
                self.save_session();
                self.screen_time();
                self.save();
            }
            Ev::Call(Call::Quit) => self.quit(),
            Ev::Call(Call::Show) => self.open(What::Settings(Page::General), None, None),
            Ev::Drop(origin,payload) => self.dropped(origin,payload),
            Ev::Drag(origin,at,policy,intent) => self.dragged(origin,at,policy,intent),
            Ev::Ask(h, n, a) => self.asked(h, n, a),
            e => self.input(e),
        }
    }

    fn shell(&mut self, code: u32, h: isize) {
        const ACTIVATED: [u32; 2] = [4, 0x8004];
        const FLASH: u32 = 0x8006;
        if code == FLASH {
            if let Some(FocusRequest { target: FocusTarget::App { flashed, .. }, .. }) = self.focus_request.as_mut() {
                *flashed = Some(h);
                self.after(Tick::FocusRequest, 0);
            }
            if self.pass_to(h) { return; }
        }
        if code == FLASH {
            if h != self.st.active && self.st.attention.insert(h) {
                self.dirty |= topic::APPS;
                if let Some(id) = self.st.owner.get(&h).cloned() {
                    self.poke(&id, Poke::Hop(LEAP));
                    self.chat_attention(h,id);
                }
            }
            return;
        }
        if ACTIVATED.contains(&code) {
            self.activated();
            self.tray_handoff_input();
            let popup_input = self.tray_popup_input();
            for s in &self.screens {
                // A known native popup from this exact detached group, or the
                // existing explicit right-click handoff, may stay above its bar.
                if popup_input != Some(s.input) && !self.tray_menu.as_ref().is_some_and(|menu| menu.input == s.input) {
                    s.raise();
                }
            }
        }
        self.after(Tick::Windows, 40);
    }
    /// Something is about to be started: its window is to have the keyboard.
    pub fn expect(&mut self) {
        self.cancel_pending_tray_toggle();
        self.cancel_tray_loan();
        self.focus_request = None;
        let known = self.st.wins.iter().filter(|w| !w.minimized).map(|w| w.hwnd).collect();
        let holder = wins::foreground();
        self.passing = Some(Passing { holder, before: self.before, known });
        // Started from the bar, the keyboard is with another program, where somebody may go on typing.
        let ours = self.screens.iter().any(|s| s.input == holder);
        self.later(Tick::Passing, if ours { 15_000 } else { 5000 });
        wins::let_forward();
    }
    /// This is the window that was started, or one that wants to come forward and may not.
    fn pass_to(&mut self, h: isize) -> bool {
        if !self.display_focus_current(){self.cancel_focus_for_new_switch();return false;}
        let Some(p) = self.passing.take() else { return false };
        self.cancel(Tick::Passing);
        // Somebody else has the keyboard by now, most likely the right one.
        let still = wins::foreground() == p.holder && h != p.holder;
        if still {
            wins::activate(h);
        }
        still
    }

    pub(crate) fn display_focus_current(&self)->bool {
        win::display_inputs_current()&&!self.st.display_profiles.pending()
    }
    pub(crate) fn local_anchor_inputs_current(&self)->bool {
        self.visible&&!self.run.hands_off&&!self.run.trial&&!self.quit&&self.display_focus_current()
    }
    /// Snapshot the actual foreground root and raw PID; never use the
    /// cached active task as proof of the current keyboard owner.
    fn switch_front_raw(&self) -> Option<(isize,crate::switch_session::Target)> {
        let front=wins::foreground();
        let root=wins::root_owner(front);
        let pid=wins::pid(util::hwnd(root));
        (front!=0&&root!=0&&pid!=0&&wins::exists(root)&&wins::foreground()==front)
            .then_some((front,crate::switch_session::Target{hwnd:root,pid}))
    }
    fn switch_front(&self) -> Option<crate::switch_session::Target> {
        self.switch_front_raw().map(|(_,root)|root)
    }
    pub(crate) fn switch_snapshot(&self) -> Option<(isize,crate::switch_session::Target,crate::switch_session::Target)> {
        let (raw,front)=self.switch_front_raw()?;
        let own=self.screens.iter().any(|s|s.input==raw||s.input==front.hwnd);
        let previous=own.then(||{
            let before=self.click_activation.filter(|(input,_)|*input==raw)
                .map_or(self.before,|(_,previous)|previous);
            let root=wins::root_owner(before);
            let pid=wins::pid(util::hwnd(root));
            (root!=0&&pid!=0&&wins::exists(root)).then_some(crate::switch_session::Target{hwnd:root,pid})
        }).flatten();
        (self.switch_front_raw()==Some((raw,front)))
            .then_some((raw,front,crate::switch_session::origin(front,own,previous)))
    }
    pub(crate) fn capture_switch_monitor(&self,monitor:isize)->Option<crate::switch_session::MonitorScope>{
        let epoch=win::display_epoch();
        let input=self.screen(monitor).filter(|s|s.profile_inputs_ready())?.input;
        let scope=crate::switch_session::MonitorScope::new(monitor,input,epoch);
        self.switch_monitor_current(scope).then_some(scope)
    }
    pub(crate) fn switch_monitor_current(&self,scope:crate::switch_session::MonitorScope)->bool{
        self.st.cfg.general.switch_this_screen&&self.display_focus_current()
            &&scope.current(win::display_epoch(),
                self.screen(scope.monitor).filter(|s|s.profile_inputs_ready()).map(|s|s.input))
    }
    pub(crate) fn switch_current_front(&self,id:u64)->Option<(crate::switch_session::Target,crate::switch_session::Target)> {
        if !self.display_focus_current()||!keys::switch_allowed(id){return None;}
        let scope=self.switch_session.monitor(id);
        if self.st.cfg.general.switch_this_screen!=scope.is_some()
            ||scope.is_some_and(|s|!self.switch_monitor_current(s)){return None;}
        let expected=self.switch_session.origin(id)?;
        let (_,front,origin)=self.switch_snapshot()?;
        (expected==origin).then_some((front,origin))
    }
    pub(crate) fn switch_gesture_current(&self,id:u64)->bool {
        self.switch_current_front(id).is_some()
    }
    /// A long gesture can briefly focus our input HWND above a game. Save a
    /// return receipt only before that explicit open, while its raw previous
    /// foreground and the exact visible destination are still known.
    pub(crate) fn open_switcher_on(&mut self,id:u64,monitor:isize) {
        use crate::switch_session::{CancelFocus,Target};
        self.switch_return=(||{
            if !self.local_anchor_inputs_current(){return None;}
            let (raw,external,origin)=self.switch_snapshot()?;
            if self.switch_session.origin(id)!=Some(origin)||external!=origin||
                !(self.covered.contains(&monitor)||wins::fullscreen(raw).is_some()||win::hidden_pointer().is_some()){
                return None;
            }
            let input=self.screen(monitor).filter(|s|s.profile_inputs_ready())?.input;
            let source=wins::WindowBirth::capture(raw)?;
            let holder=wins::WindowBirth::capture(input)?;
            (source.pid()==origin.pid&&holder.pid()==std::process::id()&&source.pid()!=holder.pid()
                &&wins::foreground()==raw&&keys::latest_switch()==id).then_some(SwitchFocusReturn{
                    scope:CancelFocus{id,holder:Target{hwnd:input,pid:holder.pid()},origin},holder,source,raw,monitor,
                })
        })();
        self.open(What::Switcher,Some(monitor),None);
    }
    pub(crate) fn discard_switch_return(&mut self) {self.switch_return=None;}
    pub(crate) fn return_cancelled_switch_focus(&mut self,id:u64) {
        let Some(p)=self.switch_return.take()else{return;};
        let same_scene=self.shown.panel.as_ref().is_some_and(|s|s.what==What::Switcher&&s.monitor==p.monitor)
            &&self.screen(p.monitor).is_some_and(|s|s.input==p.scope.holder.hwnd&&s.profile_inputs_ready());
        if p.scope.id!=id||!same_scene||!self.local_anchor_inputs_current()||!p.holder.live()||!p.source.live()
            ||wins::root_owner(p.raw)!=p.scope.origin.hwnd{return;}
        let h=util::hwnd(p.raw);
        if unsafe{!IsWindowVisible(h).as_bool()||IsIconic(h).as_bool()}
            ||!p.scope.permits(keys::latest_switch(),self.switch_current_front(id))
            ||wins::foreground()!=p.scope.holder.hwnd{return;}
        // One normal foreground request only. Don't restore a minimized
        // game, replay a key, call the elevated helper or keep retrying.
        let _=win::focus_now(p.raw);
    }
    fn switch_target_live(target:crate::switch_session::Target)->bool{
        wins::exists(target.hwnd)&&wins::root_owner(target.hwnd)==target.hwnd&&wins::pid(util::hwnd(target.hwnd))==target.pid
    }
    fn switch_focus_current(&self,lease:crate::switch_session::FocusLease)->bool{
        self.switch_front().is_some_and(|front|lease.accepts(front))
    }
    fn switch_focus_attempt(&self,id:u64,initial:bool)->Option<bool>{
        crate::switch_session::focus_attempt(id,keys::latest_switch(),self.hook_policy().alt_tab,initial)
    }
    pub(crate) fn cancel_focus_for_new_switch(&mut self) {
        self.passing = None;
        self.focus_request = None;
        self.cancel(Tick::Passing);
        self.cancel(Tick::FocusRequest);
    }

    fn begin_focus_request(&mut self, target: FocusTarget, lifetime: Duration) -> u64 {
        self.cancel_pending_tray_toggle();
        let holder = wins::root_owner(wins::foreground());
        let previous = if self.has_keyboard() { wins::root_owner(self.before) } else { holder };
        self.passing = None;
        self.cancel(Tick::Passing);
        self.cancel(Tick::FocusRequest);
        self.focus_serial = self.focus_serial.wrapping_add(1);
        self.focus_request = Some(FocusRequest { serial: self.focus_serial, holder, previous, target, profile: None,tray:None,completed_switch:None, until: Instant::now() + lifetime, attempts: 0 });
        self.focus_serial
    }

    /// A click on the dock, Start result, thumbnail or completed switcher is explicit consent to
    /// focus this one target. If restore is still queued, try again without emulating more input.
    pub fn select_window(&mut self, handle: isize, monitor: isize) {
        self.select_window_for_pid(handle, monitor, None);
    }
    pub(crate) fn select_window_for_pid(&mut self, handle: isize, monitor: isize, expected: Option<u32>) {
        self.select_window_inner(handle, monitor, expected, true, None, None, None);
    }
    pub(crate) fn select_completed_switch_window(&mut self, handle: isize, monitor: isize, pid: u32, gesture:u64, front:crate::switch_session::Target, origin:crate::switch_session::Target) {
        // The exact gesture has just been completed locally. Activating its
        // chosen HWND is not an unrelated click that should cancel a later Alt.
        // Closing the sheet clears the generic previous-window field. Carry
        // the exact actual holder validated at completion, not that mutable field.
        if self.switch_front()!=Some(front){return;}
        self.select_window_inner(handle, monitor, Some(pid), false, None, None, Some((gesture,front,origin)));
    }
    /// A taskbar tile or its preview already proved the listed PID. Capture
    /// the actual frame PID separately and never leave the clicked task's
    /// monitor-local scope during its bounded foreground retry.
    pub(crate) fn select_task_window(&mut self, id: &str, handle: isize, monitor: isize, listed: u32) {
        let raw = wins::pid(util::hwnd(handle));
        let Some(catalog) = CatalogFocus::new(listed, raw, self.st.own_only(monitor).then_some(monitor)) else { return; };
        if self.st.known_browser_profile(id) {
            self.select_profile_window_scoped(id, handle, monitor, listed, Some(catalog));
        } else {
            self.select_window_inner(handle, monitor, Some(raw), true, None, Some(catalog), None);
        }
    }
    /// Search captured both identities at result binding time. Preserve
    /// that existing exact proof across asynchronous restore attempts too;
    /// search is global, regardless of the app bar's monitor preference.
    pub(crate) fn select_searched_window(&mut self, handle: isize, monitor: isize, listed: u32, raw: u32) {
        let Some(catalog) = CatalogFocus::new(listed, raw, None) else { return; };
        self.select_window_inner(handle, monitor, Some(raw), true, None, Some(catalog), None);
    }
    pub(crate) fn select_profile_window(&mut self, id: &str, handle: isize, monitor: isize, expected: u32) {
        self.select_profile_window_scoped(id, handle, monitor, expected, None);
    }
    fn select_profile_window_scoped(&mut self, id: &str, handle: isize, monitor: isize, expected: u32, catalog: Option<CatalogFocus>) {
        let os::apps::ProfileLaunch::Ready(p) = self.st.browser_launch(id) else { return; };
        let p = p.clone();
        if !wins::exact_window_identity(handle, expected).is_some_and(|(a, e)| p.matches_window(&a, &e)) { return; }
        // Profile proofs already require the exact Chromium HWND PID; a
        // hosted-content PID must not weaken that existing equality rule.
        self.select_window_inner(handle, monitor, Some(expected), true, Some(p), catalog, None);
    }
    fn select_window_inner(&mut self, handle: isize, monitor: isize, expected: Option<u32>, cancel_switch: bool,
        profile: Option<os::apps::BrowserProfile>, catalog: Option<CatalogFocus>, completed:Option<(u64,crate::switch_session::Target,crate::switch_session::Target)>) {
        self.clear_tray_menu();
        if self.run.hands_off { return; }
        let pid = wins::pid(util::hwnd(handle));
        if handle == 0 || pid == 0 || expected.is_some_and(|p| p != pid)
            || catalog.is_some_and(|lease| lease.raw_pid != pid || !lease.live(handle)) { return; }
        if completed.is_some_and(|(id,front,_)|self.switch_front()!=Some(front)||self.switch_focus_attempt(id,true).is_none()){return;}
        if cancel_switch { self.cancel_switch_for_action(); }
        self.accept_click_activation();
        os::shell_trace::note("choose.window", [handle as i64, pid as i64, monitor as i64, wins::foreground() as i64, 0]);
        let serial = self.begin_focus_request(FocusTarget::Window { handle, pid, catalog }, Duration::from_millis(900));
        if completed.is_some_and(|(_,front,_)|self.switch_front()!=Some(front)||
            !self.focus_request.as_ref().is_some_and(|request|request.holder==front.hwnd)){
            self.cancel_focus_for_new_switch();return;
        }
        if let Some(request) = self.focus_request.as_mut(){
            request.profile=profile;
            request.completed_switch=completed.map(|(id,holder,origin)|{
                let previous=(request.previous==origin.hwnd&&Self::switch_target_live(origin)).then_some(origin);
                crate::switch_session::FocusLease{id,holder,previous}
            });
        }
        self.close(false);
        self.try_focus_request(true);
        let front = wins::root_owner(wins::foreground());
        if completed.is_none_or(|(id,_,_)|self.switch_focus_attempt(id,true)==Some(true))
            && catalog.is_none_or(|lease| lease.live(handle))
            && self.focus_request.as_ref().is_some_and(|p| p.serial == serial && p.still_ours(front)
                && p.completed_switch.is_none_or(|lease|self.switch_focus_current(lease))) {
            let switch_front=completed.and_then(|(id,_,_)|
                self.switch_front().filter(|front|self.focus_request.as_ref().and_then(|p|p.completed_switch)
                    .is_some_and(|lease|lease.accepts(*front))).map(|front|(id,front)));
            if completed.is_some()&&switch_front.is_none(){self.cancel_focus_for_new_switch();return;}
            if let Some(previous) = self.borrow_fullscreen_focus(monitor,switch_front) {
                let own = wins::root_owner(wins::foreground());
                let previous_root=wins::root_owner(previous);
                if completed.is_some(){
                    let verified=switch_front.map(|(_,prior)|prior).filter(|prior|prior.hwnd==previous_root&&Self::switch_target_live(*prior))
                        .zip(self.switch_front().filter(|holder|self.screens.iter().any(|s|s.input==holder.hwnd)));
                    if let Some((prior,holder))=verified{
                        if let Some(p)=self.focus_request.as_mut(){
                            if let Some(lease)=p.completed_switch.as_mut(){lease.holder=holder;lease.previous=Some(prior);}
                        }
                    }else{self.cancel_focus_for_new_switch();self.before=0;return;}
                }
                if let Some(p) = self.focus_request.as_mut() {
                    p.holder = own;
                    p.previous = previous_root;
                }
                self.before = 0;
                self.try_focus_request(false);
            }
        }
    }

    /// Current catalog proof for the one potential window, not a process
    /// basename guess or an independently chosen browser-profile launch.
    fn tray_fallback_catalog(&self,window:&wins::TrayWindow,catalog:CatalogFocus)->Option<(String,String)> {
        let h=window.handle();let owner=window.owner();
        if catalog.raw_pid!=owner||catalog.listed_pid!=owner||!catalog.live(h)||!window.still_sole(){return None;}
        let mut candidates=self.st.wins.iter().filter(|w|w.hwnd==h&&w.pid==owner);
        let w=candidates.next()?;if candidates.next().is_some(){return None;}
        let id=self.st.owner.get(&h)?;
        let exe=util::process_path(owner)?;
        if !exe.eq_ignore_ascii_case(&w.exe)||!tray_ordinary_executable(&exe,id)
            ||self.st.known_browser_profile(id)||self.st.known_browser_profile(&w.aumid){return None;}
        (catalog.live(h)&&window.still_sole()).then_some((id.clone(),exe))
    }

    /// Only after the real pointer left action's entire callback was denied.
    /// A true result means this scoped request owns completion/denial; not a
    /// promise that Windows already granted foreground. The caller must not
    /// close the Quick tray or start a generic callback handoff on this route.
    pub(crate) fn tray_denied_fallback(&mut self,i:usize,at:crate::acts::At,c:tray::Click,delivery:tray::Delivery,
        key:&tray_popup::ClickKey,owner:&tray::PopupOwner,stamp:Option<u32>,callback_front:isize)->bool {
        if !tray_denied_click(c,delivery,at.keyboard)||!self.visible||self.run.hands_off||self.run.trial
            ||!self.display_focus_current()||at.monitor!=key.monitor()||self.tray_click_key(i,at).as_ref()!=Some(key){return false;}
        let Some(stamp)=stamp.filter(|s|win::last_input_stamp()==Some(*s)) else{return false;};
        let Some(icon)=self.tray_fallback_icon(key) else{return false;};
        if owner.pid()!=key.owner_pid()||tray::popup_owner(icon).as_ref()!=Some(owner){return false;}
        let Some(window)=wins::sole_tray_window(owner.pid(),owner.process_created()) else{return false;};
        let Some(catalog)=CatalogFocus::new(owner.pid(),owner.pid(),self.st.own_only(at.monitor).then_some(at.monitor)) else{return false;};
        let Some((app_id,executable))=self.tray_fallback_catalog(&window,catalog) else{return false;};
        let holder=wins::foreground();let input=key.input();
        if holder==0||holder!=callback_front||win::last_input_stamp()!=Some(stamp)||!self.display_focus_current(){return false;}
        let previous=self.tray_borrow(key).filter(|(h,_)|*h==holder&&holder==input).map(|(_,proof)|proof);
        // If a gesture borrowed the source HWND, that exact former-window
        // proof is reused. Never create a new return authorization now.
        self.accept_click_activation();
        self.cancel_switch_for_action();
        let handle=window.handle();let pid=window.owner();
        self.begin_focus_request(FocusTarget::Window{handle,pid,catalog:Some(catalog)},Duration::from_millis(900));
        self.begin_denied_tray_open(key,*owner,stamp,&window);
        // Only this scoped lease owns the exact former-window proof now.
        // Generic activation/cancellation must never restore the old game.
        self.before=0;
        if let Some(request)=&mut self.focus_request {
            request.previous=request.holder; // no generic prior HWND return/retry path
            request.tray=Some(TrayFocusLease{key:key.clone(),owner:*owner,window,catalog,app_id,executable,holder,stamp,previous});
        }
        self.try_focus_request(true);
        true
    }

    fn tray_focus_live(&self,lease:&TrayFocusLease)->bool {
        if self.st.own_only(lease.key.monitor())!=lease.catalog.monitor.is_some(){return false;}
        let Some(icon)=self.tray_fallback_icon(&lease.key) else{return false;};
        if tray::popup_owner(icon).as_ref()!=Some(&lease.owner){return false;}
        self.tray_fallback_catalog(&lease.window,lease.catalog).is_some_and(|(id,exe)|
            id==lease.app_id&&exe.eq_ignore_ascii_case(&lease.executable))
    }
    fn tray_focus_failed(&mut self,lease:&TrayFocusLease) {
        self.take_denied_tray_open(&lease.key,&lease.owner,lease.stamp,&lease.window);
        if self.display_focus_current()&&win::last_input_stamp()==Some(lease.stamp)&&wins::foreground()==lease.holder {
            if let Some(previous)=lease.previous {let _=previous.return_if_owned(lease.key.input(),lease.stamp);self.active=self.has_keyboard();}
            if win::last_input_stamp()==Some(lease.stamp){self.say(tr("That did not work"),tr("Windows blocked this tray action. Open the app directly."));}
        }
    }
    fn tray_focus_succeeded(&mut self,lease:&TrayFocusLease) {
        if !self.display_focus_current()||win::last_input_stamp()!=Some(lease.stamp)||!lease.window.focused()
            ||!self.tray_focus_live(lease)||!lease.window.focused()||win::last_input_stamp()!=Some(lease.stamp){return;}
        let confirmed_open=self.take_denied_tray_open(&lease.key,&lease.owner,lease.stamp,&lease.window);
        // Only the Quick surface that initiated the request is closed. A
        // later user-opened panel cancels this focus request through open().
        if self.shown.panel.as_ref().is_some_and(|p|p.what==What::Quick(Quick::Tray)&&p.monitor==lease.key.monitor()) {
            self.close(false);
        }
        // Reprove the actual exact success *after* the intended close.
        // Never reconstruct a receipt from an unconfirmed pending request.
        if confirmed_open{self.confirm_denied_tray_open(&lease.key,&lease.owner,lease.stamp,&lease.window);}
    }
    fn try_tray_focus_request(&mut self,mut request:FocusRequest,initial:bool) {
        let Some(lease)=request.tray.as_ref() else{return;};
        let same_input=win::last_input_stamp()==Some(lease.stamp);
        if !same_input||!self.display_focus_current(){return;}
        if !self.tray_focus_live(lease){self.tray_focus_failed(lease);return;}
        let same_input=win::last_input_stamp()==Some(lease.stamp);
        if !same_input{return;}
        if lease.window.focused(){self.tray_focus_succeeded(lease);return;}
        let front=wins::foreground();
        if !tray_attempt_current(initial,lease.holder,lease.key.input(),front,same_input) {
            if front==lease.holder{self.tray_focus_failed(lease);}
            return;
        }
        if Instant::now()>=request.until||request.attempts>=6{self.tray_focus_failed(lease);return;}
        let Some(icon)=self.tray_fallback_icon(&lease.key) else{self.tray_focus_failed(lease);return;};
        request.attempts+=1;
        let outcome=lease.window.activate(lease.holder,lease.stamp,icon,&lease.owner,initial,lease.catalog.monitor);
        match outcome {
            wins::Activation::Focused=>self.tray_focus_succeeded(lease),
            wins::Activation::Pending if lease.holder==lease.key.input()
                && wins::foreground()==lease.holder&&win::last_input_stamp()==Some(lease.stamp)=>{
                    self.focus_request=Some(request);self.after(Tick::FocusRequest,100);
                }
            // No foreground borrowing means one immediate real-gesture
            // attempt only. Never chase the user back to their game.
            _=>self.tray_focus_failed(lease),
        }
    }

    fn borrow_fullscreen_focus(&mut self, monitor: isize, switch:Option<(u64,crate::switch_session::Target)>) -> Option<isize> {
        // This is called only by an explicit app/window action, not by hover or window events.
        let front = wins::foreground();
        let pid = wins::pid(util::hwnd(front));
        if !self.visible || !self.display_focus_current() || pid == 0 || self.has_keyboard()
            || wins::fullscreen(front).is_none() { return None; }
        let current = |a: &Self| a.display_focus_current() && wins::foreground() == front
            && wins::pid(util::hwnd(front)) == pid && switch.is_none_or(|(id,owner)|
                a.switch_focus_attempt(id,true)==Some(true) && a.switch_front()==Some(owner));
        if !current(self) { return None; }
        let input = self.screen(monitor).filter(|s| s.profile_inputs_ready())?.input;
        // The layout can still say Gone/visible after native fullscreen or
        // Show Desktop hid this HWND. Wake only our exact input, not its paint
        // surface or another monitor, before asking Windows once for focus.
        win::reconcile_visibility(input, true);
        if !current(self) || !win::focus_now(input) {
            if let Some(screen) = self.screen(monitor).filter(|s| s.input == input) { screen.reconcile_input_visibility(); }
            return None;
        }
        if let Some(screen) = self.screens.iter_mut().find(|s| s.input == input) { screen.vanish(false); }
        if wins::foreground() != input { return None; }
        self.before = front;
        self.active = true;
        Some(front)
    }

    pub fn launch_requested(&mut self, id: String, admin: bool, monitor: isize) {
        if self.run.hands_off || !self.st.catalog_id_unambiguous(&id) { return; }
        use os::apps::ProfileLaunch;
        let profile = match self.st.browser_launch(&id) {
            ProfileLaunch::NotProfile => None,
            ProfileLaunch::Ready(p) if !admin => Some(p.clone()),
            _ => {
                self.say(tr("That did not work"), &self.st.app_name(&id));
                return;
            }
        };
        self.cancel_switch_for_action();
        self.accept_click_activation();
        os::shell_trace::note("choose.launch", [monitor as i64, admin as i64, wins::foreground() as i64, 0, 0]);
        // Windows can grant the newly launched process focus when we hold it from this click.
        let _ = self.borrow_fullscreen_focus(monitor,None);
        let known = self.st.wins.iter().map(|w| w.hwnd).collect();
        let serial = self.begin_focus_request(FocusTarget::App { id: id.clone(), known, flashed: None }, Duration::from_secs(5));
        if let Some(request) = self.focus_request.as_mut() { request.profile = profile.clone(); }
        wins::let_forward_from_click();
        self.close(false);
        self.starts(&id);
        let link = self.link.clone();
        util::thread("launch", move || {
            let ok = match &profile {
                Some(expected) => os::apps::launch_browser_profile(expected),
                None => os::apps::launch(&id, admin),
            };
            link.send(Msg::Launched(serial, ok));
        });
        self.after(Tick::FocusRequest, 100);
    }

    fn finish_focus_request(&mut self, request: &FocusRequest) {
        if request.completed_switch.is_some_and(|lease|self.switch_focus_attempt(lease.id,false).is_none()
            ||self.switch_front()!=Some(lease.holder)||!lease.previous.is_some_and(|p|
                p.hwnd==request.previous&&Self::switch_target_live(p))){return;}
        if self.display_focus_current() && self.has_keyboard() && wins::root_owner(wins::foreground()) == request.holder
            && request.previous != request.holder && wins::exists(request.previous) {
            wins::front(request.previous);
        }
    }

    fn try_focus_request(&mut self, initial: bool) {
        use wins::Activation;
        // A native topology message may arrive before its queued App event.
        // Do not activate or return focus for that retired display epoch.
        if !self.display_focus_current(){self.cancel_focus_for_new_switch();return;}
        let Some(mut request) = self.focus_request.take() else { return; };
        if request.tray.is_some(){self.try_tray_focus_request(request,initial);return;}
        if request.completed_switch.is_some_and(|lease|self.switch_focus_attempt(lease.id,initial).is_none()||!self.switch_focus_current(lease)){return;}
        let front = wins::root_owner(wins::foreground());
        if !request.still_ours(front) && front != 0 { return; }
        if Instant::now() >= request.until || request.attempts >= 6 {
            self.finish_focus_request(&request);
            return;
        }
        if let Some(p) = &request.profile {
            if !matches!(self.st.browser_launch(p.id()), os::apps::ProfileLaunch::Ready(current) if current.same_proof(p)) {
                self.finish_focus_request(&request);
                return;
            }
        }
        if let FocusTarget::App { id, known, flashed } = &request.target {
            if let Some(w) = self.st.wins.iter().find(|w| !w.minimized && match &request.profile {
                Some(p) => (*flashed == Some(w.hwnd) || !known.contains(&w.hwnd))
                    && self.st.browser_window_live(p.id(), w),
                None => launched_window_matches(id, known, *flashed, w.hwnd, self.st.owner.get(&w.hwnd).map_or("", String::as_str), &w.aumid, &w.exe),
            }) {
                let pid = wins::pid(util::hwnd(w.hwnd));
                if pid != 0 { request.target = FocusTarget::Window { handle: w.hwnd, pid, catalog: None }; }
            }
        }
        if let FocusTarget::Window { handle, pid, catalog } = request.target {
            if wins::pid(util::hwnd(handle)) != pid
                || catalog.is_some_and(|lease| lease.raw_pid != pid || !lease.live(handle))
                || request.profile.as_ref().is_some_and(|p|
                !wins::exact_window_identity(handle, pid).is_some_and(|(a, e)| p.matches_window(&a, &e))) {
                self.finish_focus_request(&request);
                return;
            }
            if front != 0 {
                let compatible=match request.completed_switch {
                    Some(lease)=>{if !self.switch_focus_current(lease){return;}let Some(v)=self.switch_focus_attempt(lease.id,initial) else{return;};v},
                    None=>initial,
                };
                request.attempts += 1;
                match wins::activate_attempt(handle, compatible) {
                    Activation::Focused => {
                        os::shell_trace::note("choose.focus", [handle as i64, 1, wins::foreground() as i64, 0, 0]);
                        return;
                    }
                    Activation::Unavailable => {
                        os::shell_trace::note("choose.focus", [handle as i64, -1, wins::foreground() as i64, 0, 0]);
                        self.finish_focus_request(&request); return;
                    }
                    Activation::Pending => os::shell_trace::note("choose.focus", [handle as i64, 0, wins::foreground() as i64, 0, 0]),
                }
            }
        }
        if request.completed_switch.is_some_and(|lease|self.switch_focus_attempt(lease.id,false).is_none()||!self.switch_focus_current(lease)){return;}
        self.focus_request = Some(request);
        self.after(Tick::FocusRequest, 100);
    }
    /// Let the icon of an app feel something, wherever it can be seen.
    pub fn poke(&mut self, id: &str, p: Poke) {
        for s in self.screens.iter_mut().filter(|s| s.side == Side::Here) {
            let _ = s.with(&self.st, self.motion, Slot::Bar(Island::Apps), |cx, s| s.page.poke(cx, id, p));
        }
    }
    /// The icon hops until the app has a new window, or it takes too long.
    pub fn starts(&mut self, id: &str) {
        let had = self.open_windows(id);
        self.starting.retain(|s| s.0 != id);
        // An app that is open already may only come to the front.
        self.starting.push((id.into(), had, if had > 0 { 2 } else { 8 }));
        self.later(Tick::Hop, 0);
    }
    fn open_windows(&self, id: &str) -> usize {
        self.st.tasks.iter().find(|t| t.id == id).map_or(0, |t| t.windows.len())
    }
    fn hop(&mut self) {
        let mut list = std::mem::take(&mut self.starting);
        list.retain_mut(|(id, had, left)| {
            let on = *left > 0 && self.open_windows(id) <= *had;
            if on {
                *left -= 1;
                self.poke(id, Poke::Hop(LEAP));
            }
            on
        });
        self.starting = list;
        let time = self.motion.hop();
        if !self.starting.is_empty() && !time.is_zero() {
            self.after(Tick::Hop, time.as_millis() as u64 + 40);
        }
    }
    /// Another window came to the front.
    fn activated(&mut self) {
        let front=wins::foreground();let h=wins::root_owner(front);
        let tray_changed=self.focus_request.as_ref().and_then(|r|r.tray.as_ref()).is_some_and(|r|
            front!=r.holder||win::last_input_stamp()!=Some(r.stamp)||!self.display_focus_current());
        if tray_changed {
            // A genuine async exact owner focus can finish its own request;
            // any other foreground/input change only cancels it, with no
            // return/hook/activation to a later unrelated user window.
            if let Some(request)=self.focus_request.take() {
                if let Some(lease)=request.tray.as_ref(){self.tray_focus_succeeded(lease);}
            }
            self.cancel(Tick::FocusRequest);
        } else if h != 0 && self.focus_request.as_ref().is_some_and(|p| !p.still_ours(h)) {
            // The chosen app may have focused itself, or the user switched away. Either way,
            // an old click must not reclaim the foreground when a delayed window finally shows.
            self.focus_request = None;
            self.cancel(Tick::FocusRequest);
        }
        if self.screens.iter().any(|s| s.input == h) || h == 0 {
            return;
        }
        if self.st.active != h {
            // A passive popup will not receive WM_ACTIVATE when the user switches apps.
            // Do not confuse an intentional return to the recorded foreground with a new switch.
            if !self.active && self.before != 0 && wins::root_owner(self.before) != h {
                if transient_panel(self.panel()) && !self.soft {
                    self.close(false);
                } else if self.shown.menu.is_some() {
                    self.close_menu();
                }
            }
            self.screen_time();
            self.st.active = h;
            self.st.attention.remove(&h);
            self.dirty |= topic::APPS;
        }
        self.used.0 = task_usage_owner(self.st.owner.get(&h));
    }

    fn media_event(&mut self, event:media::MediaEvent) {
        self.sync_media_refresh(false);
        let (probe,invalidated,update)=match event {
            media::MediaEvent::Observed(update)=>(false,false,update),
            // Missing native proof retires native controls only. It cannot
            // retire, renew, or ask the independent Spotify Connect provider.
            media::MediaEvent::Invalidated{source,lease}=>{
                if lease.is_some_and(|l|!self.to.media_refresh.current(l)||l.spotify_only()!=self.st.cfg.bar.spotify_only){return;}
                (true,true,media::Update{source,track:None,transient:false})
            }
            media::MediaEvent::Refreshed(lease,update)=>{
                // A composition can retire while a native read is in flight.
                if !self.to.media_refresh.current(lease) || lease.spotify_only()!=self.st.cfg.bar.spotify_only {return;}
                (true,false,update)
            }
        };
        let media::Update{source,track,transient}=update;
        if source<self.st.media_source{return;}
        let mut track=track.filter(|t|!t.title.trim().is_empty());
        if !self.to.media_refresh.active()||!media::PILL_PROGRESS.load(std::sync::atomic::Ordering::Relaxed){
            if let Some(t)=&mut track{t.pill_progress=None;}
        }
        if self.st.cfg.bar.spotify_only && track.as_ref().is_some_and(|t|!media::spotify_source(&t.app)){return;}
        let same=media::transient_previous(self.st.media_source,source,transient);
        let source_changed=self.st.media_source!=source;
        self.st.media_source=source;
        if source_changed {
            // Even identical text can represent another session. Render
            // fresh action identities and retire an old seek without commit.
            self.dirty|=topic::MEDIA;
        }
        if invalidated||source_changed||self.st.track.as_ref().is_some_and(|t|t.can_seek)&&track.as_ref().is_none_or(|t|!t.can_seek){
            self.cancel_native_seek();
        }
        if track.is_none() && same && self.st.track.is_some() {
            // Keep at most the existing short grace period for the exact
            // same session. Repeated absence cannot postpone retirement.
            if let Some(previous)=&mut self.st.track{
                if previous.pill_progress.take().is_some(){
                    if self.st.cfg.bar.song_progress{self.dirty|=topic::PILL;}
                    self.dirty|=topic::MEDIA_PROGRESS;
                }
            }
            if !self.waiting(Tick::LostTrack){self.after(Tick::LostTrack,2200);}
            return;
        }
        self.cancel(Tick::LostTrack);
        // Keep a stable pill cheap. Normal event-driven refreshes retain
        // their existing provider/library behavior, but a supplemental native
        // metadata sample must not start a Spotify Web or local library read.
        if self.st.track==track{
            // The old equality deliberately ignores small timeline changes.
            // Rebind the passive progress proof on each accepted actual read
            // without manufacturing a new song/cover or a Web request.
            if let (Some(prior),Some(next))=(&mut self.st.track,&track){
                let now=Instant::now();
                let changed=prior.pill_progress.and_then(|p|p.fraction(now))!=next.pill_progress.and_then(|p|p.fraction(now));
                let renewed=prior.pill_progress!=next.pill_progress;
                prior.pill_progress=next.pill_progress;
                if changed&&self.st.cfg.bar.song_progress{self.dirty|=topic::PILL;}
                if renewed{self.dirty|=topic::MEDIA_PROGRESS;}
            }
            return;
        }
        // The equality branch above deliberately retains the existing actual
        // timeline receipt for an equal metadata sample. Its freshly observed
        // timestamp alone cannot cancel a held seek every periodic refresh.
        // Only a replacement that will actually be accepted retires it.
        if self.st.seek_preview_replaced(source,track.as_ref()){self.cancel_native_seek();}
        let music_ready=self.spotify_visible&&self.spotify_transition.is_none()&&self.spotify_initial_queue.is_none()&&self.spotify_music_composed();
        let st=&mut self.st;
        if !probe && music_ready && track.as_ref().is_none_or(|t|media::spotify_source(&t.app))
            && st.track.as_ref().map(|t|&t.title)!=track.as_ref().map(|t|&t.title) {
            // Real track changes still refresh the queue as before. Mark
            // the next lower-cadence library tick to avoid a duplicate.
            self.spotify_library.mark_library(Instant::now());
            crate::spotify::request(&self.link,crate::spotify::Command::Read);
        }
        let new=track.as_ref().and_then(|t|t.cover.clone());
        match new {
            Some(p)=>{
                if !st.cover.as_ref().is_some_and(|c|std::sync::Arc::ptr_eq(&c.0,&p)){
                    let tint=smooth_core::color::accent(&p.rgba());
                    st.cover=Some((p.clone(),Bitmap::new(p.w,p.h,p.bgra.clone()),tint));
                }
            }
            None=>st.cover=None,
        }
        let was_external=st.external_media();
        let was_connect=st.spotify.connect_selected(st.track.is_some()).is_some();
        if st.track.as_ref().map(|t|&t.app)!=track.as_ref().map(|t|&t.app) && self.level_feed.transition(false).is_some(){
            audio::stop_listening();
            st.levels=[0.;audio::BANDS];
        }
        st.track=track;
        if invalidated {
            // Keep the separate provider's exact readback, freshness,
            // pending action and auth/view untouched. Old native seek and
            // artwork were retired above; a regular future media event may
            // reconcile the panel, not an artificial timeout/song change.
            self.dirty|=topic::MEDIA;
            return;
        }
        let switched_connect=was_connect!=st.spotify.connect_selected(st.track.is_some()).is_some();
        if was_external!=st.external_media() || self.spotify_visible && switched_connect{
            self.reset_spotify_control();
            if self.spotify_visible&&!self.st.external_media(){self.prime_spotify();self.later(Tick::Spotify,0);}
        }else if self.spotify_visible&&!self.st.spotify.web{
            self.prime_spotify();
        }
        self.dirty|=topic::MEDIA;
    }

    fn instead_of_bubble(&mut self) {
        if self.visible && !self.game && keys::VOLUME.load(Relaxed)
            && self.screens.iter().any(|s|s.side==Side::Here && self.st.bar_shows(s.m.id,Island::Pill)) {
            wins::hide_bubble(self.bubble.0);
            self.volume_shown();
        }
    }
    pub fn message(&mut self, m: Msg) {
        if let Msg::Track(event)=m {
            self.media_event(event);
            return;
        }
        if matches!(&m, Msg::Stats(..)) { self.sync_stats_scope(false); }
        if matches!(&m, Msg::PowerSchemes(..)) { self.sync_power_scope(false); }
        // A display epoch can already be invalid in WndProc before its
        // queued Display event reaches App. Never let a delayed Spotify
        // callback rearm a retired composed consumer.
        if matches!(&m,Msg::SpotifyLogin(..)|Msg::SpotifyReady(..)|Msg::Spotify(..)|Msg::SpotifyCollection(..)|Msg::SpotifyActionDone(..)|Msg::SpotifyEarly(..)|Msg::SpotifyPlayer(..)|Msg::SpotifyVolume(..)){
            self.sync_media_refresh(false);
        }
        let search_open = self.panel() == Some(&What::Start);
        let music_open = self.panel() == Some(&What::Music);
        let st = &mut self.st;
        match m {
            Msg::DesktopIndex((lease,value))=>{
                let current=self.desktop_index_scope.finish(lease);
                if current&&self.desktop_index_consumer(){
                    let had=self.st.desktop_index.is_some();
                    let old=self.st.desktop_index.and_then(|r|r.position());
                    self.st.desktop_index=value.filter(|r|r.verified());
                    if old!=self.st.desktop_index.and_then(|r|r.position())||had&&self.st.desktop_index.is_none(){self.dirty|=topic::CLOCK;}
                }
            }
            Msg::Key(keys::Key::LockHint(event)) => {
                if self.lock_key_hint_allowed()&&keys::lock_hint_current(event)
                    &&self.screens.iter().any(|s|s.side==Side::Here&&!self.covered.contains(&s.m.id)
                        &&self.st.bar_shows(s.m.id,Island::Pill)&&s.surface(Slot::Bar(Island::Pill)).is_some_and(|p|p.what==What::Island(Island::Pill))) {
                    self.st.lock_key_hint=Some((event,Instant::now()+Duration::from_millis(1500)));
                    self.dirty|=topic::PILL;
                }
            }
            Msg::Key(k) => {
                if self.hook_policy().allows_local(k, self.elevated_owns_win) { self.key(k); }
            }
            Msg::ElevatedInput(serial, event) => self.elevated_input_event(serial, event),
            Msg::Launched(serial, ok) => {
                if self.focus_request.as_ref().is_some_and(|p| p.serial == serial) {
                    if ok {
                        self.after(Tick::FocusRequest, 0);
                    } else if let Some(p) = self.focus_request.take() {
                        self.cancel(Tick::FocusRequest);
                        self.finish_focus_request(&p);
                        let detail = match &p.target { FocusTarget::App { id, .. } => self.st.app_name(id), _ => String::new() };
                        self.say(tr("That did not work"), &detail);
                    }
                }
            }
            Msg::BookScan(id,result)=>self.book_index(id,result),
            Msg::SpotifyLogin(ticket,result) => {
                if !crate::spotify_web::login_current(ticket){return;}
                if result.is_ok(){crate::spotify_web::maintain_library();}
                self.reset_spotify_control();
                self.st.spotify=Default::default();
                self.dirty|=topic::VIEW|topic::MEDIA;
                if self.spotify_visible{self.prime_spotify();self.later(Tick::Spotify,0);}
                match result{
                    Ok(())=>self.say(tr("Spotify connected"),tr("Open the player to browse your library.")),
                    Err(e)=>self.say(tr("Spotify login"),&e),
                }
            }
            Msg::SpotifyVolume(view,id, source, _requested, auth, provider, result) => {
                use crate::spotify_web::VolumeOutcome;
                if view!=crate::spotify::view_epoch()||!self.spotify_visible||self.spotify_transition.is_some()
                    ||auth!=crate::spotify_web::connection()||auth!=st.spotify.auth||st.spotify.provider!=Some(provider){return;}
                let latest=st.spotify_volume.finished(id);
                let current=st.spotify_control().is_some_and(|(s,_)|*s==source);
                let same_cached=st.spotify.volume.as_ref().is_some_and(|(s,_)|*s==source);
                let title=tr("Spotify volume");
                match result{
                    Ok(VolumeOutcome::Measured{actual:value,seen:observed,confirmed,player}) if current=>{
                        let rate_current=auth.is_some_and(|a|crate::spotify_web::rate_proof_current(a,Some(observed),Instant::now()));
                        let newer=rate_current&&st.spotify.volume_observed_at.is_none_or(|t|observed>=t);
                        if newer{
                            if let Some((_,level))=&mut st.spotify.volume{*level=value;}
                            st.spotify.volume_observed_at=Some(observed);
                            st.spotify.read_only_volume=Some(value);
                            st.spotify.read_only_volume_at=Some(observed);
                            st.spotify.volume_report_stale=false;
                            // Reuse only an actual same-player GET. A changed
                            // track/transport phase or in-flight command needs
                            // the ordinary independent player observation.
                            if st.spotify_pending.is_none(){st.spotify.renew_player_from_volume(&player);}
                        }
                        if latest && newer && !st.spotify_volume.previewing(&source) && !confirmed{
                            // Four bounded read-only samples can still lag an
                            // accepted write. Never call it quantized/rejected
                            // or retry a PUT just because the old value remains.
                            self.say(title,tr("Spotify accepted the volume request but did not confirm a value."));
                            if music_open{crate::spotify::request_player(&self.link);}
                        }
                        self.sync_spotify_control();
                    }
                    Ok(VolumeOutcome::Superseded)=>{},
                    Err(error) if same_cached=>{
                        // The request lost its exact lease. Show only the
                        // last measured Spotify scalar, with original age.
                        if st.spotify.read_only_volume.is_none(){
                            st.spotify.read_only_volume=st.spotify.volume.as_ref().map(|(_,v)|*v);
                            st.spotify.read_only_volume_at=st.spotify.volume_observed_at;
                        }
                        st.spotify.volume_report_stale=true;
                        st.spotify.volume=None;st.spotify.volume_observed_at=None;
                        st.spotify_volume.retain_source(None);
                        self.cancel_spotify_volume_drag_for(&source);
                        self.say(title,&error);
                        if music_open{crate::spotify::request_player(&self.link);}
                    }
                    _=>{}
                }
                self.dirty|=topic::MEDIA;
            }
            Msg::SpotifyActionDone(ticket,note)=>{
                if st.spotify_pending==Some(ticket){
                    st.spotify_pending=None;
                    if music_open&&self.spotify_visible&&self.spotify_transition.is_none()&&ticket.view==crate::spotify::view_epoch(){
                        st.spotify_action_note=note;
                        // The worker returned current player proof first. Refill
                        // the queue/library separately, never repeat the write.
                        self.spotify_library.reset();self.later(Tick::Spotify,0);
                    }
                    self.dirty|=topic::MEDIA;
                }
            }
            Msg::SpotifyReady(key,ticket,cached)=>{
                if music_open && self.spotify_visible && self.spotify_transition.is_none() && !st.external_media() && key.view==crate::spotify::view_epoch()
                    && st.spotify.web && st.spotify.auth==Some(ticket) && crate::spotify_web::connection()==Some(ticket) {
                    if let Some(mut rows)=cached {
                        if rows.web&&rows.auth==Some(ticket)&&st.spotify.collection_replaced(&rows){
                            st.music_offset[1]=0;st.music_scroll_extent=None;
                        }
                        st.spotify.take_library(&mut rows);st.spotify.status.clear();
                    }
                    st.spotify.provider=Some(key);
                    self.dirty|=topic::MEDIA;
                }
            }
            Msg::SpotifyEarly(epoch,mut snapshot)=>{
                if music_open && self.spotify_visible && self.spotify_transition.is_none() && !st.external_media() && epoch==crate::spotify::view_epoch()
                    && snapshot.auth==crate::spotify_web::connection()&&snapshot.provider.is_some_and(|p|p.view==epoch){
                    if !crate::spotify::current_volume_proof(&snapshot){
                        snapshot.volume=None;snapshot.volume_observed_at=None;snapshot.read_only_volume=None;snapshot.read_only_volume_at=None;
                    }
                    st.spotify.apply_player(snapshot);
                    if !st.spotify.ready {st.spotify.status=tr("Working…").into();}
                    self.sync_spotify_control();
                    self.dirty|=topic::MEDIA;
                }
            }
            Msg::SpotifyPlayer(epoch,mut snapshot)=>{
                if self.spotify_visible&&self.spotify_transition.is_none()&&!st.external_media()&&epoch==crate::spotify::view_epoch()
                    && snapshot.auth==crate::spotify_web::connection()&&snapshot.provider.is_some_and(|p|p.view==epoch){
                    if !crate::spotify::current_volume_proof(&snapshot){
                        snapshot.volume=None;snapshot.volume_observed_at=None;snapshot.read_only_volume=None;snapshot.read_only_volume_at=None;
                    }
                    // Read-only actual player proof, never a library reset or
                    // a request to show/navigate Spotify's own window.
                    st.spotify.apply_player(snapshot);
                    self.sync_spotify_control();self.dirty|=topic::MEDIA;
                }
            }
            Msg::SpotifyCollection(nav,rows)=>{
                if music_open&&self.spotify_visible&&self.spotify_transition.is_none()&&!st.external_media()
                    &&nav.view==crate::spotify::view_epoch()&&crate::spotify::navigation_latest(&nav)
                    &&rows.auth==Some(nav.auth)&&rows.auth==crate::spotify_web::connection()&&rows.auth==st.spotify.auth
                    &&rows.provider==st.spotify.provider{
                    if st.spotify.collection_replaced(&rows){st.music_offset[1]=0;st.music_scroll_extent=None;}
                    st.spotify.apply_collection(rows);self.dirty|=topic::MEDIA;
                }
            }
            Msg::Spotify(epoch,mut snapshot)=>{
                if music_open && self.spotify_visible && self.spotify_transition.is_none() && !st.external_media() && epoch==crate::spotify::view_epoch() && snapshot.auth==crate::spotify_web::connection(){
                    if !crate::spotify::current_volume_proof(&snapshot){
                        snapshot.volume=None;snapshot.volume_observed_at=None;snapshot.read_only_volume=None;snapshot.read_only_volume_at=None;
                    }
                    snapshot.preserve_measured_volume(&st.spotify);
                    if st.spotify.collection_replaced(&snapshot){st.music_offset[1]=0;st.music_scroll_extent=None;}
                    let changed=st.spotify!=snapshot;
                    st.diagnostics.spotify = Some(Instant::now());
                    st.spotify=snapshot;
                    self.sync_spotify_control();
                    if changed{self.dirty|=topic::MEDIA;}
                }
            }
            Msg::Players(players) => {
                st.players = players;
                self.dirty |= topic::PLAYERS;
            }
            Msg::Track(_)=>unreachable!("media messages handled before shared state dispatch"),
            Msg::Levels(generation, captured, v) => {
                let wanted = self.visible && !self.game && !self.motion.reduced && !st.pause_wave_for_saver()
                    && st.track.as_ref().is_some_and(|t| t.playing) && self.screens.iter().any(|s|s.has_wave(st));
                if let Some(v) = self.level_feed.sample_at(generation, wanted, captured, Instant::now(), v) {
                    st.levels = v;
                    for s in self.screens.iter().filter(|s| s.has_wave(st)) {
                        s.levels(&v, Duration::from_millis(60));
                    }
                    // Keep the earliest watchdog wake; it reschedules from the
                    // latest accepted sample if playback is still arriving.
                    if let Some(at) = self.level_feed.deadline() { self.at(Tick::WaveIdle, at); }
                    else { self.cancel(Tick::WaveIdle); }
                }
            }
            Msg::Sound(mut s) => {
                // Keep the locally dragged scalar, but never keep a retiring
                // endpoint catalogue just because a slider is being held.
                let held=match &self.grab{
                    crate::input::Grab::Slide(slide,..) if matches!(slide,Slide::Volume|Slide::Mic|Slide::App(_))=>Some((*slide).clone()),
                    _=>None,
                };
                let source_changed=match &held{
                    Some(Slide::Volume)=>st.sound.device!=s.device,
                    Some(Slide::Mic)=>st.sound.input!=s.input,
                    Some(Slide::App(exe))=>!s.sessions.iter().any(|x|x.exe.eq_ignore_ascii_case(exe)),
                    _=>false,
                };
                let catalog_changed=st.sound_controls_changed(&s);
                if source_changed{
                    self.grab=crate::input::Grab::None;win::capture(None);
                }
                // The warning belongs to an explicit routing action, not to the
                // slider snapshot: even a locally-owned value must not hide it.
                let error = st.sound.accept_route_notice(&s);
                if catalog_changed{st.retire_sound_controls();}
                if held.is_none()||source_changed||catalog_changed{
                    if !source_changed{
                        match &held{
                            Some(Slide::Volume)=>(s.volume,s.muted)=(st.sound.volume,st.sound.muted),
                            Some(Slide::Mic)=>(s.mic,s.mic_muted)=(st.sound.mic,st.sound.mic_muted),
                            Some(Slide::App(exe))=>{
                                for row in s.sessions.iter_mut().filter(|x|x.exe.eq_ignore_ascii_case(exe)){
                                    if let Some(old)=st.sound.sessions.iter().find(|x|x.exe==row.exe&&x.output==row.output){
                                        (row.volume,row.muted)=(old.volume,old.muted);
                                    }
                                }
                            }
                            _=>{},
                        }
                    }
                    let turned=st.sound.device==s.device && (st.sound.volume,st.sound.muted)!=(s.volume,s.muted);
                    if st.sound!=s||catalog_changed{st.sound=s;self.dirty|=topic::SOUND;}
                    if turned && self.bubble.1.volume(Instant::now()){self.instead_of_bubble();}
                }
                if let Some(error) = error {
                    self.say(tr("App output"), &error);
                }
            }
            Msg::Net(mut n) => {
                let now=Instant::now();
                // Non-Bluetooth Net messages carry the last inventory as a
                // snapshot; they cannot re-date it. Ignore a late inventory
                // without discarding unrelated Wi-Fi status changes.
                let old=st.battery_history.bluetooth_at();
                if n.battery_scan_started.is_some_and(|t|t>now) || old.is_some() && n.battery_scan_started<=old {
                    n.bluetooth=st.net.bluetooth;
                    n.devices=st.net.devices.clone();
                    n.devices_complete=st.net.devices_complete;
                    n.battery_uncacheable_ids=st.net.battery_uncacheable_ids.clone();
                    n.battery_os_cached_ids=st.net.battery_os_cached_ids.clone();
                    n.battery_scan_started=st.net.battery_scan_started;
                }else{st.battery_history.observe_bt(&n,now);}
                let next=st.battery_history.next(now);
                let legacy_ids:Vec<_>=if n.bluetooth==Some(true){
                    st.cfg.bar.battery_pins.iter().filter(|pin|pin.id.is_none()).filter_map(|pin|
                        n.selected_bluetooth(None,&pin.name).map(|d|(pin.clone(),d.id.clone()))).collect()
                }else{vec![]};
                let expired_prompt=st.wifi_ask.as_ref().is_some_and(|prompt|!prompt.matches(&n));
                if st.net != n {
                    let battery_changed=st.net.bluetooth!=n.bluetooth||st.net.devices_complete!=n.devices_complete||st.net.devices!=n.devices;
                    st.net = n;
                    self.dirty |= topic::NET;
                    if battery_changed{self.retire_battery_edits();}
                }
                if let Some(next)=next {self.at(Tick::BatteryReadAge,next);}
                if expired_prompt {
                    self.forget_password();
                    if self.st.field==Some(Field::WifiPassword){self.set_field(None);}
                    self.dirty|=topic::VIEW;
                }
                if !legacy_ids.is_empty(){
                    self.set(|cfg|for (old,id) in legacy_ids{
                        cfg.promote_battery_pin(&old,id);
                    });
                }
            }
            Msg::PortableSettingsPicked(ticket,outcome)=>{
                if st.settings_file.picked(ticket,outcome){self.dirty|=topic::VIEW;}
            }
            Msg::ProjectPicked(result) => {
                if !st.choosing_project { return; }
                st.choosing_project = false;
                self.dirty |= topic::VIEW;
                match result {
                    Ok(Some(path)) => {
                        if st.cfg.search.project_folders.iter().any(|p| p.to_lowercase() == path.to_lowercase()) {
                            self.say(tr("Folder already pinned"), "");
                        } else {
                            self.set(|c| c.search.project_folders.push(path));
                        }
                    }
                    Ok(None) => {}
                    Err(()) => self.say(tr("Choose an existing folder on a local drive"), ""),
                }
            }
            Msg::ProjectUnavailable(target) => self.say(tr("Could not open project folder"), target.label()),
            Msg::HeadsetControlPicked(picked) => {
                if let Some(status) = self.headsetcontrol.picked(picked, st.cfg.bar.headsetcontrol.is_some()) {
                    st.headsetcontrol_status = status;
                    self.dirty |= topic::VIEW;
                }
            }
            Msg::DiscordLevel(pid,epoch,speaking) => {
                if self.visible&&!self.quit&&!self.run.hands_off&&!self.run.trial
                    &&self.discord_at.is_some_and(|at|at.elapsed()<=Duration::from_secs(3))
                    &&crate::discord::current_level(epoch) && st.cfg.bar.discord_enabled
                    && st.discord.is_some_and(|v|v.pid==pid && v.muted==Some(false))
                    && st.discord_speaking!=speaking {
                    st.discord_speaking=speaking;
                    self.dirty|=topic::ALL;
                }
            }
            Msg::Discord(epoch,observed_at,voice,notice) => {
                // Reject a late result from a revoked observer, a disabled
                // profile, or an over-budget/out-of-order native read.
                if !st.cfg.bar.discord_enabled||!self.visible||self.quit||self.run.hands_off||self.run.trial
                    ||!crate::discord::current(epoch)||observed_at>Instant::now()||observed_at.elapsed()>Duration::from_secs(3)
                    ||self.discord_at.is_some_and(|old|old>observed_at){return;}
                self.discord_at=Some(observed_at);
                if st.discord!=voice {
                    st.discord_speaking=false;
                    st.discord=voice;
                    if voice.is_none(){st.discord_hover=None;}
                    self.dirty|=topic::ALL;
                }
                let recognized=voice.is_some_and(|v|v.instance.is_some()&&
                    (st.cfg.bar.discord_mic&&v.muted.is_some()||st.cfg.bar.discord_ears&&v.deaf.is_some()));
                if let Some(place)=initial_discord_placement(&st.cfg.bar,recognized){
                    self.set(|c|{
                        let b=&mut c.bar;
                        b.discord_placed=true;
                        if place {
                            if let Some(id)=b.place_tray_icon("control:voice".into(),None,None){
                                b.set_anchor(smooth_core::config::Island::TrayGroup(id),smooth_core::config::IslandAnchor::Right);
                            }
                        }
                    });
                }
                if let Some(notice)=notice{
                    self.say(tr("Discord Voice"),tr(match notice{
                        crate::discord::CommandNotice::BeforeNative=>"Discord control unavailable. Try again.",
                        crate::discord::CommandNotice::Unconfirmed=>"Discord did not confirm the change. Check in Discord.",
                    }));
                }
            }
            Msg::RadioDevices(snapshot) => {
                // Disable/reselection invalidates every old queued and in-flight batch.
                if !self.headsetcontrol.accepts(snapshot.generation) {
                    return;
                }
                let now=Instant::now();
                if snapshot.started>now || st.battery_history.radio_at().is_some_and(|old|old>=snapshot.started){return;}
                if let Some(verified) = snapshot.verified {
                    if let Some(status) = self.headsetcontrol.verified_status(snapshot.generation, verified) {
                        if st.headsetcontrol_status != status {
                            st.headsetcontrol_status = status;
                            self.dirty |= topic::VIEW;
                        }
                    }
                    if !verified {
                        self.clear_headsetcontrol_rows();
                    }
                }
                if let Some(v) = snapshot.devices {
                    if let Some(expires) = receiver_battery_deadline(snapshot.started, Instant::now()) {
                        // Recovery can be the SAME numeric batch (e.g. 44%)
                        // after the old one aged out. Repaint its freshness.
                        if !v.is_empty() && self.st.battery_history.radio_at().is_some_and(|t|
                            now.saturating_duration_since(t)>=crate::battery_history::FRESH) {self.dirty|=topic::NET;}
                        self.st.battery_history.observe_radio(snapshot.started,now,&v);
                        if let Some(next)=self.st.battery_history.next(now){self.at(Tick::BatteryReadAge,next);}
                        self.radio_expires_at = Some(expires);
                        if self.st.radio_devices.as_ref() != Some(&v) {
                            self.st.radio_devices = Some(v);
                            self.retire_battery_edits();
                            self.dirty |= topic::NET;
                        }
                        // A reply received after closing the sheet still needs its own expiry.
                        self.at(Tick::RadioBattery, expires);
                        if self.radio_battery_pinned() {
                            // This scan may have just identified a verified receiver for a Bluetooth pin.
                            self.after(Tick::RadioBattery, 30_000);
                        }
                    }
                }
            }
            Msg::Screens(v) => {
                if v.epoch==st.brightness_epoch {
                    st.brightness_group.reconcile(v.epoch,&v.screens);
                    if st.brightness_measured!=v.screens{
                        st.brightness_measured=v.screens.clone();if st.cfg.general.group_brightness{self.dirty|=topic::SOUND;}
                    }
                    if let Some(result)=v.group{st.brightness_group.finish(result);self.dirty|=topic::SOUND;}
                    let held=match &self.grab {crate::input::Grab::Slide(Slide::Brightness(target),..)=>Some(*target),_=>None};
                    let next=power::merge_preview(&st.screens,v.screens,held);
                    if st.screens!=next {
                        st.screens=next;
                        self.dirty|=topic::SOUND;
                    }
                }
            }
            Msg::PowerSchemes(lease,mode,plans) => {
                if self.power_scope.accepts(lease){
                    st.mode=mode;st.plans=plans;st.power_choices_ready=true;
                    self.dirty|=topic::POWER;
                }
            }
            Msg::InUse(v) => {
                st.in_use = v;
                self.dirty |= topic::PRIVACY;
            }
            Msg::Notes(generation, e) => {
                self.sync_notification_demand();
                if self.to.notes.is_some() && self.to.notes_generation.accepts(generation) { self.notes(e); }
            },
            Msg::Tray(e) => self.tray(e),
            Msg::Windows(wins::Change::Bubble(h))=>{
                self.bubble.0=h;
                if self.bubble.1.window(Instant::now()){self.instead_of_bubble();}
            }
            Msg::Windows(wins::Change::List) => {
                self.after(Tick::Windows, 40);
                if self.st.desktop_index.is_some_and(|r|r.position().is_none()){
                    self.st.desktop_index=None;self.dirty|=topic::CLOCK;
                    if self.desktop_index_consumer(){self.after(Tick::DesktopIndex,80);}
                }
                if self.tray_menu.is_some() { self.tray_foreground(false); }
            }
            // Keep the existing foreground List event because it drives Win+D and per-monitor coverage.
            Msg::Windows(wins::Change::Moved) => self.after(Tick::Look, 60),
            Msg::Windows(wins::Change::MoveSize(start))=>{
                self.move_size_probes=0;self.cancel(Tick::MoveSizeProbe);
                if self.observe_native_move_size(){self.aside();}
                // START may precede the GUI loop itself. Two short bounded
                // read-only rechecks, never a guessed suppression. END retires
                // them, but still samples the actual current loop above.
                if start&&!self.native_move_size&&self.native_move_enabled(){
                    self.move_size_probes=2;self.after(Tick::MoveSizeProbe,25);
                }
                // Keep the existing covered-mode move-end coverage refresh.
                if self.st.cfg.bar.hide==Hide::Covered{self.after(Tick::Look,60);}
            }
            Msg::Stats(mut s, top, gpu, scope) => {
                let current = self.stats_scope.current();
                // Only measured identity/label changes republish the optional
                // selection rows. Rate/percent ticks create no Settings churn.
                let catalog=|rows:&[os::stats::Disk]|rows.iter().filter_map(|d|d.activity_identity.map(|id|(id,d.label.clone()))).collect::<Vec<_>>();
                let previous=st.disk_activity_enabled().then(||catalog(&st.stats.disks));
                if !current.capacity_accepts(scope) {
                    // A queued capacity result must not replace the currently
                    // accepted mount list, nor make hidden data reappear.
                    s.disks = if current.capacity.is_some() { std::mem::take(&mut st.stats.disks) } else { vec![] };
                } else if !current.activity_accepts(scope) {
                    for d in &mut s.disks {d.busy=None;d.activity_identity=None;}
                }
                st.cpu.push_back(s.cpu);
                if let (Some(down),Some(up))=(s.down,s.up){
                    st.traffic.push_back((down as f32,up as f32));
                }else{st.traffic.clear();}
                while st.cpu.len() > 60 {
                    st.cpu.pop_front();
                }
                while st.traffic.len() > 60 {
                    st.traffic.pop_front();
                }
                if previous.is_some_and(|rows|rows!=catalog(&s.disks)){
                    st.disk_choice.retire();self.dirty|=topic::DISK_TARGETS;
                }
                st.stats = s;
                if current.gpu.is_some() && current.gpu == scope.gpu {
                    if let Some(reading) = gpu {
                        st.gpu_past.next(reading.cards.iter().filter_map(|card| Some((card.id.raw(), card.load?))), 60);
                        let summary = |card: &os::gpu::Card| (card.id,card.key);
                        if !st.gpu.cards.iter().map(summary).eq(reading.cards.iter().map(summary)) {
                            st.retire_gpu_select();
                            self.dirty |= topic::GPU_CARDS;
                        }
                        st.gpu = reading;
                    }
                }
                if current.top_accepts(scope) {
                    if let Some(t) = top {
                        if self.shown.menu.as_ref().is_some_and(|p|matches!(&p.what,What::Menu(Menu::MetricLocation(row)) if !row.matches(st.top_location_scope,&t))){self.metric_dispatch.retire();}
                        st.top = t;
                    }
                }
                self.dirty |= topic::STATS;
            }
            Msg::Copied(c) => self.copied(c),
            Msg::ImageOcr(id,result)=>self.finish_clip_ocr(id,result),
            Msg::PictureEdit(Ok(())) => self.say(tr("Editing a copy"), tr("Save your edits in Pictures / Smooth edits. The original stays in the stash.")),
            Msg::PictureEdit(Err(message)) => self.say(tr("Could not edit the picture"), tr(message)),
            Msg::Dragged => self.drag_on(),
            Msg::Taken(yes) => self.taken(yes),
            Msg::Icon(k, p, lease) => {
                if !st.icon_result_authorized(&k, lease) { return; }
                // Whatever is still in use will be asked for again.
                if st.icons.borrow().len() > 500 {
                    // Keep in-flight entries and the currently displayed results.
                    // Dropping the whole cache during an icon burst causes a reload loop.
                    let mut visible:std::collections::HashSet<_>=st.results.iter().filter_map(|h|match &h.icon{
                        IconRef::File(id)|IconRef::App(id)|IconRef::AppWithChoice(id)=>Some(id.as_str()),_=>None
                    }).take(320).chain(st.tasks.iter().map(|t|t.id.as_str())).collect();
                    // The explicit chosen-image key is still in use too.
                    // Keep the same bounded visible cache policy, without
                    // requesting any extra image or retaining a previous choice.
                    for id in st.results.iter().filter_map(|h|match &h.icon{IconRef::AppWithChoice(id)=>Some(id.as_str()),_=>None}).take(320)
                        .chain(st.tasks.iter().map(|t|t.id.as_str())){
                        if let Some(path)=st.cfg.bar.icons.get(id).filter(|p|crate::icons::chosen_local_key(p)){visible.insert(path.as_str());}
                    }
                    st.icons.borrow_mut().retain(|k,v|k.starts_with("tray:") || visible.contains(k.as_str()) || v.is_none());
                }
                st.icons.borrow_mut().insert(k, p.map(|p| Bitmap::new(p.w, p.h, p.bgra)));
                self.dirty |= topic::ICONS;
            }
            Msg::Apps(generation,sample)=>{
                use smooth_core::tasks::CatalogUpdate;
                if self.apps_inflight!=Some(generation){return;}
                self.apps_inflight=None;
                if self.apps_generation!=generation{return;}
                let previous=st.selected;
                let chosen=search_open.then(||crate::search_identity::selected_target(st)).flatten();
                let native_complete=sample.as_ref().is_some_and(|(_,native,_)|*native);
                let duplicates=sample.as_ref().map(|(rows,_,_)|
                    smooth_core::tasks::duplicate_raw_ids(rows,|a|a.id.as_str())).unwrap_or_default();
                let (mut rows,partial)=match smooth_core::tasks::catalog_update(&st.apps,sample,|a|a.id.as_str(),
                    |a|a.native.id.is_empty()){
                    CatalogUpdate::Keep=>{
                        let newly_ambiguous=duplicates.iter().any(|id|!st.catalog_ambiguous.contains(id));
                        st.observe_catalog_authority(duplicates,true,false);
                        if newly_ambiguous{
                            self.windows();
                            self.close_stale_search_menu();
                            self.dirty|=topic::APPS|topic::SEARCH|topic::VIEW;
                        }
                        return;
                    },
                    CatalogUpdate::Partial(v)=>(v,true),
                    CatalogUpdate::Complete(v)=>(v,false),
                };
                if partial{
                    // Cold partial native rows carry only direct launcher IDs;
                    // a failed refresh with previous rows leaves their
                    // last-known complete owner evidence unchanged.
                    if !native_complete{for a in &mut rows{a.target.clear();}}
                    rows.sort_by_key(|a|a.name.chars().flat_map(|c|smooth_core::search::fold(c).to_lowercase()).collect::<String>());
                }
                else if !rows.is_empty(){st.diagnostics.apps=Some(Instant::now());}
                st.observe_catalog_authority(duplicates,partial,native_complete);
                st.apps=rows;
                if st.browsing{
                    st.results=crate::search::refresh(st,st.draft(Field::Search),&st.results);
                    if search_open{crate::search_identity::restore_selection(st,previous,chosen);}
                    else{st.selected=0;}
                }
                if st.catalog_partial{
                    // A complete, unambiguous native enumeration remains authoritative
                    // for runtime native aliases even when Steam is unavailable.
                    self.st.rebuild_native_taskbar();
                    self.windows();
                    // Incomplete identity evidence never repairs persisted pins/layout.
                    self.close_stale_search_menu();
                    self.dirty|=topic::APPS|topic::SEARCH|topic::VIEW;
                    return;
                }
                self.mend_pins();
                self.st.rebuild_native_start();
                self.reconcile_start_history();
                self.st.rebuild_native_taskbar();
                self.windows();
                self.offer_session();
                self.close_stale_search_menu();
                self.dirty |= topic::APPS | topic::SEARCH;
                if self.pin_comparison_visible() || self.panel() == Some(&What::Settings(Page::Bar)) {
                    self.dirty |= topic::VIEW;
                }
                // If that initial custom-layout alias read failed, the next
                // real catalogue refresh may retry; never turn this into idle polling.
                if !self.st.cfg.bar.native_start_pins && !self.st.cfg.bar.native_taskbar_pins
                    && !self.st.native_taskbar_loaded && !self.pins_pending
                    && self.pins_at.is_some_and(|t| t.elapsed().as_secs() >= 15) {
                    self.poll_pin_snapshot(false, true);
                }
            }
            Msg::AppsChanged => {
                self.apps_changed(1200);
            }
            Msg::Uninstalled(_, name, Err(e)) => self.say(&format!("{}: {name}", tr("That did not work")), &e),
            Msg::Uninstalled(id, name, Ok(())) => {
                // A successfully removed app can remain in an old exported Start
                // link. Record the same explicit local deletion as any Unpin action.
                let mut cfg = st.cfg.clone();
                st.note_uninstalled_start(&mut cfg, &id);
                if let Some(pins) = &mut cfg.bar.pins { pins.retain(|p| !p.eq_ignore_ascii_case(&id)); }
                self.set(|c| *c = cfg);
                self.apps_at = None;
                self.refresh_apps();
                self.refresh_pin_snapshot();
                // Its shortcut may go a moment later, so Start has another look when it opens.
                self.apps_at = None;
                self.say(&tr("{} is uninstalled").replace("{}", &name), "");
                self.persist_pin_settings();
            }
            Msg::Pins(v, status, profiles) => {
                self.pins_pending = false;
                let had_pins = st.taskbar_pins.clone();
                let had_effective = st.effective_pins();
                let task_status = st.native_pin_status;
                let first_complete = !st.native_taskbar_loaded && status == smooth_core::pins::ReadStatus::Read;
                let previous_profiles = st.browser_profiles.clone();
                st.accept_native_taskbar_profiles(v, status, profiles);
                let profiles_changed = previous_profiles != st.browser_profiles;
                let source_changed = had_pins != st.taskbar_pins;
                let effective_changed = had_effective != st.effective_pins();
                let status_changed = task_status != st.native_pin_status;
                // The initial one-shot alias snapshot can arrive after the
                // first catalogue. Give fully custom saved pins the same repair
                // even then; native following never rewrites that fallback.
                if first_complete { self.mend_pins(); }
                if effective_changed || status_changed || profiles_changed {
                    self.windows();
                    self.dirty |= topic::APPS | topic::SEARCH | topic::VIEW;
                }
                if self.pin_comparison_visible() && (source_changed || effective_changed || status_changed) {
                    self.dirty |= topic::VIEW;
                }
                if self.pins_force_queued { self.poll_pin_snapshot(false, false); }
            }
            Msg::NativeStart(snapshot, status) => {
                self.start_pending = false;
                let had_start = st.start_layout();
                let had_count = st.native_start_view.as_ref().map(|layout| layout.pins.len());
                let start_status = st.native_start_status;
                st.accept_native_start(snapshot, status);
                if status == smooth_core::pins::ReadStatus::Read {
                    self.reconcile_start_history();
                }
                let changed = had_start != self.st.start_layout();
                if changed {
                    self.dirty |= topic::APPS | topic::SEARCH;
                    if self.apps_at.is_some_and(|t| t.elapsed().as_secs() >= 5) {
                        self.apps_at = None;
                        self.refresh_apps();
                    }
                }
                let comparison = self.pin_comparison_visible();
                let count_changed = had_count != self.st.native_start_view.as_ref().map(|layout| layout.pins.len());
                if ((changed || start_status != self.st.native_start_status)
                    && (comparison || matches!(self.panel(), Some(What::Settings(Page::Bar | Page::Search) | What::Start))))
                    || (comparison && count_changed) {
                    self.dirty |= topic::VIEW;
                }
                // A user-driven refresh that arrived during an earlier export
                // must see the later native edits. Coalesce it to one new read.
                if self.start_force_queued { self.poll_pin_snapshot(false, false); }
            }
            Msg::Name(exe, name) => {
                st.names.insert(exe, name);
                self.dirty |= topic::APPS | topic::STATS;
            }
            Msg::AppRecent(request,result)=>self.finish_app_recent(request,result),
            Msg::Recent(v) => {
                st.recent = v;
                self.dirty |= topic::SEARCH;
            }
            Msg::Files(turn, q, v) => {
                if self.files_turn == Some(turn) && self.visible && !self.run.hands_off && !self.run.trial && search_open && st.cfg.search.files && !q.starts_with('>') && st.rank == Rank::Relevant && st.draft(Field::Search).trim() == q {
                    let previous = st.selected;
                    let chosen = search_open.then(|| crate::search_identity::selected_target(st)).flatten();
                    st.results.retain(|h| !matches!(h.icon, IconRef::File(_)));
                    st.results.extend(v.iter().map(crate::search::file_hit));
                    crate::search::sort(&mut st.results);
                    if search_open { crate::search_identity::restore_selection(st, previous, chosen); }
                    self.dirty |= topic::SEARCH;
                    self.close_stale_search_menu();
                }
            }
            Msg::Weather(id, w) => match self.weather_refresh.finish(id) {
                smooth_core::calendar_sync::Finished::Accept if st.cfg.weather.town.is_some() => {
                    if let Some(w) = w {
                        st.diagnostics.weather = Some(Instant::now());
                        st.weather_detail.refresh(Some(&w));
                        st.weather = Some(w);
                        self.dirty |= topic::WEATHER;
                    } else {
                        // Retain the last good forecast for this exact town.
                        self.later(Tick::Weather, 60_000);
                    }
                }
                smooth_core::calendar_sync::Finished::Retry if st.cfg.weather.town.is_some() => {
                    self.later(Tick::Weather, 0);
                }
                _ => {}
            },
            Msg::Towns(id, v) => {
                let q = st.draft(Field::Town).to_owned();
                if st.cfg.weather.town.is_none() && st.towns.finish(id, &q, v) {
                    self.dirty |= topic::VIEW;
                }
            }
            Msg::LocalCalendar(id,result) => {
                use smooth_core::calendar_sync::Finished;
                use crate::calendar_file::Result;
                let finish=self.local_calendar_refresh.finish(id);
                if finish==Finished::Ignore {return;}
                // The explicit owned file picker can outlive Settings focus.
                // Its actual selection is consent; global hide/lock/display
                // invalidation or quit still retires that worker's ticket.
                let accepted=finish==Finished::Accept&&self.visible&&!self.quit&&!self.run.hands_off&&!self.run.trial;
                let result=if accepted {result} else {Result::Canceled};
                let invalid=matches!(&result,Result::Invalid);
                let events=if let Result::Loaded(rows)=result {Some(rows)} else {None};
                if events.as_ref().is_some_and(|rows|st.local_calendar.events.as_ref()!=Some(rows)){st.retire_agenda_edits();}
                st.local_calendar.finished(events);
                self.dirty|=topic::AGENDA|topic::VIEW;
                if invalid {self.say(tr("Could not preview the local calendar"),tr("Choose a complete .ics file on a local disk."));}
            }
            Msg::Events(id, v) => match self.calendar_refresh.finish(id) {
                smooth_core::calendar_sync::Finished::Accept => {
                    st.calendar_busy=false;
                    self.dirty|=topic::VIEW;
                    st.calendar_sources=st.cfg.feeds.calendars.iter().map(|u|v.as_ref()
                        .and_then(|rows|rows.iter().find(|r|&r.0==u)).and_then(|r|r.2)).collect();
                    if let Some(results) = v {
                        if !results.is_empty() && results.iter().all(|r| r.2==Some(smooth_core::calendar_sync::CopyKind::Fresh)) {
                            st.diagnostics.calendar = Some(Instant::now());
                        }
                        self.calendar_snapshot.reconcile(&st.cfg.feeds.calendars, results.into_iter().map(|(u,events,_)|(u,events)).collect());
                        st.replace_calendar_events(self.calendar_snapshot.events().cloned().collect());
                        self.calendar_inventory_changed();
                        self.dirty |= topic::AGENDA;
                    }
                }
                smooth_core::calendar_sync::Finished::Retry => self.later(Tick::Calendars, 0),
                smooth_core::calendar_sync::Finished::Ignore => {},
            },
            Msg::Github(v) => {
                st.github = v;
                self.dirty |= topic::GITHUB;
            }
            Msg::Limits(ticket, codex_ticket, accounts, found) => {
                if !self.claude_access.current(ticket)||!self.codex_access.current(codex_ticket) { return; }
                if st.accounts != accounts || st.found != found {
                    (st.accounts, st.found) = (accounts, found);
                    self.dirty |= topic::LIMITS;
                }
                self.limits();
            }
            Msg::Release(a) => self.newest(a),
            Msg::RollbackOffer(ticket, offer) => self.rollback_preview(ticket, offer),
            Msg::Fetched(v) => {
                if self.run.updates_allowed() && st.update.installing() {
                    st.update.stage = Stage::Fetching(v);
                    self.dirty |= topic::UPDATE;
                }
            }
            Msg::Updated(Ok(())) if self.run.updates_allowed() => {
                st.update.stage = Stage::Ready;
                self.dirty |= topic::UPDATE;
                self.keep_timer();
                self.quit();
            }
            Msg::Updated(Err(e)) if self.run.updates_allowed() => {
                if self.panel() != Some(&What::Update) {
                    self.say(tr("That did not work"), &e);
                }
                self.st.update.stage = Stage::Failed(e);
                if self.st.cfg.general.updates { self.later(Tick::Update, 30 * 60_000); }
                self.dirty |= topic::UPDATE;
            }
            Msg::Updated(_) => {}
            Msg::Agents(now) => {
                if now != st.agents {
                    self.agents(now);
                }
            }
            Msg::Wallpaper(small, accent, blurred) => {
                st.wallpaper = Some(Bitmap::new(small.w, small.h, small.bgra));
                self.walls = blurred.into_iter().map(|(id, p)| (id, Bitmap::new(p.w, p.h, p.bgra))).collect();
                let accent = accent.unwrap_or(smooth_core::color::rgb(0x7aa2f7));
                let glass = !self.walls.is_empty();
                if accent != st.accent || glass {
                    st.accent = accent;
                    self.look();
                    self.restyle();
                }
                self.dirty |= topic::WALL;
            }
            Msg::Wallpapers(v) => {
                st.wallpapers = v;
                self.dirty |= topic::WALL;
            }
            Msg::ChosenAvatar(path) => self.set(|c| c.bar.avatar = path),
            Msg::ChosenIcon(id, path) => self.set(move |c| {
                c.bar.icons.insert(id.clone(), path.clone());
            }),
            Msg::Picked(p) => self.picked(p),
        }
    }

    // The desktop around.

    /// Refresh only on explicit enable/language/Windows settings/resume. Do
    /// not query native preferences during painting, previews or idle ticks.
    fn refresh_regional_clock_digits(&mut self){
        let language=self.st.cfg.general.language.resolve(self.st.look.language);
        let enabled=self.st.cfg.general.regional_clock_digits&&!self.run.hands_off&&!self.run.trial
            && smooth_core::clock_digits::RegionalClockDigits::supports(language);
        let next=if enabled{util::regional_clock_digits().filter(|set|set.matches(language))}else{None};
        if self.st.regional_clock_digits!=next{
            self.st.regional_clock_digits=next;
            self.st.invalidate_status_date();
            self.st.retire_panel_merge();self.cancel_status_drag();
            // The new glyph measurements can move a bar hit to another slot.
            // Revoke old targets on every monitor before repainting the map.
            for screen in &mut self.screens{screen.invalidate_profile_inputs();}
            if self.hover.is_some_and(|(_,slot,_)|matches!(slot,Slot::Bar(_))){self.hover=None;self.shown.tip=None;self.cancel(Tick::Tip);}
            if self.focus.is_some_and(|(_,slot,_)|matches!(slot,Slot::Bar(_))){self.show_focus(None);}
            // Status does not subscribe to VIEW alone: equal-width native
            // digits must repaint immediately, even in minute-only mode.
            self.dirty|=topic::VIEW|topic::CLOCK;
        }
    }
    /// Everything about how it looks: language, colours, motion.
    pub fn look(&mut self) {
        let (cfg, sys) = (&self.st.cfg, self.st.look);
        let language = cfg.general.language.resolve(sys.language);
        let language_changed = smooth_core::i18n::language() != language;
        smooth_core::i18n::set_language(language);
        self.gfx.shared.set_locale(smooth_core::i18n::tag());
        if !self.run.hands_off { smooth_core::i18n::set_typed(&util::typed_languages()); }
        let dark = match cfg.look.theme {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::Auto => sys.dark,
        };
        let accent = match cfg.look.accent.as_str() {
            "windows" => util::windows_accent().map(|c| smooth_core::color::readable(smooth_core::color::rgb(c))),
            c => Color::parse(c),
        };
        let accent = accent.unwrap_or(self.st.accent);
        self.motion = Motion {
            style: if cfg.look.style == MotionStyle::Calm { Style::Calm } else { Style::Springy },
            speed: match cfg.look.speed {
                MotionSpeed::Relaxed => Speed::Relaxed,
                MotionSpeed::Normal => Speed::Normal,
                MotionSpeed::Snappy => Speed::Snappy,
            },
            reduced: !sys.animations || cfg.look.style==MotionStyle::Instant,
        };
        self.st.pal = Palette::new(dark, accent, cfg.look.tint);
        if let Some(base) = Color::parse(&cfg.look.background) {
            self.st.pal.tint = (base.mix(Color::WHITE, 0.055).alpha(cfg.look.tint), base.alpha((cfg.look.tint + 0.08).min(0.97)));
            self.st.pal.solid = base;
        }
        // Search hits carry translated labels. Recompute those, not just the
        // visible frame, so reopening Start never shows the old language.
        if language_changed {
            if self.st.browsing || !self.st.draft(Field::Search).is_empty() {
                let previous = self.st.selected;
                let chosen = crate::search_identity::selected_target(&self.st);
                crate::search_identity::advance(&mut self.st);
                self.st.results = crate::search::results(&self.st, self.st.draft(Field::Search));
                if self.panel() == Some(&What::Start) { crate::search_identity::restore_selection(&mut self.st, previous, chosen); }
                else { self.st.selected = 0; }
            }
            self.st.towns.retire();
            self.dirty |= topic::ALL;
        }
    }
    /// Without transparency in Windows there is nothing to blur.
    fn solid(&self) -> bool {
        !self.st.look.transparency || self.st.cfg.look.glass == Glass::Solid
    }
    fn wallpaper_glass(&self) -> bool {
        self.st.cfg.look.glass == Glass::Wallpaper
            || (self.st.cfg.look.glass == Glass::Live && !util::live_glass_supported())
    }
    pub fn restyle(&mut self) {
        let solid = self.solid();
        let wallpaper = self.wallpaper_glass();
        for s in &mut self.screens {
            let wall = self.walls.get(&s.m.id).filter(|_| wallpaper);
            let _ = s.restyle(&self.st, self.motion, solid || (wallpaper && wall.is_none()), wall);
        }
        self.dirty = topic::ALL;
    }
    pub fn wallpaper(&self) {
        let v = if self.wallpaper_glass() { self.screens.iter().map(|s| (s.m.id, s.m.x, s.m.y, s.m.w, s.m.h)).collect() } else { vec![] };
        let main = self.screens.first().map_or((0, 0), |s| (s.m.x + s.m.w / 2, s.m.y + s.m.h / 2));
        jobs::wallpaper(&self.link, main, v);
    }

    fn monitors(&self) -> Vec<util::Monitor> {self.monitors_for(util::monitors())}
    fn monitors_for(&self,all:Vec<util::Monitor>)->Vec<util::Monitor>{
        match self.run.screens {
            0 if self.st.cfg.bar.all_screens => all,
            0 => all.into_iter().take(1).collect(),
            bits => all.into_iter().enumerate().filter(|(n, _)| bits >> n & 1 == 1).map(|m| m.1).collect(),
        }
    }
    fn workspace_observation(epoch:u64,all:&[util::Monitor])->Option<smooth_core::workspace_suggestions::Observation>{
        use smooth_core::workspace_suggestions::{Display,Observation};
        Observation::new(epoch,all.iter().map(|m|(m.id,Display{name:m.name.clone(),primary:m.primary,x:m.x,y:m.y,w:m.w,h:m.h,scale_bits:m.scale.to_bits()})).collect())
    }
    fn build(&mut self) -> Result<()> {
        crate::recent_labels::cancel_worker();self.st.recent_label_view.retire();
        self.st.disk_choice.retire();
        audio::configure_volume_feedback(false);
        self.retire_brightness_group_view();
        self.st.retire_gpu_select();
        self.reset_touch();win::configure_touch(false);
        self.clear_layout_hint();
        self.revoke_desktop_index();
        keys::configure_system_tools(false,&[]);
        keys::configure_lock_hint(false);
        self.retire_battery_edits();
        // Recreated input HWNDs cannot inherit an old Settings action even
        // when the complete display observation is unchanged.
        self.st.retire_workspace_suggestion_edits();
        self.st.display_profiles.invalidate();
        self.st.side_layouts.clear();
        let epoch=win::display_epoch();
        self.screens.clear();
        // FULL connected set before the visible-bar filter. A one-screen bar
        // on a two-screen desktop must never match a one-screen rule.
        let (all,complete)=util::monitors_with_proof();let observation=complete.then(||Self::workspace_observation(epoch,&all)).flatten();
        for m in self.monitors_for(all) {
            self.screens.push(Overlay::new(&self.gfx, &self.st, &m)?);
        }
        for s in &self.screens {
            crate::drop::accept(s.input);
        }
        self.st.monitor = self.screens.first().map_or(0, |s| s.m.id);
        self.st.main = self.screens.iter().find(|s|s.m.primary).map_or(self.st.monitor,|s|s.m.id);
        if win::prove_display_epoch(epoch) {
            self.st.display_profiles.replace(self.screens.iter().map(|s|(s.m.id,s.m.name.clone())).collect());
            self.st.observe_workspace_topology(observation);
        } else {
            // DPI or a second display notification arrived during HWND
            // construction: leave inputs/data frozen until the next proof.
            self.after(Tick::Display,400);
        }
        self.prepare_side_layouts();
        let px = if self.screens.iter().any(|s| s.scale > 1.55) { 96 } else { 64 };
        if crate::icons::SIZE.swap(px, Relaxed) != px {
            self.st.icons.borrow_mut().retain(|k, _| k.starts_with("tray:"));
        }
        self.restyle();
        self.sync_system_tools_key();
        self.sync_touch_policy();
        Ok(())
    }
    fn invalidate_display_topology(&mut self) {
        self.stop_discord();
        self.cancel_scrollbar_drag();
        self.st.disk_choice.retire();
        self.st.hibernate_offers.retire_all();
        audio::configure_volume_feedback(false);
        self.retire_brightness_group_view();
        crate::recent_labels::cancel_worker();self.st.recent_label_view.retire();
        self.st.retire_gpu_select();
        self.clear_layout_hint();
        self.calendar_wheel.reset();
        self.revoke_desktop_index();
        self.st.retire_timer_actions();
        self.local_calendar_refresh.invalidate();
        self.reset_touch();win::configure_touch(false);
        self.reset_weather_detail();
        keys::configure_system_tools(false,&[]);
        keys::configure_lock_hint(false);
        self.retire_clip_ocr();
        if self.switch_session.current().and_then(|id|self.switch_session.monitor(id)).is_some(){
            // The local switcher's monitor receipt was made before this
            // topology invalidation. Do not bind it to a later identical map.
            self.cancel_switch_for_action();
        }
        if self.st.clip_qr.take().is_some() { self.dirty |= topic::CLIP_SELECTION; }
        self.st.observe_workspace_topology(None);
        self.st.retire_panel_merge();
        self.status_focus_next=None;
        self.panel_merge_focus_next=None;
        self.cancel_status_drag();
        self.retire_battery_edits();
        self.clear_tray_toggle();
        self.st.retire_sound_controls();
        self.clear_media_refresh();self.revoke_spotify_demand();self.reset_spotify_control();
        self.clear_power_scope();
        self.st.display_profiles.invalidate();
        self.cancel_focus_for_new_switch();self.click_activation=None;self.cancel_tray_loan();
        self.st.invalidate_tray_access();self.clear_tray_menu();
        for s in &mut self.screens {s.invalidate_profile_inputs();}
        win::set_drop_access(false,false);
        self.drag_hover.suspend();self.cancel(Tick::DragRestore);
        self.hover=None;self.shown.tip=None;self.cancel(Tick::Tip);
        if self.focus.is_some_and(|(_,slot,_)|matches!(slot,Slot::Bar(_))){self.show_focus(None);}
        // Never finish a stale drag (which could commit its drop, slider or
        // pending playback seek). Preserve the Settings draft and keyboard.
        // A retired continuously adjusted master slider still needs a readback.
        if matches!(self.grab,crate::input::Grab::Slide(Slide::Volume,..)){
            let _=self.to.audio.send(audio::Cmd::VolumeReadback);
        }
        self.grab=crate::input::Grab::None;
        self.st.pin_drag=None;self.shown.held=None;self.shown.cargo=None;
        self.cancel(Tick::SpotifyVolumeDrag);
        let _=self.st.spotify_volume.take();self.st.settings_scale=None;self.st.seek_preview=None;
        win::capture(None);
        self.clear_stats_scope();self.sync_notification_demand();
        self.cancel(Tick::ClockSecond);self.cancel(Tick::KeyboardLayout);self.cancel(Tick::Stats);
        if self.level_feed.transition(false).is_some(){
            self.cancel(Tick::WaveIdle);audio::stop_listening();self.st.levels=[0.0;audio::BANDS];
        }
    }
    pub(crate) fn group_brightness_visible(&self)->bool{self.visible&&!self.quit}
    pub(crate) fn retire_brightness_group_view(&mut self){
        self.to.light.retire_group();self.st.brightness_group.retire_view();
        if self.st.cfg.general.group_brightness{self.dirty|=topic::SOUND;}
    }
    fn invalidate_brightness(&mut self) {
        self.st.brightness_group.invalidate();
        self.st.brightness_epoch=self.to.light.invalidate();
        self.st.brightness_measured.clear();
        self.st.screens.clear();
        self.dirty|=topic::SOUND;
    }
    /// Screens came, went or changed size.
    fn rebuild(&mut self) {
        self.clear_power_scope();
        // Recheck again once display changes settle, even if GDI geometry
        // appears identical and no visual rebuild is needed.
        let _=self.to.light.send(power::Cmd::Refresh);
        let epoch=win::display_epoch();
        let (all,complete)=util::monitors_with_proof();let observation=complete.then(||Self::workspace_observation(epoch,&all)).flatten();
        let now=self.monitors_for(all);
        let same=now.len()==self.screens.len() && now.iter().zip(&self.screens).all(|(a,b)|*a==b.m);
        if same && (self.settings_resume.is_none() || self.failed==0) {
            if self.st.display_profiles.pending() || !win::display_inputs_current() {
                if !win::prove_display_epoch(epoch) {
                    self.invalidate_display_topology();self.after(Tick::Display,400);return;
                }
                // Same geometry can still represent a new display epoch.
                // Re-publish exact names and force a successful compose
                // before creating any new input or visibility leases.
                self.st.display_profiles.replace(now.iter().map(|m|(m.id,m.name.clone())).collect());
                self.sync_system_tools_key();self.sync_touch_policy();
                self.update_drop_access();self.dirty|=topic::ALL;
                self.after(Tick::RadioBattery,0);
            }
            if win::display_epoch()==epoch&&win::display_inputs_current(){
                if self.st.observe_workspace_topology(observation){self.dirty|=topic::VIEW;}
            }
            if self.gfx.recover() {
                for s in &mut self.screens { s.invalidate_thumbs(); }
                self.restyle();
            } else {
                // DWM's thumbnail device is separate from the main Gfx.
                // A same-display recovery may only invalidate those previews.
                for s in &mut self.screens {
                    if !s.thumbs_healthy() {
                        s.invalidate_thumbs();
                        self.dirty |= topic::ALL;
                    }
                }
            }
            if self.settings_restoring{self.dirty|=topic::VIEW;}
            self.restore_pending_settings();
            if self.strip_check_allowed() { self.after(Tick::StripCheck, 400); }
            if self.power_scope.needs_grant(self.power_target()){self.dirty|=topic::POWER;}
            return;
        }
        self.start_over();
    }

    fn remember_settings_for_rebuild(&mut self) {
        let Some(Panel{what:What::Settings(page),monitor,..})=self.shown.panel.as_ref() else{return;};
        let (page,monitor)=(*page,*monitor);
        let old=self.screen(monitor);
        let display=old.map(|s|smooth_core::settings_display::Display{id:s.m.id,name:s.m.name.clone(),primary:s.m.primary})
            .unwrap_or(smooth_core::settings_display::Display{id:monitor,name:String::new(),primary:false});
        let surface=old.and_then(|s|s.surface(Slot::Sheet)).filter(|s|s.what==What::Settings(page));
        let had_keyboard=self.visible && !self.run.hands_off &&
            (!self.settings_restoring||self.settings_restore_keyboard.is_some()) &&
            old.is_some_and(|s|wins::foreground()==s.input);
        let field=self.st.field.filter(|f|had_keyboard && *f!=Field::WifiPassword &&
            (surface.is_some_and(|s|s.page.edit(*f).is_some()) || self.settings_restore_field==Some(*f)));
        let scroll=self.settings_y.or_else(||surface.map(|s|s.page.offset_y())).unwrap_or(0.0);
        let anchor=self.st.settings_at.filter(|(id,_,_)|*id==monitor).map(|(_,x,y)|(x,y));
        self.settings_resume=Some(SettingsResume{page,placement:smooth_core::settings_display::Saved{display,anchor,scroll},
            field,had_keyboard,previous_foreground:self.before,
            previous_pid:wins::pid(util::hwnd(self.before))});
        // Neither a display event nor compositor rebuild is a deliberate
        // edit commit. Cancel the unfinished scale preview and any pointer
        // capture rather than applying the slider's provisional value.
        suspend_settings_edit(&mut self.st);
        self.last_ime=None;
        self.focus_search=None;
        self.settings_y=None;
        self.settings_restore_field=None;
        self.settings_restore_keyboard=None;
        self.settings_restoring=false;
        self.reveal=false;
        if !matches!(self.grab,crate::input::Grab::None){win::capture(None);}
    }

    /// New actual input supersedes an old pending display restoration.
    pub(crate) fn abandon_settings_resume_on_input(&mut self){
        if self.settings_restoring||self.settings_resume.is_some(){self.abandon_settings_resume();}
    }

    fn abandon_settings_resume(&mut self) {
        self.settings_resume=None;
        self.settings_restore_field=None;
        self.settings_restore_keyboard=None;
        if std::mem::take(&mut self.settings_restoring){self.settings_y=None;}
    }

    /// Consume saved scroll only after the exact requested sheet composes
    /// and accepts it. Retry a transient failure passively at bounded cadence.
    fn restore_settings_scroll(&mut self,composed:bool) {
        let Some(y)=self.settings_y else{self.abandon_settings_resume();return;};
        let Some(Panel{what:What::Settings(page),monitor,..})=self.shown.panel.as_ref()else{
            self.abandon_settings_resume();return;
        };
        let (page,monitor)=(*page,*monitor);
        let keyboard=self.screen(monitor).is_some_and(|s|wins::foreground()==s.input) &&
            self.settings_restore_keyboard.is_some() && self.visible;
        let field=self.settings_restore_field.filter(|f|keyboard&&self.st.field==Some(*f));
        if field.is_none() && self.settings_restore_field.is_some(){
            self.st.field=None;self.settings_restore_field=None;self.last_ime=None;self.dirty|=topic::EDIT;
        }
        let restored=if composed {self.screens.iter_mut().find(|s|s.m.id==monitor).and_then(|screen|
            screen.with(&self.st,self.motion,Slot::Sheet,|cx,s|->Result<Option<bool>>{
                let what=What::Settings(page);
                if s.what!=what || !s.page.has_scroll_body(){return Ok(None);}
                s.page.restore_y(cx,&what,y)?;
                if let Some(f)=field{
                    if let Some(place)=s.page.focus_order(cx.st).into_iter().find(|p|
                        s.page.spot(*p).and_then(|spot|cx.st.field_for_action(&spot.act))==Some(f)){
                        s.page.reveal_place(cx,&what,place)?;
                        return Ok(Some(true));
                    }
                    return Ok(Some(false));
                }
                Ok(Some(true))
            })).and_then(|r|r.ok()).flatten()}else{None};
        if let Some(field_found)=smooth_core::settings_display::consume_scroll_after_apply(&mut self.settings_y,composed,restored) {
            self.settings_restoring=false;self.settings_restore_field=None;self.settings_restore_keyboard=None;
            if !field_found{self.st.field=None;self.last_ime=None;self.dirty|=topic::EDIT;}
        } else {
            // Body::go can advance its logical offset before painting or
            // inserting a strip fails. Recreate just that Settings sheet
            // before retrying instead of trusting an equal numeric offset.
            if let Some(screen)=self.screens.iter_mut().find(|s|s.m.id==monitor){screen.retry_settings_sheet();}
            // Never keep a foreground claim through a failed composition.
            if let Some((old,pid))=self.settings_restore_keyboard.take(){
                if old!=0 && self.before==old && pid!=0 && wins::pid(util::hwnd(old))==pid{self.return_keyboard();}
                self.before=0;
            }
            if self.st.field.take().is_some(){self.last_ime=None;self.dirty|=topic::EDIT;}
            self.settings_restore_field=None;
            self.after(Tick::Display,1000);
        }
    }

    fn restore_pending_settings(&mut self) {
        if self.settings_resume.is_none(){return;}
        if self.shown.panel.is_some() {
            self.abandon_settings_resume();
            return;
        }
        let Some(saved)=self.settings_resume.as_ref()else{return;};
        let displays:Vec<_>=self.screens.iter().map(|s|smooth_core::settings_display::Display{
            id:s.m.id,name:s.m.name.clone(),primary:s.m.primary}).collect();
        let foreground=wins::foreground();
        let already_ours=self.screens.iter().any(|s|s.input==foreground);
        let Some(ready)=smooth_core::settings_display::finish(saved,&displays,foreground,wins::pid(util::hwnd(foreground)),already_ours,self.visible&&!self.run.hands_off)else{
            // No usable screens yet: keep the view, not a future keyboard claim.
            if let Some(saved)=&mut self.settings_resume{saved.defer_keyboard();}
            self.after(Tick::Display,2000);
            return;
        };
        let Some(input)=self.screen(ready.placement.monitor).map(|s|s.input)else{return;};
        let saved=self.settings_resume.take().unwrap();
        self.st.disk_choice.retire();
        self.st.retire_gpu_select();
        self.st.display_profiles.retire_edits();
        self.st.retire_workspace_suggestion_edits();
        self.retire_battery_edits();
        self.retire_rollback_preview();
        self.shown.panel=Some(Panel{what:What::Settings(ready.page),monitor:ready.placement.monitor,from:Rect::default()});
        apply_settings_resume(&mut self.st,&ready);
        self.settings_y=Some(ready.placement.scroll);
        self.settings_restore_field=self.st.field;
        self.settings_restoring=true;
        self.last_ime=None;
        self.dirty|=topic::VIEW|topic::EDIT;
        // Only a sheet that actually owned the keyboard may reclaim it,
        // and only if the foreground did not change to an unrelated window.
        if ready.keyboard {
            if already_ours && saved.previous_foreground!=0 && saved.previous_pid!=0 &&
                wins::pid(util::hwnd(saved.previous_foreground))==saved.previous_pid {
                self.before=saved.previous_foreground;
            }
            self.take_keyboard(input);
            if wins::foreground()==input {
                self.settings_restore_keyboard=Some((saved.previous_foreground,saved.previous_pid));
            } else {
                // Windows may refuse foreground activation. Leave a
                // readable passive sheet and retain the draft, not a stale
                // active caret or an implicit commit on a later panel.
                self.st.field=None;
                self.settings_restore_field=None;
                self.last_ime=None;
            }
        }
        self.watch_outside();
    }

    pub fn start_over(&mut self) {
        self.retire_pill_hover();
        self.local_calendar_refresh.invalidate();
        self.retire_clip_ocr();
        self.clear_tray_toggle();
        self.st.retire_sound_controls();
        self.clear_media_refresh();
        // Recreated compositor/input windows are not the old player
        // gesture or worker view, even on the same display.
        self.revoke_spotify_demand();self.reset_spotify_control();
        self.clear_power_scope();
        self.cancel(Tick::StripCheck);
        self.cancel_file_search();
        self.remember_settings_for_rebuild();
        self.clear_tray_menu();
        self.st.invalidate_tray_access();
        win::set_drop_access(false,false);
        self.drag_hover.suspend();
        self.cancel(Tick::DragRestore);
        self.cancel_tray_loan();
        self.finish_click_activation();
        self.focus_request = None;
        self.cancel(Tick::FocusRequest);
        self.return_keyboard();
        self.before = 0;
        self.active = false;
        self.soft = false;
        self.cancel(Tick::Outside);
        (self.shown, self.hover, self.pointer, self.focus) = (Shown::default(), None, None, None);
        self.clear_stats_scope();
        if matches!(self.grab,crate::input::Grab::Slide(Slide::Volume,..)){
            let _=self.to.audio.send(audio::Cmd::VolumeReadback);
        }
        self.grab = crate::input::Grab::None;
        self.gfx.recover();
        if self.build().is_ok() {
            self.update_drop_access();
            let recovered = self.failed >= GIVE_BACK;
            self.failed = 0;
            if recovered {
                self.take_over();
            } else {self.reserve();}
        } else {
            if let Some(saved)=&mut self.settings_resume{saved.defer_keyboard();}
            self.after(Tick::Display, 2000);
            self.failed += 1;
            if self.failed == GIVE_BACK && !self.run.trial {
                // Nothing to show, so nobody should have to do without the real one.
                keys::stop();
                self.stop_elevated_input();
                tray::stop();
                taskbar::give_back(Duration::ZERO);
            }
        }
        self.wallpaper();
        self.look_around();
        if self.failed==0 {self.restore_pending_settings();}
    }

    fn elevated_input_allowed(&self) -> bool {
        let g = &self.st.cfg.general;
        !self.st.update.installing() && !self.run.trial && !self.run.hands_off && self.failed < GIVE_BACK
            && g.elevated_input && (g.win_key || g.clips_key && self.st.cfg.feeds.clipboard)
            && elevated_input::ui_may_request()
    }

    fn may_start_elevated_input(&self, auto: bool) -> bool {
        self.visible && !self.quit && self.elevated_input_allowed()
            && self.elevated_broker.is_none() && !self.elevated_owns_win
            && !matches!(self.st.elevated_input_status, ElevatedInputStatus::Asking | ElevatedInputStatus::Stopping)
            && (!auto || !self.elevated_attempted)
    }

    /// The Settings retry remains explicit and does not depend on which
    /// eligible app happens to be foreground when Windows shows consent.
    pub fn request_elevated_input(&mut self) { self.begin_elevated_input(None); }

    fn begin_elevated_input(&mut self, auto: Option<elevated_input::AutoLaunch>) {
        if !self.may_start_elevated_input(auto.is_some()) { return; }
        self.elevated_attempted = true;
        self.elevated_serial = self.elevated_serial.wrapping_add(1);
        let serial = self.elevated_serial;
        let link = self.link.clone();
        self.st.elevated_input_status = ElevatedInputStatus::Asking;
        self.elevated_broker = elevated_input::Broker::request(auto, std::sync::Arc::new(move |event| link.send(Msg::ElevatedInput(serial, event))));
        if self.elevated_broker.is_none() { self.st.elevated_input_status = ElevatedInputStatus::Declined; }
        self.dirty |= topic::VIEW;
    }

    fn observe_elevated_foreground(&mut self, hwnd: isize, blocked_pid: Option<u32>) {
        if hwnd == 0 || !self.may_start_elevated_input(true) { return; }
        if let Some(receipt) = self.elevated_probe.observe(hwnd, blocked_pid) {
            self.begin_elevated_input(Some(receipt));
        }
    }

    pub fn elevated_win_blocked(&mut self, pid: u32) {
        if pid != 0 { self.observe_elevated_foreground(wins::foreground(), Some(pid)); }
    }

    fn cancel_unsubmitted_auto_elevation(&self) {
        if let Some(broker) = &self.elevated_broker { broker.cancel_unsubmitted_auto(); }
    }

    /// Revoke before any path sets the quit flag; the remaining event drain
    /// and final save must never let a still-pending automatic request launch.
    fn mark_quitting(&mut self) {
        self.metric_dispatch.retire();
        self.retire_pill_hover();
        self.cancel_unsubmitted_auto_elevation();
        self.quit = true;
    }

    fn stop_elevated_input(&mut self) {
        if let Some(broker) = self.elevated_broker.take() {
            self.st.elevated_input_status = ElevatedInputStatus::Stopping;
            broker.policy(elevated_input::Policy::default());
            drop(broker);
            // Keep the medium Win handler disabled until the verified helper has unhooked.
            self.dirty |= topic::VIEW;
        }
    }

    fn elevated_input_event(&mut self, serial: u64, event: elevated_input::Event) {
        if serial != self.elevated_serial { return; }
        match event {
            elevated_input::Event::Ready => {
                os::shell_trace::note("broker.ready", [serial as i64, 0, 0, 0, 0]);
                if !self.elevated_input_allowed() || self.elevated_broker.is_none() {
                    self.stop_elevated_input();
                    return;
                }
                self.elevated_owns_win = true;
                self.st.elevated_input_status = ElevatedInputStatus::Ready;
                self.take_keys();
            }
            elevated_input::Event::Denied | elevated_input::Event::Closed => {
                os::shell_trace::note("broker.closed", [serial as i64, (event == elevated_input::Event::Denied) as i64, 0, 0, 0]);
                self.elevated_owns_win = false;
                self.elevated_broker = None;
                self.st.elevated_input_status = ElevatedInputStatus::Declined;
                self.take_keys();
            }
            elevated_input::Event::AutoUnsent => {
                // The worker returned before ShellExecuteExW, not from a
                // timeout/refusal or another possibly submitted UAC request.
                self.elevated_attempted = false;
                self.elevated_owns_win = false;
                self.elevated_broker = None;
                self.st.elevated_input_status = ElevatedInputStatus::Idle;
                self.take_keys();
            }
            elevated_input::Event::Closing => {
                self.st.elevated_input_status = ElevatedInputStatus::Stopping;
            }
            elevated_input::Event::Key(receipt) => {
                let owned_handoff = self.shown.panel.as_ref().filter(|_| !self.soft && self.before != 0)
                    .and_then(|p| self.screen(p.monitor)).filter(|s| self.here() == s.m.id && s.profile_inputs_ready())
                    .map(|s| (s.input, self.before));
                let Some((k, monitor)) = receipt.current(owned_handoff) else { return; };
                os::shell_trace::note("broker.key", [matches!(k, keys::Key::Win) as i64, self.elevated_owns_win as i64, 0, 0, 0]);
                let anchor = if matches!(k, keys::Key::App(..)) { self.st.main } else { monitor };
                if self.visible && !self.quit && self.display_focus_current()
                    && self.screen(anchor).is_some_and(|s|s.profile_inputs_ready())
                    && self.elevated_input_allowed() && self.hook_policy().allows_elevated(
                    k, self.elevated_owns_win, self.st.elevated_input_status == ElevatedInputStatus::Ready) {
                    self.elevated_dispatch = Some((k,anchor));
                    self.key(k);
                    self.elevated_dispatch = None;
                }
            }
        }
        self.dirty |= topic::VIEW;
    }

    pub(crate) fn hook_policy(&self) -> HookPolicy {
        let mut p=HookPolicy::current(&self.st.cfg, self.run.hook_keys_allowed() && self.failed < GIVE_BACK, self.game);
        if !self.visible || self.quit { p.menu.notifications=false; p.menu.sound=false; p.ctrl_escape=false;p.system_tools=false;p.custom=smooth_core::custom_shortcuts::Map::EMPTY; }
        if matches!(self.st.field,Some(Field::CustomShortcut(_))){p.custom=smooth_core::custom_shortcuts::Map::EMPTY;p.system_tools=false;}
        if p.system_tools && (self.native_editor.is_some()||!self.display_focus_current()){p.system_tools=false;}
        if p.ctrl_escape {
            static MEDIUM:std::sync::OnceLock<bool>=std::sync::OnceLock::new();
            p.ctrl_escape=self.st.ctrl_esc_gate.permits(*MEDIUM.get_or_init(elevated_input::medium_process),self.native_editor.is_some());
        }
        p
    }

    /// Additional opt-ins follow current ownership, visibility and game
    /// policy. The authenticated helper still owns its existing menu keys.
    pub(crate) fn sync_system_tools_key(&self){
        let on=self.hook_policy().system_tools&&!self.elevated_owns_win;
        let monitors=if on {self.screens.iter().map(|s|s.m.id).collect()}else{Vec::new()};
        keys::configure_system_tools(on,&monitors);
        // Both optional local policies follow display rebuild and editor
        // retirement. The passive lock hint does not keep a hook alive.
        keys::configure_lock_hint(self.lock_key_hint_allowed());
        self.sync_volume_feedback();
    }
    pub(crate) fn volume_feedback_allowed(&self)->bool{
        self.st.cfg.general.volume_feedback&&self.hook_policy().volume&&self.visible&&!self.quit&&!self.game&&!self.quiet()
            &&self.covered.is_empty()&&!self.run.hands_off&&!self.run.trial&&self.native_editor.is_none()
            &&!matches!(self.st.field,Some(Field::CustomShortcut(_)))&&!self.st.display_profiles.pending()
            &&win::display_inputs_current()
    }
    pub(crate) fn sync_volume_feedback(&self){audio::configure_volume_feedback(self.volume_feedback_allowed());}
    fn lock_key_hint_allowed(&self)->bool{
        self.st.cfg.general.lock_key_hint&&self.visible&&!self.quit&&!self.game&&!self.run.hands_off&&!self.run.trial
            &&self.run.hook_keys_allowed()&&self.failed<GIVE_BACK&&self.native_editor.is_none()
            &&!matches!(self.st.field,Some(Field::CustomShortcut(_)))&&!self.st.display_profiles.pending()&&win::display_inputs_current()
    }
    fn sync_discrete_shortcuts(&self) {
        let policy=self.hook_policy();
        let local=policy.local_menu(self.elevated_owns_win);
        keys::NOTIFICATIONS.store(local.notifications, std::sync::atomic::Ordering::SeqCst);
        keys::SOUND_G.store(local.sound_g, std::sync::atomic::Ordering::SeqCst);
        keys::SOUND.store(local.sound, std::sync::atomic::Ordering::SeqCst);
        keys::CTRL_ESCAPE.store(policy.ctrl_escape&&!self.elevated_owns_win, std::sync::atomic::Ordering::SeqCst);
        self.sync_system_tools_key();
        if self.elevated_owns_win {
            if let Some(broker)=&self.elevated_broker { broker.policy(policy.menu); }
        }
    }
    /// The elevated helper owns configured Win gestures only after its authenticated handshake.
    /// Other hooks stay with the medium UI; ordinary app launches stay in that process too.
    fn take_keys(&mut self) {
        self.sync_touch_policy();
        if !self.elevated_input_allowed() { self.stop_elevated_input(); }
        let policy = self.hook_policy();
        let local = policy.local_menu(self.elevated_owns_win);
        keys::WIN.store(local.win, Relaxed);
        keys::WIN_ALONE.store(local.alone, Relaxed);
        keys::ALT_TAB.store(policy.alt_tab, std::sync::atomic::Ordering::SeqCst);
        keys::VOLUME.store(policy.volume, Relaxed);
        keys::CLIPS.store(local.clips, Relaxed);
        keys::configure_custom(policy.custom);
        self.sync_discrete_shortcuts();
        os::shell_trace::note("keys.policy", [local.win as i64, self.elevated_owns_win as i64, self.game as i64, local.clips as i64, (self.run.hook_keys_allowed() && self.failed < GIVE_BACK) as i64]);
        let keep_hook = local.win || local.clips || policy.alt_tab || policy.volume || policy.custom.any();
        if !policy.alt_tab { self.cancel_switch_for_action(); }
        if keep_hook {
            keys::start(self.link.post(Msg::Key));
        } else {
            keys::stop_when_custom_idle();
        }
    }
    /// Hide or restore the taskbar according to the user's preference.
    pub fn take_over(&mut self) {
        self.take_keys();
        let g = &self.st.cfg.general;
        let on = !self.run.trial;
        if on && g.replace_taskbar {
            taskbar::hide();
            self.after(Tick::Cover, 500);
            // Better before there is a tray host of ours in between, but not at any price.
            taskbar::finish(Duration::from_millis(300));
            self.explorer_bar = taskbar::primary_identity();
            tray::start(self.link.post(Msg::Tray));
        } else if on {
            tray::stop();
            taskbar::give_back(Duration::ZERO);
            self.st.invalidate_tray_access();
            self.st.tray.clear();
            self.st.tray_keys = Default::default();
        }
        self.reserve();
    }
    /// A per-monitor viewport can retire independently of the displayed
    /// scene. Do not retain actions tied to the replaced Settings or power pane.
    pub(crate) fn retire_f13_overlay_authority(&mut self,monitors:&[isize]){
        self.cancel_scrollbars_on(monitors);
        let (disk,power,search)=f13_overlay_retirements(&self.shown,monitors);
        if disk&&self.st.disk_activity_enabled(){
            self.st.disk_choice.retire();self.dirty|=topic::DISK_TARGETS;
        }
        if self.st.cfg.general.hibernate_menu{
            if power{self.close_menu();}
            if search{
                self.st.hibernate_offers.retire(smooth_core::hibernate::Scope::Search);
                self.refresh_hibernate_search_results();
            }
        }
    }
    /// Install one proved effective side plan for each monitor before copying
    /// click/painter bounds or requesting native work-area changes. Failed
    /// admission retains the supplied Mount but uses the old horizontal bar.
    fn prepare_side_layouts(&mut self)->bool {
        let next:std::collections::BTreeMap<_,_>=self.screens.iter().filter_map(|s|
            crate::layout::next_side_layout(&self.st,&self.gfx.shared,s.ctx).map(|p|(s.m.id,p))).collect();
        let changed=self.screens.iter().filter_map(|s|{
            let old=self.st.side_layouts.get(&s.m.id).and_then(|p|p.surface_key());
            let new=next.get(&s.m.id).and_then(|p|p.surface_key());(old!=new).then_some(s.m.id)
        }).collect::<Vec<_>>();
        self.st.side_layouts=next;
        if !changed.is_empty(){
            self.retire_f13_overlay_authority(&changed);
            if self.shown.panel.as_ref().is_some_and(|p|p.what==What::Quick(Quick::Main)&&changed.contains(&p.monitor)){
                self.retire_brightness_group_view();
            }
            if self.shown.menu.as_ref().is_some_and(|p|matches!(p.what,What::Menu(Menu::AppRecent(_)))&&changed.contains(&p.monitor)){
                self.close_menu();
            }
            self.reset_touch();
            self.cancel_side_geometry_gesture();
            self.st.retire_panel_merge();self.st.invalidate_tray_access();
            self.clear_tray_menu();self.cancel_tray_loan();self.clear_tray_toggle();
            self.show_focus(None);self.hover=None;self.shown.tip=None;self.cancel(Tick::Tip);
            for s in &mut self.screens{s.invalidate_profile_inputs();let _=s.style_base(&self.st);}
            self.after(Tick::Cover,0);
        }
        !changed.is_empty()
    }
    /// Keep maximised windows off the bar, or keep an eye on whether they reach it.
    fn reserve(&mut self) {
        self.prepare_side_layouts();self.reserve_current();
    }
    fn reserve_current(&mut self) {
        let c = &self.st.cfg;
        wins::FOLLOW.store(c.bar.hide == Hide::Covered, Relaxed);
        wins::WATCH_MOVE_SIZE.store(c.bar.hide!=Hide::Never&&!self.run.hands_off,Relaxed);
        let on = c.bar.reserve_space && c.bar.hide == Hide::Never && c.general.replace_taskbar && !self.run.trial;
        for s in &mut self.screens {
            s.reserve(&self.st, on);
        }
        if on && !self.run.hands_off {
            // Let the initial isolated AppBar requests settle first.
            self.after(Tick::StripCheck, 2000);
        } else {
            self.cancel(Tick::StripCheck);
        }
    }

    fn strip_check_allowed(&self) -> bool {
        let c=&self.st.cfg;
        self.visible && !self.run.trial && !self.run.hands_off && self.failed < GIVE_BACK
            && c.bar.reserve_space && c.bar.hide == Hide::Never && c.general.replace_taskbar
            && taskbar::covering() && self.explorer_bar.is_some()
    }
    fn recheck_strips(&mut self) {
        if !self.strip_check_allowed() { return; }
        let Some(explorer) = self.explorer_bar else { return; };
        if let Some(after) = self.screens.iter_mut().filter_map(|s| s.recheck_strip(explorer)).min() {
            self.after(Tick::StripCheck, after);
        }
    }

    pub fn refresh_pin_snapshot(&mut self) {
        self.poll_pin_snapshot(true, true);
    }

    pub fn edit_windows_start(&mut self) {
        if self.run.hands_off { return; }
        // Called only from the explicit Settings action. Do not close our
        // foreground UI before attempting the guarded native shortcut.
        // Revoke the local physical replacement synchronously, before the
        // existing fixed tagged shortcut or any promised manual fallback.
        self.st.ctrl_esc_gate.begin();
        self.native_editor = Some(NativeEditorWatch { started: Instant::now(), seen: false });
        self.sync_discrete_shortcuts();
        let opened = keys::open_native_start();
        self.later(Tick::NativeStartEditor, 250);
        if !opened {
            self.say(tr("Edit Windows Start"), if os::apps::start_pin_json_supported() {
                tr("Press Ctrl+Esc to open Windows Start, then return to Smooth to refresh.")
            } else {
                tr("Press Ctrl+Esc to open Windows Start, then return to Smooth.")
            });
        }
    }

    fn finish_native_start_editor(&mut self) {
        let seen=self.native_editor.take().is_some_and(|watch|watch.seen);
        self.st.ctrl_esc_gate.finished(seen,native_start_foreground_proof());
        self.sync_discrete_shortcuts();
        self.dirty|=topic::VIEW;
        self.cancel(Tick::NativeStartEditor);
        self.poll_pin_snapshot(true, false);
    }

    fn watch_native_start_editor(&mut self) {
        let Some(watch) = &mut self.native_editor else { return };
        let foreground = native_start_foreground();
        let first = foreground && !watch.seen;
        let done = native_editor_finished(&mut watch.seen, watch.started.elapsed(), foreground);
        // Only close our own Settings after observing the native Start host.
        // Never steal foreground back from Windows or send another shortcut.
        if first && matches!(self.panel(), Some(What::Settings(_))) { self.close(false); }
        if done { self.finish_native_start_editor(); }
        else { self.after(Tick::NativeStartEditor, 250); }
    }
    fn reconcile_start_history(&mut self) {
        if let Some(updated) = self.st.reconciled_start_config() {
            // This is durable local preference data, written atomically by the
            // same Config save path as an explicit Pin or Unpin.
            self.set(|c| *c = updated);
        }
    }
    fn poll_pin_snapshot(&mut self, force_start: bool, force_taskband: bool) {
        use smooth_core::pins::ReadStatus;
        if self.run.hands_off { return; }
        let demand = self.pin_demand();
        // Do not even stat the native Start files when unused, or while a
        // request is already running. Explicit refresh remains independent.
        let stamp = demand.start_stamp(self.start_pending, force_start, self.start_force_queued)
            .then(os::apps::start_pin_stamp);
        let changed = stamp.as_ref().is_some_and(|stamp| self.start_stamp != *stamp);
        let retry = self.st.native_start_status != ReadStatus::Read
            && self.start_read_at.is_none_or(|t| t.elapsed().as_secs() >= 15);
        let due = demand.start() && (
            self.start_read_at.is_none_or(|t| t.elapsed().as_secs() >= 45) || changed || retry);
        if let Some(forced) = demand.start_refresh(self.start_pending, &mut self.start_force_queued, force_start, due) {
            self.start_stamp = stamp.unwrap_or_else(os::apps::start_pin_stamp);
            self.start_read_at = Some(Instant::now());
            if forced || self.st.native_start_status == ReadStatus::Unread {
                self.st.native_start_status = ReadStatus::Reading;
            }
            self.start_pending = true;
            jobs::refresh_start_snapshot(&self.link);
        }

        // Taskband can be slow. In the default custom-dock mode there is no
        // need to deserialize and resolve its shell items every few seconds.
        let age = self.pins_at.map(|t| t.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
        if let Some(forced) = pin_refresh_request(self.pins_pending, &mut self.pins_force_queued,
            force_taskband, demand.taskband_due(age)) {
            if forced || self.st.native_pin_status == ReadStatus::Unread {
                self.st.native_pin_status = ReadStatus::Reading;
                self.dirty |= topic::APPS | topic::VIEW;
            }
            self.pins_at = Some(Instant::now());
            self.pins_pending = true;
            jobs::refresh_pin_snapshot(&self.link);
        }
        if force_start || force_taskband { self.dirty |= topic::VIEW; }
    }

    pub fn refresh_apps(&mut self) {
        if self.apps_inflight.is_none() && self.apps_at.is_none_or(|t| t.elapsed().as_secs() > 90) {
            self.apps_at = Some(Instant::now());
            self.apps_generation = self.apps_generation.wrapping_add(1);
            self.apps_inflight = Some(self.apps_generation);
            jobs::apps(&self.link, self.apps_generation);
        }
    }
    /// Look at the apps again in `ms`, and twice more: Windows takes some seconds to put a new shortcut into its own
    /// list, or to drop one, and does not say when it has.
    fn apps_changed(&mut self, ms: u64) {
        // A newer invalidated generation cannot authorize pin repair yet.
        self.st.catalog_partial=true;
        self.st.catalog_native_partial=true;
        self.apps_at = None;
        self.apps_generation = self.apps_generation.wrapping_add(1);
        self.apps_again = vec![10_000, 4000];
        self.later(Tick::Apps, ms);
    }

    /// Exchange pins that cannot be started for the apps they stand for.
    fn mend_pins(&mut self) {
        let st = &mut self.st;
        // The pre-existing manual layout repair is only for fully custom mode. Native
        // following must not rewrite either saved fallback as a side effect of a read.
        if st.catalog_partial || st.cfg.bar.native_start_pins || st.cfg.bar.native_taskbar_pins { return; }
        let apps: Vec<(&str, &str)> = st.apps.iter().map(|a| (a.id.as_str(), a.target.as_str())).collect();
        let mend = |v: &[String]| smooth_core::tasks::mend(v, &st.shortcuts, &apps);
        let (bar, start) = (st.cfg.bar.pins.as_deref().map(mend), st.cfg.bar.start_pins.as_deref().map(mend));
        let mut folders = st.cfg.bar.folders.clone();
        for v in folders.values_mut() { *v = mend(v); }
        self.set(|c| (c.bar.pins, c.bar.start_pins, c.bar.folders) = (bar, start, folders));
    }

    /// A switcher action validates against an actual current enumeration without
    /// running the unrelated window-arrival/focus bookkeeping in windows().
    pub(crate) fn refresh_switch_targets_only(&mut self) {
        if !self.switch_session.active() { return; }
        let list = self.lister.list();
        let local=self.switch_session.restricted_monitor();
        let live = list.iter().filter(|w|local.is_none_or(|m|w.monitor==m&&wins::on_monitor(w.hwnd,m))).filter_map(|w| {
            let pid = wins::pid(util::hwnd(w.hwnd));
            (pid != 0).then_some(crate::switch_session::Target { hwnd: w.hwnd, pid })
        });
        if self.switch_session.retain_live(live,&mut self.st.switch,&mut self.st.switch_selected) { self.dirty |= topic::VIEW; }
    }

    /// Read the list of windows and match them with apps.
    pub fn windows(&mut self) {
        let list = self.lister.list();
        let st = &mut self.st;
        // The catalogue retains last-known native owner evidence on a
        // failed refresh and uses fresh targets after complete native reads.
        // Missing Steam libraries never dissolve ordinary Win32 grouping.
        let apps:Vec<(&str,&str)>=st.apps.iter().map(|a|(a.id.as_str(),a.target.as_str())).collect();
        let owner: HashMap<_, _> = list.iter().map(|w| (w.hwnd, task_window_owner(st, w, &apps))).collect();
        let pairs: Vec<(isize, String)> = list.iter().map(|w| (w.hwnd, owner[&w.hwnd].clone())).collect();
        let pins = st.effective_pins();
        if self.pins_were != pins {
            // The taskbar's pins arrive after the first look at the windows, and again with better ids. An arrangement
            // of one's own is in the settings.
            smooth_core::tasks::pins_first(&mut st.order, &pins);
            self.pins_were.clone_from(&pins);
        }
        let unpinned = st.active_dock_unpins();
        let tasks = smooth_core::tasks::arrange(&mut st.order, &pins, &pairs, &unpinned);
        for id in owner.values() {
            if id.contains(":\\") && !st.apps.iter().any(|a| a.id == *id) && !st.names.contains_key(id) {
                st.names.insert(id.clone(), util::file_stem(id));
                jobs::describe(&self.link, id.clone());
            }
        }
        if tasks != st.tasks || list != st.wins {
            self.dirty |= topic::APPS;
        }
        st.attention.retain(|h| owner.contains_key(h));
        let mut counted = false;
        if !st.apps.is_empty() {
            for (h, id) in &owner {
                if !st.owner.contains_key(h) && st.app(id).is_some() {
                    let n = st.opens.entry(id.clone()).or_default();
                    *n = n.saturating_add(1);
                    counted = true;
                }
            }
        }
        (st.wins, st.owner, st.tasks) = (list, owner, tasks);
        if self.switch_session.active() {
            let local=self.switch_session.restricted_monitor();
            let live = st.wins.iter().filter(|w|local.is_none_or(|m|w.monitor==m&&wins::on_monitor(w.hwnd,m))).filter_map(|w| {
                // A Store app's listed pid can belong to its hosted content;
                // compare the actual HWND owner PID in both snapshots.
                let pid = wins::pid(util::hwnd(w.hwnd));
                (pid != 0).then_some(crate::switch_session::Target { hwnd: w.hwnd, pid })
            });
            if self.switch_session.retain_live(live, &mut st.switch, &mut st.switch_selected) { self.dirty |= topic::VIEW; }
        }
        if counted {
            self.unsaved.opens = true;
            self.after(Tick::Save, 1500);
        }
        self.activated();
        self.reconcile_hover_previews(false);
        if let Some(p) = &self.passing {
            if let Some(h) = self.st.wins.iter().find(|w| !w.minimized && !p.known.contains(&w.hwnd)).map(|w| w.hwnd) {
                self.pass_to(h);
            }
        }
    }

    /// Observe external move/size only with auto-hide enabled.
    /// WinEvents are only a wake; always sample the actual current native
    /// GUI loop. A cheap short check while proved protects against a missed
    /// move-end event without another window list or permanent polling.
    fn native_move_enabled(&self)->bool{
        self.visible&&!self.run.hands_off&&self.st.cfg.bar.hide!=Hide::Never
    }
    pub(crate) fn observe_native_move_size(&mut self)->bool{
        let enabled=self.native_move_enabled();
        let on=enabled&&wins::external_move_size();
        let changed=std::mem::replace(&mut self.native_move_size,on)!=on;
        if on||!enabled{
            self.move_size_probes=0;self.cancel(Tick::MoveSizeProbe);
        }
        if on{
            self.cancel(Tick::Reveal);
            self.revealed=None;
            if !self.waiting(Tick::MoveSizeCheck){self.after(Tick::MoveSizeCheck,200);}
        }else{self.cancel(Tick::MoveSizeCheck);}
        changed
    }
    pub(crate) fn native_move_size(&self)->bool{self.native_move_size}
    /// Step aside on screens where something covers everything; let go of the keys during games.
    pub fn look_around(&mut self) {
        self.observe_native_move_size();
        let front = wins::foreground();
        // A medium hook can receive no events at all in a high-integrity app. Do not wait for
        // a failed SendInput that never happens. Ask once, only while an actually elevated app
        // is in front, never on ordinary login; consent still belongs to UAC.
        self.observe_elevated_foreground(front, None);
        let stack = wins::desktop_stack();
        let mut covered: Vec<isize> = vec![];
        self.reached.clear();
        for s in &self.screens {
            let reaches = |w: &wins::Win| !w.minimized && stack.rank(w.hwnd).is_some() && wins::reaches(w.hwnd, s.m.id, s.area(&self.st));
            if self.st.cfg.bar.hide == Hide::Covered && self.st.wins.iter().any(reaches) {
                self.reached.push(s.m.id);
            }
            // Win+D may place the desktop over an elevated game without minimizing it.
            // Keep the game's task icon, but only exposed windows may hide a bar.
            let top = self.st.wins.iter().filter(|w| w.monitor == s.m.id && !w.minimized)
                .filter_map(|w| stack.rank(w.hwnd).map(|rank| (rank, w.hwnd)))
                .min_by_key(|(rank, _)| *rank).map(|(_, h)| h);
            let full = [Some(front), top].into_iter().flatten()
                .any(|h| stack.rank(h).is_some() && wins::fullscreen(h) == Some(s.m.id));
            if full != self.covered.contains(&s.m.id) {
                os::shell_trace::note("desktop.coverage", [s.m.id as i64, full as i64, front as i64,
                    top.unwrap_or_default() as i64, stack.desktop_rank().map_or(-1, |r| r as i64)]);
            }
            if full { covered.push(s.m.id); }
        }
        let game = self.st.cfg.games.step_aside && !covered.is_empty() && {
            let exe = self.st.wins.iter().find(|w| w.hwnd == front).map(|w| w.exe.to_lowercase()).unwrap_or_default();
            (wins::fullscreen(front).is_some() && (exe.contains("\\steamapps\\common\\")
                || self.st.cfg.games.exes.iter().any(|e| exe.ends_with(&e.to_lowercase()))
                || wins::listed_game(&exe))) || wins::game_running()
        };
        if game != self.game {
            self.game = game;
            // A late fullscreen report must not dismiss a panel opened by a shortcut.
            if game && self.soft && self.shown.panel.as_ref().is_some_and(|p| covered.contains(&p.monitor)) {
                self.close(false);
            }
            self.take_keys();
            self.dirty |= topic::CLOCK;
        }
        if let Some(m) = self.revealed {
            // Shown by the pointer at the edge; hidden again once the pointer is elsewhere.
            let near = !covered.contains(&m) && self.screens.iter().any(|s| s.m.id == m && self.near(s));
            let busy = self.shown.panel.is_some() || self.shown.menu.is_some() || !matches!(self.grab, crate::input::Grab::None);
            if !near && !busy {
                self.revealed = None;
            } else {
                self.after(Tick::Look, 400);
            }
        }
        if !covered.is_empty() && self.st.cfg.general.replace_taskbar && !self.run.trial {
            self.after(Tick::Cover, 0);
        }
        self.covered = covered;
        self.sync_volume_feedback();
        self.sync_notification_demand();
        self.aside();
        self.sync_power_scope(false);
        // If visibility reconciliation restored the exact pane, render once
        // to acquire a fresh lease. This uses the existing coverage check,
        // not another timer or a background power poll.
        if self.power_scope.needs_grant(self.power_target()){self.dirty|=topic::POWER;}
        if !self.to.media_refresh.active() && self.media_refresh_target().is_some(){self.dirty|=topic::MEDIA;}
    }
    /// Show as much of the bar on each screen as is wanted there.
    pub fn aside(&mut self) {
        let handoff = self.focus_request.as_ref().and_then(|r| r.focused_holder(wins::foreground()));
        let tray_hold=self.tray_handoff_input();
        for n in 0..self.screens.len() {
            let id = self.screens[n].m.id;
            let full = self.covered.contains(&id);
            let holding=handoff==Some(self.screens[n].input)||tray_hold==Some(self.screens[n].input);
            let restored_edge=self.screens[n].yield_native_edge(&self.st,self.native_move_size&&!holding);
            let reclaimed = self.screens[n].keep_off(&self.st, full)||restored_edge;
            let was = self.screens[n].side;
            let s = &self.screens[n];
            let away = full || self.st.cfg.bar.hide == Hide::Always || self.reached.contains(&id);
            // It does not leave from under the pointer, except for something that is full screen.
            if away && !full && !self.native_move_size && s.side == Side::Here && self.revealed.is_none() && self.near(s) {
                self.revealed = Some(id);
                self.after(Tick::Look, 400);
            }
            let s = &self.screens[n];
            let panel = self.shown.panel.as_ref().filter(|p| p.monitor == id).map(|p| in_the_middle(&p.what));
            let cargo = self.shown.cargo.as_ref().is_some_and(|c| s.concerns(c)) || self.taking.as_ref().is_some_and(|t| s.touches(t.size, t.at));
            let menu = self.shown.menu.as_ref().is_some_and(|p| p.monitor == id);
            // A screenshot preview can float above the pill while the other islands stay hidden.
            let shot = panel.is_some() && self.panel() == Some(&What::Shot);
            // Nor does the pill, while it is pointed at.
            let pill_here=self.st.bar_shows(id,Island::Pill);
            let pointed = pill_here && s.side == Side::Pill && matches!(self.hover, Some((w, Slot::Bar(Island::Pill), _)) if w == s.input);
            let side = Side::of(Scene {
                away,
                revealed: !full && !self.native_move_size && self.revealed == Some(id),
                used: panel == Some(false) && !shot || panel.is_none() && menu,
                middle: panel == Some(true) || cargo || self.shown.picker.as_ref().is_some_and(|p| p.monitor == id),
                news: shot || pill_here && (pointed || self.news(full)),
            });
            if s.side != side {
                if self.battery_edit_panel()&&self.shown.panel.as_ref().is_some_and(|p|p.monitor==id){self.retire_battery_edits();}
                let from = self.along(&self.screens[n]);
                self.screens[n].step_aside(&self.st, self.motion, side, from);
                self.dirty |= topic::CLOCK;
            }
            // Closing Start must not hide the HWND that is lending focus to a launch or an
            // asynchronous restore. It stays input-empty on the covered monitor; no dock appears.
            self.screens[n].vanish(game_input_hidden(self.game, full, panel.is_some() || holding, menu, cargo));
            if self.visible {
                self.screens[n].reconcile_visibility();
                // The old fullscreen classification may have suppressed the
                // preceding shell activation's raise. Auto-hide can leave
                // the scene Gone, so rearm only this newly unblocked edge.
                let input = self.screens[n].input;
                // Pending left/double-click observations never reserve an
                // edge. Probe only a real reclaimed Gone edge, with the
                // pre-existing right-click handoff still protected.
                let native_menu = self.tray_menu.as_ref().is_some_and(|menu| menu.input == input)
                    || (reclaimed && was == Side::Gone && self.screens[n].side == Side::Gone
                        && self.tray_popup_input() == Some(input));
                self.screens[n].rearm_hidden_edge(reclaimed, was, native_menu);
            }
            if pointed {
                self.after(Tick::Look, 400);
            }
        }
        if self.st.cfg.general.layout_language_hint&&!self.layout_hint_allowed(self.keyboard_layout_visible()){self.clear_layout_hint();}
        self.sync_media_refresh(false);
    }
    /// Has the pill something to say that is worth coming out for? Over a video only the volume is.
    fn news(&self, full: bool) -> bool {
        let (st, now) = (&self.st, Instant::now());
        let secs = Duration::from_secs(st.cfg.alerts.seconds as u64);
        // A code is offered for longer than anyone wants the pill in the way.
        let code = st.code.as_ref().is_some_and(|c| c.until > now && (c.copied || c.until - now + secs > CODE));
        let shot = st.shot.is_some_and(|s| s.until > now);
        st.volume_until.is_some_and(|t| t > now) || !full && (shot || st.toast.as_ref().is_some_and(|t| t.until > now) || code)
    }
    /// Where the pointer is on the desktop. Automatic checks only pretend to have one.
    pub fn pointer(&self) -> (i32, i32) {
        if self.run.hands_off {
            self.last
        } else if let Some(point)=self.touch.action_point {
            point
        } else {
            util::cursor()
        }
    }
    /// How far the pointer is from the edge the bar is at, if it is on that screen.
    pub fn depth(&self, s: &Overlay) -> Option<i32> {
        let (x, y) = self.pointer();
        let side=crate::layout::side(&self.st,s.m.id);
        (util::monitor_at(x, y) == s.m.id).then_some(if side.vertical(){if side.far(){s.m.x+s.m.w-x}else{x-s.m.x}}else if self.st.cfg.bar.edge == Edge::Bottom { s.m.y + s.m.h - y } else { y - s.m.y })
    }
    /// Where along the bar the pointer is, if it is on that screen.
    fn along(&self, s: &Overlay) -> Option<f32> {
        let (x, y) = self.pointer();
        (util::monitor_at(x, y) == s.m.id).then(|| {
            crate::layout::side(&self.st,s.m.id).along(s.point(x-s.m.x,y-s.m.y))
        })
    }
    pub fn at_edge(&self, s: &Overlay) -> bool {
        self.depth(s).is_some_and(|d| (d as f32) <= (6.0 * s.scale).max(4.0))
    }
    fn near(&self, s: &Overlay) -> bool {
        let side=crate::layout::side(&self.st,s.m.id);
        let band=if side.vertical(){crate::layout::depth(&self.st,s.ctx)}else{0.0};
        self.depth(s).is_some_and(|d|side.reveal_near(d,band,s.scale))
    }

    fn power(&mut self) {
        let was=self.st.pause_wave_for_saver();
        // Exactly the previous power read at the existing startup/clock/
        // Power event cadence, including desktops with no public battery.
        let sample=power::power_sample();
        if sample.battery!=self.st.battery{
            self.st.battery=sample.battery;
            self.dirty|=topic::POWER;
        }
        if self.st.cfg.general.quick_power_saver_status && self.st.power_saver != sample.saver {
            self.dirty |= topic::POWER;
        }
        self.st.power_saver=sample.saver;
        self.saver_wave_changed(was);
    }
    /// Revoke only the decorative level-feed generation. Do not change
    /// media sessions, actual sound/volume, playback, timers, notifications,
    /// glass, transition timing or other provider demand. On resume the
    /// existing composed-visible-wave check remains the sole start authority.
    fn saver_wave_changed(&mut self,was:bool){
        let now=self.st.pause_wave_for_saver();
        if was==now{return;}
        if now{
            self.cancel(Tick::WaveIdle);
            let stopped=self.level_feed.transition(false).is_some();
            if stopped{audio::stop_listening();}
            let idle=[0.0;audio::BANDS];
            if stopped||self.st.levels!=idle{
                self.st.levels=idle;
                for screen in &self.screens{screen.levels(&idle,Duration::ZERO);}
            }
        }
        self.dirty|=topic::PILL;
        if matches!(self.panel(),Some(What::Settings(_))){self.dirty|=topic::VIEW;}
    }
    /// Give the time since the last look to the app that was in front, unless nobody was there.
    fn screen_time(&mut self) {
        let now = util::now();
        let secs = now - self.used.1;
        self.used.1 = now;
        if self.visible && (1..=300).contains(&secs) && util::idle_seconds() < 180 && !self.used.0.is_empty() {
            let id = self.used.0.clone();
            self.st.screen.add(self.st.today(), &id, secs);
            self.unsaved.screen = true;
            self.after(Tick::Save, 60_000);
            self.dirty |= topic::SCREEN;
        }
    }

    // Panels.

    /// Only actual visible composed media consumers may start the configured
    /// background player probe. Existing event-only GSMTC behavior remains.
    fn spotify_display_current(&self)->bool{
        self.visible&&!self.waiting(Tick::Display)&&win::display_inputs_current()&&!self.st.display_profiles.pending()
    }
    fn spotify_transition_live(&self)->bool{
        self.spotify_transition.is_some_and(|t|t.display_epoch==win::display_epoch()&&t.spotify_only==self.st.cfg.bar.spotify_only&&self.spotify_display_current()
            &&self.screens.iter().any(|s|s.m.id==t.monitor&&s.input==t.input&&s.show==t.show&&s.profile_inputs_ready()
                &&unsafe{IsWindowVisible(util::hwnd(s.show)).as_bool()&&!IsIconic(util::hwnd(s.show)).as_bool()
                    &&IsWindowVisible(util::hwnd(s.input)).as_bool()&&!IsIconic(util::hwnd(s.input)).as_bool()}))
    }
    fn spotify_music_composed(&self)->bool{
        self.spotify_display_current()&&self.shown.panel.as_ref().filter(|p|p.what==What::Music)
            .and_then(|p|self.screen(p.monitor)).is_some_and(|s|s.side!=Side::Gone&&s.profile_inputs_ready()
                &&s.surface(Slot::Pop).is_some_and(|p|p.what==What::Music)
                &&unsafe{IsWindowVisible(util::hwnd(s.show)).as_bool()&&!IsIconic(util::hwnd(s.show)).as_bool()
                    &&IsWindowVisible(util::hwnd(s.input)).as_bool()&&!IsIconic(util::hwnd(s.input)).as_bool()})
    }
    pub(crate) fn spotify_controls_current(&mut self)->bool{
        self.sync_media_refresh(false);
        self.spotify_visible&&self.spotify_transition.is_none()&&self.spotify_music_composed()
    }
    fn sync_spotify_demand(&mut self,visible_consumer:bool,composed:bool){
        if self.st.external_media()||self.run.hands_off||self.run.trial||self.quit||!self.spotify_display_current(){
            self.revoke_spotify_demand();return;
        }
        // Opening from an actually composed pill can replace its old
        // surface before the new Music pop has been attached in this very
        // paint transaction. Retain the warm measured proof only until
        // this composition resolves; do not start a background tick here.
        if !composed&&self.spotify_transition.is_some()&&!self.spotify_transition_live(){self.revoke_spotify_demand();return;}
        if !visible_consumer{
            if !composed&&self.spotify_transition_live()&&self.panel()==Some(&What::Music){return;}
            self.revoke_spotify_demand();return;
        }
        let transitioned=composed&&self.spotify_transition.take().is_some();
        if composed&&(!self.spotify_visible||transitioned){
            self.spotify_visible=true;
            self.prime_spotify();
            if !self.waiting(Tick::Spotify){self.after(Tick::Spotify,0);}
        }
        if composed&&self.spotify_visible&&self.spotify_music_composed()&&self.spotify_initial_queue.is_some(){
            // A cold opening with an already-visible pill also primes only
            // now. If the account changed, prime rotates the pending view.
            self.prime_spotify();
            if self.spotify_initial_queue==Some(crate::spotify::view_epoch()){
                // Exactly one initial library request only after the actual
                // new Music pop is composed; fast replies are not discarded.
                self.spotify_initial_queue=None;
                self.spotify_library.mark_library(Instant::now());
                crate::spotify::request(&self.link,crate::spotify::Command::Queue);
                self.later(Tick::Spotify,crate::spotify::PLAYER_MS);
            }
        }
    }
    fn revoke_spotify_demand(&mut self){
        self.spotify_transition=None;
        if std::mem::take(&mut self.spotify_visible){self.reset_spotify_control();}
        self.cancel(Tick::Spotify);
    }
    fn prime_spotify(&mut self){
        if !self.spotify_visible||self.st.external_media()||self.run.hands_off||self.run.trial{return;}
        let pending=crate::spotify_web::login_pending();let auth=crate::spotify_web::connection();
        if self.st.spotify.auth!=auth||pending&&(self.st.spotify.control_view!=0||self.st.spotify.provider.is_some()){
            self.reset_spotify_control();self.st.spotify=Default::default();self.st.spotify.auth=auth;
        }
        if pending{return;}
        self.sync_spotify_control();
    }
    /// A physical panel change always invalidates old library commands and
    /// volume activation keys. Warm player proof may survive only with the
    /// exact current, continuously visible source and actual recent reading.
    pub(crate) fn cancel_native_seek(&mut self){
        if self.st.seek_preview.take().is_some(){self.dirty|=topic::MEDIA;}
        if matches!(&self.grab,crate::input::Grab::Slide(Slide::Seek(_),..)){
            self.grab=crate::input::Grab::None;
            let captured=util::id(unsafe{windows::Win32::UI::Input::KeyboardAndMouse::GetCapture()});
            if self.screens.iter().any(|s|s.input==captured){win::capture(None);}
            self.dirty|=topic::MEDIA;
        }
    }
    fn transition_spotify_view(&mut self,opening_music:bool){
        self.cancel_native_seek();
        self.st.spotify_pending=None;self.st.spotify_action_note=None;
        let now=Instant::now();let auth=crate::spotify_web::connection();
        let target=self.media_refresh_target();
        let eligible=self.spotify_visible&&target.is_some()&&!self.st.external_media()
            &&!crate::spotify_web::login_pending()&&auth==self.st.spotify.auth
            &&self.st.spotify.control_view==crate::spotify::view_epoch()&&crate::spotify::current_volume_proof(&self.st.spotify);
        let web=eligible&&self.st.spotify.fresh_player(now)&&self.st.spotify.provider.is_some_and(|p|p.web&&p.view==crate::spotify::view_epoch());
        if !web{
            self.reset_spotify_control();
            let mut old=std::mem::take(&mut self.st.spotify);
            self.st.spotify.auth=auth;self.st.spotify.web=auth.is_some();
            if !crate::spotify_web::login_pending(){self.st.spotify.take_library(&mut old);}
            return;
        }
        let source=self.st.spotify_control().map(|(s,_)|s.clone());
        self.spotify_transition=if opening_music{target}else{None};
        self.cancel_spotify_volume_drag();
        let (view,next)=crate::spotify::rotate_view(source.as_ref());
        self.st.spotify_volume.retain_source(None);
        let mut old=std::mem::take(&mut self.st.spotify);
        self.st.spotify.auth=auth;self.st.spotify.web=auth.is_some();
        self.st.spotify.take_library(&mut old);
        self.st.spotify.apply_player(old);
        if let Some(p)=&mut self.st.spotify.provider{p.view=view;}
        self.st.spotify.control_view=view;
        if let (Some(new),Some((source,_)))=(next,&mut self.st.spotify.volume){
            *source=new;
        }else{
            self.st.spotify.volume=None;self.st.spotify.volume_observed_at=None;
        }
        self.sync_spotify_control();self.dirty|=topic::MEDIA;
    }
    /// Revoke both provider and window-generation leases before any queued
    /// interaction can reach the worker.
    pub(crate) fn reset_spotify_control(&mut self){
        self.spotify_library.reset();
        self.cancel_spotify_volume_drag();self.cancel_native_seek();self.spotify_transition=None;
        self.st.spotify_pending=None;self.st.spotify_action_note=None;
        crate::spotify::reset_view();
        if self.spotify_initial_queue.is_some(){
            self.spotify_initial_queue=(self.panel()==Some(&What::Music)).then(crate::spotify::view_epoch);
        }
        self.cancel(Tick::SpotifyVolumeExpiry);
        self.st.spotify.volume=None;self.st.spotify.read_only_volume=None;
        self.st.spotify.read_only_volume_at=None;self.st.spotify.volume_report_stale=false;self.st.spotify.provider=None;
        self.st.spotify.connect=None;self.st.spotify.native_target=None;self.st.spotify.transient_player=false;
        self.st.spotify.player_observed_at=None;self.st.spotify.player_progress_stamp=None;self.st.spotify.volume_observed_at=None;
        self.cancel(Tick::MusicProgress);
        self.st.spotify.volume_failure_serial=0;self.st.spotify.control_view=0;
        self.st.spotify_volume.retain_source(None);
        self.dirty|=topic::MEDIA;
    }
    fn sync_spotify_control(&mut self){
        use crate::spotify_volume::{Mode,Source};
        if !self.spotify_visible||self.st.external_media()||self.run.hands_off||self.run.trial{return;}
        self.cancel(Tick::SpotifyVolumeExpiry);
        let now=Instant::now();
        let q=&self.st.spotify;
        if let Some(deadline)=[q.volume_deadline(),q.player_observed_at.map(|t|t+Duration::from_secs(20)),
            q.read_only_volume_at.map(|t|t+Duration::from_secs(20))].into_iter().flatten().filter(|t|*t>now).min(){
            self.at(Tick::SpotifyVolumeExpiry,deadline);
        }
        let st=&mut self.st;
        st.spotify.control_view=crate::spotify::view_epoch();
        let selected=st.spotify.web_action_ready(now)
            &&st.spotify.provider.is_some_and(|p|p.web&&p.view==st.spotify.control_view)
            &&st.spotify.volume_deadline().is_some_and(|t|t>now)
            &&crate::spotify::current_volume_proof(&st.spotify)
            &&st.spotify.connect_selected(st.track.is_some()).is_some_and(|d|
                matches!(&st.spotify.volume,Some((Source::Web(id,_),_)) if id==&d.id)
                &&st.spotify.auth.is_some_and(|auth|!crate::spotify::web_volume_denied(auth,&d.id)));
        if let Some((Source::Web(_,epoch),_))=st.spotify.volume.as_mut().filter(|_|selected){
            *epoch=crate::spotify::control_mode(Mode::Web,*epoch==0);
        }else{crate::spotify::control_mode(Mode::Off,false);}
        let source=st.spotify_control().map(|(s,_)|s.clone());
        st.spotify_volume.retain_source(source.as_ref());
    }
    pub(crate) fn clipboard_preview_visible(&self) -> bool {
        self.visible && self.panel() == Some(&What::Clips)
    }
    fn reset_weather_detail(&mut self) {
        if self.panel() == Some(&What::Weather) || self.st.weather_detail.selected().is_some()||self.st.weather_detail.expanded() {
            self.st.weather_detail.refresh(None);
            self.dirty |= topic::WEATHER;
        }
    }
    pub(crate) fn weather_detail_visible(&self) -> bool { self.visible && !self.quit }
    pub fn panel(&self) -> Option<&What> {
        self.shown.panel.as_ref().map(|p| &p.what)
    }
    /// The screen to open something on when nobody said which.
    pub fn here(&self) -> isize {
        let (x, y) = util::cursor();
        let m = util::monitor_at(x, y);
        if self.screens.iter().any(|s| s.m.id == m) {
            m
        } else {
            self.st.monitor
        }
    }
    /// Helper-originated menus use the monitor proved at physical capture;
    /// never read a newer pointer location to reroute that action.
    pub(crate) fn shortcut_monitor(&self) -> isize {
        self.elevated_dispatch.map_or_else(||self.here(), |(_,monitor)|monitor)
    }
    pub fn screen(&self, id: isize) -> Option<&Overlay> {
        self.screens.iter().find(|s| s.m.id == id)
    }

    /// Open from a global keyboard shortcut or an explicit request to show the app.
    pub fn open(&mut self, what: What, monitor: Option<isize>, from: Option<Rect>) {
        self.open_with_keyboard(what, monitor, from, true);
    }
    /// Hand a keyboard panel to the pointer's other monitor. Closing the
    /// old scene must not return focus to, or forget, the external window
    /// that lent it. Opening reuses the normal explicit focus/broker path.
    pub(crate) fn move_shortcut_panel(&mut self, what: What, monitor: isize) {
        let before = self.before;
        self.close(false);
        self.before = before;
        self.open(what, Some(monitor), None);
    }
    /// A pointer-only popup stays a non-activating window. A typed field can claim the
    /// keyboard later; this avoids wallpaper engines seeing our monitor-sized input HWND as
    /// a foreground fullscreen application just because a volume slider or a menu opened.
    pub fn open_with_keyboard(&mut self, what: What, monitor: Option<isize>, from: Option<Rect>, keyboard: bool) {
        if self.panel()==Some(&What::Home){self.st.retire_timer_actions();}
        self.reset_weather_detail();
        self.retire_clip_ocr();
        self.st.clip_qr = None;
        if self.panel()==Some(&What::Notebook){self.book_save();}
        self.retire_battery_edits();
        self.cancel_pending_tray_toggle();
        self.cancel_tray_loan();
        if matches!(what,What::Settings(_)) || matches!(self.panel(),Some(What::Settings(_))) {
            self.st.disk_choice.retire();
            self.st.retire_gpu_select();
            self.st.display_profiles.retire_edits();
            self.st.retire_panel_merge();self.st.retire_workspace_suggestion_edits();
        }
        // A user opening something else supersedes a pending transient
        // display handover; never resurrect Settings over their new panel.
        self.abandon_settings_resume();
        if what != What::Switcher { self.cancel_switch_for_action(); }
        if !self.run.hands_off && matches!(what, What::Start | What::Home) {
            smooth_core::i18n::set_typed(&util::typed_languages());
        }
        self.clear_menu();
        self.cancel(Tick::Unhover);
        // A screen that has just lost its bar cannot show anything.
        let monitor = monitor.filter(|m| self.screen(*m).is_some()).unwrap_or_else(|| match &self.shown.panel {
            Some(p) => p.monitor,
            None => self.here(),
        });
        let island = match &what {
            What::Widget(i) => *i,
            What::Notebook | What::Calendar | What::Weather | What::Quick(_) => Island::Status,
            What::Clips => Island::Clipboard,
            What::Start if self.st.cfg.bar.floating_panels => Island::Apps,
            What::AppVolume(..) | What::Windows(_) => Island::Apps,
            _ => Island::Pill,
        };
        let from = from.or_else(|| {
            let s = self.screen(monitor)?;
            let visible_island=|i|self.st.bar_shows(monitor,i).then(||s.island(i)).flatten();
            let fallback=||visible_island(Island::Apps).or_else(||visible_island(Island::Status))
                .unwrap_or(rect(s.ctx.w/2.0,if self.st.cfg.bar.edge==Edge::Bottom{s.ctx.h}else{0.0},0.0,0.0));
            if !self.st.cfg.bar.floating_panels || crate::overlay::panel_owner(&what).is_none() {
                return visible_island(island).or_else(|| visible_island(Island::Pill)).or_else(||Some(fallback()));
            }
            // Keyboard shortcuts and deeper Quick settings pages use the same button as a click.
            let target = if matches!(what, What::Quick(_)) { &What::Quick(Quick::Main) } else { &what };
            let visible_bar=|i|self.st.bar_shows(monitor,i).then(||s.surface(Slot::Bar(i))).flatten();
            let Some(bar)=visible_bar(island).or_else(||visible_bar(Island::Pill)) else {return Some(fallback());};
            let button = bar.page.out.spots.iter().find(|b| matches!(&b.act, Act::Toggle(w) if w == target));
            Some(button.map_or(bar.rect, |b| b.r.offset(bar.rect.x, bar.rect.y)))
        });
        if self.panel() == Some(&What::Start) && (what != What::Start || self.st.monitor != monitor) {
            self.cancel_file_search();
            if self.st.cfg.general.hibernate_menu{
                self.retire_hibernate_offers();
                if what==What::Start{
                    self.refresh_hibernate_scope(smooth_core::hibernate::Scope::Search,true,monitor);
                    self.refresh_hibernate_search_results();
                }
            }
        }
        let fresh = self.panel() != Some(&what);
        if fresh || self.shown.panel.as_ref().is_some_and(|p| p.monitor != monitor) {
            if what==What::Quick(Quick::Main)||self.panel()==Some(&What::Quick(Quick::Main)){self.retire_brightness_group_view();}
            self.st.settings_file.retire_view();
            self.retire_rollback_preview();
        }
        if self.shown.panel.as_ref().is_some_and(|p|p.what==What::Quick(Quick::Sound)&&
            (what!=p.what||p.monitor!=monitor)){self.st.retire_sound_controls();}
        if what!=What::Music{self.spotify_initial_queue=None;}
        if fresh && (what==What::Music || self.panel()==Some(&What::Music)){self.transition_spotify_view(what==What::Music);}
        else if self.shown.panel.as_ref().is_some_and(|p| p.what == What::Music && p.monitor != monitor) {
            // Moving the same player between monitors retires the old grip.
            self.cancel_spotify_volume_drag();
        }
        if fresh {
            self.st.settings_choice = None;
        }
        let was = std::mem::take(&mut self.soft);
        if (fresh||was||self.shown.panel.as_ref().is_some_and(|p|p.monitor!=monitor))
            &&(matches!(what,What::Home|What::Calendar)||matches!(self.panel(),Some(What::Home|What::Calendar))) {
            self.st.retire_agenda_edits();
        }
        if matches!(what,What::Home|What::Music) || matches!(self.panel(),Some(What::Home|What::Music)){
            self.clear_media_refresh();
        }
        self.shown.panel = Some(Panel { what: what.clone(), monitor, from: from.unwrap_or(rect(0.0, 0.0, 0.0, 0.0)) });
        self.sync_power_scope(false);
        self.sync_stats_scope(false);
        self.sync_notification_demand();
        self.passing = None;
        self.focus_request = None;
        self.cancel(Tick::FocusRequest);
        self.shown.tip = None;
        self.st.monitor = monitor;
        self.focus = None;
        self.set_field(None);
        if fresh || was {
            self.prepare(&what);
        }
        self.dirty |= topic::VIEW;
        self.remember_foreground();
        // An explicit open must take foreground before a game can release its
        // mouse lock. The fullscreen watcher may not have run yet. Never do this on hover.
        let captured=!self.run.hands_off && !self.run.trial && (self.elevated_dispatch.is_some()
            || self.covered.contains(&monitor) || wins::fullscreen(wins::foreground()).is_some()
            || win::hidden_pointer().is_some());
        if takes_keyboard(&what, keyboard) || captured {
            if let Some(h) = self.screen(monitor).map(|s| s.input) {
                self.take_keyboard(h);
            }
        } else {
            self.return_keyboard();
        }
        if captured { self.update_game_pointer(); }
        self.watch_outside();
    }
    /// Open by pointing: no keyboard, and it leaves with the pointer.
    pub fn open_soft(&mut self, what: What, monitor: isize, from: Rect) {
        if self.st.cfg.general.hibernate_menu&&self.panel()==Some(&What::Start){self.retire_hibernate_offers();}
        if self.panel()==Some(&What::Home){self.st.retire_timer_actions();}
        self.reset_weather_detail();
        self.retire_clip_ocr();
        self.st.clip_qr = None;
        self.retire_rollback_preview();
        self.retire_battery_edits();
        self.cancel_pending_tray_toggle();
        if self.panel()==Some(&What::Quick(Quick::Sound))||what==What::Quick(Quick::Sound){self.st.retire_sound_controls();}
        if self.panel()==Some(&What::Quick(Quick::Main))||what==What::Quick(Quick::Main){self.retire_brightness_group_view();}
        self.cancel_tray_loan();
        if matches!(what,What::Settings(_)) || matches!(self.panel(),Some(What::Settings(_))) {
            self.st.disk_choice.retire();
            self.st.retire_gpu_select();
            self.st.display_profiles.retire_edits();
            self.st.retire_panel_merge();self.st.retire_workspace_suggestion_edits();
        }
        self.abandon_settings_resume();
        self.remember_foreground();
        self.return_keyboard();
        if what!=What::Music{self.spotify_initial_queue=None;}
        if self.panel()==Some(&What::Music)||what==What::Music{self.transition_spotify_view(what==What::Music);}
        if self.panel() == Some(&What::Start) { self.cancel_file_search(); }
        if matches!(what,What::Home|What::Music) || matches!(self.panel(),Some(What::Home|What::Music)){
            self.clear_media_refresh();
        }
        let volume=matches!(what,What::AppVolume(..));
        if volume || matches!(self.panel(),Some(What::AppVolume(..))){
            let _=self.to.audio.send(audio::Cmd::Watch(volume));
        }
        if matches!(what,What::Home|What::Calendar)||matches!(self.panel(),Some(What::Home|What::Calendar)) {
            self.st.retire_agenda_edits();
        }
        self.shown.panel = Some(Panel { what, monitor, from });
        self.sync_power_scope(false);
        self.sync_stats_scope(false);
        self.sync_notification_demand();
        self.shown.tip = None;
        self.soft = true;
        self.dirty |= topic::VIEW;
        self.watch_outside();
    }

    pub(crate) fn update_game_pointer(&mut self){
        let at=win::hidden_pointer();
        let mut visible=false;
        for s in &self.screens{
            let point=at.filter(|p|win::pointer_over(s.input,*p)).map(|p|(p.x,p.y));
            visible|=point.is_some();
            let _=s.game_pointer(point);
        }
        let watching=self.shown.panel.is_some() && !self.soft && !self.covered.is_empty();
        if (visible || watching) && !self.waiting(Tick::GamePointer){
            self.after(Tick::GamePointer,if visible {16} else {100});
        }
    }
    fn has_keyboard(&self) -> bool {
        let front = wins::foreground();
        self.screens.iter().any(|s| s.input == front)
    }
    fn remember_foreground(&mut self) {
        if self.run.hands_off {
            return;
        }
        let front = wins::foreground();
        if front != 0 && !self.screens.iter().any(|s| s.input == front) {
            self.before = front;
        }
    }
    /// Save who actually had focus even when a passive popup only takes the keyboard later.
    pub fn take_keyboard(&mut self, h: isize) {
        self.cancel_pending_tray_toggle();
        self.cancel_tray_loan();
        self.soft = false;
        self.cancel(Tick::Unhover);
        if self.run.hands_off {
            return;
        }
        let Some(i) = self.screens.iter().position(|s| s.input == h) else { return };
        let monitor = self.screens[i].m.id;
        if game_input_hidden(self.game, self.covered.contains(&monitor), self.shown.panel.as_ref().is_some_and(|p| p.monitor == monitor),
            self.shown.menu.as_ref().is_some_and(|p| p.monitor == monitor), false) {
            return;
        }
        self.remember_foreground();
        // In fullscreen/game mode aside() normally unhides input windows on the next repaint.
        // That is too late: Search is prepared as soon as Start opens and typing begins now.
        // Make the requested input HWND visible without activating it, *then* claim the keyboard.
        // The panel/menu is already recorded, so aside() will keep it visible until dismissal.
        self.screens[i].vanish(false);
        self.screens[i].wake_explicit_input();
        self.screens[i].raise();
        if wins::foreground() != h {
            if let (Some(broker), Some((key,_))) = (&self.elevated_broker, self.elevated_dispatch) {
                // Use the physical menu receipt, never the ordinary synthetic
                // foreground hint while an administrator app has the input.
                if !win::focus_now(h) {
                    os::shell_trace::note("broker.focus_own", [h as i64, wins::foreground() as i64, 0, 0, 0]);
                    broker.focus_own(h, key);
                }
            } else {
                win::focus(h);
            }
        }
        self.active = self.has_keyboard();
        os::shell_trace::note("panel.focus", [h as i64, wins::foreground() as i64, self.active as i64, self.elevated_dispatch.is_some() as i64, monitor as i64]);
        self.watch_outside();
    }
    fn return_keyboard(&mut self) {
        if self.click_tray_activation.is_some()||self.tray_handoff.is_some(){self.cancel_tray_loan();self.before=0;return;}
        if !self.run.hands_off && self.has_keyboard() && self.before != 0 && wins::exists(self.before) {
            self.active = false;
            // Do not restore a minimized external window merely because a popup became passive.
            wins::front(self.before);
            self.active = self.has_keyboard();
        }
    }
    /// The explicit action has taken over the borrowed foreground and remembers `before` in its
    /// own focus request (or an intentional Start panel). Don't restore it as a cancelled click.
    pub fn accept_click_activation(&mut self) {
        self.click_activation = None;
        self.click_tray_activation=None;
    }
    /// Click-to-drag, a mismatched release, menu dismissal or lost capture is not an app launch.
    /// Return focus only if this exact borrowed input HWND still owns it; never steal a later
    /// user's unrelated foreground choice.
    pub fn finish_click_activation(&mut self) {
        if let Some(proof)=self.click_tray_activation.take(){
            if self.display_focus_current()&&win::last_input_stamp()==Some(proof.stamp){proof.finish();}
            self.active=self.has_keyboard();
        }
        if let Some((input,previous))=self.click_activation.take(){
            if wins::foreground()==input&&wins::exists(previous){wins::front(previous);self.active=self.has_keyboard();}
            if self.before==previous{self.before=0;}
        }
    }
    fn should_watch_outside(&self) -> bool {
        !self.run.hands_off
            && (self.shown.menu.is_some() || !self.soft && transient_panel(self.panel()) || !matches!(self.grab, crate::input::Grab::None))
    }
    pub fn watch_outside(&mut self) {
        if self.should_watch_outside() {
            if !self.waiting(Tick::Outside) {
                // A held button that opened this popup is not a fresh outside click.
                self.outside_buttons = win::mouse_buttons();
                self.after(Tick::Outside, 32);
            }
        } else {
            self.cancel(Tick::Outside);
        }
    }
    fn outside(&mut self) {
        if !self.should_watch_outside() {
            return;
        }
        let down = win::mouse_buttons();
        let previous = std::mem::replace(&mut self.outside_buttons, down);
        self.check_status_drag(down);
        if down == 0 && !matches!(self.grab, crate::input::Grab::None) {
            // Windows may not deliver a release outside a background window's input region.
            // End the gesture without invoking its click action when the button is no longer held.
            win::capture(None);
            self.let_go();
        }
        let at = self.pointer();
        let inside = self.screens.iter().any(|s| {
            let Some((x, y)) = monitor_point((s.m.x, s.m.y), (s.m.w, s.m.h), at) else { return false };
            let (x, y) = s.point(x, y);
            s.hit(&self.st, x, y).is_some()
        });
        if new_outside_press(previous, down, inside, !matches!(self.grab, crate::input::Grab::None)) {
            if transient_panel(self.panel()) {
                self.close(true);
            } else {
                self.close_menu();
            }
        }
        if self.should_watch_outside() {
            self.after(Tick::Outside, 32);
        }
    }
    fn file_search_visible(&self) -> bool {
        self.visible && !self.run.hands_off && !self.run.trial && self.shown.panel.as_ref()
            .is_some_and(|p| p.what == What::Start && self.screen(p.monitor).is_some())
    }
    fn cancel_file_search(&mut self) {
        self.cancel(Tick::Files);
        self.files_turn = None;
        jobs::invalidate_files();
    }
    /// Have ready what a panel is going to show.
    fn prepare(&mut self, w: &What) {
        let watch = matches!(w, What::Quick(Quick::Sound));
        let _ = self.to.audio.send(audio::Cmd::Watch(watch));
        match w {
            What::Notebook => self.book_open(),
            What::Start => {
                self.refresh_hibernate_scope(smooth_core::hibernate::Scope::Search,true,self.st.monitor);
                crate::search_identity::advance(&mut self.st);
                self.st.browsing = false;
                self.st.rank = Rank::Relevant;
                self.st.folder = None;
                self.st.naming = None;
                self.cancel_file_search();
                self.st.drafts.insert(Field::Search, TextBox::default());
                (self.st.results, self.st.selected) = (vec![], 0);
                self.set_field(Some(Field::Search));
                self.refresh_apps();
                let stale = self.st.cfg.bar.native_start_pins && self.start_read_at.is_none_or(|t| t.elapsed().as_secs() >= 3);
                if self.native_editor.is_some() { self.finish_native_start_editor(); }
                else { self.poll_pin_snapshot(stale, false); }
                if self.st.cfg.search.recent {
                    jobs::recent(&self.link);
                }
            }
            What::Clips => self.open_clips(),
            What::Music => {
                if !self.st.spotify.ready {self.st.spotify.status=tr("Working…").into();}
                self.st.drafts.remove(&Field::MusicFilter);
                self.st.music_scroll_extent=None;
                self.st.music_offset = [0; 3];
                if !self.st.external_media() && !self.run.hands_off && !self.run.trial {
                    // The initial actual player/session proof was already
                    // warmed by a visible pill. Load library rows only for
                    // this newly opened Music view; no focus of Spotify itself.
                    self.spotify_initial_queue=Some(crate::spotify::view_epoch());
                    self.cancel(Tick::Spotify);
                }
            }
            What::Home | What::Calendar => {
                self.later(Tick::Calendars, 0);
                self.st.month=true;
                self.st.set_now(util::now());
                self.st.day=self.st.today(); self.st.agenda_page=0; self.st.center_page=0;
            }
            What::Quick(q) => {
                self.st.retire_sound_controls();
                // Scheme reads are granted only by the actual Power surface.
                let _ = self.to.light.send(power::Cmd::Refresh);
                match q {
                    Quick::Tray if self.st.tray.iter().filter(|i|!i.of_windows()).count()<2 && !self.run.hands_off && !self.run.trial => tray::refresh(),
                    Quick::Wifi | Quick::Bluetooth => {
                        self.forget_password();
                        self.after(Tick::Rescan, 0);
                        if *q == Quick::Bluetooth {
                            self.after(Tick::RadioBattery, 0);
                        }
                    }
                    Quick::Main => {
                        let _ = self.to.net.send(net::Cmd::Refresh);
                    }
                    _ => {}
                }
            }
            What::Update if self.st.update.release.is_none() => self.look_for_update(),
            What::Widget(Island::Wallpaper) => jobs::wallpapers(&self.link),
            What::Widget(Island::Ai) => self.after(Tick::Limits, 0),
            What::Widget(Island::ScreenTime) => {
                self.st.screen_day = 0;
                self.screen_time();
            }
            What::Widget(Island::Memory | Island::Cpu | Island::Gpu | Island::Disk | Island::Network) => {
                self.metric_dispatch.retire();self.st.top.clear();
                self.later(Tick::Stats, 0);
            }
            What::Settings(page) => {
                if *page == Page::Bar && self.headsetcontrol.approved().is_some() {
                    // Merely opening Settings may check the approved file, never run it.
                    self.st.headsetcontrol_status = crate::headsetcontrol::Status::Checking;
                    self.to.radio_devices.request(&self.headsetcontrol, false);
                }
                let c = &self.st.cfg;
                for (f, t) in [(Field::Background, &c.look.background), (Field::Name, &c.general.name), (Field::Font, &c.look.font), (Field::Github, &c.feeds.github), (Field::IdlePillText, &c.bar.idle_pill_text)] {
                    self.st.drafts.insert(f, TextBox::new(t));
                }
                for action in smooth_core::custom_shortcuts::Action::ALL{
                    self.st.drafts.insert(Field::CustomShortcut(action),TextBox::new(c.general.shortcuts.text(action)));
                }
                self.st.autostart = crate::install::autostart();
                self.st.claude_ready = self.st.cfg.ai.claude && !self.run.hands_off && crate::install::claude_ready();
            }
            _ => {}
        }
    }
    /// The corner is an explicit request to reveal/restore the whole desktop,
    /// not a new focus handoff or an app's minimize action.
    pub fn show_desktop(&mut self, expected_foreground: isize) {
        self.focus_request = None;
        self.passing = None;
        self.cancel(Tick::FocusRequest);
        self.cancel(Tick::Passing);
        if self.run.hands_off { return; }
        // A real activation can finish between button-down and button-up.
        // Accept only that exact borrowed input (never a later unrelated app).
        let expected_foreground = self.click_activation
            .filter(|(input, previous)| *previous == expected_foreground && wins::foreground() == *input)
            .map_or(expected_foreground, |(input, _)| input);
        if keys::toggle_native_desktop(expected_foreground) {
            // The explicit shortcut, not a cancelled borrowed click, now
            // determines native desktop focus/restoration.
            self.accept_click_activation();
            self.close(false);
            self.after(Tick::Windows, 80);
        } else {
            self.say(tr("Show Desktop"), tr("Press Win+D to show the desktop."));
        }
    }

    /// Close what is open. `back`: return the keyboard to whoever had it.
    pub fn close(&mut self, back: bool) { self.close_inner(back, true); }
    pub(crate) fn close_after_switch(&mut self) { self.close_inner(false, false); }
    fn close_inner(&mut self, back: bool, cancel_switch: bool) {
        if self.shown.panel.is_some()&&matches!(&self.grab,crate::input::Grab::Scrollbar{slot,..} if *slot!=Slot::Menu){
            self.cancel_scrollbar_drag();
        }
        if self.st.cfg.general.hibernate_menu&&self.panel()==Some(&What::Start){self.retire_hibernate_offers();}
        self.calendar_wheel.reset();
        if self.panel()==Some(&What::Home){self.st.retire_timer_actions();}
        self.st.settings_file.retire_view();
        self.reset_touch();
        self.reset_weather_detail();
        self.retire_clip_ocr();
        self.st.clip_qr = None;
        self.status_focus_next=None;
        self.panel_merge_focus_next=None;
        self.cancel_status_drag();
        if self.panel()==Some(&What::Notebook){self.book_save();}
        if self.composing(){self.cancel_ime();}
        self.retire_battery_edits();
        self.cancel_pending_tray_toggle();
        self.clear_tray_menu();
        self.abandon_settings_resume();
        self.clear_menu();
        self.shown.tip = None;
        let Some(p) = self.shown.panel.take() else {
            if back {
                self.return_keyboard();
            }
            self.before = 0;
            self.watch_outside();
            return;
        };
        if matches!(p.what,What::Home|What::Calendar){self.st.retire_agenda_edits();}
        if p.what == What::Settings(Page::About) { self.retire_rollback_preview(); }
        if matches!(p.what,What::Settings(_)){self.st.disk_choice.retire();self.st.retire_gpu_select();self.st.display_profiles.retire_edits();self.st.retire_panel_merge();self.st.retire_workspace_suggestion_edits();}
        if p.what==What::Quick(Quick::Sound){self.st.retire_sound_controls();}
        if p.what==What::Quick(Quick::Main){self.retire_brightness_group_view();}
        if matches!(p.what,What::Home|What::Music){self.cancel_native_seek();self.clear_media_refresh();}
        self.sync_power_scope(false);
        self.sync_stats_scope(false);
        self.sync_notification_demand();
        if p.what == What::Start { self.cancel_file_search(); }
        if p.what==What::Music{self.spotify_initial_queue=None;self.transition_spotify_view(false);}
        // Dismissal of Alt+Tab is final; the later physical Alt-up cannot choose a
        // window from a switcher that the user has already closed.
        if p.what == What::Switcher && cancel_switch { self.end_switch(); }
        self.st.settings_choice = None;
        self.commit_field();
        self.set_field(None);
        self.forget_password();
        if matches!(p.what, What::Welcome(_)) && !self.st.cfg.general.welcomed {
            self.set(|c| c.general.welcomed = true);
        }
        let _ = self.to.audio.send(audio::Cmd::Watch(false));
        self.focus = None;
        self.soft = false;
        self.dirty |= topic::VIEW;
        self.later(Tick::Trim, 5000);
        if back {
            self.return_keyboard();
        }
        self.before = 0;
        self.watch_outside();
    }
    pub fn forget_password(&mut self) {
        self.st.wifi_ask = None;
        net::discard_wifi_password(self.st.drafts.remove(&Field::WifiPassword).map(|t|t.text));
    }
    pub(crate) fn search_menu_for(&self, slot: Slot) -> Option<&crate::search_identity::MenuGuard> {
        if slot == Slot::Menu { self.search_menu_guard.as_ref() } else { None }
    }
    fn close_stale_search_menu(&mut self) {
        if self.search_menu_guard.as_ref().is_some_and(|guard| !guard.valid(&self.st)) {
            self.close_menu();
        }
    }
    fn clear_menu(&mut self) -> bool {
        if self.shown.menu.is_some()&&matches!(&self.grab,crate::input::Grab::Scrollbar{slot:Slot::Menu,..}){
            self.cancel_scrollbar_drag();
        }
        crate::recent_labels::cancel_worker();self.st.recent_label_view.retire();
        self.st.hibernate_offers.retire(smooth_core::hibernate::Scope::Menu);
        self.search_menu_guard = None;
        if let Some(menu)=self.shown.menu.take(){
            if matches!(menu.what,What::Menu(Menu::MetricLocation(_))){self.metric_dispatch.retire();}
            if matches!(menu.what,What::Menu(Menu::TimerPresets(_))){self.st.retire_timer_actions();self.dirty|=topic::TIMER;}
            self.retire_battery_edits();
            self.focus = None;
            self.dirty |= topic::VIEW;
            true
        } else {
            false
        }
    }
    pub fn close_menu(&mut self) {
        if self.clear_menu() && self.shown.panel.is_none() {
            self.return_keyboard();
            self.before = 0;
        }
        self.reconcile_hover_previews(false);
        self.watch_outside();
    }
    /// The direct calls from a mouse press open passive context menus.
    pub fn open_menu(&mut self, what: What, monitor: isize, x: f32, y: f32) {
        self.open_menu_with_keyboard(what, monitor, x, y, false);
    }
    pub fn open_menu_with_keyboard(&mut self, what: What, monitor: isize, x: f32, y: f32, keyboard: bool) {
        self.metric_dispatch.retire();
        if let What::Menu(Menu::AppRecent(serial))=&what{
            if self.st.recent_label_view.active(*serial,monitor).is_none(){return;}
        }else{crate::recent_labels::cancel_worker();self.st.recent_label_view.retire();}
        if what==What::Menu(Menu::Power){self.refresh_hibernate_scope(smooth_core::hibernate::Scope::Menu,true,monitor);}
        else{self.st.hibernate_offers.retire(smooth_core::hibernate::Scope::Menu);}
        self.retire_battery_edits();
        self.cancel_pending_tray_toggle();
        self.cancel_tray_loan();
        self.search_menu_guard = None;
        self.focus_request = None;
        self.cancel(Tick::FocusRequest);
        self.shown.tip = None;
        self.cancel(Tick::Tip);
        self.cancel(Tick::Unhover);
        self.focus = None;
        self.shown.menu = Some(Panel { what, monitor, from: rect(x, y, 0.0, 0.0) });
        self.sync_power_scope(false);
        self.dirty |= topic::VIEW;
        self.remember_foreground();
        if keyboard {
            if let Some(h) = self.screen(monitor).map(|s| s.input) {
                self.take_keyboard(h);
            }
        }
        self.watch_outside();
    }
    /// Whether this is already open, in any of its variants.
    pub fn is_open(&self, w: &What, monitor: isize) -> bool {
        self.shown.panel.as_ref().is_some_and(|p| p.monitor == monitor && p.what == *w)
    }

    // Things that happen to the user.

    /// A fixed pill can come out over an auto-hidden bar for new notifications
    /// on a noncovered monitor. The Home unread tab/list counts only when the
    /// exact current Home surface is rendered, never a retiring panel.
    pub(crate) fn notification_demand(&self) -> bool {
        let home = self.shown.panel.as_ref().filter(|p| p.what == What::Home || (p.what==What::Calendar && self.st.cfg.home.center_rows>0))
            .is_some_and(|p| self.screen(p.monitor).is_some_and(|s|
                clock_panel_visible(p, s.m.id, |slot| {
                    if !s.profile_inputs_ready() || matches!(slot,Slot::Bar(i) if !self.st.bar_shows(s.m.id,i)){return None;}
                    s.surface(slot).map(|p| &p.what)
                })));
        let pill = self.screens.iter().any(|s| !self.covered.contains(&s.m.id)
            && s.profile_inputs_ready() && self.st.bar_shows(s.m.id,Island::Pill)
            && s.surface(Slot::Bar(Island::Pill)).is_some_and(|surface|surface.what==What::Island(Island::Pill)));
        smooth_core::notification_access::needs_notifications(self.visible && !self.run.hands_off && !self.quit,
            self.st.cfg.home.notifications, home, self.st.cfg.alerts.in_pill && !self.quiet(), self.st.cfg.alerts.codes, pill)
    }
    fn revoke_notification_contents(&mut self) {
        self.to.loader.set_notification_lease(None);
        self.st.revoke_native_notes();
        self.clear_native_code_offers();
        self.said.0.clear();
        self.dirty |= topic::NOTES;
    }
    fn sync_notification_demand(&mut self) {
        let wanted = self.notification_demand();
        if wanted == self.to.notes.is_some() { return; }
        if wanted {
            let Some(generation) = self.to.notes_generation.start() else { return };
            self.st.notes_denied = false;
            let may_prompt = !self.run.trial && !self.to.notes_prompted;
            self.to.notes_prompted = true;
            let link = std::sync::Mutex::new(self.link.clone());
            // Every result carries this exact local worker generation,
            // independent of the OS grant lease.
            self.to.notes = Some(notify::start_with_prompt(std::sync::Arc::new(move |e| link.lock().unwrap().send(Msg::Notes(generation, e))),
                may_prompt, self.to.note_dismissals.clone()));
            self.dirty |= topic::NOTES;
        } else {
            // Dropping the worker cancels its atomic lease before clearing
            // UI state; OFF→ON cannot resurrect an in-flight old result.
            self.to.notes_generation.stop();
            self.to.notes = None;
            self.revoke_notification_contents();
            self.st.notes_denied = false; // no active consumer is not OS denial
        }
    }
    /// An attention request carries no text. It never replaces a real notification.
    fn chat_attention(&mut self, hwnd:isize, id:String) {
        use smooth_core::messenger::{identify,Preview};
        let alerts=&self.st.cfg.alerts;
        if !alerts.messenger_attention || !alerts.in_pill || self.quiet() || self.run.hands_off || self.run.trial
            || self.quit || !self.visible || !self.display_focus_current() || alerts.muted.contains(&id)
            || self.st.toast.as_ref().is_some_and(|t|t.until>Instant::now()) || self.st.code.is_some() {return;}
        if !self.screens.iter().any(|s| !self.covered.contains(&s.m.id)
            && s.profile_inputs_ready() && self.st.bar_shows(s.m.id,Island::Pill)
            && s.surface(Slot::Bar(Island::Pill)).is_some_and(|surface| surface.what==What::Island(Island::Pill))) {return;}
        let Some(w)=self.st.wins.iter().find(|w|w.hwnd==hwnd) else{return};
        let Some(app)=wins::messenger_attention(w) else{return;};
        let native_id=if w.aumid.is_empty(){w.exe.clone()}else{w.aumid.clone()};
        if alerts.messengers.get(app)==Some(&Preview::Off) || alerts.muted.contains(&native_id)
            || alerts.muted.iter().any(|k|identify(k,"")==Some(app)){return;}
        let Some(serial)=self.messenger_hint_serial.checked_add(1) else{return;};
        self.messenger_hint_serial=serial;
        // A taskbar flash can say only that a proved messenger requested
        // attention. It cannot authorize opening an arbitrary app or become
        // a native notification. Each local hint has a unique dismissal key.
        let note=notify::Note{id:0,arrival_ticks:-serial,at:util::now(),app:app.into(),aumid:native_id,
            title:app.into(),body:tr("New activity").into(),face:None,link:None};
        self.st.toast=Some(Toast {note,until:Instant::now()+Duration::from_secs(alerts.seconds as u64),
            to:To::Activity,native_lease:None});
        self.dirty|=topic::NOTES;
    }
    fn notes(&mut self, e: notify::Event) {
        match e {
            notify::Event::Denied => {
                self.to.note_dismissals.lock().unwrap().clear();
                self.revoke_notification_contents();
            },
            notify::Event::All(mut v, new, lease) => {
                if self.st.notes_lease.is_some() && self.st.notes_lease != Some(lease) {
                    // The worker normally posts Denied first. Even if a later
                    // snapshot arrives with a different grant, old faces/offers
                    // cannot be reused just because the same path is visible.
                    self.revoke_notification_contents();
                }
                self.to.loader.set_notification_lease(Some(lease));
                self.st.notes_lease = Some(lease);
                self.st.notes_denied = false;
                // A snapshot posted before the user dismissed a note may
                // arrive after the click. Do not resurrect its exact identity.
                v.retain(|n| !self.to.note_dismissals.lock().unwrap().contains(&n.key()));
                for n in &mut v {self.st.present_note(n);}
                self.st.notes = v;
                // Pictures of people go when their messages do.
                let notes = &self.st.notes;
                self.st.icons.borrow_mut().retain(|k, _| k.strip_prefix(FACE).is_none_or(|p| notes.iter().any(|n| n.face.as_ref().is_some_and(|f| f.path == p))));
                let fresh: Vec<_> = self.st.notes.iter().filter(|n| new.contains(&n.key()) && !self.st.cfg.alerts.muted.contains(&n.aumid)).cloned().collect();
                for n in fresh.into_iter().rev() {
                    self.toast(n);
                }
            }
        }
        self.dirty |= topic::NOTES;
    }
    pub(crate) fn edit_local_calendar(&mut self,action:crate::calendar_file::Action,at:crate::acts::At){
        if !self.local_anchor_inputs_current()||self.shown.menu.is_some()||at.slot!=Slot::Sheet
            ||!self.st.local_calendar.current(action)
        {return;}
        let Some(panel)=self.shown.panel.as_ref()
            .filter(|p|matches!(p.what,What::Settings(_))&&p.monitor==at.monitor)else{return;};
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready())else{return;};
        // Search can display the same Integrations row from another settings
        // page. Reprove the actual rendered row, not the current category alone.
        let Some(sheet)=screen.surface(Slot::Sheet).filter(|s|s.what==panel.what)else{return;};
        let rendered=sheet.page.order().into_iter().any(|place|{
            let (Some(spot),Some(r))=(sheet.page.spot(place),sheet.page.place(place))else{return false;};
            matches!(&spot.act,Act::LocalCalendar(target) if *target==action)
                &&(!matches!(place,Place::Body(_))||sheet.page.in_view(r))
                &&r.offset(sheet.rect.x,sheet.rect.y)==at.from
        });
        if !rendered{return;}
        if action.clear {
            self.st.local_calendar.clear();
            self.st.retire_agenda_edits();
            self.dirty|=topic::AGENDA|topic::VIEW;
            return;
        }
        let owner=screen.input;
        if let Some(ticket)=self.local_calendar_refresh.begin(){
            self.st.local_calendar.started();
            self.dirty|=topic::VIEW;
            crate::calendar_file::choose(&self.link,ticket,owner);
        }
    }

    pub(crate) fn calendar_event_url(&self,target:&smooth_core::calendar_links::Target)->Option<String>{
        // Retire outgoing links as soon as the shell hides or shuts down.
        // The visibility proof stays inside the App that owns it.
        if !self.visible || self.quit || self.run.hands_off || self.run.trial {return None;}
        let configured=&self.st.cfg.feeds.calendars;
        let guard=smooth_core::calendar_links::FeedGuard::new(configured.iter().map(String::as_str));
        let current=self.calendar_snapshot.by_source().filter(|(u,_)|configured.iter().any(|c|c.as_str()==*u));
        smooth_core::calendar_links::resolve(target,current,&self.st.hidden_events,&guard,util::sha256).map(str::to_owned)
    }
    pub(crate) fn calendar_inventory_changed(&mut self) {
        self.calendar_reminders.invalidate();
        if self.st.cfg.alerts.calendar_reminders.enabled && !self.run.hands_off && !self.run.trial {
            self.later(Tick::CalendarReminders, 0);
        }
    }
    pub(crate) fn calendar_notice_day(&self,key:&smooth_core::calendar_reminders::NoticeKey)->Option<smooth_core::date::Date>{
        if !self.calendar_reminders.inventory_current(){return None;}
        self.st.calendar_notices.iter().find(|n|&n.key==key).map(|n|n.day)
    }
    fn clear_calendar_toast(&mut self) {
        if self.st.toast.as_ref().is_some_and(|t|matches!(t.to,To::Calendar(_))) {
            self.st.toast=None;
            self.dirty|=topic::NOTES;
        }
    }
    fn tick_calendar_reminders(&mut self) {
        let settings=&self.st.cfg.alerts.calendar_reminders;
        if !settings.enabled || self.run.hands_off || self.run.trial {
            self.cancel(Tick::CalendarReminders);
            if !self.st.calendar_notices.is_empty() {
                self.st.calendar_notices.clear();
                self.dirty|=topic::AGENDA;
            }
            self.clear_calendar_toast();
            return;
        }
        let now=util::now();
        let local=util::to_local(now);
        if self.calendar_reminders.needs_inventory(now,local) {
            let v=smooth_core::calendar_reminders::collect(&self.st.own,self.calendar_snapshot.by_source(),
                &self.st.hidden_events,settings,now,local,util::to_local_checked,util::sha256);
            self.calendar_reminders.inventory(now,local,v);
        }
        let (mut rows,popup,wake)=self.calendar_reminders.tick(&file("calendar-reminders.json"),now,settings);
        self.st.cleared_calendar.retain(|k|rows.iter().any(|n|&n.key==k));
        rows.retain(|n|!self.st.cleared_calendar.contains(&n.key));
        if rows!=self.st.calendar_notices {
            self.st.calendar_notices=rows;
            if self.st.toast.as_ref().is_some_and(|t|match &t.to {
                To::Calendar(key)=>!self.st.calendar_notices.iter().any(|n|&n.key==key),_=>false,
            }) { self.clear_calendar_toast(); }
            self.dirty|=topic::AGENDA;
        }
        if let Some(n)=popup.filter(|_|self.visible && self.st.cfg.alerts.in_pill && !self.quiet()) {
            // Don't give calendar text (which can include meeting codes or URLs)
            // the Windows listener lease, OTP scanner or launch permissions.
            let body=crate::calendar_alerts::phase(n.lead());
            let note=notify::Note {link:None,id:0,app:tr("Calendar").into(),aumid:String::new(),
                title:n.title,body,at:now,arrival_ticks:0,face:None};
            let shown=self.st.display_note(&note);
            let announce=format!("{}: {}. {}",shown.app,shown.title,shown.body);
            crate::uia::announce(self,&announce);
            self.st.toast=Some(Toast{note,until:Instant::now()+Duration::from_secs(u64::from(self.st.cfg.alerts.seconds)),
                to:To::Calendar(n.key),native_lease:None});
            self.dirty|=topic::NOTES;
        }
        self.after(Tick::CalendarReminders,wake.saturating_sub(now).clamp(1,60) as u64*1000);
    }
    pub fn quiet(&self) -> bool {
        self.st.cfg.alerts.do_not_disturb || self.st.timer.as_ref().is_some_and(|t| t.focus && t.paused.is_none())
    }
    /// Let the pill say something.
    pub fn toast(&mut self, n: notify::Note) { self.toast_with_origin(n, true); }
    fn toast_with_origin(&mut self, mut n: notify::Note, native_note: bool) {
        if !self.st.present_note(&mut n) {return;}
        let messenger=smooth_core::messenger::identify(&n.aumid,&n.app);
        if messenger.is_some() && self.quiet(){return;}
        // The same thing said twice: by a program and by the phone, or as a balloon that Windows
        // turns into a notification.
        let text = format!("{}\n{}\n{}",messenger.unwrap_or(&n.aumid), n.title, n.body);
        let again = self.said.0 == text && self.said.1.elapsed() < Duration::from_secs(4);
        self.said = (text, Instant::now());
        if again || self.told_by_shot(&n.aumid) {
            return;
        }
        // The agents of T3 Code are told about by `agents`, which knows the thread.
        if self.st.cfg.alerts.agents != Agents::Off && self.st.t3().is_some_and(|a| a.id == self.st.sender(&n)) {
            return;
        }
        let call=messenger.is_some() && smooth_core::messenger::incoming_call(&n.title,&n.body);
        let secs = Duration::from_secs(if call {20}else{self.st.cfg.alerts.seconds as u64});
        if self.st.cfg.alerts.codes {
            if let Some(d) = smooth_core::codes::find(&format!("{}\n{}", n.title, n.body)) {
                let from = if n.title.is_empty() { n.app.clone() } else { n.title.clone() };
                if let Some((id, until)) = self.offer_code(d.clone(), from.clone(), n.at, native_note, messenger) {
                    self.st.code = Some(Code { id, digits: d, from, copied: false, until: until.min(Instant::now() + CODE) });
                    self.dirty |= topic::PILL;
                    return;
                }
            }
        }
        if self.st.cfg.alerts.in_pill && !self.quiet() {
            if let Some(app)=messenger {
                if call {
                    let who=if smooth_core::messenger::incoming_call(&n.title,""){n.body.clone()}else{n.title.clone()};
                    n.title=format!("☎  {app} · {}",tr("Incoming call"));
                    n.body=who;
                }else if n.title.is_empty() {n.title=app.into();}
                else if n.title!=app {n.title=format!("{app} · {}",n.title);}
            }
            self.st.toast = Some(Toast { note: n, until: Instant::now() + secs, to: To::Sender, native_lease: if native_note { self.st.notes_lease } else { None } });
            self.dirty |= topic::NOTES;
        }
    }
    /// A message of our own.
    pub fn say(&mut self, title: &str, body: &str) {
        let n = notify::Note { link:None, id: 0, app: smooth_core::APP.into(), aumid: String::new(), title: title.into(), body: body.into(), at: util::now(), arrival_ticks: 0, face: None };
        self.st.toast = Some(Toast { note: n, until: Instant::now() + Duration::from_secs(self.st.cfg.alerts.seconds as u64), to: To::Sender, native_lease: None });
        crate::uia::announce(self, &format!("{title} {body}"));
        self.dirty |= topic::NOTES;
    }
    fn same_tray_panel(&self, menu: &TrayMenu) -> bool {
        self.shown.panel.as_ref().is_some_and(|p| p.what == What::Quick(Quick::Tray) && p.monitor == menu.monitor)
    }

    /// Keep a native menu above our bar after a right-click on a verified tray item.
    /// No foreground takeover is requested; the tray callback may open its own menu.
    pub fn begin_tray_menu(&mut self, idx: usize, monitor: isize, input: isize) {
        if self.run.hands_off || self.run.trial { return; }
        let Some(icon)=self.st.tray.get(idx)else{return;};
        let Some(registration)=tray::registration(icon)else{return;};
        let pid = tray::owner_pid(icon);
        if pid == 0 || pid == std::process::id() || wins::is_shell(pid) { return; }
        let mut menu = TrayMenu { window: icon.hwnd, uid: icon.uid, pid, callback: icon.callback_identity(), key: self.st.tray_keys.get(idx).cloned(),index:idx,registration,
            generation: self.st.tray_access_generation, monitor, input, in_panel: false, focus: MenuFocus::Waiting };
        menu.in_panel = self.same_tray_panel(&menu);
        let delay = if menu.in_panel { 500 } else { 3000 };
        self.tray_menu = Some(menu);
        self.later(Tick::TrayMenu, delay);
    }

    pub fn resume_tray_input(&mut self, input: isize) {
        self.clear_bar_popup();
        // An explicit new click may leave the menu behind. Do not fetch focus
        // from an arbitrary foreground process.
        if self.tray_menu.as_ref().is_some_and(|m| m.input == input) && wins::foreground() == input {
            self.clear_tray_menu();
        }
    }

    pub(crate) fn clear_tray_menu(&mut self) {
        self.clear_bar_popup();
        self.tray_menu = None;
        self.cancel(Tick::TrayMenu);
    }

    fn tray_foreground(&mut self, settled: bool) {
        let Some(menu) = self.tray_menu.clone() else { return };
        let panel = self.same_tray_panel(&menu);
        let live = menu.generation == self.st.tray_access_generation
            && self.screens.iter().any(|s| s.m.id == menu.monitor && s.input == menu.input)
            && self.st.tray_keys.get(menu.index)==menu.key.as_ref()
            && self.st.tray.get(menu.index).is_some_and(|i| i.hwnd == menu.window && i.uid == menu.uid && tray::owner_pid(i) == menu.pid
                    && i.callback_identity() == menu.callback && tray::registration(i)==Some(menu.registration));
        if !live || self.run.hands_off || menu.in_panel && !panel {
            self.clear_tray_menu();
            return;
        }
        let front = wins::foreground();
        let foreground = if front == menu.input { Foreground::Panel }
            else if wins::pid(util::hwnd(front)) == menu.pid { Foreground::Owner }
            else { Foreground::Elsewhere };
        match menu.focus.change(foreground, settled, wins::exists(menu.window)) {
            tray_menu::Action::KeepWaiting => {}
            tray_menu::Action::TrackOwner => {
                if let Some(active) = &mut self.tray_menu { active.focus = MenuFocus::App; }
                // Validate periodically even if the native app stops sending events.
                self.later(Tick::TrayMenu, 500);
            }
            tray_menu::Action::WaitForExit => self.later(Tick::TrayMenu, 120),
            tray_menu::Action::Clear | tray_menu::Action::Restore => self.clear_tray_menu(),
            tray_menu::Action::Close => {
                self.clear_tray_menu();
                if panel && menu.in_panel { self.close(false); }
            }
        }
    }

    fn tray(&mut self, e: tray::Event) {
        match e {
            tray::Event::Icons(v) => {
                let targets=|st:&State|st.tray.iter().enumerate().map(|(n,icon)|
                    (icon.hwnd,icon.uid,icon.callback_identity(),icon.registration_id(),st.tray_keys.get(n).cloned())).collect::<Vec<_>>();
                let previous_targets=targets(&self.st);
                let mut icons = self.st.icons.borrow_mut();
                icons.retain(|k, _| !k.starts_with("tray:"));
                for (i, t) in v.iter().enumerate() {
                    let b = t.image.as_ref().map(|p| Bitmap::new(p.w, p.h, p.bgra.clone()));
                    icons.insert(format!("tray:{i}"), b);
                }
                drop(icons);
                // Resolve executable paths once per live tray owner instead of
                // reopening every process whenever a dynamic icon updates.
                let previous:std::collections::HashMap<_,_>=self.st.tray.iter().zip(&self.st.tray_paths)
                    .filter(|(_,p)|!p.is_empty()).map(|(i,p)|(i.hwnd,p)).collect();
                self.st.tray_paths=v.iter().map(|i|previous.get(&i.hwnd).map(|p|(*p).clone())
                    .unwrap_or_else(||util::process_path(tray::owner_pid(i)).unwrap_or_default())).collect();
                self.st.tray_keys = self.st.tray_keys.refresh(v.iter().zip(&self.st.tray_paths).map(|(i,path)| {
                    i.group_identity((!path.is_empty()).then_some(path.as_str()))
                }), &self.st.cfg.bar);
                self.st.tray = v;
                if targets(&self.st)!=previous_targets {
                    self.st.invalidate_tray_access();
                    // A different callback target invalidates pending/active
                    // handoffs and second clicks even with identical artwork.
                    self.clear_tray_menu();
                    // A queued grant cannot outlive this actual registration.
                    self.tray_handoff_input();
                    self.tray_click = None;
                    self.clear_tray_toggle();
                }
                self.dirty |= topic::TRAY;
            }
            tray::Event::Balloon { hwnd, title, body } => {
                let exe = self.st.tray.iter().find(|i| i.hwnd == hwnd).and_then(|i| util::process_path(tray::owner_pid(i))).unwrap_or_default();
                let id = self.st.apps.iter().find(|a| a.target.eq_ignore_ascii_case(&exe)).map_or(exe, |a| a.id.clone());
                if !self.st.cfg.alerts.muted.contains(&id) {
                    let app = self.st.app_name(&id);
                    self.toast_with_origin(notify::Note { link:None, id: 0, app, aumid: id, title, body, at: util::now(), arrival_ticks: 0, face: None }, false);
                }
            }
        }
    }
    /// Say when a limit is nearly used up, and when it is back.
    fn limits(&mut self) {
        let now = util::now();
        let seats = usage::seats(&self.st.cfg.ai, &self.st.accounts);
        let mut news = vec![];
        for (p, seat) in self.st.accounts.iter().zip(seats) {
            // History is a prior observation, not the current signed-in
            // account. Never trigger a quota warning/recovery from it.
            if p.historical(){continue;}
            for w in &p.windows {
                let key = (p.id.clone(), w.label.clone(), w.length);
                if let Some((reading, change)) = usage::observe(self.used_up.get(&key).copied(), p.seen, w, now) {
                    self.used_up.insert(key, reading);
                    if let Some(t) = change.filter(|_| seat != Seat::Hidden) {
                        news.push((p.name.clone(), t, w.clone()));
                    }
                }
            }
        }
        if self.st.cfg.ai.warn && !self.quiet() {
            for (name, t, w) in news {
                let what = crate::views::widgets::window_name(&w);
                let limit = |used| crate::views::bar::limit(&self.st.cfg.ai, used);
                match t {
                    Turn::NearlyOut if w.resets_at > now => {
                        self.say(&format!("{name}: {}", tr("limit nearly used up")), &format!("{what}: {}, {} {}", limit(w.used), tr("resets in"), smooth_core::date::span(w.resets_at - now)))
                    }
                    Turn::NearlyOut => self.say(&format!("{name}: {}", tr("limit nearly used up")), &format!("{what}: {}", limit(w.used))),
                    Turn::Fresh => self.say(&format!("{name}: {}", tr("measured usage decreased")), &format!("{what}: {}", limit(w.used))),
                }
            }
        }
    }
    /// Agents have moved on. What matters most is told, unless the user is looking at T3 Code anyway.
    fn agents(&mut self, now: Option<Vec<Agent>>) {
        let was = std::mem::replace(&mut self.st.agents, now);
        self.dirty |= topic::APPS | topic::PILL;
        let (Some(was), Some(now)) = (was, &self.st.agents) else { return };
        let mut news = smooth_core::agents::news(&was, now);
        news.retain(|a| a.phase.wanted(self.st.cfg.alerts.agents));
        let Some(a) = news.into_iter().max_by_key(|a| (a.phase.waits(), a.phase == Phase::Failed)).cloned() else { return };
        let app = self.st.t3().map_or(String::new(), |a| a.id.clone());
        let looking = !app.is_empty() && self.st.owner.get(&self.st.active) == Some(&app);
        if looking || self.quiet() {
            return;
        }
        let body = [crate::views::bar::doing(a.phase), a.project.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
        self.say(&a.title, &body);
        if let Some(t) = &mut self.st.toast {
            (t.note.app, t.note.aumid, t.to) = ("T3 Code".into(), app, To::Thread(a.id));
        }
    }
    // New versions.

    /// The first moments of this copy. If it is an update, or one that had to be taken back, that is worth a word.
    fn arrived(&mut self, kept: Option<crate::kept_timer::Snapshot>) {
        if let Some(kept) = kept {
            let t = &kept.timer;
            let restored = match t.now(util::now()) {
                None => Ok(None),
                Some(ms) => {
                    let left = Duration::from_millis(ms as u64);
                    Instant::now().checked_add(left).map(|ends|Some(Timer {
                        total:t.total,ends,paused:t.paused.then_some(left),focus:t.focus,
                    })).ok_or_else(||std::io::Error::other("Saved timer out of range"))
                }
            };
            match restored.and_then(|timer| kept.finish().map(|_|timer)) {
                Ok(timer) => { self.st.retire_timer_actions(); self.st.timer=timer; },
                Err(_) => {
                    // Leave the previous timer untouched; an eventual update
                    // must not replace it with one from this running copy.
                    self.timer_store_blocked=true;
                    self.say(tr("That did not work"), &owned_data_notice(DataKind::Timer));
                }
            }
        }
        if !self.run.updates_allowed() { return; }
        let was = self.memory.clone();
        let own = Version::own();
        let news = self.memory.begin(own);
        if self.memory != was {
            crate::install::refresh();
            let _ = store::save(&crate::update::memory_file(), &self.memory);
        }
        // Restore only revalidated public metadata and the actual last-success
        // time. A persisted failed/backoff state is not "already newest".
        self.st.update.release = self.memory.check.cached();
        self.st.update.looked = self.memory.check.checked_at.filter(|_| self.st.update.release.is_some()).map(util::to_local);
        if let Some(issue) = self.memory.check.issue {
            self.st.update.stage = Stage::CheckFailed(crate::update::check_message(issue, self.memory.check.wait_seconds(util::now())));
        }
        // Whoever has just updated may ask at once what is new. Otherwise there is no hurry, and maybe no network yet.
        self.after(Tick::Update, if news == Some(News::Updated) { 1000 } else { 40_000 });
        // By then the old copy has seen that this one is well.
        self.after(Tick::Clean, 40_000);
        let own = own.to_string();
        match news {
            Some(News::Updated) if self.st.cfg.general.update_tips => {
                self.say_update(&format!("Smooth-zfr {own}"),tr("See what is new"));
                if let Some(t)=&mut self.st.toast{t.to=To::Tour;}
            }
            Some(News::Updated)=>{},
            Some(News::Failed(v)) => self.say_update(&tr("Smooth {} did not start").replace("{}", &v), &tr("So this is {} again").replace("{}", &own)),
            None => {}
        }
    }
    /// A word about a version; a click on it shows more.
    fn say_update(&mut self, title: &str, body: &str) {
        self.say(title, body);
        if let Some(t) = &mut self.st.toast {
            t.to = To::Update;
            t.until += Duration::from_secs(6);
        }
    }
    fn rollback_pane_current(&self, monitor: isize) -> bool {
        let what = What::Settings(Page::About);
        self.run.updates_allowed() && self.visible && !self.quit && self.display_focus_current()
            && smooth_core::settings_search::query(self.st.draft(Field::SettingsSearch)).is_empty()
            && self.shown.menu.is_none()
            && self.shown.panel.as_ref().is_some_and(|p| p.monitor == monitor && p.what == what)
            && self.front() == self.screens.iter().position(|s| s.m.id == monitor).map(|i| (i, Slot::Sheet))
            && self.screen(monitor).is_some_and(|s| s.profile_inputs_ready()
                && s.surface(Slot::Sheet).is_some_and(|surface| surface.what == what))
    }

    pub(crate) fn look_for_rollback(&mut self, display: isize) {
        if !self.rollback_pane_current(display) || self.st.update.busy() || self.st.update.rollback_probe.is_some()
            || !crate::update::rollback_available() { return; }
        let now = Instant::now();
        if self.st.update.rollback_retry.is_some_and(|retry| now < retry) { return; }
        // At most one preview worker, and repeated failed checks do not
        // hammer anonymous GitHub API limits.
        self.st.update.rollback_retry = Some(now + Duration::from_secs(30));
        self.st.update.rollback_ticket = self.st.update.rollback_ticket.wrapping_add(1);
        let ticket = self.st.update.rollback_ticket;
        self.st.update.rollback_probe = Some(ticket);
        self.st.update.rollback = RollbackView::Checking { ticket, display };
        self.dirty |= topic::UPDATE;
        crate::update::look_rollback(&self.link, ticket);
    }

    fn rollback_preview(&mut self, ticket: u64, result: std::result::Result<crate::update::RollbackOffer, String>) {
        if self.st.update.rollback_probe != Some(ticket) { return; }
        self.st.update.rollback_probe = None;
        let RollbackView::Checking { ticket: current, display } = &self.st.update.rollback else { return; };
        let display = *display;
        if ticket != *current { return; }
        if !self.rollback_pane_current(display) { self.retire_rollback_preview(); return; }
        self.st.update.rollback = match result {
            Ok(offer) => RollbackView::Confirm { ticket, display, since: Instant::now(), offer },
            Err(why) => RollbackView::Unavailable(why),
        };
        self.dirty |= topic::UPDATE;
    }

    pub(crate) fn cancel_rollback(&mut self, ticket: u64, display: isize) {
        if self.rollback_pane_current(display) && self.st.update.rollback.ticket() == Some(ticket) {
            self.retire_rollback_preview();
        }
    }

    pub(crate) fn retire_rollback_preview(&mut self) {
        let previous = std::mem::take(&mut self.st.update.rollback);
        if previous.pending() && self.st.cfg.general.updates { self.later(Tick::Update, LOOK); }
        if !matches!(previous, RollbackView::Closed) { self.dirty |= topic::UPDATE; }
    }

    pub(crate) fn confirm_rollback(&mut self, ticket: u64, display: isize) {
        if !self.rollback_pane_current(display) || !crate::update::rollback_available()
            || self.st.update.installing() || self.st.update.stage == Stage::Looking { return; }
        let RollbackView::Confirm { ticket: shown, display: where_shown, since, offer } = &self.st.update.rollback else { return; };
        if *shown != ticket || *where_shown != display { return; }
        if since.elapsed() >= Duration::from_secs(120) {
            self.retire_rollback_preview();
            return;
        }
        let offer = offer.clone();
        if !self.memory.auto_allowed(offer.version()) || !self.flush_config(ConfigFlush::Explicit) {
            self.retire_rollback_preview();
            return;
        }
        // Consume before any worker starts. No click on an old rendered
        // button, or an active update, can authorize a second transaction.
        self.retire_rollback_preview();
        self.st.update.stage = Stage::Fetching(0.0);
        self.stop_elevated_input();
        self.dirty |= topic::UPDATE;
        crate::update::fetch_rollback(&self.link, offer, self.run.trial);
    }

    pub fn look_for_update(&mut self) { self.check_update(true); }

    fn check_update(&mut self, asked: bool) {
        if !self.run.updates_allowed() || !self.st.update.can_begin_check(asked) { return; }
        let wait = self.memory.check.wait_seconds(util::now());
        if wait > 0 {
            // A user click during a rate limit or short success cooldown uses
            // the existing result. It cannot serialize into another request.
            if let Some(issue) = self.memory.check.issue {
                self.st.update.stage = Stage::CheckFailed(crate::update::check_message(issue, wait));
            } else if let Some(release) = self.memory.check.cached() {
                self.st.update.release = Some(release);
                self.st.update.looked = self.memory.check.checked_at.map(util::to_local);
                self.st.update.stage = Stage::Rest;
            } else {
                self.st.update.stage = Stage::CheckFailed(crate::update::check_message(smooth_core::release::CheckIssue::Unavailable, wait));
            }
            if self.st.cfg.general.updates {
                self.later(Tick::Update, (wait as u64).saturating_mul(1000).min(LOOK));
            }
            self.dirty |= topic::UPDATE;
            return;
        }
        self.st.update.stage = Stage::Looking;
        self.st.update.check_requested = asked;
        self.dirty |= topic::UPDATE;
        crate::update::look(&self.link, self.memory.check.clone());
    }

    pub fn install_update(&mut self, trial: bool) {
        if trial || !self.run.updates_allowed() || self.st.update.busy() { return; }
        let Some(r) = self.st.update.newer().cloned() else { return };
        let now = util::now();
        if self.memory.check.checked_at.is_none_or(|at| now.saturating_sub(at) > smooth_core::release::NORMAL_CHECK) {
            let wait = self.memory.check.wait_seconds(now);
            if wait > 0 {
                let issue = self.memory.check.issue.unwrap_or(smooth_core::release::CheckIssue::Unavailable);
                self.st.update.stage = Stage::CheckFailed(crate::update::check_message(issue, wait));
                self.dirty |= topic::UPDATE;
            } else { self.check_update(true); }
            return;
        }
        // Do not begin a new binary replacement while the latest settings
        // (including explicit unpins) are still only in memory.
        if self.config_save_blocked || self.unsaved.config && !self.flush_config(ConfigFlush::Explicit) {return;}
        self.st.update.stage = Stage::Fetching(0.0);
        // The scoped high-input process must exit normally before any binary
        // replacement; never force-kill it or obtain elevation for an update.
        self.stop_elevated_input();
        self.dirty |= topic::UPDATE;
        crate::update::fetch(&self.link, r, trial);
    }

    fn newest(&mut self, a: Answer) {
        if !self.run.updates_allowed() || self.st.update.stage != Stage::Looking { return; }
        let asked = std::mem::take(&mut self.st.update.check_requested);
        self.memory.check = a.cache;
        let _ = store::save(&crate::update::memory_file(), &self.memory);
        self.dirty |= topic::UPDATE;
        match a.result {
            Err(issue) => {
                let wait = self.memory.check.wait_seconds(util::now());
                self.st.update.stage = Stage::CheckFailed(crate::update::check_message(issue, wait));
                if self.st.cfg.general.updates { self.later(Tick::Update, (wait.max(1) as u64).saturating_mul(1000).min(LOOK)); }
                // Never use previously returned metadata to auto-fetch after
                // an unavailable/invalid/rate-limited check.
                return;
            }
            Ok(r) => {
                self.st.update.release = Some(r);
                self.st.update.looked = self.memory.check.checked_at.map(util::to_local);
                self.st.update.stage = Stage::Rest;
                if self.st.cfg.general.updates { self.later(Tick::Update, LOOK); }
            }
        }
        let Some(v) = self.st.update.newer().map(|r| r.version) else { return };
        if !asked && self.st.cfg.general.updates && !self.game && self.run.updates_allowed() && self.memory.auto_allowed(v) {
            self.install_update(false);
            return;
        }
        let looking = asked || matches!(self.panel(), Some(What::Update));
        if (looking || !self.quiet() && !self.game) && self.memory.tell(v) {
            let _ = store::save(&crate::update::memory_file(), &self.memory);
            if looking { return; }
            self.say_update(&tr("Smooth {} is here").replace("{}", &v.to_string()), tr("Click to see what is new"));
        }
    }
    /// A timer goes on in the next copy.
    fn keep_timer(&self) {
        if self.timer_store_blocked { return; }
        // Preserve the saved countdown format so a rollback to 1.8.3 has
        // no stopwatch sentinel or unknown persistence logic to consume.
        if let Some(t) = self.st.timer.as_ref().filter(|t| !t.counts_up()) {
            let t = KeptTimer { total: t.total, left: t.left().as_millis() as i64, at: util::now(), paused: t.paused.is_some(), focus: t.focus };
            let _ = store::save(&file("timer.json"), &t);
        }
    }

    fn timer_done(&mut self) {
        let Some(t) = self.st.timer.take() else { return };
        self.st.retire_timer_actions();
        self.sync_volume_feedback();
        unsafe {
            let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONASTERISK);
        }
        let len = smooth_core::date::exact(t.total);
        self.say(if t.focus { tr("Focus is over") } else { tr("Time is up") }, &len);
        self.dirty |= topic::TIMER;
    }

    fn battery_edit_panel(&self)->bool{
        matches!(self.panel(),Some(What::Quick(Quick::Bluetooth)|What::Settings(_)))
    }
    pub(crate) fn retire_battery_edits(&mut self){
        self.st.retire_battery_edits();
        // Settings excludes NET from its topics. Retiring a command must
        // replace it on the next compose even there, including search rows.
        if self.battery_edit_panel(){self.dirty|=topic::VIEW;}
    }
    fn battery_control_visible(&self)->bool{
        !self.run.hands_off&&win::display_inputs_current()&&!self.st.display_profiles.pending()&&self.screens.iter().any(|s|
            self.st.cfg.bar.order.iter().any(|i|crate::views::bar::headset_control_on(&self.st,*i,s.m.id)))
    }
    fn radio_battery_pinned(&self)->bool{
        self.battery_control_visible()&&crate::views::device_battery::track_pinned_receiver(&self.st)
    }

    fn clear_headsetcontrol_rows(&mut self) {
        if self.st.battery_history.revoke_adapter(){self.dirty|=topic::NET;}
        if let Some(devices) = &mut self.st.radio_devices {
            if crate::headsetcontrol::strip_adapter_rows(devices) {
                self.retire_battery_edits();
                self.dirty |= topic::NET;
            }
        }
    }

    fn configure_headsetcontrol(&mut self) {
        // Diagnostic/hands-off processes must not run persisted external providers.
        let allow = !self.run.hands_off && !self.run.trial;
        let cfg = allow.then(|| self.st.cfg.bar.headsetcontrol.as_ref()).flatten();
        let scan = win::display_inputs_current()&&!self.st.display_profiles.pending() &&
            (self.radio_battery_pinned() || self.panel() == Some(&What::Quick(Quick::Bluetooth)));
        self.st.headsetcontrol_status = self.headsetcontrol.configure(cfg);
        if !allow {
            self.st.headsetcontrol_status = crate::headsetcontrol::Status::PreviewDisabled;
        }
        self.clear_headsetcontrol_rows();
        self.dirty |= topic::VIEW;
        self.to.radio_devices.request(&self.headsetcontrol, scan);
    }

    pub fn choose_headsetcontrol(&mut self, monitor: isize) {
        if self.run.hands_off || self.run.trial || !self.headsetcontrol.begin_choose(self.st.cfg.bar.headsetcontrol.is_some()) {
            return;
        }
        self.st.headsetcontrol_status = crate::headsetcontrol::Status::Choosing;
        self.dirty |= topic::VIEW;
        let owner = self.screen(monitor).map_or(0, |s| s.input);
        crate::headsetcontrol::choose(&self.link, owner, tr("Choose official HeadsetControl executable"));
    }

    pub fn approve_headsetcontrol(&mut self) {
        if self.run.hands_off || self.run.trial { return; }
        if let Some(approval) = self.headsetcontrol.accept(self.st.cfg.bar.headsetcontrol.is_some()) {
            self.set(|c| c.bar.headsetcontrol = Some(approval));
        }
    }

    pub fn remove_headsetcontrol(&mut self) {
        if self.run.hands_off || self.run.trial { return; }
        if self.st.cfg.bar.headsetcontrol.is_some() {
            self.set(|c| c.bar.headsetcontrol = None);
        } else {
            self.headsetcontrol.discard_candidate();
            self.st.headsetcontrol_status = crate::headsetcontrol::Status::Disabled;
            self.dirty |= topic::VIEW;
        }
    }

    // Settings and files.

    fn update_drop_access(&mut self) {
        // The overlay map independently rejects each hidden/covered monitor;
        // an active fullscreen game must not disable an intentional drop on another.
        let live=self.visible && !self.run.hands_off && !self.st.display_profiles.pending() && win::display_inputs_current();
        win::set_drop_access(live && self.st.cfg.home.stash,live && self.st.cfg.bar.drag_delay>0);
        if !live {self.drag_hover.suspend();self.cancel(Tick::DragRestore);}
        else if self.st.cfg.bar.drag_delay==0 {self.drag_hover.clear_hover();self.cancel(Tick::DragRestore);}
    }

    /// A preview/import or clipboard action is valid only on its current
    /// rendered Settings surface, never on a stale or retiring row.
    pub(crate) fn theme_share_visible(&self,act:&Act,at:crate::acts::At)->bool {
        if self.run.hands_off||self.run.trial||!self.visible||self.quit
            ||!win::display_inputs_current()||self.st.display_profiles.pending()
            ||self.shown.menu.is_some()||at.slot!=Slot::Sheet
            ||!crate::views::settings::theme_share_action_current(&self.st,act){return false;}
        let Some(panel)=self.shown.panel.as_ref().filter(|p|p.monitor==at.monitor&&matches!(p.what,What::Settings(_)))else{return false;};
        let visible=|h|unsafe{IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()};
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&visible(s.input)&&visible(s.show))else{return false;};
        if self.front()!=self.screens.iter().position(|s|s.m.id==at.monitor).map(|n|(n,Slot::Sheet)){return false;}
        let Some(sheet)=screen.surface(Slot::Sheet).filter(|s|s.what==panel.what)else{return false;};
        let Some(key)=crate::search_identity::activation_key(act,None)else{return false;};
        sheet.page.order().into_iter().any(|place|{
            let (Some(spot),Some(r))=(sheet.page.spot(place),sheet.page.place(place))else{return false;};
            crate::search_identity::activation_key(&spot.act,None).as_ref()==Some(&key)
                &&(!matches!(place,Place::Body(_))||sheet.page.in_view(r))
                &&r.offset(sheet.rect.x,sheet.rect.y)==at.from
        })
    }

    /// New settings file actions use the exact composed Appearance card and
    /// ephemeral command stamp, not a stale hit, search alias or tray menu.
    fn portable_settings_visible(&self,command:crate::settings_file::Command,at:crate::acts::At)->bool{
        if self.run.hands_off||self.run.trial||!self.visible||self.quit||self.config_save_blocked
            ||!win::display_inputs_current()||self.st.display_profiles.pending()||self.shown.menu.is_some()
            ||at.slot!=Slot::Sheet||self.st.settings_choice!=Some(SettingsChoice::PortableSettings)
            ||!self.st.draft(Field::SettingsSearch).trim().is_empty()||!self.st.settings_file.available(command){return false;}
        if !self.shown.panel.as_ref().is_some_and(|p|p.monitor==at.monitor&&p.what==What::Settings(Page::Look)){return false;}
        let visible=|h|unsafe{IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()};
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&visible(s.input)&&visible(s.show))else{return false;};
        if self.front()!=self.screens.iter().position(|s|s.m.id==at.monitor).map(|n|(n,Slot::Sheet)){return false;}
        let Some(sheet)=screen.surface(Slot::Sheet).filter(|s|s.what==What::Settings(Page::Look))else{return false;};
        sheet.page.order().into_iter().any(|place|{
            let (Some(spot),Some(r))=(sheet.page.spot(place),sheet.page.place(place))else{return false;};
            matches!(&spot.act,Act::PortableSettings(next) if next==&command)
                &&(!matches!(place,Place::Body(_))||sheet.page.in_view(r))&&r.offset(sheet.rect.x,sheet.rect.y)==at.from
        })
    }
    pub(crate) fn portable_settings_action(&mut self,command:crate::settings_file::Command,at:crate::acts::At){
        use crate::settings_file::{Notice,Op,Request};
        if !self.portable_settings_visible(command,at){return;}
        self.set_field(None);
        if !self.portable_settings_visible(command,at){return;}
        match command.op{
            Op::Export|Op::Choose=>{
                let request=if command.op==Op::Export{
                    let Some(bytes)=crate::settings_file::export(&self.st.cfg)else{
                        self.st.settings_file.fail(Notice::Invalid);self.dirty|=topic::VIEW;return;
                    };
                    Request::Export(bytes)
                }else{Request::Import};
                if let Some(ticket)=self.st.settings_file.begin(command){
                    let owner=self.screen(at.monitor).map_or(0,|s|s.input);
                    crate::settings_file::choose(&self.link,owner,ticket,request);
                }
            }
            Op::ResetAppearance=>self.st.settings_file.preview_defaults(command,&self.st.cfg),
            Op::ToggleAppearance|Op::ToggleLayout|Op::TogglePreferences=>self.st.settings_file.toggle_group(command),
            Op::Review=>self.st.settings_file.review(command,&self.st.cfg),
            Op::Discard=>self.st.settings_file.discard(command),
            Op::Apply|Op::Undo=>{
                let revision=self.st.settings_file.revision();
                let Some(plan)=self.st.settings_file.take_plan(command)else{return;};
                // The normal settings transaction calls Config::repair.
                // Preflight that exact normalization on a clone and refuse
                // if it would alter unrelated local settings or memberships.
                let mut candidate=self.st.cfg.clone();
                if !plan.apply(&mut candidate,revision){
                    self.st.settings_file.fail(Notice::Changed);self.dirty|=topic::VIEW;return;
                }
                let mut repaired=candidate.clone();repaired.repair();
                if repaired!=candidate{
                    self.st.settings_file.fail(Notice::Changed);self.dirty|=topic::VIEW;return;
                }
                self.st.clear_colour_edits();
                self.set(|c|*c=candidate);
                let saved=self.flush_config(ConfigFlush::Explicit);
                self.st.settings_file.finish_apply(plan,&self.st.cfg,saved,command.op==Op::Undo);
                self.st.drafts.remove(&Field::Background);
            }
        }
        self.dirty|=topic::VIEW;
    }

    /// Preview-only display profile rules use the current actual Settings
    /// row and a fresh full native enumeration, never the filtered overlay
    /// list or a remembered display address. All mutations require a click.
    pub(crate) fn edit_workspace_suggestion(&mut self,action:smooth_core::workspace_suggestions::Action,at:crate::acts::At){
        use smooth_core::workspace_suggestions::Action;
        let act=Act::WorkspaceSuggestion(action.clone());
        if self.run.hands_off||self.run.trial||!self.visible||self.quit||!self.display_focus_current()||self.shown.menu.is_some()||at.slot!=Slot::Sheet||
            !crate::views::settings::workspace_suggestion_action_current(&self.st,&act){return;}
        let Some(panel)=self.shown.panel.as_ref().filter(|p|p.monitor==at.monitor&&matches!(p.what,What::Settings(_)))else{return;};
        let visible=|h|unsafe{IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()};
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&visible(s.input)&&visible(s.show))else{return;};
        if self.front()!=self.screens.iter().position(|s|s.m.id==at.monitor).map(|n|(n,Slot::Sheet)){return;}
        let Some(sheet)=screen.surface(Slot::Sheet).filter(|s|s.what==panel.what)else{return;};
        let Some(key)=crate::search_identity::activation_key(&act,None)else{return;};
        let rendered=sheet.page.order().into_iter().any(|place|{
            let (Some(spot),Some(r))=(sheet.page.spot(place),sheet.page.place(place))else{return false;};
            crate::search_identity::activation_key(&spot.act,None).as_ref()==Some(&key)&&
                (!matches!(place,Place::Body(_))||sheet.page.in_view(r))&&r.offset(sheet.rect.x,sheet.rect.y)==at.from
        });
        if !rendered{return;}
        self.set_field(None);
        if let Some(expected)=action.observation(){
            let epoch=win::display_epoch();let (all,complete)=util::monitors_with_proof();let actual=complete.then(||Self::workspace_observation(epoch,&all)).flatten();
            if win::display_epoch()!=epoch||!self.display_focus_current()||actual.as_ref()!=Some(expected)||self.st.workspace_observation.as_ref()!=Some(expected){return;}
        }
        if !crate::views::settings::workspace_suggestion_action_current(&self.st,&act){return;}
        match action {
            Action::Toggle{before,..}=>{
                self.st.workspace_suggestion_dismissed=None;
                self.set(|c|c.workspace_suggestions.enabled=!before);self.persist_pin_settings();
            }
            Action::Bind(binding)=>{
                let mut applied=false;self.set(|c|{applied=binding.apply_proven(c);});
                if applied{self.st.workspace_suggestion_dismissed=None;self.persist_pin_settings();}
            }
            Action::Remove{rule,..}=>{let mut removed=false;self.set(|c|{removed=c.workspace_suggestions.remove(&rule);});if removed{self.persist_pin_settings();}}
            Action::Dismiss(plan)=>{
                self.st.workspace_suggestion_dismissed=Some(plan.dismissed());self.st.retire_workspace_suggestion_edits();
            }
            Action::Apply(plan)=>{
                // Existing workspace semantics, including one-step layout
                // undo; no auto-save of a profile or mutation of live pins.
                let mut applied=false;self.set(|c|{applied=plan.apply_proven(c);});
                if applied{self.st.clear_colour_edits();self.st.retire_theme_share();self.st.retire_panel_merge();self.st.workspace_suggestion_dismissed=Some(plan.dismissed());}
            }
        }
        self.dirty|=topic::VIEW;
    }

    /// Local panel grouping has the same current Settings sheet/rectangle
    /// proof for pointer, keyboard and queued accessibility invocations.
    pub(crate) fn edit_panel_merge(&mut self,act:Act,at:crate::acts::At){
        if self.run.hands_off||self.run.trial||!self.visible||self.quit
            ||!win::display_inputs_current()||self.st.display_profiles.pending()
            ||self.shown.menu.is_some()||at.slot!=Slot::Sheet
            ||!crate::views::settings::panel_merge_action_current(&self.st,&act){return;}
        let Some(panel)=self.shown.panel.as_ref().filter(|p|p.monitor==at.monitor&&matches!(p.what,What::Settings(_)))else{return;};
        let visible=|h|unsafe{IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()};
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&visible(s.input)&&visible(s.show))else{return;};
        if self.front()!=self.screens.iter().position(|s|s.m.id==at.monitor).map(|n|(n,Slot::Sheet)){return;}
        let Some(sheet)=screen.surface(Slot::Sheet).filter(|s|s.what==panel.what)else{return;};
        let Some(key)=crate::search_identity::activation_key(&act,None)else{return;};
        let Some(place)=sheet.page.order().into_iter().find(|&place|{
            let (Some(spot),Some(r))=(sheet.page.spot(place),sheet.page.place(place))else{return false;};
            crate::search_identity::activation_key(&spot.act,None).as_ref()==Some(&key)
                &&(!matches!(place,Place::Body(_))||sheet.page.in_view(r))
                &&r.offset(sheet.rect.x,sheet.rect.y)==at.from
        })else{return;};
        let input=screen.input;
        let focused=at.keyboard&&self.focus==Some((input,Slot::Sheet,place))&&wins::foreground()==input;
        self.set_field(None);
        if !crate::views::settings::panel_merge_action_current(&self.st,&act){return;}
        let revision=self.st.panel_merge_preview_revision;
        let head=Act::SettingsChoice(SettingsChoice::MergeTrayPanels);
        let mut focus_next=None;
        match act {
            Act::PanelMergeSelect(source)=>{
                if self.st.panel_merge_source.as_ref()!=Some(&source){
                    // Selection changes have their own epoch even if the
                    // user later returns to exactly the same group.
                    self.st.select_panel_merge_source(source.id());
                    focus_next=self.st.panel_merge_source.clone().map(Act::PanelMergeSelect);
                }
            }
            Act::PanelMergeBack(_)=>{
                self.st.clear_panel_merge_source();focus_next=Some(head.clone());
            }
            Act::PanelMerge(plan)=>{
                let next_revision=self.st.panel_merge_revision.saturating_add(1);
                // No live edit until the scratch repaired configuration
                // proves the exact inverse can be recorded unconditionally.
                let Some((candidate,inverse))=plan.prepare_config(&self.st.cfg,revision,next_revision)else{return;};
                self.set(|c|*c=candidate);
                if inverse.current(&self.st.cfg.bar,self.st.panel_merge_revision){
                    self.st.panel_merge_undo=Some(inverse);
                    self.persist_pin_settings();
                    focus_next=Some(self.st.panel_merge_undo.clone().map_or_else(||head.clone(),Act::PanelMergeUndo));
                }
            }
            Act::PanelMergeUndo(undo)=>{
                let layout_revision=self.st.panel_merge_revision;
                let Some(candidate)=undo.prepare_config(&self.st.cfg,layout_revision)else{return;};
                self.set(|c|*c=candidate);
                self.st.panel_merge_undo=None;self.persist_pin_settings();focus_next=Some(head);
            }
            _=>return,
        }
        if let Some(target)=focus_next{
            // The old action was removed. Focus the new exact selection,
            // Undo or editor header after composition, only for the owner.
            self.show_focus(None);
            if focused{
                self.panel_merge_focus_next=Some(crate::input::PanelMergeFocus::new(input,at.monitor,self.st.panel_merge_revision,target));
            }
        }
        self.dirty|=topic::VIEW|topic::TRAY;
    }

    /// An actual rendered profile command carries its exact display name,
    /// topology generation and previous value. A queued UIA action must not
    /// edit another screen after Windows changes display identities.
    pub(crate) fn edit_status_order(&mut self,act:Act,at:crate::acts::At){
        if self.run.hands_off||!self.visible||self.quit||!win::display_inputs_current()||self.st.display_profiles.pending()
            ||self.shown.menu.is_some()||at.slot!=Slot::Sheet||!crate::views::settings::status_order_action_current(&self.st,&act){return;}
        let target=match &act{Act::StatusSelect(target,_)|Act::StatusMove(target,_)=>target,_=>return};
        if target.monitor()!=at.monitor {return;}
        let Some(panel)=self.shown.panel.as_ref().filter(|p|p.monitor==at.monitor&&matches!(p.what,What::Settings(_)))else{return;};
        let visible=|h|unsafe{IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()};
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&visible(s.input)&&visible(s.show))else{return;};
        if self.front()!=self.screens.iter().position(|s|s.m.id==at.monitor).map(|n|(n,Slot::Sheet)){return;}
        let Some(sheet)=screen.surface(Slot::Sheet).filter(|s|s.what==panel.what)else{return;};
        let same=|other:&Act|match (&act,other){
            (Act::StatusSelect(a,item),Act::StatusSelect(b,other))=>a==b&&item==other,
            (Act::StatusMove(a,step),Act::StatusMove(b,other))=>a==b&&step==other,
            _=>false,
        };
        let Some(place)=sheet.page.order().into_iter().find(|&place|{
            let Some(spot)=sheet.page.spot(place)else{return false;};
            let Some(r)=sheet.page.place(place)else{return false;};
            same(&spot.act)&&(!matches!(place,Place::Body(_))||sheet.page.in_view(r))&&r.offset(sheet.rect.x,sheet.rect.y)==at.from
        })else{return;};
        let input=screen.input;
        let focused=at.keyboard&&self.focus==Some((input,Slot::Sheet,place))&&wins::foreground()==input;
        match act {
            Act::StatusSelect(_,item)=>{self.st.status_selected=Some(item);self.dirty|=topic::VIEW;}
            Act::StatusMove(target,step)=>{
                let rows=crate::views::settings::status_order_items(&self.st,at.monitor);
                let mut order=target.previous().clone();
                if order.apply_step(&self.st.cfg.bar.default_status_order(),&rows,&step){
                    let mut applied=false;
                    self.set(|c|{applied=target.apply_proven(&mut c.bar,order);});
                    if applied&&focused {if let Some(current)=self.st.display_profiles.status_target(&self.st.cfg.bar,at.monitor){
                        self.status_focus_next=Some(crate::input::StatusFocus::new(input,at.monitor,&step,current));
                    }}
                    if applied {self.persist_pin_settings();}
                }
            }
            _=>{}
        }
    }
    pub(crate) fn edit_display_profile(&mut self,edit:smooth_core::display_profiles::Edit,at:crate::acts::At) {
        if self.run.hands_off || !self.visible || !self.st.display_profiles.valid(&self.st.cfg.bar,&edit) {return;}
        let Some(screen)=self.screen(at.monitor) else {return;};
        let Some(sheet)=screen.surface(Slot::Sheet) else {return;};
        if !display_profile_sheet(self.shown.panel.as_ref(),at.monitor,at.slot,Some(&sheet.what),
            screen.profile_inputs_ready(),self.shown.menu.is_some()) {return;}
        // Reprove the exact currently visible rendered command and its hit
        // rectangle. Pointer, keyboard and UIA all supply that same rectangle.
        let rendered=sheet.page.order().into_iter().any(|place| {
            let Some(spot)=sheet.page.spot(place) else {return false;};
            let Some(r)=sheet.page.place(place) else {return false;};
            matches!(&spot.act,Act::DisplayProfile(current) if current==&edit) &&
                (!matches!(place,Place::Body(_)) || sheet.page.in_view(r)) &&
                r.offset(sheet.rect.x,sheet.rect.y)==at.from
        });
        if !rendered{return;}
        let current:Vec<_>=self.monitors().into_iter().map(|m|(m.id,m.name)).collect();
        if !self.st.display_profiles.matches(&current) {return;}
        self.set(|c|{edit.apply_proven(&mut c.bar);});
    }
    pub(crate) fn edit_disk_activity(&mut self,edit:crate::disk_activity_choice::Edit,at:crate::acts::At){
        if self.run.hands_off||self.run.trial||!self.visible||self.quit||!win::display_inputs_current()
            ||self.shown.menu.is_some()||at.slot!=Slot::Sheet||at.monitor!=edit.monitor{return;}
        self.sync_stats_scope(false); // revoke only; Settings cannot request a provider sample
        if !self.st.disk_activity_edit_current(edit)||edit.scope!=self.stats_scope.current().activity.filter(|s|*s!=0&&*s!=u64::MAX){return;}
        let Some(panel)=self.shown.panel.as_ref().filter(|p|matches!(p.what,What::Settings(_))&&p.monitor==at.monitor)else{return;};
        let visible=|h|unsafe{IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()};
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&s.side!=Side::Gone&&!s.touch_workspace_blocked()&&visible(s.show)&&visible(s.input))else{return;};
        if !self.front().is_some_and(|(n,slot)|slot==at.slot&&self.screens[n].m.id==at.monitor){return;}
        let Some(surface)=screen.surface(at.slot).filter(|s|s.what==panel.what)else{return;};
        let rendered=surface.page.order().into_iter().any(|place|{
            let Some(spot)=surface.page.spot(place)else{return false;};let Some(r)=surface.page.place(place)else{return false;};
            matches!(&spot.act,Act::DiskActivitySelect(current) if *current==edit)
                &&(!matches!(place,crate::surface::Place::Body(_))||surface.page.in_view(r))&&r.offset(surface.rect.x,surface.rect.y)==at.from
        });
        if !rendered||!self.st.disk_activity_edit_current(edit){return;}
        let rows=self.st.disk_activity_rows().collect::<Vec<_>>();
        // A purely local visual choice; no Config save and no native command.
        if self.st.disk_choice.apply(edit,rows.into_iter()) {self.dirty|=topic::STATS|topic::DISK_TARGETS;}
    }
    pub(crate) fn edit_battery_pin(&mut self,edit:crate::views::device_battery::Edit,at:crate::acts::At){
        if self.run.hands_off||self.run.trial||!self.visible||self.quit||!win::display_inputs_current()||self.st.display_profiles.pending()
            ||self.shown.menu.is_some()||!edit.current(&self.st){return;}
        let Some(panel)=self.shown.panel.as_ref().filter(|p|p.monitor==at.monitor)else{return;};
        let quick=panel.what==What::Quick(Quick::Bluetooth);
        if !(quick||matches!(panel.what,What::Settings(_))&&at.slot==Slot::Sheet){return;}
        let visible=|h|unsafe{IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()};
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&s.side!=Side::Gone&&visible(s.show)&&visible(s.input))else{return;};
        if matches!(at.slot,Slot::Bar(i) if !screen.side.shows(i)||!self.st.bar_shows(at.monitor,i)){return;}
        if self.front()!=self.screens.iter().position(|s|s.m.id==at.monitor).map(|n|(n,at.slot)){return;}
        let Some(surface)=screen.surface(at.slot).filter(|s|s.what==panel.what)else{return;};
        let rendered=surface.page.order().into_iter().any(|place|{
            let Some(spot)=surface.page.spot(place)else{return false;};
            let Some(r)=surface.page.place(place)else{return false;};
            matches!(&spot.act,Act::BatteryPin(current) if current==&edit)&&
                (!matches!(place,Place::Body(_))||surface.page.in_view(r))&&r.offset(surface.rect.x,surface.rect.y)==at.from
        });
        if !rendered{return;}
        let Some(pins)=crate::views::device_battery::apply_edit(&self.st,&edit,quick)else{return;};
        self.set(|cfg|cfg.bar.battery_pins=pins);
        self.persist_pin_settings();
    }
    /// Change the settings and do whatever follows from the change.
    pub fn set(&mut self, f: impl FnOnce(&mut Config)) {
        let was = self.st.cfg.clone();
        let saver_was=self.st.pause_wave_for_saver();
        f(&mut self.st.cfg);
        self.st.cfg.repair();
        self.st.retain_current_colour_edits();
        if was.bar.disk!=self.st.cfg.bar.disk||was.bar.order.contains(&Island::Disk)!=self.st.cfg.bar.order.contains(&Island::Disk){
            self.st.disk_choice.clear_selection();self.dirty|=topic::DISK_TARGETS;
        }
        if was.general.hibernate_menu!=self.st.cfg.general.hibernate_menu{
            self.retire_hibernate_offers();
        }
        if discord_voice_source_changed(&was.bar,&self.st.cfg.bar){
            // Retire exact originating visibility/placement on any explicit
            // voice opt-out or geometry/monitor change. In-flight native
            // effects retain the worker's same-phase uncertainty only.
            self.stop_discord();if self.discord_demand(){self.after(Tick::Discord,0);}
        }
        self.saver_wave_changed(saver_was);
        if was.bar.gpu!=self.st.cfg.bar.gpu||was.bar.order.contains(&Island::Gpu)!=self.st.cfg.bar.order.contains(&Island::Gpu){
            self.st.retire_gpu_select();
            if self.st.gpu_explicit_id().is_none(){self.st.gpu_explicit=None;}
        }
        if was.home.timer!=self.st.cfg.home.timer||was.home.timer_presets!=self.st.cfg.home.timer_presets{
            self.st.retire_timer_actions();
            if self.shown.menu.as_ref().is_some_and(|p|matches!(p.what,What::Menu(Menu::TimerPresets(_)))){self.close_menu();}
            self.dirty|=topic::TIMER|topic::VIEW;
        }
        if was.bar!=self.st.cfg.bar||was.look!=self.st.cfg.look||was.general.clock!=self.st.cfg.general.clock
            ||was.general.clock_seconds!=self.st.cfg.general.clock_seconds||was.general.status_date!=self.st.cfg.general.status_date
            ||was.general.regional_clock_digits!=self.st.cfg.general.regional_clock_digits||was.general.language!=self.st.cfg.general.language{
            self.st.side_layout_revision=self.st.side_layout_revision.wrapping_add(1);
        }
        if was.bar.edge_glow&&!self.st.cfg.bar.edge_glow {
            for screen in &self.screens{screen.clear_edge_glow();}
        }
        if was.bar.experimental_touch!=self.st.cfg.bar.experimental_touch{self.sync_touch_policy();}
        if was.bar.hover_previews!=self.st.cfg.bar.hover_previews{self.reconcile_hover_previews(true);}
        if was.general.layout_language_hint!=self.st.cfg.general.layout_language_hint{self.clear_layout_hint();}
        if was.bar.shift_click_new_window!=self.st.cfg.bar.shift_click_new_window{self.retire_shift_click();}
        if !was.bar.locked&&self.st.cfg.bar.locked{self.cancel_locked_layout_drag();}
        if was.general.switch_this_screen!=self.st.cfg.general.switch_this_screen{
            self.cancel_switch_for_action();
        }
        self.st.theme_share_changed(&was);
        if was.home.calendar!=self.st.cfg.home.calendar
            ||was.general.week_starts_monday!=self.st.cfg.general.week_starts_monday
            ||was.general.secondary_calendar!=self.st.cfg.general.secondary_calendar
            ||was.general.secondary_calendar_month!=self.st.cfg.general.secondary_calendar_month {
            self.st.retire_agenda_edits();
            self.dirty|=topic::AGENDA;
        }
        let date_changed = was.general.status_date != self.st.cfg.general.status_date
            || was.general.regional_clock_digits != self.st.cfg.general.regional_clock_digits;
        let desktop_index_changed=was.bar.virtual_desktop_indicator!=self.st.cfg.bar.virtual_desktop_indicator;
        if desktop_index_changed{self.revoke_desktop_index();}
        if date_changed { self.st.invalidate_status_date(); }
        if was.workspace_suggestions!=self.st.cfg.workspace_suggestions||
            ((was.workspace_suggestions.enabled||self.st.cfg.workspace_suggestions.enabled)&&
             (was.workspaces!=self.st.cfg.workspaces||was.bar.displays!=self.st.cfg.bar.displays||
              smooth_core::workspace::Workspace::capture(&was)!=smooth_core::workspace::Workspace::capture(&self.st.cfg))){
            self.st.retire_workspace_suggestion_edits();
        }
        if desktop_index_changed||smooth_core::panel_merge::layout_changed(&was.bar,&self.st.cfg.bar)
            ||was.general.interface_percent()!=self.st.cfg.general.interface_percent()
            ||was.general.clock_seconds!=self.st.cfg.general.clock_seconds||date_changed||was.look.compact!=self.st.cfg.look.compact
            ||was.look.font!=self.st.cfg.look.font||was.previous_workspace!=self.st.cfg.previous_workspace {
            self.st.retire_panel_merge();
        }
        if was.bar!=self.st.cfg.bar||was.general.interface_percent()!=self.st.cfg.general.interface_percent()||date_changed{
            self.cancel_status_drag();
        }
        if desktop_index_changed||was.bar.status_order!=self.st.cfg.bar.status_order||was.bar.displays!=self.st.cfg.bar.displays||was.bar.all_screens!=self.st.cfg.bar.all_screens{
            // Retire old display/scope actions even if an explicit off/on
            // sequence later returns to an identical value.
            self.st.display_profiles.retire_edits();
        }
        if desktop_index_changed||was.bar.status_order!=self.st.cfg.bar.status_order||date_changed{
            // The same positional hit slot may now describe another widget.
            for screen in &mut self.screens{screen.invalidate_profile_inputs();}
            let status=Slot::Bar(Island::Status);
            let affected=|s| s==status || (date_changed && matches!(s,Slot::Bar(_)));
            if self.hover.is_some_and(|(_,s,_)|affected(s)){self.hover=None;self.shown.tip=None;self.cancel(Tick::Tip);}
            if self.focus.is_some_and(|(_,s,_)|affected(s)){self.show_focus(None);}
        }
        if was.bar.battery_pins!=self.st.cfg.bar.battery_pins||was.bar.headsetcontrol!=self.st.cfg.bar.headsetcontrol
            ||was.bar.displays!=self.st.cfg.bar.displays||was.bar.all_screens!=self.st.cfg.bar.all_screens
            ||was.bar.floating_panels!=self.st.cfg.bar.floating_panels||was.bar.order!=self.st.cfg.bar.order
            ||was.bar.hidden_controls!=self.st.cfg.bar.hidden_controls||was.bar.tray_groups!=self.st.cfg.bar.tray_groups {
            self.retire_battery_edits();
        }
        if was.general.group_brightness!=self.st.cfg.general.group_brightness||was.bar.all_screens!=self.st.cfg.bar.all_screens{self.retire_brightness_group_view();}
        if was.general.resume_apps && !self.st.cfg.general.resume_apps{self.clear_session();}
        if was.bar.tray_toggle!=self.st.cfg.bar.tray_toggle{self.clear_tray_toggle();}
        if was.general.show_app_audio_routing!=self.st.cfg.general.show_app_audio_routing{
            self.st.retire_sound_controls();
        }
        if was.bar.displays!=self.st.cfg.bar.displays || was.bar.apps_on!=self.st.cfg.bar.apps_on || was.bar.all_screens!=self.st.cfg.bar.all_screens {
            self.clear_power_scope();
            // A previous mirrored task's activation lease cannot outlive a
            // switch to local-only scope. Retire without restoring any focus.
            self.cancel_focus_for_new_switch();
            // Old composed maps may still contain an island or a Start icon
            // which the user just hid. Cancel these leases before any native
            // pointer/drop/worker callback can use the retiring scene.
            self.st.invalidate_tray_access();self.clear_tray_menu();self.cancel_tray_loan();
            for s in &mut self.screens {s.invalidate_profile_inputs();}
            self.drag_hover.suspend();self.cancel(Tick::DragRestore);
            self.hover=None;self.shown.tip=None;self.cancel(Tick::Tip);
            if self.focus.is_some_and(|(_,slot,_)|matches!(slot,Slot::Bar(_))){self.show_focus(None);}
            self.cancel_status_drag();
            use crate::input::Grab;
            if matches!(self.grab,Grab::Press{slot:Slot::Bar(_),..}|Grab::App(..)|Grab::IslandPress{..}|Grab::Island(..)|Grab::LocalIsland(_)|Grab::TrayIcon{..}|Grab::Window){
                // Do not call let_go: it may commit a drag to the old layout.
                self.grab=Grab::None;self.shown.held=None;self.shown.cargo=None;win::capture(None);
            }
            // The profile can retire the sole audio visualization consumer.
            if !self.screens.iter().any(|s|s.has_wave(&self.st)) && self.level_feed.transition(false).is_some(){
                self.cancel(Tick::WaveIdle);audio::stop_listening();self.st.levels=[0.0;audio::BANDS];
            }
            self.after(Tick::RadioBattery,0);
        }
        if !was.general.ctrl_esc_key && self.st.cfg.general.ctrl_esc_key {self.st.ctrl_esc_gate.reenable();}
        if was.general.ctrl_esc_key!=self.st.cfg.general.ctrl_esc_key {self.sync_discrete_shortcuts();}
        if was.general.volume_feedback!=self.st.cfg.general.volume_feedback||was.general.media_keys!=self.st.cfg.general.media_keys
            ||was.alerts.do_not_disturb!=self.st.cfg.alerts.do_not_disturb{self.sync_volume_feedback();}
        if was.general.lock_key_hint!=self.st.cfg.general.lock_key_hint {
            self.st.lock_key_hint=None;
            keys::configure_lock_hint(self.lock_key_hint_allowed());
            self.dirty|=topic::PILL;
        }
        let claude=(self.st.cfg.ai.claude||self.st.cfg.ai.claude_desktop)&&!self.run.hands_off&&!self.quit;
        let sources_changed=was.ai.claude_desktop!=self.st.cfg.ai.claude_desktop || was.ai.claude!=self.st.cfg.ai.claude;
        if sources_changed {self.claude_access.set_enabled(false);}
        if self.claude_access.set_enabled(claude) || sources_changed {
            // Old built-in rows may have shared the legacy Claude ID with T3.
            // Clear that projection now, not the independently authorized T3
            // source or its settings. The next current worker repopulates it.
            self.st.accounts.retain(|p| p.id!="claude"&&p.id!=usage::CLAUDE_HISTORY);
            self.used_up.retain(|(id,_,_),_| id!="claude"&&id!=usage::CLAUDE_HISTORY);
            self.st.claude_ready=claude&&self.st.cfg.ai.claude&&crate::install::claude_ready();
            self.dirty|=topic::LIMITS|topic::VIEW;
        }
        let codex=self.st.cfg.ai.codex&&!self.run.hands_off&&!self.quit;
        if self.codex_access.set_enabled(codex){
            self.st.accounts.retain(|p|p.id!=usage::CODEX_HISTORY);
            self.used_up.retain(|(id,_,_),_|id!=usage::CODEX_HISTORY);
            self.dirty|=topic::LIMITS|topic::VIEW;
        }
        self.sync_media_refresh(false);
        self.sync_power_scope(false);
        self.sync_stats_scope(false);
        self.sync_notification_demand();
        // Revoke worker consent before any settings-driven window or UI work.
        self.to.clips.set_enabled(self.st.cfg.feeds.clipboard && !self.run.hands_off);
        self.update_drop_access();
        let now = self.st.cfg.clone();
        if was == now {
            return;
        }
        if was.search.files && !now.search.files {
            self.cancel_file_search();
            self.st.results.retain(|h| !matches!(h.icon, IconRef::File(_)));
        }
        self.unsaved.config = true;
        self.after(Tick::Save, 400);
        if was.bar.tray_groups!=now.bar.tray_groups || was.bar.hidden_controls!=now.bar.hidden_controls ||
            was.bar.order!=now.bar.order {self.st.invalidate_tray_access();}
        if was.alerts.messengers!=now.alerts.messengers {
            self.said.0.clear();
            self.clear_restricted_messenger_codes();
            let mut notes=std::mem::take(&mut self.st.notes);
            for n in &mut notes {self.st.present_note(n);}
            self.st.notes=notes;
            self.st.icons.borrow_mut().retain(|key,_|!key.starts_with(FACE));
            self.st.wanted.borrow_mut().retain(|key|!key.starts_with(FACE));
            // Releasing a presentation restriction may refresh the current
            // permitted listener, never start a new one without demand.
            use smooth_core::messenger::Preview;
            let newly_shown=smooth_core::messenger::APPS.iter().any(|&app|
                was.alerts.messengers.get(app).copied().unwrap_or_default()!=Preview::Message
                && now.alerts.messengers.get(app).copied().unwrap_or_default()==Preview::Message);
            if newly_shown && self.notification_demand() {
                if let Some(worker)=&self.to.notes {let _=worker.send(notify::Cmd::Look);}
            }
        }
        if self.st.toast.as_ref().is_some_and(|t| {
            use smooth_core::messenger::{identify,mode,Preview};
            mode(&now.alerts.messengers,&t.note.aumid,&t.note.app).is_some_and(|(app,preview)|
                preview!=was.alerts.messengers.get(app).copied().unwrap_or_default()
                || !now.alerts.in_pill || self.quiet()
                || t.to==To::Activity&&(!now.alerts.messenger_attention
                    || now.alerts.muted.contains(&t.note.aumid)
                    || now.alerts.muted.iter().any(|id| identify(id,"")==Some(app)))
                || preview==Preview::Off)
        }) {self.st.toast=None;self.dirty|=topic::NOTES;}
        if was.alerts.calendar_reminders != now.alerts.calendar_reminders {
            self.calendar_reminders.option_changed();
            self.calendar_inventory_changed();
            if !now.alerts.calendar_reminders.enabled { self.tick_calendar_reminders(); }
        }
        if !now.alerts.in_pill || self.quiet() { self.clear_calendar_toast(); }
        if was.alerts.codes && !now.alerts.codes { self.clear_code_offers(); }
        if was.alerts.in_pill && !now.alerts.in_pill && self.st.toast.as_ref().is_some_and(|t| t.native_lease.is_some()) {
            self.st.toast = None;
            self.dirty |= topic::NOTES;
        }
        if was.general.clock_seconds != now.general.clock_seconds {
            self.st.set_now(util::now());
            self.cancel(Tick::ClockSecond);
        }
        if was.bar.headsetcontrol != now.bar.headsetcontrol {
            self.configure_headsetcontrol();
        }
        if was.bar.battery_pins.is_empty()!=now.bar.battery_pins.is_empty(){
            // Legacy WirelessBattery native callback and the measured badge
            // have different owners. Never let the retiring render borrow
            // foreground or receive a callback before the next compose.
            self.st.invalidate_tray_access();self.clear_tray_menu();self.cancel_tray_loan();self.clear_tray_toggle();
            for screen in &mut self.screens{screen.invalidate_profile_inputs();}
        }
        if was.bar.battery_pins!=now.bar.battery_pins||!now.bar.battery_pins.is_empty()&&
            (was.bar.hidden_controls!=now.bar.hidden_controls||was.bar.tray_groups!=now.bar.tray_groups||was.bar.order!=now.bar.order){
            let open=self.panel()==Some(&What::Quick(Quick::Bluetooth));
            if self.radio_battery_pinned()||open{self.after(Tick::RadioBattery,0);}
            if !now.bar.battery_pins.is_empty()&&(self.battery_control_visible()||open){
                let _=self.to.net.send(net::Cmd::BluetoothDevices);
            }
        }
        if was.bar.idle_pill!=now.bar.idle_pill||was.bar.idle_pill_text!=now.bar.idle_pill_text{self.dirty|=topic::PILL;}
        if was.bar.song_progress!=now.bar.song_progress{
            media::PILL_PROGRESS.store(false,std::sync::atomic::Ordering::Relaxed);
            self.retire_pill_progress();
            self.dirty|=topic::PILL;
        }
        if was.bar.spotify_only != now.bar.spotify_only {
            self.retire_pill_progress();
            self.reset_spotify_control();
            media::SPOTIFY_ONLY.store(now.bar.spotify_only, std::sync::atomic::Ordering::Relaxed);
            if now.bar.spotify_only && self.st.track.as_ref().is_some_and(|t|!media::spotify_source(&t.app)){
                self.st.track=None;self.st.cover=None;self.cancel(Tick::LostTrack);self.dirty|=topic::MEDIA;
            }
            let _ = self.to.media.send(media::Cmd::Sessions);
            if self.spotify_visible&&!self.st.external_media(){self.prime_spotify();self.later(Tick::Spotify,0);}
        }
        // Tint is just a sprite property. Rebuilding the entire settings window
        // for each slider step also discarded the active scroll and hover state.
        if was.bar.background_opacity!=now.bar.background_opacity {
            for screen in &self.screens {screen.tint_opacity(now.bar.background_opacity);}
        }
        if (was.bar.background_blur,was.bar.background_fade,was.bar.background_frost)!=(now.bar.background_blur,now.bar.background_fade,now.bar.background_frost) {
            self.after(Tick::StripStyle,40);
        }
        if (was.bar.rim_width, was.bar.rim_strength, was.bar.flat_bar, &was.bar.background, was.bar.edge)
            != (now.bar.rim_width, now.bar.rim_strength, now.bar.flat_bar, &now.bar.background, now.bar.edge)
            || was.bar.panel_color!=now.bar.panel_color
            || was.look != now.look || was.general.language != now.general.language
        {
            if was.look.font != now.look.font {
                self.gfx.shared.set_family(&now.look.font);
            }
            self.look();
            if was.look.glass != now.look.glass {
                self.wallpaper();
            }
            // Keep the colour preview responsive. Rebuild composition resources once
            // after the last slider update, not continuously while dragging.
            self.later(Tick::Restyle, 95);
        }
        if was.general.regional_clock_digits!=now.general.regional_clock_digits||was.general.language!=now.general.language{
            self.refresh_regional_clock_digits();
        }
        let rebuild = was.general.interface_percent() != now.general.interface_percent()
            || was.bar.mount!=now.bar.mount
            || self.screens.iter().any(|s|{
                let mount=|b:&smooth_core::config::Bar|self.st.display_profiles.profile(b,s.m.id).map(|p|p.mount).unwrap_or_default();
                mount(&was.bar)!=mount(&now.bar)
            })
            || was.bar.edge != now.bar.edge || was.bar.all_screens != now.bar.all_screens;
        if rebuild {
            // Settings is restored by start_over itself, preserving the
            // exact draft/caret session rather than re-preparing the page.
            // Retain the old reopen behavior for all other panels.
            let open=self.shown.panel.clone().filter(|p|!matches!(p.what,What::Settings(_)));
            let keyboard=self.has_keyboard();
            self.start_over();
            if let Some(p)=open {
                self.open_with_keyboard(p.what,Some(p.monitor),None,keyboard);
            }
        }
        let keys = |c: &Config| {
            let g = &c.general;
            (g.win_key, g.elevated_input, g.alt_tab, g.media_keys, g.clips_key && c.feeds.clipboard,
                g.notifications_key && c.home.notifications, (g.sound_key,g.sound_win_g),(g.ctrl_esc_key,g.system_tools_key),
                g.shortcuts.clone(),c.feeds.clipboard,c.home.notifications)
        };
        let strip = |c: &Config| (c.bar.edge_offset, c.look.compact, c.bar.reserve_space, c.bar.hide);
        if was.general.elevated_input != now.general.elevated_input {
            self.elevated_probe = elevated_input::ForegroundProbe::default();
            // An explicit off/on cycle is a new request. Never re-prompt on
            // mere focus changes after the user declined Windows consent.
            if now.general.elevated_input { self.elevated_attempted=false; }
        }
        // Only a change of shell ownership needs an Explorer handover. Adjusting
        // shortcuts or restoring an auto-hide profile should not wait on Explorer.
        if was.general.replace_taskbar != now.general.replace_taskbar {
            self.take_over();
            self.look_around();
        } else {
            if keys(&was) != keys(&now) { self.take_keys(); }
            if strip(&was) != strip(&now) {
                if !rebuild { self.reserve(); }
                self.look_around();
            }
        }
        if !now.feeds.clipboard { self.retire_clip_ocr();self.st.clip_qr = None; }
        if !now.alerts.shots || !now.feeds.clipboard {
            self.drop_shot();
        }
        if was.weather.town != now.weather.town {
            self.weather_refresh.invalidate();
            self.reset_weather_detail();
            self.st.diagnostics.weather = None;
            self.st.weather = None;
            self.st.towns.retire();
            self.cancel(Tick::Towns);
            self.later(Tick::Weather, 0);
        }
        if was.feeds.calendars != now.feeds.calendars {
            self.st.diagnostics.calendar = None;
            self.st.calendar_sources.clear();self.st.calendar_busy=false;
            self.calendar_refresh.invalidate();
            self.calendar_snapshot.retain(&now.feeds.calendars);
            self.st.replace_calendar_events(self.calendar_snapshot.events().cloned().collect());
            self.calendar_inventory_changed();
            self.dirty|=topic::AGENDA;
            self.later(Tick::Calendars, 0);
        }
        if was.alerts.agents != now.alerts.agents {
            self.after(Tick::Agents, 0);
        }
        if now.ai.refresh_after_edit(&was.ai) {
            self.after(Tick::Limits, 0);
        }
        if now.general.updates && !was.general.updates {
            self.look_for_update();
        }
        if was.feeds.github != now.feeds.github {
            self.st.github.clear();
            self.later(Tick::Github, 0);
        }
        let source_changed = was.bar.native_start_pins != now.bar.native_start_pins || was.bar.native_taskbar_pins != now.bar.native_taskbar_pins;
        let local_start_changed = was.bar.folders != now.bar.folders || was.bar.start_pins != now.bar.start_pins
            || was.bar.start_local_added != now.bar.start_local_added || was.bar.start_local_hidden != now.bar.start_local_hidden
            || was.bar.start_protect_legacy != now.bar.start_protect_legacy || was.bar.start_native_seen != now.bar.start_native_seen
            || was.bar.start_native_folders_seen != now.bar.start_native_folders_seen
            || was.bar.start_restore_v2_once != now.bar.start_restore_v2_once
            || was.bar.start_restore_v2_edits != now.bar.start_restore_v2_edits;
        let pins_changed = source_changed || was.bar.pins != now.bar.pins || local_start_changed || was.bar.follow_start_pins != now.bar.follow_start_pins;
        if source_changed || local_start_changed {
            self.st.rebuild_native_start();
        }
        if was.bar.native_taskbar_pins != now.bar.native_taskbar_pins {
            let pins = self.st.effective_pins();
            smooth_core::tasks::pins_first(&mut self.st.order, &pins);
        }
        if source_changed {
            let start = !was.bar.native_start_pins && now.bar.native_start_pins;
            let taskband = !was.bar.native_taskbar_pins && now.bar.native_taskbar_pins;
            // Re-enable only the selected source. Going fully custom may
            // need one alias read if Taskband has never been loaded.
            self.poll_pin_snapshot(start, taskband);
        }
        if pins_changed || was.bar.dock_unpinned != now.bar.dock_unpinned { self.windows(); }
        if pins_changed { self.dirty |= topic::VIEW | topic::SEARCH; }
        if was.bar.icons != now.bar.icons || was.bar.magnify != now.bar.magnify {
            self.after(Tick::Restyle, 0);
        }
        self.dirty = topic::ALL;
    }

    /// Explicit user pin/group changes should try to persist the whole latest
    /// config now, not wait for an unrelated 400ms settings save.
    pub(crate) fn persist_pin_settings(&mut self) {
        if !self.run.hands_off {self.flush_config(ConfigFlush::Explicit);}
    }

    fn flush_config(&mut self,mode:ConfigFlush)->bool {
        use smooth_core::config_persistence::Attempt;
        if self.config_save_blocked {self.unsaved.config=false;return false;}
        if !self.unsaved.config{return true;}
        if let Some(lease)=self.config_first_write.as_ref(){
            match self.st.cfg.save_first(&file(smooth_core::config::PROFILE_FILE),lease){
                Ok(true)=>{self.config_first_write=None;self.unsaved.config=false;return true;}
                _=>{
                    // Preserve the fifth checkpoint's fail-closed first-write
                    // lease; never retry stale fresh/recovered settings.
                    self.mark_quitting();
                    self.config_save_blocked=true;self.config_first_write=None;self.unsaved.config=false;
                    return false;
                }
            }
        }
        let cfg=&self.st.cfg;let path=file(smooth_core::config::PROFILE_FILE);
        let outcome=self.config_retry.attempt(&mut self.unsaved.config,Instant::now(),mode!=ConfigFlush::Scheduled,||cfg.save(&path).is_ok());
        let pending=self.config_retry.pending();
        if self.st.config_save_pending!=pending{
            self.st.config_save_pending=pending;self.dirty|=topic::VIEW|topic::SEARCH;
        }
        match outcome{
            Attempt::Clean=>true,
            Attempt::Saved{recovered}=>{
                if recovered&&mode!=ConfigFlush::Final&&!self.run.hands_off{self.say(tr("Settings saved"),"");}
                true
            },
            Attempt::Deferred(delay_ms)=>{self.after(Tick::Save,delay_ms);false},
            Attempt::Failed{announce,delay_ms}=>{
                if mode!=ConfigFlush::Final{
                    self.after(Tick::Save,delay_ms);
                    if announce&&!self.run.hands_off{
                        self.say(tr("Settings not saved"),tr("Smooth will retry. Keep it open until the changes are saved."));
                    }
                }
                false
            }
        }
    }

    pub fn save(&mut self) {
        self.flush_config(ConfigFlush::Scheduled);
        self.save_other_stores();
    }
    fn save_other_stores(&mut self){
        // Save failures for other files must never mark an already committed
        // config dirty again, or cancel an earlier config retry appointment.
        let u=std::mem::take(&mut self.unsaved);
        let st=&self.st;
        let mut ok=true;
        if u.todos {ok&=store::save(&file("todos.json"),&st.todos).is_ok();}
        if u.own {ok&=store::save(&file("events.json"),&st.own).is_ok();}
        if u.stash {ok&=store::save(&file("stash.json"),&st.stash).is_ok();}
        if u.opens {ok&=store::save(&file("opens.json"),&st.opens).is_ok();}
        if u.screen {ok&=store::save(&file("screen.json"),&st.screen).is_ok();}
        if !ok{self.unsaved=u;self.after(Tick::Save,30_000);}
        else{self.unsaved.config=u.config;}
    }

    pub(crate) fn claude_setup_allowed(&self)->bool {
        self.st.cfg.ai.claude && !self.run.hands_off && !self.quit && self.claude_access.enabled()
    }
    pub fn quit(&mut self) {
        self.retire_pill_hover();
        self.cancel_unsubmitted_auto_elevation();
        self.metric_dispatch.retire();
        self.stop_discord();
        audio::configure_volume_feedback(false);
        self.retire_brightness_group_view();
        crate::recent_labels::cancel_worker();self.st.recent_label_view.retire();
        self.reset_touch();win::configure_touch(false);
        self.revoke_desktop_index();
        self.claude_access.set_enabled(false);
        self.codex_access.set_enabled(false);
        self.mark_quitting();
        self.clear_media_refresh();self.revoke_spotify_demand();
        self.clear_power_scope();
    }
    fn leave(&mut self) {
        self.cancel_unsubmitted_auto_elevation();
        self.metric_dispatch.retire();
        self.stop_discord();
        audio::configure_volume_feedback(false);
        self.retire_brightness_group_view();
        crate::recent_labels::cancel_worker();self.st.recent_label_view.retire();
        self.reset_touch();win::configure_touch(false);
        self.revoke_desktop_index();
        self.book_save();
        self.clear_media_refresh();self.revoke_spotify_demand();
        self.clear_power_scope();
        self.claude_access.set_enabled(false);
        self.codex_access.set_enabled(false);
        self.sync_discrete_shortcuts();
        self.to.notes_generation.stop();
        self.to.notes = None;
        self.revoke_notification_contents();
        self.to.clips.set_enabled(false);
        self.screen_time();
        // During Fetching the worker may already have committed the binary
        // before the UI receives Ready. Never delay a possible handover with
        // retry sleeps or a modal error; the explicit edit already warned.
        let handover=self.st.update.installing();
        if !self.flush_config(ConfigFlush::Final){
            for &delay in smooth_core::config_persistence::exit_delays(!handover&&!self.run.hands_off){
                if self.config_save_blocked{break;}
                std::thread::sleep(Duration::from_millis(delay));
                if self.flush_config(ConfigFlush::Final){break;}
            }
        }
        self.save_other_stores();
        audio::stop_listening();
        self.stop_elevated_input();
        keys::stop();
        tray::stop();
        self.screens.clear();
        if !self.run.trial {
            taskbar::give_back(Duration::from_secs(2));
        }
        if !handover {
            if self.config_save_blocked {
                crate::install::failed(&windows::core::Error::new(windows::Win32::Foundation::E_FAIL,
                    tr("Smooth closed to protect your settings because the first save was not safe. Check file access and free space, then reopen Smooth.")));
            }else if self.unsaved.config {
                crate::install::failed(&windows::core::Error::new(windows::Win32::Foundation::E_FAIL,
                    tr("Recent settings changes could not be saved. Check file access and free space, then reopen Smooth and repeat the changes.")));
            }
        }
    }

    // For the parts of the program that live in other files.

    pub fn link_host(&self) -> isize {
        self.host
    }
    /// Whose keyboard it was before a panel took it, or 0.
    pub fn before(&self) -> isize {
        self.before
    }
}

/// Start the interface and stay in it until the end.
pub fn start(run: Run) -> Result<()> {
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
    // Animations need it for as long as the thread runs.
    let _queue =
        unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
    // For dragging things onto the bar.
    unsafe { windows::Win32::System::Ole::OleInitialize(None)? };
    App::new(run)?.main_loop();
    Ok(())
}
