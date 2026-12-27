//! User-picked folders. Only the picker and an explicit open touch the file system.
use crate::jobs::{Link, Msg};
use smooth_core::i18n::tr;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Explorer,
    Code,
    Cursor,
    Terminal,
}

impl Target {
    pub fn label(self) -> &'static str {
        match self {
            Self::Explorer => tr("File Explorer"),
            Self::Code => "Visual Studio Code",
            Self::Cursor => "Cursor",
            Self::Terminal => "Windows Terminal",
        }
    }

    pub fn parse(query: &str) -> (Self, &str, bool) {
        let Some((prefix, rest)) = query.split_once(char::is_whitespace) else {
            return (Self::Explorer, query, false);
        };
        match prefix.to_ascii_lowercase().as_str() {
            "code" => (Self::Code, rest.trim(), true),
            "cursor" => (Self::Cursor, rest.trim(), true),
            "wt" => (Self::Terminal, rest.trim(), true),
            "dir" => (Self::Explorer, rest.trim(), true),
            _ => (Self::Explorer, query, false),
        }
    }
}

pub fn title(path: &str) -> &str {
    Path::new(path).file_name().and_then(|s| s.to_str()).unwrap_or(path)
}

// No URLs, shell objects, device namespaces, UNC shares, relative components
// or alternate streams. Windows Terminal interprets semicolons as commands.
fn valid(path: &str, target: Target) -> bool {
    let b = path.as_bytes();
    b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1..3] == *b":\\"
        && !path[3..].contains([':', '/', '"', '<', '>', '|', '*', '?'])
        && !path.chars().any(char::is_control)
        && !path[3..].split('\\').any(|p| p.ends_with(['.', ' ']))
        && (target != Target::Terminal || !path.contains(';'))
}

fn executable(target: Target) -> Option<PathBuf> {
    let roots: &[(&str, &str)] = match target {
        Target::Explorer => &[("SystemRoot", "explorer.exe")],
        Target::Code => &[("LOCALAPPDATA", r"Programs\Microsoft VS Code\Code.exe"), ("ProgramFiles", r"Microsoft VS Code\Code.exe"), ("ProgramFiles(x86)", r"Microsoft VS Code\Code.exe")],
        Target::Cursor => &[("LOCALAPPDATA", r"Programs\cursor\Cursor.exe"), ("ProgramFiles", r"Cursor\Cursor.exe")],
        Target::Terminal => &[("LOCALAPPDATA", r"Microsoft\WindowsApps\wt.exe")],
    };
    roots.iter().find_map(|(root, suffix)| {
        let path = PathBuf::from(std::env::var_os(root)?).join(suffix);
        (path.is_absolute() && path.is_file()).then_some(path)
    }).or_else(|| {
        use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE,HKEY_CURRENT_USER};
        let name=match target {Target::Cursor=>"Cursor.exe",Target::Code=>"Code.exe",_=>return None};
        let key=format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{name}");
        [HKEY_CURRENT_USER,HKEY_LOCAL_MACHINE].into_iter().find_map(|h|{
            let raw=smooth_platform::util::reg_text(h,&key,"")?;
            let path=editor_path(&raw,name)?;
            // Require an installed editor layout, not a command line or standalone alias.
            (path.is_file() && path.parent()?.join(r"resources\app\product.json").is_file()).then_some(path)
        })
    })
}

fn editor_path(raw:&str,name:&str)->Option<PathBuf>{
    let s=raw.trim();
    let s=s.strip_prefix('"').and_then(|s|s.strip_suffix('"')).unwrap_or(s);
    let path=Path::new(s);
    (valid(s,Target::Code)&&path.is_absolute()&&path.file_name()?.to_str()?.eq_ignore_ascii_case(name)).then(||path.to_owned())
}

fn open(path: &str, target: Target) -> bool {
    if !valid(path, target) || !Path::new(path).is_dir() {
        return false;
    }
    let Some(program) = executable(target) else {
        return false;
    };
    let mut command = Command::new(program);
    match target {
        Target::Terminal => {
            command.arg("-d");
        }
        Target::Code | Target::Cursor => {
            command.arg("--new-window");
        }
        Target::Explorer => {}
    }
    command.arg(path).spawn().is_ok()
}

pub fn launch(link: &Link, path: String, target: Target) {
    let send = link.clone();
    smooth_platform::util::thread("open project", move || {
        if !open(&path, target) {
            send.send(Msg::ProjectUnavailable(target));
        }
    });
}

pub fn choose(link: &Link, owner: isize) {
    let send = link.clone();
    let title = tr("Choose a project folder");
    if std::thread::Builder::new()
        .name("project picker".into())
        .spawn(move || {
            send.send(Msg::ProjectPicked(pick(owner, title).map_err(|_| ())));
        })
        .is_err()
    {
        link.send(Msg::ProjectPicked(Err(())));
    }
}

pub(crate) fn pick(owner: isize, title: &str) -> windows::core::Result<Option<String>> {
    use windows::core::{Error, HRESULT, HSTRING};
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { CoUninitialize() }
            }
        }
        let _apartment = Apartment;
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR | FOS_DONTADDTORECENT)?;
        dialog.SetTitle(&HSTRING::from(title))?;
        if let Err(e) = dialog.Show(crate::headsetcontrol::picker_owner(owner)) {
            if e.code() == HRESULT::from_win32(1223) {
                return Ok(None);
            }
            return Err(e);
        }
        let path = smooth_platform::util::take(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?);
        if !valid(&path, Target::Explorer) || !Path::new(&path).is_dir() {
            return Err(Error::from_hresult(HRESULT::from_win32(267)));
        }
        Ok(Some(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_drive_paths_and_one_terminal_target() {
        for p in [r"C:\", r"D:\Studio A\проект", r"C:\src\foo & bar"] {
            assert!(valid(p, Target::Terminal));
        }
        for p in ["", "file:///C:/", r"\\server\share", r"\\?\C:\", r"C:dir", r"C:\a\..\b", r"C:\data:x", r"C:\a;new-tab", "C:\\a\nb", "雪", r"C:\one/two"] {
            assert!(!valid(p, Target::Terminal), "{p}");
        }
        assert!(!open(r"C:\missing\..\file", Target::Explorer));
    }
    #[test]
    fn local_prefixes_are_explicit() {
        assert_eq!(Target::parse("cursor sample"),(Target::Cursor,"sample",true));
        assert!(editor_path(r#""D:\Tools\VS Code\Code.exe""#,"Code.exe").is_some());
        for raw in [r"D:\Code.exe --args",r"\\host\Code.exe",r"C:\notcode.exe",r"C:\..\Code.exe"]{
            assert!(editor_path(raw,"Code.exe").is_none());
        }
        assert_eq!(Target::parse("CoDe  Studio"), (Target::Code, "Studio", true));
        assert_eq!(Target::parse("wt project"), (Target::Terminal, "project", true));
        assert_eq!(Target::parse("dir work"), (Target::Explorer, "work", true));
        assert_eq!(Target::parse("codebase"), (Target::Explorer, "codebase", false));
    }
    #[test]
    #[ignore = "read-only check of local desktop app locations"]
    fn installed_project_targets() {
        for t in [Target::Explorer, Target::Code, Target::Terminal] {
            assert!(executable(t).is_some(), "{t:?}");
        }
    }
}
