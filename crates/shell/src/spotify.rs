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
}
impl Snapshot {
    pub fn connect_selected(&self,native:bool)->Option<&ConnectPlayer>{
        self.connect.as_ref().filter(|d|self.web && self.provider.is_some_and(|p|p.web) && (d.computer || !native))
    }
    /// Preserve library navigation while cached rows refresh, but never render
    /// an unbound Web mutation. Native-over-remote footer controls stay native.
    pub fn rendered_command(&self,cmd:Command,native:bool)->Option<Command>{
        if !self.web || matches!(cmd,Command::Read|Command::Queue|Command::History|Command::Browse(_)|Command::Select(0,..)) {
            return Some(cmd);
        }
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
            Command::Device(action,id)=>self.connect.as_ref().is_some_and(|d|d.id==*id && self.provider.is_some_and(|p|p.web) && match action {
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
type VolumeRequest = (u64, Source, u8);
use std::sync::{Mutex,OnceLock,mpsc::{Sender,channel},atomic::{AtomicBool, AtomicU64, Ordering::SeqCst}};
use smooth_platform::audio::{SpotifySessionMixer,SpotifySessionError};
static CONTROL:Scope=Scope::new();
static VIEW:AtomicU64=AtomicU64::new(1);
static VOLUME:Mutex<Option<VolumeRequest>>=Mutex::new(None);
static READING:AtomicBool=AtomicBool::new(false);
pub fn view_epoch()->u64 {VIEW.load(SeqCst)}
pub fn reset_view() {
    VIEW.fetch_add(1,SeqCst); CONTROL.set(Mode::Off,true); READING.store(false,SeqCst);
}
pub fn control_mode(mode:Mode,reset:bool)->u64 {CONTROL.set(mode,reset)}
pub fn accepts(source:&Source)->bool {CONTROL.accepts(source)}
pub fn local_epoch()->Option<u64>{
    let epoch=CONTROL.current(); (epoch&3==Mode::Windows as u64).then_some(epoch)
}
fn worker(link:&crate::jobs::Link)->&'static Sender<Option<(u64,Option<ProviderKey>,Command)>> {
    static TX:OnceLock<Sender<Option<(u64,Option<ProviderKey>,Command)>>>=OnceLock::new();
    TX.get_or_init(||{
        let(tx,rx)=channel();let link=link.clone();
        util::thread("spotify",move||{
            let mut web=crate::spotify_web::Library::default();
            let mut last_connection=None;let mut revision=0u64;let mut last_device:Option<(String,bool)>=None;
            for job in rx {
                let Some((epoch,expected,cmd)):Option<(u64,Option<ProviderKey>,Command)>=job else{
                    let req=VOLUME.lock().unwrap().take();
                    if let Some((id,source,percent))=req {
                        let result=match (&source,last_connection.flatten()){
                            (Source::Web(device,_),Some(ticket)) if accepts(&source)&&crate::spotify_web::connection()==Some(ticket)=>
                                web.set_volume(ticket,device,percent,||accepts(&source)&&crate::spotify_web::connection()==Some(ticket)),
                            _=>Err(tr("Playback moved to another device. Try again.").into()),
                        };
                        link.send(crate::jobs::Msg::SpotifyVolume(id,source,percent,result));
                    }
                    continue;
                };
                if matches!(cmd,Command::Read){READING.store(false,SeqCst);}
                if view_epoch()!=epoch {continue;}
                let connection=crate::spotify_web::connection();
                if last_connection!=Some(connection){
                    revision=revision.saturating_add(1);last_connection=Some(connection);
                    // Cleared account-specific cached lists/queue/player, even
                    // when both the old and new providers are Web.
                    web=Default::default();last_device=None;
                    CONTROL.set(Mode::Off,true);
                }
                let mut provider=ProviderKey{web:connection.is_some(),view:epoch,revision};
                // Rebind a previously rendered library only after the worker
                // verifies the same account. Do not wait for every playlist page.
                if expected.is_none() && matches!(cmd,Command::Queue) {
                    if let Some(ticket)=connection {
                        link.send(crate::jobs::Msg::SpotifyReady(provider,ticket));
                    }
                }
                // A queued command belongs to the provider actually rendered at
                // the user's click, never a provider selected later by a file.
                let moved=crate::spotify_volume::provider_moved(expected,provider);
                let cmd=if moved{Command::Read}else{cmd};
                let mut snap=if let Some(ticket)=connection{
                    if matches!(cmd,Command::Page(..)){continue;}
                    web.snapshot(ticket,&cmd,||view_epoch()==epoch&&crate::spotify_web::connection()==Some(ticket))
                }else{
                    web=Default::default();
                    let mut native=read(&cmd).unwrap_or_else(|_|Snapshot {status:tr("Spotify did not respond. Refresh to retry.").into(),..Default::default()});
                    native.local_volume_allowed=!crate::spotify_web::login_pending();
                    native
                };
                if view_epoch()!=epoch||crate::spotify_web::connection()!=connection{continue;}
                let device=snap.connect.as_ref().map(|d|(d.id.clone(),d.computer));
                if last_device!=device {
                    // Observed removal/switch, including back to a prior ID,
                    // retires both queued Web actions and volume gestures.
                    last_device=device;
                    revision=revision.saturating_add(1);provider.revision=revision;
                    CONTROL.set(Mode::Off,true);
                }
                snap.provider=Some(provider);
                snap.auth=connection;
                if moved{snap.status=tr("Playback moved to another device. Try again.").into();}
                // A verified Web result, including a remote device without adjustable
                // volume, revokes the local lease before its UI message arrives.
                if (!snap.local_volume_allowed && local_epoch().is_some()) ||
                    (snap.volume.is_none() && CONTROL.current()&3==Mode::Web as u64){
                    CONTROL.set(Mode::Off,true);
                }
                if !snap.web && snap.local_volume_allowed && snap.read_only_volume.is_none() {
                    snap.read_only_volume=desktop_range().as_ref().and_then(volume_value);
                }
                if view_epoch()==epoch&&crate::spotify_web::connection()==connection{link.send(crate::jobs::Msg::Spotify(epoch,snap));}
            }
        });
        tx
    })
}
enum LocalJob {Probe,Write}
static LOCAL_READING:AtomicBool=AtomicBool::new(false);
static LOCAL_VOLUME:Mutex<Option<VolumeRequest>>=Mutex::new(None);
fn local_worker(link:&crate::jobs::Link)->&'static Sender<LocalJob> {
    static TX:OnceLock<Sender<LocalJob>>=OnceLock::new();
    TX.get_or_init(||{
        let(tx,rx)=channel();let link=link.clone();
        util::thread("spotify local session volume",move||{
            let mut mixer=SpotifySessionMixer::default(); let mut last=None;
            for job in rx {
                let epoch=local_epoch();
                if epoch!=last {mixer.clear();last=epoch;}
                if matches!(job,LocalJob::Probe){LOCAL_READING.store(false,SeqCst);}
                if matches!(job,LocalJob::Write) {
                    let req=LOCAL_VOLUME.lock().unwrap().take();
                    if let Some((id,source,percent))=req {
                        let result=match &source{
                            Source::Windows{epoch:expected,ticket} if epoch==Some(*expected) && accepts(&source)=>{
                                mixer.set(*ticket,percent,||accepts(&source)).map(|r|r.percent).map_err(|e|tr(match e{
                                    SpotifySessionError::Unavailable=>"Local Spotify audio session changed or is unavailable.",
                                    SpotifySessionError::Rejected=>"Windows rejected app volume adjustment.",
                                    SpotifySessionError::Readback=>"Windows accepted app volume but readback failed.",
                                }).into())
                            }
                            _=>Err(tr("Playback moved to another device. Try again.").into()),
                        };
                        link.send(crate::jobs::Msg::SpotifyVolume(id,source,percent,result));
                    }
                }
                if let Some(epoch)=epoch {
                    if local_epoch()==Some(epoch){
                        let reading=mixer.read();
                        if local_epoch()==Some(epoch){link.send(crate::jobs::Msg::SpotifyLocalVolume(epoch,reading));}
                    }
                }
            }
        });tx
    })
}
pub fn request_local(link:&crate::jobs::Link) {
    if local_epoch().is_none() || LOCAL_READING.swap(true,SeqCst){return;}
    if local_worker(link).send(LocalJob::Probe).is_err(){LOCAL_READING.store(false,SeqCst);}
}
fn request_from(link:&crate::jobs::Link,cmd:Command,expected:Option<ProviderKey>){
    if matches!(cmd,Command::Read) && READING.swap(true,SeqCst){return;}
    if worker(link).send(Some((view_epoch(),expected,cmd))).is_err(){READING.store(false,SeqCst);}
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
pub fn request_volume(link:&crate::jobs::Link,source:Source,percent:u8)->u64 {
    static NEXT:AtomicU64=AtomicU64::new(1);let id=NEXT.fetch_add(1,SeqCst);
    if source.is_windows(){
        let wake=LOCAL_VOLUME.lock().unwrap().replace((id,source,percent.min(100))).is_none();
        if wake{let _=local_worker(link).send(LocalJob::Write);}
    }else{
        let wake=VOLUME.lock().unwrap().replace((id,source,percent.min(100))).is_none();
        if wake{let _=worker(link).send(None);}
    }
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
