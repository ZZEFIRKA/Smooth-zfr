//! Optional battery-only adapter for explicitly selected official HeadsetControl
//! Windows portable releases. No download, bundled executable, PATH lookup, shell,
//! elevation, control operation or user-specified CLI flag. A changed executable
//! never runs. See docs/radio-battery-provider.md for the audited boundary.
use super::{Collection, Device, Kind, Source};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{
    AtomicBool,
    Ordering::{Acquire, Release},
};
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::DEVPKEY_Device_InstanceId;
use windows::Win32::Foundation::{LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::{CreateDirectoryW, GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::SystemInformation::{GetSystemDirectoryW, GetWindowsDirectoryW};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken, CREATE_NO_WINDOW};
use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
const DRIVE_FIXED: u32 = 3; // GetDriveTypeW documented fixed local disk result.

// SHA256 of the official release asset `headsetcontrol-windows-x86_64.exe`,
// NOT the setup executable (which must never be invoked here). The same CLI
// query/output and selected driver implementations were reviewed in both tags.
const RELEASES: &[(&str, &str)] = &[("4.4.0", "7655c4f43206a7e53891e86134d5f5b54009c00ec98fd6d6d7095ed218399c96"), ("4.3.0", "e371da043710ddb8fc70af77f2ccad1cd03f8c6f49ba423e08764ad7a94a3c40")];
const MAX_IMAGE: u64 = 8 * 1024 * 1024;
const MAX_OUTPUT: usize = 16 * 1024;
const MAX_DEVICES: usize = 4;
const QUERY_TIMEOUT: Duration = Duration::from_millis(3_500);
const SCAN_TIMEOUT: Duration = Duration::from_secs(7);

/// Caller must obtain an explicit user's selection of a trusted external portable
/// executable before saving this config. Serialization lives in the shell/settings.
/// This module never enables itself, including if HeadsetControl is on PATH.
#[derive(Clone, Debug)]
pub struct ApprovedHeadsetControl {
    path: PathBuf,
    sha256: String,
    scratch: std::sync::Arc<std::sync::Mutex<Option<Scratch>>>,
    revoked: std::sync::Arc<AtomicBool>,
}
impl PartialEq for ApprovedHeadsetControl {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path && self.sha256 == other.sha256
    }
}
impl Eq for ApprovedHeadsetControl {}
impl ApprovedHeadsetControl {
    /// Validate a chosen local file without running it. Only reviewed official
    /// exact binary digests are supported; renamed installers/custom builds fail.
    pub fn inspect(path: &Path) -> Option<Self> {
        let (path, _, digest, _) = locked_image(path)?;
        Some(Self { path, sha256: digest, scratch: Default::default(), revoked: Default::default() })
    }
    /// Restore a previous explicit selection. The image is rechecked at use time;
    /// a changed path/digest does not silently approve a new binary.
    pub fn restore(path: PathBuf, sha256: String) -> Option<Self> {
        if !approved_name(&path) || release(&sha256).is_none() {
            return None;
        }
        Some(Self { path, sha256, scratch: Default::default(), revoked: Default::default() })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
    /// Verify the selected file and process integrity without staging/launching.
    pub fn available(&self) -> bool {
        !self.cancelled() && normal_integrity().is_some() && locked_image(&self.path).is_some_and(|(p, _, sha, _)| p == self.path && sha == self.sha256) && !self.cancelled()
    }
    fn cancelled(&self) -> bool {
        self.revoked.load(Acquire)
    }
    /// Irreversibly revoke this approval and all worker clones. This never waits
    /// on the worker; its owned child detects cancellation and exits promptly.
    /// Re-enable by explicitly restoring/selecting a fresh approval object.
    pub fn revoke(&self) {
        self.revoked.store(true, Release);
        if let Ok(mut cached) = self.scratch.try_lock() {
            let _ = cached.take();
        }
    }
    pub fn version(&self) -> &'static str {
        release(&self.sha256).unwrap_or("")
    }
}
fn release(digest: &str) -> Option<&'static str> {
    RELEASES.iter().find(|(_, expected)| *expected == digest).map(|(version, _)| *version)
}
fn local_drive(path: &Path) -> Option<u8> {
    if !path.is_absolute() {
        return None;
    }
    match path.components().next()? {
        Component::Prefix(p) => match p.kind() {
            Prefix::Disk(x) | Prefix::VerbatimDisk(x) => Some(x),
            _ => None,
        },
        _ => None,
    }
}
fn approved_name(path: &Path) -> bool {
    local_drive(path).is_some()
        && path.file_name().and_then(|n| n.to_str()).is_some_and(|name| name.eq_ignore_ascii_case("headsetcontrol.exe") || name.eq_ignore_ascii_case("headsetcontrol-windows-x86_64.exe"))
        && !path.components().any(|c| matches!(c, Component::ParentDir))
}
fn locked_image(path: &Path) -> Option<(PathBuf, File, String, Vec<u8>)> {
    if !approved_name(path) {
        return None;
    }
    let path = std::fs::canonicalize(path).ok()?;
    if !approved_name(&path) {
        return None;
    }
    let root = [local_drive(&path)? as u16, b':' as u16, b'\\' as u16, 0];
    if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } != DRIVE_FIXED {
        return None;
    }
    // A retained read-only handle denying WRITE/DELETE reduces a direct-image
    // replacement race while validating and starting the exact canonical file.
    let mut file = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(&path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() < 2 || metadata.len() > MAX_IMAGE {
        return None;
    }
    let mut bytes = Vec::new();
    (&mut file).take(MAX_IMAGE + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 != metadata.len() || !bytes.starts_with(b"MZ") {
        return None;
    }
    let digest = crate::util::sha256(&bytes);
    release(&digest)?;
    Some((path, file, digest, bytes))
}
fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}
fn user_sid() -> Option<String> {
    let mut token = HANDLE::default();
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let token = super::Handle::new(token)?;
        let mut size = 0;
        let _ = GetTokenInformation(token.0, TokenUser, None, 0, &mut size);
        if size < std::mem::size_of::<TOKEN_USER>() as u32 || size > 16384 {
            return None;
        }
        let mut words = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
        GetTokenInformation(token.0, TokenUser, Some(words.as_mut_ptr().cast()), size, &mut size).ok()?;
        let sid = (*words.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        if !IsValidSid(sid).as_bool() {
            return None;
        }
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(sid, &mut text).ok()?;
        let result = text.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        result
    }
}
struct SecurityDescriptor(PSECURITY_DESCRIPTOR);
impl SecurityDescriptor {
    fn new(sddl: &str) -> Option<Self> {
        let text: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(text.as_ptr()), SDDL_REVISION_1, &mut sd, None).ok()?;
        }
        (!sd.is_invalid()).then_some(Self(sd))
    }
}
impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0 .0)));
        }
    }
}
fn local_appdata() -> Option<PathBuf> {
    let p = unsafe { SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DEFAULT, None) }.ok()?;
    let text = unsafe { p.to_string() }.ok();
    unsafe {
        CoTaskMemFree(Some(p.0.cast()));
    }
    let path = std::fs::canonicalize(PathBuf::from(text?)).ok()?;
    let root = [local_drive(&path)? as u16, b':' as u16, b'\\' as u16, 0];
    (unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } == DRIVE_FIXED && path.is_dir()).then_some(path)
}
fn protect(path: &Path, sddl: &str) -> Option<()> {
    let sd = SecurityDescriptor::new(sddl)?;
    unsafe { SetFileSecurityW(PCWSTR(wide(path).as_ptr()), DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, sd.0) }.as_bool().then_some(())
}
/// Isolated image location. Private, random, explicit user/SYSTEM DACL; once the
/// only file has been written, seal the directory against ordinary file creation.
/// Same-user code can change its own ACL, so this is not a same-user sandbox.
#[derive(Debug)]
struct Scratch {
    directory: PathBuf,
    exe: PathBuf,
    directory_lock: Option<File>,
    exe_lock: Option<File>,
    owns_exe: bool,
}
impl Scratch {
    fn create() -> Option<(Self, String)> {
        let parent = local_appdata()?;
        let sid = user_sid()?;
        let mut random = [0u8; 16];
        if !unsafe { BCryptGenRandom(None, &mut random, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.is_ok() {
            return None;
        }
        let suffix: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let directory = parent.join(format!("SmoothBatteryProbe-{suffix}"));
        let sd = SecurityDescriptor::new(&format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{sid})"))?;
        let attrs = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0 .0, bInheritHandle: false.into() };
        unsafe {
            CreateDirectoryW(PCWSTR(wide(&directory).as_ptr()), Some(&attrs)).ok()?;
        }
        // From this point, Drop removes only the file we create ourselves and the
        // newly created empty directory, never recursive or preexisting entries.
        let exe = directory.join("headsetcontrol.exe");
        let mut scratch = Self { directory, exe, directory_lock: None, exe_lock: None, owns_exe: false };
        if std::fs::canonicalize(&scratch.directory).ok().as_ref() != Some(&scratch.directory) {
            return None;
        }
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&scratch.directory)
            .ok()?;
        if lock.metadata().ok()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return None;
        }
        scratch.directory_lock = Some(lock);
        Some((scratch, sid))
    }
    fn write_and_seal(&mut self, bytes: &[u8], sid: &str) -> Option<()> {
        let mut writer = OpenOptions::new().write(true).create_new(true).share_mode(0).open(&self.exe).ok()?;
        self.owns_exe = true;
        writer.write_all(bytes).ok()?;
        writer.flush().ok()?;
        drop(writer);
        // Keep a protected file ACL independent of the directory ACL change.
        protect(&self.exe, &format!("D:P(A;;FA;;;SY)(A;;FA;;;{sid})"))?;
        // User can read/execute/delete this exact directory, but cannot normally
        // add child files. SYSTEM remains full access. No untrusted DLL siblings.
        protect(&self.directory, &format!("D:P(A;;FA;;;SY)(A;;FRFXSD;;;{sid})"))?;
        self.only_owned_image().then_some(())
    }
    fn only_owned_image(&self) -> bool {
        if !self.owns_exe || std::fs::canonicalize(&self.directory).ok().as_ref() != Some(&self.directory) {
            return false;
        }
        let Ok(mut entries) = std::fs::read_dir(&self.directory) else {
            return false;
        };
        let Some(Ok(entry)) = entries.next() else {
            return false;
        };
        if entries.next().is_some() || entry.path() != self.exe {
            return false;
        }
        entry.metadata().ok().is_some_and(|m| m.is_file() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0)
    }
    fn stage(bytes: &[u8], digest: &str) -> Option<Self> {
        if release(digest).is_none() || crate::util::sha256(bytes) != digest {
            return None;
        }
        let (mut scratch, sid) = Self::create()?;
        scratch.write_and_seal(bytes, &sid)?;
        let (path, lock, actual, _) = locked_image(&scratch.exe)?;
        if path != scratch.exe || actual != digest {
            return None;
        }
        scratch.exe_lock = Some(lock);
        Some(scratch)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        // Nonrecursive and exact; if an unexpected sibling exists, leave it and
        // the folder alone. Keep the directory handle until our file is removed.
        let _ = self.exe_lock.take();
        if std::fs::canonicalize(&self.directory).ok().as_ref() == Some(&self.directory) {
            if self.owns_exe {
                let _ = std::fs::remove_file(&self.exe);
            }
            let _ = self.directory_lock.take();
            let _ = std::fs::remove_dir(&self.directory);
        }
    }
}
fn normal_integrity() -> Option<()> {
    let mut token = HANDLE::default();
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let token = super::Handle::new(token)?;
        let mut size = 0;
        let mut elevated = TOKEN_ELEVATION::default();
        GetTokenInformation(token.0, TokenElevation, Some((&mut elevated as *mut TOKEN_ELEVATION).cast()), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut size).ok()?;
        if elevated.TokenIsElevated != 0 {
            return None;
        }
        let _ = GetTokenInformation(token.0, TokenIntegrityLevel, None, 0, &mut size);
        if size < std::mem::size_of::<TOKEN_MANDATORY_LABEL>() as u32 || size > 16_384 {
            return None;
        }
        let mut words = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
        GetTokenInformation(token.0, TokenIntegrityLevel, Some(words.as_mut_ptr().cast()), size, &mut size).ok()?;
        let sid = (*words.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        if !IsValidSid(sid).as_bool() {
            return None;
        }
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 || !(0x2000..0x3000).contains(&*GetSidSubAuthority(sid, count as u32 - 1)) {
            return None;
        }
    }
    Some(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Model {
    name: &'static str,
    estimated: bool,
    charging_known: bool,
}
fn model(vid: u16, pid: u16) -> Option<Model> {
    // Sources: device headers in upstream tags 4.3.0 and 4.4.0. Only documented
    // wireless headsets with battery GET paths, not all HeadsetControl devices.
    // The calibrated/discrete representations get an explicit estimate marker.
    let (name, estimated, charging_known) = match (vid, pid) {
        (0x046d, 0x0a66) => ("Logitech G533", true, true),
        (0x046d, 0x0ac4) => ("Logitech G535", true, true),
        (0x1038, 0x12b3 | 0x12b6 | 0x12d7 | 0x12d5) => ("SteelSeries Arctis (1/7X/7P) Wireless", false, false),
        (0x1038, 0x220e | 0x2212 | 0x2216 | 0x2236) => ("SteelSeries Arctis 7+", true, true),
        (0x1038, 0x2232 | 0x2253) => ("SteelSeries Arctis Nova (5/5X)", false, true),
        (0x1038, 0x2202 | 0x2206 | 0x223a | 0x227a | 0x22a4) => ("SteelSeries Arctis Nova 7", true, true),
        (0x1038, 0x22a1 | 0x227e | 0x2258 | 0x229e | 0x22ad | 0x22a9 | 0x22a5) => ("SteelSeries Arctis Nova 7", false, true),
        (0x1038, 0x220a) => ("SteelSeries Arctis Nova 7P", true, true),
        (0x1038, 0x22a7 | 0x2298) => ("SteelSeries Arctis Nova 7P", false, true),
        (0x03f0, 0x0696 | 0x018b) => ("HyperX Cloud II Wireless", false, true),
        (0x03f0, 0x098d) => ("HyperX Cloud Alpha Wireless", false, true),
        (0x03f0, 0x08be) => ("HyperX Cloud Alpha 2 Wireless", false, true),
        _ => return None,
    };
    Some(Model { name, estimated, charging_known })
}
pub(super) fn supports(vid: u16, pid: u16) -> bool {
    model(vid, pid).is_some()
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reading {
    battery: Option<u8>,
    charging: Option<bool>,
}
fn parse_output(bytes: &[u8], vid: u16, pid: u16, m: Model) -> Option<Reading> {
    if bytes.len() > MAX_OUTPUT {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    if text.chars().any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t')) {
        return None;
    }
    let mut lines = text.lines().map(str::trim).filter(|s| !s.is_empty());
    if lines.next()? != "Found 1 supported device(s):" {
        return None;
    }
    let header = lines.next()?;
    let suffix = format!(" [0x{vid:04x}:0x{pid:04x}]");
    let label = header.strip_suffix(&suffix)?;
    if label != m.name && !label.strip_prefix(m.name).is_some_and(|s| s.starts_with(" (") && s.ends_with(')')) {
        return None;
    }
    if lines.next()? != "Battery:" {
        return None;
    }
    let charging = match lines.next()? {
        "Status: BATTERY_AVAILABLE" => m.charging_known.then_some(false),
        "Status: BATTERY_CHARGING" => Some(true),
        // Errors, offline, timeout, unknown statuses are not readings.
        _ => return None,
    };
    let mut battery = None;
    let mut metadata = 0u8;
    for line in lines {
        if let Some(s) = line.strip_prefix("Level: ").and_then(|s| s.strip_suffix('%')) {
            if battery.is_some() || s.is_empty() || s.len() > 3 || !s.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            battery = Some(super::valid_percent(s.parse::<i64>().ok()?)?);
        } else {
            // These optional, ignored fields are explicit standard output fields,
            // never used to derive or guess a percentage. Reject all other text.
            let (bit, value) = if let Some(v) = line.strip_prefix("Voltage: ").and_then(|s| s.strip_suffix(" mV")) {
                (1, v)
            } else if let Some(v) = line.strip_prefix("Time to Full: ").and_then(|s| s.strip_suffix(" minutes")) {
                (2, v)
            } else {
                let v = line.strip_prefix("Time to Empty: ").and_then(|s| s.strip_suffix(" minutes"))?;
                (4, v)
            };
            if metadata & bit != 0 || value.is_empty() || value.len() > 10 || !value.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            metadata |= bit;
        }
    }
    // A charging headset can report no percentage; never substitute 100 or 0.
    if battery.is_none() && charging != Some(true) {
        return None;
    }
    Some(Reading { battery, charging })
}
fn args(vid: u16, pid: u16) -> Option<[String; 7]> {
    model(vid, pid)?;
    // JSON/YAML/ENV explicitly enable ALL readable capabilities upstream, even
    // with --battery; standard output alone preserves battery-only querying.
    Some(["--battery".into(), "--output".into(), "standard".into(), "--device".into(), format!("{vid:04x}:{pid:04x}"), "--timeout".into(), "500".into()])
}
fn system_dir() -> Option<(PathBuf, PathBuf)> {
    let mut a = [0u16; 32768];
    let mut b = [0u16; 32768];
    let n = unsafe { GetSystemDirectoryW(Some(&mut a)) } as usize;
    let m = unsafe { GetWindowsDirectoryW(Some(&mut b)) } as usize;
    if n == 0 || m == 0 || n >= a.len() || m >= b.len() {
        return None;
    }
    Some((PathBuf::from(String::from_utf16(&a[..n]).ok()?), PathBuf::from(String::from_utf16(&b[..m]).ok()?)))
}
static CHILD_STALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn stop_child(child: &mut Child) {
    let _ = child.kill();
    let end = Instant::now() + Duration::from_millis(300);
    while Instant::now() < end {
        if child.try_wait().ok().flatten().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // Don't launch more helpers if the owned one failed to terminate promptly.
    CHILD_STALLED.store(true, std::sync::atomic::Ordering::Relaxed);
}
fn capture(mut command: Command, deadline: Instant, cancelled: Option<&AtomicBool>) -> Option<Vec<u8>> {
    let stop = || cancelled.is_some_and(|flag| flag.load(Acquire));
    if stop() || CHILD_STALLED.load(std::sync::atomic::Ordering::Relaxed) || Instant::now() >= deadline {
        return None;
    }
    let mut child = command.stdout(Stdio::piped()).stderr(Stdio::null()).stdin(Stdio::null()).spawn().ok()?;
    let Some(stdout) = child.stdout.take() else {
        stop_child(&mut child);
        return None;
    };
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    if std::thread::Builder::new()
        .name("headset battery output".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            let result = stdout.take((MAX_OUTPUT + 1) as u64).read_to_end(&mut bytes).ok().filter(|_| bytes.len() <= MAX_OUTPUT).map(|_| bytes);
            let _ = tx.send(result);
        })
        .is_err()
    {
        stop_child(&mut child);
        return None;
    }
    let mut output = None;
    loop {
        if stop() || Instant::now() >= deadline {
            stop_child(&mut child);
            return None;
        }
        match rx.try_recv() {
            Ok(Some(bytes)) => output = Some(bytes),
            Ok(None) => {
                stop_child(&mut child);
                return None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) if output.is_none() => {
                stop_child(&mut child);
                return None;
            }
            _ => {}
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                if stop() {
                    return None;
                }
                if output.is_some() {
                    return output;
                }
                while !stop() && Instant::now() < deadline {
                    let wait = deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(10));
                    match rx.recv_timeout(wait) {
                        Ok(bytes) => return bytes,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
                        _ => {}
                    }
                }
                return None;
            }
            Ok(None) => {}
            Err(_) => {
                stop_child(&mut child);
                return None;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
// Count physical USB parents independently of the HID metadata enumeration. A
// restricted/inaccessible collection or 512-interface cap cannot hide a second
// identical radio receiver from this PnP check. Device IDs stay in memory only.
fn exact_usb_parent_id(list: &[u16], expected: &str, vid: u16, pid: u16) -> bool {
    if list.len() < 2 || !list.ends_with(&[0, 0]) {
        return false;
    }
    let prefix = format!("USB\\VID_{vid:04X}&PID_{pid:04X}\\");
    let mut recognized = 0;
    let mut correct = false;
    for id in list.split(|c| *c == 0).take_while(|s| !s.is_empty()) {
        let Ok(id) = String::from_utf16(id) else {
            return false;
        };
        if id.to_ascii_uppercase().starts_with(&prefix) {
            recognized += 1;
            correct |= id.eq_ignore_ascii_case(expected);
        }
    }
    recognized == 1 && correct
}
fn physical_unique(c: &Collection) -> bool {
    let Some(expected) = super::node_text(c.usb_node, &DEVPKEY_Device_InstanceId) else {
        return false;
    };
    if c.container.is_none() || super::node_container(c.usb_node) != c.container {
        return false;
    }
    let filter = [b'U' as u16, b'S' as u16, b'B' as u16, 0];
    let mut len = 0;
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    if unsafe { CM_Get_Device_ID_List_SizeW(&mut len, PCWSTR(filter.as_ptr()), flags) } != CR_SUCCESS || !(2..=131072).contains(&len) {
        return false;
    }
    let mut list = vec![0u16; len as usize];
    if unsafe { CM_Get_Device_ID_ListW(PCWSTR(filter.as_ptr()), &mut list, flags) } != CR_SUCCESS {
        return false;
    }
    exact_usb_parent_id(&list, &expected, c.vid, c.pid)
}
fn query(config: &ApprovedHeadsetControl, c: &Collection, deadline: Instant) -> Option<Reading> {
    if config.cancelled() {
        return None;
    }
    normal_integrity()?;
    if !physical_unique(c) {
        return None;
    }
    let (path, _image_lock, digest, bytes) = locked_image(config.path())?;
    if digest != config.sha256 || path != config.path {
        return None;
    }
    let mut cached = config.scratch.lock().ok()?;
    if config.cancelled() {
        let _ = cached.take();
        return None;
    }
    if cached.is_none() {
        *cached = Some(Scratch::stage(&bytes, &digest)?);
    }
    if config.cancelled() {
        let _ = cached.take();
        return None;
    }
    let scratch = cached.as_ref()?;
    if !scratch.only_owned_image() {
        return None;
    }
    let (system, windows) = system_dir()?;
    let mut command = Command::new(&scratch.exe);
    command.args(args(c.vid, c.pid)?).creation_flags(CREATE_NO_WINDOW.0).current_dir(&system).env_clear().env("SystemRoot", &windows).env("WINDIR", windows).env("PATH", system);
    let result = capture(command, deadline, Some(&config.revoked));
    if config.cancelled() {
        let _ = cached.take();
        return None;
    }
    parse_output(&result?, c.vid, c.pid, model(c.vid, c.pid)?)
}

/// The CLI itself groups by VID/PID, not physical unit. Never attribute its output
/// to two identical receivers. Require one same USB node + real Windows container.
fn unique(collections: &[Collection]) -> BTreeMap<(u16, u16), &Collection> {
    let mut groups = BTreeMap::<(u16, u16), Option<&Collection>>::new();
    for c in collections.iter().filter(|c| supports(c.vid, c.pid)) {
        let entry = groups.entry((c.vid, c.pid)).or_insert(if c.container.is_some() { Some(c) } else { None });
        if entry.is_some_and(|previous| previous.usb_node != c.usb_node || previous.container != c.container) {
            *entry = None;
        }
    }
    groups.into_iter().filter_map(|(key, c)| Some((key, c?))).collect()
}
pub(super) fn scan(config: &ApprovedHeadsetControl, collections: &[Collection]) -> Vec<Device> {
    if config.cancelled() || normal_integrity().is_none() {
        return vec![];
    }
    let candidates = unique(collections);
    let end = Instant::now() + SCAN_TIMEOUT;
    let mut measured = vec![];
    for (key, c) in candidates.into_iter().take(MAX_DEVICES) {
        if config.cancelled() || Instant::now() >= end {
            break;
        }
        if let Some(reading) = query(config, c, end.min(Instant::now() + QUERY_TIMEOUT)) {
            measured.push((key, c, reading));
        }
    }
    if config.cancelled() || measured.is_empty() {
        return vec![];
    }
    // One metadata-only post-scan rejects removed/replaced/new ambiguous units;
    // no further output reports. IDs match generic native USB container rows.
    let current = super::collect(true);
    let current = unique(&current);
    let rows = measured
        .into_iter()
        .filter_map(|(key, c, r)| {
            let now = current.get(&key)?;
            if now.usb_node != c.usb_node || now.container != c.container || !physical_unique(now) {
                return None;
            }
            let m = model(c.vid, c.pid)?;
            Some(Device {
                id: super::stable(&format!("usb:{}", c.physical_id.to_ascii_lowercase()))?,
                name: m.name.into(),
                kind: Kind::Headset,
                battery: r.battery,
                charging: r.charging,
                source: Source::HeadsetControl,
                container: c.container.clone(),
                estimated: m.estimated,
            })
        })
        .collect();
    if config.cancelled() {
        vec![]
    } else {
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn text(vid: u16, pid: u16, body: &str) -> Vec<u8> {
        format!("Found 1 supported device(s):\r\n {} (fixture USB) [0x{vid:04x}:0x{pid:04x}]\r\nBattery:\r\n{body}\r\n", model(vid, pid).unwrap().name).into_bytes()
    }
    #[test]
    fn strict_battery_output() {
        let (v, p) = (0x1038, 0x2232);
        let m = model(v, p).unwrap();
        let parse = |s: &str| parse_output(&text(v, p, s), v, p, m);
        assert_eq!(parse("\tStatus: BATTERY_AVAILABLE\r\n\tLevel: 87%"), Some(Reading { battery: Some(87), charging: Some(false) }));
        assert_eq!(parse("Status: BATTERY_CHARGING"), Some(Reading { battery: None, charging: Some(true) }));
        assert_eq!(parse("Status: BATTERY_CHARGING\nLevel: 0%\nVoltage: 3900 mV"), Some(Reading { battery: Some(0), charging: Some(true) }));
        for s in [
            "Status: BATTERY_AVAILABLE",
            "Status: BATTERY_UNAVAILABLE\nLevel: 100%",
            "Status: BATTERY_TIMEOUT\nLevel: 70%",
            "Status: BATTERY_AVAILABLE\nLevel: 101%",
            "Status: BATTERY_AVAILABLE\nLevel: -1%",
            "Status: BATTERY_AVAILABLE\nLevel: 50%\nLevel: 50%",
            "Status: BATTERY_AVAILABLE\nLevel: 70%\nSidetone: 4",
        ] {
            assert_eq!(parse(s), None);
        }
        assert_eq!(parse_output(&text(v, p, "Status: BATTERY_AVAILABLE\nLevel: 90%"), v, 0x2253, m), None);
        assert_eq!(parse_output(&vec![b'x'; MAX_OUTPUT + 1], v, p, m), None);
    }
    #[test]
    fn fixed_read_only_arguments_and_reviewed_models() {
        let a = args(0x1038, 0x220e).unwrap();
        assert_eq!(a, ["--battery", "--output", "standard", "--device", "1038:220e", "--timeout", "500"]);
        assert!(model(0x1038, 0x220e).unwrap().estimated);
        assert!(model(0x1038, 0x2202).unwrap().estimated);
        assert!(!model(0x1038, 0x22a1).unwrap().estimated);
        assert!(model(0x046d, 0x0a66).unwrap().estimated);
        assert!(args(0x046d, 0x0943).is_none());
        assert!(args(0x046d, 0xc539).is_none());
        assert!(args(0xf00b, 0xa00c).is_none());
        assert!(model(0x1038, 0x1280).is_none()); // wired GameDAC
    }
    #[test]
    fn private_scratch_seals_adjacent_files_and_cleans_only_own_image() {
        assert!(Scratch::stage(b"MZnot-an-approved-image", RELEASES[0].1).is_none());
        let (mut scratch, sid) = Scratch::create().expect("private local scratch");
        let directory = scratch.directory.clone();
        // Disposable non-executable bytes, no external binary launched or staged.
        scratch.write_and_seal(b"fixture-not-an-executable", &sid).expect("seal directory");
        assert!(scratch.only_owned_image());
        assert!(OpenOptions::new().write(true).create_new(true).open(directory.join("unexpected.dll")).is_err());
        assert_eq!(std::fs::read(&scratch.exe).unwrap(), b"fixture-not-an-executable");
        drop(scratch);
        assert!(!directory.exists());
    }
    #[test]
    fn approval_is_explicit_and_setup_never_matches() {
        let known = RELEASES[0].1.to_string();
        let local = PathBuf::from(r"C:\Trusted\headsetcontrol.exe");
        assert!(ApprovedHeadsetControl::restore(local.clone(), known.clone()).is_some());
        assert!(ApprovedHeadsetControl::restore(local, "f".repeat(64)).is_none());
        for path in [r"headsetcontrol.exe", r"\\server\share\headsetcontrol.exe", r"C:\Trusted\headsetcontrol-windows-x86_64-setup.exe", r"C:\Trusted\cmd.exe", r"C:\Trusted\..\headsetcontrol.exe"] {
            assert!(ApprovedHeadsetControl::restore(path.into(), known.clone()).is_none());
        }
    }
    #[test]
    fn pnp_uniqueness_independent_of_hid_visibility() {
        let list = |ids: &[&str]| ids.iter().flat_map(|s| s.encode_utf16().chain(std::iter::once(0))).chain(std::iter::once(0)).collect::<Vec<_>>();
        let expected = r"USB\VID_1038&PID_2232\unitA";
        let iface = r"USB\VID_1038&PID_2232&MI_01\unitA";
        assert!(exact_usb_parent_id(&list(&[expected, iface]), expected, 0x1038, 0x2232));
        assert!(!exact_usb_parent_id(&list(&[expected, r"USB\VID_1038&PID_2232\unitB"]), expected, 0x1038, 0x2232));
        assert!(!exact_usb_parent_id(&list(&[iface]), expected, 0x1038, 0x2232));
        assert!(!exact_usb_parent_id(&list(&[expected]), r"USB\VID_1038&PID_2232\unitB", 0x1038, 0x2232));
    }
    // Isolated subprocess fixture; no HeadsetControl executable/hardware is used.
    #[test]
    #[ignore = "spawned only by bounded_capture_uses_owned_child"]
    fn capture_fixture() {
        match std::env::var("SMOOTH_CAPTURE_FIXTURE").as_deref() {
            Ok("valid") => println!("battery-fixture"),
            Ok("oversize") => print!("{}", "x".repeat(MAX_OUTPUT * 2)),
            Ok("slow") => std::thread::sleep(Duration::from_secs(3)),
            _ => {}
        }
    }
    fn fixture_command(mode: &str) -> Command {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "radio_battery::headsetcontrol::tests::capture_fixture", "--ignored", "--nocapture", "--test-threads=1"])
            .env("SMOOTH_CAPTURE_FIXTURE", mode)
            .creation_flags(CREATE_NO_WINDOW.0);
        c
    }
    #[test]
    fn cloned_approval_revoke_cancels_owned_process() {
        let approved = ApprovedHeadsetControl::restore(PathBuf::from(r"C:\Trusted\headsetcontrol.exe"), RELEASES[0].1.into()).unwrap();
        let other = approved.clone();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            other.revoke();
        });
        let start = Instant::now();
        assert!(capture(fixture_command("slow"), start + Duration::from_secs(3), Some(&approved.revoked)).is_none());
        worker.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(approved.cancelled());
        assert!(!approved.available());
        assert!(capture(fixture_command("valid"), Instant::now() + Duration::from_secs(3), Some(&approved.revoked)).is_none());
        assert!(capture(fixture_command("valid"), Instant::now() + Duration::from_secs(3), None).is_some());
    }
    #[test]
    fn bounded_capture_uses_owned_child() {
        let valid = capture(fixture_command("valid"), Instant::now() + Duration::from_secs(3), None).unwrap();
        assert!(String::from_utf8_lossy(&valid).contains("battery-fixture"));
        assert!(capture(fixture_command("oversize"), Instant::now() + Duration::from_secs(3), None).is_none());
        let start = Instant::now();
        assert!(capture(fixture_command("slow"), start + Duration::from_millis(200), None).is_none());
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(capture(fixture_command("valid"), Instant::now() + Duration::from_secs(3), None).is_some());
    }
    #[test]
    fn identical_receivers_are_ambiguous() {
        let row = |node, container: &str| Collection {
            path: vec![],
            vid: 0x1038,
            pid: 0x2232,
            usb_node: node,
            hid_node: node,
            container: Some(container.into()),
            physical_id: container.into(),
            model: String::new(),
            product: String::new(),
            page: 1,
            usage: 2,
            input: 0,
            output: 0,
            passive_xenta: false,
            feature: None,
            reported: None,
        };
        let pair = [row(8, "container:a"), row(8, "container:a")];
        assert_eq!(unique(&pair).len(), 1);
        let pair = [row(8, "container:a"), row(9, "container:b")];
        assert!(unique(&pair).is_empty());
        let pair = [row(8, "container:a"), row(9, "container:a")];
        assert!(unique(&pair).is_empty());
        let mut missing = row(8, "container:a");
        missing.container = None;
        let pair = [missing, row(8, "container:a")];
        assert!(unique(&pair).is_empty());
    }
}
