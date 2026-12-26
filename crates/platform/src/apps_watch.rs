//! Read-only Windows catalogue change hints. Never edits the app catalogue or native pins.
use crate::Post;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use windows::core::*;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Registry::{RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_NAME};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{SHGetKnownFolderPath, FOLDERID_CommonStartMenu, FOLDERID_StartMenu, KF_FLAG_DONT_VERIFY};

#[path = "app_watch_model.rs"]
mod model;

enum Source {
    Dir(HANDLE),
    Reg(HKEY, HANDLE),
}

impl Source {
    fn dir(path: &Path, subtree: bool) -> Option<Self> {
        let h = unsafe { FindFirstChangeNotificationW(&HSTRING::from(path.as_os_str()), subtree, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME) }.ok()?;
        (!h.is_invalid()).then_some(Self::Dir(h))
    }

    fn reg(root: HKEY, path: &str) -> Option<Self> {
        unsafe {
            let mut key = HKEY::default();
            RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_NOTIFY, &mut key).ok().ok()?;
            let Ok(event) = CreateEventW(None, false, false, None) else {
                let _ = RegCloseKey(key);
                return None;
            };
            let source = Self::Reg(key, event);
            source.arm().then_some(source)
        }
    }

    fn handle(&self) -> HANDLE {
        match *self {
            Self::Dir(h) | Self::Reg(_, h) => h,
        }
    }

    fn arm(&self) -> bool {
        unsafe {
            match *self {
                Self::Dir(h) => FindNextChangeNotification(h).is_ok(),
                Self::Reg(key, event) => RegNotifyChangeKeyValue(key, false, REG_NOTIFY_CHANGE_NAME, Some(event), true).is_ok(),
            }
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        unsafe {
            match *self {
                Self::Dir(h) => { let _ = FindCloseChangeNotification(h); }
                Self::Reg(key, event) => {
                    let _ = RegCloseKey(key);
                    let _ = CloseHandle(event);
                }
            }
        }
    }
}

// HANDLE is borrowed only while a reference to Stop keeps the event alive.
// The worker and the owning App each hold one reference.
struct Stop(isize);

impl Stop {
    fn new() -> Result<Self> {
        unsafe { CreateEventW(None, true, false, None) }.map(|h| Self(h.0 as isize))
    }
    fn handle(&self) -> HANDLE { HANDLE(self.0 as _) }
    fn stopped(&self) -> bool { unsafe { WaitForSingleObject(self.handle(), 0) == WAIT_OBJECT_0 } }
}

impl Drop for Stop {
    fn drop(&mut self) { unsafe { let _ = CloseHandle(self.handle()); } }
}

/// The App keeps this lease for as long as it can consume hints.
pub struct Watch(Arc<Stop>);

impl Drop for Watch {
    fn drop(&mut self) { unsafe { let _ = SetEvent(self.0.handle()); } }
}

fn known_dir(id: &GUID) -> Option<PathBuf> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok().map(super::take).filter(|p| !p.is_empty()).map(PathBuf::from) }
}

fn sources(stop: &Stop) -> Vec<Source> {
    let mut out = vec![];
    let mut seen = HashSet::new();
    let mut add_dir = |dir: PathBuf, subtree| {
        let path = dir.to_string_lossy();
        if !stop.stopped() && crate::files::fixed_local_path(&path) && seen.insert(path.replace('/', "\\").trim_end_matches('\\').to_lowercase()) {
            out.extend(Source::dir(&dir, subtree));
        }
    };
    for id in [&FOLDERID_StartMenu, &FOLDERID_CommonStartMenu] {
        if let Some(dir) = known_dir(id) {
            add_dir(dir, true);
        }
    }
    for lib in super::steam_libs(true).into_iter().take(8) {
        add_dir(lib.join("steamapps"), false);
    }
    const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    for (root, path) in [(HKEY_CURRENT_USER, PACKAGES)].into_iter().chain(super::LISTS) {
        if stop.stopped() {
            break;
        }
        out.extend(Source::reg(root, path));
    }
    out
}

fn wait_loop(mut sources: Vec<Source>, stop: &Stop, post: Post<()>) {
    let base = Instant::now();
    let now = || base.elapsed().as_millis() as u64;
    let mut batch = model::Batch::default();
    while !stop.stopped() {
        if batch.take_ready(now()) && !stop.stopped() {
            post(());
        }
        let delay = batch.wait_ms(now());
        if sources.is_empty() && delay.is_none() {
            break;
        }
        // Stop is first so it wins when both it and a source are signaled.
        let handles: Vec<_> = std::iter::once(stop.handle()).chain(sources.iter().map(Source::handle)).collect();
        let event = unsafe { WaitForMultipleObjects(&handles, false, delay.unwrap_or(INFINITE)) };
        if event == WAIT_TIMEOUT {
            continue;
        }
        let Some(i) = event.0.checked_sub(WAIT_OBJECT_0.0 + 1).map(|i| i as usize).filter(|i| *i < sources.len()) else { break };
        if !sources[i].arm() {
            sources.remove(i);
        }
        batch.note(now());
    }
}

pub(super) fn watch(post: Post<()>) -> Option<Watch> {
    let stop = Arc::new(Stop::new().ok()?);
    let worker_stop = stop.clone();
    std::thread::Builder::new().name("apps-watch".into()).stack_size(512 * 1024).spawn(move || {
        let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
        wait_loop(sources(&worker_stop), &worker_stop, post);
        if initialized { unsafe { CoUninitialize() }; }
    }).ok()?;
    Some(Watch(stop))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[test]
    fn private_directory_notifies_create_remove_and_stops_with_lease() {
        struct Desk(PathBuf);
        impl Drop for Desk {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(self.0.join("fixture.lnk"));
                let _ = std::fs::remove_dir(&self.0);
            }
        }
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("smooth-app-watch-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let desk = Desk(dir.clone());
        let stop = Arc::new(Stop::new().unwrap());
        let lease = Watch(stop.clone());
        let (ready, ready_rx) = channel();
        let (change, change_rx) = channel();
        let (ended, ended_rx) = channel();
        let worker = std::thread::spawn(move || {
            let source = Source::dir(&dir, true).unwrap();
            ready.send(()).unwrap();
            wait_loop(vec![source], &stop, Arc::new(move |()| { let _ = change.send(()); }));
            ended.send(()).unwrap();
        });
        let timeout = Duration::from_secs(5);
        ready_rx.recv_timeout(timeout).unwrap();
        let path = desk.0.join("fixture.lnk");
        std::fs::write(&path, b"synthetic directory notification, not opened as a shortcut").unwrap();
        change_rx.recv_timeout(timeout).expect("creating a file produces a hint");
        std::fs::remove_file(&path).unwrap();
        change_rx.recv_timeout(timeout).expect("removing a file produces a hint");
        drop(lease);
        ended_rx.recv_timeout(timeout).expect("dropping the lease stops the waiting thread");
        worker.join().unwrap();
    }
}
