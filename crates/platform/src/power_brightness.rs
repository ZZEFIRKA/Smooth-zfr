//! Brightness control tied to the actual display path and the backend which was
//! successfully probed. A stale HMONITOR or a failed DDC request cannot write
//! to the system-wide LCD endpoint.
use crate::Post;
use std::sync::{Arc, atomic::{AtomicU64,Ordering}, mpsc::{channel,Sender,SendError}};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::core::w;

#[path = "power_brightness_model.rs"]
mod model;
use model::{Backend, Binding, Connector, Identity, Path, Registry, WriteResult};
pub use model::{Screen, Target, merge_preview, screen_for_monitor};

#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    Refresh,
    Set(Target, f32),
}

/// Topology epoch accompanies even an empty snapshot, so a queued reply from
/// before WM_DISPLAYCHANGE cannot repopulate obsolete controls.
#[derive(Debug)]
pub struct Snapshot {pub epoch:u64,pub screens:Vec<Screen>}
#[derive(Clone)]
pub struct Controller {tx:Sender<Cmd>,epoch:Arc<AtomicU64>}
impl Controller {
    pub fn send(&self,cmd:Cmd)->Result<(),SendError<Cmd>> {self.tx.send(cmd)}
    pub fn invalidate(&self)->u64 {
        let next=self.epoch.fetch_update(Ordering::AcqRel,Ordering::Acquire,|old|old.checked_add(1)).map_or(u64::MAX,|old|old+1);
        let _=self.tx.send(Cmd::Refresh);
        next
    }
}

fn connector(value: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> Connector {
    match value {
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS |
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED => Connector::Internal,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HD15 | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DVI |
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_SVIDEO | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_COMPOSITE_VIDEO |
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_COMPONENT_VIDEO | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_D_JPN |
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_SDI | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_SDTVDONGLE |
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL |
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EXTERNAL | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_USB_TUNNEL |
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_WIRED => Connector::Wired,
        _ => Connector::Other,
    }
}
fn paths(flags: QUERY_DISPLAY_CONFIG_FLAGS) -> Option<Vec<DISPLAYCONFIG_PATH_INFO>> {
    // The topology may grow between sizing and querying. Retry a bounded number
    // of times; no old/partial path list is authoritative after an error.
    for _ in 0..3 {
        let (mut n,mut modes)=(0,0);
        if unsafe {GetDisplayConfigBufferSizes(flags,&mut n,&mut modes)} != ERROR_SUCCESS || n>4096 || modes>8192 {return None;}
        if n==0 {return Some(Vec::new());}
        if modes==0 {return None;}
        let mut p=vec![DISPLAYCONFIG_PATH_INFO::default();n as usize];
        let mut m=vec![DISPLAYCONFIG_MODE_INFO::default();modes as usize];
        match unsafe {QueryDisplayConfig(flags,&mut n,p.as_mut_ptr(),&mut modes,m.as_mut_ptr(),None)} {
            ERROR_SUCCESS if n as usize<=p.len() && modes as usize<=m.len() => {p.truncate(n as usize);return Some(p);}
            ERROR_INSUFFICIENT_BUFFER=>continue,
            _=>return None,
        }
    }
    None
}
fn source_name(p: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let mut info=DISPLAYCONFIG_SOURCE_DEVICE_NAME {header:DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type:DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,size:size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
        adapterId:p.sourceInfo.adapterId,id:p.sourceInfo.id,
    },..Default::default()};
    (unsafe {DisplayConfigGetDeviceInfo(&mut info.header)}==0).then(|| crate::util::text(&info.viewGdiDeviceName).to_lowercase()).filter(|s|!s.is_empty())
}
fn target_path(p: &DISPLAYCONFIG_PATH_INFO) -> String {
    let mut info=DISPLAYCONFIG_TARGET_DEVICE_NAME {header:DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type:DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,size:size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
        adapterId:p.targetInfo.adapterId,id:p.targetInfo.id,
    },..Default::default()};
    if unsafe {DisplayConfigGetDeviceInfo(&mut info.header)}!=0 { return String::new(); }
    // The retained path identifies the actual monitor device instance, not a
    // friendly model name. It is only used privately for exact revalidation.
    if connector(info.outputTechnology)!=connector(p.targetInfo.outputTechnology) {return String::new();}
    crate::util::text(&info.monitorDevicePath).to_lowercase()
}
fn row(p: &DISPLAYCONFIG_PATH_INFO, source: String) -> Path {
    Path {source, device:target_path(p), adapter:(p.targetInfo.adapterId.LowPart,p.targetInfo.adapterId.HighPart),
        target:p.targetInfo.id, connector:connector(p.targetInfo.outputTechnology),available:p.targetInfo.targetAvailable.as_bool()}
}
fn active() -> Option<Vec<Identity>> {
    let mut rows=Vec::new();
    for p in paths(QDC_ONLY_ACTIVE_PATHS)? {
        // A failed source lookup could hide a clone of a known source. Refuse
        // the snapshot rather than guess. Unknown targets remain in its rows.
        rows.push(row(&p,source_name(&p)?));
    }
    let monitors=crate::util::monitors().into_iter().map(|m|(m.id,m.name.to_lowercase())).collect::<Vec<_>>();
    Some(model::identify(&monitors,&rows))
}
fn internal_paths() -> Option<Vec<Path>> {
    // Include connected inactive paths, which may identify another internal
    // panel. The same panel can have more than one possible source path.
    Some(paths(QDC_ALL_PATHS)?.iter().filter(|p|p.targetInfo.targetAvailable.as_bool() && connector(p.targetInfo.outputTechnology)!=Connector::Wired)
        .map(|p|row(p,String::new())).collect())
}
fn current(binding: &Binding) -> bool {
    let Some(active)=active() else{return false};
    let all=(binding.backend==Backend::Panel).then(internal_paths).flatten();
    model::still_bound(binding,&active,all.as_deref())
}

struct Physical([PHYSICAL_MONITOR;1]);
impl Physical {
    fn open(m:isize)->Option<Self> {
        unsafe {
            let m=HMONITOR(m as _);let mut count=0;
            GetNumberOfPhysicalMonitorsFromHMONITOR(m,&mut count).ok()?;
            if count!=1 { return None; } // cloned/multi-target logical monitor
            let mut p=[PHYSICAL_MONITOR::default()];
            GetPhysicalMonitorsFromHMONITOR(m,&mut p).ok()?;
            let physical=Self(p);
            let (mut caps,mut temperature)=(0,0);
            if GetMonitorCapabilities(physical.handle(),&mut caps,&mut temperature)==0 || caps&MC_CAPS_BRIGHTNESS==0 {return None;}
            Some(physical)
        }
    }
    fn handle(&self)->HANDLE{self.0[0].hPhysicalMonitor}
    fn range(&self)->Option<(u32,u32,u32)> {
        let (mut lo,mut now,mut hi)=(0,0,0);
        (unsafe {GetMonitorBrightness(self.handle(),&mut lo,&mut now,&mut hi)}!=0 && hi>lo && lo<=now && now<=hi).then_some((lo,now,hi))
    }
    fn level(&self)->Option<f32>{let (lo,now,hi)=self.range()?;Some((now-lo) as f32/(hi-lo) as f32)}
    fn write(&self,binding:&Binding,value:f32,live:&impl Fn()->bool)->WriteResult {
        let Some((lo,now,hi))=self.range() else{return WriteResult::unavailable()};
        if !current(binding) || !live() {return WriteResult::unavailable();}
        let desired=lo+(((hi-lo) as f64*value as f64).round() as u32).min(hi-lo);
        let accepted=desired==now || unsafe {SetMonitorBrightness(self.handle(),desired)}!=0;
        let measured=self.level().filter(|_|current(binding)&&live());
        WriteResult{accepted,measured}
    }
}
impl Drop for Physical {
    fn drop(&mut self){let _=unsafe{DestroyPhysicalMonitors(&self.0)};}
}

const QUERY_SUPPORTED: u32=0x23_0494;
const QUERY:u32=0x23_0498;
const SET:u32=0x23_049C;
struct Lcd(HANDLE);
impl Lcd {
    fn open()->Option<Self>{unsafe{CreateFileW(w!(r"\\.\LCD"),0,FILE_SHARE_READ|FILE_SHARE_WRITE,None,OPEN_EXISTING,Default::default(),None).ok().map(Self)}}
    fn levels(&self)->Option<Vec<u8>> {
        let mut bytes=[0u8;256];let mut n=0;
        unsafe{DeviceIoControl(self.0,QUERY_SUPPORTED,None,0,Some(bytes.as_mut_ptr().cast()),bytes.len() as u32,Some(&mut n),None).ok()?;}
        let levels=bytes.get(..n as usize)?;
        (!levels.is_empty() && levels.iter().all(|v|*v<=100)).then(||levels.to_vec())
    }
    fn state(&self)->Option<([u8;3],u8)> {
        let mut bytes=[0u8;3];let mut n=0;
        unsafe{DeviceIoControl(self.0,QUERY,None,0,Some(bytes.as_mut_ptr().cast()),bytes.len() as u32,Some(&mut n),None).ok()?;}
        let policy=power_policy()?;
        (n==3 && bytes[1]<=100 && bytes[2]<=100).then_some((bytes,policy))
    }
    fn level(&self)->Option<f32>{let (bytes,policy)=self.state()?;Some(f32::from(bytes[policy as usize])/100.)}
    fn write(&self,binding:&Binding,value:f32,live:&impl Fn()->bool)->WriteResult {
        let Some(levels)=self.levels() else{return WriteResult::unavailable()};
        let Some(desired)=model::nearest_level(&levels,value) else{return WriteResult::unavailable()};
        let Some((bytes,policy))=self.state() else{return WriteResult::unavailable()};
        if !current(binding) || power_policy()!=Some(policy) || !live() {return WriteResult::unavailable();}
        // The global endpoint was resolved to one actual internal path before
        // any SET. Use only a reported level for the current AC/DC profile.
        let payload=[policy,desired,desired];let mut n=0;
        let accepted=bytes[policy as usize]==desired || unsafe{DeviceIoControl(self.0,SET,Some(payload.as_ptr().cast()),payload.len() as u32,None,0,Some(&mut n),None).is_ok()};
        let measured=self.level().filter(|_|current(binding)&&live());
        WriteResult{accepted,measured}
    }
}
impl Drop for Lcd {fn drop(&mut self){let _=unsafe{CloseHandle(self.0)};}}
fn power_policy()->Option<u8> {
    let mut power=SYSTEM_POWER_STATUS::default();unsafe{GetSystemPowerStatus(&mut power).ok()?;}
    // Keep the other power policy untouched. The current source must be known.
    match power.ACLineStatus {1=>Some(1),0=>Some(2),_=>None}
}

fn built_in(t: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> bool {
    [DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED].contains(&t)
}
/// Windows counts the brightness of ordinary content on an HDR screen in thousandths of 80 nits.
/// Its own slider has a hundred steps, from 80 to 480 nits.
const DIMMEST: u32 = 1000;
const STEP: u32 = 50;
fn level_of(white: u32) -> f32 {
    (white.saturating_sub(DIMMEST) as f32 / STEP as f32 / 100.0).min(1.0)
}
fn white_of(level: f32) -> u32 {
    DIMMEST + STEP * (level.clamp(0.0, 1.0) * 100.0).round() as u32
}

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2`, which tells HDR from a wide range of colours.
#[repr(C)]
struct ColorInfo {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    encoding: u32,
    bits: u32,
    mode: u32,
}
#[repr(C)]
struct SetWhite {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    white: u32,
    last: u8,
}
const COLOR_INFO: i32 = 15;
const HDR: u32 = 2;
/// Not documented, though Twinkle Tray uses it too. So the answer is always checked.
const SET_WHITE: i32 = 0xFFFF_FFEE_u32 as i32;


fn header<T>(kind: i32, t: &DISPLAYCONFIG_PATH_TARGET_INFO) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(kind), size: size_of::<T>() as u32, adapterId: t.adapterId, id: t.id }
}
/// Whether a target shows HDR right now. Versions of Windows without the newer question only know "advanced colour".
fn shows_hdr(t: &DISPLAYCONFIG_PATH_TARGET_INFO) -> bool {
    unsafe {
        let mut c = ColorInfo { header: header::<ColorInfo>(COLOR_INFO, t), flags: 0, encoding: 0, bits: 0, mode: 0 };
        if DisplayConfigGetDeviceInfo(&mut c.header) == 0 {
            return c.mode == HDR;
        }
        let kind = DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO.0;
        let mut c = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO { header: header::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(kind, t), ..Default::default() };
        DisplayConfigGetDeviceInfo(&mut c.header) == 0 && c.Anonymous.value & 2 != 0
    }
}
/// The targets behind a screen on a cable that shows HDR; more than one when it is duplicated.
fn hdr_targets(m: isize) -> Vec<DISPLAYCONFIG_PATH_TARGET_INFO> {
    let Some(screen) = crate::util::monitors().into_iter().find(|s| s.id == m) else { return vec![] };
    unsafe {
        let (mut n, mut k) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n, &mut k) != ERROR_SUCCESS {
            return vec![];
        }
        let (mut paths, mut modes) = (vec![DISPLAYCONFIG_PATH_INFO::default(); n as usize], vec![DISPLAYCONFIG_MODE_INFO::default(); k as usize]);
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut n, paths.as_mut_ptr(), &mut k, modes.as_mut_ptr(), None) != ERROR_SUCCESS {
            return vec![];
        }
        paths.truncate(n as usize);
        let here = |p: &DISPLAYCONFIG_PATH_INFO| {
            let header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            };
            let mut s = DISPLAYCONFIG_SOURCE_DEVICE_NAME { header, ..Default::default() };
            DisplayConfigGetDeviceInfo(&mut s.header) == 0 && crate::util::text(&s.viewGdiDeviceName) == screen.name
        };
        // The panel of a laptop keeps its own brightness, with HDR too.
        paths.iter().filter(|p| here(p)).map(|p| p.targetInfo).filter(|t| !built_in(t.outputTechnology) && shows_hdr(t)).collect()
    }
}
/// A screen that shows HDR. Some of them take a brightness over the cable and then do nothing with it, so
/// this is the one Windows has for ordinary content, as in Settings → Display → HDR.
fn hdr(m: isize, set: Option<f32>) -> Option<f32> {

    let mut out = None;
    for t in hdr_targets(m) {
        unsafe {
            if let Some(v) = set {
                let s = SetWhite { header: header::<SetWhite>(SET_WHITE, &t), white: white_of(v), last: 1 };
                if DisplayConfigSetDeviceInfo(&s.header) != 0 {

                    return None;
                }
                out = set;
            } else {
                let kind = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL.0;
                let mut w = DISPLAYCONFIG_SDR_WHITE_LEVEL { header: header::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(kind, &t), ..Default::default() };
                if DisplayConfigGetDeviceInfo(&mut w.header) == 0 {
                    out = Some(level_of(w.SDRWhiteLevel));
                }
            }
        }
    }
    out
}

fn discover()->Vec<(Binding,f32)> {
    let Some(ids)=active() else{return Vec::new()};
    let all=ids.iter().any(|p|p.path.connector==Connector::Internal).then(internal_paths).flatten();
    let mut found=Vec::new();
    for identity in ids {
        // Preserve DDC on a single physical monitor if it is genuinely
        // supported. The global LCD endpoint is considered during DISCOVERY
        // only for a uniquely confirmed internal target, never on write error.
        if identity.path.connector == Connector::Wired {
            if let Some(level) = hdr(identity.monitor,None) {
                found.push((Binding{identity,backend:Backend::Hdr},level));
                continue;
            }
        }
        let ddc=Physical::open(identity.monitor).and_then(|p|p.level());
        if let Some(level)=ddc {
            found.push((Binding{identity,backend:Backend::Ddc},level));
        } else if all.as_deref().is_some_and(|paths|model::unique_internal(&identity,paths)) {
            if let Some(level)=Lcd::open().and_then(|lcd|{lcd.levels()?;lcd.level()}) {
                found.push((Binding{identity,backend:Backend::Panel},level));
            }
        }
    }
    // No stale topology snapshot can expose a now-different physical target.
    let Some(now)=active() else{return Vec::new()};
    let all=found.iter().any(|(b,_)|b.backend==Backend::Panel).then(internal_paths).flatten();
    found.retain(|(b,_)|model::still_bound(b,&now,all.as_deref()));
    found
}
fn write(binding:&Binding,value:f32,live:&impl Fn()->bool)->WriteResult {
    if !live() {return WriteResult::unavailable();}
    match binding.backend {
        Backend::Hdr=>{
            if !current(binding) || !live(){return WriteResult::unavailable();}
            let m=binding.identity.monitor;
            let accepted=hdr(m,Some(value)).is_some();
            let measured=hdr(m,None).filter(|_|live() && current(binding));
            WriteResult{accepted,measured}
        }
        Backend::Ddc=>Physical::open(binding.identity.monitor).map_or_else(WriteResult::unavailable,|p|p.write(binding,value,live)),
        Backend::Panel=>Lcd::open().map_or_else(WriteResult::unavailable,|lcd|lcd.write(binding,value,live)),
    }
}

pub fn brightness(post: Post<Snapshot>) -> Controller {
    let (tx,rx)=channel::<Cmd>();
    let epoch=Arc::new(AtomicU64::new(0));let worker=epoch.clone();
    crate::util::thread("brightness",move||{
        let mut registry=Registry::default();let mut registered_epoch=0;
        while let Ok(first)=rx.recv(){
            let (mut refresh,mut set)=(false,Vec::new());
            for cmd in std::iter::once(first).chain(rx.try_iter()) {
                match cmd {
                    Cmd::Refresh=>refresh=true,
                    Cmd::Set(target,v)=>{set.retain(|(t,_):&(Target,f32)|*t!=target);set.push((target,v));}
                }
            }
            // On real display/resume invalidation, revoke old tickets even
            // when rediscovery returns a byte-identical physical target.
            let requested=worker.load(Ordering::Acquire);
            if requested!=registered_epoch {registry.invalidate();registered_epoch=requested;refresh=true;}
            let live=||worker.load(Ordering::Acquire)==registered_epoch;
            if refresh {
                let measured=discover();
                if !live(){registry.invalidate();continue;}
                registry.replace(measured);
            }
            for (target,v) in set {let _=registry.set(target,v,|b|live()&&current(b),|b,v|write(b,v,&live));}
            // Fresh actual readings (or removal) return even without Refresh,
            // including denied, quantized or stale slider writes. A later
            // invalidation also guards the queued snapshot at the UI receiver.
            if live(){post(Snapshot{epoch:registered_epoch,screens:registry.screens()});}
        }
    });
    Controller{tx,epoch}
}
