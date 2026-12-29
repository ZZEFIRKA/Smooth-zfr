//! One explicit local calendar preview. Source file handles stay on the worker;
//! only the parsed readonly event rows arrive at the UI.
use crate::jobs::{Link, Msg};
use smooth_core::{calendar_sync::Ticket, date::Date, i18n::tr, ics::Event};
use std::fs::{File, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;
use windows::core::{w, HSTRING, HRESULT};
use windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
};

pub enum Result {
    Canceled,
    Invalid,
    Loaded(Vec<Event>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action {
    version: u64,
    pub clear: bool,
}

#[derive(Default)]
pub struct Preview {
    pub events: Option<Vec<Event>>,
    pub busy: bool,
    version: u64,
}

impl Preview {
    pub fn action(&self, clear: bool) -> Option<Action> {
        (!self.busy && (!clear || self.events.is_some())).then_some(Action { version: self.version, clear })
    }
    pub fn current(&self, action: Action) -> bool { self.action(action.clear) == Some(action) }
    pub fn started(&mut self) {
        self.version = self.version.wrapping_add(1);
        self.busy = true;
    }
    pub fn finished(&mut self, events: Option<Vec<Event>>) {
        self.version = self.version.wrapping_add(1);
        self.busy = false;
        if let Some(events) = events { self.events = Some(events); }
    }
    pub fn clear(&mut self) {
        self.version = self.version.wrapping_add(1);
        self.events = None;
    }
}

pub fn choose(link: &Link, ticket: Ticket, owner: isize) {
    let title = tr("Choose a local calendar file");
    let id = ticket.id();
    let send = link.clone();
    if std::thread::Builder::new().name("local calendar".into()).stack_size(512 * 1024).spawn(move || {
        let result = std::panic::catch_unwind(|| {
            if !ticket.current() { return Result::Canceled; }
            match pick(owner,title,&ticket) {
                Ok(Some(path)) if ticket.current() => read(&path, &ticket).map_or(Result::Invalid, Result::Loaded),
                Ok(_) => Result::Canceled,
                Err(_) => Result::Invalid,
            }
        }).unwrap_or(Result::Invalid);
        send.send(Msg::LocalCalendar(id, result));
    }).is_err() {
        link.send(Msg::LocalCalendar(id, Result::Invalid));
    }
}

fn pick(owner:isize,title:&str,ticket:&Ticket)->windows::core::Result<Option<String>>{
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{*, Common::COMDLG_FILTERSPEC};
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
        struct Apartment;
        impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize(); } } }
        let _apartment = Apartment;
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST
            | FOS_NOCHANGEDIR | FOS_NODEREFERENCELINKS | FOS_DONTADDTORECENT)?;
        dialog.SetTitle(&HSTRING::from(title))?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("iCalendar (.ics)"), pszSpec: w!("*.ics") }])?;
        let Some(owner)=crate::headsetcontrol::picker_owner(owner).filter(|_|ticket.current())else{return Ok(None);};
        if let Err(e) = dialog.Show(Some(owner)) {
            return if e.code() == HRESULT::from_win32(1223) { Ok(None) } else { Err(e) };
        }
        Ok(Some(smooth_platform::util::take(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?)))
    }
}

#[path = "calendar_local_path.rs"]
mod local_path;
use local_path::{selected_parts,resolved_matches};

#[derive(PartialEq,Eq)]
struct HeldIdentity { volume:u64, id:[u8;16] }

/// The open handle, not a second path lookup, proves the selected object's
/// actual fixed-volume name, unique file identity and single physical link.
fn identity(file:&File,path:&std::path::Path,directory:bool)->Option<HeldIdentity>{
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{self, BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO, FileIdInfo};
    let meta=file.metadata().ok()?;
    if (if directory{!meta.is_dir()}else{!meta.is_file()})||meta.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT.0!=0{return None;}
    let handle=HANDLE(file.as_raw_handle() as _);
    let mut id=FILE_ID_INFO::default();
    let mut legacy=BY_HANDLE_FILE_INFORMATION::default();
    let mut canonical=vec![0u16;4104];
    let len=unsafe{
        FileSystem::GetFileInformationByHandleEx(handle,FileIdInfo,(&mut id as *mut FILE_ID_INFO).cast(),std::mem::size_of::<FILE_ID_INFO>() as u32).ok()?;
        FileSystem::GetFileInformationByHandle(handle,&mut legacy).ok()?;
        FileSystem::GetFinalPathNameByHandleW(handle,&mut canonical,Default::default()) as usize
    };
    if id.FileId.Identifier==[0;16]||(!directory&&legacy.nNumberOfLinks!=1)||len==0||len>=canonical.len(){return None;}
    let canonical=String::from_utf16(&canonical[..len]).ok()?;
    if !resolved_matches(path.to_str()?,&canonical){return None;}
    Some(HeldIdentity{volume:id.VolumeSerialNumber,id:id.FileId.Identifier})
}

fn read(path: &str, ticket: &Ticket) -> Option<Vec<Event>> {
    let (drive, parts) = selected_parts(path)?;
    if !ticket.current() || unsafe { GetDriveTypeW(&HSTRING::from(drive)) } != 3 { return None; }
    let mut path = PathBuf::from(drive);
    let directory=|p:&std::path::Path| OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0|FILE_FLAG_OPEN_REPARSE_POINT.0).open(p).ok();
    // Reject substituted drive aliases before any traversal. Retain the
    // canonical local root and each ancestor without write/delete sharing.
    let root=directory(&path)?;
    let root_proof=identity(&root,&path,true)?;
    let mut dirs=vec![(root,path.clone(),root_proof)];

    for (i, part) in parts.iter().enumerate() {
        if i + 1 == parts.len() { break; }
        path.push(part);
        if !ticket.current() { return None; }
        // Keep each exact ancestor opened read-only and without write/delete
        // sharing while resolving its child; never follow a redirect.
        let dir=directory(&path)?;
        let proof=identity(&dir,&path,true)?;
        if proof.volume!=dirs[0].2.volume{return None;}
        dirs.push((dir,path.clone(),proof));
    }
    path.push(parts.last()?);
    if !ticket.current() { return None; }
    let file = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(&path).ok()?;
    let proof=identity(&file,&path,false)?;
    if proof.volume!=dirs[0].2.volume||!ticket.current()
        || !dirs.iter().all(|(dir,path,old)|identity(dir,path,true).as_ref()==Some(old)){return None;}
    let before = file.metadata().ok()?;
    let today = Date::of(smooth_platform::util::local_now());
    let events = smooth_core::calendar_file::preview(&file, before.len(), today,
        &smooth_platform::util::to_local, || ticket.current())?;
    let after = file.metadata().ok()?;
    let unchanged=before.len()==after.len()&&before.modified().ok()?==after.modified().ok()?
        &&identity(&file,&path,false).as_ref()==Some(&proof)
        &&dirs.iter().all(|(dir,path,old)|identity(dir,path,true).as_ref()==Some(old));
    drop(dirs);
    (unchanged && ticket.current()).then_some(events)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clearing_and_replacing_do_not_restore_retired_or_failed_receipts() {
        let mut p = Preview::default();
        assert!(p.action(true).is_none());
        let initial = p.action(false).unwrap();
        p.started();
        assert!(!p.current(initial) && p.action(false).is_none());
        p.finished(Some(vec![]));
        let clear = p.action(true).unwrap();
        p.started();
        p.finished(None);
        assert!(p.events.is_some() && !p.current(clear));
        let clear = p.action(true).unwrap();
        assert!(p.current(clear));
        p.clear();
        assert!(p.events.is_none() && !p.current(clear));
    }
}
