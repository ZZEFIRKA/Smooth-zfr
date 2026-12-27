//! Current capture sessions for the microphone and ConsentStore metadata for the camera.
//! Metadata only: this watcher never opens an audio stream or camera.
use crate::Post;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::{GetSystemTimeAsFileTime, GetTickCount64};
use windows::Win32::System::Threading::*;

#[path = "privacy_model.rs"]
mod model;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct InUse {
    /// Program paths or app ids.
    pub microphone: Vec<String>,
    pub camera: Vec<String>,
}
const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}
impl Key {
    fn open(root: HKEY, path: &str, access: REG_SAM_FLAGS) -> Option<Self> {
        let mut k = HKEY::default();
        unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, access, &mut k) }.is_ok().then(|| Self(k))
    }
    fn sub(&self, name: &str) -> Option<Self> {
        Self::open(self.0, name, KEY_READ)
    }
    fn children(&self) -> Vec<String> {
        let mut out = vec![];
        for i in 0.. {
            let (mut b, mut n) = ([0u16; 256], 256u32);
            if unsafe { RegEnumKeyExW(self.0, i, Some(PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None) }.is_err() {
                break;
            }
            // Avoid attributing an app to a lossy replacement-character alias.
            if let Some(name) = b.get(..n as usize).and_then(|b| String::from_utf16(b).ok()).filter(|s| !s.is_empty()) {
                out.push(name);
            }
        }
        out
    }
    fn qword(&self, name: PCWSTR) -> Option<u64> {
        let (mut raw, mut n, mut kind) = ([0u8; 8], 8u32, REG_VALUE_TYPE::default());
        let result = unsafe {
            RegGetValueW(self.0, PCWSTR::null(), name, RRF_RT_REG_QWORD,
                Some(&mut kind), Some(raw.as_mut_ptr().cast()), Some(&mut n))
        };
        (result.is_ok() && n == 8 && kind == REG_QWORD).then(|| u64::from_le_bytes(raw))
    }
    fn times(&self) -> model::Times {
        (self.qword(w!("LastUsedTimeStart")), self.qword(w!("LastUsedTimeStop")))
    }
}
struct Event(HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn using(root: &Key, what: &str) -> Vec<(String, u64)> {
    let Some(base) = root.sub(what) else { return vec![] };
    let active = |parent: &Key, name: &str| {
        let app = parent.sub(name)?;
        model::stable_open(app.times(), app.times())
    };
    let mut out: Vec<_> = base.children().into_iter()
        .filter(|c| !c.eq_ignore_ascii_case("NonPackaged"))
        .filter_map(|c| active(&base, &c).map(|start| (c, start))).collect();
    if let Some(desktop) = base.sub("NonPackaged") {
        out.extend(desktop.children().into_iter()
            .filter_map(|c| active(&desktop, &c).map(|start| (c.replace('#', "\\"), start))));
    }
    out
}
fn clock(guard: &mut model::BootGuard) -> Option<model::Window> {
    let before = unsafe { GetTickCount64() };
    let now = unsafe { GetSystemTimeAsFileTime() };
    let after = unsafe { GetTickCount64() };
    guard.sample(before, (u64::from(now.dwHighDateTime) << 32) | u64::from(now.dwLowDateTime), after)
}
fn current(rows: Vec<(String, u64)>, clock: Option<model::Window>) -> Vec<String> {
    let mut out: Vec<_> = rows.into_iter()
        .filter(|(_, start)| clock.is_some_and(|c| c.contains(*start)))
        .map(|(name, _)| name)
        // Preserve the existing exclusion of Windows' own system components.
        .filter(|p| !p.to_lowercase().contains("\\windows\\system32\\"))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Reports recorded active identities now and on every change; sleeps in
/// between. A missing/ambiguous record is not proof the device is idle.
pub fn watch(post: Post<InUse>) {
    crate::util::thread("privacy", move || unsafe {
        let Ok(raw) = CreateEventW(None, false, false, None) else { return };
        let e = Event(raw);
        // Drop the key before the event; closing the key also finishes the
        // outstanding asynchronous RegNotify wait, if any.
        let Some(k) = Key::open(HKEY_CURRENT_USER, STORE, KEY_NOTIFY | KEY_READ) else { return };
        use std::os::windows::io::{AsRawHandle,FromRawHandle,OwnedHandle};
        let Ok(raw_mic)=CreateEventW(None,false,false,None) else{return};
        let signal=std::sync::Arc::new(OwnedHandle::from_raw_handle(raw_mic.0));
        let wake=signal.clone();
        let mut ears=crate::audio::Ears::new(move||{let _=SetEvent(HANDLE(wake.as_raw_handle()));}).ok();
        let mut arm=true;
        let mut last = InUse::default();
        let mut boot = model::BootGuard::default();
        let mut raced = 0u8;
        loop {
            if arm && RegNotifyChangeKeyValue(k.0, true, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_SECURITY, Some(e.0), true).is_err() {
                break;
            }
            let microphone=ears.as_mut().map(|m|m.recording());
            let fallback=if microphone.is_none(){using(&k,"microphone")}else{vec![]};
            let camera = using(&k, "webcam");
            let clock = clock(&mut boot);
            let mut microphone=microphone.unwrap_or_else(||current(fallback,clock));
            microphone.retain(|p|!p.to_lowercase().contains("\\windows\\system32\\"));
            let now = InUse { microphone, camera: current(camera, clock) };
            // Do not publish a scan known to have raced an update. This is an
            // auto-reset event, so the consumed one-shot can be rearmed.
            match WaitForSingleObject(e.0, 0) {
                WAIT_OBJECT_0 => {
                    arm=true;
                    raced = raced.saturating_add(1);
                    // A continuously changing store cannot keep the last
                    // active identity displayed indefinitely, nor spin hot.
                    if raced >= 3 && last != InUse::default() {
                        last = InUse::default();
                        post(last.clone());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                },
                WAIT_TIMEOUT => { raced = 0; },
                _ => break,
            }
            if now != last {
                last = now.clone();
                post(now);
            }
            let woke=WaitForMultipleObjects(&[e.0,HANDLE(signal.as_raw_handle())],false,INFINITE);
            arm=woke==WAIT_OBJECT_0;
            if !arm && woke.0!=WAIT_OBJECT_0.0+1 {break;}
        }
        // A dead watcher may no longer claim its last active app is current.
        if last != InUse::default() {
            post(InUse::default());
        }
    });
}
