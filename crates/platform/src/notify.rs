//! Notifications that other apps show.
use crate::sqlite::Db;
use crate::Post;
use smooth_core::toast::{face, lines, link, Face};
use smooth_core::notification_access::{Access, Edge, Publish, Seen};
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
    pub face: Option<Face>,
    /// Where a click leads, when the notification says so itself.
    pub link: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Windows does not let us read them.
    Denied,
    /// Everything there is, and which of it is new.
    All(Vec<Note>, Vec<u32>, u64),
}
#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    Look,
    Remove(u32, u64),
    Clear(u64),
}

/// Read them from the list that Windows itself keeps. The official way to the words of a notification brings
/// some builds of Windows 11 down, along with whoever asked, as soon as there are three of them. It also leaves
/// out the pictures. `None` when the list cannot be read or looks different than expected. `known` are those
/// from the last time.
fn read(ids: &[u32], known: &[Note], allowed: impl Fn() -> bool) -> Option<Vec<Note>> {
    const ONE: &CStr = c"SELECT n.Payload, h.PrimaryId, n.ArrivalTime FROM Notification n JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Id = ?1 ORDER BY n.ArrivalTime DESC LIMIT 1";
    if !allowed() { return None; }
    let dir = std::env::var_os("LOCALAPPDATA")?;
    let db = Db::open(&Path::new(&dir).join(r"Microsoft\Windows\Notifications\wpndatabase.db"))?;
    let mut out = vec![];
    for id in ids {
        if !allowed() { return None; }
        let Some([xml, sender, at]) = db.rows(ONE, *id as i64)?.pop().and_then(|r| <[String; 3]>::try_from(r).ok()) else { continue };
        let mut lines = lines(&xml);
        let title = if lines.is_empty() { String::new() } else { lines.remove(0) };
        out.push(Note {
            id: *id,
            app: known.iter().find(|n| n.aumid == sender).map_or_else(|| crate::apps::sender_name(&sender), |n| n.app.clone()),
            aumid: sender,
            title,
            body: lines.join("\n"),
            at: at.parse::<i64>().unwrap_or(0) / 10_000_000 - 11_644_473_600,
            face: face(&xml),
            link: link(&xml),
        });
    }
    Some(out)
}
/// The official way, in case the other one stops working.
fn ask(n: &UserNotification) -> Result<Note> {
    // Windows does not say who sent it when the program was not installed as a package.
    let info = n.AppInfo().ok();
    let mut lines = vec![];
    for b in n.Notification()?.Visual()?.Bindings()? {
        for t in b.GetTextElements()? {
            let t = t.Text()?.to_string();
            if !t.trim().is_empty() {
                lines.push(t.trim().to_string());
            }
        }
    }
    let title = if lines.is_empty() { String::new() } else { lines.remove(0) };
    Ok(Note {
        id: n.Id()?,
        app: info.as_ref().and_then(|i| i.DisplayInfo().ok()?.DisplayName().ok()).map(|s| s.to_string()).unwrap_or_default(),
        aumid: info.and_then(|i| i.AppUserModelId().ok()).map(|s| s.to_string()).unwrap_or_default(),
        title,
        body: lines.join("\n"),
        at: n.CreationTime()?.UniversalTime / 10_000_000 - 11_644_473_600,
        face: None,
        link: None,
    })
}

#[derive(Default)]
struct Cache {
    last: Vec<Note>,
    looked: Vec<u32>,
    late: u32,
    seen: Seen,
    force: bool,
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
            // No previous bodies, images, IDs or seen set survive revocation.
            *cache = Cache::default();
            post(Event::Denied);
        }
    }
    access.can_read()
}
fn refresh(l: &UserNotificationListener, access: &mut Access, cache: &mut Cache, post: &Post<Event>) -> bool {
    observe(access, cache, post, allowed(l.GetAccessStatus()))
}
/// Hands-off diagnostics never construct the listener or read private OS data.
pub fn disabled(post: Post<Event>) -> Sender<Cmd> {
    let (tx, _rx) = channel();
    post(Event::Denied);
    tx
}
pub fn start(post: Post<Event>) -> Sender<Cmd> { start_with_prompt(post, true) }
pub fn start_with_prompt(post: Post<Event>, may_prompt: bool) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("notifications", move || {
        let Ok(l) = UserNotificationListener::Current() else { return post(Event::Denied) };
        let mut access = Access::default();
        let mut cache = Cache::default();
        // Request the initial grant only when genuinely unspecified. A denied
        // grant is changed in Windows settings, not by repeated background prompts.
        let initial = match l.GetAccessStatus() {
            Ok(UserNotificationListenerAccessStatus::Allowed) => true,
            Ok(UserNotificationListenerAccessStatus::Unspecified) if may_prompt => {
                allowed(l.RequestAccessAsync().and_then(|a| a.join()))
            }
            _ => false,
        };
        observe(&mut access, &mut cache, &post, initial);
        loop {
            // The change event only works for packaged apps, so look every now and then.
            let command = match rx.recv_timeout(Duration::from_millis(1500)) {
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => None,
                Err(_) => break,
            };
            // Check permission BEFORE any side effect or direct database access,
            // including commands queued before a grant was revoked.
            if !refresh(&l, &mut access, &mut cache, &post) { continue; }
            cache.force |= matches!(command, Some(Cmd::Look));
            match command {
                Some(Cmd::Remove(id, lease)) if access.command_matches(lease) && cache.last.iter().any(|n| n.id == id) => {
                    if !refresh(&l, &mut access, &mut cache, &post) || !access.command_matches(lease) { continue; }
                    if l.RemoveNotification(id).as_ref().err().is_some_and(access_denied) {
                        observe(&mut access, &mut cache, &post, false);
                        continue;
                    }
                    cache.force = true;
                }
                Some(Cmd::Clear(lease)) if access.command_matches(lease) => {
                    if !refresh(&l, &mut access, &mut cache, &post) || !access.command_matches(lease) { continue; }
                    if l.ClearNotifications().as_ref().err().is_some_and(access_denied) {
                        observe(&mut access, &mut cache, &post, false);
                        continue;
                    }
                    cache.force = true;
                }
                _ => {}
            }
            if !refresh(&l, &mut access, &mut cache, &post) { continue; }
            let list = l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join());
            if list.as_ref().err().is_some_and(access_denied) {
                observe(&mut access, &mut cache, &post, false);
                continue;
            }
            // The permission can change while the async request waits.
            if !refresh(&l, &mut access, &mut cache, &post) { continue; }
            let Ok(list) = list else { continue };
            let mut ids = vec![];
            let mut denied = false;
            for n in &list {
                match n.Id() {
                    Ok(id) => ids.push(id),
                    Err(e) if access_denied(&e) => { denied = true; break; }
                    Err(_) => {}
                }
            }
            if denied {
                observe(&mut access, &mut cache, &post, false);
                continue;
            }
            if !access.initial() && !cache.force
                && ids.len() == cache.looked.len() && ids.iter().all(|i| cache.looked.contains(i)) {
                continue;
            }
            // Avoid querying a database for an empty list; an empty first
            // snapshot MUST acknowledge permission restored in Settings.
            let lost = Cell::new(false);
            let still_allowed = || {
                let yes = allowed(l.GetAccessStatus());
                if !yes { lost.set(true); }
                yes
            };
            let direct = if ids.is_empty() { Some(vec![]) } else { read(&ids, &cache.last, still_allowed) };
            if lost.get() {
                observe(&mut access, &mut cache, &post, false);
                continue;
            }
            if !refresh(&l, &mut access, &mut cache, &post) { continue; }
            let mut now = match direct {
                Some(v) => v,
                None if cache.late < 5 => { cache.late += 1; continue; }
                None => {
                    let mut out = vec![];
                    for n in list {
                        if !still_allowed() { break; }
                        match ask(&n) {
                            Ok(note) => out.push(note),
                            Err(e) if access_denied(&e) => { lost.set(true); break; }
                            Err(_) => {}
                        }
                    }
                    out
                }
            };
            if lost.get() {
                observe(&mut access, &mut cache, &post, false);
                continue;
            }
            if !refresh(&l, &mut access, &mut cache, &post) { continue; }
            // Give newly granted access a complete initial baseline before
            // generating new toasts. Partial data still receives bounded retries.
            cache.late = if now.len() < ids.len() && cache.late < 5 { cache.late + 1 } else { 0 };
            cache.looked = if cache.late == 0 { ids.clone() } else { vec![] };
            if access.initial() && cache.late != 0 { continue; }
            now.retain(|n| !n.title.is_empty() || !n.body.is_empty());
            now.sort_by_key(|n| std::cmp::Reverse(n.at));
            let visible: Vec<u32> = now.iter().map(|n| n.id).collect();
            if !refresh(&l, &mut access, &mut cache, &post) { continue; }
            let publication = access.snapshot(now != cache.last, cache.force);
            // Old raw backlog (even missing/empty bodies) is never new.
            let new = cache.seen.observe(publication == Publish::Initial, &ids, &visible);
            cache.force = false;
            if publication != Publish::None {
                cache.last = now.clone();
                if let Some(lease) = access.lease() { post(Event::All(now, new, lease)); }
            }
        }
    });
    tx
}

#[test]
fn explicit_access_denied_is_not_a_generic_transient_failure() {
    use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL};
    assert!(access_denied(&Error::from_hresult(E_ACCESSDENIED)));
    assert!(!access_denied(&Error::from_hresult(E_FAIL)));
}
