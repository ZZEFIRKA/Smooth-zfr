//! A one-shot saved timer. Hold the same verified file object until startup
//! completes; a stale path check must not authorize deletion of a replacement.
use smooth_core::{owned_data, store::KeptTimer};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    os::windows::{fs::{MetadataExt, OpenOptionsExt}, io::AsRawHandle},
    path::Path,
    time::Duration,
};
use windows::Win32::{
    Foundation::{GENERIC_READ, HANDLE},
    Storage::FileSystem::{
        DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ, FileDispositionInfo, SetFileInformationByHandle,
    },
};

// The real timer has only five scalar fields. Bound corrupted input before
// allocating or parsing it; leave oversized data exactly where it was.
const MAX_BYTES: u64 = 64 * 1024;

pub(crate) struct Snapshot {
    pub timer: KeptTimer,
    file: File,
    consume: bool,
}

impl Snapshot {
    pub fn load(path: &Path, consume: bool) -> io::Result<Option<Self>> {
        let mut failure = None;
        for delay in [0, 50, 150, 400, 900] {
            std::thread::sleep(Duration::from_millis(delay));
            match Self::open(path, consume) {
                Ok(Some(s)) => return Ok(Some(s)),
                Ok(None) if failure.is_none() => return Ok(None),
                Ok(None) => {} // disappearing after an error is still ambiguous
                Err(e) => failure = Some(e),
            }
        }
        Err(failure.unwrap_or_else(||io::Error::other("Unresolved timer read")))
    }

    fn open(path: &Path, consume: bool) -> io::Result<Option<Self>> {
        let mut opt = OpenOptions::new();
        opt.read(true).share_mode(FILE_SHARE_READ.0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
        if consume { opt.access_mode(GENERIC_READ.0 | DELETE.0); }
        let mut file = match opt.open(path) {
            Ok(f) => f,
            Err(e) if e.kind()==io::ErrorKind::NotFound => match std::fs::symlink_metadata(path) {
                Err(e) if e.kind()==io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e),
                Ok(_) => return Err(io::Error::new(io::ErrorKind::InvalidData,"Unreadable saved timer")),
            },
            Err(e) => return Err(e),
        };
        // No symlink/reparse, directory or competing writer/delete handle can
        // be accepted. All later removal is on this particular object.
        let meta = file.metadata()?;
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 || meta.len()>MAX_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData,"Invalid saved timer file"));
        }
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        (&mut file).take(MAX_BYTES+1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != meta.len() {
            return Err(io::Error::new(io::ErrorKind::InvalidData,"Incomplete saved timer read"));
        }
        Ok(Some(Self { timer:owned_data::parse_snapshot(bytes)?, file, consume }))
    }

    /// Only a normal launch consumes the snapshot. If marking this exact
    /// handle for deletion fails, dropping it leaves the timer on disk.
    pub fn finish(self) -> io::Result<()> {
        if !self.consume { return Ok(()); }
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        unsafe {
            SetFileInformationByHandle(HANDLE(self.file.as_raw_handle()), FileDispositionInfo,
                (&info as *const FILE_DISPOSITION_INFO).cast(), size_of::<FILE_DISPOSITION_INFO>() as u32)
                .map_err(io::Error::other)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_saved_timer_is_read_only_in_preview_and_consumed_only_by_its_handle() {
        let dir=std::env::temp_dir().join(format!("smooth-timer-lease-{}",std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path=dir.join(owned_data::Kind::Timer.file());
        assert!(Snapshot::load(&path,true).unwrap().is_none());
        let kept=KeptTimer{total:60,left:42000,at:1234,paused:true,focus:false};
        smooth_core::store::save(&path,&kept).unwrap();
        let bytes=std::fs::read(&path).unwrap();
        let read=Snapshot::load(&path,false).unwrap().unwrap();
        assert_eq!(read.timer,kept);read.finish().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(),bytes);
        // A lock without share access must not turn an existing timer into
        // a default timer, and must not rename or delete anything.
        let locked=OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        assert!(Snapshot::load(&path,true).is_err());drop(locked);
        assert_eq!(std::fs::read(&path).unwrap(),bytes);
        let exact=Snapshot::load(&path,true).unwrap().unwrap();
        assert_eq!(exact.timer,kept);
        assert!(std::fs::remove_file(&path).is_err());
        assert!(std::fs::write(&path,b"replacement").is_err());
        exact.finish().unwrap();assert!(!path.exists());
        let invalid=b"{broken";
        std::fs::write(&path,invalid).unwrap();
        assert!(Snapshot::load(&path,true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(),invalid);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(),1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
