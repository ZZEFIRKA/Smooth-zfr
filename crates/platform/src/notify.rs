//! Notifications that other apps show.
use crate::sqlite::Db;
use crate::Post;
use smooth_core::toast::{face, lines, link, Face};
use smooth_core::notification_access::{Access, Arrival, Dismissed, Edge, Publish, Seen};
pub use smooth_core::notification_access::NoteKey;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::cell::Cell;
use std::ffi::CStr;
use std::path::Path;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;
use windows::core::*;
use windows::UI::Notifications::Management::*;
use windows::UI::Notifications::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub aumid: String,
    pub title: String,
    pub body: String,
    /// Seconds since 1970, UTC.
    pub at: i64,
    /// Original Windows creation ticks; local synthetic notes use zero.
    pub arrival_ticks: i64,
    pub face: Option<Face>,
    /// Where a click leads, when the notification says so itself.
    pub link: Option<String>,
}
impl Note {
    pub fn key(&self) -> NoteKey { NoteKey::new(self.id, self.arrival_ticks, self.aumid.clone()) }
    fn arrival(&self) -> Arrival { Arrival { id: self.id, ticks: self.arrival_ticks } }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Windows does not let us read them.
    Denied,
    /// Everything there is, and which of it is new.
    All(Vec<Note>, Vec<NoteKey>, u64),
}
#[derive(Clone, Debug)]
pub enum Cmd {
    Look,
    Remove(NoteKey, u64),
    /// Exactly the identities displayed before the click. Never the broad
    /// ClearNotifications call, which can include a message that just arrived.
    Clear(Vec<NoteKey>, u64),
}
/// Kept only in memory across demand-driven worker restarts. On actual OS
/// access revocation no part of a previous private snapshot is retained.
pub type Dismissals = Arc<Mutex<Dismissed>>;

pub struct Worker { tx: Sender<Cmd>, live: Arc<AtomicBool> }
impl Worker {
    pub fn send(&self, command: Cmd) -> std::result::Result<(), std::sync::mpsc::SendError<Cmd>> {
        self.tx.send(command)
    }
}
impl Drop for Worker {
    fn drop(&mut self) { self.live.store(false, Ordering::SeqCst); }
}

/// Read them from the list that Windows itself keeps. The official way to the words of a notification brings
/// some builds of Windows 11 down, along with whoever asked, as soon as there are three of them. It also leaves
/// out the pictures. `None` when the list cannot be read or looks different than expected. `known` are those
/// from the last time.
fn read(ids: &[Arrival], known: &[Note], allowed: impl Fn() -> bool) -> Option<Vec<Note>> {
    const ONE: &CStr = c"SELECT n.Payload, h.PrimaryId, n.ArrivalTime FROM Notification n JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Id = ?1 ORDER BY n.ArrivalTime DESC LIMIT 1";
    if !allowed() { return None; }
    let dir = std::env::var_os("LOCALAPPDATA")?;
    let db = Db::open(&Path::new(&dir).join(r"Microsoft\Windows\Notifications\wpndatabase.db"))?;
    let mut out = vec![];
    for arrival in ids {
        if !allowed() { return None; }
        let rows = db.rows(ONE, arrival.id as i64)?;
        if !allowed() { return None; }
        let Some([xml, sender, at]) = rows.into_iter().last().and_then(|r| <[String; 3]>::try_from(r).ok()) else { continue };
        // A later SELECT can already name a new notification reusing this ID.
        // Never attach that payload to the old raw notification.
        let ticks = at.parse::<i64>().ok()?;
        if ticks != arrival.ticks { continue; }
        let mut lines = lines(&xml);
        let title = if lines.is_empty() { String::new() } else { lines.remove(0) };
        out.push(Note {
            id: arrival.id,
            app: known.iter().find(|n| n.aumid == sender).map_or_else(|| crate::apps::sender_name(&sender), |n| n.app.clone()),
            aumid: sender,
            title,
            body: lines.join("\n"),
            at: ticks / 10_000_000 - 11_644_473_600,
            arrival_ticks: ticks,
            face: face(&xml),
            link: link(&xml),
        });
    }
    Some(out)
}
/// Only the exact sender proof needed for a user-command revalidation. Avoid
/// reading the notification body again just to identify a desktop sender.
fn sender_at(arrival: Arrival, allowed: impl Fn() -> bool) -> Option<String> {
    const ONE: &CStr = c"SELECT h.PrimaryId, n.ArrivalTime FROM Notification n JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Id = ?1 ORDER BY n.ArrivalTime DESC LIMIT 1";
    if !allowed() { return None; }
    let dir = std::env::var_os("LOCALAPPDATA")?;
    let db = Db::open(&Path::new(&dir).join(r"Microsoft\Windows\Notifications\wpndatabase.db"))?;
    if !allowed() { return None; }
    let rows = db.rows(ONE, arrival.id as i64)?;
    if !allowed() { return None; }
    let [sender, at] = <[String; 2]>::try_from(rows.into_iter().last()?).ok()?;
    (allowed() && at.parse::<i64>().ok() == Some(arrival.ticks)).then_some(sender)
}
/// The official way, in case the other one stops working.
fn ask(n: &UserNotification, allowed: impl Fn() -> bool) -> Result<Note> {
    let require = || if allowed() { Ok(()) } else { Err(Error::from_hresult(windows::Win32::Foundation::E_ACCESSDENIED)) };
    require()?;
    // Windows does not say who sent it when the program was not installed as a package.
    let info = n.AppInfo();
    if info.as_ref().err().is_some_and(access_denied) { return Err(info.err().unwrap()); }
    let info = info.ok();
    require()?;
    let mut lines = vec![];
    let visual = n.Notification()?.Visual()?;
    require()?;
    for b in visual.Bindings()? {
        require()?;
        for t in b.GetTextElements()? {
            require()?;
            let t = t.Text()?;
            require()?;
            let t = t.to_string();
            if !t.trim().is_empty() {
                lines.push(t.trim().to_string());
            }
        }
    }
    require()?;
    let title = if lines.is_empty() { String::new() } else { lines.remove(0) };
    let ticks = n.CreationTime()?.UniversalTime;
    let id = n.Id()?;
    require()?;
    let app = info.as_ref().and_then(|i| i.DisplayInfo().ok()?.DisplayName().ok()).map(|s| s.to_string()).unwrap_or_default();
    require()?;
    let aumid = info.and_then(|i| i.AppUserModelId().ok()).map(|s| s.to_string()).unwrap_or_default();
    require()?;
    Ok(Note {
        id, app, aumid,
        title,
        body: lines.join("\n"),
        at: ticks / 10_000_000 - 11_644_473_600,
        arrival_ticks: ticks,
        face: None,
        link: None,
    })
}

#[derive(Default)]
struct Cache {
    last: Vec<Note>,
    looked: Vec<Arrival>,
    late: u32,
    seen: Seen<Arrival>,
    force: bool,
    // Commands accepted under the current grant only.
    pending: Vec<NoteKey>,
    polls: u32,
}
fn access_denied(error: &Error) -> bool {
    error.code() == windows::Win32::Foundation::E_ACCESSDENIED
}
fn allowed(s: Result<UserNotificationListenerAccessStatus>) -> bool {
    s.is_ok_and(|s| s == UserNotificationListenerAccessStatus::Allowed)
}
fn observe(access: &mut Access, cache: &mut Cache, post: &Post<Event>, permitted: bool) -> bool {
    match access.observe(permitted) {
        Edge::None => {}
        Edge::Granted => *cache = Cache::default(),
        Edge::Denied => {
            // No previous bodies, images, IDs, seen set or command survive an OS revocation.
            *cache = Cache::default();
            // The UI accepts this edge only from its *current* worker and
            // clears its session tombstones then. A late cancelled worker
            // cannot mutate the next worker's shared dismissal state here.
            post(Event::Denied);
        }
    }
    access.can_read()
}
fn refresh(l: &UserNotificationListener, access: &mut Access, cache: &mut Cache,
    post: &Post<Event>, live: &AtomicBool) -> bool {
    // A local stop is not an OS denial. Its cancellation token stays false
    // forever, including after another worker is started. No private read.
    if !live.load(Ordering::SeqCst) { return false; }
    observe(access, cache, post, allowed(l.GetAccessStatus()))
}
type FileStamp = (u64, std::time::SystemTime);
fn file_stamp(path: &Path) -> std::io::Result<FileStamp> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    // Path/directory metadata can lag while WPN keeps the WAL open. The
    // handle asks only for attributes, shares every mode and reads no bytes.
    let f = std::fs::OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path)?;
    let m = f.metadata()?;
    if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok((m.len(), m.modified()?))
}
fn notification_stamp(db: &Path) -> Option<(FileStamp, Option<FileStamp>)> {
    let main = file_stamp(db).ok()?;
    let wal = match file_stamp(&db.with_extension("db-wal")) {
        Ok(mark) => Some(mark),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        // A missing WAL is ordinary; an unobservable existing WAL is not
        // proof of inactivity. Fall back to the existing permitted poll.
        Err(_) => return None,
    };
    Some((main, wal))
}

#[test]
fn notification_stamp_observes_wal_changes_without_claiming_an_unreadable_mark() {
    use std::{io::Write, time::SystemTime};
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE};
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("smooth-notify-stamp-{}-{now}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let db = dir.join("synthetic.db");
    let wal = db.with_extension("db-wal");
    assert!(notification_stamp(&db).is_none());
    std::fs::write(&db, b"synthetic").unwrap();
    assert_eq!(notification_stamp(&db).unwrap().1, None);
    let mut writer = std::fs::OpenOptions::new().write(true).create_new(true)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .open(&wal).unwrap();
    writer.write_all(b"first").unwrap();
    let first = notification_stamp(&db).unwrap();
    assert_eq!(first.1.unwrap().0, 5);
    writer.write_all(b" more").unwrap();
    assert_eq!(notification_stamp(&db).unwrap().1.unwrap().0, 10);
    drop(writer);
    std::fs::remove_file(&wal).unwrap();
    std::fs::create_dir(&wal).unwrap();
    assert!(notification_stamp(&db).is_none(), "non-files must not be trusted as an absent WAL");
    std::fs::remove_dir(&wal).unwrap();
    std::fs::remove_file(&db).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

/// Hands-off diagnostics never construct the listener or read private OS data.
pub fn start(post: Post<Event>) -> Worker { start_with_prompt(post, true, Arc::default()) }
pub fn start_with_prompt(post: Post<Event>, may_prompt: bool, dismissed: Dismissals) -> Worker {
    let (tx, rx) = channel();
    let live = Arc::new(AtomicBool::new(true));
    let worker_live = live.clone();
    // All publications are guarded after returning from any native async/read
    // operation; the UI also verifies the worker generation on receipt.
    let guard = live.clone();
    let post: Post<Event> = Arc::new(move |event| {
        if guard.load(Ordering::SeqCst) { post(event); }
    });
    crate::util::thread("notifications", move || {
        let live = worker_live.as_ref();
        if !live.load(Ordering::SeqCst) { return; }
        let Ok(l) = UserNotificationListener::Current() else { return post(Event::Denied) };
        let mut access = Access::default();
        let mut cache = Cache::default();
        let initial = match l.GetAccessStatus() {
            Ok(UserNotificationListenerAccessStatus::Allowed) => true,
            Ok(UserNotificationListenerAccessStatus::Unspecified) if may_prompt && live.load(Ordering::SeqCst) => {
                allowed(l.RequestAccessAsync().and_then(|a| a.join()))
            }
            _ => false,
        };
        if !live.load(Ordering::SeqCst) { return; }
        observe(&mut access, &mut cache, &post, initial);
        let mut looks=smooth_core::looks::Looks::default();
        let stamp=||{
            let path=std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\Windows\Notifications\wpndatabase.db");
            notification_stamp(&path)
        };
        while live.load(Ordering::SeqCst) {
            // Every turn checks permission, including after a dropped command.
            let command = match rx.recv_timeout(Duration::from_millis(1500)) {
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => None,
                Err(_) => break,
            };
            if !refresh(&l, &mut access, &mut cache, &post, live) { continue; }
            let requests = match command {
                Some(Cmd::Look) => { cache.force = true; None }
                Some(Cmd::Remove(key, lease)) if access.command_matches(lease) => Some(vec![key]),
                Some(Cmd::Clear(keys, lease)) if access.command_matches(lease) => Some(keys),
                _ => None,
            };
            if let Some(keys) = requests {
                // Only the UI can mutate the dismissal set: it marks the
                // exact clicked/rendered snapshot before sending this command.
                // The worker merely verifies that marker. A canceled worker
                // cannot re-add a private key after a current denial clears it.
                let gone = dismissed.lock().unwrap();
                if !live.load(Ordering::SeqCst) { continue; }
                for key in keys.into_iter().filter(|k| k.native() && gone.contains(k)).take(4096) {
                    if !cache.pending.contains(&key) && cache.pending.len() < 4096 { cache.pending.push(key); }
                }
                cache.force = true;
            }
            if !refresh(&l, &mut access, &mut cache, &post, live) { continue; }
            // Never skip access checks, initial reads, late rows or pending removals.
            if cache.force || cache.late!=0 || access.initial() || !cache.pending.is_empty(){looks.again();}
            if !looks.due(stamp()){continue;}
            let list = l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join());
            if list.as_ref().err().is_some_and(access_denied) {
                if live.load(Ordering::SeqCst) { observe(&mut access, &mut cache, &post, false); }
                continue;
            }
            if !refresh(&l, &mut access, &mut cache, &post, live) { continue; }
            let Ok(list) = list else { looks.again();continue };
            let mut ids = vec![];
            let mut denied = false;
            let mut complete = true;
            for n in &list {
                if !live.load(Ordering::SeqCst) { complete = false; break; }
                match n.Id().and_then(|id| Ok(Arrival { id, ticks: n.CreationTime()?.UniversalTime })) {
                    Ok(a) if a.ticks > 0 && !ids.iter().any(|old: &Arrival| old.id == a.id) => ids.push(a),
                    Err(e) if access_denied(&e) => { denied = true; break; }
                    _ => { complete = false; break; }
                }
            }
            if denied {
                if live.load(Ordering::SeqCst) { observe(&mut access, &mut cache, &post, false); }
                continue;
            }
            // A partial/ambiguous observation is not a new identity or permission proof.
            if !complete {looks.again(); continue; }
            cache.polls = cache.polls.saturating_add(1);
            if !access.initial() && !cache.force && cache.polls < 40
                && ids.len() == cache.looked.len() && ids.iter().all(|i| cache.looked.contains(i)) {
                continue;
            }
            cache.polls = 0;
            let lost = Cell::new(false);
            let still_allowed = || {
                let yes = live.load(Ordering::SeqCst) && allowed(l.GetAccessStatus());
                if !yes { lost.set(true); }
                yes
            };
            let direct = if ids.is_empty() { Some(vec![]) } else { read(&ids, &cache.last, still_allowed) };
            if lost.get() {
                if live.load(Ordering::SeqCst) { observe(&mut access, &mut cache, &post, false); }
                continue;
            }
            if !refresh(&l, &mut access, &mut cache, &post, live) { continue; }
            let mut now = match direct {
                // Keep the existing direct-reader policy for a partial DB
                // snapshot: retry it, do not call the crash-prone WinRT text
                // getters merely because an arrival timestamp differs.
                Some(v) => v,
                None if cache.late < 5 => { cache.late += 1; continue; }
                _ => {
                    let mut out = vec![];
                    for n in list {
                        if !still_allowed() { break; }
                        match ask(&n, still_allowed) {
                            Ok(note) if ids.contains(&note.arrival()) => out.push(note),
                            Ok(_) => {},
                            Err(e) if access_denied(&e) => { lost.set(true); break; }
                            Err(_) => {}
                        }
                    }
                    out
                }
            };
            if lost.get() {
                if live.load(Ordering::SeqCst) { observe(&mut access, &mut cache, &post, false); }
                continue;
            }
            if !refresh(&l, &mut access, &mut cache, &post, live) { continue; }
            cache.late = if now.len() < ids.len() && cache.late < 5 { cache.late + 1 } else { 0 };
            cache.looked = if cache.late == 0 { ids.clone() } else { vec![] };
            if access.initial() && cache.late != 0 { continue; }
            // The user selected only these exact notes. Recheck current OS
            // existence/time and exact DB/official sender; never clear globally.
            // A missing/unproven target is not a reason to guess by numeric ID.
            let command_lease = access.lease();
            let pending = std::mem::take(&mut cache.pending);
            let mut removed = false;
            for key in pending {
                if !refresh(&l, &mut access, &mut cache, &post, live) || !access.can_command() { break; }
                if !now.iter().any(|n| n.key() == key) {
                    if cache.late != 0 && ids.contains(&key.arrival) { cache.pending.push(key); }
                    continue;
                }
                // GetNotification is a fresh lookup of that ID, not an earlier
                // list object. Preserve the full native creation time as well.
                let current = l.GetNotification(key.arrival.id);
                if current.as_ref().err().is_some_and(access_denied) {
                    observe(&mut access, &mut cache, &post, false); break;
                }
                let Ok(current) = current else { continue };
                let arrival = current.Id().and_then(|id| Ok(Arrival { id, ticks: current.CreationTime()?.UniversalTime }));
                if arrival.as_ref().err().is_some_and(access_denied) { lost.set(true); break; }
                if arrival.ok() != Some(key.arrival) || !still_allowed() { continue; }
                // Direct rows establish unpackaged senders. A fresh exact
                // arrival row is required when the WinRT app identity is absent.
                let sender = current.AppInfo().and_then(|i| i.AppUserModelId());
                if sender.as_ref().err().is_some_and(access_denied) { lost.set(true); break; }
                let sender = sender.ok().map(|s| s.to_string()).filter(|s| !s.is_empty());
                let mut db_proof = false;
                let exact = match sender {
                    Some(sender) => sender == key.aumid,
                    None => {
                        db_proof = sender_at(key.arrival, still_allowed).as_deref() == Some(key.aumid.as_str());
                        db_proof
                    }
                };
                if !exact || !still_allowed() { continue; }
                // A DB sender query may have waited. Look up the actual ID
                // and sender again immediately before the only ID-based API.
                let recheck = l.GetNotification(key.arrival.id);
                if recheck.as_ref().err().is_some_and(access_denied) { lost.set(true); break; }
                let Ok(recheck) = recheck else { continue };
                let arrival = recheck.Id().and_then(|id| Ok(Arrival { id, ticks: recheck.CreationTime()?.UniversalTime }));
                if arrival.as_ref().err().is_some_and(access_denied) { lost.set(true); break; }
                if arrival.ok() != Some(key.arrival) || !still_allowed() { continue; }
                let sender = recheck.AppInfo().and_then(|i| i.AppUserModelId());
                if sender.as_ref().err().is_some_and(access_denied) { lost.set(true); break; }
                let sender = sender.ok().map(|s| s.to_string()).filter(|s| !s.is_empty());
                if !sender.as_deref().map_or(db_proof, |s| s == key.aumid) || !still_allowed() { continue; }
                if l.RemoveNotification(key.arrival.id).as_ref().err().is_some_and(access_denied) {
                    observe(&mut access, &mut cache, &post, false); break;
                }
                removed = true;
            }
            if lost.get() {
                if live.load(Ordering::SeqCst) { observe(&mut access, &mut cache, &post, false); }
                continue;
            }
            if !refresh(&l, &mut access, &mut cache, &post, live) || access.lease() != command_lease { continue; }
            now.retain(|n| !n.title.is_empty() || !n.body.is_empty());
            now.retain(|n| !dismissed.lock().unwrap().contains(&n.key()));
            now.sort_by_key(|n| std::cmp::Reverse(n.at));
            let visible: Vec<_> = now.iter().map(Note::arrival).collect();
            if !refresh(&l, &mut access, &mut cache, &post, live) || access.lease() != command_lease { continue; }
            let publication = access.snapshot(now != cache.last, cache.force);
            let new = cache.seen.observe(publication == Publish::Initial, &ids, &visible);
            let new = now.iter().filter(|n| new.contains(&n.arrival())).map(Note::key).collect();
            cache.force = removed || !cache.pending.is_empty();
            if publication != Publish::None {
                cache.last = now.clone();
                if let Some(lease) = access.lease() { post(Event::All(now, new, lease)); }
            }
        }
    });
    Worker { tx, live }
}

#[test]
fn explicit_access_denied_is_not_a_generic_transient_failure() {
    use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL};
    assert!(access_denied(&Error::from_hresult(E_ACCESSDENIED)));
    assert!(!access_denied(&Error::from_hresult(E_FAIL)));
}
