use smooth_core::{config::Lang, i18n, store};
use smooth_platform::util;
use std::io;

const IMAGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/SmoothNotes.exe"));
pub fn available() -> bool {
    !IMAGE.is_empty()
}
pub fn open(choose: bool) -> io::Result<()> {
    if !available() {
        return Err(io::Error::other("Notes unavailable"));
    }
    let root = util::data_dir();
    let dir = root.join("tools").join(env!("CARGO_PKG_VERSION"));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("SmoothNotes.exe");
    if std::fs::read(&path).ok().as_deref() != Some(IMAGE) {
        store::write_atomic(&path, IMAGE)?;
    }
    let guard = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().read(true).share_mode(1).open(&path)?
    };
    if std::fs::read(&path)? != IMAGE {
        return Err(io::Error::other("Invalid Notes image"));
    }
    std::process::Command::new(path).current_dir(dir).arg(root).arg(if i18n::language() == Lang::Ru { "ru" } else { "en" }).arg(if choose { "--choose" } else { "--open" }).spawn()?;
    drop(guard);
    Ok(())
}
