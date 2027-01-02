//! Battery telemetry for USB receiver peripherals. Presence, RF strength and friendly
//! names are never battery percentages. Standard Windows/HID reads come first.
//! The only HID output path is the documented, allowlisted G703 HID++ read transaction
//! (root feature lookup, device identity and battery voltage GETs; no SET operations).
//! Protocol references:
//! https://github.com/krisgfx9/Wireless-Device-Battery-Monitor/blob/v1.0.5/src/drivers/logitech.cpp
//! https://github.com/torvalds/linux/blob/master/drivers/hid/hid-logitech-hidpp.c
//! https://www.usb.org/hid (Generic Device Controls battery strength 06:20).
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime};
use std::io::Read;
use std::collections::BTreeMap;
use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::HumanInterfaceDevice::*;
use windows::Win32::Devices::Properties::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::Diagnostics::ToolHelp::*;
#[path = "radio_battery_xenta.rs"]
mod xenta;
#[path = "radio_battery_xenta_model.rs"]
mod xenta_model;
#[path = "radio_feature_gate.rs"]
mod feature_gate;
#[path = "radio_battery_headsetcontrol.rs"]
mod headsetcontrol;
pub use headsetcontrol::ApprovedHeadsetControl;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind { Mouse, Keyboard, Headset, #[default] Other }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Source { #[default] WindowsProperty, HidBattery, Hidpp, Vendor, HeadsetControl, Conflicting }
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub battery: Option<u8>,
    pub charging: Option<bool>,
    pub source: Source,
    /// Actual Windows physical container identity (same format as Bluetooth).
    pub container: Option<String>,
    pub estimated: bool,
}

fn stable(key: &str) -> Option<String> {
    let hash = crate::util::sha256(key.as_bytes());
    (!hash.is_empty()).then(|| format!("receiver:{hash}"))
}
fn valid_percent(n: i64) -> Option<u8> { (0..=100).contains(&n).then_some(n as u8) }
fn clean_name(s: &str) -> bool { !s.trim().is_empty() && s.chars().count() <= 160 && !s.chars().any(char::is_control) }
fn radio_name(s: &str) -> bool {
    let s = s.to_ascii_lowercase();
    ["wireless", "receiver", "lightspeed", "hyperspeed", "2.4ghz", "2.4 ghz", "dongle"].iter().any(|k| s.contains(k))
}
fn kind(s: &str, usage_page: u16, usage: u16) -> Kind {
    let name = s.to_ascii_lowercase();
    if name.contains("mouse") || name.contains("trackball") { Kind::Mouse }
    else if name.contains("keyboard") { Kind::Keyboard }
    else if name.contains("headset") || name.contains("headphone") || name.contains("earbuds") { Kind::Headset }
    else if usage_page == 1 && usage == 2 { Kind::Mouse }
    else if usage_page == 1 && usage == 6 { Kind::Keyboard }
    else { Kind::Other }
}
fn exact_container(guid: GUID) -> Option<String> {
    (guid != GUID::default() && guid != GUID::from_u128(0x00000000_0000_0000_ffff_ffffffffffff))
        .then(|| format!("container:{guid:?}"))
}

struct Handle(HANDLE);
impl Handle { fn new(h: HANDLE) -> Option<Self> { (!h.is_invalid()).then_some(Self(h)) } }
impl Drop for Handle { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }
struct InfoSet(HDEVINFO);
impl Drop for InfoSet { fn drop(&mut self) { unsafe { let _ = SetupDiDestroyDeviceInfoList(self.0); } } }
struct Preparsed(PHIDP_PREPARSED_DATA);
impl Drop for Preparsed { fn drop(&mut self) { unsafe { let _ = HidD_FreePreparsedData(self.0); } } }
fn open(path: &[u16], access: u32, flags: FILE_FLAGS_AND_ATTRIBUTES) -> Option<Handle> {
    Handle::new(unsafe { CreateFileW(PCWSTR(path.as_ptr()), access, FILE_SHARE_READ | FILE_SHARE_WRITE,
        None, OPEN_EXISTING, flags, None) }.ok()?)
}
fn preparsed(h: &Handle) -> Option<(Preparsed, HIDP_CAPS)> {
    let mut data = PHIDP_PREPARSED_DATA(0);
    unsafe {
        if !HidD_GetPreparsedData(h.0, &mut data) || data.0 == 0 { return None; }
        let pp = Preparsed(data);
        let mut caps = HIDP_CAPS::default();
        (HidP_GetCaps(pp.0, &mut caps) == HIDP_STATUS_SUCCESS).then_some((pp, caps))
    }
}
fn attributes(h: &Handle) -> Option<HIDD_ATTRIBUTES> {
    let mut a = HIDD_ATTRIBUTES { Size: size_of::<HIDD_ATTRIBUTES>() as u32, ..Default::default() };
    unsafe { HidD_GetAttributes(h.0, &mut a) }.then_some(a)
}
fn product(h: &Handle) -> String {
    let mut text = [0u16; 256];
    if unsafe { HidD_GetProductString(h.0, text.as_mut_ptr().cast(), size_of_val(&text) as u32) } {
        crate::util::text(&text)
    } else { String::new() }
}

// Documented property System.Devices.BatteryLife, PKEY_Devices_BatteryLife (0..100, 101 unknown).
const BATTERY_PROPERTY: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x49cd1f76_5626_4b17_a4e8_18b4aa1a2213), pid: 10 };
fn dev_property(node: u32, key: &DEVPROPKEY) -> Option<(DEVPROPTYPE, Vec<u8>)> {
    let mut t = DEVPROPTYPE(0);
    let mut buf = vec![0u8; 1024];
    let mut n = buf.len() as u32;
    if unsafe { CM_Get_DevNode_PropertyW(node, key, &mut t, Some(buf.as_mut_ptr()), &mut n, 0) } != CR_SUCCESS || n as usize > buf.len() { return None; }
    buf.truncate(n as usize);
    Some((t, buf))
}
fn node_text(node: u32, key: &DEVPROPKEY) -> Option<String> {
    let (t,b) = dev_property(node, key)?;
    if t != DEVPROP_TYPE_STRING || b.len() % 2 != 0 { return None; }
    let chars: Vec<u16> = b.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes).collect();
    let text = crate::util::text(&chars);
    clean_name(&text).then_some(text)
}
fn node_container(node: u32) -> Option<String> {
    let (t,b) = dev_property(node, &DEVPKEY_Device_ContainerId)?;
    if t != DEVPROP_TYPE_GUID || b.len() != size_of::<GUID>() { return None; }
    exact_container(unsafe { b.as_ptr().cast::<GUID>().read_unaligned() })
}
fn identity_from_evidence(parent_container:Option<String>,leaf_container:impl FnOnce()->Option<String>,
    parent_instance:impl FnOnce()->Option<String>)->Option<(Option<String>,String)> {
    let container=parent_container.or_else(leaf_container);
    let id=container.clone().or_else(parent_instance)?;
    Some((container,id))
}
fn collection_identity(parent:u32,leaf:u32)->Option<(Option<String>,String)> {
    identity_from_evidence(node_container(parent),||node_container(leaf),
        ||node_text(parent,&DEVPKEY_Device_InstanceId))
}
fn node_battery(node: u32) -> Option<u8> {
    let (t,b) = dev_property(node, &BATTERY_PROPERTY)?;
    let v = if t == DEVPROP_TYPE_BYTE && b.len() == 1 { b[0] as i64 }
        else if t == DEVPROP_TYPE_UINT32 && b.len() == 4 { u32::from_le_bytes(b.try_into().ok()?) as i64 }
        else { return None };
    valid_percent(v)
}
/// Walk only the hierarchy of this actual HID instance. Require a real USB device
/// node with matching VID/PID, not a Bluetooth, virtual, root or system battery.
fn usb_parent(mut node: u32, vid: u16, pid: u16) -> Option<u32> {
    let prefix = format!("USB\\VID_{vid:04X}&PID_{pid:04X}\\");
    for _ in 0..8 {
        let id = node_text(node, &DEVPKEY_Device_InstanceId)?;
        if id.to_ascii_uppercase().starts_with(&prefix) { return Some(node); }
        let mut parent = 0;
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS || parent == node { break; }
        node = parent;
    }
    None
}

#[derive(Clone, Debug)]
struct Collection {
    path: Vec<u16>,
    vid: u16, pid: u16,
    usb_node: u32,
    hid_node: u32,
    container: Option<String>,
    physical_id: String,
    model: String,
    product: String,
    page: u16, usage: u16, input: u16, output: u16,
    passive_xenta: bool, // metadata-validated before opening even a read-only input handle
    feature: Option<StandardFeature>,
    reported: Option<u8>,
}
#[derive(Clone, Copy, Debug)]
struct StandardFeature { report: u8, link: u16, len: u16, min: i32, max: i32 }
fn standard_feature(pp: &Preparsed, caps: &HIDP_CAPS) -> Option<StandardFeature> {
    // HID Usage Tables §9.2 Battery Strength (Generic Device Controls page 06, usage 20).
    // Do not use RF signal strength, arbitrary vendor fields, Input (keyboard/mouse)
    // reports or battery voltage as a percentage. Only an advertised Feature GET.
    let mut n = caps.NumberFeatureValueCaps;
    if n == 0 || n > 256 || caps.FeatureReportByteLength == 0 || caps.FeatureReportByteLength > 512 { return None; }
    let mut values = vec![HIDP_VALUE_CAPS::default(); n as usize];
    if unsafe { HidP_GetValueCaps(HidP_Feature, values.as_mut_ptr(), &mut n, pp.0) } != HIDP_STATUS_SUCCESS { return None; }
    let matches: Vec<_> = values.iter().take(n as usize).filter(|v| {
        if v.UsagePage != 0x06 || !v.IsAbsolute || v.ReportCount != 1 || v.BitSize > 16 ||
            v.LogicalMin < 0 || v.LogicalMax <= v.LogicalMin || v.LogicalMax > 65535 { return false; }
        unsafe { if v.IsRange { v.Anonymous.Range.UsageMin == 0x20 && v.Anonymous.Range.UsageMax == 0x20 }
            else { v.Anonymous.NotRange.Usage == 0x20 } }
    }).collect();
    let [v] = matches.as_slice() else { return None };
    Some(StandardFeature { report: v.ReportID, link: v.LinkCollection, len: caps.FeatureReportByteLength,
        min: v.LogicalMin, max: v.LogicalMax })
}
fn collect(include_headsetcontrol: bool) -> Vec<Collection> {
    let guid = unsafe { HidD_GetHidGuid() };
    let Ok(set) = (unsafe { SetupDiGetClassDevsW(Some(&guid), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) }) else { return vec![] };
    let set = InfoSet(set);
    let mut out = Vec::new();
    for i in 0..512 {
        let mut di = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
        if unsafe { SetupDiEnumDeviceInterfaces(set.0, None, &guid, i, &mut di) }.is_err() { break; }
        let mut need = 0;
        unsafe { let _ = SetupDiGetDeviceInterfaceDetailW(set.0, &di, None, 0, Some(&mut need), None); }
        if need < size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32 || need > 8192 { continue; }
        // Aligned storage for variable-length SP_DEVICE_INTERFACE_DETAIL_DATA_W.
        let mut buf = vec![0usize; (need as usize).div_ceil(size_of::<usize>())];
        let detail = buf.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        let mut dev = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
        let path = unsafe {
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(set.0, &di, Some(detail), need, None, Some(&mut dev)).is_err() { continue; }
            let p = std::ptr::addr_of!((*detail).DevicePath).cast::<u16>();
            let offset = p as usize - detail as usize;
            let all = std::slice::from_raw_parts(p, (need as usize - offset) / 2);
            let Some(end) = all.iter().position(|c| *c == 0) else { continue };
            if end == 0 { continue; }
            all[..=end].to_vec()
        };
        // Only query HID metadata for actual present USB paths. No generic read/write of
        // keyboard/mouse input queues; opening with zero access is metadata-only.
        let path_str = String::from_utf16_lossy(&path[..path.len()-1]).to_ascii_lowercase();
        if !path_str.starts_with(r"\\?\hid#vid_") || path_str.contains("bth") || path_str.contains("{00001812-") || path_str.contains("{00001124-") { continue; }
        let Some(h) = open(&path, 0, FILE_ATTRIBUTE_NORMAL) else { continue };
        let Some(a) = attributes(&h) else { continue };
        let Some(parent) = usb_parent(dev.DevInst, a.VendorID, a.ProductID) else { continue };
        let Some((container,physical_id)) = collection_identity(parent,dev.DevInst) else { continue };
        let model = node_text(parent, &DEVPKEY_Device_FriendlyName)
            .or_else(|| node_text(parent, &DEVPKEY_Device_BusReportedDeviceDesc)).unwrap_or_default();
        let product = product(&h);
        let Some((pp,caps)) = preparsed(&h) else { continue };
        let feature = standard_feature(&pp, &caps);
        let known_radio = radio_name(&model) || radio_name(&product);
        let passive_mouse = xenta::channel(a.VendorID,a.ProductID,&caps) && xenta::path_matches(&path);
        let peripheral = xenta_model::peripheral(caps.UsagePage,caps.Usage);
        if !known_radio && !passive_mouse && !peripheral &&
            !(include_headsetcontrol && headsetcontrol::supports(a.VendorID,a.ProductID)) { continue; }
        let reported = node_battery(dev.DevInst).or_else(|| node_battery(parent));
        out.push(Collection { path, vid:a.VendorID, pid:a.ProductID, usb_node:parent, hid_node:dev.DevInst, container, physical_id,
            model, product, page:caps.UsagePage, usage:caps.Usage, input:caps.InputReportByteLength,
            output:caps.OutputReportByteLength, passive_xenta:passive_mouse, feature, reported });
    }
    out
}
fn standard_percent(raw: u32, min: i32, max: i32) -> Option<u8> {
    if min < 0 || max <= min || max > 65535 || raw < min as u32 || raw > max as u32 { return None; }
    let range = (max-min) as u32;
    Some((((raw - min as u32) * 100 + range/2) / range) as u8)
}
static FEATURE_GATE:feature_gate::Gate=feature_gate::Gate::new();
fn feature_get(c: &Collection) -> Option<u8> {
    let f=c.feature?;
    // In-memory hashed collection identity, never a product name or logged path.
    let key=stable(&format!("feature:{}:{}",c.physical_id.to_ascii_lowercase(),String::from_utf16_lossy(&c.path).to_ascii_lowercase()))?;
    let (wait,work)=FEATURE_GATE.begin(key,Instant::now())?;
    let path=c.path.clone();
    // Keep the caller bounded; the permit remains owned by the actual driver
    // worker after timeout. Only a completed worker frees it; late data is
    // discarded and the slow collection cools down before another attempt.
    let (tx,rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new().name("battery feature read".into()).spawn(move || {
        let value = (|| {
            let h = open(&path, GENERIC_READ.0, FILE_ATTRIBUTE_NORMAL)?;
            let (pp,caps) = preparsed(&h)?;
            let fresh = standard_feature(&pp,&caps)?;
            if fresh.report != f.report || fresh.link != f.link || fresh.len != f.len || fresh.min != f.min || fresh.max != f.max { return None; }
            let mut data = vec![0u8; f.len as usize];
            data[0] = f.report;
            unsafe {
                if !HidD_GetFeature(h.0, data.as_mut_ptr().cast(), f.len as u32) || data[0] != f.report { return None; }
                let mut raw = 0;
                if HidP_GetUsageValue(HidP_Feature, 0x06, Some(f.link), 0x20, &mut raw, pp.0, &data) != HIDP_STATUS_SUCCESS { return None; }
                standard_percent(raw, f.min,f.max)
            }
        })();
        work.finish(Instant::now());
        let _=tx.try_send(value);
    }).ok()?;
    match rx.recv_timeout(Duration::from_millis(300)) {
        Ok(value)=>value,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)=>{wait.timeout(Instant::now());None}
        _=>None,
    }
}
fn display_name(c:&Collection) -> String {
    if clean_name(&c.product) && !c.product.eq_ignore_ascii_case("USB Receiver") && !c.product.eq_ignore_ascii_case("LIGHTSPEED Receiver") { c.product.clone() }
    else if clean_name(&c.model) { c.model.clone() }
    else { c.product.clone() }
}
fn generic(c:&Collection, allow_feature:bool) -> Option<Device> {
    if c.reported.is_none() && c.feature.is_none() { return None; }
    let name = display_name(c);
    if !clean_name(&name) { return None; }
    let active = allow_feature.then(||feature_get(c)).flatten();
    let (battery,source) = if active.is_some() { (active,Source::HidBattery) }
        else if c.reported.is_some() { (c.reported,Source::WindowsProperty) }
        else { (None,Source::HidBattery) };
    Some(Device { id: stable(&format!("usb:{}",c.physical_id.to_ascii_lowercase()))?, name:name.clone(),
        kind:kind(&name,c.page,c.usage), battery, charging:None,source,container:c.container.clone(),estimated:source==Source::HidBattery&&active.is_some()&&c.feature.is_some_and(|f|f.min!=0||f.max!=100) })
}

// G703 HERO is the intentionally narrow, hardware-reviewed HID++ allowlist.
// C539 is shared receiver hardware; read DeviceInfo, require actual HER0 model ID
// 4086C0900000 before requesting battery (a stale Windows friendly name isn't proof).
const VID_LOGITECH:u16=0x046d;
const G703_USB:u16=0xc090;
const G703_RECEIVER:u16=0xc539;
const G703_MODEL:[u8;6]=[0x40,0x86,0xc0,0x90,0,0];
const SW_ID:u8=0x0b; // Different from installed WirelessBattery v1.0.5 (0x0d).
fn g703(c:&Collection)->bool {
    c.vid==VID_LOGITECH && matches!(c.pid,G703_USB|G703_RECEIVER) &&
        [&c.model,&c.product].iter().any(|s|{let s=s.to_ascii_lowercase();s.contains("g703")&&s.contains("lightspeed")})
}
fn long_collection(c:&Collection)->bool { c.page==0xff00 && c.usage==2 && c.input==20 && c.output==20 }
fn short_collection(c:&Collection)->bool { c.page==0xff00 && c.usage==1 && c.input==7 && c.output==7 }

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Request { UnitFeature, Unit(u8), BatteryFeature, Battery(u8) }
impl Request {
    fn feature(self)->u8 { match self {Self::UnitFeature|Self::BatteryFeature=>0,Self::Unit(n)|Self::Battery(n)=>n} }
    fn packet(self,slot:u8)->Option<[u8;20]> {
        if !matches!(slot,1|0xff) || matches!(self, Self::Unit(0|255)|Self::Battery(0|255)) { return None; }
        let mut p=[0u8;20];p[0]=0x11;p[1]=slot;p[2]=self.feature();p[3]=SW_ID;
        match self { Self::UnitFeature=>{p[4]=0;p[5]=3;},Self::BatteryFeature=>{p[4]=0x10;p[5]=1;},_=>{} }
        Some(p)
    }
}
#[derive(Debug,PartialEq,Eq)]
enum Reply<'a> { Matched(&'a[u8]), Foreign, Invalid }
fn reply(report:&[u8],slot:u8,req:Request)->Reply<'_> {
    if !(report.len()==7 && report[0]==0x10 || report.len()==20 && report[0]==0x11) { return Reply::Invalid; }
    // Other software IDs, asynchronous device notifications, and other slots are never data.
    if report[1]!=slot { return Reply::Foreign; }
    if report[2]==0xff || report[2]==0x8f {
        return if report[3]==req.feature() && report[4]==SW_ID { Reply::Invalid } else { Reply::Foreign };
    }
    if report[3]&0x0f!=SW_ID { return Reply::Foreign; }
    if report[2]!=req.feature() || report[3]!=SW_ID { return Reply::Invalid; }
    Reply::Matched(&report[4..])
}
fn feature_index(p:&[u8])->Option<u8> { p.first().copied().filter(|&f|f!=0 && f!=0xff) }
fn unit_key(p:&[u8])->Option<String> {
    if p.len()<13 || p[7..13]!=G703_MODEL || p[1..5].iter().all(|&v|v==0) || p[1..5].iter().all(|&v|v==0xff) { return None; }
    let unit:String=p[1..5].iter().map(|v|format!("{v:02x}")).collect();
    Some(format!("logi:unit:{unit}"))
}
/// The same Li-ion voltage curve used for Logitech mouse/keyboard readings in the
/// user's existing Wireless Battery 1.0.5 (GPL-3.0, referenced above). It is NOT
/// a reported state-of-charge. Always mark estimated; invalid mV yields None.
fn g703_estimate(mv:u16)->Option<u8> {
    // A zero, impossible, or unsupported reading must never be shown as a charge.
    if !(3000..=4350).contains(&mv) { return None; }
    const CURVE:[(u16,u8);13]=[(4186,100),(4067,90),(3989,80),(3922,70),(3859,60),(3811,50),
        (3778,40),(3751,30),(3717,20),(3671,10),(3646,5),(3579,2),(3500,0)];
    if mv>=CURVE[0].0 { return Some(100); }
    for w in CURVE.windows(2) {
        let ((hi,h),(lo,l))=(w[0],w[1]);
        if mv>=lo { return Some(l+(((h-l)as u32*(mv-lo)as u32)/(hi-lo)as u32)as u8); }
    }
    Some(0)
}
fn voltage(p:&[u8])->Option<(u8,bool)> {
    if p.len()<3 {return None;}
    let mv=u16::from_be_bytes([p[0],p[1]]);
    Some((g703_estimate(mv)?,p[2]&0x80!=0))
}

static IO_QUARANTINED:AtomicBool=AtomicBool::new(false);
struct Pending { event:Handle, ov:OVERLAPPED, buf:Vec<u8> }
fn errcode(e:&windows::core::Error,n:WIN32_ERROR)->bool { e.code().0 as u32==(0x8007_0000|n.0) }
/// A bounded overlapped HID request. On a broken driver which doesn't complete
/// cancellation, preserve the memory/event until process exit and disable future
/// I/O for that provider only. Never release an OVERLAPPED buffer still owned by the kernel.
fn io(h:&Handle, data:Vec<u8>, write:bool, timeout:Duration)->Result<Option<Vec<u8>>,()> {
    io_scoped(&IO_QUARANTINED,h,data,write,timeout)
}
fn io_scoped(quarantine:&AtomicBool,h:&Handle, data:Vec<u8>, write:bool, timeout:Duration)->Result<Option<Vec<u8>>,()> {
    if quarantine.load(Relaxed) {return Err(());}
    let event=Handle::new(unsafe {CreateEventW(None,true,false,PCWSTR::null())}.map_err(|_|())?).ok_or(())?;
    let mut pending=Box::new(Pending {ov:OVERLAPPED{hEvent:event.0,..Default::default()},event,buf:data});
    let mut n=0;
    let r=unsafe {if write {WriteFile(h.0,Some(&pending.buf),None,Some(&mut pending.ov))}
        else {ReadFile(h.0,Some(&mut pending.buf),None,Some(&mut pending.ov))}};
    let waiting=r.as_ref().is_err_and(|e|errcode(e,ERROR_IO_PENDING));
    if r.is_err()&&!waiting {return Err(());}
    if waiting && unsafe {WaitForSingleObject(pending.event.0,timeout.as_millis()as u32)}!=WAIT_OBJECT_0 {
        unsafe {let _=CancelIoEx(h.0,Some(&pending.ov));}
        if unsafe {WaitForSingleObject(pending.event.0,100)}!=WAIT_OBJECT_0 {
            quarantine.store(true,Relaxed);
            std::mem::forget(pending);
            return Err(());
        }
        return Ok(None);
    }
    if unsafe {GetOverlappedResult(h.0,&pending.ov,&mut n,false)}.is_err(){return Err(());}
    if n as usize>pending.buf.len() || write&&n as usize!=pending.buf.len(){return Err(());}
    pending.buf.truncate(n as usize);
    Ok(Some(pending.buf))
}
// Revalidate metadata on the actual reopened handle; the enumerated interface
// may have disappeared or been replaced at any point during a hotplug.
fn matching_vendor_handle(h:&Handle,c:&Collection)->bool {
    let Some(a)=attributes(h) else{return false};
    let Some((_,caps))=preparsed(h) else{return false};
    a.VendorID==c.vid&&a.ProductID==c.pid&&caps.UsagePage==c.page&&caps.Usage==c.usage&&
        caps.InputReportByteLength==c.input&&caps.OutputReportByteLength==c.output
}
struct Link { long:Handle, short:Option<Handle>, slot:u8 }
impl Link {
    fn open(c:&Collection,short:Option<&Collection>)->Option<Self> {
        if !g703(c)||!long_collection(c)||IO_QUARANTINED.load(Relaxed){return None;}
        let long=open(&c.path,GENERIC_READ.0|GENERIC_WRITE.0,FILE_FLAG_OVERLAPPED)?;
        if !matching_vendor_handle(&long,c){return None;}
        // Read-only short collection is sometimes where a long request's short reply arrives.
        let short=short.filter(|s|g703(s)&&short_collection(s)&&s.physical_id==c.physical_id&&s.pid==c.pid)
            .and_then(|s|open(&s.path,GENERIC_READ.0,FILE_FLAG_OVERLAPPED).filter(|h|matching_vendor_handle(h,s)));
        Some(Self {long,short,slot:if c.pid==G703_USB{0xff}else{1}})
    }
    fn exchange(&self,req:Request)->Option<Vec<u8>> {
        // Only the four request variants can reach this narrow transport; no generic
        // writes exposed outside this module. One output per GET, no retries.
        let p=req.packet(self.slot)?;
        io(&self.long,p.to_vec(),true,Duration::from_millis(200)).ok()??;
        let end=Instant::now()+Duration::from_millis(450);
        while Instant::now()<end {
            for (h,n) in [(Some(&self.long),20),(self.short.as_ref(),7)] {
                let Some(h)=h else {continue};
                let remaining=end.saturating_duration_since(Instant::now());
                if remaining.is_zero(){return None;}
                let Some(data)=io(h,vec![0;n],false,remaining.min(Duration::from_millis(45))).ok()? else {continue};
                match reply(&data,self.slot,req) {
                    Reply::Matched(p)=>return Some(p.to_vec()),
                    Reply::Foreign=>{},
                    Reply::Invalid=>return None,
                }
            }
        }
        None
    }
}
/// All commands are read-only feature index/identity/voltage reads. Refuse battery
/// query if exact paired device model isn't proved, including shared receiver C539.
fn query_g703(exchange:impl Fn(Request)->Option<Vec<u8>>)->Option<(String,u8,bool)> {
    let info=feature_index(&exchange(Request::UnitFeature)?)?;
    let key=unit_key(&exchange(Request::Unit(info))?)?;
    let battery=feature_index(&exchange(Request::BatteryFeature)?)?;
    let(pct,charging)=voltage(&exchange(Request::Battery(battery))?)?;
    Some((key,pct,charging))
}
#[cfg(test)]
static TRACE_HOST_PROBE:AtomicBool=AtomicBool::new(false);
fn g703_read(c:&Collection, short:Option<&Collection>)->Option<Device> {
    let opened=Link::open(c,short);
    #[cfg(test)]
    if TRACE_HOST_PROBE.load(Relaxed){println!("G703 {:04x} descriptor validated, shared vendor interface opened={}",c.pid,opened.is_some());}
    let link=opened?;
    let (key,battery,charging)=query_g703(|q|{
        let response=link.exchange(q);
        #[cfg(test)]
        if TRACE_HOST_PROBE.load(Relaxed){
            let stage=match q{Request::UnitFeature=>"unit feature",Request::Unit(_)=>"model/unit identity",Request::BatteryFeature=>"battery voltage feature",Request::Battery(_)=>"voltage status"};
            println!("G703 {:04x} {stage}: response bytes={}",c.pid,response.as_ref().map_or(0,Vec::len));
        }
        response
    })?;
    Some(Device{id:stable(&key)?,name:"Logitech G703 LIGHTSPEED".into(),kind:Kind::Mouse,battery:Some(battery),
        charging:Some(charging),source:Source::Hidpp,container:c.container.clone(),estimated:true})
}

// Optional documented active WirelessBattery/BatteryHub status bridge. This does not
// start the app, execute its CLI, send reports to unsupported devices or assume an
// installed executable exists. User's old v1.0.5 does not currently expose the file.
fn vendor_running()->bool {
    let Ok(snap)=(unsafe{CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0)})else{return false};
    let Some(snap)=Handle::new(snap)else{return false};
    let mut p=PROCESSENTRY32W{dwSize:size_of::<PROCESSENTRY32W>()as u32,..Default::default()};
    let mut ok=unsafe{Process32FirstW(snap.0,&mut p)}.is_ok();
    while ok {
        let n=crate::util::text(&p.szExeFile);
        if ["WirelessBattery.exe","BatteryHub.exe"].iter().any(|v|n.eq_ignore_ascii_case(v)) &&
            crate::util::process_path(p.th32ProcessID).and_then(|p|std::path::Path::new(&p).file_name().map(|n|n.to_string_lossy().into_owned()))
                .is_some_and(|exe|exe.eq_ignore_ascii_case(&n)){return true;}
        ok=unsafe{Process32NextW(snap.0,&mut p)}.is_ok();
    }
    false
}
fn fresh(modified:SystemTime,now:SystemTime)->bool{now.duration_since(modified).is_ok_and(|d|d<=Duration::from_secs(120))}
fn parse_vendor(bytes:&[u8])->Vec<Device>{
    if bytes.len()>65_536{return vec![];}
    let Ok(value)=serde_json::from_slice::<serde_json::Value>(bytes)else{return vec![]};
    let Some(rows)=value.as_array().filter(|v|v.len()<=64)else{return vec![]};
    let mut out=Vec::new();
    for row in rows{
        let Some(name)=row.get("name").and_then(|v|v.as_str()).filter(|n|clean_name(n))else{continue};
        let Some(key)=row.get("key").and_then(|v|v.as_str()).filter(|n|!n.is_empty()&&n.len()<=256&&!n.chars().any(char::is_control))else{continue};
        let via=row.get("via").and_then(|v|v.as_str()).unwrap_or_default().to_ascii_lowercase();
        if !radio_name(&via)||via.contains("bluetooth")||row.get("connected").and_then(|v|v.as_bool())!=Some(true)||
            row.get("asleep").and_then(|v|v.as_bool())!=Some(false){continue;}
        let battery=row.get("percent").and_then(|v|v.as_i64()).and_then(valid_percent);
        let estimated=row.get("estimated").and_then(|v|v.as_bool()).unwrap_or(false)||
            row.get("millivolts").and_then(|v|v.as_i64()).is_some_and(|v|v>0)||
            row.get("level").and_then(|v|v.as_str()).is_some_and(|s|!s.is_empty());
        let kind=match row.get("kind").and_then(|v|v.as_str()).unwrap_or_default() {
            "mouse"=>Kind::Mouse,"keyboard"=>Kind::Keyboard,"headset"=>Kind::Headset,_=>Kind::Other,
        };
        let key=key.to_ascii_lowercase();
        // Exact shared upstream Logitech unit key may coalesce our own reading. Other
        // provider IDs remain separately namespaced; never dedupe by product/name alone.
        let strong_logi=key.strip_prefix("logi:unit:").is_some_and(|s|s.len()==8&&s.bytes().all(|b|b.is_ascii_hexdigit()));
        let id=if strong_logi{stable(&key)}else{stable(&format!("vendor:{key}"))};
        if let Some(id)=id{
            out.push(Device{id,name:name.to_owned(),kind,battery,charging:row.get("charging").and_then(|v|v.as_bool()),
                source:Source::Vendor,container:None,estimated});
        }
    }
    out
}
fn vendor_status()->Vec<Device>{
    let Some(base)=std::env::var_os("LOCALAPPDATA")else{return vec![]};
    let path=std::path::PathBuf::from(base).join(r"WirelessBattery\status.json");
    let Ok(before)=std::fs::metadata(&path)else{return vec![]};
    let Ok(modified)=before.modified()else{return vec![]};
    if !before.is_file()||before.len()>65_536||!fresh(modified,SystemTime::now())||!vendor_running(){return vec![];}
    let Ok(file)=std::fs::File::open(&path)else{return vec![]};
    let mut bytes=Vec::new();
    if file.take(65_537).read_to_end(&mut bytes).is_err(){return vec![];}
    let Ok(after)=std::fs::metadata(&path)else{return vec![]};
    if after.modified().ok()!=Some(modified)||after.len()!=before.len(){return vec![];}
    parse_vendor(&bytes)
}
fn confidence(d:&Device)->u8{
    let base=match d.source{Source::HidBattery=>4,Source::Hidpp=>3,Source::WindowsProperty=>2,Source::Vendor|Source::HeadsetControl=>1,Source::Conflicting=>0};
    (if d.battery.is_some(){8}else{0})+(if !d.estimated{4}else{0})+base
}
/// Merge verified identities only. Conflicting generic battery reports within one
/// USB container are ambiguous (perhaps multiple paired accessories), never averaged.
struct SnapshotRows {
    rows:BTreeMap<String,Device>,
    seen_value:std::collections::HashMap<(String,Source,Option<bool>),u8>,
    seen_role:std::collections::HashMap<String,Kind>,
    ambiguous:std::collections::HashSet<String>,
    ambiguous_role:std::collections::HashSet<String>,
}
impl SnapshotRows {
    fn new()->Self{Self{rows:BTreeMap::new(),seen_value:Default::default(),seen_role:Default::default(),ambiguous:Default::default(),ambiguous_role:Default::default()}}
    fn merge(&mut self,d:Device) {
        let id=d.id.clone();
        // Track evidence independently of the winning row. A stronger report can
        // never hide two contradictory values from a weaker source by arriving first.
        // HID++ may see one physical mouse over both USB cable (charging) and radio;
        // sample conflicts within the same charging state are still ambiguous.
        if let Some(value)=d.battery {
            let state=(d.source==Source::Hidpp).then_some(d.charging).flatten();
            let before=self.seen_value.entry((id.clone(),d.source,state)).or_insert(value);
            if *before!=value {self.ambiguous.insert(id.clone());}
        }
        // A generic/Other HID collection is neutral, not evidence for a second
        // accessory. Two distinct known roles sharing a receiver are ambiguous.
        if d.kind!=Kind::Other {
            let before=self.seen_role.entry(id.clone()).or_insert(d.kind);
            if *before!=d.kind {self.ambiguous.insert(id.clone());self.ambiguous_role.insert(id.clone());}
        }
        // Strongest measurement first. Charging is preferred for the same verified
        // HID++ unit seen over cable as well as radio; stable metadata breaks ties.
        fn rank(d:&Device)->(u8,u8,bool,bool,&str,Option<&str>){
            (confidence(d),match d.charging{Some(true)=>2,Some(false)=>1,None=>0},d.kind!=Kind::Other,d.source==Source::HeadsetControl,&d.name,d.container.as_deref())
        }
        match self.rows.entry(id){
            std::collections::btree_map::Entry::Vacant(v)=>{v.insert(d);}
            std::collections::btree_map::Entry::Occupied(mut o)=>{
                if rank(&d)>rank(o.get()){o.insert(d);}
            }
        }
    }
    fn finish(self)->BTreeMap<String,Device>{
        let Self{mut rows,seen_role,ambiguous,ambiguous_role,..}=self;
        for (id,d) in &mut rows {
            if ambiguous.contains(id) {d.source=Source::Conflicting;d.battery=None;d.charging=None;d.estimated=false;}
            if ambiguous_role.contains(id){d.kind=Kind::Other;}
            else if let Some(kind)=seen_role.get(id){d.kind = *kind;}
        }
        rows
    }
}
/// Read-only snapshot, independent from Bluetooth radio state. No background cache
/// for vanished/sleeping peripherals, no estimated charge from device presence.
pub fn scan()->Vec<Device>{scan_with_headsetcontrol(None)}
/// Optional explicit provider, disabled by default; suitable only for a background worker.
pub fn scan_with_headsetcontrol(config:Option<&ApprovedHeadsetControl>)->Vec<Device>{
    let collections=collect(config.is_some());
    #[cfg(test)]
    if TRACE_HOST_PROBE.load(Relaxed){println!("radio collection candidates={}, exact G703 long collections={}",collections.len(),collections.iter().filter(|c|g703(c)&&long_collection(c)).count());}
    let mut out=SnapshotRows::new();
    let xenta_rows=xenta::scan(&collections);
    // The device-specific input identifies the mouse; a generic property on its
    // composite receiver is not a second accessory, nor proof of a spare mouse.
    // Keep an unrelated receiver, even another identical VID/PID, independent.
    let represented=|c:&Collection| xenta_rows.iter().any(|(node,pid,id,_)|
        xenta_model::same_usb((*node,*pid,id),(c.usb_node,c.pid,&c.physical_id)));
    let mut feature_paths:Vec<_>=collections.iter().filter(|c|c.feature.is_some() && !represented(c))
        .map(|c|c.path.as_slice()).collect();
    feature_paths.sort_unstable();feature_paths.dedup();
    // Bound driver waits across the whole scan (at most eight 300 ms GETs);
    // rotate eligible paths on dense setups. A skipped collection can still use
    // its genuine Windows property without presenting a fabricated percentage.
    if feature_paths.len()>8{
        static NEXT:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
        let start=NEXT.fetch_add(8,Relaxed)%feature_paths.len();
        feature_paths.rotate_left(start);feature_paths.truncate(8);
    }
    for c in &collections{
        if !g703(c) && !represented(c){
            if let Some(d)=generic(c,xenta_model::take_feature(&mut feature_paths,&c.path)){out.merge(d);}
        }
    }
    // Group by concrete physical USB identity, not VID/PID or friendly name. Probe
    // each exact G703 endpoint once; use unit/model data before accepting the battery.
    let mut tried=std::collections::HashSet::new();
    for c in collections.iter().filter(|c|g703(c)&&long_collection(c)){
        if !tried.insert((c.pid,c.physical_id.clone())){continue;}
        let short=collections.iter().find(|s|s.pid==c.pid&&s.physical_id==c.physical_id&&short_collection(s));
        if let Some(d)=g703_read(c,short){out.merge(d);}
        else if let Some(d)=generic(c,xenta_model::take_feature(&mut feature_paths,&c.path)){out.merge(d);}
    }
    for (_,_,_,d) in xenta_rows{out.merge(d);}
    for d in vendor_status(){out.merge(d);}
    if let Some(config)=config{for d in headsetcontrol::scan(config,&collections){out.merge(d);}}
    let mut rows:Vec<_>=out.finish().into_values().collect();
    rows.sort_by_key(|d|(d.name.to_ascii_lowercase(),d.id.clone()));
    rows
}

#[cfg(test)]
mod tests{
    use super::*;
    fn unit()->Vec<u8>{vec![2,1,2,3,4,0,0,0x40,0x86,0xc0,0x90,0,0,0,0,0]}
    #[test]
    fn collection_identity_keeps_parent_leaf_instance_precedence(){
        let value=|id:&str|Some(id.to_owned());
        assert_eq!(identity_from_evidence(value("parent"),||panic!("don't query leaf"),||panic!("don't query instance")),
            Some((value("parent"),"parent".into())));
        assert_eq!(identity_from_evidence(None,||value("leaf"),||panic!("don't query instance")),
            Some((value("leaf"),"leaf".into())));
        assert_eq!(identity_from_evidence(None,||None,||value("instance")),Some((None,"instance".into())));
        assert_eq!(identity_from_evidence(None,||None,||None),None);
    }
    #[test]
    fn battery_strength_real_logical_range_not_signal_or_unknown(){
        assert_eq!(standard_percent(0,0,255),Some(0));
        assert_eq!(standard_percent(128,0,255),Some(50));
        assert_eq!(standard_percent(255,0,255),Some(100));
        assert_eq!(standard_percent(256,0,255),None);
        assert_eq!(standard_percent(0,1,100),None);
        assert_eq!(valid_percent(101),None);assert_eq!(valid_percent(255),None);
    }
    #[test]
    fn vendor_requests_are_read_only_and_identity_precedes_voltage(){
        let asked=std::cell::RefCell::new(Vec::new());
        let result=query_g703(|r|{asked.borrow_mut().push(r);Some(match r{
            Request::UnitFeature=>vec![5],Request::Unit(5)=>unit(),Request::BatteryFeature=>vec![9],
            Request::Battery(9)=>vec![0x0e,0xe3,0x80],_=>panic!("unexpected GET"),
        })}).unwrap();
        assert_eq!(&*asked.borrow(),&[Request::UnitFeature,Request::Unit(5),Request::BatteryFeature,Request::Battery(9)]);
        assert_eq!(result.0,"logi:unit:01020304");assert_eq!(result.1,50);assert!(result.2);
        let invalid=query_g703(|r|Some(match r{Request::UnitFeature=>vec![4],Request::Unit(4)=>{
            let mut p=unit();p[7]=0; p
        },_=>panic!("do not access battery of unmatched receiver device")}));
        assert!(invalid.is_none());
        for r in [Request::UnitFeature,Request::BatteryFeature,Request::Unit(3),Request::Battery(4)] {
            assert!(r.packet(0xff).is_some());assert!(r.packet(1).is_some());assert!(r.packet(2).is_none());
        }
        assert_eq!(&Request::BatteryFeature.packet(1).unwrap()[..7],&[0x11,1,0,SW_ID,0x10,1,0]);
        assert_eq!(&Request::Battery(6).packet(1).unwrap()[..7],&[0x11,1,6,SW_ID,0,0,0]);
        assert!(Request::Battery(0xff).packet(1).is_none());
    }
    #[test]
    fn reply_correlation_and_voltage_estimate_fail_closed(){
        let msg=[0x10,1,6,SW_ID,0x0f,0xe3,0x80];
        assert_eq!(reply(&msg,1,Request::Battery(6)),Reply::Matched(&msg[4..]));
        let mut p=msg;p[3]=0x0d;assert_eq!(reply(&p,1,Request::Battery(6)),Reply::Foreign);
        p=msg;p[1]=2;assert_eq!(reply(&p,1,Request::Battery(6)),Reply::Foreign);
        p=msg;p[2]=7;assert_eq!(reply(&p,1,Request::Battery(6)),Reply::Invalid);
        p=msg;p[2]=0xff;p[3]=6;p[4]=SW_ID;assert_eq!(reply(&p,1,Request::Battery(6)),Reply::Invalid);
        assert_eq!(reply(&msg[..5],1,Request::Battery(6)),Reply::Invalid);
        assert_eq!(g703_estimate(3811),Some(50));assert_eq!(g703_estimate(4186),Some(100));
        assert_eq!(g703_estimate(0),None);assert_eq!(g703_estimate(65535),None);
        assert_eq!(voltage(&[0,0,0]),None);
    }
    #[test]
    fn external_provider_fresh_connected_radio_rows_only(){
        let now=SystemTime::now();assert!(fresh(now,now));
        assert!(!fresh(now-Duration::from_secs(121),now));
        assert!(!fresh(now+Duration::from_secs(1),now));
        let rows=parse_vendor(br#"[{"key":"logi:unit:01020304","name":"Mouse","kind":"mouse","via":"Logitech receiver","percent":75,"connected":true,"asleep":false,"charging":true,"millivolts":3922},
        {"key":"a","name":"Stale","via":"2.4 GHz receiver","percent":99,"connected":true,"asleep":true},
        {"key":"b","name":"Disconnected","via":"2.4 GHz receiver","percent":99,"connected":false,"asleep":false},
        {"key":"c","name":"Bluetooth","via":"Bluetooth","percent":80,"connected":true,"asleep":false}]"#);
        assert_eq!(rows.len(),1);assert_eq!(rows[0].battery,Some(75));assert_eq!(rows[0].charging,Some(true));assert!(rows[0].estimated);
        assert_eq!(rows[0].id,stable("logi:unit:01020304").unwrap());
        assert!(parse_vendor(b"bad JSON").is_empty());assert!(parse_vendor(&vec![0;65537]).is_empty());
    }
    #[test]
    fn conflicts_are_sticky_and_roles_never_infer_an_accessory(){
        let a=|n,kind|Device{id:"receiver:fixture".into(),name:"Fixture".into(),kind,battery:Some(n),source:Source::HidBattery,..Default::default()};
        for values in [[50,60,50],[60,50,60],[50,60,70],[70,50,60]]{
            let mut set=SnapshotRows::new();
            for v in values{set.merge(a(v,Kind::Mouse));}
            assert_eq!(set.finish()["receiver:fixture"].battery,None);
        }
        let mut set=SnapshotRows::new();
        set.merge(a(50,Kind::Mouse));set.merge(a(50,Kind::Keyboard));set.merge(a(50,Kind::Mouse));
        let rows=set.finish();
        assert_eq!(rows["receiver:fixture"].battery,None);
        assert_eq!(rows["receiver:fixture"].kind,Kind::Other);
        assert_eq!(rows["receiver:fixture"].source,Source::Conflicting);
    }
    #[test]
    fn mixed_source_precedence_is_order_independent(){
        let d=|source,value,kind|Device{id:"receiver:fixture".into(),name:"Fixture".into(),kind,battery:Some(value),source,..Default::default()};
        let orders=[[0,1,2],[0,2,1],[1,0,2],[1,2,0],[2,0,1],[2,1,0]];
        let conflicting=[d(Source::WindowsProperty,50,Kind::Mouse),d(Source::WindowsProperty,60,Kind::Mouse),d(Source::HidBattery,70,Kind::Other)];
        let consistent=[d(Source::WindowsProperty,50,Kind::Mouse),d(Source::WindowsProperty,50,Kind::Mouse),d(Source::HidBattery,70,Kind::Other)];
        for order in orders{
            let mut set=SnapshotRows::new();
            for i in order{set.merge(conflicting[i].clone());}
            let rows=set.finish();assert_eq!(rows["receiver:fixture"].battery,None);
            assert_eq!(rows["receiver:fixture"].kind,Kind::Mouse);
            let mut set=SnapshotRows::new();
            for i in order{set.merge(consistent[i].clone());}
            let rows=set.finish();assert_eq!(rows["receiver:fixture"].battery,Some(70));
            assert_eq!(rows["receiver:fixture"].kind,Kind::Mouse);assert_eq!(rows["receiver:fixture"].source,Source::HidBattery);
        }
    }
    #[test]
    fn same_confidence_external_sources_keep_deterministic_provenance(){
        let row=|source,battery|Device{id:"receiver:fixture".into(),name:"Fixture headset".into(),kind:Kind::Headset,battery:Some(battery),source,..Default::default()};
        let vendor=row(Source::Vendor,50);let headset=row(Source::HeadsetControl,60);
        assert_eq!(confidence(&vendor),confidence(&headset));
        for (first,second) in [(&vendor,&headset),(&headset,&vendor)]{
            let mut rows=SnapshotRows::new();rows.merge(first.clone());rows.merge(second.clone());
            let result=rows.finish();assert_eq!(result["receiver:fixture"].source,Source::HeadsetControl);assert_eq!(result["receiver:fixture"].battery,Some(60));
        }
    }
    #[test]
    #[ignore="explicit one-shot read-only supported battery hardware probe; never normal tests"]
    fn host_receiver_battery_probe(){
        assert_eq!(std::env::var("SMOOTH_QA_RADIO_READONLY").as_deref(),Ok("authorized"));
        TRACE_HOST_PROBE.store(true,Relaxed);
        let rows=scan();
        TRACE_HOST_PROBE.store(false,Relaxed);
        for d in &rows {println!("known model={} source={:?} battery={:?} estimated={} charging={:?}",d.name,d.source,d.battery,d.estimated,d.charging);}
        assert!(rows.iter().all(|d|d.battery.is_none_or(|p|p<=100)&&d.id.starts_with("receiver:")));
        assert_eq!(rows.iter().map(|d|&d.id).collect::<std::collections::HashSet<_>>().len(),rows.len());
    }
}
