//! Checked startup reads for mutable user records. A default is safe only
//! after a genuine missing-file result, not an unreadable or malformed store.
use crate::{ics::HiddenEvent, stash::Stash, store::{self, OwnEvent, ReadText, ScreenTime, Todo}};
use serde::de::DeserializeOwned;
use std::{collections::HashMap, io, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Todos, Events, HiddenEvents, Stash, Screen, Opens, Timer }

impl Kind {
    pub const fn file(self) -> &'static str {
        match self {
            Self::Todos => "todos.json", Self::Events => "events.json",
            Self::HiddenEvents => "hidden-calendar-events.json", Self::Stash => "stash.json",
            Self::Screen => "screen.json", Self::Opens => "opens.json", Self::Timer => "timer.json",
        }
    }
    pub const fn label(self) -> &'static str {
        match self {
            Self::Todos => "To-do list", Self::Events => "Local calendar",
            Self::HiddenEvents => "Hidden calendar events", Self::Stash => "Clipboard history",
            Self::Screen => "Screen time", Self::Opens => "App usage", Self::Timer => "Saved timer",
        }
    }
}

#[derive(Default)]
pub struct OwnedData {
    pub todos: Vec<Todo>,
    pub own: Vec<OwnEvent>,
    pub hidden_events: Vec<HiddenEvent>,
    pub stash: Stash,
    pub screen: ScreenTime,
    pub opens: HashMap<String, u64>,
}

fn parse<T: DeserializeOwned>(read: ReadText) -> io::Result<T> {
    if read.bad_encoding { return Err(io::Error::new(io::ErrorKind::InvalidData, "Invalid JSON encoding")); }
    // Never include the raw data or decoder diagnostic in a startup notice.
    serde_json::from_str(&read.text).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Invalid user JSON"))
}

/// The timer has a held Windows file handle; decode those same exact bytes,
/// with the same strict UTF-8/UTF-16 handling as the other checked stores.
pub fn parse_snapshot<T: DeserializeOwned>(raw: Vec<u8>) -> io::Result<T> {
    parse(store::decode_text(raw))
}

/// Reuse the 1.8.3 JSON types without starting any process or writer.
pub fn downgrade_store(kind: Kind, raw: Vec<u8>) -> io::Result<()> {
    use serde::Serialize;
    fn preserved(old: &serde_json::Value, again: &serde_json::Value) -> bool {
        use serde_json::Value::{Array, Object};
        match (old, again) {
            (Object(a), Object(b)) => a.iter().all(|(k, v)| b.get(k).is_some_and(|got| preserved(v, got))),
            (Array(a), Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(v, got)| preserved(v, got)),
            _ => old == again,
        }
    }
    fn checked<T: DeserializeOwned + Serialize>(kind: Kind, raw: Vec<u8>) -> io::Result<()> {
        let read = store::decode_text(raw);
        let invalid = || io::Error::from(io::ErrorKind::InvalidData);
        if read.bad_encoding { return Err(invalid()); }
        let original: serde_json::Value = serde_json::from_str(&read.text).map_err(|_| invalid())?;
        if !crate::rollback_schema_183::owned(kind, &original) { return Err(invalid()); }
        let typed: T = serde_json::from_str(&read.text).map_err(|_| invalid())?;
        let again = serde_json::to_value(typed).map_err(|_| invalid())?;
        if preserved(&original, &again) { Ok(()) } else { Err(invalid()) }
    }
    match kind {
        Kind::Todos => checked::<Vec<Todo>>(kind, raw),
        Kind::Events => checked::<Vec<OwnEvent>>(kind, raw),
        Kind::HiddenEvents => checked::<Vec<HiddenEvent>>(kind, raw),
        Kind::Stash => checked::<Stash>(kind, raw),
        Kind::Screen => checked::<ScreenTime>(kind, raw),
        Kind::Opens => checked::<HashMap<String, u64>>(kind, raw),
        Kind::Timer => checked::<store::KeptTimer>(kind, raw),
    }
}

impl OwnedData {
    pub fn load(root: &Path) -> Result<Self, Kind> {
        Self::load_with(|kind| store::read_checked(&root.join(kind.file())))
    }

    fn load_with(mut read: impl FnMut(Kind) -> io::Result<Option<ReadText>>) -> Result<Self, Kind> {
        fn one<T: DeserializeOwned + Default>(
            read: &mut impl FnMut(Kind) -> io::Result<Option<ReadText>>, kind: Kind,
        ) -> Result<T, Kind> {
            match read(kind).map_err(|_| kind)? {
                Some(raw) => parse(raw).map_err(|_| kind),
                None => Ok(T::default()),
            }
        }
        // Nothing is published or written if *any* required startup read
        // fails. Callers must finish this gate before starting writers.
        Ok(Self {
            todos: one(&mut read, Kind::Todos)?,
            own: one(&mut read, Kind::Events)?,
            hidden_events: one(&mut read, Kind::HiddenEvents)?,
            stash: one(&mut read, Kind::Stash)?,
            screen: one(&mut read, Kind::Screen)?,
            opens: one(&mut read, Kind::Opens)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{date::Date, stash::StashKind, store::KeptTimer};
    use std::{fs, sync::atomic::{AtomicU64, Ordering}};
    const KINDS: [Kind; 6] = [Kind::Todos, Kind::Events, Kind::HiddenEvents, Kind::Stash, Kind::Screen, Kind::Opens];
    fn scratch() -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!("smooth-data-preflight-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
        fs::create_dir(&p).unwrap(); p
    }
    #[test]
    fn downgrade_refuses_sealed_and_lossy_stores_without_converting() {
        let sealed = b"Smooth sealed 1\nsynthetic sealed payload";
        assert!(downgrade_store(Kind::Stash, sealed.to_vec()).is_err());
        let ordinary = serde_json::to_vec(&Stash::default()).unwrap();
        assert!(downgrade_store(Kind::Stash, ordinary).is_ok());
        let future = br#"{"items":[],"next":1,"format":2}"#;
        assert!(downgrade_store(Kind::Stash, future.to_vec()).is_err());
        let lossy = br#"[{"title":"Test","start":100,"all_day":null,"new_field":true}]"#;
        assert!(downgrade_store(Kind::Events, lossy.to_vec()).is_err());
        assert!(downgrade_store(Kind::Events, br#"[{"title":"Test","start":100}]"#.to_vec()).is_ok());
        let new_timer = br#"{"total":1000,"left":1000,"at":100,"paused":false,"focus":false,"lap":1}"#;
        assert!(downgrade_store(Kind::Timer, new_timer.to_vec()).is_err());
        assert!(downgrade_store(Kind::Timer, serde_json::to_vec(&KeptTimer::default()).unwrap()).is_ok());
    }
    #[test]
    fn genuine_missing_then_valid_stores_load_without_writes() {
        let dir=scratch(); let day=Date::new(2027,1,2);
        let fresh=OwnedData::load(&dir).unwrap();
        assert!(fresh.todos.is_empty() && fresh.own.is_empty() && fresh.stash.items.is_empty());
        assert_eq!(fs::read_dir(&dir).unwrap().count(),0);
        store::save(&dir.join(Kind::Todos.file()), &vec![Todo{text:"Task".into(),done:false,day}]).unwrap();
        store::save(&dir.join(Kind::Events.file()), &vec![OwnEvent::on_day("Appointment".into(),day,Some(600))]).unwrap();
        store::save(&dir.join(Kind::HiddenEvents.file()), &Vec::<HiddenEvent>::new()).unwrap();
        let mut stash=Stash::default();stash.push(StashKind::Text("Remember".into()),1,None);
        store::save(&dir.join(Kind::Stash.file()),&stash).unwrap();
        let mut screen=ScreenTime::default();screen.add(day,"App",60);
        store::save(&dir.join(Kind::Screen.file()),&screen).unwrap();
        store::save(&dir.join(Kind::Opens.file()),&HashMap::from([("App",3u64)])).unwrap();
        let bytes:Vec<_>=KINDS.iter().map(|k|fs::read(dir.join(k.file())).unwrap()).collect();
        let data=OwnedData::load(&dir).unwrap();
        assert_eq!((data.todos[0].text.as_str(),data.own[0].title.as_str()),("Task","Appointment"));
        assert_eq!(data.stash.items.len(),1);assert_eq!(data.screen.total(day),60);assert_eq!(data.opens["App"],3);
        for(k,b)in KINDS.iter().zip(bytes){assert_eq!(fs::read(dir.join(k.file())).unwrap(),b);}
        assert_eq!(fs::read_dir(&dir).unwrap().count(),6);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn every_unavailable_store_aborts_without_publishing_defaults() {
        // Inject the *final* result after the checked read's bounded retry.
        // A subsequent invocation can load the intact records after a lock
        // releases; the failed one never receives a state to save or import.
        for unavailable in KINDS {
            let mut attempted=vec![];
            let result=OwnedData::load_with(|kind|{
                attempted.push(kind);
                if kind==unavailable {Err(io::Error::from(io::ErrorKind::PermissionDenied))} else {Ok(None)}
            });
            assert_eq!(result.err(),Some(unavailable));
            assert_eq!(attempted.last(),Some(&unavailable));
            assert!(OwnedData::load_with(|_|Ok(None)).is_ok());
        }
    }
    #[test]
    fn invalid_json_or_encoding_preserves_original_and_inbox() {
        let dir=scratch();let queue=dir.join("calendar-inbox");fs::create_dir(&queue).unwrap();
        let queued=queue.join("request.json");let request=br#"{"title":"New","start":1800000000}"#;
        fs::write(&queued,request).unwrap();
        for kind in KINDS {
            let path=dir.join(kind.file());
            // Invalid JSON, valid JSON of a wrong shape, invalid UTF-8,
            // and an odd-length UTF-16 file.
            for invalid in [&b"\x7b"[..], &b"null"[..], &b"\"\xff\""[..], &b"\xff\xfe[\0]\0\x00"[..]] {
                fs::write(&path,invalid).unwrap();
                assert_eq!(OwnedData::load(&dir).err(),Some(kind));
                assert_eq!(fs::read(&path).unwrap(),invalid);
                assert_eq!(fs::read(&queued).unwrap(),request);
                assert_eq!(fs::read_dir(&dir).unwrap().count(),2);
                assert_eq!(fs::read_dir(&queue).unwrap().count(),1);
            }
            fs::remove_file(&path).unwrap();
        }
        // The old lossy reader would successfully deserialize this
        // damaged string into a replacement character and later resave it.
        let path=dir.join(Kind::Events.file());
        let damaged=b"[{\"title\":\"a\xffb\",\"start\":1800000000}]";
        fs::write(&path,damaged).unwrap();
        assert!(serde_json::from_str::<Vec<OwnEvent>>(&String::from_utf8_lossy(damaged)).is_ok());
        assert_eq!(OwnedData::load(&dir).err(),Some(Kind::Events));
        assert_eq!(fs::read(&path).unwrap(),damaged);
        fs::remove_dir_all(dir).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn transient_unreadable_existing_events_are_not_moved_or_defaulted() {
        use std::os::unix::fs::PermissionsExt;
        let dir=scratch();let path=dir.join(Kind::Events.file());
        let original=br#"[{"title":"Existing","start":1800000000}]"#;
        fs::write(&path,original).unwrap();
        fs::set_permissions(&path,fs::Permissions::from_mode(0)).unwrap();
        if fs::read(&path).is_err(){
            assert_eq!(OwnedData::load(&dir).err(),Some(Kind::Events));
            assert!(path.exists());assert!(!path.with_extension("bad").exists());
        } // injected final PermissionDenied above also covers privileged test runners.
        fs::set_permissions(&path,fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(fs::read(&path).unwrap(),original);
        assert_eq!(OwnedData::load(&dir).unwrap().own[0].title,"Existing");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn locked_snapshot_decoder_requires_exact_valid_text_and_timer_math_is_bounded() {
        let json=r#"{"total":60,"left":43000,"at":1234,"paused":true,"focus":false}"#;
        let mut utf16=vec![0xff,0xfe];utf16.extend(json.encode_utf16().flat_map(u16::to_le_bytes));
        let kept:KeptTimer=parse_snapshot(utf16.clone()).unwrap();
        assert_eq!(kept.now(9999),Some(43000));
        utf16.push(0);
        assert!(parse_snapshot::<KeptTimer>(utf16).is_err());
        assert!(parse_snapshot::<KeptTimer>(b"bad".to_vec()).is_err());
        assert_eq!(KeptTimer{total:3,left:5,at:i64::MIN,paused:false,focus:false}.now(i64::MAX),None);
    }
}
