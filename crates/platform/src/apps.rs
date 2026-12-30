//! Installed apps, their icons, and what is pinned to the Windows taskbar.
use crate::image::{self, Pixels};
use crate::util::{reg_bytes, reg_keys, reg_text, reg_u32, take};
use smooth_core::removal::{self, Entries, Entry, Remove};
use smooth_core::pins::{NativePin, NativeStart, ReadStatus, StartEntry};
use std::path::{Path, PathBuf};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::DeleteObject;
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::Storage::Packaging::Appx::{GetStagedPackageOrigin, PackageOrigin, PackageOrigin_Inbox};
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RegGetValueW, RRF_RT_REG_SZ, RRF_RT_REG_EXPAND_SZ};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, SW_SHOWNORMAL};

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

/// Positive observations may be useful even when an individual source
/// entry is unreadable. Only a complete sample proves missing rows.
pub struct AppCatalog {pub apps:Vec<App>,pub complete:bool}

impl App {
    /// Exact launcher key for retaining old rows after a partial refresh.
    /// No display-name, inferred owner or case-normalized path identity.
    pub fn catalog_identity(&self)->[String;5] {
        [self.id.clone(),self.native.model.clone(),self.native.shortcut.clone(),
            self.native.target.clone(),self.native.arguments.clone()]
    }
    pub fn browser_profile_hint(&self) -> bool {
        profile::profile_hint(if self.native.target.is_empty() { &self.target } else { &self.native.target }, &self.native.arguments)
    }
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
fn own_targets(v: Vec<(App, bool)>,complete:bool) -> Vec<App> {
    let windows = std::env::var("SystemRoot").unwrap_or_default().to_lowercase();
    let plain: std::collections::HashSet<String> = v.iter().filter(|a| !a.1).map(|a| a.0.target.to_lowercase()).collect();
    v.into_iter()
        .map(|(mut a, args)| {
            let t = a.target.to_lowercase();
            if args && (!complete || t.starts_with(&windows) || plain.contains(&t)) {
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
/// Everything in the Start menu's app list. Bind/Next failure is not
/// an empty catalogue. A single unreadable item is skipped while preserving
/// positive observations from the rest, but the result is not authoritative.
pub fn installed_catalog()->Result<AppCatalog>{
    let read = || -> Result<(Vec<(App,bool)>,bool)> {
        unsafe {
            let folder: IShellItem=SHGetKnownFolderItem(&FOLDERID_AppsFolder,KF_FLAG_DEFAULT,None)?;
            let list:IEnumShellItems=folder.BindToHandler(None,&BHID_EnumItems)?;
            let mut out=vec![];
            let mut complete=true;
            loop {
                let mut one=[None];
                let mut n=0;
                list.Next(&mut one,Some(&mut n))?;
                if n==0{break;}
                if n!=1{return Err(Error::from_hresult(E_FAIL));}
                let Some(i)=one[0].take() else{return Err(Error::from_hresult(E_FAIL));};
                let Ok(id)=i.GetDisplayName(SIGDN_PARENTRELATIVEPARSING) else{complete=false;continue;};
                let id=take(id);
                let Ok(name)=i.GetDisplayName(SIGDN_NORMALDISPLAY) else{complete=false;continue;};
                let name=take(name);
                if id.is_empty()||name.is_empty(){complete=false;continue;}
                let Ok(item)=i.cast::<IShellItem2>() else{complete=false;continue;};
                let get=|k|prop(&item,k);
                let mut a=App{id,name,target:get(&PKEY_Link_TargetParsingPath),..Default::default()};
                a.native=launcher_identity(&item,&a.id);
                if a.id.contains('!'){
                    a.place=get(&PACKAGE_PLACE);
                    a.remove=removable(get(&PACKAGE_NAME));
                }
                out.push((a,!get(&PKEY_Link_Arguments).is_empty()));
            }
            Ok((out,complete))
        }
    };
    let (observed,complete)=read()?;
    let mut v=own_targets(observed,complete);
    // Manuals and web links next to programs only get in the way.
    v.retain(|a| {
        let t = a.target.to_lowercase();
        !(t.starts_with("http") || a.id.starts_with("http") || [".url", ".chm", ".txt", ".pdf", ".html", ".htm", ".rtf"].iter().any(|e| t.ends_with(e)))
    });
    let entries=Entries::new(entries());
    let windows=std::env::var("SystemRoot").unwrap_or_default().to_lowercase()+"\\";
    for a in v.iter_mut().filter(|a|!a.id.contains('!')){
        let own=a.target.get(1..3)==Some(":\\")&&!a.target.to_lowercase().starts_with(&windows);
        // Extended Steam GameIDs/custom URIs are native launchers, not
        // proof of an installed app eligible for a Steam uninstall command.
        a.remove=if let Some(id)=smooth_core::tasks::manifest_steam_id(&a.id){Remove::Steam(id.to_string())}
            else if a.id.starts_with(STEAM){Remove::No}
            else if let Some(e)=entries.find(&a.name,if own{&a.target}else{""}){Remove::Entry(e.clone())}
            else if own{Remove::List}else{Remove::No};
    }
    Ok(AppCatalog{apps:v,complete})
}
/// Standalone catalogue views/probes retain their simple vector API.
pub fn installed()->Vec<App>{installed_catalog().map(|r|r.apps).unwrap_or_default()}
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
        Remove::Steam(n) if smooth_core::tasks::steam_app_id(n).is_some() => (format!("steam://uninstall/{n}"), String::new()),
        Remove::Steam(_) => return Ok(false),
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
// The watcher deliberately ignores libraries on network or removable drives.
fn steam_libs(fixed_only: bool) -> Vec<PathBuf> {
    use smooth_core::feeds::vdf;
    use std::io::Read;
    let Some(root) = reg_text(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath") else { return vec![] };
    if fixed_only && !crate::files::fixed_local_path(&root) { return vec![]; }
    let mut libs = vec![PathBuf::from(&root)];
    let at = PathBuf::from(&root).join("steamapps/libraryfolders.vdf");
    let list = if fixed_only {
        const MAX_VDF: u64 = 256 * 1024;
        let mut text = String::new();
        std::fs::File::open(at).and_then(|f| f.take(MAX_VDF + 1).read_to_string(&mut text)).ok()
            .filter(|&n| n <= MAX_VDF as usize).map(|_| text)
    } else {
        std::fs::read_to_string(at).ok()
    };
    if let Some(t) = list {
        libs.extend(vdf(&t, "path").into_iter().map(|p| PathBuf::from(p.replace("\\\\", "\\"))));
    }
    let mut seen = std::collections::HashSet::new();
    libs.retain(|p| {
        let path = p.to_string_lossy();
        (!fixed_only || crate::files::fixed_local_path(&path)) && seen.insert(path.replace('/', "\\").trim_end_matches('\\').to_lowercase())
    });
    libs
}
/// Distinguish an actually absent Steam registry value from a failed read.
/// The path is never inferred from a title, process or another account.
fn steam_catalog_root()->std::result::Result<Option<PathBuf>,()>{
    let mut buf=[0u16;4096];
    let mut n=std::mem::size_of_val(&buf) as u32;
    let rc=unsafe{RegGetValueW(HKEY_CURRENT_USER,w!("Software\\Valve\\Steam"),w!("SteamPath"),
        RRF_RT_REG_SZ|RRF_RT_REG_EXPAND_SZ,None,Some(buf.as_mut_ptr().cast()),Some(&mut n))};
    if rc==ERROR_FILE_NOT_FOUND||rc==ERROR_PATH_NOT_FOUND{return Ok(None);}
    if !rc.is_ok()||n<2||n%2!=0||n as usize>std::mem::size_of_val(&buf){return Err(());}
    let units=&buf[..n as usize/2];
    let Some((&0,body))=units.split_last() else{return Err(());};
    if body.contains(&0){return Err(());}
    let path=PathBuf::from(String::from_utf16(body).map_err(|_|())?);
    path.is_absolute().then_some(Some(path)).ok_or(())
}
fn read_steam_text(path:&Path,limit:u64)->std::io::Result<String>{
    use std::io::Read;
    let mut text=String::new();
    let n=std::fs::File::open(path)?.take(limit+1).read_to_string(&mut text)?;
    if n as u64>limit{return Err(std::io::ErrorKind::InvalidData.into());}
    Ok(text)
}
fn steam_catalog_libs()->std::result::Result<(Vec<PathBuf>,bool),()>{
    use smooth_core::tasks::steam_vdf_pairs;
    let Some(root)=steam_catalog_root()? else{return Ok((vec![],true));};
    let mut libs=vec![root.clone()];
    let at=root.join("steamapps/libraryfolders.vdf");
    let mut complete=true;
    match read_steam_text(&at,1024*1024){
        Ok(t)=>{
            if let Some(pairs)=steam_vdf_pairs(&t,"libraryfolders",2){
                let mut found=false;
                for (_,p) in pairs.into_iter().filter(|(k,_)|k.eq_ignore_ascii_case("path")){
                    found=true;
                    let path=PathBuf::from(p.replace("\\\\","\\"));
                    if path.is_absolute(){libs.push(path);}else{complete=false;}
                }
                if !found{complete=false;}
            }else{complete=false;}
        }
        Err(_)=>complete=false,
    }
    let mut seen=std::collections::HashSet::new();
    libs.retain(|p|seen.insert(p.to_string_lossy().replace('/',"\\").trim_end_matches('\\').to_lowercase()));
    Ok((libs,complete))
}
/// Installed Steam games. An unreadable library/manifest is partial, not
/// evidence that its previously observed games have been uninstalled.
pub fn steam_catalog()->AppCatalog{
    use smooth_core::tasks::{steam_manifest_file,steam_manifest_id,steam_vdf_pairs};
    let Ok((libs,mut complete))=steam_catalog_libs() else{return AppCatalog{apps:vec![],complete:false};};
    let mut apps:Vec<App>=Vec::new();
    let mut seen=std::collections::HashMap::<u32,usize>::new();
    for l in libs{
        let Ok(dir)=std::fs::read_dir(l.join("steamapps")) else{complete=false;continue;};
        for f in dir{
            let Ok(f)=f else{complete=false;continue;};
            let n=f.file_name().to_string_lossy().into_owned();
            if steam_manifest_file(&n).is_none(){continue;}
            let Ok(t)=read_steam_text(&f.path(),4*1024*1024) else{complete=false;continue;};
            let Some(pairs)=steam_vdf_pairs(&t,"AppState",1) else{complete=false;continue;};
            let ids:Vec<_>=pairs.iter().filter(|(k,_)|k.eq_ignore_ascii_case("appid")).map(|(_,v)|*v).collect();
            let Some(id)=steam_manifest_id(&n,&ids) else{complete=false;continue;};
            let names:Vec<_>=pairs.iter().filter(|(k,_)|k.eq_ignore_ascii_case("name")).map(|(_,v)|*v).collect();
            let [name]=names.as_slice() else{complete=false;continue;};
            if name.trim().is_empty()||name.chars().any(char::is_control){complete=false;continue;}
            if name.starts_with("Steamworks"){continue;}
            let dirs:Vec<_>=pairs.iter().filter(|(k,_)|k.eq_ignore_ascii_case("installdir")).map(|(_,v)|*v).collect();
            let place=match dirs.as_slice(){
                [d] if valid_steam_dir(d)=>l.join("steamapps/common").join(d).to_string_lossy().replace('/',"\\"),
                _=>String::new(),
            };
            if let Some(&old)=seen.get(&id){
                // Duplicate manifests prove one launch AppID, not which
                // physical install directory represents it.
                if apps[old].place!=place{apps[old].place.clear();}
                continue;
            }
            seen.insert(id,apps.len());
            apps.push(App{id:format!("{STEAM}{id}"),name:name.to_string(),place,remove:Remove::Steam(id.to_string()),..Default::default()});
        }
    }
    AppCatalog{apps,complete}
}
fn valid_steam_dir(d:&str)->bool{
    if d.is_empty()||d.ends_with('.')||d.ends_with(' ')||d.chars().any(|c|
        c.is_control()||matches!(c,'/'|'\\'|':'|'<'|'>'|'"'|'|'|'?'|'*')){return false;}
    // Windows normalizes DOS device basenames even with extensions.
    let stem=d.split('.').next().unwrap_or_default().trim_end_matches(' ').to_ascii_uppercase();
    if matches!(stem.as_str(),"CON"|"PRN"|"AUX"|"NUL"|"CONIN$"|"CONOUT$"|"CLOCK$"){return false;}
    !stem.strip_prefix("COM").or_else(||stem.strip_prefix("LPT"))
        .is_some_and(|n|matches!(n,"1"|"2"|"3"|"4"|"5"|"6"|"7"|"8"|"9"|"¹"|"²"|"³"))
}

pub fn steam()->Vec<App>{steam_catalog().apps}

#[test]
fn steam_install_metadata_cannot_escape_common(){
    assert!(valid_steam_dir("Arknights Test Game"));
    for d in ["",".","..",".. ","../Other","..\\Other","C:\\Elsewhere","/Elsewhere","a:b","a\0b","NUL","con.txt","LPT9","COM¹.txt"]{assert!(!valid_steam_dir(d));}
}

fn item(id: &str) -> Result<IShellItem> {
    unsafe {
        let direct = id.contains(":\\") || id.starts_with("\\\\") || id.starts_with("::");
        let p = if direct { id.to_string() } else { format!("shell:AppsFolder\\{id}") };
        SHCreateItemFromParsingName(&HSTRING::from(p), None)
    }
}

/// The icon of an app id or of any file. `px` is the wanted size in pixels.
pub fn icon(id: &str, px: i32) -> Option<Pixels> {
    if id.starts_with(STEAM) {
        let app=smooth_core::tasks::manifest_steam_id(id)?;
        return steam_icon(&app.to_string(),px);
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
/// The actual Pictures known folder, including redirected or localized folder locations.
pub fn pictures() -> Result<PathBuf> {
    let path = unsafe { SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None)? };
    Ok(PathBuf::from(take(path)))
}

/// Open only the native virtual Recycle Bin known folder. No parsing name,
/// file path, handler selection, deletion, enumeration or elevated verb.
/// Called on the existing UI STA after a real explicit action. Resolving a
/// PIDL can take time, so recheck the caller's exact source before dispatch.
pub fn open_recycle_bin(current: impl FnOnce()->bool)->bool {
    if !crate::elevated_input::medium_process(){return false;}
    unsafe {
        let Ok(pidl)=SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder,0,None)else{return false;};
        if pidl.is_null(){return false;}
        let opened=crate::elevated_input::medium_process()&&current()&&{
            let mut request=SHELLEXECUTEINFOW{
                cbSize:size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask:SEE_MASK_IDLIST|SEE_MASK_FLAG_NO_UI,
                lpVerb:w!("open"),lpIDList:pidl.cast(),nShow:SW_SHOWNORMAL.0,
                ..Default::default()
            };
            ShellExecuteExW(&mut request).is_ok()
        };
        CoTaskMemFree(Some(pidl.cast()));
        opened
    }
}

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
            if h.GetName().map(take).is_ok_and(|name| name.to_lowercase().starts_with(part)) {
                let data: IDataObject = item(path)?.BindToHandler(None, &BHID_DataObject)?;
                return h.Invoke(&data);
            }
        }
    }
}
/// Called on the edit worker for a separate, immutable-source editing copy.
pub fn draw_on(path: &Path) -> bool {
    if let Some(p)=path.to_str(){
        if open_with(p,"microsoft.screensketch_8wekyb3d8bbwe!"){return true;}
    }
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
    // A persisted raw link can outlive the in-memory Taskband claims. Never
    // route a currently recognized browser-profile link through the generic
    // launcher; this check reads only an explicitly chosen ordinary local link.
    if direct_profile_shortcut(id) { return false; }
    if admin && !direct {
        // Only a real program can be started as administrator.
        let target = item(id).ok().and_then(|i| i.cast::<IShellItem2>().ok()).map(|i| prop(&i, &PKEY_Link_TargetParsingPath)).unwrap_or_default();
        if !target.is_empty() {
            return crate::util::run(&target, "", true);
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

/// Only these explicit Start-library shortcuts can resolve a known folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartFolder { Documents, Downloads, Pictures }
impl StartFolder {
    pub fn path(self) -> Option<String> {
        let id = match self {
            Self::Documents => FOLDERID_Documents,
            Self::Downloads => FOLDERID_Downloads,
            Self::Pictures => FOLDERID_Pictures,
        };
        known_folder(&id).filter(|path| !path.is_empty())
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

/// Only the Windows 11 pinnedList reader is implemented. Windows 10's
/// documented tile layout is not this source format. Do not equate lack of a
/// supported reader with a complete empty native Start.
pub fn start_pin_json_supported()->bool{
    smooth_core::idle_poll::start_json_candidate(crate::util::windows_build())
}

/// Timestamp/size only used as a cheap invalidation signal; never read or decode the private
/// Start store, whose undocumented encrypted format varies by Windows release.
pub fn start_pin_stamp() -> Vec<(u64, Option<std::time::SystemTime>)> {
    if !start_pin_json_supported(){return vec![];}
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
    if !start_pin_json_supported(){return (None,ReadStatus::Unavailable);}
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
pub fn taskbar_pins() -> Vec<(String, String)> {
    taskbar_pin_snapshot().0
}

/// The read status separates recognized entries from unavailable/partially understood native data.
pub fn taskbar_pin_snapshot() -> (Vec<(String, String)>, smooth_core::pins::ReadStatus) {
    use smooth_core::pins::ReadStatus;
    let Some(blob) = reg_bytes(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband", "Favorites") else {
        return (vec![], ReadStatus::Unavailable);
    };
    decode_taskbar_pins(&blob, pin)
}

#[path = "browser_profile_model.rs"]
mod profile;
pub use profile::{BrowserProfile, BrowserProfiles, ProfileLaunch};
pub fn profile_browser_executable(exe: &str) -> bool { profile::browser_name(exe) }

/// Tuple pins and status retain their existing contract. The optional profile
/// evidence is derived during the same bounded PIDL decode, before duplicate
/// IDs are collapsed for the legacy tuple view, and only from a complete read.
pub fn taskbar_snapshot_with_browser_profiles() -> (Vec<(String, String)>, ReadStatus, BrowserProfiles) {
    let Some(blob) = reg_bytes(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband", "Favorites") else {
        return (vec![], ReadStatus::Unavailable, BrowserProfiles::default());
    };
    let rows = std::cell::RefCell::new(Vec::new());
    let overflow = std::cell::Cell::new(false);
    let (pins, status) = decode_taskbar_pins(&blob, |list| {
        inspect_pin(list, |item, id, explicit, target, args, args_known| {
            if rows.borrow().len() >= BrowserProfiles::MAX_CLAIMS { overflow.set(true); return; }
            let hint = profile::profile_hint(target, args) || !args_known && profile::browser_name(target);
            let shortcut = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take) };
            let proof = (hint && explicit && args_known).then(|| checked_profile(id, shortcut.as_deref()?, target, args)).flatten();
            rows.borrow_mut().push((id.to_owned(), hint, shortcut, proof));
        })
    });
    let profiles = if overflow.get() { BrowserProfiles::overflowed() } else { BrowserProfiles::collect(rows.into_inner()) };
    let profiles = if status == ReadStatus::Read { profiles } else { profiles.without_proofs() };
    (pins, status, profiles)
}

fn checked_profile(id: &str, link: &str, target: &str, args: &str) -> Option<BrowserProfile> {
    let proof = BrowserProfile::new(id, link, target, args)?;
    (ordinary_local_file(link) && ordinary_local_file(target)
        && raw_link_args(link).as_deref() == Some(args)).then_some(proof)
}

impl BrowserProfiles {
    pub fn launch_for(&self, id: &str, status: ReadStatus, apps: &[App]) -> ProfileLaunch<'_> {
        if self.uncertain() && !apps.iter().any(|a| a.id.eq_ignore_ascii_case(id)) && !self.claimed(id) {
            return ProfileLaunch::Blocked;
        }
        self.select(id, status == ReadStatus::Read, |p| {
            let mut matching = apps.iter().filter(|a| a.id.eq_ignore_ascii_case(id));
            let compatible = matching.next().is_none_or(|a| profile::same_path(&a.native.shortcut, p.shortcut())
                && profile::same_path(&a.native.target, p.executable()) && a.native.arguments == p.arguments());
            compatible && matching.next().is_none()
                && apps.iter().any(|a| a.native.arguments.is_empty() && !a.target.is_empty() && profile::same_path(&a.target, p.executable()))
        })
    }
    pub fn window_for(&self, id: &str, executable: &str, status: ReadStatus, apps: &[App]) -> Option<&BrowserProfile> {
        match self.launch_for(id, status, apps) {
            ProfileLaunch::Ready(p) if profile::same_path(p.executable(), executable) => Some(p),
            _ => None,
        }
    }
}

fn ordinary_local_file(path: &str) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    if !crate::files::fixed_local_path(path) { return false; }
    // Top-down: reject a junction/symlink before touching a descendant.
    let path = Path::new(path);
    let ancestors: Vec<_> = path.ancestors().collect();
    ancestors.iter().rev().all(|&part| std::fs::symlink_metadata(part).is_ok_and(|m| {
        m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 && if part == path { m.is_file() } else { m.is_dir() }
    }))
}

// Read the actual .lnk without Resolve or Save. When the abbreviated Shell
// property is unavailable, an ordinary browser link with explicitly empty
// arguments is still an ordinary launcher; a missing read is not empty.
fn raw_link_args(path: &str) -> Option<String> {
    if !path.to_ascii_lowercase().ends_with(".lnk") || !ordinary_local_file(path) { return None; }
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(path), STGM_READ).ok()?;
        let mut buf = vec![0u16; 32768];
        link.GetArguments(&mut buf).ok()?;
        let len = buf.iter().position(|v| *v == 0)?;
        if len + 1 >= buf.len() { return None; }
        String::from_utf16(&buf[..len]).ok()
    }
}

fn direct_profile_shortcut(path: &str) -> bool {
    if !path.to_ascii_lowercase().ends_with(".lnk") || !ordinary_local_file(path) { return false; }
    let actual = raw_link_args(path);
    // Raw profile arguments alone are sufficient to forbid a generic link
    // launch, even if the shell cannot identify its target. Never reinterpret
    // that marker on a missing/replaced target as an ordinary launch.
    if actual.as_deref().is_some_and(profile::has_profile_switch) { return true; }
    let item: Result<IShellItem2> = unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) };
    item.is_ok_and(|item| {
        let target = prop(&item, &PKEY_Link_TargetParsingPath);
        profile::browser_name(&target) && (actual.is_none() || profile::has_profile_switch(&prop(&item, &PKEY_Link_Arguments)))
    })
}

/// Browser profile visuals never resolve shortcut icon locations or network
/// icon references. Use the already observed ordinary local executable only.
pub fn browser_icon(executable: &str, px: i32) -> Option<Pixels> {
    (ordinary_local_file(executable) && profile::browser_name(executable)).then(|| icon(executable, px)).flatten()
}

/// Launch only an explicitly chosen, currently proven browser profile. A
/// stale/non-local/replaced shortcut is not run, and we never fall back to the
/// default browser or elevate. Exact safe profile arguments go to the observed
/// executable, never through an interpreter or a second link resolution.
pub fn launch_browser_profile(expected: &BrowserProfile) -> bool {
    // ShellExecute can inherit an elevated Smooth token. No implicit profile
    // elevation, even when token inspection itself is inconclusive.
    if !profile::ordinary_launch_allowed(crate::wins::confirmed_elevated(std::process::id())) { return false; }
    let (_, status, profiles) = taskbar_snapshot_with_browser_profiles();
    if status != ReadStatus::Read || !profiles.contains_proof(expected)
        || !ordinary_local_file(expected.shortcut()) || !ordinary_local_file(expected.executable())
    {
        return false;
    }
    let fresh = || -> Option<BrowserProfile> {
        let item: IShellItem2 = unsafe { SHCreateItemFromParsingName(&HSTRING::from(expected.shortcut()), None) }.ok()?;
        checked_profile(&prop(&item, &PKEY_AppUserModel_ID),
            expected.shortcut(), &prop(&item, &PKEY_Link_TargetParsingPath), &prop(&item, &PKEY_Link_Arguments))
    };
    fresh().is_some_and(|actual| actual.same_proof(expected))
        && crate::util::run(expected.executable(), expected.arguments(), false)
}

fn decode_taskbar_pins(blob: &[u8], item: impl Fn(&[u8]) -> Option<(String, String)>) -> (Vec<(String, String)>, smooth_core::pins::ReadStatus) {
    use smooth_core::pins::ReadStatus;
    let mut out: Vec<(String, String)> = vec![];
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
            if !out.iter().any(|o| o.0.eq_ignore_ascii_case(&p.0)) {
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
    fn browser_launch_catalog_needs_an_exact_known_browser_and_no_ambiguous_installed_id() {
        let exe = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
        let link = r"C:\Pins\Profile.lnk";
        let profile = BrowserProfile::new("Chrome.Profile", link, exe, "--profile-directory=Default").unwrap();
        let records = BrowserProfiles::collect(vec![("Chrome.Profile".into(), true, Some(link.into()), Some(profile))]);
        let base = App { id: "Chrome".into(), target: exe.into(), ..Default::default() };
        assert!(matches!(records.launch_for("Chrome.Profile", ReadStatus::Read, std::slice::from_ref(&base)), ProfileLaunch::Ready(_)));
        assert!(records.window_for("Chrome.Profile", r"D:\Other\chrome.exe", ReadStatus::Read, std::slice::from_ref(&base)).is_none());
        assert!(matches!(records.launch_for("Chrome.Profile", ReadStatus::Partial, std::slice::from_ref(&base)), ProfileLaunch::Blocked));
        assert!(matches!(records.launch_for("Chrome.Profile", ReadStatus::Read, &[]), ProfileLaunch::Blocked));
        let other = App { id: "Chrome.Profile".into(), target: exe.into(), ..Default::default() };
        assert!(matches!(records.launch_for("Chrome.Profile", ReadStatus::Read, &[base, other]), ProfileLaunch::Blocked));
    }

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
        let resolve = |entry: &[u8]| (entry == [42]).then(|| ("id".into(), "".into()));
        assert_eq!(decode_taskbar_pins(&[0xff], resolve), (vec![], ReadStatus::Read));
        let record = [0, 1, 0, 0, 0, 42, 0xff];
        assert_eq!(decode_taskbar_pins(&record, resolve), (vec![("id".into(), "".into())], ReadStatus::Read));
        assert_eq!(decode_taskbar_pins(&record[..6], resolve).1, ReadStatus::Partial);
        assert_eq!(decode_taskbar_pins(&record[..4], resolve).1, ReadStatus::Partial);
        assert_eq!(decode_taskbar_pins(&[0, 1, 0, 0, 0, 43, 0xff], resolve), (vec![], ReadStatus::Partial));
    }
}
fn pin(list: &[u8]) -> Option<(String, String)> {
    inspect_pin(list, |_, _, _, _, _, _| {})
}
fn inspect_pin(list: &[u8], inspect: impl FnOnce(&IShellItem2, &str, bool, &str, &str, bool)) -> Option<(String, String)> {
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
        let explicit = !id.is_empty();
        // With arguments it can be anything that program does, such as a web page in a window of its own.
        let browser = profile::browser_name(&target);
        let reported = i.GetString(&PKEY_Link_Arguments).ok().map(take);
        let args = if browser {
            let link = i.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take).filter(|p| p.to_ascii_lowercase().ends_with(".lnk"));
            // Corroborate the actual browser link when it is present. A
            // disagreement, or inaccessible local link, is not plain args.
            if let Some(path) = link { profile::corroborate_args(reported, raw_link_args(&path)) }
            else { reported }
        } else { reported };
        let args_known = args.is_some() || !browser;
        let args = args.unwrap_or_default();
        let plain = args_known && args.is_empty();
        if id.is_empty() && plain { id = target.clone(); }
        if id.is_empty() {
            id = i.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take)?;
        }
        inspect(&i, &id, explicit, &target, &args, args_known);
        Some((id, if plain { target } else { String::new() }))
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
#[path = "restore_apps.rs"]
mod restore_apps;
pub use restore_apps::restore_missing;

pub fn write_link(at: &Path, exe: &str, args: &str, about: &str) -> Result<()> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        l.SetPath(&HSTRING::from(exe))?;
        l.SetArguments(&HSTRING::from(args))?;
        l.SetDescription(&HSTRING::from(about))?;
        l.cast::<IPersistFile>()?.Save(&HSTRING::from(at.as_os_str()), true)
    }
}

#[path = "apps_watch.rs"]
mod change;
pub use change::Watch;

/// Read-only, coalesced hints to refresh the catalogue on its regular worker.
pub fn watch(post: crate::Post<()>) -> Option<Watch> {
    change::watch(post)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_native_catalog_does_not_infer_argument_owner(){
        let app=App{id:"exact link".into(),target:r"C:\Games\Launcher.exe".into(),
            native:NativePin{id:"exact link".into(),target:r"C:\Games\Launcher.exe".into(),arguments:"--profile second".into(),..Default::default()},..Default::default()};
        let key=app.catalog_identity();
        let complete=own_targets(vec![(app.clone(),true)],true);
        let partial=own_targets(vec![(app,true)],false);
        assert!(!complete[0].target.is_empty());
        assert!(partial[0].target.is_empty());
        assert_eq!(partial[0].catalog_identity(),key);
        assert_eq!(partial[0].native.arguments,"--profile second");
    }
    #[test]
    fn a_shortcut_with_arguments_does_not_own_the_program() {
        let a = |n: &str, t: &str| App { id: n.into(), name: n.into(), target: t.into(), ..Default::default() };
        let cmd = format!("{}\\system32\\cmd.exe", std::env::var("SystemRoot").unwrap());
        let v = own_targets(vec![(a("Build prompt", &cmd), true), (a("Mail", r"C:\B\brave.exe"), true), (a("Brave", r"C:\B\brave.exe"), false), (a("Discord", r"C:\D\Update.exe"), true)],true);
        assert_eq!(v.iter().map(|a| a.target.is_empty()).collect::<Vec<_>>(), [true, true, false, false]);
    }
}
