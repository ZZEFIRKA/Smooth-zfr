//! Session restore stores only catalog IDs. Never replay a command line or open a saved path.
use crate::{
    app::{file, App},
    state::{Pill, State},
    views::topic,
};
use smooth_core::{i18n::tr, owned_data, store};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    os::windows::{fs::{MetadataExt, OpenOptionsExt}, io::AsRawHandle},
    path::Path,
};
use windows::Win32::{
    Foundation::{GENERIC_READ, HANDLE},
    Storage::FileSystem::{self, BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_SHARE_READ,
        FileDispositionInfo, FileIdInfo},
};
use smooth_platform::{apps, util};

const FILE: &str = "previous-session.json";
const MAX: usize = 48;
const MAX_BYTES: u64 = 128 * 1024;

// A checked snapshot is separate from the filtered list shown on the bar.
// A busy, corrupt, replaced or ambiguous file is not an empty session.
#[derive(PartialEq, Eq)]
struct Receipt {
    volume: u64,
    id: [u8; 16],
    raw: Vec<u8>,
}
struct Snapshot {
    held: File,
    receipt: Receipt,
    ids: Vec<String>,
}
#[derive(Default)]
pub struct Session {
    checked: bool,
    retry: bool,
    revision: u64,
    receipt: Option<Receipt>,
    pub ids: Vec<String>,
}
fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 512 && !id.contains([':', '/', '\\', '"']) && !id.chars().any(char::is_control) && !id.starts_with('.')
}
impl Session {
    pub fn revision(&self) -> u64 { self.revision }
    fn current(&self, revision: u64) -> bool {
        self.checked && revision!=u64::MAX && self.revision == revision && self.receipt.is_some() && !self.ids.is_empty()
    }
    fn retire(&mut self, retry: bool) {
        let revision=self.revision.saturating_add(1);
        *self = Self { revision, retry:retry&&revision!=u64::MAX, ..Default::default() };
    }
}
/// Same typed availability for pointer, keyboard, accessibility and final
/// dispatch. An incomplete catalogue must not consume a saved session.
pub(crate) fn available(st:&State,revision:u64)->bool {
    st.cfg.general.resume_apps&&!st.catalog_partial&&st.resume.current(revision)&&st.pill()==Pill::Resume
}
fn invalid() -> io::Error { io::Error::from(io::ErrorKind::InvalidData) }
fn decode(raw: Vec<u8>) -> io::Result<Vec<String>> {
    if raw.len() as u64 > MAX_BYTES { return Err(invalid()); }
    let ids: Vec<String> = owned_data::parse_snapshot(raw)?;
    // Do not recover a partially malformed list as if its missing entries had
    // never existed. Old valid lists (including strict UTF-16) stay readable.
    if ids.len() > MAX || ids.iter().any(|id| !safe_id(id)) { return Err(invalid()); }
    Ok(ids)
}
fn snapshot(path: &Path, consume: bool) -> io::Result<Option<Snapshot>> {
    let mut opt = OpenOptions::new();
    opt.read(true).share_mode(FILE_SHARE_READ.0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
    if consume { opt.access_mode(GENERIC_READ.0 | DELETE.0); }
    let mut held = match opt.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
            Ok(_) => return Err(invalid()),
        },
        Err(e) => return Err(e),
    };
    let meta = held.metadata()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 || meta.len() > MAX_BYTES {
        return Err(invalid());
    }
    let handle = HANDLE(held.as_raw_handle());
    let mut identity = FILE_ID_INFO::default();
    let mut legacy = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        FileSystem::GetFileInformationByHandleEx(handle, FileIdInfo, (&mut identity as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32).map_err(io::Error::other)?;
        FileSystem::GetFileInformationByHandle(handle, &mut legacy).map_err(io::Error::other)?;
    }
    if legacy.nNumberOfLinks != 1 || identity.FileId.Identifier == [0;16] { return Err(invalid()); }
    let mut raw = Vec::with_capacity(meta.len() as usize);
    (&mut held).take(MAX_BYTES + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 != meta.len() { return Err(invalid()); }
    let ids = decode(raw.clone())?;
    Ok(Some(Snapshot { held, receipt: Receipt {
        volume: identity.VolumeSerialNumber, id: identity.FileId.Identifier, raw,
    }, ids }))
}

/// The exact one-shot record is marked for removal by its held handle only.
/// A changed receipt (even the same bytes in a replacement file) retires the
/// offer without touching either record; failures do not launch anything.
fn consume_current(path: &Path, expected: &Receipt) -> io::Result<bool> {
    let Some(s) = snapshot(path, true)? else { return Ok(false); };
    if &s.receipt != expected { return Ok(false); }
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe {
        FileSystem::SetFileInformationByHandle(HANDLE(s.held.as_raw_handle()), FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(), size_of::<FILE_DISPOSITION_INFO>() as u32)
            .map_err(io::Error::other)?;
    }
    Ok(true)
}

/// Normal single-instance shutdown still writes the same JSON list with the
/// owned atomic writer. Recheck the previously accepted bytes and identity;
/// no unsafe-read/default or changed record authorizes publication. This is
/// not a cross-process compare-and-swap against an external concurrent rename.
fn save_current(path: &Path, expected: Option<&Receipt>, ids: &[String]) -> io::Result<()> {
    let current = snapshot(path, false)?;
    if current.as_ref().map(|s|&s.receipt) != expected { return Err(invalid()); }
    drop(current);
    store::save(path, &ids)
}

fn valid(st: &State, id: &str) -> bool {
    safe_id(id) && st.catalog_id_unambiguous(id) && st.app(id).is_some_and(|app| !st.browser_profiles.claimed(id) && (app.target.is_empty() || app.target.to_ascii_lowercase().ends_with(".exe")))
}
fn live(st: &State, id: &str) -> bool {
    st.tasks.iter().any(|t| t.id == id && !t.windows.is_empty())
}
impl App {
    fn session_failure(&mut self) {
        self.say(tr("Previous session not changed"), tr("Could not safely read or save the previous session. Try again later."));
    }
    pub fn save_session(&mut self) {
        if self.run.hands_off || self.run.trial || !self.st.cfg.general.resume_apps || self.st.catalog_partial {
            return;
        }
        let ids: Vec<_> = self.st.tasks.iter().filter(|t| !t.windows.is_empty() && valid(&self.st, &t.id)).take(MAX).map(|t| t.id.clone()).collect();
        if !self.st.resume.checked || save_current(&file(FILE), self.st.resume.receipt.as_ref(), &ids).is_err() {
            // Ending may close the UI before the notice is visible. Still make
            // the failure explicit, with no identity, file contents or path.
            eprintln!("Previous session was not saved; existing data preserved");
            self.session_failure();
        }
    }
    pub fn offer_session(&mut self) {
        if self.run.hands_off || self.run.trial || self.st.resume.checked || !self.st.cfg.general.resume_apps || self.st.catalog_partial {
            return;
        }
        let Some(revision)=self.st.resume.revision.checked_add(1).filter(|r|*r!=u64::MAX)else{
            self.st.resume.retire(false);self.dirty|=topic::PILL;return;
        };
        let read = match snapshot(&file(FILE), false) {
            Ok(read) => read,
            Err(_) => {
                let first = !self.st.resume.retry;
                self.st.resume.retry = true;
                if first { self.session_failure(); }
                return;
            }
        };
        self.st.resume.checked = true;
        self.st.resume.retry = false;
        self.st.resume.revision = revision;
        if let Some(s) = read {
            self.st.resume.receipt = Some(s.receipt);
            for id in s.ids {
                if valid(&self.st, &id) && !live(&self.st, &id) && !self.st.resume.ids.contains(&id) {
                    self.st.resume.ids.push(id);
                }
            }
        } else { self.st.resume.receipt = None; }
        self.dirty |= topic::PILL;
    }
    pub fn retry_session(&mut self) {
        // Only a failed, real catalogue-driven read or retired receipt can
        // use the existing minute tick. No initial/disabled background probe.
        if self.st.resume.retry { self.offer_session(); }
    }
    pub fn clear_session(&mut self) {
        let old = std::mem::take(&mut self.st.resume);
        self.st.resume.revision = old.revision.saturating_add(1);
        if !self.run.hands_off && !self.run.trial {
            if let Some(expected) = &old.receipt {
                match consume_current(&file(FILE), expected) {
                    Ok(true) => self.st.resume.checked = true,
                    _ => { self.st.resume.retry = self.st.resume.revision!=u64::MAX; self.session_failure(); }
                }
            } else {
                // No exact proof of an existing record: disabling is still
                // immediate, but cannot overwrite/delete unknown saved data.
                self.st.resume.checked = old.checked;
                self.st.resume.retry = old.retry&&self.st.resume.revision!=u64::MAX;
            }
        }
        self.dirty |= topic::PILL;
    }
    pub fn answer_session(&mut self, yes: bool, revision:u64, at:crate::acts::At) {
        use crate::state::{Act, What};
        use crate::overlay::{Side, Slot};
        use smooth_core::config::Island;
        if self.run.hands_off || self.run.trial || !available(&self.st,revision)
            ||at.slot!=Slot::Bar(Island::Pill)||self.st.display_profiles.pending(){return;}
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&s.side!=Side::Gone&&s.side.shows(Island::Pill))else{return;};
        let visible=|h|unsafe{windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(util::hwnd(h)).as_bool()};
        if !visible(screen.show)||!visible(screen.input){return;}
        let Some(surface)=screen.surface(at.slot).filter(|s|s.what==What::Island(Island::Pill))else{return;};
        if !surface.page.order().into_iter().any(|place|{
            surface.page.spot(place).is_some_and(|s|matches!(s.act,Act::RestoreApps(on,v) if on==yes&&v==revision))
                &&surface.page.place(place).is_some_and(|r|r.offset(surface.rect.x,surface.rect.y)==at.from)
        }){return;}
        let Some(expected) = &self.st.resume.receipt else { return; };
        match consume_current(&file(FILE), expected) {
            Ok(true) => {},
            Ok(false) => {
                // Externally replaced record: retire this offer, never use its
                // old identities, then reread on the existing demand.
                self.st.resume.retire(true);
                self.dirty |= topic::PILL | topic::VIEW;
                self.session_failure();
                return;
            }
            Err(_) => { self.session_failure(); return; }
        }
        // The verified one-shot record was actually consumed before queueing
        // discovery. A busy file and a second click cannot enqueue the batch.
        let ids = std::mem::take(&mut self.st.resume.ids);
        self.st.resume.retire(false);
        self.st.resume.checked = true;
        self.dirty |= topic::PILL | topic::VIEW;
        if !yes { return; }
        let queue: Vec<_> = ids.iter().filter(|id| valid(&self.st, id) && !live(&self.st, id)).filter_map(|id| self.st.app(id).cloned()).collect();
        if !queue.is_empty() {
            util::thread("restore missing apps", move || apps::restore_missing(queue));
        }
    }
}
#[test]
fn rejects_commands_and_direct_paths() {
    for id in ["", "steam:123", "file://host/a", r"C:\a.exe", r"..\file", "https://example.test", "a\ncmd"] {
        assert!(!safe_id(id));
    }
    assert!(safe_id("Example.Identity_123!App"));
}

#[test]
fn resume_decode_rejects_partial_and_retired_receipts() {
    assert_eq!(decode(br#"["App.Identity"]"#.to_vec()).unwrap(),vec!["App.Identity"]);
    assert!(decode(br#"["App.Identity",null]"#.to_vec()).is_err());
    assert!(decode(br#"["App.Identity","https://example.test/"]"#.to_vec()).is_err());
    assert!(decode(serde_json::to_vec(&vec!["App.Identity";MAX+1]).unwrap()).is_err());
    assert!(decode(vec![b' ';MAX_BYTES as usize+1]).is_err());
    let mut state=Session{checked:true, revision:1, receipt:Some(Receipt{volume:1,id:[1;16],raw:vec![]}), ids:vec!["App.Identity".into()], retry:false};
    assert!(state.current(1));state.retire(true);
    assert!(!state.current(1)&&state.retry&&!state.checked&&state.ids.is_empty());
    state.checked=true;state.receipt=Some(Receipt{volume:1,id:[2;16],raw:vec![]});state.ids.push("Replacement.Identity".into());
    assert!(!state.current(1)&&state.current(2));
    state.revision=u64::MAX-1;state.retire(true);
    assert_eq!(state.revision,u64::MAX);assert!(!state.retry&&!state.current(u64::MAX));
    state.retire(true);assert_eq!(state.revision,u64::MAX);assert!(!state.retry);
}

#[test]
fn resume_yes_no_receipts_bind_pointer_keyboard_and_uia_to_the_original_offer(){
    use crate::{overlay::Slot,search_identity::{pointer_key,keyboard_key},state::Act,ui::{Role,Spot},uia::{Ask,spot_key}};
    use smooth_core::{config::{Config,Island,Lang},rect};
    use smooth_platform::util::SystemLook;
    let mut cfg=Config::default();cfg.general.resume_apps=true;
    let mut st=State::new(cfg,SystemLook{dark:true,transparency:false,animations:false,h24:true,language:Lang::En});
    let receipt=|id|Receipt{volume:1,id:[id;16],raw:vec![]};
    st.resume=Session{checked:true,retry:false,revision:7,receipt:Some(receipt(1)),ids:vec!["App.Identity".into()]};
    let spot=|yes,revision|Spot{native_tray:None,group_click:None,r:rect(0.,0.,50.,30.),act:Act::RestoreApps(yes,revision),alt:Act::None,
        label:(if yes{"Yes"}else{"No"}).into(),detail:String::new(),role:Role::Button,glow:None,value:0.,tip:None,drag:None,status:None,take:None,pic:None};
    let slot=Slot::Bar(Island::Pill);let old=spot(true,7);let no=spot(false,7);
    assert!(available(&st,7)&&crate::ui::action_available(&st,&old.act));
    let pointer=pointer_key(&st,1,slot,&old,None).unwrap();
    let keyboard=keyboard_key(&st,1,slot,&old,None).unwrap();
    let uia=spot_key(&st,1,slot,&old,None).unwrap();
    let queued=Ask::Press(Some(uia),Role::Button);
    assert!(!queued.matches(&spot_key(&st,1,slot,&no,None),Role::Button));
    st.resume.retire(true);
    assert!(!available(&st,7)&&!crate::ui::action_available(&st,&old.act));
    st.resume.checked=true;st.resume.receipt=Some(receipt(2));st.resume.ids.push("Replacement.Identity".into());
    let new=spot(true,st.resume.revision());assert_eq!(old.label,new.label);
    assert_ne!(Some(pointer),pointer_key(&st,1,slot,&new,None));
    assert_ne!(Some(keyboard),keyboard_key(&st,1,slot,&new,None));
    assert!(!queued.matches(&spot_key(&st,1,slot,&new,None),Role::Button));
    assert!(!crate::ui::action_available(&st,&old.act)&&crate::ui::action_available(&st,&new.act));
    st.catalog_partial=true;assert!(!crate::ui::action_available(&st,&new.act));
    st.catalog_partial=false;st.cfg.general.resume_apps=false;assert!(!crate::ui::action_available(&st,&new.act));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, sync::atomic::{AtomicU64, Ordering}};
    fn scratch() -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!("smooth-resume-checked-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&p).unwrap(); p
    }
    #[test]
    fn busy_corrupt_and_partial_resume_are_neither_defaulted_nor_written() {
        let dir = scratch(); let path = dir.join(FILE);
        assert!(snapshot(&path,false).unwrap().is_none());
        let valid = br#"["App.Identity"]"#;
        fs::write(&path,valid).unwrap();
        let expected = snapshot(&path,false).unwrap().unwrap().receipt;
        assert_eq!(expected.raw,valid);
        let lock=OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        assert!(snapshot(&path,false).is_err());
        assert!(consume_current(&path,&expected).is_err());
        assert!(save_current(&path,Some(&expected),&[]).is_err());
        drop(lock);
        assert_eq!(fs::read(&path).unwrap(),valid);
        for malformed in [b"[".as_slice(), b"[\"App.Identity\",17]", b"[\"App.Identity\",\"https://example.test/\"]", b"\xff\xfe[\x00]"] {
            fs::write(&path,malformed).unwrap();
            assert!(snapshot(&path,false).is_err());
            assert!(consume_current(&path,&expected).is_err());
            assert!(save_current(&path,Some(&expected),&[]).is_err());
            assert_eq!(fs::read(&path).unwrap(),malformed);
            assert_eq!(fs::read_dir(&dir).unwrap().count(),1);
        }
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn resume_consumes_only_current_held_identity_then_saves_normally() {
        let dir = scratch(); let path = dir.join(FILE);
        let active = vec!["App.Identity".to_string()];
        save_current(&path,None,&active).unwrap();
        let expected = snapshot(&path,false).unwrap().unwrap().receipt;
        let replacement = dir.join("replacement.json");
        fs::write(&replacement,&expected.raw).unwrap();
        std::fs::rename(&replacement,&path).unwrap();
        assert!(!consume_current(&path,&expected).unwrap());
        assert!(save_current(&path,Some(&expected),&[]).is_err());
        assert!(save_current(&path,None,&[]).is_err());
        assert_eq!(fs::read(&path).unwrap(),expected.raw);
        let fresh=snapshot(&path,false).unwrap().unwrap().receipt;
        save_current(&path,Some(&fresh),&active).unwrap();
        let Snapshot { held, receipt: current, ids } = snapshot(&path,false).unwrap().unwrap();
        assert_eq!(ids,active);
        drop(held); // deletion must acquire its own exact read/delete handle.
        assert!(consume_current(&path,&current).unwrap());
        assert!(!consume_current(&path,&current).unwrap());
        assert!(!path.exists());
        save_current(&path,None,&active).unwrap();
        assert_eq!(snapshot(&path,false).unwrap().unwrap().ids,active);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn valid_utf16_resume_is_read_without_rewriting() {
        let dir = scratch(); let path = dir.join(FILE);
        let mut raw=vec![0xff,0xfe];
        raw.extend("[\"App.Identity\"]".encode_utf16().flat_map(u16::to_le_bytes));
        fs::write(&path,&raw).unwrap();
        let snap=snapshot(&path,false).unwrap().unwrap();
        assert_eq!(snap.ids,vec!["App.Identity"]);
        assert_eq!(snap.receipt.raw,raw); drop(snap);
        assert_eq!(fs::read(&path).unwrap(),raw);
        fs::remove_dir_all(dir).unwrap();
    }
}
