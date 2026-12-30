//! Consent and asynchronous file selection for the optional portable provider.
//! Selecting a file inspects its exact digest; only a second explicit action
//! stores approval. Nothing here locates, downloads, installs, or runs a binary.
use smooth_core::config::HeadsetControlApproval;
use smooth_platform::radio_battery::{ApprovedHeadsetControl, Device, Source};
use crate::jobs::{Link, Msg};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Disabled,
    PreviewDisabled,
    Choosing,
    Candidate { version: &'static str, path: String },
    Checking,
    Verified { version: &'static str },
    Invalid,
    PickerFailed,
}

pub enum Picked {
    Cancelled,
    Invalid,
    Failed,
    Verified(ApprovedHeadsetControl),
}

/// Only an explicitly accepted candidate or the exact persisted pair can become
/// the active provider. The candidate is temporary and cannot reach the worker.
#[derive(Default)]
pub struct Consent {
    generation: u64,
    approved: Option<ApprovedHeadsetControl>,
    candidate: Option<ApprovedHeadsetControl>,
    choosing: bool,
}
impl Consent {
    pub fn generation(&self) -> u64 { self.generation }
    pub fn accepts(&self, generation: u64) -> bool { self.generation == generation }
    pub fn approved(&self) -> Option<&ApprovedHeadsetControl> { self.approved.as_ref() }

    pub fn configure(&mut self, cfg: Option<&HeadsetControlApproval>) -> Status {
        self.generation = self.generation.wrapping_add(1);
        if let Some(previous) = self.approved.take() {
            previous.revoke(); // stops only that trusted provider's in-flight command
        }
        self.candidate = None;
        self.approved = cfg.and_then(|c| ApprovedHeadsetControl::restore(PathBuf::from(&c.path), c.sha256.clone()));
        match (cfg, self.approved.as_ref()) {
            (None, _) => Status::Disabled,
            (Some(_), Some(_)) => Status::Checking,
            (Some(_), None) => Status::Invalid,
        }
    }
    pub fn begin_choose(&mut self, configured: bool) -> bool {
        if configured || self.choosing || self.candidate.is_some() {
            return false;
        }
        self.choosing = true;
        true
    }
    pub fn picked(&mut self, picked: Picked, configured: bool) -> Option<Status> {
        if !std::mem::take(&mut self.choosing) || configured {
            return None;
        }
        Some(match picked {
            Picked::Cancelled => Status::Disabled,
            Picked::Invalid => Status::Invalid,
            Picked::Failed => Status::PickerFailed,
            Picked::Verified(a) => {
                if let Some(path) = a.path().to_str() {
                    let status = Status::Candidate { version: a.version(), path: path.into() };
                    self.candidate = Some(a);
                    status
                } else {
                    Status::Invalid
                }
            }
        })
    }
    pub fn accept(&mut self, configured: bool) -> Option<HeadsetControlApproval> {
        if configured || self.choosing { return None; }
        let a = self.candidate.take()?;
        Some(HeadsetControlApproval { path: a.path().to_str()?.into(), sha256: a.sha256().into() })
    }
    pub fn discard_candidate(&mut self) {
        self.candidate = None;
    }
    pub fn verified_status(&self, generation: u64, verified: bool) -> Option<Status> {
        if !self.accepts(generation) { return None; }
        let approved = self.approved.as_ref()?;
        Some(if verified {
            Status::Verified { version: approved.version() }
        } else {
            Status::Invalid
        })
    }
}
impl Drop for Consent {
    fn drop(&mut self) {
        if let Some(a) = &self.approved {
            a.revoke();
        }
    }
}

/// A platform file picker is opened only from the settings button. Its STA
/// thread remains independent of the shell's input and graphics message loops.
pub fn choose(link: &Link, owner: isize, title: &'static str) {
    let send = link.clone();
    let thread = std::thread::Builder::new().name("HeadsetControl file picker".into()).spawn(move || {
        send.send(Msg::HeadsetControlPicked(pick_file(owner, title)));
    });
    if thread.is_err() {
        link.send(Msg::HeadsetControlPicked(Picked::Failed));
    }
}
/// A monitor's input HWND can disappear while the picker STA is starting.
/// Do not give a possibly recycled handle modal ownership over another process.
pub(crate) fn picker_owner(owner: isize) -> Option<windows::Win32::Foundation::HWND> {
    use windows::Win32::UI::WindowsAndMessaging::*;
    if owner == 0 { return None; }
    let hwnd = smooth_platform::util::hwnd(owner);
    unsafe {
        let mut pid = 0;
        if !IsWindow(Some(hwnd)).as_bool() || GetWindowThreadProcessId(hwnd, Some(&mut pid)) == 0 || pid != std::process::id() {
            return None;
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut class).max(0) as usize;
        if !class[..n].iter().copied().eq("SmoothShell".encode_utf16()) { return None; }
        let mut title = [0u16; 64];
        let n = GetWindowTextW(hwnd, &mut title).max(0) as usize;
        title[..n].iter().copied().eq(smooth_core::APP.encode_utf16()).then_some(hwnd)
    }
}
fn pick_file(owner: isize, title: &str) -> Picked {
    use windows::core::{HSTRING, HRESULT, w};
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{*, Common::COMDLG_FILTERSPEC};
    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_err() {
            return Picked::Failed;
        }
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) { unsafe { CoUninitialize(); } }
        }
        let _apartment = Apartment;
        let select = || -> windows::core::Result<Option<PathBuf>> {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR | FOS_NODEREFERENCELINKS | FOS_DONTADDTORECENT)?;
            dialog.SetTitle(&HSTRING::from(title))?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: w!("HeadsetControl (.exe)"),
                pszSpec: w!("headsetcontrol.exe;headsetcontrol-windows-x86_64.exe"),
            }])?;
            if let Err(e) = dialog.Show(picker_owner(owner)) {
                if e.code() == HRESULT::from_win32(1223) { return Ok(None); }
                return Err(e);
            }
            let file = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            Ok(Some(PathBuf::from(smooth_platform::util::take(file))))
        };
        match select() {
            Ok(None) => Picked::Cancelled,
            Ok(Some(path)) => ApprovedHeadsetControl::inspect(&path).map_or(Picked::Invalid, Picked::Verified),
            Err(_) => Picked::Failed,
        }
    }
}

#[derive(Clone)]
struct Request {
    generation: u64,
    provider: Option<ApprovedHeadsetControl>,
    scan: bool,
}
impl Request {
    fn supersede(&mut self, older: Option<Self>) {
        if let Some(old) = older {
            if old.generation == self.generation {
                self.scan |= old.scan;
            }
        }
    }
}
/// Withdrawal or validation failure removes only this adapter's own readings.
/// Independent Windows, HID, Bluetooth and previously configured vendor sources
/// must not disappear as a consequence of withdrawing this external permission.
pub fn strip_adapter_rows(devices: &mut Vec<Device>) -> bool {
    let n = devices.len();
    devices.retain(|d| d.source != Source::HeadsetControl);
    n != devices.len()
}

pub struct Snapshot {
    pub generation: u64,
    pub started: Instant,
    pub devices: Option<Vec<Device>>,
    pub verified: Option<bool>,
}

/// At most one in-flight scan and one latest pending request. A config change
/// replaces queued requests; an old in-flight batch cannot reattach its rows.
pub struct Worker {
    pending: Arc<Mutex<Option<Request>>>,
    wake: mpsc::SyncSender<()>,
}
impl Worker {
    pub fn start(link: &Link) -> Self {
        let pending: Arc<Mutex<Option<Request>>> = Default::default();
        let (wake, rx) = mpsc::sync_channel::<()>(1);
        let (requests, send) = (pending.clone(), link.clone());
        smooth_platform::util::thread("receiver batteries", move || {
            while rx.recv().is_ok() {
                while rx.try_recv().is_ok() {}
                let Some(req) = requests.lock().unwrap_or_else(|e| e.into_inner()).take() else { continue };
                let started = Instant::now();
                let mut verified = req.provider.as_ref().map(ApprovedHeadsetControl::available);
                let mut devices = req.scan.then(|| {
                    smooth_platform::radio_battery::scan_with_headsetcontrol(req.provider.as_ref().filter(|_| verified == Some(true)))
                });
                // The image may have changed or the consent been revoked while
                // the native scan was in progress. Never publish its old rows.
                if req.scan && verified == Some(true) {
                    verified = req.provider.as_ref().map(ApprovedHeadsetControl::available);
                    if verified != Some(true) {
                        if let Some(devices) = &mut devices {
                            strip_adapter_rows(devices);
                        }
                    }
                }
                send.send(Msg::RadioDevices(Snapshot { generation: req.generation, started, devices, verified }));
            }
        });
        Self { pending, wake }
    }
    pub fn request(&self, consent: &Consent, scan: bool) {
        let mut req = Request { generation: consent.generation(), provider: consent.approved().cloned(), scan };
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        req.supersede(pending.take());
        *pending = Some(req);
        // A waiting notification already wakes the worker and reads the most recent request.
        let _ = self.wake.try_send(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn preview() -> ApprovedHeadsetControl {
        // Exact supported digest, synthetic missing file. Restore itself never runs or
        // reads the provider, and all these tests deliberately avoid available()/scan.
        ApprovedHeadsetControl::restore(PathBuf::from(r"C:\Smooth-test\headsetcontrol.exe"),
            "7655c4f43206a7e53891e86134d5f5b54009c00ec98fd6d6d7095ed218399c96".into()).unwrap()
    }
    #[test]
    fn choosing_and_inspecting_never_enables_the_adapter() {
        let mut c = Consent::default();
        assert_eq!(c.configure(None), Status::Disabled);
        assert!(c.accept(false).is_none());
        assert!(c.begin_choose(false));
        assert!(!c.begin_choose(false));
        assert!(matches!(c.picked(Picked::Verified(preview()), false), Some(Status::Candidate { .. })));
        assert!(c.approved().is_none());
        assert!(!c.begin_choose(false));
        let cfg = c.accept(false).unwrap();
        assert!(c.approved().is_none(), "only configure after explicit consent may activate");
        let old = c.generation();
        assert_eq!(c.configure(Some(&cfg)), Status::Checking);
        assert!(c.approved().is_some());
        assert!(!c.accepts(old));
        assert!(c.accepts(c.generation()));
        assert_eq!(c.verified_status(old, true), None, "ignore stale result");
        assert_eq!(c.verified_status(c.generation(), false), Some(Status::Invalid));
        assert_eq!(c.verified_status(c.generation(), true), Some(Status::Verified { version: "4.4.0" }));
        let generation = c.generation();
        assert_eq!(c.configure(None), Status::Disabled);
        assert!(c.approved().is_none());
        assert!(c.verified_status(generation, true).is_none());
    }
    #[test]
    fn cancelled_or_invalid_selection_remains_disabled() {
        let mut c = Consent::default();
        for (picked, expected) in [(Picked::Cancelled, Status::Disabled), (Picked::Invalid, Status::Invalid), (Picked::Failed, Status::PickerFailed)] {
            assert!(c.begin_choose(false));
            assert_eq!(c.picked(picked, false), Some(expected));
            assert!(c.accept(false).is_none());
            assert!(c.approved().is_none());
        }
        let invalid = HeadsetControlApproval { path: "headsetcontrol.exe".into(), sha256: "not-a-digest".into() };
        assert_eq!(c.configure(Some(&invalid)), Status::Invalid);
        assert!(!c.begin_choose(true));
        assert!(c.approved().is_none());
    }
    #[test]
    fn removing_the_adapter_preserves_independent_readings() {
        let mut rows: Vec<_> = [Source::HidBattery, Source::Hidpp, Source::WindowsProperty, Source::Vendor, Source::HeadsetControl]
            .into_iter().enumerate().map(|(i, source)| Device { id: format!("receiver:{i}"), name: "Mock".into(), source, battery: Some(70), ..Default::default() }).collect();
        assert!(strip_adapter_rows(&mut rows));
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|d| d.battery == Some(70) && d.source != Source::HeadsetControl));
        assert!(!strip_adapter_rows(&mut rows));
    }
    #[test]
    fn discard_before_consent_removes_candidate() {
        let mut c = Consent::default();
        assert!(c.begin_choose(false));
        assert!(matches!(c.picked(Picked::Verified(preview()), false), Some(Status::Candidate { .. })));
        c.discard_candidate();
        assert!(c.accept(false).is_none());
        assert!(c.begin_choose(false));
        assert!(c.approved().is_none());
    }
    #[test]
    fn pending_work_coalesces_without_reusing_an_old_generation() {
        let mut current = Request { generation: 4, provider: None, scan: false };
        current.supersede(Some(Request { generation: 4, provider: None, scan: true }));
        assert!(current.scan);
        let mut newer = Request { generation: 5, provider: None, scan: false };
        newer.supersede(Some(current));
        assert!(!newer.scan);
        assert!(newer.provider.is_none());
    }
}
