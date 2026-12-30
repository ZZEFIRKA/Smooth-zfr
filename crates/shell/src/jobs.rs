//! Work done away from the interface: files, network, pictures. Each job sends its result back.
use smooth_core::agents::Agent;
use smooth_core::color::Color;
use smooth_core::calendar_sync::{self, CopyKind, Ticket};
use smooth_core::date::{self, Date};
use smooth_core::feeds::{self, Town, Weather};
use smooth_core::i18n::tr;
use smooth_core::ics::{self, Event};
use smooth_core::removal::Remove;
use smooth_core::stash::{is_shot, picture_hash, store_prepared_picture, ClipboardConsent, Picture, StashKind};
use smooth_core::usage::{self, Plan};
use smooth_platform as os;
use smooth_platform::image::Pixels;
use smooth_platform::util::{data_dir, hwnd, thread, to_local};
use smooth_platform::Post;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// Everything that arrives from other threads.
pub enum Msg {
    AppRecent(smooth_core::recent_labels::Request,smooth_core::recent_labels::Read),
    DiscordLevel(u32,u64,bool),
    Discord(u64,Instant,Option<crate::discord::Voice>,Option<crate::discord::CommandNotice>),
    BookScan(u64,Result<crate::notebook::Index,()>),
    ProjectPicked(Result<Option<String>, ()>),
    PortableSettingsPicked(u64,crate::settings_file::Outcome),
    LocalCalendar(u64, crate::calendar_file::Result),
    ProjectUnavailable(crate::projects::Target),
    SpotifyLogin(crate::spotify_web::Ticket,std::result::Result<(),String>),
    SpotifyReady(crate::spotify_volume::ProviderKey,crate::spotify_web::Ticket,Option<crate::spotify::Snapshot>),
    Spotify(u64,crate::spotify::Snapshot),
    SpotifyCollection(crate::spotify::Navigation,crate::spotify::Snapshot),
    SpotifyActionDone(crate::spotify::ActionTicket,Option<String>),
    SpotifyEarly(u64,crate::spotify::Snapshot),
    SpotifyPlayer(u64,crate::spotify::Snapshot),
    SpotifyVolume(u64,u64, crate::spotify_volume::Source, u8, Option<crate::spotify_web::Ticket>,crate::spotify_volume::ProviderKey,Result<crate::spotify_web::VolumeOutcome, String>),
    Key(os::keys::Key),
    DesktopIndex((os::desktop_index::Lease,Option<os::desktop_index::Reading>)),
    ElevatedInput(u64, os::elevated_input::Event),
    Launched(u64, bool),
    Track(os::media::MediaEvent),
    Levels(u64, Instant, [f32; os::audio::BANDS]),
    Players(Vec<os::media::Player>),
    Sound(os::audio::Sound),
    Net(os::net::Net),
    RadioDevices(crate::headsetcontrol::Snapshot),
    HeadsetControlPicked(crate::headsetcontrol::Picked),
    Screens(os::power::Snapshot),
    PowerSchemes(crate::power_scope::Lease, Option<os::power::Mode>, Vec<os::power::Plan>),
    InUse(os::privacy::InUse),
    Notes(u64, os::notify::Event),
    Tray(os::tray::Event),
    Windows(os::wins::Change),
    Stats(os::stats::Stats, Option<Vec<os::stats::Process>>, Option<os::gpu::Reading>, crate::stats_scope::Scope),
    Copied(Capture),
    PictureEdit(Result<(), &'static str>),
    ImageOcr(u64, smooth_core::image_ocr::Outcome),
    /// The pointer moves with something dragged out of the stash.
    Dragged,
    /// It has been let go; `true` when somebody took it.
    Taken(bool),
    Icon(String, Option<Pixels>, Option<u64>),
    /// The id and the name of an app that is gone, or what went wrong.
    Uninstalled(String, String, Result<(), String>),
    Apps(u64, Option<(Vec<os::apps::App>,bool,bool)>),
    AppsChanged,
    /// What is pinned to the taskbar: the id and the program.
    Pins(Vec<(String, String)>, smooth_core::pins::ReadStatus, os::apps::BrowserProfiles),
    NativeStart(Option<smooth_core::pins::NativeStart>, smooth_core::pins::ReadStatus),
    Name(String, String),
    Recent(Vec<(String, String)>),
    Files(u64, String, Vec<os::files::Hit>),
    Weather(u64, Option<Weather>),
    Towns(u64, Vec<Town>),
    Events(u64, Option<Vec<(String, Option<Vec<Event>>, Option<CopyKind>)>>),
    Github(Vec<(Date, u8, u32)>),
    Limits(u64, u64, Vec<Plan>, Found),
    Release(crate::update::Answer),
    RollbackOffer(u64, Result<crate::update::RollbackOffer, String>),
    /// How much of the new version is here, 0–1.
    Fetched(f32),
    /// It is in place, or what went wrong.
    Updated(Result<(), String>),
    /// The threads of T3 Code, if they could be read.
    Agents(Option<Vec<Agent>>),
    /// A small picture of the desktop, its colour, and blurred ones for glass, by screen.
    Wallpaper(Pixels, Option<Color>, Vec<(isize, Pixels)>),
    Wallpapers(Vec<String>),
    ChosenIcon(String, String),
    ChosenAvatar(String),
    /// Colour under the pointer while picking; `true` when it was clicked.
    Picked(Option<(Color, i32, i32, bool)>),
}

/// A way back to the interface's thread, which it wakes up.
#[derive(Clone)]
pub struct Link {
    tx: Sender<Msg>,
    host: isize,
    woken: Arc<AtomicBool>,
}
impl Link {
    pub fn new(host: isize) -> (Link, Receiver<Msg>) {
        let (tx, rx) = channel();
        (Link { tx, host, woken: Default::default() }, rx)
    }
    pub fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
        // One wake-up is enough for any number of messages.
        if !self.woken.swap(true, SeqCst) {
            unsafe {
                let _ = PostMessageW(Some(hwnd(self.host)), crate::win::WAKE, WPARAM(0), LPARAM(0));
            }
        }
    }
    /// Call before reading the messages.
    pub fn awake(&self) {
        self.woken.store(false, SeqCst);
    }
    pub fn post<T: 'static>(&self, wrap: fn(T) -> Msg) -> Post<T> {
        let me = Mutex::new(self.clone());
        Arc::new(move |v| me.lock().unwrap().send(wrap(v)))
    }
}

/// One read-only worker; the UI authorizes a single exact visible pane.
/// Repeated openings coalesce to the latest request, never queue setters.
pub(crate) struct PowerReader {
    mailbox: Arc<crate::power_scope::Mailbox>,
    wake: std::sync::mpsc::SyncSender<()>,
}
impl PowerReader {
    pub fn new(link: &Link) -> Self {
        let mailbox=Arc::new(crate::power_scope::Mailbox::default());
        let pending=mailbox.clone();
        let (wake,rx)=std::sync::mpsc::sync_channel::<()>(1);
        let link=link.clone();
        thread("power-schemes",move || while rx.recv().is_ok() {
            let Some(lease)=pending.take() else {continue;};
            let live=||pending.current(lease);
            if !live(){continue;}
            let Some(mode)=os::power::mode_while(&live) else {continue;};
            if !live(){continue;}
            let Some(plans)=os::power::plans_while(&live) else {continue;};
            if live(){link.send(Msg::PowerSchemes(lease,mode,plans));}
        });
        Self{mailbox,wake}
    }
    pub fn request(&self, lease: Option<crate::power_scope::Lease>) {
        self.mailbox.replace(lease);
        if lease.is_some(){let _=self.wake.try_send(());}
    }
}
impl Drop for PowerReader {
    fn drop(&mut self){self.mailbox.replace(None);}
}

/// Loads pictures. Windows takes some 35 ms for one icon of a store app, hence several threads.
pub struct Loader {
    tx: Sender<(String, Option<u64>)>,
    notification_lease: Arc<AtomicU64>,
}
impl Loader {
    pub fn new(link: &Link) -> Loader {
        let (tx, rx) = channel::<(String, Option<u64>)>();
        let rx = Arc::new(Mutex::new(rx));
        let notification_lease = Arc::new(AtomicU64::new(0));
        for _ in 0..4 {
            let (rx, link, current) = (rx.clone(), link.clone(), notification_lease.clone());
            thread("pictures", move || loop {
                let Ok((key, lease)) = rx.lock().unwrap().recv() else { return };
                // Stale face requests must not read a private notification file
                // after its grant is gone; drop an already-started result too.
                if lease.is_some_and(|n| current.load(SeqCst) != n) { continue; }
                let p = crate::icons::load(&key);
                if lease.is_some_and(|n| current.load(SeqCst) != n) { continue; }
                link.send(Msg::Icon(key, p, lease));
            });
        }
        Loader { tx, notification_lease }
    }
    pub fn set_notification_lease(&self, lease: Option<u64>) {
        self.notification_lease.store(lease.unwrap_or(0), SeqCst);
    }
    pub fn load(&self, key: String) {
        let lease = if key.starts_with(crate::icons::FACE) {
            let n = self.notification_lease.load(SeqCst);
            if n == 0 { return; }
            Some(n)
        } else { None };
        let _ = self.tx.send((key, lease));
    }
}

pub struct Copied {
    pub kind: StashKind,
    pub picture: Option<Picture>,
    /// A small version of a screenshot, to show at once.
    pub small: Option<Pixels>,
}

/// A worker result contains only memory, never a permanent clipboard file.
pub struct Capture {
    generation: u64,
    content: Captured,
}
enum Captured {
    Plain(StashKind),
    Picture(PreparedPicture),
}
struct PreparedPicture {
    hash: u64,
    name: String,
    png: Vec<u8>,
    picture: Picture,
    small: Option<Pixels>,
}
pub struct ClipboardWorker {
    tx: Sender<u64>,
    consent: Arc<ClipboardConsent>,
}
impl ClipboardWorker {
    pub fn request(&self) {
        if let Some(g) = self.consent.generation() { let _ = self.tx.send(g); }
    }
    pub fn set_enabled(&self, enabled: bool) { self.consent.set_enabled(enabled); }
    /// This is called on the same UI thread that owns set_enabled and the
    /// remember setting, so consent cannot change during the accepted write.
    pub fn accept(&self, captured: Capture) -> Option<Copied> {
        self.consent.commit(captured.generation, || match captured.content {
            Captured::Plain(kind) => Some(Copied { kind, picture: None, small: None }),
            Captured::Picture(p) => p.store(),
        }).flatten()
    }
}
/// Reads and encodes what was copied away from the interface. A disabled or
/// replaced consent generation cancels queued/in-flight work. No file is made
/// until the UI has accepted the final, still-current generation.
pub fn clips(link: &Link, enabled: bool) -> ClipboardWorker {
    let (tx, rx) = channel::<u64>();
    let link = link.clone();
    let consent = Arc::new(ClipboardConsent::new(enabled));
    let gate = consent.clone();
    thread("clipboard", move || {
        while let Ok(mut generation) = rx.recv() {
            // Of several in a row only the last is still there.
            while let Ok(g) = rx.try_recv() { generation = g; }
            if !gate.accepts(generation) || os::clipboard::owner() == link.host { continue; }
            // The program may be gone once its picture has been read.
            let from = os::clipboard::owner_program().unwrap_or_default();
            if !gate.accepts(generation) { continue; }
            let copied = os::clipboard::read_if(0, &|| gate.accepts(generation));
            if !gate.accepts(generation) { continue; }
            let content = copied.and_then(|c| match c {
                os::clipboard::Clip::Text(t) if t.trim().starts_with("https://calendar.google.com/calendar/ical/") && t.contains("/private-") => None,
                os::clipboard::Clip::Text(t) => Some(Captured::Plain(StashKind::Text(t))),
                os::clipboard::Clip::Files(f) => Some(Captured::Plain(StashKind::Files(f))),
                os::clipboard::Clip::Image(p) => prepare_picture(&p, None, &from).map(Captured::Picture),
                os::clipboard::Clip::Png(b) if b.len() <= MAX_PREPARED_PNG => prepare_picture(&os::image::decode_bounded(&b, os::clipboard::MAX_PIXELS).ok()?, Some(b), &from).map(Captured::Picture),
                os::clipboard::Clip::Png(_) => None,
            });
            if let Some(content) = content.filter(|_| gate.accepts(generation)) {
                link.send(Msg::Copied(Capture { generation, content }));
            }
        }
    });
    ClipboardWorker { tx, consent }
}
/// The editor works on a copy; the clipboard stash remains content-addressed and immutable.
pub fn image_ocr(link:&Link,target:smooth_core::image_ocr::Target,ticket:smooth_core::image_ocr::Ticket){
    let id=ticket.id();let done=link.clone();
    let start=std::thread::Builder::new().name("selected image OCR".into()).stack_size(1024*1024).spawn(move||{
        let result=std::panic::catch_unwind(||{
            use windows::Win32::System::Com::{CoInitializeEx,COINIT_MULTITHREADED};
            if !ticket.current()||unsafe{CoInitializeEx(None,COINIT_MULTITHREADED)}.is_err(){
                return smooth_core::image_ocr::Outcome::Unavailable;
            }
            struct Com;impl Drop for Com{fn drop(&mut self){unsafe{windows::Win32::System::Com::CoUninitialize();}}}
            let _com=Com;
            os::ocr::recognize(&data_dir().join("stash"),&target,||ticket.current())
        }).unwrap_or(smooth_core::image_ocr::Outcome::Unavailable);
        done.send(Msg::ImageOcr(id,result));
    });
    if start.is_err(){link.send(Msg::ImageOcr(id,smooth_core::image_ocr::Outcome::Unavailable));}
}

pub fn edit_picture(link: &Link, source: String) {
    let link = link.clone();
    thread("picture editor", move || {
        let edit = || {
            let source = std::path::Path::new(&source);
            if !source.is_file() {
                return Err("The picture was moved or deleted.");
            }
            let folder = os::apps::pictures().map_err(|_| "Smooth could not open the Pictures folder.")?.join("Smooth edits");
            let path = smooth_core::stash::edit_copy(source, &folder, os::util::local_now()).map_err(|_| "Smooth could not create an editing copy.")?;
            if os::apps::draw_on(&path) {
                Ok(())
            } else {
                let _ = std::fs::remove_file(path);
                Err("No picture editor opened. Install Paint or set an Edit app for pictures.")
            }
        };
        link.send(Msg::PictureEdit(edit()));
    });
}

/// The longer side of a picture that is looked at closely.
pub const BIG: u32 = 720;
const MAX_PREPARED_PNG: usize = os::clipboard::MAX_PNG_BYTES;
/// Prepare a picture in memory. Encoding and thumbnail generation stay on the
/// worker, while the bounded write (once consent is confirmed) is UI-owned.
fn prepare_picture(p: &Pixels, png: Option<Vec<u8>>, from: &str) -> Option<PreparedPicture> {
    if p.w == 0 || p.h == 0 || u64::from(p.w) * u64::from(p.h) > os::clipboard::MAX_PIXELS { return None; }
    let shot = is_shot(from, os::keys::since_snip());
    let hash = picture_hash(p.w, p.h, &p.bgra)?;
    let png = match png { Some(b) => b, None => os::image::png_bytes(p, MAX_PREPARED_PNG).ok()? };
    if png.len() > MAX_PREPARED_PNG { return None; }
    let what = if shot { tr("Screenshot") } else { tr("Picture") };
    let name = format!("{what} {}.png", date::stamp(os::util::local_now()));
    let k = (BIG as f32 / p.w.max(p.h) as f32).min(1.0);
    Some(PreparedPicture {
        hash, name,
        picture: Picture { w: p.w, h: p.h, bytes: png.len() as u64, shot },
        png,
        small: shot.then(|| p.shrink((p.w as f32 * k) as u32, (p.h as f32 * k) as u32)),
    })
}
impl PreparedPicture {
    fn store(self) -> Option<Copied> {
        let path = store_prepared_picture(&data_dir().join("stash"), self.hash, &self.name, &self.png).ok()?;
        let mut picture = self.picture;
        picture.bytes = path.metadata().map_or(picture.bytes, |m| m.len());
        Some(Copied { kind: StashKind::Image(path.to_string_lossy().into_owned()), picture: Some(picture), small: self.small })
    }
}

pub enum StatsRequest {
    Sample(crate::stats_scope::Scope),
    Visibility(crate::stats_scope::Scope),
}

/// Measure only when asked. Visibility commands release old provider queries
/// and process timing epochs even when the last visible stats timer stops.
pub fn stats(link: &Link, gpu_lease: Arc<AtomicU64>) -> Sender<StatsRequest> {
    let (tx, rx) = channel();
    let link = link.clone();
    thread("stats", move || {
        let mut s = os::stats::Sampler::default();
        let mut cards = os::gpu::Cards::default();
        // This is a local boot/process binding, not a provider handle.
        // Keep it when a visible lease closes so a same-model replacement
        // cannot silently take over after hiding/reopening the widget.
        let mut fixed=smooth_core::gpu::FixedChoice::default();
        let mut current = crate::stats_scope::Scope::default();
        while let Ok(first) = rx.recv() {
            let mut selected = false;
            for request in std::iter::once(first).chain(rx.try_iter()) {
                match request {
                    StatsRequest::Sample(scope) if scope == current => selected = true,
                    StatsRequest::Sample(_) => {},
                    StatsRequest::Visibility(scope) if scope != current => {
                        if current.activity != scope.activity || current.capacity != scope.capacity { s.clear_disk_activity(); }
                        if current.top != scope.top { s.clear_top(); }
                        if current.gpu != scope.gpu {
                            cards=Default::default();
                            if let Some((_,demand))=scope.gpu{fixed.mode(demand.selected,demand.explicit.map(smooth_core::gpu_metrics::AdapterId::raw));}
                        }
                        current = scope;
                        // The timer for the new surface has its own request.
                        selected = false;
                    }
                    StatsRequest::Visibility(_) => {},
                }
            }
            if !selected { continue; }
            let now = s.sample_for(current.capacity.is_some(), current.activity.is_some());
            let graphics = current.gpu.and_then(|(lease, demand)| {
                let live = || lease!=0&&gpu_lease.load(std::sync::atomic::Ordering::Acquire) == lease;
                if !live(){cards=Default::default();return None;}
                let mut candidate=fixed.clone();
                let reading=cards.sample(lease,demand,&mut candidate,&live);
                if !live(){return None;}
                fixed=candidate;
                Some(reading)
            });
            link.send(Msg::Stats(now, current.top.map(|(_, memory)| s.top(6, memory)), graphics, current));
        }
    });
    tx
}

pub fn refresh_pin_snapshot(link: &Link) {
    let link = link.clone();
    thread("Windows taskbar pins", move || {
        let (pins, status, profiles) = os::apps::taskbar_snapshot_with_browser_profiles();
        link.send(Msg::Pins(pins, status, profiles));
    });
}
/// A slow Taskband COM read must not stall fresh Start pins.
pub fn refresh_start_snapshot(link: &Link) {
    let link = link.clone();
    thread("Windows Start pins", move || {
        let (snapshot, status) = os::apps::start_pin_snapshot();
        link.send(Msg::NativeStart(snapshot, status));
    });
}

pub fn apps(link:&Link,generation:u64){
    let link=link.clone();
    thread("apps",move||{
        // A failed native enumeration is not a successful Steam-only
        // refresh. Do not hand a partial failure to pin/history repairs.
        let Ok(os::apps::AppCatalog{apps:mut v,complete:native_complete})=os::apps::installed_catalog() else{
            link.send(Msg::Apps(generation,None));return;
        };
        let steam=os::apps::steam_catalog();
        // Preserve all native shortcuts including same-name launchers.
        smooth_core::tasks::add_steam_catalog(&mut v,steam.apps,|a|a.id.as_str());
        v.sort_by_key(|a|a.name.chars().flat_map(|c|smooth_core::search::fold(c).to_lowercase()).collect::<String>());
        for app in &mut v{app.installed_at=os::apps::install_time(app);}
        link.send(Msg::Apps(generation,Some((v,native_complete,steam.complete))));
    });
}
/// Remove an app, and tell when it is gone. An uninstaller asks questions and starts others to do the
/// work, so what counts is the list of Windows. After ten minutes nobody waits any more.
pub fn uninstall(link: &Link, a: os::apps::App) {
    let link = link.clone();
    thread("uninstall", move || {
        let there = || match &a.remove {
            Remove::Entry(e) => os::apps::listed(e),
            Remove::Steam(_) => {
                let steam=os::apps::steam_catalog();
                // Unavailable libraries do not prove a game was removed.
                !steam.complete||steam.apps.iter().any(|g|g.id==a.id)
            }
            _ => false,
        };
        let done = match os::apps::uninstall(&a.remove) {
            Ok(false) => return,
            Ok(true) => {
                let mut turns = 0;
                while there() {
                    turns += 1;
                    if turns > 300 {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
                Ok(())
            }
            Err(e) => Err(e),
        };
        link.send(Msg::Uninstalled(a.id, a.name, done));
    });
}
pub fn describe(link: &Link, exe: String) {
    let link = link.clone();
    thread("name", move || {
        let name = os::wins::describe(&exe);
        link.send(Msg::Name(exe, name));
    });
}
pub fn recent(link: &Link) {
    let link = link.clone();
    thread("recent", move || link.send(Msg::Recent(os::apps::recent(6))));
}
pub fn wallpapers(link: &Link) {
    let link = link.clone();
    thread("wallpapers", move || link.send(Msg::Wallpapers(os::wallpaper::choices(60))));
}

static QUERY: AtomicU64 = AtomicU64::new(0);
pub fn invalidate_files() {
    QUERY.fetch_add(1, SeqCst);
}

pub fn files(link: &Link, query: String) -> u64 {
    let link = link.clone();
    let turn = QUERY.fetch_add(1, SeqCst).wrapping_add(1);
    thread("files", move || {
        const MAX: usize = 8;
        let current = || QUERY.load(SeqCst) == turn;
        if !current() { return; }
        let mut hits = os::files::search(&query, MAX as u32).unwrap_or_default();
        if !current() { return; }
        link.send(Msg::Files(turn, query.clone(), hits.clone()));
        if hits.len() < MAX {
            let more = os::files::elsewhere(&query, MAX - hits.len(), &hits, current);
            if !more.is_empty() && current() {
                hits.extend(more);
                link.send(Msg::Files(turn, query, hits));
            }
        }
    });
    turn
}

pub fn weather(link: &Link, ticket: Ticket, t: &Town) {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.3}&longitude={:.3}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day&hourly=temperature_2m,weather_code,precipitation_probability&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,uv_index_max,sunrise,sunset&timezone=auto&forecast_days=7",
        t.lat, t.lon
    );
    let id = ticket.id();
    let done = link.clone();
    let started = std::thread::Builder::new().name("weather".into()).stack_size(512 * 1024).spawn(move || {
        let found = std::panic::catch_unwind(|| {
            if !ticket.current() { return None; }
            let json = os::web::get(&url).ok()?;
            if !ticket.current() { return None; }
            feeds::weather(&json)
        }).ok().flatten();
        done.send(Msg::Weather(id, found));
    });
    // Finish the exact ticket even when the worker could not start.
    if started.is_err() { link.send(Msg::Weather(id, None)); }
}
pub fn towns(link: &Link, id: u64, name: &str) {
    let lang = smooth_core::i18n::language_code();
    let url = format!("https://geocoding-api.open-meteo.com/v1/search?count=6&language={lang}&name={}", smooth_core::search::encode(name));
    let link = link.clone();
    thread("towns", move || link.send(Msg::Towns(id, os::web::get(&url).map(|j| feeds::towns(&j)).unwrap_or_default())));
}
/// A complete calendar or its last complete copy. At most one worker per
/// app; an invalidated request stops at the next network/parse boundary.
pub fn calendars(link: &Link, ticket: Ticket, urls: Vec<String>) {
    let failed = link.clone();
    let id = ticket.id();
    let link = link.clone();
    let started = std::thread::Builder::new().name("calendars".into()).stack_size(512 * 1024).spawn(move || {
        let work = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            use std::io::Read;
            let today = Date::of(os::util::local_now());
            let dir = data_dir().join("calendars");
            let _ = std::fs::create_dir_all(&dir);
            let mut results = vec![];
            let link_guard=smooth_core::calendar_links::FeedGuard::new(urls.iter().map(String::as_str));
            for u in calendar_sync::unique_urls(&urls) {
                if !ticket.current() { return None; }
                // Keep existing hidden-event identities, but never use that
                // legacy FNV hash as ownership evidence for private disk data.
                let source = hash(u);
                let copy = calendar_sync::cache_filename(u, os::util::sha256).map(|name| dir.join(name));
                let fresh = os::web::get(u).ok();
                if !ticket.current() { return None; }
                // Validate and fully expand before a cache write. A closed
                // but resource-exhausting feed is not an empty calendar.
                let selected = calendar_sync::choose_parsed(fresh.as_deref(), || {
                    if !ticket.current() { return None; }
                    std::fs::File::open(copy.as_ref()?).ok().and_then(|file| {
                        let mut text = String::new();
                        file.take(calendar_sync::MAX_BYTES as u64 + 1).read_to_string(&mut text).ok()?;
                        (text.len() <= calendar_sync::MAX_BYTES).then_some(text)
                    })
                }, |text| ics::subscription_checked(text, source, today.add(-60), today.add(370), &to_local));
                if !ticket.current() { return None; }
                let Some((mut events,kind)) = selected else {
                    results.push((u.to_owned(), None,None));
                    continue;
                };
                if kind == CopyKind::Fresh {
                    if let (Some(file),Some(text)) = (&copy,&fresh) { let _ = smooth_core::store::write_atomic(file, text.as_bytes()); }
                }
                smooth_core::calendar_links::bind_source(&mut events,u,&link_guard,os::util::sha256);
                results.push((u.to_owned(), Some(events),Some(kind)));
            }
            ticket.current().then_some(results)
        })).ok().flatten();
        link.send(Msg::Events(id, work));
    });
    if started.is_err() { failed.send(Msg::Events(id, None)); }
}
#[test]
fn calendar_disk_key_uses_real_sha256_of_exact_synthetic_url() {
    let a="https://example.invalid/synthetic-a.ics?x=1";
    let b="https://example.invalid/synthetic-a.ics?x=2";
    let ka=calendar_sync::cache_filename(a,os::util::sha256).unwrap();
    let kb=calendar_sync::cache_filename(b,os::util::sha256).unwrap();
    assert_eq!(ka,"v2-ed20a49b4d1ede1eb051a25baa04a4ae57752888efb2b33bd48e36f9680c064c.ics");
    assert_eq!(kb,"v2-47a16253e2c0ef14995716efbf3af59ca23f7428ffd0d37d2da2b0e72ae9092b.ics");
    assert_ne!(ka,kb);
    assert_ne!(ka,format!("{:016x}.ics",hash(a)));
}
fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}
pub fn github(link: &Link, user: &str) {
    if user.is_empty() || !user.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return;
    }
    let url = format!("https://github.com/users/{user}/contributions");
    let link = link.clone();
    thread("github", move || {
        if let Ok(t) = os::web::get(&url) {
            link.send(Msg::Github(feeds::contributions(&t)));
        }
    });
}

/// Where the status line command leaves what Claude Code told it.
pub fn claude_file() -> PathBuf {
    data_dir().join("claude.json")
}
fn age(p: &std::path::Path) -> Option<i64> {
    Some(p.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)
}
/// What the search for limits came upon.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// Accounts T3 Code knows; `None` when it is not on this PC.
    pub t3: Option<usize>,
    /// Accounts in each source of one's own.
    pub own: Vec<usize>,
}

/// Where T3 Code keeps the state of its providers, one file for each.
fn t3_files() -> Option<Vec<PathBuf>> {
    let dir = std::fs::read_dir(os::agents::root()?.join("caches")).ok()?;
    let mut v: Vec<_> = dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    v.sort();
    Some(v)
}
pub fn agents(link: &Link) {
    let link = link.clone();
    thread("agents", move || {
        let rows = os::agents::root().and_then(|r| os::agents::read(&r));
        link.send(Msg::Agents(rows.map(|r| smooth_core::agents::agents(&r))));
    });
}
/// A current consent generation for the existing owned Claude status-line
/// file, independent of explicitly configured T3/other sources. Off/on may
/// never authorize an earlier queued worker or its reading.
#[derive(Clone)]
pub(crate) struct ClaudeAccess(Arc<AtomicU64>);
impl ClaudeAccess {
    pub fn new(enabled: bool) -> Self { Self(Arc::new(AtomicU64::new(enabled as u64))) }
    pub fn set_enabled(&self, enabled: bool) -> bool {
        let bit=enabled as u64;
        self.0.fetch_update(SeqCst,SeqCst,|old| ((old&1)!=bit).then_some((old.wrapping_add(2)&!1)|bit)).is_ok()
    }
    pub fn ticket(&self) -> u64 { self.0.load(SeqCst) }
    pub fn current(&self, ticket: u64) -> bool { self.ticket() == ticket }
    pub fn enabled(&self) -> bool { self.ticket()&1!=0 }
    fn allows(&self, ticket: u64) -> bool { ticket&1!=0 && self.current(ticket) }
    fn read<T>(&self, ticket: u64, read: impl FnOnce()->Option<T>) -> Option<T> {
        if !self.allows(ticket) { return None; }
        let value=read()?;
        self.allows(ticket).then_some(value)
    }
}
/// A plain, absolute local DOS path only. No UNC/device/ADS, parent or
/// trailing-dot/space aliases. The normalized handle name must agree exactly.
fn claude_local_name(path: &std::path::Path) -> Option<String> {
    use std::path::{Component, Prefix};
    let mut parts=path.components();
    let drive=match parts.next()? {
        Component::Prefix(p)=>match p.kind(){Prefix::Disk(d)|Prefix::VerbatimDisk(d)=>d,_=>return None},
        _=>return None,
    };
    if parts.next()!=Some(Component::RootDir) {return None;}
    let mut name=format!("{}:\\",drive as char);
    for component in parts {
        let Component::Normal(part)=component else{return None};
        let part=part.to_str()?;
        if part.is_empty() || part.ends_with(['.',' ']) || part.contains([':','\\','/']) {return None;}
        if !name.ends_with('\\'){name.push('\\');}
        name.push_str(part);
    }
    Some(name)
}
fn claude_plain_profile(path: &std::path::Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT};
    use windows::core::PCWSTR;
    let Some(name)=claude_local_name(path) else{return false};
    let drive=[name.as_bytes()[0] as u16,b':' as u16,b'\\' as u16,0];
    if unsafe{GetDriveTypeW(PCWSTR(drive.as_ptr()))}!=3{return false;} // fixed local disk only
    // Top-down: reject a redirected ancestor before querying its child.
    let ancestors:Vec<_>=path.ancestors().filter(|p|p.is_absolute()).collect();
    ancestors.iter().rev().all(|&part|std::fs::symlink_metadata(part).is_ok_and(|m|
        m.is_dir()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT.0==0))
}
#[derive(PartialEq,Eq)]
struct ClaudeObject {volume:u64,id:[u8;16],name:String}
fn claude_object(file: &std::fs::File, directory: bool) -> Option<ClaudeObject> {
    use std::os::windows::{fs::MetadataExt,io::AsRawHandle};
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{self, BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO, FileIdInfo, FILE_ATTRIBUTE_REPARSE_POINT};
    let meta=file.metadata().ok()?;
    if (if directory{!meta.is_dir()}else{!meta.is_file()}) || meta.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT.0!=0 {return None;}
    let handle=HANDLE(file.as_raw_handle() as _);
    let mut id=FILE_ID_INFO::default();
    let mut legacy=BY_HANDLE_FILE_INFORMATION::default();
    let mut name=vec![0u16;32768];
    let n=unsafe {
        FileSystem::GetFileInformationByHandleEx(handle,FileIdInfo,(&mut id as *mut FILE_ID_INFO).cast(),std::mem::size_of::<FILE_ID_INFO>() as u32).ok()?;
        FileSystem::GetFileInformationByHandle(handle,&mut legacy).ok()?;
        FileSystem::GetFinalPathNameByHandleW(handle,&mut name,Default::default()) as usize
    };
    if id.FileId.Identifier==[0;16] || (!directory&&legacy.nNumberOfLinks!=1) || n==0 || n>=name.len() {return None;}
    let name=PathBuf::from(std::ffi::OsString::from_wide(&name[..n]));
    Some(ClaudeObject{volume:id.VolumeSerialNumber,id:id.FileId.Identifier,name:claude_local_name(&name)?})
}
fn claude_dir(path: &std::path::Path) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,FILE_SHARE_WRITE};
    std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0|FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0|FILE_FLAG_OPEN_REPARSE_POINT.0).open(path).ok()
}
const CLAUDE_MAX:usize=1024*1024;
fn claude_read_bytes(access:&ClaudeAccess,ticket:u64,reader:&mut impl std::io::Read,expected:usize)->Option<Vec<u8>> {
    if expected>CLAUDE_MAX || !access.allows(ticket){return None;}
    let mut bytes=Vec::with_capacity(expected);
    let mut chunk=[0u8;8192];
    loop {
        if !access.allows(ticket){return None;}
        let remaining=expected.checked_sub(bytes.len())?;
        let limit=chunk.len().min(remaining.saturating_add(1));
        let n=reader.read(&mut chunk[..limit]).ok()?;
        if !access.allows(ticket){return None;}
        if n==0{break;}
        if n>chunk.len() || bytes.len().checked_add(n)?>expected {return None;}
        bytes.extend_from_slice(&chunk[..n]);
    }
    (bytes.len()==expected&&access.allows(ticket)).then_some(bytes)
}
/// Bounded, plain-directory enumeration. An incomplete list is not proof
/// that a particular history is the sole candidate. No file contents read here.
fn usage_entries(access:&ClaudeAccess,ticket:u64,path:&std::path::Path,max:usize)->Option<Vec<PathBuf>>{
    if !access.allows(ticket)||!claude_plain_profile(path)||!access.allows(ticket){return None;}
    let dir=claude_dir(path)?;
    let proof=claude_object(&dir,true)?;
    let expected=claude_local_name(path)?;
    let current=||access.allows(ticket)&&claude_plain_profile(path)
        &&proof.name.eq_ignore_ascii_case(&expected)&&claude_object(&dir,true).as_ref()==Some(&proof)
        &&claude_dir(path).and_then(|d|claude_object(&d,true)).as_ref()==Some(&proof);
    if !current(){return None;}
    let mut list=std::fs::read_dir(path).ok()?;
    let mut out=vec![];
    loop{
        if !access.allows(ticket){return None;}
        let Some(entry)=list.next() else{break;};
        let entry=entry.ok()?;
        if out.len()>=max||!access.allows(ticket){return None;}
        out.push(entry.path());
    }
    current().then_some(out)
}
fn optional_plain_dir(access:&ClaudeAccess,ticket:u64,path:&std::path::Path)->Option<bool>{
    if !access.allows(ticket){return None;}
    let parent=path.parent()?;
    if !claude_plain_profile(parent)||!access.allows(ticket){return None;}
    match std::fs::symlink_metadata(path){
        Ok(_)=>Some(claude_plain_profile(path)&&access.allows(ticket)).filter(|&v|v),
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Some(false),
        Err(_)=>None,
    }
}
/// An optional Desktop history remains its own source. Never choose between
/// unproved accounts/files. File candidate discovery is metadata-only.
fn desktop_plan(access:&ClaudeAccess,ticket:u64)->Option<Plan>{
    if !access.allows(ticket){return None;}
    let mut dirs=Vec::new();
    if let Some(p)=std::env::var_os("APPDATA"){
        let p=PathBuf::from(p).join("Claude");
        if optional_plain_dir(access,ticket,&p)?{dirs.push(p);}
    }
    if let Some(p)=std::env::var_os("LOCALAPPDATA"){
        let root=PathBuf::from(p).join("Claude-Data");
        if optional_plain_dir(access,ticket,&root)?{
            for p in usage_entries(access,ticket,&root,32)?{
                if !access.allows(ticket){return None;}
                // Non-directory entries cannot be profile directories.
                let meta=std::fs::symlink_metadata(&p).ok()?;
                if meta.is_dir(){if !claude_plain_profile(&p){return None;}dirs.push(p);}
            }
        }
    }
    let mut selected=None;
    for dir in dirs{
        if !access.allows(ticket)||!claude_plain_profile(&dir)||!access.allows(ticket){return None;}
        let p=dir.join("plan-usage-history.json");
        match std::fs::symlink_metadata(&p){
            Ok(m)=>{
                use std::os::windows::fs::MetadataExt;
                use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                if !m.is_file()||m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT.0!=0
                    ||m.len()>CLAUDE_MAX as u64||selected.is_some(){return None;}
                selected=Some(p);
            }
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{},
            Err(_)=>return None,
        }
    }
    if !access.allows(ticket){return None;}
    read_plan(access,ticket,selected?,true)
}
/// Read one exact local file under current consent. Bound allocation, refuse
/// redirected ancestry/final links, and verify directory and child identity.
fn read_plan(access: &ClaudeAccess, ticket: u64, path:PathBuf, desktop:bool) -> Option<Plan> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ};
    access.read(ticket,|| {

        let root=path.parent()?;
        let expected_dir=claude_local_name(root)?;
        let expected_file=claude_local_name(&path)?;
        if !access.allows(ticket) || !claude_plain_profile(root) {return None;}
        let dir=claude_dir(root)?;
        let proof=claude_object(&dir,true)?;
        if !proof.name.eq_ignore_ascii_case(&expected_dir) {return None;}
        let current_dir=|| {
            claude_plain_profile(root)&&claude_object(&dir,true).as_ref()==Some(&proof)
                &&claude_dir(root).and_then(|d|claude_object(&d,true)).as_ref()==Some(&proof)
        };
        if !access.allows(ticket) || !current_dir() || !access.allows(ticket){return None;}
        let mut f=std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(&path).ok()?;
        let child=claude_object(&f,false)?;
        if child.volume!=proof.volume || !child.name.eq_ignore_ascii_case(&expected_file)
            || !current_dir() || !access.allows(ticket) {return None;}
        let before=f.metadata().ok()?;
        if before.len()>CLAUDE_MAX as u64 {return None;}
        let stamp=before.modified().ok()?;
        let seen=stamp.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs().try_into().ok()?;
        let bytes=claude_read_bytes(access,ticket,&mut f,before.len() as usize)?;
        let after=f.metadata().ok()?;
        if !access.allows(ticket) || after.len()!=before.len() || bytes.len() as u64!=before.len()
            || after.modified().ok()?!=stamp || claude_object(&f,false).as_ref()!=Some(&child) || !current_dir() || !access.allows(ticket) {return None;}
        let json=std::str::from_utf8(&bytes).ok()?;
        if desktop {usage::claude_app(json,os::util::now())} else {usage::claude(json,seen)}
    })
}
#[cfg(test)]
#[test]
fn claude_profile_path_is_exact_plain_dos_only() {
    use std::path::Path;
    assert_eq!(claude_local_name(Path::new(r"C:\Private\Smooth-zfr\claude.json")).as_deref(),Some(r"C:\Private\Smooth-zfr\claude.json"));
    assert_eq!(claude_local_name(Path::new(r"\\?\C:\Private\Smooth-zfr\claude.json")).as_deref(),Some(r"C:\Private\Smooth-zfr\claude.json"));
    for path in [r"C:\Private\..\claude.json",r"C:\Private\Smooth-zfr.\claude.json",r"C:\Private\claude.json:secret",r"\\server\share\claude.json",r"C:claude.json",r"claude.json"] {
        assert_eq!(claude_local_name(Path::new(path)),None,"{path}");
    }
}
#[cfg(test)]
#[test]
fn claude_chunk_read_stops_immediately_when_consent_is_revoked() {
    use std::io::{self,Read,Cursor};
    struct Revokes<'a>{access:&'a ClaudeAccess,calls:usize}
    impl Read for Revokes<'_>{fn read(&mut self,buf:&mut[u8])->io::Result<usize>{
        self.calls+=1;buf[0]=7;self.access.set_enabled(false);Ok(1)
    }}
    let a=ClaudeAccess::new(true);let t=a.ticket();
    let mut r=Revokes{access:&a,calls:0};
    assert!(claude_read_bytes(&a,t,&mut r,4).is_none());assert_eq!(r.calls,1);
    assert!(claude_read_bytes(&a,t,&mut r,4).is_none());assert_eq!(r.calls,1);
    assert!(a.set_enabled(true));let t=a.ticket();
    assert_eq!(claude_read_bytes(&a,t,&mut Cursor::new(b"abc"),3).as_deref(),Some(&b"abc"[..]));
    assert!(claude_read_bytes(&a,t,&mut Cursor::new(b"abc"),2).is_none());
    assert!(claude_read_bytes(&a,t,&mut Cursor::new(b"abc"),4).is_none());
    assert!(claude_read_bytes(&a,t,&mut Cursor::new(b"abc"),CLAUDE_MAX+1).is_none());
}
#[cfg(test)]
#[test]
fn claude_read_authority_rejects_disabled_stale_and_revoked_workers() {
    use std::cell::Cell;
    let a=ClaudeAccess::new(false);
    let disabled=a.ticket();
    let calls=Cell::new(0);
    let read=|| {calls.set(calls.get()+1);Some(7)};
    assert_eq!(a.read(disabled,read),None);assert_eq!(calls.get(),0);
    assert!(a.set_enabled(true));let first=a.ticket();
    assert_ne!(first,disabled);assert_eq!(a.read(first,read),Some(7));assert_eq!(calls.get(),1);
    assert!(!a.set_enabled(true));
    assert_eq!(a.read(first,|| {a.set_enabled(false);Some(8)}),None);
    let off=a.ticket();assert!(a.current(off));assert!(!a.current(first));
    assert!(a.set_enabled(true));let second=a.ticket();assert_ne!(second,first);
    assert_eq!(a.read(first,read),None);assert_eq!(calls.get(),1);
    assert_eq!(a.read(second,read),Some(7));assert_eq!(calls.get(),2);
}
/// Reads the limits the tools left on this computer, and whatever else the settings name.
pub(crate) fn limits(link: &Link, cfg: &smooth_core::config::Ai, access: &ClaudeAccess, codex_access:&ClaudeAccess) {
    let (link, cfg, access, codex_access) = (link.clone(), cfg.clone(), access.clone(),codex_access.clone());
    let ticket=access.ticket();
    let codex_ticket=codex_access.ticket();
    thread("limits", move || {
        let mut all: Vec<Plan> = cfg.claude.then(|| read_plan(&access,ticket,claude_file(),false)).flatten().into_iter().collect();
        if cfg.claude_desktop {all.extend(desktop_plan(&access,ticket));}
        let home=if cfg.codex && codex_access.allows(codex_ticket){codex_home().filter(|p|claude_plain_profile(p))}else{None};
        // Only file metadata is needed for the cutoff. Never parse sign-in data.
        let since=home.as_ref().and_then(|p|sign_in_stamp(p));
        if let Some(home)=&home {
            all.extend(codex(&codex_access,codex_ticket,home.join("sessions"),since));
        }
        let files = t3_files();
        let mut t3: Vec<Plan> = files.iter().flatten().filter_map(|f| usage::t3(&std::fs::read_to_string(f).ok()?)).collect();
        // It reads all accounts together, so one that stayed behind was removed there.
        let newest = t3.iter().map(|p| p.seen).max().unwrap_or(0);
        t3.retain(|p| p.seen > newest - 86400);
        let mut found = Found { t3: files.map(|_| t3.len()), own: vec![] };
        if cfg.t3 {
            all.extend(t3);
        }
        for s in &cfg.sources {
            let own = match s.starts_with("https://") {
                true => usage::own(&fetched(s), s, os::util::now()),
                false => std::fs::read_to_string(s).map(|t| usage::own(&t, s, age(s.as_ref()).unwrap_or(0))).unwrap_or_default(),
            };
            found.own.push(own.len());
            all.extend(own);
        }
        all = usage::merge(all);
        // Claude and Codex first, accounts of one service together.
        let maker: Vec<String> = all.iter().map(|p| p.maker.clone()).collect();
        all.sort_by_key(|p| match p.id.as_str() {
            "claude" => 0,
            "codex" | usage::CODEX_HISTORY => 1,
            _ => 2 + maker.iter().position(|m| *m == p.maker).unwrap_or(0),
        });
        if access.current(ticket)&&codex_access.current(codex_ticket) {
            if home.as_ref().is_some_and(|p| !claude_plain_profile(p) || sign_in_stamp(p)!=since){
                all.retain(|p|p.id!=usage::CODEX_HISTORY);
            }
            link.send(Msg::Limits(ticket,codex_ticket, all, found)); }
    });
}
/// A page, asked for at most every five minutes.
fn fetched(url: &str) -> String {
    static KEPT: Mutex<Vec<(String, Instant, String)>> = Mutex::new(vec![]);
    let mut kept = KEPT.lock().unwrap();
    if let Some(k) = kept.iter().find(|k| k.0 == url && k.1.elapsed().as_secs() < 290) {
        return k.2.clone();
    }
    let text = os::web::get(url).unwrap_or_default();
    kept.retain(|k| k.0 != url);
    kept.push((url.into(), Instant::now(), text.clone()));
    text
}
const CODEX_TAIL:usize=512<<10;
fn usage_tail(access:&ClaudeAccess,ticket:u64,reader:&mut (impl std::io::Read+std::io::Seek),len:u64)->Option<Vec<u8>>{
    use std::io::SeekFrom;
    if !access.allows(ticket){return None;}
    let offset=len.saturating_sub(CODEX_TAIL as u64);
    reader.seek(SeekFrom::Start(offset)).ok()?;
    if !access.allows(ticket){return None;}
    let expected=(len-offset) as usize;
    // Exact read size plus one excess probe. No append can extend allocation.
    let bytes=claude_read_bytes(access,ticket,reader,expected)?;
    if offset==0{return Some(bytes);}
    // The first line may be a suffix of an unrelated, truncated record.
    let start=bytes.iter().position(|&b|b==b'\n')?+1;
    Some(bytes[start..].to_vec())
}
fn codex_tail(access:&ClaudeAccess,ticket:u64,path:&std::path::Path)->Option<Vec<u8>>{
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,FILE_SHARE_WRITE};
    access.read(ticket,||{
        let root=path.parent()?;
        let expected=claude_local_name(path)?;
        if !claude_plain_profile(root)||!access.allows(ticket){return None;}
        let dir=claude_dir(root)?;
        let proof=claude_object(&dir,true)?;
        let root_name=claude_local_name(root)?;
        let current_dir=||access.allows(ticket)&&claude_plain_profile(root)&&proof.name.eq_ignore_ascii_case(&root_name)
            &&claude_object(&dir,true).as_ref()==Some(&proof)
            &&claude_dir(root).and_then(|d|claude_object(&d,true)).as_ref()==Some(&proof);
        if !current_dir()||!access.allows(ticket){return None;}
        let mut file=std::fs::OpenOptions::new().read(true)
            .share_mode(FILE_SHARE_READ.0|FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path).ok()?;
        let child=claude_object(&file,false)?;
        if child.volume!=proof.volume||!child.name.eq_ignore_ascii_case(&expected)||!current_dir(){return None;}
        let before=file.metadata().ok()?;
        let stamp=before.modified().ok()?;
        let bytes=usage_tail(access,ticket,&mut file,before.len())?;
        let after=file.metadata().ok()?;
        if after.len()!=before.len()||after.modified().ok()?!=stamp||claude_object(&file,false).as_ref()!=Some(&child)
            ||!current_dir()||!access.allows(ticket){return None;}
        Some(bytes)
    })
}
fn codex_home()->Option<PathBuf>{
    std::env::var_os("CODEX_HOME").filter(|p|!p.is_empty()).map(PathBuf::from)
        .or_else(||Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join(".codex")))
}
fn sign_in_stamp(home:&std::path::Path)->Option<i64>{
    let meta=std::fs::symlink_metadata(home.join("auth.json")).ok()?;
    if !meta.is_file(){return None;}
    meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs().try_into().ok()
}
fn codex(access:&ClaudeAccess,ticket:u64,root:PathBuf,since:Option<i64>) -> Option<Plan> {
    if !access.allows(ticket){return None;}
    // Fixed-width date-directory names and plain directory identities prevent
    // unrelated entry types or redirected paths from being read as sessions.
    let newest=|p:&std::path::Path,digits:usize,max:usize|->Option<Vec<PathBuf>>{
        let mut out=vec![];
        for child in usage_entries(access,ticket,p,max)?{
            if !access.allows(ticket){return None;}
            let name=child.file_name().and_then(|n|n.to_str()).unwrap_or("");
            if name.len()==digits&&name.bytes().all(|b|b.is_ascii_digit()){
                if !claude_plain_profile(&child){return None;}
                out.push(child);
            }
        }
        out.sort();out.reverse();Some(out)
    };
    let mut days=vec![];
    for year in newest(&root,4,128)?.into_iter().take(2){
        for month in newest(&year,2,32)?.into_iter().take(2){
            days.extend(newest(&month,2,64)?.into_iter().take(4));
        }
    }
    let mut files=vec![];
    for day in days.into_iter().take(6){
        for path in usage_entries(access,ticket,&day,512)?{
            if !access.allows(ticket){return None;}
            if path.extension().is_some_and(|e|e=="jsonl"){
                use std::os::windows::fs::MetadataExt;
                use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                let Ok(meta)=std::fs::symlink_metadata(&path) else{continue};
                if !meta.is_file()||meta.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT.0!=0{continue;}
                let at=meta.modified().ok().and_then(|t|t.duration_since(std::time::UNIX_EPOCH).ok())
                    .and_then(|d|i64::try_from(d.as_secs()).ok());
                if let Some(at)=at{files.push((at,path));}
            }
        }
    }
    files.sort_by_key(|f|std::cmp::Reverse(f.0));files.truncate(12);
    let plan=usage::newest_codex(&files,since,os::util::now(),|f|codex_tail(access,ticket,f));
    if access.allows(ticket){plan}else{None}
}
#[test]
fn usage_tail_is_exact_bounded_and_stops_on_revocation(){
    use std::io::Cursor;
    let a=ClaudeAccess::new(true);let t=a.ticket();
    let mut grown=Cursor::new(b"abcd");
    assert!(usage_tail(&a,t,&mut grown,3).is_none());
    let mut short=Cursor::new(b"abc");
    assert!(usage_tail(&a,t,&mut short,4).is_none());
    let mut exact=Cursor::new(b"abc");
    assert_eq!(usage_tail(&a,t,&mut exact,3).as_deref(),Some(&b"abc"[..]));
    let mut large=vec![b'x';CODEX_TAIL+9];let n=large.len();
    large[n-5]=b'\n';large[n-4..].copy_from_slice(b"tail");
    assert_eq!(usage_tail(&a,t,&mut Cursor::new(large),n as u64).as_deref(),Some(&b"tail"[..]));
    a.set_enabled(false);
    assert!(usage_tail(&a,t,&mut Cursor::new(b"abc"),3).is_none());
}

/// `screens`: the ones that need a blurred picture, as id, x, y, width, height.
pub fn wallpaper(link: &Link, main: (i32, i32), screens: Vec<(isize, i32, i32, i32, i32)>) {
    let link = link.clone();
    thread("wallpaper", move || {
        let small = os::wallpaper::pixels(&os::wallpaper::current(main.0, main.1), 320, 180);
        let accent = smooth_core::color::accent(&small.rgba());
        let blurred = screens
            .into_iter()
            .map(|(id, x, y, w, h)| {
                let mut p = os::wallpaper::pixels(&os::wallpaper::current(x + w / 2, y + h / 2), (w / 8).max(1) as u32, (h / 8).max(1) as u32);
                p.blur(9);
                (id, p)
            })
            .collect();
        link.send(Msg::Wallpaper(small, accent, blurred));
    });
}

/// Let the user choose a picture for an app.
pub fn choose_icon(link: &Link, id: String) {
    let link = link.clone();
    thread("icon", move || {
        if let Some(p) = crate::pick::file() {
            link.send(Msg::ChosenIcon(id, p));
        }
    });
}

/// Choose a local override for the Start panel without changing the Windows account.
pub fn choose_avatar(link: &Link) {
    let link = link.clone();
    thread("avatar", move || {
        if let Some(p) = crate::pick::file() {
            link.send(Msg::ChosenAvatar(p));
        }
    });
}
