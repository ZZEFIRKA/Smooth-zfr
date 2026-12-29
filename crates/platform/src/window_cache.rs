//! Per-window metadata and extent. A numeric HWND is a reusable handle, not a process identity.
use std::{collections::HashMap, time::{Duration, Instant}};

// Access to executable metadata can be temporarily unavailable. Avoid retrying
// the process/COM lookup at the window-list polling rate.
const RETRY: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Owner {
    pub aumid: String,
    pub exe: String,
    pub pid: u32,
}

impl Owner{
    /// Fresh noncached metadata must prove the whole accepted identity;
    /// missing metadata must not borrow a previous AUMID or executable.
    pub fn matches_preview(&self,pid:u32,aumid:&str,exe:&str)->bool{
        pid!=0&&self.pid==pid&&(!aumid.is_empty()||!exe.is_empty())&&self.aumid==aumid&&self.exe==exe
    }
}
pub(super) struct Entry {
    pub owner: Owner,
    pub extent: Option<(i32, i32)>,
    retry_at: Instant,
}

#[derive(Default)]
pub(super) struct WindowCache {
    entries: HashMap<isize, Entry>,
}

impl WindowCache {
    /// `pid` must be the current listed (possibly hosted-content) process,
    /// not the PID from a previous list. The loader must validate that its
    /// fresh metadata belongs to that same PID. A failed identity read can
    /// never borrow old metadata or dimensions.
    pub fn observe(&mut self, h: isize, pid: u32, now: Instant, load: impl FnOnce() -> Option<Owner>) -> Option<&mut Entry> {
        if pid == 0 {
            self.entries.remove(&h);
            return None;
        }
        let same = self.entries.get(&h).filter(|e| e.owner.pid == pid);
        let refresh = same.is_none_or(|e| e.owner.exe.is_empty() && now >= e.retry_at);
        if refresh {
            let Some(mut owner) = load().filter(|o| o.pid == pid) else {
                self.entries.remove(&h);
                return None;
            };
            // A successful same-process retry can fill missing metadata, but
            // a new process never inherits anything from the previous HWND.
            let extent = same.and_then(|e| e.extent);
            if let Some(previous) = same {
                if owner.aumid.is_empty() { owner.aumid.clone_from(&previous.owner.aumid); }
            }
            self.entries.insert(h, Entry { owner, extent, retry_at: now + RETRY });
        }
        self.entries.get_mut(&h)
    }

    pub fn forget(&mut self,h:isize){self.entries.remove(&h);}
    pub fn retain(&mut self, mut is_live: impl FnMut(isize) -> bool) {
        self.entries.retain(|&h, _| is_live(h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn owner(pid: u32, app: &str) -> Owner {
        Owner { pid, aumid: app.into(), exe: format!(r"C:\Programs\{app}.exe") }
    }

    #[test]
    fn reused_hwnd_without_an_intervening_missing_poll_changes_owner_and_extent() {
        let mut cache = WindowCache::default();
        let t = Instant::now();
        let first = cache.observe(42, 100, t, || Some(owner(100, "AppA"))).unwrap();
        first.extent = Some((1920, 1080));
        cache.retain(|h| h == 42);
        // A closed and B reused the same numerical handle before the next enumeration.
        let second = cache.observe(42, 200, t, || Some(owner(200, "AppB"))).unwrap();
        assert_eq!(second.owner, owner(200, "AppB"));
        assert_eq!(second.extent, None, "a new minimized window cannot inherit A's geometry");
    }

    #[test]
    fn stable_owner_is_cheap_but_distinct_windows_in_one_process_keep_their_identity() {
        let mut cache = WindowCache::default();
        let t = Instant::now();
        cache.observe(42, 100, t, || Some(owner(100, "First"))).unwrap().extent = Some((640, 480));
        cache.observe(43, 100, t, || Some(owner(100, "Second"))).unwrap();
        let a = cache.observe(42, 100, t + RETRY, || panic!("stable known owner needs no reload")).unwrap();
        assert_eq!(a.owner.aumid, "First");
        assert_eq!(a.extent, Some((640, 480)));
        let b = cache.observe(43, 100, t + RETRY, || panic!("same PID is not a shared HWND cache")).unwrap();
        assert_eq!(b.owner.aumid, "Second");
        assert_eq!(b.extent, None);
    }

    #[test]
    fn no_pid_or_racing_observation_does_not_publish_old_owner() {
        let mut cache = WindowCache::default();
        let t = Instant::now();
        cache.observe(42, 100, t, || Some(owner(100, "First"))).unwrap().extent = Some((640,480));
        assert!(cache.observe(42, 0, t, || panic!("do not load metadata for PID zero")).is_none());
        assert!(cache.observe(42, 200, t, || Some(owner(100, "First"))).is_none());
        assert!(cache.observe(42, 200, t, || None).is_none());
        let new = cache.observe(42, 200, t, || Some(owner(200, "Second"))).unwrap();
        assert_eq!(new.owner.aumid, "Second");
        assert_eq!(new.extent, None);
    }

    #[test]
    fn missing_metadata_is_retried_with_backoff_and_no_old_process_leak() {
        let mut cache = WindowCache::default();
        let t = Instant::now();
        cache.observe(42, 100, t, || Some(owner(100, "First"))).unwrap().extent = Some((640,480));
        let empty = Owner { pid: 200, aumid: String::new(), exe: String::new() };
        let new = cache.observe(42, 200, t, || Some(empty.clone())).unwrap();
        assert_eq!(new.owner, empty);
        assert_eq!(new.extent, None);
        new.extent = Some((800,600));
        let new = cache.observe(42, 200, t + Duration::from_secs(1), || panic!("no polling storm")).unwrap();
        assert_eq!(new.owner, empty);
        let known = cache.observe(42, 200, t + RETRY, || Some(owner(200, "Second"))).unwrap();
        assert_eq!(known.owner, owner(200, "Second"));
        assert_eq!(known.extent, Some((800,600)));
    }

    #[test]
    fn known_app_model_survives_a_same_process_path_retry() {
        let mut cache = WindowCache::default();
        let t = Instant::now();
        let partial = Owner { pid: 100, aumid: "Package!App".into(), exe: String::new() };
        cache.observe(42, 100, t, || Some(partial.clone())).unwrap();
        let full = cache.observe(42, 100, t + RETRY, || Some(Owner {
            pid: 100, aumid: String::new(), exe: r"C:\Program Files\App.exe".into(),
        })).unwrap();
        assert_eq!(full.owner.aumid, "Package!App");
        assert_eq!(full.owner.exe, r"C:\Program Files\App.exe");
    }

    #[test]
    fn native_lifecycle_forgets_same_numeric_pid_and_handle_before_next_scan(){
        let mut cache=WindowCache::default();let t=Instant::now();
        cache.observe(42,100,t,||Some(owner(100,"Old"))).unwrap().extent=Some((640,480));
        cache.observe(43,100,t,||Some(owner(100,"Stable"))).unwrap().extent=Some((800,600));
        cache.forget(42);
        let fresh=cache.observe(42,100,t,||Some(owner(100,"New"))).unwrap();
        assert_eq!(fresh.owner,owner(100,"New"));assert_eq!(fresh.extent,None);
        assert!(!fresh.owner.matches_preview(100,"Old",&owner(100,"Old").exe));
        assert!(fresh.owner.matches_preview(100,"New",&owner(100,"New").exe));
        assert!(!fresh.owner.matches_preview(100,"",&owner(100,"New").exe));
        assert!(!fresh.owner.matches_preview(100,"New",""));
        assert!(!(Owner{pid:100,aumid:String::new(),exe:String::new()}).matches_preview(100,"",""));
        let stable=cache.observe(43,100,t,||panic!("unrelated owner must remain cached")).unwrap();
        assert_eq!(stable.extent,Some((800,600)));
    }
    #[test]
    fn disappeared_window_is_forgotten_even_if_same_process_reuses_handle() {
        let mut cache = WindowCache::default();
        let t = Instant::now();
        cache.observe(42, 100, t, || Some(owner(100, "First"))).unwrap().extent = Some((640,480));
        cache.retain(|_| false);
        let new = cache.observe(42, 100, t, || Some(owner(100, "Second"))).unwrap();
        assert_eq!(new.owner.aumid, "Second");
        assert_eq!(new.extent, None);
    }
}
