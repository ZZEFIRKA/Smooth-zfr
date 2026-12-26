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
    ProjectPicked(Result<Option<String>, ()>),
    ProjectUnavailable(crate::projects::Target),
    SpotifyLogin(crate::spotify_web::Ticket,std::result::Result<(),String>),
    Spotify(u64,crate::spotify::Snapshot),
    SpotifyLocalVolume(u64,Option<os::audio::SpotifySessionReading>),
    SpotifyVolume(u64, crate::spotify_volume::Source, u8, Result<u8, String>),
    Key(os::keys::Key),
    ElevatedInput(u64, os::elevated_input::Event),
    Launched(u64, bool),
    Track(Option<os::media::Track>),
    Levels(u64, Instant, [f32; os::audio::BANDS]),
    Players(Vec<os::media::Player>),
    Sound(os::audio::Sound),
    Net(os::net::Net),
    RadioDevices(crate::headsetcontrol::Snapshot),
    HeadsetControlPicked(crate::headsetcontrol::Picked),
    Screens(os::power::Snapshot),
    InUse(os::privacy::InUse),
    Notes(os::notify::Event),
    Tray(os::tray::Event),
    Windows(os::wins::Change),
    Stats(os::stats::Stats, Option<Vec<os::stats::Process>>),
    Copied(Capture),
    PictureEdit(Result<(), &'static str>),
    /// The pointer moves with something dragged out of the stash.
    Dragged,
    /// It has been let go; `true` when somebody took it.
    Taken(bool),
    Icon(String, Option<Pixels>, Option<u64>),
    /// The id and the name of an app that is gone, or what went wrong.
    Uninstalled(String, String, Result<(), String>),
    Apps(Vec<os::apps::App>),
    /// What is pinned to the taskbar: the id and the program.
    Pins(Vec<smooth_core::tasks::Shortcut>, smooth_core::pins::ReadStatus),
    NativeStart(Option<smooth_core::pins::NativeStart>, smooth_core::pins::ReadStatus),
    AppsChanged,
    Name(String, String),
    Recent(Vec<(String, String)>),
    Files(String, Vec<os::files::Hit>),
    Weather(Option<Weather>),
    Towns(Vec<Town>),
    Events(u64, Option<Vec<(String, Option<Vec<Event>>)>>),
    Github(Vec<(Date, u8, u32)>),
    Limits(Vec<Plan>, Found),
    Release(crate::update::Answer),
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

/// Measures the computer when asked: `Some(true)` also lists what takes the most memory, `Some(false)` processor.
pub fn stats(link: &Link) -> Sender<Option<bool>> {
    let (tx, rx) = channel::<Option<bool>>();
    let link = link.clone();
    thread("stats", move || {
        let mut s = os::stats::Sampler::default();
        while let Ok(mut top) = rx.recv() {
            while let Ok(t) = rx.try_recv() {
                top = t;
            }
            let now = s.sample();
            link.send(Msg::Stats(now, top.map(|m| s.top(6, m))));
        }
    });
    tx
}

pub fn refresh_pin_snapshot(link: &Link) {
    let link = link.clone();
    thread("Windows taskbar pins", move || {
        let (pins, status) = os::apps::taskbar_pin_snapshot();
        link.send(Msg::Pins(pins, status));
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

static APPS: AtomicU64 = AtomicU64::new(0);
pub fn apps(link: &Link) {
    let link = link.clone();
    let turn = APPS.fetch_add(1, SeqCst) + 1;
    thread("apps", move || {
        // Quick to read, so the bar does not wait for the list of apps to have its pins.

        let mut v = os::apps::installed();
        for g in os::apps::steam() {
            // Steam puts shortcuts of its own into the Start menu.
            if !v.iter().any(|a| a.name == g.name) {
                v.push(g);
            }
        }
        v.sort_by_key(|a| a.name.chars().flat_map(|c| smooth_core::search::fold(c).to_lowercase()).collect::<String>());
        // A newer scan has started in the meantime.
        if APPS.load(SeqCst) == turn {
            link.send(Msg::Apps(v));
        }
    });
}
/// Remove an app, and tell when it is gone. An uninstaller asks questions and starts others to do the
/// work, so what counts is the list of Windows. After ten minutes nobody waits any more.
pub fn uninstall(link: &Link, a: os::apps::App) {
    let link = link.clone();
    thread("uninstall", move || {
        let there = || match &a.remove {
            Remove::Entry(e) => os::apps::listed(e),
            Remove::Steam(_) => os::apps::steam().iter().any(|g| g.id == a.id),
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
pub fn files(link: &Link, query: String) {
    let link = link.clone();
    let turn = QUERY.fetch_add(1, SeqCst) + 1;
    thread("files", move || {
        const MAX: usize = 8;
        // Something else may be typed in the meantime.
        let current = || QUERY.load(SeqCst) == turn;
        let mut hits = os::files::search(&query, MAX).unwrap_or_default();
        if current() {
            link.send(Msg::Files(query.clone(), hits.clone()));
        }
        if hits.len() < MAX && current() {
            let more = os::files::elsewhere(&query, MAX - hits.len());
            if !more.is_empty() && current() {
                hits.extend(more);
                link.send(Msg::Files(query, hits));
            }
        }
    });
}

pub fn weather(link: &Link, t: &Town) {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.3}&longitude={:.3}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day&hourly=temperature_2m,weather_code,precipitation_probability&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=7",
        t.lat, t.lon
    );
    let link = link.clone();
    thread("weather", move || link.send(Msg::Weather(os::web::get(&url).ok().and_then(|j| feeds::weather(&j)))));
}
pub fn towns(link: &Link, name: &str) {
    let lang = smooth_core::i18n::language_code();
    let url = format!("https://geocoding-api.open-meteo.com/v1/search?count=6&language={lang}&name={}", smooth_core::search::encode(name));
    let link = link.clone();
    thread("towns", move || link.send(Msg::Towns(os::web::get(&url).map(|j| feeds::towns(&j)).unwrap_or_default())));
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
                let Some((events,kind)) = selected else {
                    results.push((u.to_owned(), None));
                    continue;
                };
                if kind == CopyKind::Fresh {
                    if let (Some(file),Some(text)) = (&copy,&fresh) { let _ = smooth_core::store::write_atomic(file, text.as_bytes()); }
                }
                results.push((u.to_owned(), Some(events)));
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
/// Reads the limits the tools left on this computer, and whatever else the settings name.
pub fn limits(link: &Link, cfg: &smooth_core::config::Ai) {
    let (link, cfg) = (link.clone(), cfg.clone());
    thread("limits", move || {
        let f = claude_file();
        let mut all=Vec::new();
        if cfg.claude {
            let code=std::fs::read_to_string(&f).ok().and_then(|t|usage::claude(&t,age(&f)?));
            let desktop=claude_app_file().and_then(claude_app);
            all.extend(code.into_iter().chain(desktop).max_by_key(|p|p.seen));
        }
        if cfg.codex {
            all.extend(codex());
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
            "codex" => 1,
            _ => 2 + maker.iter().position(|m| *m == p.maker).unwrap_or(0),
        });
        link.send(Msg::Limits(all, found));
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
type Dated = (std::time::SystemTime, PathBuf);
/// In the folder of the Claude app: there is one for each edition of it.
fn claude_app_file() -> Option<Dated> {
    const NAME: &str = "plan-usage-history.json";
    let dir = |v: &str| std::env::var_os(v).map(PathBuf::from);
    let editions = std::fs::read_dir(dir("LOCALAPPDATA")?.join("Claude-Data")).into_iter().flatten().flatten().map(|e| e.path());
    let files = editions.chain(dir("APPDATA").map(|d| d.join("Claude"))).map(|d| d.join(NAME));
    files.filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f))).max_by_key(|f| f.0)
}
fn claude_app(f: Dated) -> Option<Plan> {
    // It is written a few times an hour and looked at more often.
    static KEPT: std::sync::Mutex<Option<(Dated, String)>> = std::sync::Mutex::new(None);
    let mut kept = KEPT.lock().unwrap();
    if kept.as_ref().is_none_or(|k| k.0 != f) {
        let text = std::fs::read_to_string(&f.1).ok()?;
        *kept = Some((f, text));
    }
    usage::claude_app(&kept.as_ref()?.1, os::util::now())
}
fn codex() -> Option<Plan> {
    use std::io::{Read, Seek, SeekFrom};
    let root = PathBuf::from(std::env::var_os("USERPROFILE")?).join(r".codex\sessions");
    // Year, month, day: the newest folders are the last ones by name.
    let newest = |p: &PathBuf| {
        let mut v: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
        v.sort();
        v.reverse();
        v
    };
    let days = newest(&root).into_iter().take(2).flat_map(|y| newest(&y).into_iter().take(2)).flat_map(|m| newest(&m).into_iter().take(4));
    let mut files: Vec<_> = days.take(6).flat_map(|d| newest(&d)).filter_map(|f| Some((age(&f)?, f))).collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.truncate(12);
    usage::newest_codex(&files,None,|f| {
        // The limits are repeated all the time, so the end of the file is enough.
        let mut f = std::fs::File::open(f).ok()?;
        let len = f.metadata().ok()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(512 << 10))).ok()?;
        let mut b = vec![];
        f.read_to_end(&mut b).ok()?;
        Some(b)
    })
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
