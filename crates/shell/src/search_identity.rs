//! Exact search and Stash action binding. A rendered row or detail button is a promise
//! about one exact target and one allowed command, not about a mutable index.
use crate::state::{Act, Field, Hit, IconRef, Menu, Rank, Session, State, What, WifiPrompt, Slide, TimerExtension};
use smooth_core::{pins::NativePin, removal::Remove, result_binding::{self, Binding}};

#[derive(Clone, Debug, PartialEq)]
enum ActionKey {
    Project(String, crate::projects::Target),
    Profile(String), Launch(String), Admin(String), Url(String), Copy(String), Reveal(String),
    Timer(i64), Stopwatch, Focus, ColorPicker, Open(What), Session(Session), Window(isize),
    Pin(String), Unpin(String), StartPin(String, bool), StartListVisibility(smooth_core::start_visibility::Edit), Uninstall(String),
    NameFolder(String, bool), MoveTo(String, Option<String>), Noop, CancelMenu, Unsupported,
}
impl ActionKey {
    fn of(act: &Act) -> Option<Self> {
        Some(match act {
            Act::OpenProject(path, target) => Self::Project(path.clone(), *target),
            Act::ApplyWorkspace(name) => Self::Profile(name.clone()),
            Act::Launch(v) => Self::Launch(v.clone()),
            Act::Admin(v) => Self::Admin(v.clone()),
            Act::Url(v) => Self::Url(v.clone()),
            Act::Copy(v) => Self::Copy(v.clone()),
            Act::Reveal(v) => Self::Reveal(v.clone()),
            Act::Timer(v) => Self::Timer(*v),
            Act::Stopwatch => Self::Stopwatch,
            Act::Focus => Self::Focus,
            Act::ColorPicker => Self::ColorPicker,
            Act::Open(v) => Self::Open(v.clone()),
            Act::Session(v) => Self::Session(*v),
            Act::Window(v) => Self::Window(*v),
            Act::Pin(v) => Self::Pin(v.clone()),
            Act::Unpin(v) => Self::Unpin(v.clone()),
            Act::StartPin(v, on) => Self::StartPin(v.clone(), *on),
            Act::StartListVisibility(edit)=>Self::StartListVisibility(edit.clone()),
            Act::Uninstall(v) => Self::Uninstall(v.clone()),
            Act::NameFolder(v, rename) => Self::NameFolder(v.clone(), *rename),
            Act::MoveTo(v, folder) => Self::MoveTo(v.clone(), folder.clone()),
            Act::None => Self::Noop,
            Act::CancelMenu => Self::CancelMenu,
            // Unknown actions cannot accidentally become implicitly authorized
            // search callbacks when another feature adds a new Act variant.
            _ => return None,
        })
    }
}
#[derive(Clone, Debug, PartialEq)]
enum Guard {
    Plain,
    App { launcher: NativePin, target: String, place: String, remove: Remove },
    Window { pid: u32, raw_pid: u32, exe: String, aumid: String },
}
impl Guard {
    fn app(app: &smooth_platform::apps::App) -> Self {
        Self::App { launcher: app.pin_identity(), target: app.target.clone(), place: app.place.clone(), remove: app.remove.clone() }
    }
    fn window(window: &smooth_platform::wins::Win, raw_pid: u32) -> Self {
        Self::Window { pid: window.pid, raw_pid, exe: window.exe.clone(), aumid: window.aumid.clone() }
    }
}

/// The action and the immutable catalogue identity actually found at search
/// time. Store it on the Hit, so rendering hundreds of results does not
/// re-enumerate the application catalogue or inspect real files.
#[derive(Clone, Debug, PartialEq)]
pub struct Target(std::sync::Arc<TargetData>);

// The row, actions, mouse capture and accessibility callback all refer to
// the same immutable identity. Arc equality still compares the full value.
#[derive(Debug, PartialEq)]
struct TargetData {
    primary: ActionKey,
    guard: Guard,
}
impl Target {
    fn new(primary: ActionKey, guard: Guard) -> Self {
        Self(std::sync::Arc::new(TargetData { primary, guard }))
    }
    pub fn plain(act: &Act) -> Option<Self> {
        let primary = ActionKey::of(act)?;
        // Apps and windows always have a catalogue identity. Never create
        // an unguarded launcher from an action alone.
        if !matches!(primary, ActionKey::Project(..) | ActionKey::Profile(_) | ActionKey::Url(_) | ActionKey::Copy(_) | ActionKey::Timer(_) |
            ActionKey::Stopwatch | ActionKey::Focus | ActionKey::ColorPicker | ActionKey::Open(_) | ActionKey::Session(_)) {
            return None;
        }
        Some(Self::new(primary, Guard::Plain))
    }
    pub fn app(app: &smooth_platform::apps::App) -> Self {
        Self::new(ActionKey::Launch(app.id.clone()), Guard::app(app))
    }
    pub fn window(window: &smooth_platform::wins::Win, raw_pid: u32) -> Option<Self> {
        (raw_pid != 0 && window.pid != 0).then(|| Self::new(ActionKey::Window(window.hwnd), Guard::window(window, raw_pid)))
    }
    fn live(&self, st: &State) -> bool {
        if let ActionKey::Session(Session::Hibernate(target))=&self.0.primary{
            if st.hibernate_target(target.scope())!=Some(*target){return false;}
        }
        match (&self.0.primary, &self.0.guard) {
            (ActionKey::Launch(id), Guard::App { .. }) => st.app_action(id).is_some_and(|app| Guard::app(app) == self.0.guard),
            (ActionKey::Window(hwnd), Guard::Window { raw_pid, .. }) => st.wins.iter().find(|w| w.hwnd == *hwnd).is_some_and(|w| Guard::window(w, *raw_pid) == self.0.guard),
            (ActionKey::Launch(_) | ActionKey::Window(_), _) => false,
            (ActionKey::Project(path, _), Guard::Plain) => st.cfg.search.project_folders.contains(path),
            (ActionKey::Profile(name), Guard::Plain) => st.cfg.workspaces.contains_key(name),
            (_, Guard::Plain) => true,
            _ => false,
        }
    }
}
fn target(h: &Hit) -> Option<&Target> {
    let t = h.identity.as_ref()?;
    (ActionKey::of(&h.act).as_ref() == Some(&t.0.primary)).then_some(t)
}
pub fn active(st: &State) -> bool {
    st.browsing || !st.draft(Field::Search).trim().is_empty()
}

#[derive(Clone, Debug, PartialEq)]
enum Command {
    Primary,
    Secondary(ActionKey),
    Context(Menu),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Invocation {
    binding: Binding<Target>,
    query: String,
    generation: u64,
    rank: Rank,
    browsing: bool,
    command: Command,
}
impl Invocation {
    #[cfg(test)]
    pub fn index_hint(&self) -> usize { self.binding.index }
    pub fn is_primary(&self) -> bool { matches!(self.command, Command::Primary) }
    pub fn is_context(&self) -> bool { matches!(self.command, Command::Context(_)) }
    /// The actual activation path, unlike pure click-map construction, must
    /// recheck both hosted-window listed PID and raw HWND owning PID.
    pub fn window_target(&self) -> Option<(isize, u32, u32)> {
        if !self.is_primary() { return None; }
        match (&self.binding.key.0.primary, &self.binding.key.0.guard) {
            (ActionKey::Window(hwnd), Guard::Window { pid, raw_pid, .. }) => Some((*hwnd, *pid, *raw_pid)),
            _ => None,
        }
    }
    pub fn matches_window_activation(&self, handle: isize, listed_matches: bool, raw_pid: u32) -> bool {
        self.window_target().is_some_and(|(expected, _, pid)| handle == expected && listed_matches && raw_pid == pid)
    }
}
fn bind(st: &State, index: usize, selected_only: bool, command: Command) -> Act {
    let Some(key) = st.results.get(index).and_then(target).cloned() else { return Act::None; };
    Act::Result(Invocation {
        binding: Binding { index, key, selected_only },
        query: st.draft(Field::Search).to_owned(), generation: st.search_generation,
        rank: st.rank, browsing: st.browsing, command,
    })
}
pub fn primary(st: &State, index: usize, selected_only: bool) -> Act {
    bind(st, index, selected_only, Command::Primary)
}
pub fn secondary(st: &State, index: usize, action: &Act) -> Act {
    ActionKey::of(action).map_or(Act::None, |key| bind(st, index, true, Command::Secondary(key)))
}
pub fn context(st: &State, index: usize, menu: &Menu) -> Act {
    bind(st, index, false, Command::Context(menu.clone()))
}
pub fn menu_for_hit(h: &Hit) -> Option<Menu> {
    match (&h.act, &h.icon) {
        (Act::Launch(id), _) => Some(Menu::StartApp(id.clone())),
        (_, IconRef::File(path)) => Some(Menu::File(path.clone())),
        _ => None,
    }
}

/// Resolve immediately before any action (pointer, keyboard, click-policy
/// query or queued accessibility callback). Reordering alone can relocate a
/// row; a changed query/generation, selected-card target, catalogue target,
/// or offered secondary command must not perform any action.
fn same_scope(st: &State, invocation: &Invocation) -> bool {
    active(st) && invocation.generation == st.search_generation
        && invocation.query == st.draft(Field::Search) && invocation.rank == st.rank
        && invocation.browsing == st.browsing
}

/// This is only the cheap classification for borrowing foreground during a
/// mouse click, not execution authorization. Avoid catalogue scans for every
/// offscreen row. The callback resolves and validates the actual target.
pub fn takes_foreground(st: &State, invocation: &Invocation) -> bool {
    if !same_scope(st, invocation) { return false; }
    let key = match &invocation.command {
        Command::Primary => &invocation.binding.key.0.primary,
        Command::Secondary(key) => key,
        Command::Context(_) => return false,
    };
    matches!(key, ActionKey::Launch(_) | ActionKey::Window(_) | ActionKey::Admin(_) | ActionKey::Open(What::Start))
}

pub fn resolve(st: &State, invocation: &Invocation) -> Option<(usize, Act)> {
    if !same_scope(st, invocation) { return None; }
    let index = invocation.binding.resolve(st.results.len(), st.selected,
        |i| st.results.get(i).and_then(target).cloned())?;
    let h = st.results.get(index)?;
    if !invocation.binding.key.live(st) { return None; }
    let action = match &invocation.command {
        Command::Primary => h.act.clone(),
        Command::Secondary(key) => crate::search::actions(st, h).into_iter()
            .find(|(_, _, act)| ActionKey::of(act).as_ref() == Some(key))?.2,
        Command::Context(menu) => {
            if menu_for_hit(h).as_ref() != Some(menu) { return None; }
            Act::Open(What::Menu(menu.clone()))
        }
    };
    Some((index, action))
}

/// Classify only controls of the selected result actually rendered at the
/// current index. Focusing this control is not authority to execute it:
/// keyboard activation still resolves the immutable existing Invocation.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum ArrowResultControl { Row,Primary,Secondary,Context }
impl ArrowResultControl{
    pub(crate) fn priority(self)->Option<u8>{match self{
        Self::Primary=>Some(0),Self::Secondary=>Some(1),Self::Context=>Some(2),Self::Row=>None,
    }}
}
pub(crate) fn selected_arrow_control(st:&State,act:&Act,role:crate::ui::Role)->Option<ArrowResultControl>{
    use crate::ui::Role;
    use ArrowResultControl::*;
    let invocation=invocation(act)?;
    // A changed result order must first be rendered again. In particular a
    // selected-only card must not follow another row's stale index/label.
    if invocation.binding.index!=st.selected{return None;}
    let kind=match (&invocation.command,invocation.binding.selected_only,role){
        (Command::Primary,true,Role::Button)=>Primary,
        (Command::Secondary(_),true,Role::Button)=>Secondary,
        (Command::Context(_),false,Role::Button)=>Context,
        (Command::Primary,false,Role::Radio(true))=>Row,
        _=>return None,
    };
    (resolve(st,invocation)?.0==st.selected).then_some(kind)
}

pub fn invocation(act: &Act) -> Option<&Invocation> {
    match act { Act::Result(v) => Some(v), _ => None }
}
/// Search-origin menus are still the existing StartApp/File/Uninstall/MoveTo
/// menus. Their exact result identity survives nested confirmation and is
/// checked again before any menu command is dispatched.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuGuard {
    origin: Invocation,
    menu: Menu,
}
impl MenuGuard {
    pub fn opening(origin: &Invocation, action: &Act) -> Option<Self> {
        let Act::Open(What::Menu(menu)) = action else { return None; };
        Some(Self { origin: origin.clone(), menu: menu.clone() })
    }
    pub fn menu(&self) -> &Menu { &self.menu }
    pub fn valid(&self, st: &State) -> bool { resolve(st, &self.origin).is_some() }
    pub fn transfer(&self, menu: &Menu) -> Option<Self> {
        match (&self.origin.binding.key.0.primary, menu) {
            (ActionKey::Launch(id), Menu::Uninstall(other) | Menu::MoveTo(other)) if id == other =>
                Some(Self { origin: self.origin.clone(), menu: menu.clone() }),
            _ => None,
        }
    }
    /// Recheck the actually available commands, not just the menu's display
    /// label. In particular, a replaced launcher cannot be run or removed
    /// using a confirmation that belonged to the old catalogue entry.
    pub fn allows(&self, st: &State, current: Option<&Menu>, action: &Act) -> bool {
        if current != Some(&self.menu) { return false; }
        let Some((i, _)) = resolve(st, &self.origin) else { return false; };
        let h = &st.results[i];
        let Some(key) = ActionKey::of(action) else { return false; };
        if matches!(key,ActionKey::Noop|ActionKey::CancelMenu) {return true;}
        let offered = || crate::search::actions(st, h).iter().any(|(_, _, a)| ActionKey::of(a).as_ref() == Some(&key));
        match (&self.menu, &self.origin.binding.key.0.primary) {
            (Menu::StartApp(id), ActionKey::Launch(target)) if id == target => {
                if key == ActionKey::Launch(id.clone()) { return true; }
                if key == ActionKey::Open(What::Menu(Menu::MoveTo(id.clone()))) {
                    return st.local_start_folders() && (!st.cfg.bar.native_start_pins ||
                        st.start_layout().pins.iter().any(|p| p.eq_ignore_ascii_case(id)));
                }
                offered()
            }
            (Menu::File(path), ActionKey::Url(target)) if path == target =>
                key == ActionKey::Url(path.clone()) || offered(),
            (Menu::Uninstall(id), ActionKey::Launch(target)) if id == target =>
                key == ActionKey::Uninstall(id.clone()) &&
                crate::search::actions(st, h).iter().any(|(_, _, a)|
                    matches!(a, Act::Open(What::Menu(Menu::Uninstall(candidate))) if candidate == id)),
            (Menu::MoveTo(id), ActionKey::Launch(target)) if id == target && st.local_start_folders() =>
                match key {
                    ActionKey::NameFolder(candidate, false) => &candidate == id,
                    ActionKey::MoveTo(candidate, destination) => &candidate == id &&
                        match destination {
                            Some(folder) => st.start_layout().folders.get(&folder).is_some_and(|ids| !ids.contains(id)),
                            None => st.start_layout().folders.values().any(|ids| ids.contains(id)),
                        },
                    _ => false,
                },
            _ => false,
        }
    }
}

/// A clipboard slot can retain a generic label (Copy/Paste/Keep) even when
/// it now refers to a completely different item. The ID and command, never
/// the code digits, are the identity carried by press/focus and UIA snapshots.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ClipCommand {
    CopyCode(u64), Copy(u64), Paste(u64), Pin(u64), SetPinned(u64,bool), Delete(u64), Menu(u64),
    ClearSnapshot(Vec<u64>), Qr(crate::clips::QrTarget, bool), Colour(smooth_core::clipboard_colour::Target),
    Ocr(smooth_core::image_ocr::Target,smooth_core::image_ocr::Command),
}
impl ClipCommand {
    fn of(act: &Act) -> Option<Self> {
        Some(match act {
            Act::CopyCode(id) => Self::CopyCode(*id),
            Act::StashCopy(id) => Self::Copy(*id),
            Act::StashColourCopy(target)=>Self::Colour(*target),
            Act::StashQr(target, show) => Self::Qr(target.clone(), *show),
            Act::StashOcr(target,cmd)=>Self::Ocr(target.clone(),*cmd),
            Act::Paste(id) => Self::Paste(*id),
            Act::StashPin(id) => Self::Pin(*id),
            Act::StashSetPinned(id,on) => Self::SetPinned(*id,*on),
            Act::StashDelete(id) => Self::Delete(*id),
            Act::StashClearSnapshot(ids)=>Self::ClearSnapshot(ids.clone()),
            Act::Open(What::Menu(Menu::Stash(id))) => Self::Menu(*id),
            _ => return None,
        })
    }
}
/// A generic Wi-Fi row label can stay the same even if its adapter, command
/// or password prompt has been replaced. Keep SSIDs out of diagnostic Debug.
#[derive(Clone,PartialEq,Eq)]
enum WifiCommand {Connect(u64,String,bool),Disconnect(u64,String),Field(WifiPrompt),Submit(WifiPrompt)}
impl std::fmt::Debug for WifiCommand {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{
        match self {
            Self::Connect(ticket,_,ask)=>f.debug_struct("WifiConnect").field("adapter",ticket).field("ask",ask).finish_non_exhaustive(),
            Self::Disconnect(ticket,_)=>f.debug_struct("WifiDisconnect").field("adapter",ticket).finish_non_exhaustive(),
            Self::Field(prompt)=>f.debug_tuple("WifiPasswordField").field(prompt).finish(),
            Self::Submit(prompt)=>f.debug_tuple("WifiPasswordSubmit").field(prompt).finish(),
        }
    }
}
impl WifiCommand {
    fn of(act:&Act)->Option<Self>{Some(match act {
        Act::Connect(ticket,ssid,ask)=>Self::Connect(*ticket,ssid.clone(),*ask),
        Act::Disconnect(ticket,ssid)=>Self::Disconnect(*ticket,ssid.clone()),
        Act::WifiPasswordField(prompt)=>Self::Field(prompt.clone()),
        Act::WifiPasswordSubmit(prompt)=>Self::Submit(prompt.clone()),
        _=>return None,
    })}
}
/// The same note ID, label or position may be reused after a new Windows
/// grant. A queued pointer/keyboard/UIA action carries the exact old lease.
#[derive(Clone, Debug, PartialEq, Eq)]
enum NoteCommand { Open(smooth_platform::notify::NoteKey, Option<u64>), Dismiss(smooth_platform::notify::NoteKey, Option<u64>), Clear(u64, Vec<smooth_platform::notify::NoteKey>) }
impl NoteCommand {
    fn of(act: &Act) -> Option<Self> {
        Some(match act {
            Act::NoteOpen(key, lease) => Self::Open(key.clone(), *lease),
            Act::NoteDismiss(key, lease) => Self::Dismiss(key.clone(), *lease),
            Act::NotesClear(lease, keys) => Self::Clear(*lease, keys.clone()),
            _ => return None,
        })
    }
}
#[derive(Clone,PartialEq)]
struct SpotifyCommandKey(crate::spotify::Command,Option<crate::spotify_volume::ProviderKey>);
impl std::fmt::Debug for SpotifyCommandKey{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.debug_tuple("SpotifyCommand").field(&self.1).finish()}
}
/// Exact detached panel generation, monitor, membership and command.
#[derive(Clone,PartialEq)]
enum TrayCommand {
    Surface, Passive, ShowDesktop, SwitchLayout, Notebook, Discord(crate::discord::Voice,bool), Open(What), Toggle(What),
    Icon {hwnd:isize,uid:u32,pid:u32,registration:u64,callback:smooth_platform::tray::CallbackIdentity,key:Option<String>,menu:bool},
}
#[derive(Clone,PartialEq)]
struct TrayAccess {
    monitor:isize, group:Option<u16>, generation:u64, membership:Vec<String>, control:Option<String>, command:TrayCommand,
}
impl std::fmt::Debug for TrayAccess {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        // Saved tray keys can contain executable paths; never print them.
        f.debug_struct("TrayAccess").field("monitor",&self.monitor).field("group",&self.group)
            .field("generation",&self.generation).finish_non_exhaustive()
    }
}
pub fn tray_access(st:&State,monitor:isize,group:u16,action:Option<&Act>,control:Option<&str>)->Option<ActivationKey>{
    let saved=st.cfg.bar.tray_group(group)?;
    let command=match action {
        None=>TrayCommand::Surface,
        Some(Act::None)=>TrayCommand::Passive,
        Some(Act::ShowDesktop)=>TrayCommand::ShowDesktop,
        Some(Act::Toggle(What::Notebook))=>TrayCommand::Notebook,
        Some(Act::Discord(v,e))=>TrayCommand::Discord(*v,*e),
        Some(Act::SwitchLayout)=>TrayCommand::SwitchLayout,
        Some(Act::Open(w))=>TrayCommand::Open(w.clone()),
        Some(Act::Toggle(w))=>TrayCommand::Toggle(w.clone()),
        Some(Act::Tray(n)|Act::TrayMenu(n))=>{
            crate::views::bar::tray_source(st, smooth_core::config::Island::TrayGroup(group), *n, control)?;
            native_tray_command(st, *n, matches!(action,Some(Act::TrayMenu(_))))?
        }
        _=>return None,
    };
    Some(ActivationKey(Activation::TrayGroup(TrayAccess{monitor,group:Some(group),generation:st.tray_access_generation,
        membership:saved.icons.clone(),control:control.map(str::to_owned),command})))
}
fn native_tray_command(st: &State, index: usize, menu: bool) -> Option<TrayCommand> {
    let icon = st.tray.get(index)?;
    Some(TrayCommand::Icon { hwnd: icon.hwnd, uid: icon.uid, pid: smooth_platform::tray::owner_pid(icon),
        registration:(icon.registration_id()!=0).then_some(icon.registration_id())?, callback: icon.callback_identity(), key: st.tray_keys.get(index).cloned(), menu })
}
/// Only the resting legacy headset marker is special. An inline Quick tray
/// occupies the same Status slot but uses native icon keys (or no key).
pub fn status_headset_spot(slot: crate::overlay::Slot, spot: &crate::ui::Spot) -> bool {
    slot == crate::overlay::Slot::Bar(smooth_core::config::Island::Status)
        && matches!(spot.act, Act::Tray(_)) && spot.drag.as_deref() == Some("control:headset")
}

/// The only native notification icon embedded directly in the *resting*
/// Status bar is the legacy headset fallback. Other actions stay as before.
pub fn status_tray_access(st:&State,monitor:isize,spot:&crate::ui::Spot)->Option<ActivationKey>{
    let Act::Tray(index) = spot.act else { return None; };
    use crate::views::bar::{self, BarTraySource};
    use smooth_core::config::Island;
    if bar::tray_source(st, Island::Status, index, spot.drag.as_deref()) != Some(BarTraySource::Headset(Island::Status)) {
        return None;
    }
    Some(ActivationKey(Activation::TrayGroup(TrayAccess { monitor, group: None, generation: st.tray_access_generation,
        membership: vec![], control: spot.drag.clone(), command: native_tray_command(st, index, false)? })))
}
pub fn status_access(monitor:isize,spot:&crate::ui::Spot)->Option<ActivationKey>{
    let item=spot.status.as_ref()?;
    let action=match &spot.act {
        Act::None=>TrayCommand::Passive,
        Act::ShowDesktop=>TrayCommand::ShowDesktop,
        Act::Discord(v,e)=>TrayCommand::Discord(*v,*e),
        Act::SwitchLayout=>TrayCommand::SwitchLayout,
        Act::Open(w)=>TrayCommand::Open(w.clone()),
        Act::Toggle(w)=>TrayCommand::Toggle(w.clone()),
        _=>return None,
    };
    Some(ActivationKey(Activation::Status(StatusAccess{monitor,item:item.clone(),action})))
}
#[derive(Clone,PartialEq)]
struct StatusAccess { monitor:isize,item:smooth_core::status_order::Item,action:TrayCommand }
impl std::fmt::Debug for StatusAccess {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        f.debug_struct("StatusAccess").field("monitor",&self.monitor).finish_non_exhaustive()
    }
}
pub fn tray_runtime_scope(key:Option<&ActivationKey>)->Option<(isize,u64)> {
    match key.map(|k|&k.0){
        Some(Activation::TrayGroup(access))=>Some((access.monitor,access.generation)),
        Some(Activation::RawTray{monitor,proof,..})=>Some((*monitor,proof.generation())),_=>None
    }
}

/// Typed controls can occupy the same role and position on a replacement
/// surface. Preserve their actual command, never displayed labels, draft
/// contents, values read from fields, or positional row indices.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ColourComponent { Hue, Saturation, Lightness }
#[derive(Clone, PartialEq, Eq)]
struct Swatch(String);
impl std::fmt::Debug for Swatch {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str("Swatch(<redacted>)")}
}
#[derive(Clone,PartialEq)]
struct ThemeAppearance(std::rc::Rc<smooth_core::config::Appearance>);
impl std::fmt::Debug for ThemeAppearance {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str("ThemeAppearance(<redacted>)")}
}
#[derive(Clone,PartialEq,Eq)]
struct StatusSelection(smooth_core::status_order::Item);
impl std::fmt::Debug for StatusSelection {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str("StatusSelection(<redacted>)")}
}
#[derive(Clone,Debug,PartialEq)]
enum TypedControl {
    Field(Field),
    Submit(Field),
    Tint,
    Setting(crate::state::SettingSlider),
    Colour(crate::state::ColourSetting,ColourComponent),
    Choice(crate::state::SettingsChoice),
    Language(smooth_core::config::Lang),
    Swatch(crate::state::ColourSetting,Swatch),
    Appearance(ThemeAppearance),
    Hue(crate::state::ColourSetting),
    Page(crate::state::Page),
    Autostart(bool),
    ShowAppAudioRouting(bool),
    PaletteCopy(bool),
    PaletteImport(smooth_core::palette_code::Transfer),
    PaletteUndo(smooth_core::palette_code::Transfer),
    PortableSettings(crate::settings_file::Command),
    PanelMergeSelect(smooth_core::panel_merge::Selection),
    PanelMergeBack(smooth_core::panel_merge::Selection),
    PanelMerge(smooth_core::panel_merge::Merge),
    PanelMergeUndo(smooth_core::panel_merge::Undo),
    WorkspaceSuggestion(smooth_core::workspace_suggestions::Action),
    StatusSelect(smooth_core::display_profiles::StatusTarget,StatusSelection),
    StatusMove(smooth_core::display_profiles::StatusTarget,smooth_core::status_order::Step),
    CalendarReminderEnabled(bool),
    CalendarReminderLead(u16,bool),
    LocalCalendar(crate::calendar_file::Action),
    Town(smooth_core::feeds::TownChoice),
    ForecastDay(smooth_core::feeds::ForecastDay),
    ForecastWeek(smooth_core::feeds::ForecastWeek),
    TimerExtend(TimerExtension),
    OpenTimerPresets(u64),
    TimerPreset(smooth_core::timer_presets::Start),
    TimerPresetEdit(smooth_core::timer_presets::Edit),
    RestoreApps(bool,u64),
}
impl TypedControl{
    fn of(act:&Act)->Option<Self>{
        Some(match act {
            // Wi-Fi password uses its separate immutable adapter/prompt lease.
            Act::Field(f) if *f!=Field::WifiPassword=>Self::Field(*f),
            Act::Submit(f) if *f!=Field::WifiPassword=>Self::Submit(*f),
            Act::Slide(Slide::Tint)=>Self::Tint,
            Act::Slide(Slide::Setting(k))=>Self::Setting(*k),
            Act::Slide(Slide::Colour(k,axis))=>Self::Colour(*k,match axis{
                0=>ColourComponent::Hue,1=>ColourComponent::Saturation,2=>ColourComponent::Lightness,_=>return None,
            }),
            Act::SettingsChoice(k)=>Self::Choice(*k),
            Act::SettingsLanguage(k)=>Self::Language(*k),
            Act::SettingsColour(k,value)=>Self::Swatch(*k,Swatch(value.clone())),
            Act::ApplyAppearance(appearance)=>Self::Appearance(ThemeAppearance(appearance.clone())),
            Act::SettingsHue(k)=>Self::Hue(*k),
            Act::Open(What::Settings(p))=>Self::Page(*p),
            Act::Autostart(on)=>Self::Autostart(*on),
            Act::ShowAppAudioRouting(on)=>Self::ShowAppAudioRouting(*on),
            Act::CopyPalette=>Self::PaletteCopy(false),
            Act::CopyTheme=>Self::PaletteCopy(true),
            Act::ApplyPalette(code)=>Self::PaletteImport(code.clone()),
            Act::UndoPalette(code)=>Self::PaletteUndo(code.clone()),
            Act::PortableSettings(command)=>Self::PortableSettings(*command),
            Act::PanelMergeSelect(source)=>Self::PanelMergeSelect(source.clone()),
            Act::PanelMergeBack(source)=>Self::PanelMergeBack(source.clone()),
            Act::PanelMerge(plan)=>Self::PanelMerge(plan.clone()),
            Act::PanelMergeUndo(undo)=>Self::PanelMergeUndo(undo.clone()),
            Act::WorkspaceSuggestion(action)=>Self::WorkspaceSuggestion(action.clone()),
            Act::StatusSelect(target,item)=>Self::StatusSelect(target.clone(),StatusSelection(item.clone())),
            Act::StatusMove(target,step)=>Self::StatusMove(target.clone(),step.clone()),
            Act::CalendarReminderEnabled(on)=>Self::CalendarReminderEnabled(*on),
            Act::CalendarReminderLead(minutes,on)=>Self::CalendarReminderLead(*minutes,*on),
            Act::LocalCalendar(action)=>Self::LocalCalendar(*action),
            Act::Town(choice)=>Self::Town(*choice),
            Act::ForecastDay(day)=>Self::ForecastDay(*day),
            Act::ForecastWeek(view)=>Self::ForecastWeek(*view),
            Act::TimerExtend(target)=>Self::TimerExtend(*target),
            Act::OpenTimerPresets(revision)=>Self::OpenTimerPresets(*revision),
            Act::TimerPreset(target)=>Self::TimerPreset(*target),
            Act::TimerPresetEdit(edit)=>Self::TimerPresetEdit(edit.clone()),
            Act::RestoreApps(yes,revision)=>Self::RestoreApps(*yes,*revision),
            _=>return None,
        })
    }
}
#[derive(Clone, Debug, PartialEq)]
enum Activation {
    Search(Invocation),
    Menu(MenuGuard, ActionKey),
    Clipboard(ClipCommand),
    Notification(NoteCommand),
    Wifi(WifiCommand),
    Brightness(smooth_platform::power::Target),
    BrightnessGroup(crate::brightness_group::Target),
    BrightnessGroupApply(crate::brightness_group::Apply),
    SpotifyVolume(crate::spotify_volume::Source,Option<u8>),
    SoundControl(crate::state::SoundEdit),
    DiskActivitySelect(crate::disk_activity_choice::Edit),
    GpuSelect(smooth_core::gpu::Select),
    SpotifyCommand(SpotifyCommandKey),
    MediaPreview(u64, smooth_platform::media::Button),
    MediaTrack(u64, smooth_platform::media::TransportAction),
    PillTransport(crate::pill_hover::Target),
    MediaSeek(u64),
    Taskbar(TaskbarCommand),
    Discord(crate::discord::Voice,bool),
    SystemTool(smooth_platform::system_tools::Tool),
    StartFolder(smooth_platform::apps::StartFolder),
    StartListVisibility(smooth_core::start_visibility::Edit),
    MetricTaskManager(smooth_core::config::Island),
    MetricFileLocation(crate::metric_location::Row,bool),
    Calendar(smooth_core::calendar_sync::CalendarTarget),
    AgendaEdit(crate::state::AgendaEdit),
    CalendarDay(smooth_core::date::Date),
    CalendarEventLink(smooth_core::calendar_links::Target),
    CalendarNotice(smooth_core::calendar_reminders::NoticeKey,bool),
    TrayGroup(TrayAccess),
    Status(StatusAccess),
    DisplayProfile(smooth_core::display_profiles::Edit),
    BatteryPin(crate::views::device_battery::Edit),
    TypedControl(TypedControl),
    RawTray {monitor:isize,slot:crate::overlay::Slot,proof:crate::app::tray_popup::RenderedTray,menu:bool},
}
#[derive(Clone, Debug, PartialEq)]
enum TaskbarCommand {
    RecycleBin,
    Activate(String), Menu(String), DiscordMenu(String,smooth_platform::wins::WindowBirth), Recent(smooth_core::recent_labels::Target),
    Close(String), End(String), Window(isize), CloseWindow(isize),
    Hibernate(smooth_core::hibernate::Target),
}
impl TaskbarCommand {
    fn of(act: &Act) -> Option<Self> {
        Some(match act {
            Act::OpenRecycleBin => Self::RecycleBin,
            Act::App(id) => Self::Activate(id.clone()),
            Act::Open(What::Menu(Menu::App(id))) => Self::Menu(id.clone()),
            Act::Open(What::Menu(Menu::DiscordVoice(id,window))) => Self::DiscordMenu(id.clone(),*window),
            Act::ReadAppRecent(target)=>Self::Recent(target.clone()),
            Act::CloseApp(id) => Self::Close(id.clone()),
            Act::EndTask(id) => Self::End(id.clone()),
            Act::Window(h) => Self::Window(*h),
            Act::CloseWindow(h) => Self::CloseWindow(*h),
            Act::Session(Session::Hibernate(target))=>Self::Hibernate(*target),
            _ => return None,
        })
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct ActivationKey(Activation);

/// UIA snapshots and pointer/keyboard presses share the same immutable key.
/// For a raw action inside a search-origin menu, include its origin and
/// command too: a positional menu node may be reused for another app.
pub fn activation_key(act: &Act, guard: Option<&MenuGuard>) -> Option<ActivationKey> {
    if let Some(invocation) = invocation(act) {
        Some(ActivationKey(Activation::Search(invocation.clone())))
    } else if let Some(guard) = guard {
        Some(ActivationKey(Activation::Menu(guard.clone(), ActionKey::of(act).unwrap_or(ActionKey::Unsupported))))
    } else if let Some(command)=TaskbarCommand::of(act) {
        Some(ActivationKey(Activation::Taskbar(command)))
    } else if let Act::SystemTool(tool)=act {
        Some(ActivationKey(Activation::SystemTool(*tool)))
    } else if let Act::StartListVisibility(edit)=act {
        Some(ActivationKey(Activation::StartListVisibility(edit.clone())))
    } else if let Act::OpenStartFolder(folder)=act {
        Some(ActivationKey(Activation::StartFolder(*folder)))
    } else if let Act::Open(What::Menu(Menu::MetricLocation(row)))|Act::MetricFileLocation(row)=act {
        Some(ActivationKey(Activation::MetricFileLocation(row.clone(),matches!(act,Act::MetricFileLocation(_)))))
    } else if let Act::MetricTaskManager(i)=act {
        Some(ActivationKey(Activation::MetricTaskManager(*i)))
    } else if let Act::Discord(voice,ears)=act {
        Some(ActivationKey(Activation::Discord(*voice,*ears)))
    } else if let Some(command)=NoteCommand::of(act) {
        Some(ActivationKey(Activation::Notification(command)))
    } else if let Some(command)=WifiCommand::of(act) {
        Some(ActivationKey(Activation::Wifi(command)))
    } else if let Act::PillTransport(target)=act {
        Some(ActivationKey(Activation::PillTransport(*target)))
    } else if let Act::Media(smooth_platform::media::Cmd::Preview(session, button))=act {
        Some(ActivationKey(Activation::MediaPreview(*session, *button)))
    } else if let Act::Media(smooth_platform::media::Cmd::Bound(source,action))=act {
        Some(ActivationKey(Activation::MediaTrack(*source,*action)))
    } else if let Act::Slide(Slide::Seek(source))=act {
        Some(ActivationKey(Activation::MediaSeek(*source)))
    } else if let Act::Spotify(cmd,provider)=act {
        Some(ActivationKey(Activation::SpotifyCommand(SpotifyCommandKey(cmd.clone(),*provider))))
    } else if let Act::Slide(Slide::SpotifyVolume(source))=act {
        Some(ActivationKey(Activation::SpotifyVolume(source.clone(),None)))
    } else if let Act::SpotifyVolume(source,percent)=act {
        Some(ActivationKey(Activation::SpotifyVolume(source.clone(),Some(*percent))))

    } else if let Act::DiskActivitySelect(edit)=act {
        Some(ActivationKey(Activation::DiskActivitySelect(*edit)))
    } else if let Act::GpuSelect(edit)=act {
        Some(ActivationKey(Activation::GpuSelect(*edit)))
    } else if let Act::SoundControl(edit)=act {
        Some(ActivationKey(Activation::SoundControl(edit.clone())))
    } else if let Act::BatteryPin(edit)=act {
        Some(ActivationKey(Activation::BatteryPin(edit.clone())))
    } else if let Act::DisplayProfile(edit)=act {
        Some(ActivationKey(Activation::DisplayProfile(edit.clone())))
    } else if let Act::CalendarNotice(key)=act {
        Some(ActivationKey(Activation::CalendarNotice(key.clone(),false)))
    } else if let Act::CalendarNoticeDismiss(key)=act {
        Some(ActivationKey(Activation::CalendarNotice(key.clone(),true)))
    } else if let Act::OpenCalendarEventLink(target)=act {
        Some(ActivationKey(Activation::CalendarEventLink(target.clone())))
    } else if let Act::Day(day)=act {
        Some(ActivationKey(Activation::CalendarDay(*day)))
    } else if let Act::AgendaEdit(edit)=act {
        Some(ActivationKey(Activation::AgendaEdit(edit.clone())))
    } else if let Act::CalendarRemove(target)=act {
        Some(ActivationKey(Activation::Calendar(target.clone())))
    } else if let Act::Slide(Slide::Brightness(target))=act {
        Some(ActivationKey(Activation::Brightness(*target)))
    } else if let Act::Slide(Slide::BrightnessGroup(target))=act {
        Some(ActivationKey(Activation::BrightnessGroup(target.clone())))
    } else if let Act::ApplyBrightnessGroup(apply)=act {
        Some(ActivationKey(Activation::BrightnessGroupApply(apply.clone())))
    } else if let Some(command)=TypedControl::of(act){
        Some(ActivationKey(Activation::TypedControl(command)))
    } else {
        ClipCommand::of(act).map(|command| ActivationKey(Activation::Clipboard(command)))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PressKey {
    primary: Option<ActivationKey>,
    alternate: Option<ActivationKey>,
}
/// The input layer keeps ordinary controls' existing label-based behavior.
/// Bound search spots, their exact menus, and clipboard item commands opt into comparison.
pub fn press_key(act: &Act, alt: &Act, guard: Option<&MenuGuard>) -> Option<PressKey> {
    let primary = activation_key(act, guard);
    let alternate = activation_key(alt, guard);
    (primary.is_some() || alternate.is_some()).then_some(PressKey { primary, alternate })
}
/// Detached keyboard focus shares its group lease, without changing pointer hit/drag policy.
pub(crate) fn raw_tray_access(st:&State,monitor:isize,slot:crate::overlay::Slot,spot:&crate::ui::Spot,menu:bool)->Option<ActivationKey>{
    let Act::Tray(n)=spot.act else{return None;};
    if !spot.native_tray_snapshot_current(st) || menu && !matches!(spot.alt,Act::TrayMenu(i) if i==n){return None;}
    Some(ActivationKey(Activation::RawTray {monitor,slot,proof:spot.native_tray?,menu}))
}
pub fn keyboard_key(st:&State,monitor:isize,slot:crate::overlay::Slot,spot:&crate::ui::Spot,guard:Option<&MenuGuard>)->Option<PressKey>{
    if !spot.native_tray_snapshot_current(st){return None;}
    if let crate::overlay::Slot::Bar(smooth_core::config::Island::TrayGroup(id))=slot{
        let primary=tray_access(st,monitor,id,Some(&spot.act),spot.drag.as_deref());
        let alternate=tray_access(st,monitor,id,Some(&spot.alt),spot.drag.as_deref());
        if primary.is_none(){return None;}
        Some(PressKey{primary,alternate})
    }else if status_headset_spot(slot,spot) {
        Some(PressKey { primary: Some(status_tray_access(st,monitor,spot)?), alternate: activation_key(&spot.alt,guard) })
    }else if slot==crate::overlay::Slot::Bar(smooth_core::config::Island::Status)&&spot.status.is_some(){
        Some(PressKey{primary:Some(status_access(monitor,spot)?),alternate:activation_key(&spot.alt,guard)})
    }else if matches!(spot.act,Act::Tray(_)) {
        Some(PressKey {primary:Some(raw_tray_access(st,monitor,slot,spot,false)?),alternate:raw_tray_access(st,monitor,slot,spot,true)})
    }else{press_key(&spot.act,&spot.alt,guard)}
}
/// A native tray icon needs its exact render epoch and registration
/// for pointer release too. Keep other controls' existing drag/click policy.
pub fn pointer_key(st:&State,monitor:isize,slot:crate::overlay::Slot,spot:&crate::ui::Spot,guard:Option<&MenuGuard>)->Option<PressKey>{
    if matches!(spot.act,Act::Tray(_)) || spot.status.is_some() {
        keyboard_key(st,monitor,slot,spot,guard)
    } else { press_key(&spot.act,&spot.alt,guard) }
}
pub fn selected_target(st: &State) -> Option<Target> {
    st.results.get(st.selected).and_then(target).cloned()
}
pub fn restore_selection(st: &mut State, previous: usize, key: Option<Target>) {
    st.selected = result_binding::after_refresh(previous, key, st.results.len(),
        |i| st.results.get(i).and_then(target).cloned());
}
pub fn advance(st: &mut State) {
    st.search_generation = st.search_generation.wrapping_add(1);
}


#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::config::{Config, Lang};
    use smooth_platform::{apps::App, util::SystemLook};

    #[test]
    fn gpu_adapter_same_label_rows_cannot_inherit_pointer_keyboard_or_uia_choice(){
        use smooth_core::{config::Island,gpu::{Adapter,Pick,Selection},gpu_metrics::AdapterId,rect};
        use smooth_platform::gpu::Card;
        use crate::{overlay::Slot,ui::{Role,Spot},uia::{Ask,spot_key}};
        let mut cfg=Config::default();cfg.bar.order.push(Island::Gpu);
        let mut st=State::new(cfg,SystemLook{dark:true,transparency:false,animations:false,h24:true,language:Lang::En});
        st.display_profiles.replace(vec![(11,"first".into()),(22,"second".into())]);st.gpu_select_lease=Some(9);
        let (x,y)=(AdapterId::from_windows(0,11).unwrap(),AdapterId::from_windows(0,22).unwrap());
        let (a,b)=(Adapter([1,2,3,4]),Adapter([4,3,2,1]));
        let card=|id,key|Card{id,key,name:"Same GPU name".into(),load:None,memory:None};
        st.gpu.cards=vec![card(x,a),card(y,b)];
        let pick=Pick::Card{id:x,key:a};let other=Pick::Card{id:y,key:b};
        let old=st.gpu_select(11,pick).unwrap();let next=st.gpu_select(11,other).unwrap();
        let slot=Slot::Sheet;
        let spot=|edit|Spot{native_tray:None,r:rect(0.,0.,50.,30.),act:Act::GpuSelect(edit),alt:Act::None,
            label:"Same GPU name".into(),detail:String::new(),role:Role::Toggle(false),glow:None,value:0.,tip:None,drag:None,status:None,take:None,pic:None};
        let lhs=spot(old);let rhs=spot(next);assert_eq!(lhs.label,rhs.label);
        let ptr=pointer_key(&st,11,slot,&lhs,None).unwrap();let key=keyboard_key(&st,11,slot,&lhs,None).unwrap();
        let uia=spot_key(&st,11,slot,&lhs,None).unwrap();let request=Ask::Press(Some(uia),Role::Toggle(false));
        assert_ne!(Some(ptr.clone()),pointer_key(&st,11,slot,&rhs,None));assert_ne!(Some(key.clone()),keyboard_key(&st,11,slot,&rhs,None));
        assert!(!request.matches(&spot_key(&st,11,slot,&rhs,None),Role::Toggle(false)));
        assert!(crate::ui::action_available(&st,&lhs.act));
        // Same label with reused LUID or a new candidate cannot keep a receipt.
        st.gpu.cards=vec![card(x,b),card(y,a)];st.retire_gpu_select();
        let swapped=spot(st.gpu_select(11,Pick::Card{id:x,key:b}).unwrap());
        assert!(!crate::ui::action_available(&st,&lhs.act));assert_ne!(Some(ptr),pointer_key(&st,11,slot,&swapped,None));
        assert_ne!(Some(key),keyboard_key(&st,11,slot,&swapped,None));assert!(!request.matches(&spot_key(&st,11,slot,&swapped,None),Role::Toggle(false)));
        st.gpu.cards=vec![card(x,a),card(y,a)];assert!(st.gpu_select(11,pick).is_none());
        st.gpu.cards=vec![card(x,a),card(x,b)];assert!(st.gpu_select(11,pick).is_none());
        st.gpu.cards=vec![card(x,a)];let lease=st.gpu_select(11,pick).unwrap();st.gpu_select_lease=None;assert!(!st.gpu_select_current(lease));
        st.cfg.bar.gpu=Selection::Card(a);let auto=st.gpu_select(11,Pick::Automatic).unwrap();
        st.retire_gpu_select();assert!(!st.gpu_select_current(auto));assert!(st.gpu_select(11,Pick::Automatic).is_some());
        assert!(!format!("{:?}",activation_key(&lhs.act,None)).contains("Same GPU name"));
    }

    #[test]
    fn calendar_settings_remove_activation_binds_exact_private_source_not_host_or_row(){
        let a="https://example.invalid/path?private=synthetic-a";let b="https://example.invalid/path?private=synthetic-b";
        let target=|url:&str|smooth_core::calendar_sync::CalendarTarget::bind(url,smooth_platform::util::sha256).unwrap();
        let left=Act::CalendarRemove(target(a));let right=Act::CalendarRemove(target(b));let key=activation_key(&left,None).unwrap();
        assert_ne!(Some(key.clone()),activation_key(&right,None));assert_eq!(Some(key.clone()),activation_key(&Act::CalendarRemove(target(a)),None));
        assert!(!format!("{key:?}").contains("synthetic-a"));assert!(!format!("{key:?}").contains("example.invalid"));
        assert_ne!(press_key(&left,&Act::None,None),press_key(&right,&Act::None,None));
        let queued=crate::uia::Ask::Press(Some(key),crate::ui::Role::Button);assert!(!queued.matches(&activation_key(&right,None),crate::ui::Role::Button));
    }

    #[test]
    fn same_label_taskbar_buttons_cannot_retarget_close_or_open() {
        for event in [
            (Act::App("first".into()), Act::App("replacement".into())),
            (Act::CloseApp("first".into()), Act::CloseApp("replacement".into())),
            (Act::CloseWindow(101), Act::CloseWindow(102)),
        ] {
            let (before, after) = event;
            assert_ne!(press_key(&before, &Act::None, None), press_key(&after, &Act::None, None));
            let ask = crate::uia::Ask::Press(activation_key(&before, None), crate::ui::Role::Button);
            assert!(!ask.matches(&activation_key(&after, None), crate::ui::Role::Button));
        }
    }

    #[test]
    fn discord_press_binds_instance_state_and_operation() {
        let v=crate::discord::Voice{hwnd:10,pid:5,muted:Some(false),deaf:Some(false),call:false,instance:None};
        let action=Act::Discord(v,false);
        let key=activation_key(&action,None).unwrap();
        for other in [Act::Discord(v,true), Act::Discord(crate::discord::Voice{pid:6,..v},false),
            Act::Discord(crate::discord::Voice{muted:Some(true),..v},false)] {
            assert_ne!(activation_key(&other,None),Some(key.clone()));
        }
    }

    #[test]
    fn same_preview_label_cannot_retarget_another_player_or_operation() {
        use smooth_platform::media::{Button, Cmd};
        let act = |key, button| Act::Media(Cmd::Preview(key, button));
        let old = act(1, Button::Play);
        let same = act(1, Button::Play);
        let different_source = act(2, Button::Play);
        let different_operation = act(1, Button::Pause);
        assert!(press_key(&old, &Act::None, None).is_some());
        assert_eq!(press_key(&old, &Act::None, None), press_key(&same, &Act::None, None));
        let queued = crate::uia::Ask::Press(activation_key(&old, None), crate::ui::Role::Button);
        assert!(queued.matches(&activation_key(&same, None), crate::ui::Role::Button));
        for other in [&different_source, &different_operation] {
            assert_ne!(press_key(&old, &Act::None, None), press_key(other, &Act::None, None));
            assert!(!queued.matches(&activation_key(other, None), crate::ui::Role::Button));
        }
    }

    #[test]
    fn native_track_press_uia_and_seek_retain_rendered_source() {
        use smooth_platform::media::{Cmd,transport_source};
        let old=Act::Media(Cmd::Toggle.bind(7));
        let same=Act::Media(Cmd::Toggle.bind(7));
        let new=Act::Media(Cmd::Toggle.bind(8));
        let op=Act::Media(Cmd::Next.bind(7));
        assert_eq!(press_key(&old,&Act::None,None),press_key(&same,&Act::None,None));
        for other in [&new,&op] {
            assert_ne!(press_key(&old,&Act::None,None),press_key(other,&Act::None,None));
            let queued=crate::uia::Ask::Press(activation_key(&old,None),crate::ui::Role::Button);
            assert!(!queued.matches(&activation_key(other,None),crate::ui::Role::Button));
        }
        let seek=Act::Slide(Slide::Seek(7));
        let replacement=Act::Slide(Slide::Seek(8));
        assert_ne!(activation_key(&seek,None),activation_key(&replacement,None));
        assert!(!transport_source(7,8,true));
        assert_ne!(Cmd::Seek(12.0).bind(7),Cmd::Seek(12.0).bind(8));
    }

    fn state() -> State {
        let mut cfg = Config::default();
        cfg.bar.native_start_pins = false;
        cfg.bar.native_taskbar_pins = false;
        cfg.bar.start_pins = Some(vec![]);
        let mut st = State::new(cfg, SystemLook { dark: true, transparency: true, animations: false, h24: true, language: Lang::En });
        st.browsing = true;
        st.search_generation = 7;
        st.drafts.insert(Field::Search, smooth_core::edit::TextBox::new("mock"));
        st.apps = ["a", "b"].into_iter().map(|id| App {
            id: id.into(), name: "Same name".into(), target: format!(r"C:\Preview\{id}.exe"),
            remove: Remove::Package(format!("Package.{id}")), ..Default::default()
        }).collect();
        st.results = st.apps.iter().map(|app| Hit { title: app.name.clone(), sub: String::new(), icon: IconRef::App(app.id.clone()),
            act: Act::Launch(app.id.clone()), identity: Some(Target::app(app)), kind: "App", more: vec![], score: 50 }).collect();
        st
    }
    fn resolved(st: &State, act: &Act) -> Option<(usize, Act)> {
        resolve(st, invocation(act)?)
    }

    #[test]
    fn generic_clipboard_button_press_never_retargets_a_replacement_offer_or_item() {
        let commands: [fn(u64) -> Act; 6] = [Act::CopyCode, Act::StashCopy, Act::Paste, Act::StashPin, Act::StashDelete,
            |id| Act::Open(What::Menu(Menu::Stash(id)))];
        for command in commands {
            let (a,b) = (command(10), command(11));
            // Same physical spot and label, as the actual input layer allows
            // them only if this immutable PressKey also matches at release.
            let old = press_key(&a, &Act::None, None);
            assert!(old.is_some());
            assert_eq!(old, press_key(&a, &Act::None, None));
            assert_ne!(old, press_key(&b, &Act::None, None));
            assert_ne!(old, press_key(&Act::None, &Act::None, None));
            let old_context = press_key(&Act::None, &a, None);
            assert_ne!(old_context, press_key(&Act::None, &b, None));
            assert_ne!(activation_key(&a, None), activation_key(&b, None));
        }
        assert_ne!(activation_key(&Act::CopyCode(10), None), activation_key(&Act::StashCopy(10), None));
        assert_ne!(activation_key(&Act::StashCopy(10), None), activation_key(&Act::StashDelete(10), None));
        use smooth_core::{clipboard_colour::{Target,Format},stash::{StashItem,StashKind}};
        let colour=StashItem{id:10,at:1,pinned:false,kind:StashKind::Text("#112233".into()),picture:None};
        let rgb=Act::StashColourCopy(Target::for_item(&colour,Format::Rgb).unwrap());
        let hsl=Act::StashColourCopy(Target::for_item(&colour,Format::Hsl).unwrap());
        assert!(activation_key(&rgb,None).is_some());
        assert_ne!(activation_key(&rgb,None),activation_key(&hsl,None));
        assert_ne!(activation_key(&rgb,None),activation_key(&Act::StashCopy(10),None));
        let newer=StashItem{at:2,..colour};
        let old=press_key(&rgb,&Act::None,None);
        let new=Act::StashColourCopy(Target::for_item(&newer,Format::Rgb).unwrap());
        assert_ne!(old,press_key(&new,&Act::None,None));
        assert!(activation_key(&Act::StashClear, None).is_none()); // old non-positional command
        for (a,b) in [
            (Act::StashSetPinned(10,true),Act::StashSetPinned(10,false)),
            (Act::StashSetPinned(10,true),Act::StashSetPinned(11,true)),
            (Act::StashSetPinned(10,true),Act::StashPin(10)),
            (Act::StashClearSnapshot(vec![10,11]),Act::StashClearSnapshot(vec![10,11,12])),
            (Act::StashClearSnapshot(vec![10,11]),Act::StashClear),
        ]{
            let key=activation_key(&a,None);assert!(key.is_some());
            assert_ne!(key,activation_key(&b,None));
            assert_ne!(press_key(&a,&Act::None,None),press_key(&b,&Act::None,None));
            let ask=crate::uia::Ask::Press(key,crate::ui::Role::Button);
            assert!(!ask.matches(&activation_key(&b,None),crate::ui::Role::Button));
        }
    }

    #[test]
    fn same_wifi_label_new_adapter_operation_ask_or_prompt_is_a_different_press(){
        let row=Act::Connect(1,"fixture-private-ssid".into(),true);
        let key=press_key(&row,&Act::None,None);assert!(key.is_some());
        for replacement in [Act::Connect(2,"fixture-private-ssid".into(),true),Act::Connect(1,"another-ssid".into(),true),
            Act::Connect(1,"fixture-private-ssid".into(),false),Act::Disconnect(1,"fixture-private-ssid".into())]{
            assert_ne!(key,press_key(&replacement,&Act::None,None));
        }
        assert!(!format!("{key:?}").contains("fixture-private-ssid"));
        let mut st=state();st.net.wifi=Some(true);st.net.wifi_adapter=Some(1);
        st.net.networks=vec![smooth_platform::net::Wifi{ssid:"fixture-private-ssid".into(),secure:true,..Default::default()}];
        let first=st.begin_wifi_prompt(1,"fixture-private-ssid".into()).unwrap();
        let field=Act::WifiPasswordField(first.clone());let submit=Act::WifiPasswordSubmit(first.clone());
        assert_eq!(st.field_for_action(&field),Some(Field::WifiPassword));
        let second=st.begin_wifi_prompt(1,"fixture-private-ssid".into()).unwrap();assert_ne!(first,second);
        assert!(!st.wifi_prompt_current(&first));assert!(st.wifi_prompt_current(&second));assert_eq!(st.field_for_action(&field),None);
        assert_ne!(press_key(&field,&Act::None,None),press_key(&Act::WifiPasswordField(second.clone()),&Act::None,None));
        assert_ne!(press_key(&submit,&Act::None,None),press_key(&Act::WifiPasswordSubmit(second.clone()),&Act::None,None));
        st.net.wifi_adapter=Some(2);assert!(!st.wifi_prompt_current(&second));
        assert_eq!(st.field_for_action(&Act::Field(Field::WifiPassword)),None);
    }
    #[test]
    fn start_arrow_focus_is_only_the_selected_rendered_action_or_exact_compact_menu(){
        use crate::ui::Role;
        use ArrowResultControl::*;
        let mut st=state();
        let row=primary(&st,0,false);
        let open=primary(&st,0,true);
        let admin=secondary(&st,0,&Act::Admin("a".into()));
        let compact=context(&st,0,&Menu::StartApp("a".into()));
        let other=context(&st,1,&Menu::StartApp("b".into()));
        assert_eq!(selected_arrow_control(&st,&row,Role::Radio(true)),Some(Row));
        assert_eq!(selected_arrow_control(&st,&open,Role::Button),Some(Primary));
        assert_eq!(selected_arrow_control(&st,&admin,Role::Button),Some(Secondary));
        assert_eq!(selected_arrow_control(&st,&compact,Role::Button),Some(Context));
        assert!(Primary.priority()<Secondary.priority()&&Secondary.priority()<Context.priority()&&Row.priority().is_none());
        for v in [&other,&row,&Act::Admin("a".into())]{assert_eq!(selected_arrow_control(&st,v,Role::Button),None);}
        st.results.swap(0,1);
        for v in [&open,&admin,&compact]{assert_eq!(selected_arrow_control(&st,v,Role::Button),None);}
        st.selected=1;
        assert!(resolved(&st,&open).is_some()); // invocations may relocate, but focus never uses the stale row geometry.
        assert_eq!(selected_arrow_control(&st,&open,Role::Button),None);
        let fresh=primary(&st,1,true);
        assert_eq!(selected_arrow_control(&st,&fresh,Role::Button),Some(Primary));
        advance(&mut st);
        assert_eq!(selected_arrow_control(&st,&fresh,Role::Button),None);
    }

    #[test]
    fn stale_rendered_row_never_runs_the_new_action_at_its_old_index() {
        let mut st = state();
        let rendered = primary(&st, 0, false);
        st.results.insert(0, Hit { title: "Shutdown".into(), sub: String::new(), icon: IconRef::Glyph('x'),
            act: Act::Session(Session::ShutDown), identity: Target::plain(&Act::Session(Session::ShutDown)), kind: "Command", more: vec![], score: 500 });
        // No actual action is executed in the test. Even a very dangerous new
        // result at exactly the original index cannot become that callback.
        assert!(matches!(resolved(&st, &rendered), Some((1, Act::Launch(id))) if id == "a"));
        st.results.remove(1);
        assert!(resolved(&st, &rendered).is_none());
    }

    #[test]
    fn wide_card_open_admin_and_uninstall_are_bound_to_original_selection() {
        let mut st = state();
        let old = primary(&st, 0, true);
        let admin = secondary(&st, 0, &Act::Admin("a".into()));
        let uninstall = secondary(&st, 0, &Act::Open(What::Menu(Menu::Uninstall("a".into()))));
        assert!(matches!(resolved(&st, &admin), Some((0, Act::Admin(id))) if id == "a"));
        st.results.swap(0, 1);
        assert!(resolved(&st, &old).is_none());
        assert!(resolved(&st, &admin).is_none());
        assert!(resolved(&st, &uninstall).is_none());
        let new = primary(&st, 0, true);
        assert_ne!(press_key(&old, &Act::None, None), press_key(&new, &Act::None, None), "generic Open labels must not authorize a new target");
        let new_admin = secondary(&st, 0, &Act::Admin("b".into()));
        assert_ne!(press_key(&admin, &Act::None, None), press_key(&new_admin, &Act::None, None));
        st.selected = 1;
        assert!(matches!(resolved(&st, &old), Some((1, Act::Launch(id))) if id == "a"));
        assert!(matches!(resolved(&st, &uninstall), Some((1, Act::Open(What::Menu(Menu::Uninstall(id))))) if id == "a"));
    }

    #[test]
    fn stale_secondary_command_or_changed_launcher_is_refused() {
        let mut st = state();
        let pin = secondary(&st, 0, &Act::StartPin("a".into(), true));
        assert!(matches!(resolved(&st, &pin), Some((0, Act::StartPin(id, true))) if id == "a"));
        st.cfg.bar.start_pins = Some(vec!["a".into()]);
        assert!(resolved(&st, &pin).is_none(), "old Pin action no longer offered");
        let open = primary(&st, 0, false);
        let admin = secondary(&st, 0, &Act::Admin("a".into()));
        st.apps[0].target = r"C:\Other\a.exe".into();
        assert!(resolved(&st, &open).is_none(), "same app id but changed executable");
        assert!(resolved(&st, &admin).is_none());
    }

    #[test]
    fn duplicate_raw_launcher_id_never_authorizes_first_match_search_action(){
        let mut st=state();
        let launch=primary(&st,0,true);
        let admin=secondary(&st,0,&Act::Admin("a".into()));
        let mut other=st.apps[0].clone();
        other.id="A".into();other.target=r"C:\Other\b.exe".into();
        st.apps.push(other);
        assert!(!st.catalog_id_unambiguous("a"));
        assert!(st.app_action("a").is_none());
        assert!(resolved(&st,&launch).is_none());
        assert!(resolved(&st,&admin).is_none());
        assert!(st.catalog_id_unambiguous("b"));
        assert!(st.app_action("b").is_some());
    }

    #[test]
    fn nested_search_menu_confirmation_cannot_outlive_its_launcher_or_command() {
        let mut st = state();
        let open = context(&st, 0, &Menu::StartApp("a".into()));
        let (_, menu_act) = resolved(&st, &open).unwrap();
        let guard = MenuGuard::opening(invocation(&open).unwrap(), &menu_act).unwrap();
        let admin = Act::Admin("a".into());
        assert!(guard.allows(&st, Some(guard.menu()), &admin));
        assert!(!guard.allows(&st, Some(guard.menu()), &Act::Admin("b".into())));
        let old_key = activation_key(&admin, Some(&guard));
        let changed = context(&st, 1, &Menu::StartApp("b".into()));
        let (_, other_menu) = resolved(&st, &changed).unwrap();
        let other = MenuGuard::opening(invocation(&changed).unwrap(), &other_menu).unwrap();
        assert_ne!(old_key, activation_key(&Act::Admin("b".into()), Some(&other)));
        let pin = Act::StartPin("a".into(), true);
        assert!(guard.allows(&st, Some(guard.menu()), &pin));
        st.cfg.bar.start_pins = Some(vec!["a".into()]);
        assert!(!guard.allows(&st, Some(guard.menu()), &pin));

        let confirm = Menu::Uninstall("a".into());
        assert!(guard.allows(&st, Some(guard.menu()), &Act::Open(What::Menu(confirm.clone()))));
        let confirmation = guard.transfer(&confirm).unwrap();
        assert!(confirmation.allows(&st, Some(&confirm), &Act::Uninstall("a".into())));
        assert!(!confirmation.allows(&st, Some(&confirm), &Act::Uninstall("b".into())));
        assert!(guard.transfer(&Menu::Uninstall("b".into())).is_none());
        st.apps[0].remove = Remove::Package("Changed.Package".into());
        assert!(!confirmation.valid(&st));
        assert!(!confirmation.allows(&st, Some(&confirm), &Act::Uninstall("a".into())));
        assert!(!guard.allows(&st, Some(guard.menu()), &admin));
    }

    #[test]
    fn window_binding_rejects_changed_cached_or_observed_process_identity() {
        let mut st = state();
        let h = 123;
        let w = smooth_platform::wins::Win { hwnd: h, title: "Same name".into(), aumid: "test.app".into(),
            exe: r"C:\Preview\app.exe".into(), pid: 42, minimized: false, extent: (100, 100), monitor: 0 };
        st.wins = vec![w.clone()];
        st.results = vec![Hit { title: w.title.clone(), sub: String::new(), icon: IconRef::Glyph('x'),
            act: Act::Window(h), identity: Target::window(&w, 77), kind: "Window", more: vec![], score: 50 }];
        let old = primary(&st, 0, true);
        let command = invocation(&old).unwrap();
        assert!(matches!(resolved(&st, &old), Some((0, Act::Window(handle))) if handle == h));
        assert_eq!(command.window_target(), Some((h, 42, 77)));
        assert!(command.matches_window_activation(h, true, 77));
        assert!(!command.matches_window_activation(h, false, 77));
        assert!(!command.matches_window_activation(h, true, 999));
        assert!(!command.matches_window_activation(999, true, 77));
        st.wins[0].pid = 43; // reused HWND
        assert!(resolved(&st, &old).is_none());
        st.wins[0] = w;
        st.wins[0].exe = r"C:\Other\app.exe".into();
        assert!(resolved(&st, &old).is_none());
        st.wins.clear();
        assert!(resolved(&st, &old).is_none());
    }

    #[test]
    fn generation_rank_and_query_prevent_late_callbacks_even_if_name_returns() {
        let mut st = state();
        let original = primary(&st, 0, false);
        st.rank = Rank::Newest;
        assert!(resolved(&st, &original).is_none());
        st.rank = Rank::Relevant;
        st.drafts.insert(Field::Search, smooth_core::edit::TextBox::new("different"));
        assert!(resolved(&st, &original).is_none());
        st.drafts.insert(Field::Search, smooth_core::edit::TextBox::new("mock"));
        advance(&mut st); // even the same eventual query is a new interaction
        assert!(resolved(&st, &original).is_none());
        assert!(matches!(resolved(&st, &primary(&st, 0, true)), Some((0, Act::Launch(id))) if id == "a"));
    }

    #[test]
    fn async_refresh_follows_selected_identity_and_file_context_keeps_exact_path() {
        let mut st = state();
        let previous = st.selected;
        let chosen = selected_target(&st);
        st.results.swap(0, 1);
        restore_selection(&mut st, previous, chosen);
        assert_eq!(st.selected, 1);
        let path = r"C:\Preview\selected.txt";
        let path2 = r"C:\Other\selected.txt";
        st.results = vec![crate::search::file_hit(&smooth_platform::files::Hit { name: "Same filename".into(), path: path.into(), folder: false })];
        st.selected = 0;
        let file_menu = context(&st, 0, &Menu::File(path.into()));
        let copy = secondary(&st, 0, &Act::Copy(path.into()));
        assert!(matches!(resolved(&st, &file_menu), Some((0, Act::Open(What::Menu(Menu::File(p))))) if p == path));
        assert!(matches!(resolved(&st, &copy), Some((0, Act::Copy(p))) if p == path));
        let previous = st.selected;
        let chosen = selected_target(&st);
        st.results[0] = crate::search::file_hit(&smooth_platform::files::Hit { name: "Same filename".into(), path: path2.into(), folder: false });
        restore_selection(&mut st, previous, chosen);
        assert_eq!(st.selected, result_binding::NO_SELECTION);
        assert!(resolved(&st, &file_menu).is_none());
        assert!(resolved(&st, &copy).is_none());
    }
    #[test]
    fn rendered_notification_open_dismiss_clear_match_exact_grant_and_operation() {
        let key = |id, ticks| smooth_platform::notify::NoteKey::new(id, ticks, "Fixture".into());
        let a = key(7, 100);
        let b = key(7, 101);
        let old = [Act::NoteOpen(a.clone(), Some(1)), Act::NoteDismiss(a.clone(), Some(1)), Act::NotesClear(1, vec![a.clone()])];
        let new = [Act::NoteOpen(a.clone(), Some(2)), Act::NoteDismiss(a.clone(), Some(2)), Act::NotesClear(2, vec![a.clone()])];
        let reused = [Act::NoteOpen(b.clone(), Some(1)), Act::NoteDismiss(b.clone(), Some(1)), Act::NotesClear(1, vec![b.clone()])];
        for (old, reused) in old.iter().zip(reused.iter()) {
            assert_ne!(activation_key(old, None), activation_key(reused, None));
        }
        for (a, b) in old.iter().zip(new.iter()) {
            assert!(activation_key(a, None).is_some());
            assert_ne!(activation_key(a, None), activation_key(b, None));
            assert_ne!(press_key(a, &Act::None, None), press_key(b, &Act::None, None));
        }
        assert_ne!(activation_key(&old[0], None), activation_key(&old[1], None));
        assert_ne!(activation_key(&Act::NoteOpen(a.clone(), Some(1)), None), activation_key(&Act::NoteOpen(key(8, 100), Some(1)), None));
        assert_ne!(activation_key(&Act::NoteDismiss(a.clone(), Some(1)), None), activation_key(&Act::NoteDismiss(a, None), None));
    }

}


#[test]
fn appearance_activation_cannot_retarget_a_different_theme_at_the_same_position() {
    use smooth_core::config::Appearance;
    use std::rc::Rc;
    let theme = Act::ApplyAppearance(Rc::new(Appearance::preset(0)));
    let rebuilt = Act::ApplyAppearance(Rc::new(Appearance::preset(0)));
    let different = Act::ApplyAppearance(Rc::new(Appearance::preset(5)));
    let key = activation_key(&theme, None).unwrap();
    assert_eq!(Some(key.clone()), activation_key(&rebuilt, None));
    assert_ne!(Some(key), activation_key(&different, None));
    assert_ne!(press_key(&theme, &Act::None, None), press_key(&different, &Act::None, None));
}

#[test]
fn spotify_volume_activation_cannot_retarget_same_position_or_provider() {
    use crate::spotify_volume::Source;
    let a=Source::Web("exact-device".into(),5);
    let b=Source::Web("another-device".into(),5);
    let c=Source::Web("exact-device".into(),9);
    let slider=|source:Source|Act::Slide(Slide::SpotifyVolume(source));
    let key=activation_key(&slider(a.clone()),None).unwrap();
    for other in [b,c] {assert_ne!(Some(key.clone()),activation_key(&slider(other),None));}
    let pressed=press_key(&slider(a.clone()),&Act::None,None).unwrap();
    assert_eq!(Some(pressed),press_key(&slider(a.clone()),&Act::None,None));
    assert_ne!(Some(key),activation_key(&Act::SpotifyVolume(a.clone(),0),None));
    assert_ne!(activation_key(&Act::SpotifyVolume(a.clone(),0),None),activation_key(&Act::SpotifyVolume(a,37),None));
}

#[cfg(test)]
#[test]
fn tray_access_callback_encoding_is_part_of_the_exact_command() {
    use smooth_platform::tray::CallbackIdentity;
    let build = |message, version| TrayCommand::Icon {
        hwnd: 3, uid: 5, pid: 7, registration:11, callback: CallbackIdentity { message, version },
        key: Some("guid:fixture".into()), menu: false,
    };
    assert!(build(1234, 3) == build(1234, 3));
    assert!(build(1234, 3) != build(1234, 4));
    assert!(build(1234, 4) != build(5678, 4));
}
