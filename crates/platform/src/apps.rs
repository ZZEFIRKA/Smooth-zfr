//! Installed apps, their icons, and what is pinned to the Windows taskbar.
use crate::image::{self, Pixels};
use crate::util::{reg_bytes, reg_keys, reg_text, reg_u32, take};
use smooth_core::tasks::Shortcut;
use crate::Post;
use smooth_core::removal::{self, Entries, Entry, Remove};
use smooth_core::pins::{NativePin, NativeStart, ReadStatus, StartEntry};

use std::path::{Path, PathBuf};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::DeleteObject;
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::Storage::FileSystem::{FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME};
use windows::Win32::Storage::Packaging::Appx::{GetStagedPackageOrigin, PackageOrigin, PackageOrigin_Inbox};
use windows::Win32::System::Com::*;
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::{RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_NOTIFY, KEY_READ, REG_NOTIFY_CHANGE_NAME};
use windows::Win32::System::Threading::{CreateEventW, WaitForMultipleObjects, INFINITE};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// The name Windows knows it by, valid under `shell:AppsFolder`; a `steam:` link for games.
    pub id: String,
    pub name: String,
    /// The program behind the shortcut, if there is one.
    pub target: String,
    /// The folder of a package or a game.
    pub place: String,
    pub remove: Remove,
    pub installed_at: i64,
    /// Original launcher identity, before clearing shared executable owners.
    pub native: NativePin,
}

impl App {
    pub fn pin_identity(&self) -> NativePin {
        let mut pin = self.native.clone();
        pin.id = self.id.clone();
        if pin.target.is_empty() { pin.target = self.target.clone(); }
        pin
    }
}

fn prop(i: &IShellItem2, k: &PROPERTYKEY) -> String {
    unsafe { i.GetString(k).map(take).unwrap_or_default() }
}

/// Known to Windows by these names, but not to the bindings.
const fn package(pid: u32) -> PROPERTYKEY {
    PROPERTYKEY { fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid }
}
const PACKAGE_PLACE: PROPERTYKEY = package(15);
const PACKAGE_NAME: PROPERTYKEY = package(21);

/// Shortcuts that hand something to a common program, such as a prepared command prompt, must
/// not claim every window of that program. The flag says whether the shortcut has arguments.
fn own_targets(v: Vec<(App, bool)>) -> Vec<App> {
    let windows = std::env::var("SystemRoot").unwrap_or_default().to_lowercase();
    let plain: std::collections::HashSet<String> = v.iter().filter(|a| !a.1).map(|a| a.0.target.to_lowercase()).collect();
    v.into_iter()
        .map(|(mut a, args)| {
            let t = a.target.to_lowercase();
            if args && (t.starts_with(&windows) || plain.contains(&t)) {
                a.target.clear();
            }
            a
        })
        .collect()
}

/// Read installation info on the catalogue worker. Fall back to the local
/// package directory or executable's creation time, never its modification time.
pub fn install_time(a: &App) -> i64 {
    if let Remove::Entry(e) = &a.remove {
        if let Some((root, path)) = e.key.as_bytes().first().and_then(|b| LISTS.get(b.wrapping_sub(b'0') as usize)) {
            let key = format!(r"{}\{}", path, &e.key[1..]);
            if let Some(t) = reg_text(*root, &key, "InstallDate").filter(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit())) {
                if let Some(day) = smooth_core::date::Date::parse(&format!("{}-{}-{}", &t[..4], &t[4..6], &t[6..])) {
                    return day.at(0);
                }
            }
        }
    }
    [&a.place, &a.target, &a.id]
        .into_iter()
        .filter(|p| p.get(1..3) == Some(":\\"))
        .find_map(|p| {
            let created = std::fs::metadata(p).ok()?.created().ok()?;
            Some(crate::util::to_local(created.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64))
        })
        .unwrap_or(0)
}
/// Everything in the Start menu's app list.
pub fn installed() -> Vec<App> {
    let read = || -> Result<Vec<(App, bool)>> {
        unsafe {
            let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
            let list: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
            let mut out = vec![];
            loop {
                let mut one = [None];
                let mut n = 0;
                if list.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                    break;
                }
                let Some(i) = one[0].take() else { break };
                let Ok(id) = i.GetDisplayName(SIGDN_PARENTRELATIVEPARSING) else { continue };
                let Ok(name) = i.GetDisplayName(SIGDN_NORMALDISPLAY) else { continue };
                let i = i.cast::<IShellItem2>().ok();
                let get = |k| i.as_ref().map(|i| prop(i, k)).unwrap_or_default();
                let mut a = App { id: take(id), name: take(name), target: get(&PKEY_Link_TargetParsingPath), ..Default::default() };
                if let Some(item) = &i {
                    a.native = launcher_identity(item, &a.id);
                }
                if a.id.contains('!') {
                    a.place = get(&PACKAGE_PLACE);
                    a.remove = removable(get(&PACKAGE_NAME));
                }
                out.push((a, !get(&PKEY_Link_Arguments).is_empty()));
            }
            Ok(out)
        }
    };
    let mut v = own_targets(read().unwrap_or_default());
    // Manuals and web links next to programs only get in the way.
    v.retain(|a| {
        let t = a.target.to_lowercase();
        !(t.starts_with("http") || a.id.starts_with("http") || [".url", ".chm", ".txt", ".pdf", ".html", ".htm", ".rtf"].iter().any(|e| t.ends_with(e)))
    });
    let entries = Entries::new(entries());
    let windows = std::env::var("SystemRoot").unwrap_or_default().to_lowercase() + "\\";
    for a in v.iter_mut().filter(|a| !a.id.contains('!')) {
        // What only starts a part of Windows can still have been installed.
        let own = a.target.get(1..3) == Some(":\\") && !a.target.to_lowercase().starts_with(&windows);
        a.remove = match (a.id.strip_prefix(STEAM), entries.find(&a.name, if own { &a.target } else { "" })) {
            (Some(n), _) => Remove::Steam(n.into()),
            (_, Some(e)) => Remove::Entry(e.clone()),
            _ if own => Remove::List,
            _ => Remove::No,
        };
    }
    v
}
fn removable(full: String) -> Remove {
    // Windows says no to these, although they come from the Store.
    let needed = ["Microsoft.SecHealthUI_", "Microsoft.DesktopAppInstaller_"].iter().any(|n| full.starts_with(n));
    let mut from = PackageOrigin::default();
    let known = !full.is_empty() && unsafe { GetStagedPackageOrigin(&HSTRING::from(&full), &mut from) }.is_ok();
    if known && !needed && from != PackageOrigin_Inbox {
        Remove::Package(full)
    } else {
        Remove::No
    }
}

const LISTS: [(HKEY, &str); 3] = [
    (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
    (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
    (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
];
/// What "Installed apps" in the settings of Windows lists, except packages.
fn entries() -> Vec<Entry> {
    let mut out = vec![];
    for (n, (root, list)) in LISTS.into_iter().enumerate() {
        for k in reg_keys(root, list) {
            let at = format!("{list}\\{k}");
            let text = |v| reg_text(root, &at, v).unwrap_or_default();
            let on = |v| reg_u32(root, &at, v) == Some(1);
            let name = text("DisplayName");
            if name.is_empty() || on("SystemComponent") || on("NoRemove") || !text("ParentKeyName").is_empty() {
                continue;
            }
            let mut command = removal::msi(&text("UninstallString"));
            if command.is_empty() && on("WindowsInstaller") {
                command = format!("MsiExec.exe /X{k}");
            }
            if !command.is_empty() {
                out.push(Entry { key: format!("{n}{k}"), name, place: text("InstallLocation"), icon: text("DisplayIcon"), command });
            }
        }
    }
    out
}
/// Whether an entry is still in the list.
pub fn listed(e: &Entry) -> bool {
    let list = e.key.get(..1).and_then(|n| LISTS.get(n.parse::<usize>().ok()?));
    list.is_some_and(|(root, list)| reg_text(*root, &format!("{list}\\{}", &e.key[1..]), "DisplayName").is_some())
}

/// Start whatever removes an app. `Ok(false)`: somebody has thought better of it.
/// A package is gone when this returns; everything else asks its own questions and takes its time.
pub fn uninstall(r: &Remove) -> std::result::Result<bool, String> {
    let (program, args) = match r {
        Remove::No | Remove::List => return Ok(false),
        Remove::Package(full) => {
            use windows::Management::Deployment::PackageManager;
            let gone = PackageManager::new().and_then(|m| m.RemovePackageAsync(&HSTRING::from(full))).and_then(|o| o.join());
            let error = gone.and_then(|d| Ok((d.ExtendedErrorCode()?, d.ErrorText()?))).map_err(|e| e.message())?;
            return if error.0.is_ok() { Ok(true) } else { Err(Error::from(error.0).message()) };
        }
        Remove::Steam(n) => (format!("steam://uninstall/{n}"), String::new()),
        Remove::Entry(e) => removal::split(&e.command, |p| Path::new(p).is_file()),
    };
    if crate::util::run(&program, &args, false) {
        return Ok(true);
    }
    let e = Error::from_thread();
    if e.code() == ERROR_CANCELLED.to_hresult() {
        Ok(false)
    } else {
        Err(e.message())
    }
}

const STEAM: &str = "steam://rungameid/";
fn steam_libs() -> Vec<PathBuf> {
    use smooth_core::feeds::vdf;
    let Some(root) = reg_text(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath") else { return vec![] };
    let mut libs = vec![PathBuf::from(&root)];
    if let Ok(t) = std::fs::read_to_string(PathBuf::from(&root).join("steamapps/libraryfolders.vdf")) {
        libs.extend(vdf(&t, "path").into_iter().map(|p| PathBuf::from(p.replace("\\\\", "\\"))));
    }
    let mut seen = std::collections::HashSet::new();
    libs.retain(|p| seen.insert(p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()));
    libs
}
/// Installed Steam games.
pub fn steam() -> Vec<App> {
    use smooth_core::feeds::vdf;
    let mut out: Vec<App> = vec![];
    for l in steam_libs() {
        for f in std::fs::read_dir(l.join("steamapps")).into_iter().flatten().flatten() {
            let n = f.file_name().to_string_lossy().into_owned();
            if !(n.starts_with("appmanifest_") && n.ends_with(".acf")) {
                continue;
            }
            let Ok(t) = std::fs::read_to_string(f.path()) else { continue };
            if let (Some(id), Some(name)) = (vdf(&t, "appid").first(), vdf(&t, "name").first()) {
                let place = vdf(&t, "installdir").first().map(|d| l.join("steamapps/common").join(d).to_string_lossy().replace('/', "\\")).unwrap_or_default();
                let remove = Remove::Steam(id.to_string());
                let id = format!("{STEAM}{id}");
                if !name.starts_with("Steamworks") && !out.iter().any(|a| a.id == id) {
                    out.push(App { id, name: name.to_string(), place, remove, ..Default::default() });
                }
            }
        }
    }
    out
}

fn item(id: &str) -> Result<IShellItem> {
    unsafe {
        let direct = id.contains(":\\") || id.starts_with("\\\\") || id.starts_with("::");
        let p = if direct { id.to_string() } else { format!("shell:AppsFolder\\{id}") };
        SHCreateItemFromParsingName(&HSTRING::from(p), None)
    }
}

/// The program behind a shortcut, and the arguments it is started with.
fn behind(id: &str) -> (String, String) {
    let Some(i) = item(id).ok().and_then(|i| i.cast::<IShellItem2>().ok()) else { return Default::default() };
    // Windows fills in `%windir%` and the like for a shortcut, but not for a program.
    let mut args = vec![0u16; 32_768];
    unsafe { ExpandEnvironmentStringsW(&HSTRING::from(prop(&i, &PKEY_Link_Arguments)), Some(&mut args)) };
    (prop(&i, &PKEY_Link_TargetParsingPath), crate::util::text(&args))
}

/// The icon of an app id or of any file. `px` is the wanted size in pixels.
pub fn icon(id: &str, px: i32) -> Option<Pixels> {
    if let Some(app) = id.strip_prefix(STEAM) {
        return steam_icon(app, px);
    }
    unsafe {
        let it = item(id).ok()?;
        if let Some(p) = drawn(&it, px) {
            return Some(image::trim(p));
        }
        let f: IShellItemImageFactory = it.cast().ok()?;
        let b = f.GetImage(SIZE { cx: px, cy: px }, SIIGBF_ICONONLY).ok()?;
        let p = image::from_hbitmap(b);
        let _ = DeleteObject(b.into());
        p.map(image::trim)
    }
}
/// Is there an icon in this program? Some only give one to their windows.
pub fn has_icon(exe: &str) -> bool {
    unsafe { ExtractIconExW(&HSTRING::from(exe), -1, None, None, 0) > 0 }
}
/// The icon straight from the file it is in. The usual way leaves every icon it has touched in a
/// list of the shell's, at 256×256 and for as long as the process lives: 48 MB for all apps here.
fn drawn(it: &IShellItem, px: i32) -> Option<Pixels> {
    unsafe {
        let x: IExtractIconW = it.BindToHandler(None, &BHID_SFUIObject).ok()?;
        let (mut path, mut index, mut flags) = ([0u16; 1024], 0, 0);
        x.GetIconLocation(GIL_FORSHELL, &mut path, &mut index, &mut flags).ok()?;
        let mut h = HICON::default();
        if flags & GIL_NOTFILENAME == 0 {
            SHDefExtractIconW(PCWSTR(path.as_ptr()), index, 0, Some(&mut h), None, px as u32).ok().ok()?;
        } else {
            x.Extract(PCWSTR(path.as_ptr()), index as u32, Some(&mut h), None, px as u32).ok()?;
        }
        let p = image::from_hicon(h);
        let _ = DestroyIcon(h);
        p
    }
}
/// A small preview of a file: the picture itself, a page, a video frame, or else its icon.
pub fn preview(path: &str, px: i32) -> Option<Pixels> {
    unsafe {
        let f: IShellItemImageFactory = item(path).ok()?.cast().ok()?;
        let b = f.GetImage(SIZE { cx: px, cy: px }, SIIGBF_RESIZETOFIT).ok()?;
        let p = image::from_hbitmap(b);
        let _ = DeleteObject(b.into());
        p
    }
}
/// Open a file the way "Open with" does, in the program whose name has `part` in it. Newer versions of the Snipping
/// Tool take files in no other way.
fn open_with(path: &str, part: &str) -> bool {
    let (path, part) = (path.to_string(), part.to_string());
    // The handlers refuse to work on a thread that shares its objects with others.
    let own = std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let done = invoke(&path, &part).is_ok();
        if done {
            // Leaving at once would take the request along.
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
        CoUninitialize();
        done
    });
    own.join().unwrap_or(false)
}
fn invoke(path: &str, part: &str) -> Result<()> {
    unsafe {
        let ext = path.rfind('.').map(|i| &path[i..]).unwrap_or_default();
        let all: IEnumAssocHandlers = SHAssocEnumHandlers(&HSTRING::from(ext), ASSOC_FILTER_NONE)?;
        loop {
            let (mut one, mut n) = ([None], 0);
            if all.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                return Err(E_FAIL.into());
            }
            let Some(h) = one[0].take() else { continue };
            if h.GetName().map(take).is_ok_and(|name| name.to_lowercase().contains(part)) {
                let data: IDataObject = item(path)?.BindToHandler(None, &BHID_DataObject)?;
                return h.Invoke(&data);
            }
        }
    }
}
/// Open a picture where it can be drawn on: in the Snipping Tool, or in whatever edits pictures here.
/// The actual Pictures known folder, including redirected or localized folder locations.
pub fn pictures() -> Result<PathBuf> {
    let path = unsafe { SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None)? };
    Ok(PathBuf::from(take(path)))
}

/// Pass the file itself to an editor. Activating Snipping Tool with a fixed app ID can succeed
/// without opening the picture on newer Windows builds. Prefer Paint's supported file argument;
/// when Paint is unavailable, use the file type's registered Edit handler.
pub fn draw_on(path: &Path) -> bool {
    if open_with(&path.to_string_lossy(),"screensketch"){return true;}
    let paint = [
        std::env::var_os("SystemRoot").map(|p| PathBuf::from(p).join(r"System32\mspaint.exe")),
        std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join(r"Microsoft\WindowsApps\mspaint.exe")),
    ];
    paint.into_iter().flatten().any(|exe| std::process::Command::new(exe).arg(path).spawn().is_ok())
        || crate::util::edit(&path.to_string_lossy())
}
/// What a program that sends notifications calls itself; empty if nobody knows.
pub fn sender_name(id: &str) -> String {
    let key = format!(r"Software\Classes\AppUserModelId\{id}");
    let own = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|root| reg_text(root, &key, "DisplayName"));
    own.filter(|n| !n.is_empty() && !n.starts_with("ms-resource:") && !n.starts_with('@')).or_else(|| unsafe { item(id).ok()?.GetDisplayName(SIGDN_NORMALDISPLAY).ok().map(take) }).unwrap_or_default()
}
/// The picture a program registered for its notifications, when it is no app Windows knows.
pub fn sender_icon(id: &str) -> Option<Pixels> {
    let key = format!(r"Software\Classes\AppUserModelId\{id}");
    let path = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|root| reg_text(root, &key, "IconUri"))?;
    image::load(&path, 128).ok()
}
fn steam_icon(app: &str, px: i32) -> Option<Pixels> {
    let root = PathBuf::from(reg_text(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath")?);
    let dir = root.join("appcache/librarycache").join(app);
    // Newer Steam keeps the square icon under a hashed name.
    let hashed = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|f| f.path()).find(|p| p.extension().is_some_and(|e| e == "jpg") && p.file_stem().is_some_and(|s| s.len() == 40));
    let old = root.join(format!("appcache/librarycache/{app}_icon.jpg"));
    let file = hashed.or(old.exists().then_some(old));
    match file {
        Some(f) => image::load(&f.to_string_lossy(), px as u32).ok(),
        None => icon(&root.join("steam.exe").to_string_lossy().replace('/', "\\"), px),
    }
}

pub fn launch(id: &str, admin: bool) -> bool {
    if id.starts_with("steam:") {
        return crate::util::open(id);
    }
    let direct = id.contains(":\\");
    if admin && !direct {
        // Only a real program can be started as administrator.
        let (target, args) = behind(id);
        if !target.is_empty() {
            return crate::util::run(&target, &args, true);
        }
        return crate::util::run(&format!("shell:AppsFolder\\{id}"), "", true);
    }
    crate::util::run(&if direct { id.to_string() } else { format!("shell:AppsFolder\\{id}") }, "", admin)
}

/// Keep the actual launcher identity separate from window-owner heuristics. The shortcut
/// itself is always an admissible launch target when its catalog model cannot be matched.
fn launcher_identity(item: &IShellItem2, id: &str) -> NativePin {
    let mut target = prop(item, &PKEY_Link_TargetParsingPath);
    if target.is_empty() { target = prop(item, &PKEY_Link_TargetUrl); }
    let shortcut = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take) }.unwrap_or_default();
    NativePin {
        id: id.into(),
        model: prop(item, &PKEY_AppUserModel_ID),
        shortcut,
        target,
        arguments: prop(item, &PKEY_Link_Arguments),
    }
}

fn known_folder(id: &GUID) -> Option<String> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok().map(take) }
}

/// Windows exports legacy environment aliases, including ALLUSERSPROFILE which may not
/// exist in an inherited process environment. Known folders are authoritative for these.
fn expand_start_link(link: &str, var: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut rest = link;
    let mut out = String::new();
    while let Some((before, after)) = rest.split_once('%') {
        out.push_str(before);
        let (name, tail) = after.split_once('%')?;
        if name.is_empty() { return None; }
        out.push_str(&var(name)?);
        rest = tail;
        if out.len() > 4096 { return None; }
    }
    out.push_str(rest);
    Some(out.replace('/', "\\"))
}
fn start_variable(name: &str) -> Option<String> {
    let folder = match name.to_ascii_uppercase().as_str() {
        "ALLUSERSPROFILE" | "PROGRAMDATA" => Some(FOLDERID_ProgramData),
        "APPDATA" => Some(FOLDERID_RoamingAppData),
        "LOCALAPPDATA" => Some(FOLDERID_LocalAppData),
        "USERPROFILE" => Some(FOLDERID_Profile),
        _ => None,
    };
    folder.as_ref().and_then(known_folder).or_else(|| std::env::var(name).ok())
}
fn read_start_link(link: &str) -> Option<NativePin> {
    let path = expand_start_link(link, start_variable)?;
    // Only pinned local links: never probe a remote UNC share or a malformed relative path.
    let p = Path::new(&path);
    if path.get(1..3) != Some(":\\") || !p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("url")) { return None; }
    // An exported but stale shortcut is still a real ordered native entry. Keep
    // its exact ID rather than discarding the whole snapshot and every new pin.
    let mut pin = if p.is_file() {
        let item: Option<IShellItem2> = unsafe { SHCreateItemFromParsingName(&HSTRING::from(&path), None).ok() };
        item.as_ref().map(|i| launcher_identity(i, &path)).unwrap_or_else(|| NativePin { id: path.clone(), ..Default::default() })
    } else {
        NativePin { id: path.clone(), ..Default::default() }
    };
    pin.shortcut = path;
    Some(pin)
}

/// Timestamp/size only used as a cheap invalidation signal; never read or decode the private
/// Start store, whose undocumented encrypted format varies by Windows release.
pub fn start_pin_stamp() -> Vec<(u64, Option<std::time::SystemTime>)> {
    let Some(root) = std::env::var_os("LOCALAPPDATA") else { return vec![]; };
    let dir = PathBuf::from(root).join(r"Packages\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\LocalState");
    ["start.bin", "start2.bin"].iter().filter_map(|n| std::fs::metadata(dir.join(n)).ok()).map(|m| (m.len(), m.modified().ok())).collect()
}

/// The supported Windows PowerShell cmdlet exports pin order, but currently no app-folder
/// boundaries. Run off the UI thread; no native settings, policies or shell pins are written.
/// Only a disposable JSON file in our unique temp directory is created and removed.
fn export_start() -> Option<String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;
    let system = PathBuf::from(std::env::var_os("SystemRoot")?);
    let exe = system.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_nanos();
    let dir = std::env::temp_dir().join(format!("Smooth-zfr-start-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir).ok()?;
    struct Temp { dir: PathBuf, path: PathBuf }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
            let _ = std::fs::remove_dir(&self.dir);
        }
    }
    let tmp = Temp { path: dir.join("layout.json"), dir };
    let mut child = Command::new(exe)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference='Stop'; Export-StartLayout -Path $env:SMOOTH_START_EXPORT -ErrorAction Stop"])
        .env("SMOOTH_START_EXPORT", &tmp.path)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0).spawn().ok()?;
    let at = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if at.elapsed() < Duration::from_secs(12) => std::thread::sleep(Duration::from_millis(50)),
            _ => { let _ = child.kill(); let _ = child.wait(); return None; }
        }
    }
    if std::fs::metadata(&tmp.path).ok()?.len() > 1024 * 1024 { return None; }
    let bytes = std::fs::read(&tmp.path).ok()?;
    if bytes.len() > 1024 * 1024 { return None; }
    String::from_utf8(bytes).ok()
}

pub fn start_pin_snapshot() -> (Option<NativeStart>, ReadStatus) {
    let before = start_pin_stamp();
    let Some(json) = export_start() else { return (None, ReadStatus::Unavailable); };
    let Some(entries) = smooth_core::pins::parse_start_export(&json) else { return (None, ReadStatus::Partial); };
    let pins = entries.into_iter().map(|entry| match entry {
        StartEntry::AppId(id) => Some(NativePin { id, ..Default::default() }),
        StartEntry::Link(path) => read_start_link(&path),
    }).collect::<Option<Vec<_>>>();
    // A file change during export may describe a mixed layout. Retry on the next poll.
    match pins {
        Some(pins) if before == start_pin_stamp() => (Some(NativeStart { pins, folders: None }), ReadStatus::Read),
        _ => (None, ReadStatus::Partial),
    }
}

/// What is pinned to the Windows taskbar, in its order: the id, and the program if the shortcut only starts one.
/// The shell's existing read-only Taskband inspection is best effort; it is not a Windows pinning API.
pub fn taskbar_pins() -> Vec<Shortcut> {
    taskbar_pin_snapshot().0
}

/// The read status separates recognized entries from unavailable/partially understood native data.
pub fn taskbar_pin_snapshot() -> (Vec<Shortcut>, smooth_core::pins::ReadStatus) {
    use smooth_core::pins::ReadStatus;
    let Some(blob) = reg_bytes(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband", "Favorites") else {
        return (vec![], ReadStatus::Unavailable);
    };
    decode_taskbar_pins(&blob, pin)
}

fn decode_taskbar_pins(blob: &[u8], item: impl Fn(&[u8]) -> Option<Shortcut>) -> (Vec<Shortcut>, smooth_core::pins::ReadStatus) {
    use smooth_core::pins::ReadStatus;
    let mut out: Vec<Shortcut> = vec![];
    let mut at = 0;
    let mut all_recognized = true;
    // Records of: one byte, a length, an item id list. 0xFF ends them.
    loop {
        if blob.get(at) == Some(&0xFF) {
            return (out, if all_recognized { ReadStatus::Read } else { ReadStatus::Partial });
        }
        let Some(len) = blob.get(at + 1..at + 5) else { break };
        let n = u32::from_le_bytes(len.try_into().unwrap()) as usize;
        let Some(end) = (at + 5).checked_add(n) else { break };
        let Some(list) = blob.get(at + 5..end) else { break };
        if let Some(p) = item(list) {
            if !out.iter().any(|o| o.id.eq_ignore_ascii_case(&p.id)) {
                out.push(p);
            }
        } else {
            all_recognized = false;
        }
        at = end;
    }
    (out, ReadStatus::Partial)
}
#[cfg(test)]
mod taskbar_snapshot_tests {
    use super::*;
    use smooth_core::pins::ReadStatus;

    #[test]
    fn environment_alias_expansion_never_needs_display_names() {
        let vars = |name: &str| match name { "ALLUSERSPROFILE" => Some(r"C:\ProgramData".into()), "APPDATA" => Some(r"C:\AppData".into()), _ => None };
        assert_eq!(expand_start_link(r"%ALLUSERSPROFILE%\Start Menu\Programs\Test.lnk", vars), Some(r"C:\ProgramData\Start Menu\Programs\Test.lnk".into()));
        assert_eq!(expand_start_link(r"%APPDATA%\Ссылка.lnk", vars), Some(r"C:\AppData\Ссылка.lnk".into()));
        assert_eq!(expand_start_link(r"%UNKNOWN%\Test.lnk", vars), None);
        assert_eq!(expand_start_link(r"%APPDATA\Test.lnk", vars), None);
    }

    #[test]
    fn distinction_between_empty_recognized_and_incomplete_snapshot_is_preserved() {
        let resolve = |entry: &[u8]| (entry == [42]).then(|| Shortcut{id:"id".into(),program:String::new(),file:String::new()});
        assert_eq!(decode_taskbar_pins(&[0xff], resolve), (vec![], ReadStatus::Read));
        let record = [0, 1, 0, 0, 0, 42, 0xff];
        assert_eq!(decode_taskbar_pins(&record, resolve), (vec![Shortcut{id:"id".into(),program:String::new(),file:String::new()}], ReadStatus::Read));
        assert_eq!(decode_taskbar_pins(&record[..6], resolve).1, ReadStatus::Partial);
        assert_eq!(decode_taskbar_pins(&record[..4], resolve).1, ReadStatus::Partial);
        assert_eq!(decode_taskbar_pins(&[0, 1, 0, 0, 0, 43, 0xff], resolve), (vec![], ReadStatus::Partial));
    }
}
fn pin(list: &[u8]) -> Option<Shortcut> {
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    // Check the chain of lengths before letting the shell walk it.
    let mut at = 0;
    loop {
        let n = u16::from_le_bytes(list.get(at..at + 2)?.try_into().ok()?) as usize;
        if n == 0 {
            break;
        }
        if n < 2 {
            return None;
        }
        at += n;
    }
    unsafe {
        let i: IShellItem2 = SHCreateItemFromIDList(list.as_ptr() as *const ITEMIDLIST).ok()?;
        let target = prop(&i, &PKEY_Link_TargetParsingPath);
        let mut id = prop(&i, &PKEY_AppUserModel_ID);
        // With arguments it can be anything that program does, such as a web page in a window of its own.
        let plain = prop(&i, &PKEY_Link_Arguments).is_empty();
        if id.is_empty() && plain { id = target.clone(); }
        if id.is_empty() {
            id = i.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take)?;
        }
        Some(Shortcut{id,program:if plain {target}else{String::new()},file:i.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take).unwrap_or_default()})
    }
}

/// Recently used documents, newest first: name and full path.
pub fn recent(max: usize) -> Vec<(String, String)> {
    let Some(dir) = std::env::var_os("APPDATA") else { return vec![] };
    let dir = PathBuf::from(dir).join(r"Microsoft\Windows\Recent");
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e == "lnk"))
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    let mut out: Vec<(String, String)> = vec![];
    for (_, p) in v.into_iter().take(max * 4) {
        if let Some(t) = link_target(&p.to_string_lossy()) {
            let path = Path::new(&t);
            // Do not wake a sleeping network share just to list it.
            if !t.starts_with("\\\\") && path.is_file() && !out.iter().any(|o| o.1 == t) {
                out.push((path.file_name().unwrap_or_default().to_string_lossy().into_owned(), t));
            }
        }
        if out.len() == max {
            break;
        }
    }
    out
}
fn link_target(lnk: &str) -> Option<String> {
    unsafe {
        let i: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(lnk), None).ok()?;
        Some(prop(&i, &PKEY_Link_TargetParsingPath)).filter(|t| !t.is_empty())
    }
}

/// Put a shortcut to a program in a folder.
pub fn write_link(at: &Path, exe: &str, args: &str, about: &str) -> Result<()> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        l.SetPath(&HSTRING::from(exe))?;
        l.SetArguments(&HSTRING::from(args))?;
        l.SetDescription(&HSTRING::from(about))?;
        l.cast::<IPersistFile>()?.Save(&HSTRING::from(at.as_os_str()), true)
    }
}

enum Source {
    Dir(HANDLE),
    Reg(HKEY, HANDLE),
}
impl Source {
    fn dir(path: &Path, subtree: bool) -> Option<Source> {
        let h = unsafe { FindFirstChangeNotificationW(&HSTRING::from(path.as_os_str()), subtree, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME) }.ok()?;
        (!h.is_invalid()).then_some(Source::Dir(h))
    }
    fn reg(root: HKEY, path: &str) -> Option<Source> {
        unsafe {
            let mut key = HKEY::default();
            RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_NOTIFY | KEY_READ, &mut key).ok().ok()?;
            let Ok(event) = CreateEventW(None, false, false, None) else {
                let _ = RegCloseKey(key);
                return None;
            };
            let s = Source::Reg(key, event);
            s.arm().then_some(s)
        }
    }
    fn handle(&self) -> HANDLE {
        match *self {
            Source::Dir(h) | Source::Reg(_, h) => h,
        }
    }
    fn arm(&self) -> bool {
        unsafe {
            match *self {
                Source::Dir(h) => FindNextChangeNotification(h).is_ok(),
                Source::Reg(key, event) => RegNotifyChangeKeyValue(key, false, REG_NOTIFY_CHANGE_NAME, Some(event), true).is_ok(),
            }
        }
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        unsafe {
            match *self {
                Source::Dir(h) => {
                    let _ = FindCloseChangeNotification(h);
                }
                Source::Reg(key, event) => {
                    // Cancel any pending notification on the key before closing its event handle.
                    let _ = RegCloseKey(key);
                    let _ = CloseHandle(event);
                }
            }
        }
    }
}

fn known_dir(id: &GUID) -> Option<PathBuf> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok().map(take).filter(|p| !p.is_empty()).map(PathBuf::from) }
}
fn steam_dirs() -> Vec<PathBuf> {
    steam_libs().into_iter().map(|l| l.join("steamapps")).filter(|d| d.is_dir()).take(8).collect()
}

fn wait_loop(mut sources: Vec<Source>, stop: Option<HANDLE>, post: Post<()>) {
    while !sources.is_empty() {
        let mut handles: Vec<HANDLE> = sources.iter().map(Source::handle).collect();
        if let Some(s) = stop {
            handles.push(s);
        }
        let r = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        let i = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        if i >= sources.len() {
            break;
        }
        if !sources[i].arm() {
            sources.remove(i);
        }
        post(());
    }
}

/// Reports whenever apps are installed or removed; sleeps in between.
pub fn watch(post: Post<()>) {
    crate::util::thread("apps-watch", move || {
        let mut sources = vec![];
        for id in [&FOLDERID_StartMenu, &FOLDERID_CommonStartMenu] {
            if let Some(dir) = known_dir(id) {
                sources.extend(Source::dir(&dir, true));
            }
        }
        for dir in steam_dirs() {
            sources.extend(Source::dir(&dir, false));
        }
        const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
        for (root, path) in [(HKEY_CURRENT_USER, PACKAGES)].into_iter().chain(LISTS) {
            sources.extend(Source::reg(root, path));
        }
        wait_loop(sources, None, post);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_shortcut_with_arguments_does_not_own_the_program() {
        let a = |n: &str, t: &str| App { id: n.into(), name: n.into(), target: t.into(), ..Default::default() };
        let cmd = format!("{}\\system32\\cmd.exe", std::env::var("SystemRoot").unwrap());
        let v = own_targets(vec![(a("Build prompt", &cmd), true), (a("Mail", r"C:\B\brave.exe"), true), (a("Brave", r"C:\B\brave.exe"), false), (a("Discord", r"C:\D\Update.exe"), true)]);
        assert_eq!(v.iter().map(|a| a.target.is_empty()).collect::<Vec<_>>(), [true, true, false, false]);
    }
    #[test]
    fn programs_with_and_without_an_icon() {
        assert!(has_icon(&format!("{}\\explorer.exe", std::env::var("SystemRoot").unwrap())));
        assert!(!has_icon(&std::env::current_exe().unwrap().to_string_lossy()), "tests are built without one");
    }
    #[test]
    fn dir_watcher_hears_added_and_removed_shortcuts() {
        use std::sync::mpsc::channel;
        use std::time::Duration;
        use windows::Win32::System::Threading::SetEvent;
        let dir = std::env::temp_dir().join(format!("smooth-apps-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stop = unsafe { CreateEventW(None, true, false, None) }.unwrap();
        let stop_raw = stop.0 as isize;
        let (tx, rx) = channel();
        let (ready_tx, ready_rx) = channel();
        let watch_dir = dir.clone();
        let handle = std::thread::spawn(move || {
            let src = Source::dir(&watch_dir, true).unwrap();
            let _ = ready_tx.send(());
            wait_loop(
                vec![src],
                Some(HANDLE(stop_raw as _)),
                std::sync::Arc::new(move |()| {
                    let _ = tx.send(());
                }),
            );
        });
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let file = dir.join("demo.lnk");
        std::fs::write(&file, b"x").unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok(), "adding a shortcut notifies");
        while rx.try_recv().is_ok() {}
        std::fs::remove_file(&file).unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok(), "removing a shortcut notifies");
        unsafe {
            let _ = SetEvent(stop);
        }
        handle.join().unwrap();
        unsafe {
            let _ = CloseHandle(stop);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn a_shortcut_keeps_its_arguments() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let windows = std::env::var("SystemRoot").unwrap();
        let at = std::env::temp_dir().join(format!("smooth-arguments-{}.lnk", std::process::id()));
        write_link(&at, &format!(r"{windows}\System32\cmd.exe"), r#"/k dir "%SystemRoot%\Fonts""#, "").unwrap();
        let (target, args) = behind(&at.to_string_lossy());
        let _ = std::fs::remove_file(&at);
        assert_eq!(target.to_lowercase(), format!(r"{windows}\System32\cmd.exe").to_lowercase());
        assert_eq!(args, format!(r#"/k dir "{windows}\Fonts""#));
    }
}
