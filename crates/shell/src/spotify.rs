//! Local Spotify Desktop integration. Only inspect the player controls and the queue.
//! UI Automation objects stay on the background MTA thread.
use smooth_core::i18n::tr;
use crate::spotify_volume::{Source,Mode,Scope,ProviderKey};
use smooth_platform::{util, wins};
use std::time::Duration;
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        System::{Com::*, Variant::VARIANT},
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
};
#[path = "spotify_art.rs"]
mod art;
type Element = IUIAutomationElement;

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Read,
    /// Existing configured account, player proof only. Never a library/UIA
    /// command or rendered mutation.
    Player(crate::spotify_web::Ticket),
    Transport(smooth_platform::media::Cmd),
    Device(ConnectAction, String),
    Select(usize,usize,String),
    Queue,
    Shuffle,
    Repeat,
    History,
    Page(usize, bool),
    Browse(String),
    Pick(String),
    Like,
    Play(usize, String),
}
/// Only actions supported by the already configured Spotify playback API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectRows {
    Collection(String), // the empty URI is the explicit Liked Songs collection
    Queue { history:bool },
}
#[derive(Clone, Debug, PartialEq)]
pub enum ConnectAction {
    Transport(smooth_platform::media::Cmd),
    Select(ConnectRows, usize, String),
    Shuffle,
    Repeat,
    Like(String, bool),
}
#[derive(Clone, Debug, PartialEq)]
pub struct ConnectPlayer {
    pub id:String,
    pub name:String,
    pub computer:bool,
    pub title:String,
    pub artist:String,
    pub uri:Option<String>,
    pub playing:bool,
    pub liked:Option<bool>,
    pub progress:Option<(u64,u64)>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
pub web:bool,pub playing:bool,pub ids:std::collections::HashMap<(usize,usize),String>,
    pub art: std::collections::HashMap<(usize, usize), String>,
    pub library: Vec<(String, String)>,
    pub tracks: Vec<(String, String)>,
    pub heading: String,
    pub collection:Option<String>,
    pub history: bool,
    pub items: Vec<(String, String)>,
    pub status: String,
    pub shuffle: bool,
    pub repeat: bool,
    pub liked: bool,
    pub ready: bool,
    pub library_label: String,
    /// Absolute player-volume control, only when the current Spotify Connect device supports it.
    pub volume: Option<(Source, u8)>,
    /// Native UI Automation reports volume but current Spotify Desktop can ignore RangeValue writes
    /// despite advertising a writable range. Do not present that readback as an editable control.
    pub read_only_volume: Option<u8>,
    pub local_volume_allowed:bool,
    pub provider:Option<ProviderKey>,
    pub auth:Option<crate::spotify_web::Ticket>,
    /// Fresh me/player proof, never inferred from a native GSMTC session.
    pub connect:Option<ConnectPlayer>,
    /// A successful player observation distinguishes remote/unknown from a
    /// transient Web failure. Only fresh proof can change provider identity.
    pub player_observed_at:Option<std::time::Instant>,
    pub volume_observed_at:Option<std::time::Instant>,
    pub volume_failure_serial:u64,
    /// The UI's exact authorized view; set when publishing its control scope.
    pub control_view:u64,
    pub blocks_local:bool,
    pub transient_player:bool,
}
impl Snapshot {
    // Move display rows only. A new view still needs its own device, queue and provider.
    pub fn take_library(&mut self, old: &mut Self) {
        if !self.web || !old.web || self.auth.is_none() || self.auth != old.auth { return; }
        self.library = std::mem::take(&mut old.library);
        self.tracks = std::mem::take(&mut old.tracks);
        self.heading = std::mem::take(&mut old.heading);
        self.collection = old.collection.take();
        self.ids = std::mem::take(&mut old.ids);
        self.art = std::mem::take(&mut old.art);
        self.ids.retain(|(col,_),_| *col < 2);
        self.art.retain(|(col,_),_| *col < 2);
        self.ready = !self.library.is_empty();
    }

    pub fn fresh_player(&self,now:std::time::Instant)->bool{
        self.web&&self.player_observed_at.is_some_and(|seen|fresh_observation(seen,now,Duration::from_secs(20)))
    }
    pub fn transient_deadline(&self)->Option<std::time::Instant>{
        if self.transient_player{self.player_observed_at.map(|seen|seen+Duration::from_secs(20))}else{None}
    }
    pub fn preserve_measured_volume(&mut self,old:&Self){
        if let (Some((Source::Web(id,epoch),level)),Some((Source::Web(prior,prior_epoch),actual)))=(&mut self.volume,&old.volume){
            if id.as_str()==prior.as_str()&&self.auth==old.auth&&self.provider==old.provider&&self.volume_failure_serial==old.volume_failure_serial{
                *epoch=*prior_epoch;
                if old.volume_observed_at>self.volume_observed_at{
                    *level=*actual;self.volume_observed_at=old.volume_observed_at;
                }
            }
        }
    }
    pub fn apply_player(&mut self,mut player:Self){
        player.preserve_measured_volume(self);
        if self.auth!=player.auth||!self.web{*self=Default::default();}
        self.web=player.web;self.auth=player.auth;self.provider=player.provider;
        self.connect=player.connect;self.volume=player.volume;self.read_only_volume=player.read_only_volume;
        self.player_observed_at=player.player_observed_at;self.volume_observed_at=player.volume_observed_at;self.volume_failure_serial=player.volume_failure_serial;
        self.local_volume_allowed=player.local_volume_allowed;self.blocks_local=player.blocks_local;
        self.transient_player=player.transient_player;
        self.playing=player.playing;self.liked=player.liked;self.shuffle=player.shuffle;self.repeat=player.repeat;
        self.library_label=player.library_label;
    }
    pub fn connect_selected(&self,native:bool)->Option<&ConnectPlayer>{
        self.connect.as_ref().filter(|d|self.web && self.provider.is_some_and(|p|p.web) && (d.computer || !native))
    }
    /// Preserve library navigation while cached rows refresh, but never render
    /// an unbound Web mutation. Native-over-remote footer controls stay native.
    pub fn rendered_command(&self,cmd:Command,native:bool)->Option<Command>{
        if !self.web || matches!(cmd,Command::Read|Command::Queue|Command::History|Command::Browse(_)|Command::Select(0,..)) {
            return Some(cmd);
        }
        // Cached readback is a bounded volume-only continuity aid, not new
        // authority to start/skip/like from an unavailable Web player.
        if self.transient_player{return None;}
        let d=self.connect.as_ref().filter(|_|self.provider.is_some_and(|p|p.web))?;
        let action=match cmd {
            Command::Select(1,row,id)=>ConnectAction::Select(ConnectRows::Collection(self.collection.clone()?),row,id),
            Command::Select(2,row,id)=>ConnectAction::Select(ConnectRows::Queue{history:self.history},row,id),
            Command::Transport(c) if self.connect_selected(native).is_some()=>ConnectAction::Transport(c),
            Command::Shuffle if self.connect_selected(native).is_some()=>ConnectAction::Shuffle,
            Command::Repeat if self.connect_selected(native).is_some()=>ConnectAction::Repeat,
            Command::Like if self.connect_selected(native).is_some()=>ConnectAction::Like(d.uri.clone()?,d.liked?),
            _=>return None,
        };
        Some(Command::Device(action,d.id.clone()))
    }
    pub fn current_command(&self,cmd:&Command,native:bool)->bool{
        if !self.web{return !matches!(cmd,Command::Device(..));}
        match cmd {
            Command::Device(action,id)=>!self.transient_player&&self.connect.as_ref().is_some_and(|d|d.id==*id && self.provider.is_some_and(|p|p.web) && match action {
                ConnectAction::Select(rows,row,id)=>match rows{
                    ConnectRows::Collection(uri)=>self.collection.as_ref()==Some(uri)&&self.ids.get(&(1,*row))==Some(id),
                    ConnectRows::Queue{history}=>self.history==*history&&self.ids.get(&(2,*row))==Some(id),
                },
                ConnectAction::Like(uri,liked)=>self.connect_selected(native).is_some() && d.uri.as_ref()==Some(uri) && d.liked==Some(*liked),
                _=>self.connect_selected(native).is_some(),
            }),
            Command::Read|Command::Queue|Command::History|Command::Browse(_)|Command::Select(0,..)=>true,
            _=>false,
        }
    }
}
fn window() -> Option<HWND> {
    unsafe extern "system" fn add(h: HWND, l: LPARAM) -> BOOL {
        if unsafe { IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 } {
            unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
        }
        true.into()
    }
    let mut v: Vec<HWND> = vec![];
    unsafe { EnumWindows(Some(add), LPARAM(&mut v as *mut _ as isize)).ok()? };
    v.into_iter().find(|&h| util::process_path(wins::pid(h)).is_some_and(|p| p.to_lowercase().ends_with("\\spotify.exe")))
}
fn find(u: &IUIAutomation, el: &Element, prop: UIA_PROPERTY_ID, value: &str) -> Option<Element> {
    unsafe { el.FindFirst(TreeScope_Descendants, &u.CreatePropertyCondition(prop, &VARIANT::from(value)).ok()?).ok() }
}
fn press(el: &Element) -> Result<()> {
    unsafe {
        if let Ok(b) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
            return b.Invoke();
        }
        el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)?.Toggle()
    }
}
fn name(e: &Element) -> String {
    unsafe { e.CurrentName().unwrap_or_default().to_string() }
}
fn list(u: &IUIAutomation, el: &Element, kind: UIA_CONTROLTYPE_ID) -> Result<IUIAutomationElementArray> {
    unsafe { el.FindAll(TreeScope_Descendants, &u.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0))?) }
}
fn play_name(label: &str) -> Option<&str> {
    ["Play ", "Pause ", "Воспроизвести ", "Приостановить "].iter().find_map(|prefix| label.strip_prefix(prefix))
}
fn invoke_tab(el: &Element) -> Result<()> {
    if press(el).is_ok() {
        return Ok(());
    }
    unsafe {
        if let Ok(tab) = el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
            return tab.Select();
        }
    }
    press(el)
}
fn player_bar(u: &IUIAutomation, root: &Element) -> Option<Element> {
    ["Now playing bar", "Панель воспроизведения", "Сейчас играет", "Pasek odtwarzania"].iter().find_map(|n| find(u, root, UIA_NamePropertyId, n))
}
fn volume_range(u: &IUIAutomation, bar: &Element) -> Option<IUIAutomationRangeValuePattern> {
    let sliders = list(u, bar, UIA_SliderControlTypeId).ok()?;
    unsafe {
        for i in 0..sliders.Length().ok()? {
            let Ok(slider) = sliders.GetElement(i) else { continue };
            // The same bar contains playback position. Only read an identified volume slider.
            let label = name(&slider).to_lowercase();
            let id = slider.CurrentAutomationId().unwrap_or_default().to_string().to_lowercase();
            if !["volume", "громкость", "głośność"].iter().any(|word| label.contains(word) || id.contains(word)) {
                continue;
            }
            if let Ok(range) = slider.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId) {
                return Some(range);
            }
        }
    }
    None
}
fn volume_value(range: &IUIAutomationRangeValuePattern) -> Option<u8> {
    unsafe { crate::spotify_volume::percent(range.CurrentMinimum().ok()?, range.CurrentMaximum().ok()?, range.CurrentValue().ok()?) }
}
fn desktop_range() -> Option<IUIAutomationRangeValuePattern> {
    unsafe {
        let u: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = u.ElementFromHandle(window()?).ok()?;
        volume_range(&u, &player_bar(&u, &root)?)
    }
}
// Deliberately no UIA write fallback. Spotify's native Chromium accessibility provider
// can expose a writable RangeValue pattern but ignore SetValue, even at an advertised step.
// Native readback is still useful, and the user may adjust it directly in Spotify.
fn read(cmd: &Command) -> Result<Snapshot> {
    let mut snap = Snapshot::default();
    let Some(h) = window() else {
        snap.status = tr("Open Spotify Desktop to see your queue").into();
        return Ok(snap);
    };
    unsafe {
        let u: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let root = u.ElementFromHandle(h)?;
        let bar = player_bar(&u, &root);
        let Some(bar) = bar else {
            snap.status = tr("Open the Spotify window, then refresh").into();
            return Ok(snap);
        };
        snap.read_only_volume = volume_range(&u, &bar).as_ref().and_then(volume_value);
        let controls = bar.FindAll(TreeScope_Descendants, &u.CreateTrueCondition()?)?;
        snap.ready = true;
        let mut queue = None;
        let mut action = None;
        for i in 0..controls.Length()? {
            let el = controls.GetElement(i)?;
            if ![UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId].contains(&el.CurrentControlType()?) {
                continue;
            }
            let label = name(&el).to_lowercase();
            let kind = if label == "queue" || label == "очередь" {
                queue = Some(el.clone());
                Command::Queue
            } else if label.contains("shuffle") || label.contains("перемеш") {
                snap.shuffle = label.starts_with("disable") || label.contains("отключ");
                Command::Shuffle
            } else if label.contains("repeat") || label.contains("повтор") {
                snap.repeat = label.starts_with("disable")
                    || label.contains("one")
                    || label.contains("отключ")
                    || el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).and_then(|t| t.CurrentToggleState()).is_ok_and(|v| v == ToggleState_On);
                Command::Repeat
            } else if label.contains("liked songs") || label.contains("понравившиеся") || label == "add to playlist" || label == "add to library" || label == "add to other playlist" {
                snap.library_label = name(&el);
                snap.liked = label.starts_with("remove") || label.starts_with("удал") || label.contains("playlist");
                Command::Like
            } else {
                continue;
            };
            if &kind == cmd {
                action = Some(el);
            }
        }
        let panel = || find(&u, &root, UIA_AutomationIdPropertyId, "queue-panel");
        if matches!(cmd, Command::Shuffle | Command::Repeat | Command::Like) {
            if let Some(el) = action {
                press(&el)?
            } else {
                snap.status = tr("This control is unavailable for this track").into();
                return Ok(snap);
            }
            std::thread::sleep(Duration::from_millis(320));
            return read(&Command::Read);
        }
        let mut covers = art::Covers::default();
        let bottom = bar.CurrentBoundingRectangle().map_or(0, |r| r.top);
        let grids = list(&u, &root, UIA_DataGridControlTypeId)?;
        for gi in 0..grids.Length()?.min(14) {
            let grid = grids.GetElement(gi)?;
            let heading = name(&grid);
            let library = matches!(heading.as_str(), "Your Library" | "Моя медиатека" | "Медиатека");
            if !library
                && (!snap.tracks.is_empty()
                    || heading.is_empty()
                    || matches!(heading.as_str(), "Now playing" | "Next up" | "Сейчас играет" | "Recently played" | "Недавно прослушано")
                    || list(&u, &grid, UIA_TreeItemControlTypeId)?.Length()? > 0)
            {
                continue;
            }
            let buttons = list(&u, &grid, UIA_ButtonControlTypeId)?;
            let mut previous = None;
            let mut edge = None;
            for i in 0..buttons.Length()?.min(480) {
                let b = buttons.GetElement(i)?;
                let label = name(&b);
                let Some(full) = play_name(&label) else {
                    previous = Some(b);
                    continue;
                };
                if let Command::Page(col, down) = cmd {
                    if *col == usize::from(!library) && (*down || edge.is_none()) {
                        edge = Some(b.clone());
                    }
                }
                let (title, artist) = full.split_once(" by ").unwrap_or((full, ""));
                if library {
                    if let Command::Browse(wanted) = cmd {
                        if wanted == full {
                            if let Some(el) = &previous {
                                press(el)?;
                                for _ in 0..10 {
                                    std::thread::sleep(Duration::from_millis(160));
                                    if find(&u, &root, UIA_NamePropertyId, full).is_some_and(|v| v.CurrentControlType().ok() == Some(UIA_DataGridControlTypeId)) {
                                        break;
                                    }
                                }
                                return read(&Command::Read);
                            }
                        }
                    }
                    if let Ok(r) = b.CurrentBoundingRectangle() {
                        covers.add(0, snap.library.len(), r);
                    }
                    snap.library.push((full.to_owned(), String::new()));
                } else {
                    if let Command::Pick(wanted) = cmd {
                        if wanted == full {
                            press(&b)?;
                            std::thread::sleep(Duration::from_millis(350));
                            return read(&Command::Read);
                        }
                    }
                    snap.heading = heading.clone();
                    if let Ok(r) = b.CurrentBoundingRectangle() {
                        covers.add(1, snap.tracks.len(), r);
                    }
                    snap.tracks.push((title.into(), artist.into()));
                }
            }
            if let Some(b) = edge {
                if let Ok(scroll) = b.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId) {
                    scroll.ScrollIntoView()?;
                    std::thread::sleep(Duration::from_millis(400));
                    return read(&Command::Read);
                }
            }
        }
        let mut q = panel();
        if q.is_none() && matches!(cmd, Command::Queue | Command::History) {
            if let Some(el) = queue {
                press(&el)?;
            }
            for _ in 0..5 {
                std::thread::sleep(Duration::from_millis(180));
                q = panel();
                if q.is_some() {
                    break;
                }
            }
        }
        let Some(q) = q else {
            covers.finish(h, bottom, &mut snap);
            snap.status = tr("Show the queue in Spotify to load upcoming tracks").into();
            return Ok(snap);
        };
        let tabs = list(&u, &root, UIA_TabItemControlTypeId)?;
        for i in 0..tabs.Length()? {
            let tab = tabs.GetElement(i)?;
            if !matches!(name(&tab).as_str(), "Recently played" | "Queue" | "Очередь" | "Недавно прослушано" | "Недавно прослушанные") {
                continue;
            }
            let history = matches!(name(&tab).as_str(), "Recently played" | "Недавно прослушано" | "Недавно прослушанные");
            let selected = tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).and_then(|v| v.CurrentIsSelected()).is_ok_and(|b| b.as_bool());
            if selected {
                snap.history = history
            }
            if !selected && matches!((cmd, history), (Command::History, true) | (Command::Queue, false)) {
                invoke_tab(&tab)?;
                for _ in 0..10 {
                    std::thread::sleep(Duration::from_millis(160));
                    if tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).and_then(|v| v.CurrentIsSelected()).is_ok_and(|b| b.as_bool()) {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(150));
                return read(&Command::Read);
            }
        }
        let q = if snap.history { find(&u, &root, UIA_AutomationIdPropertyId, "history-panel").unwrap_or(q) } else { q };
        let rows = list(&u, &q, UIA_TreeItemControlTypeId)?;
        // The first tree item belongs to the separate 'Now playing' grid.
        let now = ["Now playing", "Сейчас играет"].iter().find_map(|n| find(&u, &q, UIA_NamePropertyId, n));
        let skip = if now.is_some() && !snap.history { 1 } else { 0 };
        for i in skip..rows.Length()?.min(51) {
            let row = rows.GetElement(i)?;
            let title = name(&row);
            let artists = list(&u, &row, UIA_HyperlinkControlTypeId)?;
            let artist = (0..artists.Length()?).filter_map(|j| artists.GetElement(j).ok().map(|e| name(&e))).collect::<Vec<_>>().join(", ");
            if let Command::Play(index, expected) = cmd {
                if *index == snap.items.len() && expected == &title {
                    let buttons = list(&u, &row, UIA_ButtonControlTypeId)?;
                    for j in 0..buttons.Length()? {
                        let b = buttons.GetElement(j)?;
                        let text = name(&b);
                        if text.starts_with("Play ") || text.starts_with("Воспроизвести ") {
                            press(&b)?;
                            std::thread::sleep(Duration::from_millis(450));
                            return read(&Command::Read);
                        }
                    }
                }
            }
            if let Ok(r) = row.CurrentBoundingRectangle() {
                covers.add(2, snap.items.len(), r);
            }
            snap.items.push((title, artist));
        }
        if snap.history && snap.items.is_empty() {
            let buttons = list(&u, &q, UIA_ButtonControlTypeId)?;
            for i in 0..buttons.Length()?.min(180) {
                let b = buttons.GetElement(i)?;
                let s = name(&b);
                let Some(full) = play_name(&s) else { continue };
                let (title, artist) = full.split_once(" by ").unwrap_or((full, ""));
                if let Command::Play(n, wanted) = cmd {
                    if *n == snap.items.len() && wanted == title {
                        press(&b)?;
                        std::thread::sleep(Duration::from_millis(350));
                        return read(&Command::Read);
                    }
                }
                snap.items.push((title.into(), artist.into()));
            }
        }
        if matches!(cmd, Command::Play(..)) {
            snap.status = tr("Queue changed. Select the track again.").into();
        } else if snap.items.is_empty() {
            snap.status = tr("No upcoming tracks").into();
        }
        covers.finish(h, bottom, &mut snap);
    }
    Ok(snap)
}
#[path="spotify_volume_queue.rs"] mod volume_queue;
use volume_queue::Latest;
#[derive(Clone)]
struct VolumeRequest { id:u64, source:Source, percent:u8, view:u64, auth:Option<crate::spotify_web::Ticket>,until:Option<std::time::Instant> }
impl VolumeRequest{
    fn current(&self)->bool{
        view_epoch()==self.view&&self.until.is_none_or(|t|std::time::Instant::now()<t)&&accepts(&self.source)&&!crate::spotify_web::login_pending()&&crate::spotify_web::connection()==self.auth
    }
}
use std::sync::{Mutex,OnceLock,mpsc::{Sender,channel},atomic::{AtomicBool, AtomicU64, Ordering::SeqCst}};
use smooth_platform::audio::{SpotifySessionMixer,SpotifySessionError};
static CONTROL:Scope=Scope::new();
static VIEW:AtomicU64=AtomicU64::new(1);
static WEB_VOLUME:Mutex<Latest<VolumeRequest>>=Mutex::new(Latest::new());
// A failed exact Web volume write invalidates only this view's transient
// cached player proof until a new current device observation arrives.
static WEB_FAILURE:Mutex<(u64,u64)>=Mutex::new((0,0)); // exact view, monotonic rejection serial
fn volume_failure()->(u64,u64){*WEB_FAILURE.lock().unwrap()}
pub fn current_volume_proof(s:&Snapshot)->bool{
    let (view,serial)=volume_failure();
    (!s.transient_player||s.transient_deadline().is_some_and(|t|std::time::Instant::now()<t))&&
        (!s.web||view!=view_epoch()||s.volume_failure_serial==serial)
}
static READING:AtomicBool=AtomicBool::new(false);
static PLAYER_READING:AtomicBool=AtomicBool::new(false);
struct PlayerSlot;
impl Drop for PlayerSlot{fn drop(&mut self){PLAYER_READING.store(false,SeqCst);}}
// Only the local worker may preserve the native mixer object across an exact
// warm view transfer; it independently checks its currently bound ticket.
static LOCAL_HANDOFF:Mutex<Option<(u64,u64,u64)>>=Mutex::new(None);
pub fn view_epoch()->u64 {VIEW.load(SeqCst)}
pub fn reset_view() {let _=rotate_view(None);}
pub fn rotate_view(source:Option<&Source>)->(u64,Option<Source>){
    let mut handoff=LOCAL_HANDOFF.lock().unwrap();
    let view=VIEW.fetch_add(1,SeqCst)+1;
    let next=source.and_then(|s|CONTROL.remint(s));
    if next.is_none(){CONTROL.set(Mode::Off,true);}
    *handoff=match(source,&next){(Some(Source::Windows{epoch:old,ticket}),Some(Source::Windows{epoch:new,..}))=>Some((*old,*new,*ticket)),_=>None};
    READING.store(false,SeqCst);
    (view,next)
}
pub fn fresh_observation(seen:std::time::Instant,now:std::time::Instant,max:Duration)->bool{
    now.checked_duration_since(seen).is_some_and(|age|age<max)
}
pub fn control_mode(mode:Mode,reset:bool)->u64 {CONTROL.set(mode,reset)}
pub fn accepts(source:&Source)->bool {CONTROL.accepts(source)}
pub fn local_epoch()->Option<u64>{
    let epoch=CONTROL.current(); (epoch&3==Mode::Windows as u64).then_some(epoch)
}
// Only actual measured same-view/account player evidence may bridge a short
// read failure. The worker's fresh GET before every write remains mandatory.
#[derive(Clone)]
struct RecentPlayer {
    view:u64,auth:crate::spotify_web::Ticket,seen:std::time::Instant,failure:u64,
    connect:Option<ConnectPlayer>,volume:Option<(Source,u8)>,reported:Option<u8>,
    playing:bool,liked:bool,shuffle:bool,repeat:bool,local:bool,blocks_local:bool,
}
impl RecentPlayer{
    fn capture(view:u64,auth:crate::spotify_web::Ticket,failure:u64,seen:std::time::Instant,s:&Snapshot)->Self{
        Self{view,auth,seen,failure,connect:s.connect.clone(),volume:s.volume.clone(),reported:s.read_only_volume,
            playing:s.playing,liked:s.liked,shuffle:s.shuffle,repeat:s.repeat,local:s.local_volume_allowed,blocks_local:s.blocks_local}
    }
    fn reusable(&self,view:u64,auth:crate::spotify_web::Ticket,failure:u64,now:std::time::Instant)->bool{
        cached_player_current(self.view==view&&self.auth==auth,self.failure==failure,self.seen,now)
    }
    fn restore(&self,s:&mut Snapshot){
        s.connect=self.connect.clone();s.volume=self.volume.clone();s.read_only_volume=self.reported;
        s.player_observed_at=Some(self.seen);
        s.volume_observed_at=s.volume.as_ref().map(|_|self.seen);
        s.playing=self.playing;s.liked=self.liked;s.shuffle=self.shuffle;s.repeat=self.repeat;
        s.local_volume_allowed=self.local;s.blocks_local=self.blocks_local;s.transient_player=true;
        s.library_label=tr(if self.liked{"Remove from Liked Songs"}else{"Save to Liked Songs"}).into();
    }
}
fn cached_player_current(scope:bool,unchanged_failure:bool,seen:std::time::Instant,now:std::time::Instant)->bool{
    scope&&unchanged_failure&&now.saturating_duration_since(seen)<=Duration::from_secs(20)
}
#[test]
fn transient_volume_cache_expires_and_cannot_rebind_after_rejection(){
    let t=std::time::Instant::now();
    assert!(cached_player_current(true,true,t,t+Duration::from_secs(20)));
    assert!(!cached_player_current(true,true,t,t+Duration::from_secs(21)));
    assert!(!cached_player_current(false,true,t,t));
    assert!(!cached_player_current(true,false,t,t));
}
fn bind_player(snap:&mut Snapshot,epoch:u64,connection:Option<crate::spotify_web::Ticket>,revision:&mut u64,last_device:&mut Option<(String,bool)>){
    let device=snap.connect.as_ref().map(|d|(d.id.clone(),d.computer));
    if *last_device!=device{
        *last_device=device;*revision=revision.saturating_add(1);CONTROL.set(Mode::Off,true);
    }
    snap.provider=Some(ProviderKey{web:connection.is_some(),view:epoch,revision:*revision});
    snap.auth=connection;
    if (!snap.local_volume_allowed&&local_epoch().is_some())||
        (snap.volume.is_none()&&CONTROL.current()&3==Mode::Web as u64){CONTROL.set(Mode::Off,true);}
}
fn worker(link:&crate::jobs::Link)->&'static Sender<(u64,Option<ProviderKey>,Command)> {
    static TX:OnceLock<Sender<(u64,Option<ProviderKey>,Command)>>=OnceLock::new();
    TX.get_or_init(||{
        let(tx,rx)=channel::<(u64,Option<ProviderKey>,Command)>();let link=link.clone();
        util::thread("spotify",move||{
            let mut web=crate::spotify_web::Library::default();
            let mut warmed=None;
            let mut last_connection=None;let mut revision=0u64;let mut last_device:Option<(String,bool)>=None;
            let mut recent:Option<RecentPlayer>=None;let mut remote_block=false;
            for (epoch,expected,cmd) in rx {
                if matches!(cmd,Command::Read){READING.store(false,SeqCst);}
                let player_only=matches!(cmd,Command::Player(_));
                // Hold the single slot for the entire actual call, even when
                // visible demand revokes it or a library command runs first.
                let _player_slot=player_only.then(||PlayerSlot);
                if view_epoch()!=epoch {continue;}
                let connection=crate::spotify_web::connection();
                if let Command::Player(ticket)=&cmd{if connection!=Some(*ticket)||crate::spotify_web::login_pending(){continue;}}
                if last_connection!=Some(connection){
                    let changed=last_connection.is_some();
                    revision=revision.saturating_add(1);last_connection=Some(connection);
                    // Cleared account-specific cached lists/queue/player, even
                    // when both the old and new providers are Web.
                    web=Default::default();last_device=None;recent=None;remote_block=false;
                    // The initial no-account local probe is already exactly
                    // scoped by the panel. Do not retire it just for discovery.
                    if changed||connection.is_some(){CONTROL.set(Mode::Off,true);}
                }
                let provider=ProviderKey{web:connection.is_some(),view:epoch,revision};
                // Rebind a previously rendered library only after the worker
                // verifies the same account. Do not wait for every playlist page.
                if expected.is_none() && matches!(cmd,Command::Queue) {
                    if let Some(ticket)=connection {
                        link.send(crate::jobs::Msg::SpotifyReady(provider,ticket,web.cached_library(ticket)));
                    }
                }
                // A queued command belongs to the provider actually rendered at
                // the user's click, never a provider selected later by a file.
                let moved=crate::spotify_volume::provider_moved(expected,provider);
                let cmd=if moved{Command::Read}else{cmd};
                let failure=volume_failure();
                let read_only=matches!(cmd,Command::Player(_)|Command::Read|Command::Queue|Command::History|Command::Browse(_)|Command::Select(0,..));
                let mut snap=if let Some(ticket)=connection{
                    if matches!(cmd,Command::Page(..)){continue;}
                    if player_only{web.player_only(ticket,||view_epoch()==epoch&&crate::spotify_web::connection()==Some(ticket))}
                    else{web.snapshot(ticket,&cmd,||view_epoch()==epoch&&crate::spotify_web::connection()==Some(ticket),|mut proof|{
                        if view_epoch()!=epoch||crate::spotify_web::connection()!=Some(ticket)||volume_failure()!=failure{return;}
                        let Some(seen)=proof.player_observed_at else{return;};
                        proof.volume_failure_serial=failure.1;
                        remote_block=proof.blocks_local;
                        recent=Some(RecentPlayer::capture(epoch,ticket,failure.1,seen,&proof));
                        bind_player(&mut proof,epoch,Some(ticket),&mut revision,&mut last_device);
                        link.send(crate::jobs::Msg::SpotifyEarly(epoch,proof));
                    })}
                }else{
                    web=Default::default();
                    let mut native=read(&cmd).unwrap_or_else(|_|Snapshot {status:tr("Spotify did not respond. Refresh to retry.").into(),..Default::default()});
                    native.local_volume_allowed=!crate::spotify_web::login_pending();
                    native
                };
                if view_epoch()!=epoch||crate::spotify_web::connection()!=connection{continue;}
                if let Some(ticket)=connection{
                    let current_failure=volume_failure();
                    snap.volume_failure_serial=current_failure.1;
                    let failed_here=current_failure.0==epoch;
                    if let Some(seen)=snap.player_observed_at {
                        remote_block=snap.blocks_local;
                        if failure==current_failure{
                            recent=Some(RecentPlayer::capture(epoch,ticket,current_failure.1,seen,&snap));
                        }else{
                            // A rejection happened while the player request
                            // was in flight. Do not rearm the stale scalar or
                            // silently switch to a local session.
                            snap.volume=None;snap.volume_observed_at=None;snap.read_only_volume=None;snap.local_volume_allowed=false;recent=None;
                        }
                    }else if read_only && snap.local_volume_allowed {
                        if let Some(p)=recent.as_ref().filter(|p|p.reusable(epoch,ticket,current_failure.1,std::time::Instant::now())){
                            p.restore(&mut snap);
                        }else{
                            // A known remote/unknown player is not converted
                            // to local merely because HTTP briefly failed.
                            if remote_block||failed_here{snap.local_volume_allowed=false;}
                        }
                    }else{
                        // Failed or uncertain mutation never earns old proof.
                        recent=None;snap.local_volume_allowed=false;
                    }
                }
                bind_player(&mut snap,epoch,connection,&mut revision,&mut last_device);
                if moved{snap.status=tr("Playback moved to another device. Try again.").into();}
                if !snap.web && snap.local_volume_allowed && snap.read_only_volume.is_none() {
                    snap.read_only_volume=desktop_range().as_ref().and_then(volume_value);
                }
                if view_epoch()==epoch&&crate::spotify_web::connection()==connection{
                    let warm = player_only && snap.player_observed_at.is_some() && warmed != connection;
                    link.send(if player_only{crate::jobs::Msg::SpotifyPlayer(epoch,snap)}else{crate::jobs::Msg::Spotify(epoch,snap)});
                    // One cancellable preload after the first visible player reading per account.
                    if let Some(ticket)=connection.filter(|_|warm) {
                        warmed=connection;
                        web.warm_library(ticket,||view_epoch()==epoch && crate::spotify_web::connection()==connection);
                    }
                }
            }
        });
        tx
    })
}
enum LocalJob {Probe,Write}
static LOCAL_READING:AtomicBool=AtomicBool::new(false);
static LOCAL_VOLUME:Mutex<Latest<VolumeRequest>>=Mutex::new(Latest::new());
fn matches_local_handoff(handoff:Option<(u64,u64,u64)>,old:Option<u64>,new:Option<u64>,ticket:Option<u64>)->bool{
    handoff.is_some_and(|(from,to,exact)|old==Some(from)&&new==Some(to)&&ticket==Some(exact))
}
fn local_worker_epoch(mixer:&mut SpotifySessionMixer,last:&mut Option<u64>)->Option<u64>{
    let mut handoff=LOCAL_HANDOFF.lock().unwrap();
    let epoch=local_epoch();
    if epoch!=*last{
        let keep=matches_local_handoff(handoff.take(),*last,epoch,mixer.current_ticket());
        if !keep{mixer.clear();}
        *last=epoch;
    }
    epoch
}
fn local_worker(link:&crate::jobs::Link)->&'static Sender<LocalJob> {
    static TX:OnceLock<Sender<LocalJob>>=OnceLock::new();
    TX.get_or_init(||{
        let(tx,rx)=channel();let link=link.clone();
        util::thread("spotify local session volume",move||{
            let mut mixer=SpotifySessionMixer::default(); let mut last=None;
            for job in rx {
                if matches!(job,LocalJob::Probe){
                    LOCAL_READING.store(false,SeqCst);
                    let view=view_epoch();
                    if let Some(epoch)=local_worker_epoch(&mut mixer,&mut last) {
                        let reading=mixer.read();let observed=std::time::Instant::now();
                        if view_epoch()==view&&local_epoch()==Some(epoch){link.send(crate::jobs::Msg::SpotifyLocalVolume(view,epoch,reading,observed));}
                    }
                    continue;
                }
                // A single wake owns all requests submitted while a write is
                // in flight. Drop superseded queued values, never replay them.
                loop {
                    let req=LOCAL_VOLUME.lock().unwrap().take();
                    let Some(req)=req else{break;};
                    let epoch=local_worker_epoch(&mut mixer,&mut last);
                    let exact_ticket=matches!(&req.source,Source::Windows{epoch:expected,ticket} if epoch==Some(*expected)&&mixer.current_ticket()==Some(*ticket));
                    let result=match &req.source{
                        Source::Windows{ticket,..} if exact_ticket&&req.current()=>{
                            mixer.set(*ticket,req.percent,||req.current()).map_err(|e|tr(match e{
                                SpotifySessionError::Unavailable=>"Local Spotify audio session changed or is unavailable.",
                                SpotifySessionError::Rejected=>"Windows rejected app volume adjustment.",
                                SpotifySessionError::Readback=>"Windows accepted app volume but readback failed.",
                            }).into())
                        }
                        _=>Err(tr("Playback moved to another device. Try again.").into()),
                    };
                    if let (Ok(reading),Some(epoch))=(&result,epoch){
                        if req.current(){
                            // The setter already returned actual measured readback.
                            // Avoid a second expensive full session enumeration.
                            link.send(crate::jobs::Msg::SpotifyLocalVolume(req.view,epoch,Some(*reading),std::time::Instant::now()));
                        }
                    }else if exact_ticket&&req.current(){CONTROL.revoke(&req.source);mixer.clear();}
                    link.send(crate::jobs::Msg::SpotifyVolume(req.view,req.id,req.source,req.percent,result.map(|r|r.percent),std::time::Instant::now()));
                }
            }
        });tx
    })
}
pub fn request_player(link:&crate::jobs::Link){
    let Some(ticket)=crate::spotify_web::connection() else{return;};
    if crate::spotify_web::login_pending()||PLAYER_READING.swap(true,SeqCst){return;}
    if worker(link).send((view_epoch(),None,Command::Player(ticket))).is_err(){PLAYER_READING.store(false,SeqCst);}
}
pub fn request_local(link:&crate::jobs::Link) {
    if local_epoch().is_none() || LOCAL_READING.swap(true,SeqCst){return;}
    if local_worker(link).send(LocalJob::Probe).is_err(){LOCAL_READING.store(false,SeqCst);}
}
fn request_from(link:&crate::jobs::Link,cmd:Command,expected:Option<ProviderKey>){
    if matches!(cmd,Command::Read) && READING.swap(true,SeqCst){return;}
    if worker(link).send((view_epoch(),expected,cmd)).is_err(){READING.store(false,SeqCst);}
}
/// Only background refresh/navigation may auto-select the currently connected
/// provider. User commands have the exact rendered provider at enqueue.
pub fn request(link:&crate::jobs::Link,cmd:Command){
    debug_assert!(matches!(cmd,Command::Read|Command::Queue));
    request_from(link,cmd,None);
}
pub fn request_bound(link:&crate::jobs::Link,cmd:Command,provider:Option<ProviderKey>){
    if provider.is_none()&&!matches!(cmd,Command::Read){return;}
    request_from(link,cmd,provider);
}
fn web_volume_worker(link:&crate::jobs::Link)->&'static Sender<()>{
    static TX:OnceLock<Sender<()>>=OnceLock::new();
    TX.get_or_init(||{
        let(tx,rx)=channel();let link=link.clone();
        util::thread("spotify Connect volume",move||{
            // Independent from slow playlist/queue pagination. Cache only
            // this worker's own rate limit; the auth lifecycle serializes
            // local session commits and never holds its lock over HTTP.
            let mut web=crate::spotify_web::Library::default();
            let mut last=None;
            for () in rx{
                loop{
                    let req=WEB_VOLUME.lock().unwrap().take();
                    let Some(req)=req else{break;};
                    if last!=req.auth{web=Default::default();last=req.auth;}
                    let result=match (&req.source,req.auth){
                        (Source::Web(device,_),Some(ticket)) if req.current()=>
                            web.set_volume(ticket,device,req.percent,||req.current()),
                        _=>Err(tr("Playback moved to another device. Try again.").into()),
                    };
                    if result.is_err(){
                        let mut failure=WEB_FAILURE.lock().unwrap();
                        if req.current()&&CONTROL.revoke(&req.source){
                            *failure=(req.view,failure.1.saturating_add(1));
                        }
                    }
                    let observed=result.as_ref().map(|(_,seen)|*seen).unwrap_or_else(|_|std::time::Instant::now());
                    link.send(crate::jobs::Msg::SpotifyVolume(req.view,req.id,req.source,req.percent,result.map(|(v,_)|v),observed));
                }
            }
        });tx
    })
}
pub fn request_volume(link:&crate::jobs::Link,source:Source,percent:u8,view:u64,auth:Option<crate::spotify_web::Ticket>,until:Option<std::time::Instant>)->u64 {
    static NEXT:AtomicU64=AtomicU64::new(1);let id=NEXT.fetch_add(1,SeqCst);
    let req=VolumeRequest{id,source:source.clone(),percent:percent.min(100),view,auth,until};
    let failed=if source.is_windows(){
        let wake=LOCAL_VOLUME.lock().unwrap().submit(req);
        if wake&&local_worker(link).send(LocalJob::Write).is_err(){LOCAL_VOLUME.lock().unwrap().failed_wake();true}else{false}
    }else{
        let wake=WEB_VOLUME.lock().unwrap().submit(req);
        if wake&&web_volume_worker(link).send(()).is_err(){WEB_VOLUME.lock().unwrap().failed_wake();true}else{false}
    };
    if failed{CONTROL.revoke(&source);link.send(crate::jobs::Msg::SpotifyVolume(view,id,source,percent,Err(tr("Playback moved to another device. Try again.").into()),std::time::Instant::now()));}
    id
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    Native(bool),
    Web(bool),
    Unavailable,
}
impl Playback {
    pub fn playing(self) -> bool {
        matches!(self, Self::Native(true) | Self::Web(true))
    }
}
pub fn playback(native: Option<bool>, web: bool, web_playing: bool) -> Playback {
    match native {
        Some(playing) => Playback::Native(playing),
        None if web => Playback::Web(web_playing),
        None => Playback::Unavailable,
    }
}

#[test]
fn native_transport_state_takes_priority_and_web_is_a_fallback() {
    assert_eq!(playback(Some(false), true, true), Playback::Native(false));
    assert_eq!(playback(Some(true), true, false), Playback::Native(true));
    assert_eq!(playback(None, true, true), Playback::Web(true));
    assert_eq!(playback(None, true, false), Playback::Web(false));
    assert_eq!(playback(None, false, true), Playback::Unavailable);
}


#[test]
fn delayed_player_read_does_not_replace_newer_measured_volume(){
    let t=std::time::Instant::now();
    let provider=ProviderKey{web:true,view:7,revision:4};
    let old=Snapshot{web:true,provider:Some(provider),volume:Some((Source::Web("pc".into(),9),61)),volume_observed_at:Some(t+Duration::from_secs(2)),..Default::default()};
    let mut late=Snapshot{web:true,provider:Some(provider),volume:Some((Source::Web("pc".into(),0),10)),volume_observed_at:Some(t),..Default::default()};
    late.preserve_measured_volume(&old);
    assert_eq!(late.volume,old.volume);
    late.provider=Some(ProviderKey{view:8,..provider});late.volume=Some((Source::Web("pc".into(),0),20));late.volume_observed_at=Some(t);
    late.preserve_measured_volume(&old);
    assert_eq!(late.volume,Some((Source::Web("pc".into(),0),20)));
    late.provider=Some(provider);late.volume=Some((Source::Web("different".into(),0),30));
    late.preserve_measured_volume(&old);
    assert_eq!(late.volume,Some((Source::Web("different".into(),0),30)));
}
#[test]
fn rendered_connect_actions_never_borrow_native_session_or_retarget(){
    let mut q=Snapshot{web:true,provider:Some(ProviderKey{web:true,view:7,revision:4}),..Default::default()};
    let c=smooth_platform::media::Cmd::Toggle;
    assert!(q.rendered_command(Command::Transport(c),false).is_none());
    assert!(q.rendered_command(Command::Select(1,0,"X".into()),false).is_none());
    assert_eq!(q.rendered_command(Command::Queue,false),Some(Command::Queue));
    q.connect=Some(ConnectPlayer{id:"A".into(),name:"PC".into(),computer:true,title:"Web".into(),artist:"Artist".into(),uri:Some("track".into()),playing:false,liked:Some(false),progress:None});
    let action=q.rendered_command(Command::Transport(c),true).unwrap();
    assert_eq!(action,Command::Device(ConnectAction::Transport(c),"A".into()));
    assert!(q.current_command(&action,true));
    q.transient_player=true;
    assert!(!q.current_command(&action,true));
    assert!(q.rendered_command(Command::Transport(c),true).is_none());
    q.transient_player=false;
    assert!(!q.current_command(&Command::Transport(c),true));
    q.collection=Some("spotify:playlist:A".into());
    q.ids.insert((1,1),"same-track".into());
    let row=q.rendered_command(Command::Select(1,1,"same-track".into()),true).unwrap();
    assert!(q.current_command(&row,true));
    q.collection=Some("spotify:playlist:B".into());
    assert!(!q.current_command(&row,true)); // same URI/index, different playlist
    q.collection=Some(String::new());
    let liked=q.rendered_command(Command::Select(1,1,"same-track".into()),true).unwrap();
    assert!(q.current_command(&liked,true)); // explicit Liked Songs, not missing
    q.collection=None;assert!(!q.current_command(&liked,true));
    q.ids.insert((2,0),"same-track".into());
    let queue=q.rendered_command(Command::Select(2,0,"same-track".into()),true).unwrap();
    assert!(q.current_command(&queue,true));
    q.history=true;
    assert!(!q.current_command(&queue,true));
    let like=q.rendered_command(Command::Like,true).unwrap();
    q.connect.as_mut().unwrap().uri=Some("different song".into());
    assert!(!q.current_command(&like,true));
    q.connect.as_mut().unwrap().id="B".into();
    assert!(!q.current_command(&action,true));
    q.connect.as_mut().unwrap().computer=false;
    assert!(q.connect_selected(true).is_none());
    assert!(q.rendered_command(Command::Transport(c),true).is_none());
    assert!(q.rendered_command(Command::Transport(c),false).is_some());
    q.connect=None;
    assert!(!q.current_command(&action,false));
}
pub fn preview() -> Snapshot {
    read(&Command::Read).unwrap_or_default()
}
#[test]
#[ignore = "requires a running Spotify desktop client"]
fn live_queue() {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    let q = read(&Command::Read).unwrap();
    for col in 0..3 {
        println!("art {col}: {}", q.art.keys().filter(|k| k.0 == col).count());
    }
    println!("{} library, {} tracks, {} rows, status {}", q.library.len(), q.tracks.len(), q.items.len(), q.status);
    assert!(q.ready && !q.items.is_empty());
}

#[test]
fn exact_warm_observation_and_local_handoff_are_bounded(){
    let t=std::time::Instant::now();let limit=Duration::from_secs(4);
    assert!(fresh_observation(t,t+Duration::from_secs(3),limit));
    assert!(!fresh_observation(t,t+limit,limit));
    assert!(!fresh_observation(t+limit,t,limit));
    assert!(matches_local_handoff(Some((10,14,7)),Some(10),Some(14),Some(7)));
    for (old,new,ticket) in [(Some(6),Some(14),Some(7)),(Some(10),Some(18),Some(7)),(Some(10),Some(14),Some(8)),(None,Some(14),Some(7))]{
        assert!(!matches_local_handoff(Some((10,14,7)),old,new,ticket));
    }
}
#[test]
fn warm_snapshot_keeps_measured_player_but_not_old_library_actions(){
    let t=std::time::Instant::now();
    let mut previous=Snapshot{web:true,player_observed_at:Some(t),volume_observed_at:Some(t),
        provider:Some(ProviderKey{web:true,view:7,revision:9}),volume:Some((Source::Web("exact-device".into(),5),32)),
        library:vec![("Old collection".into(),String::new())],collection:Some("old-collection".into()),ready:true,
        connect:Some(ConnectPlayer{id:"exact-device".into(),name:"Player".into(),computer:true,title:"Song".into(),artist:"Artist".into(),uri:Some("spotify:track:one".into()),playing:true,liked:None,progress:None}),
        ..Default::default()};
    previous.ids.insert((1,0),"spotify:track:other".into());
    assert!(previous.fresh_player(t+Duration::from_secs(19)));
    assert!(!previous.fresh_player(t+Duration::from_secs(20)));
    let mut warm=Snapshot::default();warm.apply_player(previous);
    assert_eq!(warm.connect.as_ref().map(|d|d.title.as_str()),Some("Song"));
    assert_eq!(warm.volume.as_ref().map(|(_,v)|*v),Some(32));
    assert_eq!(warm.player_observed_at,Some(t));
    assert!(warm.library.is_empty()&&warm.ids.is_empty()&&warm.collection.is_none()&&!warm.ready);
}
