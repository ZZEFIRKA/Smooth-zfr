//! Things the user keeps: to-dos, own events, screen time. Plain JSON files, written atomically.
use crate::date::Date;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

/// A read failure is not evidence that an existing file is missing or corrupt.
/// Keep the same short retry schedule for a temporarily busy file. A later
/// NotFound after an access error is ambiguous rather than a new profile.
fn retry_bytes(mut read: impl FnMut() -> std::io::Result<Vec<u8>>, mut wait: impl FnMut(u64)) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::ErrorKind;
    let mut failure = None;
    for delay in [0, 50, 150, 400, 900] {
        wait(delay);
        match read() {
            Ok(bytes) => return Ok(Some(bytes)),
            Err(e) if e.kind() == ErrorKind::NotFound && failure.is_none() => return Ok(None),
            Err(e) if e.kind() == ErrorKind::NotFound => {},
            Err(e) => failure = Some(e),
        }
    }
    Err(failure.unwrap_or_else(|| std::io::Error::other("Unresolved file read")))
}

pub(crate) struct ReadText {
    pub text: String,
    pub raw: Vec<u8>,
    pub bad_encoding: bool,
}

/// Checked text read. Only a proven missing file produces None; no I/O error
/// renames or backs up an unreadable original. Preserve the exact bytes for
/// callers that can prove malformed input and explicitly need a recovery copy.
pub(crate) fn read_checked(path: &Path) -> std::io::Result<Option<ReadText>> {
    let Some(raw) = retry_bytes(|| match std::fs::read(path) {
        Err(e) if e.kind()==std::io::ErrorKind::NotFound => match std::fs::symlink_metadata(path) {
            // An existing dangling link, inaccessible metadata or a racing
            // newly created file is not a proven missing configuration.
            Ok(_) => Err(std::io::Error::new(std::io::ErrorKind::InvalidData,"Existing settings path is unreadable")),
            Err(meta) if meta.kind()==std::io::ErrorKind::NotFound => Err(e),
            Err(meta) => Err(meta),
        },
        other => other,
    }, |delay| std::thread::sleep(std::time::Duration::from_millis(delay)))? else { return Ok(None) };
    Ok(Some(decode_text(raw)))
}

/// Decode the exact snapshot, also used by a caller holding a locked file.
pub(crate) fn decode_text(raw: Vec<u8>) -> ReadText {
    let (text, bad_encoding) = if let Some(b) = raw.strip_prefix(&[0xff, 0xfe]) {
        let (pairs, tail) = b.as_chunks::<2>();
        let words: Vec<_> = pairs.iter().map(|c| u16::from_le_bytes(*c)).collect();
        match String::from_utf16(&words) {
            Ok(text) => (text, !tail.is_empty()),
            Err(_) => (String::from_utf16_lossy(&words), true),
        }
    } else {
        let b = raw.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&raw);
        let bad = std::str::from_utf8(b).is_err();
        (String::from_utf8_lossy(b).into_owned(), bad)
    };
    ReadText { text, raw, bad_encoding }
}

/// Preserve an exact, proven malformed original under a fresh name. Never
/// truncate a previous recovery copy or treat an access error as corruption.
/// Verify the flushed copy before the caller can use a default profile.
pub(crate) fn backup_exact(path: &Path, extension: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::ErrorKind;
    let base = path.with_extension(extension);
    let name = base.file_name().ok_or_else(|| std::io::Error::new(ErrorKind::InvalidInput, "Missing backup name"))?;
    for i in 0..128 {
        let candidate = if i == 0 { base.clone() } else {
            let mut n = name.to_os_string();
            n.push(format!(".{i}"));
            base.with_file_name(n)
        };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(mut f) => {
                let written = f.write_all(bytes).and_then(|_| f.sync_all());
                drop(f);
                if let Err(e) = written {
                    let _ = std::fs::remove_file(&candidate);
                    return Err(e);
                }
                if std::fs::read(&candidate)? != bytes {
                    return Err(std::io::Error::other("Recovery copy did not match"));
                }
                return Ok(());
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(ErrorKind::AlreadyExists, "No vacant recovery copy name"))
}

/// The text of a file, or `None` if there is no such file. What the program cannot read it would
/// replace with the next save, so a file that is busy is tried again, and one that is not proper
/// text is copied to `.bad` first.
pub fn read(path: &Path) -> Option<String> {
    for wait in [0, 50, 150, 400, 900] {
        std::thread::sleep(std::time::Duration::from_millis(wait));
        match std::fs::read(path) {
            Ok(b) => {
                if let Some(b) = b.strip_prefix(&[0xff, 0xfe]) {
                    // What Notepad calls Unicode.
                    return Some(String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>()));
                }
                let b = b.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&b);
                if std::str::from_utf8(b).is_err() {
                    let _ = std::fs::copy(path, path.with_extension("bad"));
                }
                return Some(String::from_utf8_lossy(b).into_owned());
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(_) => {}
        }
    }
    let _ = std::fs::rename(path, path.with_extension("bad"));
    None
}

/// Reads a file, or gives the default. A file that makes no sense is kept as `.bad`.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> T {
    let Some(text) = read(path) else { return T::default() };
    serde_json::from_str(&text).unwrap_or_else(|_| {
        let _ = std::fs::rename(path, path.with_extension("bad"));
        T::default()
    })
}

pub fn save<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    write_atomic(path, serde_json::to_string_pretty(value)?.as_bytes())
}

/// A unique, create-only sibling avoids clobbering an old/unowned temp file
/// or a concurrent writer's staging bytes. The existing destination is not
/// touched until the completed data has been flushed and the rename succeeds.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, bytes, |tmp, dest| std::fs::rename(tmp, dest))
}

pub(crate) fn write_atomic_with(path: &Path, bytes: &[u8], replace: impl FnOnce(&Path, &Path) -> std::io::Result<()>) -> std::io::Result<()> {
    use std::{io::ErrorKind, sync::atomic::{AtomicU64, Ordering}};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    let name = path.file_name().ok_or_else(|| std::io::Error::new(ErrorKind::InvalidInput, "Missing file name"))?;
    let mut stage = None;
    for _ in 0..128 {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut tmp = name.to_os_string();
        tmp.push(format!(".tmp-{}-{n}", std::process::id()));
        let tmp = path.with_file_name(tmp);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => { stage = Some((tmp, f)); break; }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    let (tmp, mut f) = stage.ok_or_else(|| std::io::Error::new(ErrorKind::AlreadyExists, "No vacant staging name"))?;
    let written = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    let result = written.and_then(|_| replace(&tmp, path));
    if result.is_err() { let _ = std::fs::remove_file(&tmp); }
    result
}

#[cfg(test)]
mod safe_io_tests {
    use super::*;
    use std::io::{Error, ErrorKind};
    use std::sync::atomic::{AtomicU64, Ordering};
    fn scratch() -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!("smooth-io-safety-{}-{}", std::process::id(), NEXT.fetch_add(1,Ordering::Relaxed)));
        std::fs::create_dir(&p).unwrap(); p
    }
    #[test]
    fn missing_is_distinct_from_persistent_or_transient_read_failure() {
        assert_eq!(retry_bytes(|| Err(Error::from(ErrorKind::NotFound)), |_| {}).unwrap(), None);
        assert_eq!(retry_bytes(|| Err(Error::from(ErrorKind::PermissionDenied)), |_| {}).unwrap_err().kind(), ErrorKind::PermissionDenied);
        let mut calls = 0;
        let result = retry_bytes(|| { calls+=1; if calls==1 {Err(Error::from(ErrorKind::PermissionDenied))} else {Err(Error::from(ErrorKind::NotFound))} }, |_| {});
        assert_eq!(result.unwrap_err().kind(), ErrorKind::PermissionDenied);
        let mut calls=0;
        assert_eq!(retry_bytes(|| {calls+=1;if calls<3{Err(Error::from(ErrorKind::PermissionDenied))}else{Ok(vec![1,2,3])}}, |_| {}).unwrap(),Some(vec![1,2,3]));
    }
    #[test]
    fn unique_recovery_copies_and_atomic_destination_preservation() {
        let dir=scratch(); let p=dir.join("config.toml"); let old=b"old valid profile";
        std::fs::write(&p,old).unwrap(); let legacy=p.with_extension("tmp");std::fs::write(&legacy,b"unowned temp").unwrap();
        let original=p.with_extension("broken.toml");std::fs::write(&original,b"older backup").unwrap();
        backup_exact(&p,"broken.toml",old).unwrap();
        assert_eq!(std::fs::read(&original).unwrap(),b"older backup");
        assert_eq!(std::fs::read(dir.join("config.broken.toml.1")).unwrap(),old);
        assert!(write_atomic_with(&p,b"new profile",|tmp,dest| {
            assert_eq!(std::fs::read(tmp).unwrap(),b"new profile");assert_eq!(dest,p);
            Err(Error::from(ErrorKind::PermissionDenied))
        }).is_err());
        assert_eq!(std::fs::read(&p).unwrap(),old);assert_eq!(std::fs::read(&legacy).unwrap(),b"unowned temp");
        write_atomic(&p,b"new profile").unwrap();assert_eq!(std::fs::read(&p).unwrap(),b"new profile");
        assert_eq!(std::fs::read(&legacy).unwrap(),b"unowned temp");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// A timer that outlives a restart of the program.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeptTimer {
    pub total: i64,
    /// Milliseconds that were left when it was written down.
    pub left: i64,
    /// That moment, in seconds since 1970.
    pub at: i64,
    pub paused: bool,
    pub focus: bool,
}
impl KeptTimer {
    /// Milliseconds left now, if it still runs.
    pub fn now(&self, utc: i64) -> Option<i64> {
        let gone = if self.paused { 0 } else { utc.saturating_sub(self.at).max(0).saturating_mul(1000) };
        Some(self.left.saturating_sub(gone)).filter(|l| self.total > 0 && *l > 0)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Todo {
    pub text: String,
    pub done: bool,
    pub day: Date,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OwnEvent {
    pub title: String,
    pub start: i64,
    /// Missing in the old schema: midnight previously meant all-day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all_day: Option<bool>,
}
impl OwnEvent {
    pub fn on_day(title: String, day: Date, minutes: Option<i64>) -> Self {
        Self { title, start: day.at(minutes.unwrap_or(0)), all_day: Some(minutes.is_none()) }
    }
    pub fn is_all_day(&self) -> bool { self.all_day.unwrap_or(self.start.rem_euclid(crate::date::DAY)==0) }
    pub fn same_entry(&self, other: &Self) -> bool {
        self.start==other.start && self.title==other.title && self.is_all_day()==other.is_all_day()
    }
    pub fn valid_inbox(&self) -> bool {
        (0..253402300800).contains(&self.start) && !self.title.trim().is_empty()
            && self.title.chars().count()<=240 && !self.title.chars().any(char::is_control)
            && (!self.is_all_day() || self.start.rem_euclid(crate::date::DAY)==0)
    }
}
#[test]
fn local_calendar_legacy_and_explicit_midnight_are_distinct() {
    let day=Date::new(2026,12,24);
    let old:OwnEvent=serde_json::from_str(&format!(r#"{{"title":"Reset","start":{}}}"#,day.at(0))).unwrap();
    assert_eq!(old.all_day,None); assert!(old.is_all_day());
    assert!(!serde_json::to_string(&old).unwrap().contains("all_day"));
    let timed=OwnEvent::on_day("Reset".into(),day,Some(0)); let whole=OwnEvent::on_day("Reset".into(),day,None);
    assert_eq!(timed.start,old.start); assert!(!timed.is_all_day()); assert!(whole.is_all_day());
    assert!(old.same_entry(&whole)); assert!(!old.same_entry(&timed));
    for e in [timed,whole] {assert!(e.valid_inbox()); assert_eq!(serde_json::from_str::<OwnEvent>(&serde_json::to_string(&e).unwrap()).unwrap(),e);}
    assert!(!(OwnEvent{title:"X".into(),start:day.at(90),all_day:Some(true)}).valid_inbox());
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ScreenTime {
    /// Day → app → seconds.
    pub days: BTreeMap<String, BTreeMap<String, i64>>,
}

impl ScreenTime {
    pub fn add(&mut self, day: Date, app: &str, secs: i64) {
        *self.days.entry(day.key()).or_default().entry(app.to_string()).or_default() += secs;
        let oldest = day.add(-60).key();
        self.days.retain(|k, _| *k >= oldest);
    }
    pub fn total(&self, day: Date) -> i64 {
        self.days.get(&day.key()).map_or(0, |d| d.values().sum())
    }
    pub fn top(&self, day: Date, n: usize) -> Vec<(String, i64)> {
        let mut v: Vec<_> = self.days.get(&day.key()).into_iter().flatten().map(|(a, s)| (a.clone(), *s)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v.truncate(n);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_timer_goes_on() {
        let t = KeptTimer { total: 600, left: 90_000, at: 1000, paused: false, focus: true };
        assert_eq!((t.now(1002), t.now(990), t.now(1090)), (Some(88_000), Some(90_000), None));
        assert_eq!(KeptTimer { paused: true, ..t }.now(5000), Some(90_000));
        assert_eq!(KeptTimer::default().now(0), None);
    }
    #[test]
    fn broken_file_is_kept() {
        let p = std::env::temp_dir().join(format!("smooth-test-{}.json", std::process::id()));
        std::fs::write(&p, "{oops").unwrap();
        let v: Vec<Todo> = load(&p);
        assert!(v.is_empty() && p.with_extension("bad").exists());
        save(&p, &vec![Todo { text: "x".into(), done: true, day: Date::new(2026, 1, 2) }]).unwrap();
        assert_eq!(load::<Vec<Todo>>(&p).len(), 1);
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(p.with_extension("bad"));
    }
    #[test]
    fn reads_what_editors_write() {
        let p = std::env::temp_dir().join(format!("smooth-read-{}.txt", std::process::id()));
        let bad = p.with_extension("bad");
        assert_eq!(read(&p), None);
        for (bytes, text, kept) in [(&b"\xef\xbb\xbf\xc5\xbb"[..], "Ż", false), (b"\xff\xfe\x7b\x01a\0", "Ża", false), (b"a = \xaf", "a = \u{fffd}", true)] {
            std::fs::write(&p, bytes).unwrap();
            assert_eq!((read(&p).as_deref(), bad.exists()), (Some(text), kept));
        }
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&bad);
    }
    #[test]
    fn screen_time() {
        let mut s = ScreenTime::default();
        let d = Date::new(2026, 12, 24);
        s.add(d.add(-100), "Old", 5);
        s.add(d, "Edge", 60);
        s.add(d, "Notepad", 90);
        s.add(d, "Edge", 60);
        assert_eq!((s.total(d), s.top(d, 1)), (210, vec![("Edge".into(), 120)]));
        assert_eq!(s.days.len(), 1);
    }
}
