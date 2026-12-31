//! Small helpers shared by the other modules.
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::{GetDateFormatEx, DATE_SHORTDATE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::Time::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn hwnd(h: isize) -> HWND {
    HWND(h as _)
}
pub fn id(h: HWND) -> isize {
    h.0 as isize
}
/// Text of a fixed-size, zero-terminated buffer.
pub fn text(buf: &[u16]) -> String {
    String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(buf.len())])
}
/// The date as Windows writes it using the user's regional short date format.
pub fn system_short_date(day: smooth_core::date::Date) -> Option<String> {
    let time = SYSTEMTIME { wYear: day.y.try_into().ok()?, wMonth: day.m.into(), wDay: day.d.into(), ..Default::default() };
    let mut buffer = [0u16; 128];
    let count = unsafe { GetDateFormatEx(PCWSTR::null(), DATE_SHORTDATE, Some(&time), PCWSTR::null(), Some(&mut buffer), PCWSTR::null()) };
    let count = usize::try_from(count).ok()?;
    if count <= 1 || count > buffer.len() || buffer[count - 1] != 0 { return None; }
    String::from_utf16(&buffer[..count - 1]).ok()
}

/// Read-only regional snapshot for the explicit bar-clock digit option. A
/// caller with the option disabled never calls this function. Do not query
/// arbitrary locale registry keys or alter Windows digit settings.
pub fn regional_clock_digits()->Option<smooth_core::clock_digits::RegionalClockDigits>{
    use windows::Win32::Globalization::{GetLocaleInfoEx,LOCALE_SISO639LANGNAME,LOCALE_IDIGITSUBSTITUTION,LOCALE_SNATIVEDIGITS};
    let region=|what:u32|{
        let mut buffer=[0u16;32];
        let count=usize::try_from(unsafe{GetLocaleInfoEx(PCWSTR::null(),what,Some(&mut buffer))}).ok()?;
        if count<=1||count>buffer.len()||buffer[count-1]!=0{return None;}
        String::from_utf16(&buffer[..count-1]).ok()
    };
    let lang=region(LOCALE_SISO639LANGNAME)?;let mode=region(LOCALE_IDIGITSUBSTITUTION)?;
    let native=region(LOCALE_SNATIVEDIGITS)?;
    smooth_core::clock_digits::RegionalClockDigits::from_windows(&lang,&mode,&native)
}

/// Take over a string allocated by COM.
pub fn take(p: PWSTR) -> String {
    unsafe {
        if p.is_null() {
            return String::new();
        }
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

/// `%LOCALAPPDATA%\Smooth`, or `SMOOTH_HOME` for tests and portable use.
pub fn data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("SMOOTH_HOME") {
        return p.into();
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Smooth-zfr")
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
const EPOCH: i64 = 11_644_473_600;
/// Seconds of local time for a moment in UTC, daylight saving included.
pub fn to_local(utc: i64) -> i64 { to_local_checked(utc).unwrap_or(utc) }
/// Strict form for an alarm: a failed timezone lookup is not UTC evidence.
pub fn to_local_checked(utc: i64) -> Option<i64> {
    unsafe {
        let t = u64::try_from(utc.checked_add(EPOCH)?).ok()?.checked_mul(10_000_000)?;
        let ft = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
        let (mut s, mut l, mut out) = (SYSTEMTIME::default(), SYSTEMTIME::default(), FILETIME::default());
        FileTimeToSystemTime(&ft, &mut s).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &s, &mut l).ok()?;
        SystemTimeToFileTime(&l, &mut out).ok()?;
        i64::try_from((out.dwHighDateTime as u64) << 32 | out.dwLowDateTime as u64).ok()
            .map(|t|t/10_000_000-EPOCH)
    }
}
pub fn local_now() -> i64 {
    to_local(now())
}

/// Shared read-only build receipt. An unreadable or malformed value is not
/// evidence for an optional Windows 11 feature.
pub(crate) fn windows_build()->Option<u32>{
    static BUILD:std::sync::OnceLock<Option<u32>>=std::sync::OnceLock::new();
    *BUILD.get_or_init(||reg_text(HKEY_LOCAL_MACHINE,r"SOFTWARE\Microsoft\Windows NT\CurrentVersion","CurrentBuildNumber")
        .and_then(|v|v.parse::<u32>().ok()))
}

// Only try the private DWM thumbnail export on Windows 11. Its ordinal
// alone is insufficient evidence of a compatible signature on Windows 10.
fn rounded_thumbnails_for_build(build: Option<u32>) -> bool {
    matches!(build, Some(22000..))
}

pub fn rounded_thumbnails_supported() -> bool {
    rounded_thumbnails_for_build(windows_build())
}

#[test]
fn thumbnail_policy_for_windows_10_and_11() {
    for build in [None, Some(19045), Some(21999)] {
        assert!(!rounded_thumbnails_for_build(build));
    }
    for build in [22000, 22631, 26100] {
        assert!(rounded_thumbnails_for_build(Some(build)));
    }
}

/// Live host blur is supported on Windows 11 (build 22000+).
/// Unavailable build metadata chooses the wallpaper/solid fallback.
pub fn live_glass_supported() -> bool {
    windows_build().is_some_and(|build|build>=22000)
}

pub fn reg_u32(root: HKEY, path: &str, name: &str) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    unsafe { RegGetValueW(root, &HSTRING::from(path), &HSTRING::from(name), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)) }.is_ok().then_some(v)
}
pub fn reg_bytes(root: HKEY, path: &str, name: &str) -> Option<Vec<u8>> {
    let (path, name) = (HSTRING::from(path), HSTRING::from(name));
    unsafe {
        let mut n = 0u32;
        RegGetValueW(root, &path, &name, RRF_RT_ANY, None, None, Some(&mut n)).ok().ok()?;
        let mut v = vec![0u8; n as usize];
        RegGetValueW(root, &path, &name, RRF_RT_ANY, None, Some(v.as_mut_ptr() as _), Some(&mut n)).ok().ok()?;
        v.truncate(n as usize);
        Some(v)
    }
}
/// The names of the keys under a key.
pub fn reg_keys(root: HKEY, path: &str) -> Vec<String> {
    reg_keys_bounded(root, path, usize::MAX)
}
pub(crate) fn reg_keys_bounded(root: HKEY, path: &str, max: usize) -> Vec<String> {
    let mut out = vec![];
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut k).is_ok() {
            // No key has a longer name.
            let (mut b, mut n) = ([0u16; 256], 256);
            while out.len() < max && RegEnumKeyExW(k, out.len() as u32, Some(PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None).is_ok() {
                out.push(String::from_utf16_lossy(&b[..n as usize]));
                n = 256;
            }
            let _ = RegCloseKey(k);
        }
    }
    out
}
pub fn reg_text(root: HKEY, path: &str, name: &str) -> Option<String> {
    let b = reg_bytes(root, path, name)?;
    Some(text(&b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>()))
}
/// A short REG_SZ from the current user's GameConfigStore; never allocate using a value length.
pub(crate) fn game_registry_text(root: HKEY, path: &str, name: &str) -> Option<String> {
    let mut b = [0u16; 2048];
    let mut n = std::mem::size_of_val(&b) as u32;
    unsafe { RegGetValueW(root, &HSTRING::from(path), &HSTRING::from(name), RRF_RT_REG_SZ,
        None, Some(b.as_mut_ptr().cast()), Some(&mut n)) }.ok().ok()?;
    (n >= 2 && n % 2 == 0 && n as usize <= std::mem::size_of_val(&b))
        .then(|| text(&b[..n as usize / 2]))
}
pub fn reg_set_text(root: HKEY, path: &str, name: &str, value: &str) -> Result<()> {
    let v: Vec<u16> = value.encode_utf16().chain([0]).collect();
    unsafe { RegSetKeyValueW(root, &HSTRING::from(path), &HSTRING::from(name), REG_SZ.0, Some(v.as_ptr() as _), v.len() as u32 * 2).ok() }
}
pub fn reg_set_u32(root: HKEY, path: &str, name: &str, value: u32) -> Result<()> {
    unsafe { RegSetKeyValueW(root, &HSTRING::from(path), &HSTRING::from(name), REG_DWORD.0, Some(&value as *const _ as _), 4).ok() }
}
pub fn reg_delete(root: HKEY, path: &str, name: &str) {
    unsafe {
        let _ = RegDeleteKeyValueW(root, &HSTRING::from(path), &HSTRING::from(name));
    }
}

/// Removes a key and everything in it.
pub fn reg_delete_tree(root: HKEY, path: &str) {
    unsafe {
        let _ = RegDeleteTreeW(root, &HSTRING::from(path));
    }
}
/// The old eight-letter form of a path, which has no spaces; the path itself where there is none.
pub fn short_path(p: &std::path::Path) -> String {
    let mut b = [0u16; 1024];
    let n = unsafe { windows::Win32::Storage::FileSystem::GetShortPathNameW(&HSTRING::from(p.as_os_str()), Some(&mut b)) } as usize;
    let long = p.to_string_lossy();
    if n == 0 || n >= b.len() || !long.contains(' ') {
        long.into_owned()
    } else {
        text(&b[..n])
    }
}

/// Choices the user made in Windows that the shell follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SystemLook {
    pub dark: bool,
    pub transparency: bool,
    pub animations: bool,
    pub h24: bool,
    pub language: smooth_core::config::Lang,
}
/// The Windows display language, never the independent regional format.
fn windows_language(ui: u16, ui_locale: &str) -> smooth_core::config::Lang {
    use smooth_core::config::Lang;
    match ui & 0x3ff {
        0x04 => if matches!(ui, 0x0404 | 0x0c04 | 0x1404 | 0x7c04) { Lang::ZhTw } else { Lang::ZhCn },
        0x05 => Lang::Cs, 0x07 => Lang::De, 0x09 => Lang::En, 0x0a => Lang::Es,
        0x0c => Lang::Fr, 0x0e => Lang::Hu, 0x10 => Lang::It,
        0x11 => Lang::Ja, 0x12 => Lang::Ko, 0x15 => Lang::Pl,
        0x16 => Lang::Pt, 0x19 => Lang::Ru, 0x1f => Lang::Tr, 0x2a => Lang::Vi,
        0x02=>Lang::Bg,0x45=>Lang::Bn,0x03=>Lang::Ca,0x06=>Lang::Da,0x08=>Lang::El,
        0x25=>Lang::Et,0x0b=>Lang::Fi,0x39=>Lang::Hi,0x21=>Lang::Id,0x3f=>Lang::Kk,
        0x27=>Lang::Lt,0x26=>Lang::Lv,0x14=>Lang::Nb,0x13=>Lang::Nl,0x18=>Lang::Ro,
        0x1b=>Lang::Sk,0x24=>Lang::Sl,0x1d=>Lang::Sv,0x1e=>Lang::Th,0x22=>Lang::Uk,
        // Croatian, Serbian and Bosnian share the primary LANGID 0x1a.
        // Match the actual SDK SUBLANG variants; Bosnian is not in this port.
        0x1a=>match ui>>10{
            1|4=>Lang::Hr,
            2|3|6|7|9|10|11|12=>Lang::Sr,
            5|8=>Lang::En,
            _=>smooth_core::i18n::detect(ui_locale),
        },
        _ => smooth_core::i18n::detect(ui_locale),
    }
}
fn language_name(lang: u16) -> String {
    let mut name = [0u16; 85];
    let len = unsafe { windows::Win32::Globalization::LCIDToLocaleName(u32::from(lang), Some(&mut name), 0) };
    if len <= 1 { String::new() } else { text(&name) }
}
/// Bounded, read-only snapshot of configured keyboard languages; never changes layouts.
pub fn typed_languages() -> Vec<String> {
    let mut all = [HKL::default(); 32];
    let n = unsafe { GetKeyboardLayoutList(Some(&mut all)) };
    let mut out = Vec::new();
    for key in all.iter().take(n.max(0) as usize) {
        let name = language_name(key.0 as usize as u16);
        if !name.is_empty() && !out.contains(&name) { out.push(name); }
    }
    out
}
/// Use the input language of the foreground thread, independent of the shell locale.
pub fn keyboard_language() -> u16 { keyboard_language_sample(false).0 }
/// The already-demanded language observation, with optional read-only proof
/// for the hint. A null foreground causes Windows' thread-0 fallback; it
/// must never create a language-change notice. Default status label stays
/// exactly as before. No extra layout observation or keyboard hooks.
pub fn keyboard_language_sample(prove:bool)->(u16,bool){
    unsafe{
        let front=GetForegroundWindow();
        let tid=GetWindowThreadProcessId(front,None);
        let layout=GetKeyboardLayout(tid).0 as usize as u16;
        let verified=prove&&!front.is_invalid()&&tid!=0&&layout!=0
            &&GetForegroundWindow()==front&&GetWindowThreadProcessId(front,None)==tid;
        (layout,verified)
    }
}
/// Only resolve a language name when its numeric identity actually changed.
pub fn layout_label(lang: u16) -> Option<String> {
    use windows::Win32::Globalization::{GetLocaleInfoW, LOCALE_SISO639LANGNAME};
    unsafe {
        let mut buf = [0u16; 16];
        if GetLocaleInfoW(u32::from(lang), LOCALE_SISO639LANGNAME, Some(&mut buf)) > 1 {
            Some(text(&buf).to_ascii_uppercase())
        } else { None }
    }
}
pub fn layout_code() -> String {
    layout_label(keyboard_language()).unwrap_or_else(|| "—".into())
}

pub fn cycle_layout(){
    unsafe {
        let target=GetForegroundWindow();
        if !target.is_invalid() {
            let _=PostMessageW(Some(target),WM_INPUTLANGCHANGEREQUEST,WPARAM(2),LPARAM(0));
        }
    }
}

/// User's regional decimal separator, not the display language or keyboard.
/// Windows resolves custom user-locale overrides; failure leaves ambiguity unknown.
pub fn decimal_style() -> smooth_core::calc::DecimalStyle {
    use smooth_core::calc::DecimalStyle;
    use windows::Win32::Globalization::{GetLocaleInfoW, GetUserDefaultLCID, LOCALE_SDECIMAL};
    let mut b = [0u16; 8];
    let n = unsafe { GetLocaleInfoW(GetUserDefaultLCID(), LOCALE_SDECIMAL, Some(&mut b)) };
    if n <= 1 { return DecimalStyle::Unknown; }
    match text(&b).as_str() { "." => DecimalStyle::Dot, "," => DecimalStyle::Comma, _ => DecimalStyle::Unknown }
}

pub fn system_look() -> SystemLook {
    const P: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    unsafe {
        let mut anim = BOOL(1);
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut anim as *mut _ as _), Default::default());
        let ui = windows::Win32::Globalization::GetUserDefaultUILanguage();
        let h24 = reg_text(HKEY_CURRENT_USER, r"Control Panel\International", "sShortTime").is_none_or(|f| f.contains('H'));
        SystemLook {
            dark: reg_u32(HKEY_CURRENT_USER, P, "SystemUsesLightTheme") != Some(1),
            transparency: reg_u32(HKEY_CURRENT_USER, P, "EnableTransparency") != Some(0),
            animations: anim.as_bool(),
            h24,
            language: windows_language(ui, &language_name(ui)),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub id: isize,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub scale: f32,
    pub primary: bool,
}
pub fn monitors() -> Vec<Monitor> {monitors_with_proof().0}
/// A full connected-set observation for optional display layout suggestions.
/// Keep the existing best-effort overlay fallback, but never let a skipped
/// monitor or unresolved DPI masquerade as an exact one-monitor/100% match.
pub fn monitors_with_proof()->(Vec<Monitor>,bool){
    struct Scan{rows:Vec<Monitor>,complete:bool}
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        unsafe {
            let out=&mut *(l.0 as *mut Scan);
            let mut i=MONITORINFOEXW::default();
            i.monitorInfo.cbSize=size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(m,&mut i as *mut _ as _).as_bool(){
                let (mut dx,mut dy)=(96,96);
                if GetDpiForMonitor(m,MDT_EFFECTIVE_DPI,&mut dx,&mut dy).is_err()||dx==0||dy==0||dx!=dy{out.complete=false;}
                let r=i.monitorInfo.rcMonitor;
                out.rows.push(Monitor{id:m.0 as isize,name:text(&i.szDevice),x:r.left,y:r.top,w:r.right-r.left,h:r.bottom-r.top,scale:dx as f32/96.0,
                    primary:i.monitorInfo.dwFlags&1!=0});
            }else{out.complete=false;}
            true.into()
        }
    }
    let mut scan=Scan{rows:vec![],complete:true};
    if !unsafe{EnumDisplayMonitors(None,None,Some(add),LPARAM(&mut scan as *mut _ as isize))}.as_bool(){scan.complete=false;}
    scan.rows.sort_by_key(|m|(!m.primary,m.x,m.y));
    (scan.rows,scan.complete)
}
pub fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}
/// Whether a key was pressed since this was last asked, whoever has the keyboard.
pub fn pressed(k: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(k.0 as i32) != 0 }
}
pub fn monitor_at(x: i32, y: i32) -> isize {
    unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST).0 as isize }
}

/// Open anything the shell can open: a path, a link, `ms-settings:` pages.
pub fn open(target: &str) -> bool {
    run(target, "", false)
}
/// An externally provided appointment URL is intentionally not accepted by
/// the generic path/command/shell dispatcher. No arguments, working directory,
/// elevation request or network probe: only the verified HTTPS handler.
pub fn open_calendar_https(target:&str)->bool{
    // Match the existing browser-profile policy: ShellExecute can inherit an
    // elevated Smooth token. Elevated foreground apps are not that token.
    if crate::wins::confirmed_elevated(std::process::id())!=Some(false)
        || !smooth_core::calendar_links::safe_url(target){return false;}
    unsafe{ShellExecuteW(None,w!("open"),&HSTRING::from(target),None,None,SW_SHOWNORMAL).0 as isize>32}
}

pub fn run(target: &str, args: &str, admin: bool) -> bool {
    let dir = std::path::Path::new(target).parent().filter(|p| p.is_dir()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    unsafe {
        let r = ShellExecuteW(None, if admin { w!("runas") } else { w!("open") }, &HSTRING::from(target), &HSTRING::from(args), &HSTRING::from(dir), SW_SHOWNORMAL);
        r.0 as isize > 32
    }
}
/// Open a file with the program that changes such files.
pub fn edit(path: &str) -> bool {
    unsafe { ShellExecuteW(None, w!("edit"), &HSTRING::from(path), None, None, SW_SHOWNORMAL).0 as isize > 32 }
}
/// Show a file selected in its folder.
pub fn reveal(path: &str) {
    run("explorer.exe", &format!("/select,\"{path}\""), false);
}

/// Ask Windows for the right to bring a window forward. It is granted to whoever sent the last input.
pub fn earn_foreground() {
    unsafe {
        SendInput(&[INPUT { r#type: INPUT_MOUSE, ..Default::default() }], size_of::<INPUT>() as i32);
    }
}

pub fn thread(name: &str, f: impl FnOnce() + Send + 'static) {
    let r = std::thread::Builder::new().name(name.into()).stack_size(512 * 1024).spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        f();
    });
    if let Err(e) = r {
        eprintln!("cannot start a thread: {e}");
    }
}

pub fn process_path(pid: u32) -> Option<String> {
    read_process_path(pid, None)
}

/// Read the image only from the same process lifetime as the tray ADD.
pub(crate) fn process_path_at(pid: u32, created: u64) -> Option<String> {
    (pid != 0 && created != 0).then(|| read_process_path(pid, Some(created))).flatten()
}

fn read_process_path(pid: u32, created: Option<u64>) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let matches = created.is_none_or(|want| {
            let (mut birth, mut exit, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
            GetProcessTimes(p, &mut birth, &mut exit, &mut kernel, &mut user).is_ok()
                && ((u64::from(birth.dwHighDateTime) << 32) | u64::from(birth.dwLowDateTime)) == want
        });
        let (mut b, mut n) = ([0u16; 1024], 1024u32);
        let read = matches && QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        read.then(|| String::from_utf16_lossy(&b[..n as usize]))
    }
}
#[test]
fn tray_process_path_requires_own_exact_creation_time() {
    let (mut birth, mut exit, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut birth, &mut exit, &mut kernel, &mut user).unwrap(); }
    let created = (u64::from(birth.dwHighDateTime) << 32) | u64::from(birth.dwLowDateTime);
    let pid = std::process::id();
    assert_ne!(created, 0);
    let ordinary = process_path(pid).expect("test image path");
    assert!(process_path_at(pid, created).as_deref() == Some(ordinary.as_str()));
    assert!(process_path_at(pid, created ^ 1).is_none());
    assert!(process_path_at(pid, 0).is_none());
    assert!(process_path_at(0, created).is_none());
}
/// SHA-256 in small hexadecimal letters; empty if Windows cannot say.
pub fn sha256(b: &[u8]) -> String {
    use windows::Win32::Security::Cryptography::*;
    let mut sum = [0u8; 32];
    let ok = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, b, &mut sum) }.is_ok();
    sum.iter().filter(|_| ok).map(|b| format!("{b:02x}")).collect()
}
pub fn file_stem(path: &str) -> String {
    std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Seconds since the last key press or mouse move.
pub fn idle_seconds() -> u32 {
    unsafe {
        let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        let _ = GetLastInputInfo(&mut i);
        windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(i.dwTime) / 1000
    }
}

pub fn user_name() -> String {
    use windows::Win32::Security::Authentication::Identity::*;
    unsafe {
        let (mut b, mut n) = ([0u16; 256], 256u32);
        if GetUserNameExW(NameDisplay, Some(PWSTR(b.as_mut_ptr())), &mut n) && n > 0 {
            return text(&b);
        }
    }
    std::env::var("USERNAME").unwrap_or_default()
}

pub mod session {
    //! Lock, sleep, sign out, restart, shut down.
    use windows::core::*;
    use windows::Win32::Foundation::*;
    use windows::Win32::Security::*;
    use windows::Win32::System::Power::*;
    use windows::Win32::System::Shutdown::*;
    use windows::Win32::System::Threading::*;

    pub fn lock() {
        unsafe {
            let _ = LockWorkStation();
        }
    }
    pub fn sign_out() {
        unsafe {
            let _ = ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_FLAG_PLANNED);
        }
    }
    fn allow() -> Result<()> {
        unsafe {
            let mut t = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut t)?;
            let mut p = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
            LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut p.Privileges[0].Luid)?;
            p.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
            let r = AdjustTokenPrivileges(t, false, Some(&p), 0, None, None);
            let _ = CloseHandle(t);
            r
        }
    }
    /// Distinguish an absent policy from an unreadable or malformed value.
    fn hibernate_policy_dword(path:&str,name:&str)->Option<Option<u32>>{
        use windows::Win32::System::Registry::*;
        let(mut value,mut len)=(0u32,4u32);
        let status=unsafe{RegGetValueW(HKEY_LOCAL_MACHINE,&HSTRING::from(path),&HSTRING::from(name),
            RRF_RT_REG_DWORD,None,Some(&mut value as *mut _ as _),Some(&mut len))};
        if status==ERROR_SUCCESS&&len==4{Some(Some(value))}
        else if status==ERROR_FILE_NOT_FOUND||status==ERROR_PATH_NOT_FOUND{Some(None)}
        else{None}
    }
    pub fn can_hibernate()->bool{
        use windows::Win32::{System::SystemServices::HIBERFILE_TYPE_FULL,UI::Shell::{SHRestricted,REST_NOCLOSE}};
        let mut cap=SYSTEM_POWER_CAPABILITIES::default();
        let allowed=unsafe{IsPwrHibernateAllowed()};
        let full=unsafe{GetPwrCapabilities(&mut cap)}&&cap.SystemS4&&cap.HiberFilePresent
            &&cap.HiberFileType as u32==HIBERFILE_TYPE_FULL;
        if !allowed||!full||unsafe{SHRestricted(REST_NOCLOSE)}!=0{return false;}
        smooth_core::hibernate::available(allowed,full,false,
            hibernate_policy_dword(r"Software\Policies\Microsoft\Windows\Explorer","ShowHibernateOption"),
            hibernate_policy_dword(r"Software\Microsoft\Windows\CurrentVersion\Explorer\FlyoutMenuSettings","ShowHibernateOption"),
            // Effective device policy projection, if present, is deny-only.
            hibernate_policy_dword(r"Software\Microsoft\PolicyManager\current\device\Start","HideHibernate"))
    }
    // Same already-assigned shutdown privilege used by Sleep; unlike the
    // old generic route this is restored on every return. Never ask for
    // administrator/elevated rights or add a privilege not held by the token.
    #[cfg(not(test))]
    struct HibernatePermit{token:HANDLE,previous:TOKEN_PRIVILEGES}
    #[cfg(not(test))]
    impl HibernatePermit{
        fn restore(&mut self)->bool{unsafe{
            if self.previous.PrivilegeCount==0{return true;}
            SetLastError(ERROR_SUCCESS);
            let restored=AdjustTokenPrivileges(self.token,false,Some(&self.previous),0,None,None).is_ok()
                &&GetLastError()==ERROR_SUCCESS;
            if restored{self.previous.PrivilegeCount=0;}restored
        }}
    }
    #[cfg(not(test))]
    impl Drop for HibernatePermit{
        fn drop(&mut self){let _=self.restore();unsafe{let _=CloseHandle(self.token);}}
    }
    #[cfg(not(test))]
    fn hibernate_permit()->Result<HibernatePermit>{unsafe{
        let mut token=HANDLE::default();
        OpenProcessToken(GetCurrentProcess(),TOKEN_ADJUST_PRIVILEGES|TOKEN_QUERY,&mut token)?;
        let mut scope=HibernatePermit{token,previous:Default::default()};
        let mut p=TOKEN_PRIVILEGES{PrivilegeCount:1,..Default::default()};
        LookupPrivilegeValueW(None,SE_SHUTDOWN_NAME,&mut p.Privileges[0].Luid)?;
        p.Privileges[0].Attributes=SE_PRIVILEGE_ENABLED;
        let mut len=0u32;
        SetLastError(ERROR_SUCCESS);
        AdjustTokenPrivileges(scope.token,false,Some(&p),size_of::<TOKEN_PRIVILEGES>() as u32,
            Some(&mut scope.previous),Some(&mut len))?;
        let error=GetLastError();
        if error!=ERROR_SUCCESS{return Err(Error::from_hresult(error.to_hresult()));}
        Ok(scope)
    }}
    /// One direct user action, no delayed job, no fallback to another power
    /// operation and never disable wake events. OS policy may deny it.
    #[cfg(not(test))]
    pub fn hibernate(interactive:impl Fn()->bool)->bool{
        if !interactive()||!can_hibernate(){return false;}
        let Ok(mut permit)=hibernate_permit()else{return false;};
        let done=can_hibernate()&&interactive()&&unsafe{SetSuspendState(true,false,false)};
        let restored=permit.restore();done&&restored
    }
    #[cfg(test)]
    pub fn hibernate(_interactive:impl Fn()->bool)->bool{false}
    pub fn sleep() {
        let _ = allow();
        std::thread::spawn(|| unsafe { SetSuspendState(false, false, false) });
    }
    pub fn restart() {
        let _ = allow();
        unsafe {
            let _ = ExitWindowsEx(EWX_REBOOT | EWX_RESTARTAPPS, SHTDN_REASON_FLAG_PLANNED);
        }
    }
    pub fn shut_down() {
        let _ = allow();
        unsafe {
            let _ = ExitWindowsEx(EWX_POWEROFF | EWX_HYBRID_SHUTDOWN, SHTDN_REASON_FLAG_PLANNED);
        }
    }
}

/// Hand memory that was freed, but kept at hand by the heaps, back to the system.
pub fn give_back() {
    use windows::Win32::System::Memory::*;
    use windows::Win32::System::SystemServices::*;
    let how = HEAP_OPTIMIZE_RESOURCES_INFORMATION { Version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, Flags: 0 };
    unsafe {
        let _ = HeapSetInformation(None, HeapOptimizeResources, Some(&how as *const _ as _), size_of_val(&how));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sums() {
        assert_eq!(super::sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}

#[cfg(test)]
#[test]
fn windows_display_language_is_independent_of_region() {
    use smooth_core::config::Lang;
    assert_eq!(windows_language(0x0419, "en-US"), Lang::Ru);
    assert_eq!(windows_language(0x0409, "ru-RU"), Lang::En);
    assert_eq!(windows_language(0x0409, "RU_ru"), Lang::En);
    assert_eq!(windows_language(0x0415, "en-US"), Lang::Pl);
    assert_eq!(windows_language(0x0409, "pl-PL"), Lang::En);
    assert_eq!(windows_language(0x0419, "pl-PL"), Lang::Ru);
    assert_eq!(windows_language(0x0415, "ru-RU"), Lang::Pl);
    assert_eq!(windows_language(0x0409, "en-US"), Lang::En);
    assert_eq!(windows_language(0x0409, "de-DE"), Lang::En);
    assert_eq!(windows_language(0x041d,"sv-SE"),Lang::Sv);
    // The true UI LANGID remains authoritative when regional/format tags differ.
    for (id,lang) in [(0x0402,Lang::Bg),(0x0445,Lang::Bn),(0x0403,Lang::Ca),(0x0406,Lang::Da),(0x0408,Lang::El),
        (0x0425,Lang::Et),(0x040b,Lang::Fi),(0x0439,Lang::Hi),(0x041a,Lang::Hr),(0x101a,Lang::Hr),(0x0421,Lang::Id),
        (0x043f,Lang::Kk),(0x0427,Lang::Lt),(0x0426,Lang::Lv),(0x0414,Lang::Nb),(0x0814,Lang::Nb),
        (0x0413,Lang::Nl),(0x0418,Lang::Ro),(0x041b,Lang::Sk),(0x0424,Lang::Sl),(0x081a,Lang::Sr),(0x241a,Lang::Sr),
        (0x041d,Lang::Sv),(0x041e,Lang::Th),(0x0422,Lang::Uk)]{
        assert_eq!(windows_language(id,"en-US"),lang,"{id:04X}");
    }
    assert_eq!(windows_language(0x141a,"bs-Latn-BA"),Lang::En);
    assert_eq!(windows_language(0x0401,"ar-SA"),Lang::En);
    assert_eq!(windows_language(0x0429,"fa-IR"),Lang::En);
    assert_eq!(windows_language(0, ""), Lang::En);
    assert_eq!(windows_language(0x0407, "de-DE"), Lang::De);
    assert_eq!(windows_language(0x0407, "ru-RU"), Lang::De);
    assert_eq!(windows_language(0x0404, "zh-CN"), Lang::ZhTw);
    assert_eq!(windows_language(0x0804, "zh-TW"), Lang::ZhCn);
    assert_eq!(windows_language(0x0411, "en-US"), Lang::Ja);
    assert_eq!(windows_language(0x0412, "en-US"), Lang::Ko);
    assert_eq!(windows_language(0x0409, ""), Lang::En);
}

pub fn windows_accent()->Option<u32>{
    reg_u32(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\DWM","AccentColor").map(|c|c.swap_bytes()>>8)
}
