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
use model::{Backend, Binding, Connector, HdrAddress, Identity, Path, Registry, WriteResult};
pub use model::{Group,GroupRequest,GroupResult,Screen, Target, merge_preview, screen_for_monitor};
#[path="power_brightness_group_view.rs"]
mod group_view;
pub use group_view::GroupView;

#[derive(Clone, Debug)]
pub enum Cmd {
    Refresh,
    Set(Target, f32),
    SetGroup(GroupRequest,GroupView),
}

/// Topology epoch accompanies even an empty snapshot, so a queued reply from
/// before WM_DISPLAYCHANGE cannot repopulate obsolete controls.
#[derive(Debug)]
pub struct Snapshot {pub epoch:u64,pub screens:Vec<Screen>,pub group:Option<GroupResult>}
#[derive(Clone)]
pub struct Controller {tx:Sender<Cmd>,epoch:Arc<AtomicU64>,group_lease:Arc<AtomicU64>}
impl Controller {
    pub fn send(&self,cmd:Cmd)->Result<(),SendError<Cmd>> {self.tx.send(cmd)}
    pub fn group_lease(&self)->Option<u64>{let token=self.group_lease.load(Ordering::Acquire);(token!=u64::MAX&&token!=0).then_some(token)}
    /// A closed/replaced Quick view or changed configuration revokes its
    /// queued group members immediately, without touching individual sliders.
    pub fn retire_group(&self){let _=self.group_lease.fetch_update(Ordering::AcqRel,Ordering::Acquire,|old|old.checked_add(1));}
    pub fn invalidate(&self)->u64 {
        self.retire_group();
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
        if !live(){return WriteResult::cancelled();}
        let Some((lo,now,hi))=self.range() else{return WriteResult::unavailable()};
        if !live(){return WriteResult::cancelled();}
        if !current(binding){return WriteResult::unavailable();}
        if !live(){return WriteResult::cancelled();}
        let desired=lo+(((hi-lo) as f64*value as f64).round() as u32).min(hi-lo);
        let accepted=desired==now || unsafe {SetMonitorBrightness(self.handle(),desired)}!=0;
        let measured=self.level().filter(|_|current(binding)&&live());
        WriteResult::observed(accepted,measured)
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
        if !live(){return WriteResult::cancelled();}
        let Some(levels)=self.levels() else{return WriteResult::unavailable()};
        let Some(desired)=model::nearest_level(&levels,value) else{return WriteResult::unavailable()};
        if !live(){return WriteResult::cancelled();}
        let Some((bytes,policy))=self.state() else{return WriteResult::unavailable()};
        if !live(){return WriteResult::cancelled();}
        if !current(binding){return WriteResult::unavailable();}
        if !live(){return WriteResult::cancelled();}
        if power_policy()!=Some(policy){return WriteResult::unavailable();}
        if !live(){return WriteResult::cancelled();}
        // The global endpoint was resolved to one actual internal path before
        // any SET. Use only a reported level for the current AC/DC profile.
        let payload=[policy,desired,desired];let mut n=0;
        let accepted=bytes[policy as usize]==desired || unsafe{DeviceIoControl(self.0,SET,Some(payload.as_ptr().cast()),payload.len() as u32,None,0,Some(&mut n),None).is_ok()};
        let measured=self.level().filter(|_|current(binding)&&live());
        WriteResult::observed(accepted,measured)
    }
}
impl Drop for Lcd {fn drop(&mut self){let _=unsafe{CloseHandle(self.0)};}}
fn power_policy()->Option<u8> {
    let mut power=SYSTEM_POWER_STATUS::default();unsafe{GetSystemPowerStatus(&mut power).ok()?;}
    // Keep the other power policy untouched. The current source must be known.
    match power.ACLineStatus {1=>Some(1),0=>Some(2),_=>None}
}

// DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2 from wingdi.h is newer than the
// pinned windows-rs metadata. Unlike the legacy enabled bit it distinguishes
// active HDR from WCG; a failed/ambiguous query does not authorize an HDR SET.
const GET_ADVANCED_COLOR_INFO_2: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(15);
const ADVANCED_COLOR_HDR: u32 = 2;
const HDR_SUPPORTED: u32 = 1 << 4;
#[repr(C)]
struct AdvancedColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    encoding: u32,
    bits_per_channel: u32,
    active_mode: u32,
}

// Upstream Smooth's undocumented SET_SDR_WHITE_LEVEL packet (54532c4).
// Never use this for switching HDR on/off or for an enumerated set of monitors.
// The padding is explicit so native callers get a fully initialized packet.
const SET_SDR_WHITE_LEVEL: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(-18);
#[repr(C)]
struct SetWhite {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    white: u32,
    flag: u8,
    reserved: [u8; 3],
}
const _: () = {
    assert!(size_of::<DISPLAYCONFIG_DEVICE_INFO_HEADER>() == 20);
    assert!(size_of::<AdvancedColorInfo2>() == 36);
    assert!(size_of::<SetWhite>() == 28);
};

fn hdr_header<T>(kind: DISPLAYCONFIG_DEVICE_INFO_TYPE, at: HdrAddress) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: size_of::<T>() as u32,
        adapterId: LUID { LowPart: at.adapter.0, HighPart: at.adapter.1 },
        id: at.target,
    }
}
fn hdr_read(at: HdrAddress) -> Option<u32> {
    let mut color = AdvancedColorInfo2 {
        header: hdr_header::<AdvancedColorInfo2>(GET_ADVANCED_COLOR_INFO_2, at),
        flags: 0, encoding: 0, bits_per_channel: 0, active_mode: 0,
    };
    if unsafe { DisplayConfigGetDeviceInfo(std::ptr::addr_of_mut!(color).cast()) } != 0
        || color.active_mode != ADVANCED_COLOR_HDR || color.flags & HDR_SUPPORTED == 0 {
        return None;
    }
    let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
        header: hdr_header::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, at),
        SDRWhiteLevel: 0,
    };
    (unsafe { DisplayConfigGetDeviceInfo(std::ptr::addr_of_mut!(white).cast()) } == 0).then_some(white.SDRWhiteLevel)
}
fn hdr_set(at: HdrAddress, white: u32) -> bool {
    let packet = SetWhite {
        header: hdr_header::<SetWhite>(SET_SDR_WHITE_LEVEL, at),
        white, flag: 1, reserved: [0; 3],
    };
    (unsafe { DisplayConfigSetDeviceInfo(std::ptr::addr_of!(packet).cast()) }) == 0
}

fn discover()->Vec<(Binding,f32)> {
    let Some(ids)=active() else{return Vec::new()};
    let all=ids.iter().any(|p|p.path.connector==Connector::Internal).then(internal_paths).flatten();
    let mut found=Vec::new();
    for identity in ids {
        // On verified external HDR, Windows' SDR content slider is meaningful
        // even for displays that ignore DDC while in HDR. Internal HDR panels
        // still use their physical brightness, not this white-level backend.
        if let Some(level) = model::hdr_address(&identity).and_then(hdr_read).and_then(model::hdr_level) {
            found.push((Binding { identity, backend: Backend::Hdr }, level));
            continue;
        }
        // Preserve DDC on a single physical monitor if it is genuinely
        // supported. The global LCD endpoint is considered during DISCOVERY
        // only for a uniquely confirmed internal target, never on write error.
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
    found.retain(|(b,_)| model::still_bound(b,&now,all.as_deref()));
    found
}
fn write(binding:&Binding,value:f32,live:&impl Fn()->bool)->WriteResult {
    if !live() {return WriteResult::cancelled();}
    match binding.backend {
        Backend::Hdr => model::write_hdr(binding, value, current, live, hdr_read, hdr_set),
        Backend::Ddc=>Physical::open(binding.identity.monitor).map_or_else(WriteResult::unavailable,|p|p.write(binding,value,live)),
        Backend::Panel=>Lcd::open().map_or_else(WriteResult::unavailable,|lcd|lcd.write(binding,value,live)),
    }
}

pub fn brightness(post: Post<Snapshot>) -> Controller {
    let (tx,rx)=channel::<Cmd>();
    let epoch=Arc::new(AtomicU64::new(0));let worker=epoch.clone();
    let group_lease=Arc::new(AtomicU64::new(1));let group_worker=group_lease.clone();
    crate::util::thread("brightness",move||{
        let mut registry=Registry::default();let mut registered_epoch=0;let mut last_group=0;
        while let Ok(first)=rx.recv(){
            let (mut refresh,mut set)=(false,Vec::new());
            for cmd in std::iter::once(first).chain(rx.try_iter()) {
                match cmd {
                    Cmd::Refresh=>refresh=true,
                    Cmd::Set(target,v)=>{
                        // Preserve the old single-slider coalescing, but never
                        // reorder an independent edit across an explicit group.
                        let start=set.iter().rposition(|c|matches!(c,Cmd::SetGroup(..))).map_or(0,|i|i+1);
                        if let Some(i)=set[start..].iter().position(|c|matches!(c,Cmd::Set(t,_) if *t==target)){set.remove(start+i);}
                        set.push(Cmd::Set(target,v));
                    }
                    Cmd::SetGroup(group,view)=>set.push(Cmd::SetGroup(group,view)),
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
            let mut group_result=None;
            for cmd in set {
                match cmd {
                    Cmd::Set(target,v)=>{let _=registry.set(target,v,|b|live()&&current(b),|b,v|write(b,v,&live));}
                    Cmd::SetGroup(group,view) if group.serial>last_group&&group.serial!=u64::MAX=>{
                        last_group=group.serial;
                        let token=group.lease;
                        let group_live=||live()&&token!=0&&token!=u64::MAX&&group_worker.load(Ordering::Acquire)==token
                            &&view.current()&&live()&&group_worker.load(Ordering::Acquire)==token;
                        group_result=Some(registry.set_group(group,registered_epoch,group_live,current,|b,v|write(b,v,&group_live)));
                    }
                    _=>{}
                }
            }
            // Fresh actual readings (or removal) return even without Refresh,
            // including denied, quantized or stale slider writes. A later
            // invalidation also guards the queued snapshot at the UI receiver.
            if live(){post(Snapshot{epoch:registered_epoch,screens:registry.screens(),group:group_result});}
        }
    });
    Controller{tx,epoch,group_lease}
}
