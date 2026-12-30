//! Battery, power modes and plans, screen brightness.
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Power::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    pub plugged: bool,
    pub saver: bool,
    pub minutes: Option<u32>,
}
/// Reuse the same system power read even on a desktop or when the battery
/// percentage is unknown. The saver bit has its own exact validity.
#[derive(Clone,Copy,Debug,Default,PartialEq)]
pub struct PowerSample{
    pub battery:Option<Battery>,
    pub saver:Option<bool>,
}
fn decode_power_status(s:SYSTEM_POWER_STATUS)->PowerSample{
    // 128: no battery; 255: unknown. Keep the existing battery semantics.
    let battery=(s.BatteryFlag & 128 == 0 && s.BatteryFlag != 255 && s.BatteryLifePercent <= 100).then_some(Battery {
        percent:s.BatteryLifePercent,
        charging:s.BatteryFlag & 8 != 0,
        plugged:s.ACLineStatus==1,
        saver:s.SystemStatusFlag==1,
        minutes:(s.BatteryLifeTime!=u32::MAX).then_some(s.BatteryLifeTime/60),
    });
    let saver=smooth_core::saver_decoration::observed(Some(s.SystemStatusFlag));
    PowerSample{battery,saver}
}
pub fn power_sample()->PowerSample{
    let mut s=SYSTEM_POWER_STATUS::default();
    if unsafe{GetSystemPowerStatus(&mut s)}.is_err(){return PowerSample::default();}
    decode_power_status(s)
}
pub fn battery()->Option<Battery>{power_sample().battery}

#[cfg(test)]
mod saver_tests{
    use super::*;
    #[test]
    fn saver_flag_is_independent_of_missing_battery_and_unknown_status(){
        let desktop=SYSTEM_POWER_STATUS{BatteryFlag:128,BatteryLifePercent:255,SystemStatusFlag:1,..Default::default()};
        let sample=decode_power_status(desktop);
        assert!(sample.battery.is_none());assert_eq!(sample.saver,Some(true));
        let unknown=SYSTEM_POWER_STATUS{BatteryFlag:255,BatteryLifePercent:255,SystemStatusFlag:255,..Default::default()};
        assert_eq!(decode_power_status(unknown),PowerSample::default());
        let present=SYSTEM_POWER_STATUS{BatteryFlag:8,BatteryLifePercent:70,ACLineStatus:1,SystemStatusFlag:0,
            BatteryLifeTime:300,..Default::default()};
        let sample=decode_power_status(present);
        assert_eq!(sample.saver,Some(false));
        assert_eq!(sample.battery,Some(Battery{percent:70,charging:true,plugged:true,saver:false,minutes:Some(5)}));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Efficiency,
    Balanced,
    Performance,
}
const EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const BETTER: GUID = GUID::from_u128(0x3af9b8d9_7c97_431d_ad78_34a8bfea439f);
const BEST: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

fn powrprof(name: PCSTR) -> Option<unsafe extern "system" fn() -> isize> {
    unsafe { GetProcAddress(LoadLibraryExW(w!("powrprof.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?, name) }
}
/// The slider in Windows' power settings. `None` when the current plan has no modes.
pub fn mode() -> Option<Mode> {
    mode_while(|| true).flatten()
}
/// Outer None is a retired request; inner None retains the existing no-mode
/// result. Do not query another mode after a blocking symbol lookup retires it.
pub fn mode_while(current: impl Fn() -> bool) -> Option<Option<Mode>> {
    if !current(){return None;}
    unsafe {
        let Some(symbol)=powrprof(s!("PowerGetEffectiveOverlayScheme")) else{return current().then_some(None);};
        let f: unsafe extern "system" fn(*mut GUID) -> u32 = std::mem::transmute(symbol);
        let mut g = GUID::zeroed();
        if !current(){return None;}
        let ok=f(&mut g)==0;
        if !current(){return None;}
        Some(ok.then_some(match g {
            EFFICIENCY => Mode::Efficiency,
            BEST | BETTER => Mode::Performance,
            _ => Mode::Balanced,
        }))
    }
}
pub fn set_mode(m: Mode) -> bool {
    unsafe {
        let Some(f) = powrprof(s!("PowerSetActiveOverlayScheme")) else { return false };
        // The id is passed by value; on 64-bit Windows that means a pointer to a copy.
        let f: unsafe extern "system" fn(GUID) -> u32 = std::mem::transmute(f);
        f(match m {
            Mode::Efficiency => EFFICIENCY,
            Mode::Balanced => GUID::zeroed(),
            Mode::Performance => BEST,
        }) == 0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub id: u128,
    pub name: String,
    pub active: bool,
}
pub fn plans() -> Vec<Plan> {
    plans_while(|| true).unwrap_or_default()
}
/// A visible consumer may retire the enumeration between native reads.
/// None means the request was cancelled, not an empty set of power plans.
pub fn plans_while(current: impl Fn() -> bool) -> Option<Vec<Plan>> {
    if !current() { return None; }
    unsafe {
        let mut p = std::ptr::null_mut();
        let active = if PowerGetActiveScheme(None, &mut p).is_ok() && !p.is_null() {
            let g = current().then(|| *p);
            let _ = LocalFree(Some(HLOCAL(p as _)));
            g
        } else {
            None
        };
        if !current() { return None; }
        let mut out = vec![];
        for i in 0.. {
            if !current() { return None; }
            let (mut g, mut n) = (GUID::zeroed(), 16u32);
            let read=PowerEnumerate(None, None, None, ACCESS_SCHEME, i, Some(&mut g as *mut _ as _), &mut n);
            if !current() { return None; }
            if read.is_err() { break; }
            if n != 16 { continue; }
            let (mut b, mut n) = ([0u16; 256], 512u32);
            if !current() { return None; }
            let name=PowerReadFriendlyName(None, Some(&g), None, None, Some(b.as_mut_ptr() as _), &mut n);
            if !current() { return None; }
            if name.is_ok() && n <= 512 && n % 2 == 0 {
                out.push(Plan { id: g.to_u128(), name: crate::util::text(&b), active: active==Some(g) });
            }
        }
        current().then_some(out)
    }
}
pub fn set_plan(id: u128) -> bool {
    unsafe { PowerSetActiveScheme(None, Some(&GUID::from_u128(id))).is_ok() }
}

#[path = "power_brightness.rs"]
mod light;
pub use light::{brightness, merge_preview, screen_for_monitor, Cmd, Controller, Group, GroupRequest, GroupResult, GroupView, Screen, Snapshot, Target};
