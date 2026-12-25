//! Connection, Wi-Fi networks, Bluetooth.
use crate::Post;
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;
use windows::core::*;
use windows::Devices::Bluetooth::*;
use windows::Devices::Enumeration::*;
use windows::Devices::Radios::*;
use windows::Networking::Connectivity::*;
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::WiFi::*;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Wifi {
    pub ssid: String,
    /// 0–100.
    pub signal: u32,
    pub secure: bool,
    pub known: bool,
    pub connected: bool,
    /// What Windows calls it; not always the name of the network.
    pub profile: String,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Bluetooth {
    /// Local Windows association endpoint or physical device container identity, never a friendly name.
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub battery: Option<u8>,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Net {
    pub online: bool,
    /// Name of the connection; the network's name on Wi-Fi.
    pub name: String,
    pub wireless: bool,
    /// 0–4.
    pub bars: u8,
    /// `None`: this computer has no such radio.
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub networks: Vec<Wifi>,
    /// Windows wants the location permission before it lists networks.
    pub blocked: bool,
    /// The network that could not be joined last time.
    pub failed: Option<String>,
    pub devices: Vec<Bluetooth>,
    /// True only after both Classic and LE paired-device enumerations succeed.
    pub devices_complete: bool,
}
impl Net {
    pub fn selected_bluetooth(&self, id: Option<&str>, name: &str) -> Option<&Bluetooth> {
        if id.is_none() && !self.devices_complete {
            return None;
        }
        selected_bluetooth(&self.devices, id, name)
    }
}
#[derive(Clone, Debug)]
pub enum Cmd {
    Refresh,
    /// Look around for networks and devices.
    Scan,
    /// Refresh paired Bluetooth devices and battery without scanning Wi-Fi.
    BluetoothDevices,
    WifiPower(bool),
    BluetoothPower(bool),
    Connect(String, Option<String>),
    /// See whether joining this network has worked; so many looks are left.
    Check(String, u8),
    Disconnect,
}

fn radio(kind: RadioKind) -> Option<Radio> {
    Radio::GetRadiosAsync().ok()?.join().ok()?.into_iter().find(|r| r.Kind().is_ok_and(|k| k == kind))
}
fn power(kind: RadioKind, on: bool) {
    let _ = Radio::RequestAccessAsync().and_then(|a| a.join());
    if let Some(r) = radio(kind) {
        let _ = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off }).and_then(|a| a.join());
    }
}

fn status(n: &mut Net) {
    (n.online, n.name, n.wireless, n.bars) = (false, String::new(), false, 0);
    let Ok(p) = NetworkInformation::GetInternetConnectionProfile() else { return };
    n.online = p.GetNetworkConnectivityLevel().is_ok_and(|l| l == NetworkConnectivityLevel::InternetAccess);
    n.wireless = p.IsWlanConnectionProfile().unwrap_or(false);
    n.name = p.ProfileName().map(|s| s.to_string()).unwrap_or_default();
    n.bars = p.GetSignalBars().and_then(|b| b.Value()).unwrap_or(4).min(4);
}

struct Wlan {
    handle: HANDLE,
    interface: GUID,
}
impl Wlan {
    fn open() -> Option<Wlan> {
        unsafe {
            let (mut v, mut h) = (0, HANDLE::default());
            if WlanOpenHandle(2, None, &mut v, &mut h) != 0 {
                return None;
            }
            let mut l = std::ptr::null_mut();
            let mut w = Wlan { handle: h, interface: GUID::zeroed() };
            if WlanEnumInterfaces(h, None, &mut l) != 0 || l.is_null() {
                return None;
            }
            let found = (*l).dwNumberOfItems > 0;
            if found {
                w.interface = (*l).InterfaceInfo[0].InterfaceGuid;
            }
            WlanFreeMemory(l as _);
            found.then_some(w)
        }
    }
    fn list(&self) -> std::result::Result<Vec<Wifi>, u32> {
        unsafe {
            let mut l = std::ptr::null_mut();
            let r = WlanGetAvailableNetworkList(self.handle, &self.interface, 0, None, &mut l);
            if r != 0 || l.is_null() {
                return Err(r);
            }
            let mut out: Vec<Wifi> = vec![];
            for n in std::slice::from_raw_parts((*l).Network.as_ptr(), (*l).dwNumberOfItems as usize) {
                let s = &n.dot11Ssid;
                let ssid = String::from_utf8_lossy(&s.ucSSID[..(s.uSSIDLength as usize).min(32)]).into_owned();
                if ssid.is_empty() {
                    continue;
                }
                let w = Wifi {
                    ssid,
                    signal: n.wlanSignalQuality,
                    secure: n.bSecurityEnabled.as_bool(),
                    known: n.dwFlags & 2 != 0,
                    connected: n.dwFlags & 1 != 0,
                    profile: crate::util::text(&n.strProfileName),
                };
                match out.iter_mut().find(|o| o.ssid == w.ssid) {
                    Some(o) => {
                        o.signal = o.signal.max(w.signal);
                        o.known |= w.known;
                        // Two different ones can have the same name. Better to ask for a password in vain.
                        o.secure |= w.secure;
                        if o.profile.is_empty() {
                            o.profile = w.profile;
                        }
                        o.connected |= w.connected;
                    }
                    None => out.push(w),
                }
            }
            WlanFreeMemory(l as _);
            out.sort_by_key(|w| (!w.connected, !w.known, std::cmp::Reverse(w.signal)));
            Ok(out)
        }
    }
    /// `true` when a new password is being tried.
    fn connect(&self, ssid: &str, password: Option<&str>) -> bool {
        let list = self.list().unwrap_or_default();
        // Gone since the list was shown.
        let Some(w) = list.iter().find(|w| w.ssid == ssid) else { return false };
        let save = |xml: String, replace: bool| unsafe {
            let mut why = 0;
            WlanSetProfile(self.handle, &self.interface, 0, &HSTRING::from(xml), None, replace, None, &mut why);
        };
        let name = match password {
            Some(p) => {
                save(profile(ssid, p), true);
                ssid
            }
            None if w.known => &w.profile,
            None if !w.secure => {
                save(profile(ssid, ""), false);
                ssid
            }
            None => return false,
        };
        let name = HSTRING::from(name);
        let c = WLAN_CONNECTION_PARAMETERS { wlanConnectionMode: wlan_connection_mode_profile, strProfile: PCWSTR(name.as_ptr()), dot11BssType: dot11_BSS_type_any, ..Default::default() };
        unsafe { WlanConnect(self.handle, &self.interface, &c, None) };
        password.is_some()
    }
    fn forget(&self, profile: &str) {
        unsafe {
            WlanDeleteProfile(self.handle, &self.interface, &HSTRING::from(profile), None);
        }
    }
}
impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.handle, None);
        }
    }
}
fn profile(ssid: &str, password: &str) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let security = if password.is_empty() {
        "<authEncryption><authentication>open</authentication><encryption>none</encryption><useOneX>false</useOneX></authEncryption>".to_string()
    } else {
        format!("<authEncryption><authentication>WPA2PSK</authentication><encryption>AES</encryption><useOneX>false</useOneX></authEncryption><sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", esc(password))
    };
    // Anybody can put up an open network with the same name, so those are never joined unasked.
    let mode = if password.is_empty() { "manual" } else { "auto" };
    let s = esc(ssid);
    format!("<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{s}</name><SSIDConfig><SSID><name>{s}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>{mode}</connectionMode><MSM><security>{security}</security></MSM></WLANProfile>")
}

/// Resolve a saved identity exactly. Legacy names must identify just one paired device, including offline devices.
pub fn selected_bluetooth<'a>(devices: &'a [Bluetooth], id: Option<&str>, legacy_name: &str) -> Option<&'a Bluetooth> {
    let mut matches = devices.iter().filter(|d| id.map_or_else(|| d.name.eq_ignore_ascii_case(legacy_name), |id| d.id == id));
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

/// Evidence is local to one fresh paired-device snapshot. Stable exact identity
/// outranks old name-only/incomparable-ID reports, irrespective of enumeration
/// order. Multiple valid reports at the same rank retain the conservative minimum
/// (e.g. separate parts of a paired headset). An authoritative unknown report
/// never becomes a lower-confidence guessed percentage.
#[derive(Clone, Copy, Debug, Default)]
struct BatteryEvidence {
    exact_seen: bool,
    exact: Option<u8>,
    legacy: Option<u8>,
}
impl BatteryEvidence {
    fn observe(&mut self, authoritative: bool, raw: u32) {
        let value = (raw <= 100).then_some(raw as u8);
        if authoritative {
            self.exact_seen = true;
        }
        if let Some(value) = value {
            let target = if authoritative { &mut self.exact } else { &mut self.legacy };
            *target = Some(target.map_or(value, |old| old.min(value)));
        }
    }
    fn value(&self) -> Option<u8> {
        if self.exact_seen {
            self.exact
        } else {
            self.legacy
        }
    }
}
fn attach_battery(devices: &[Bluetooth], evidence: &mut [BatteryEvidence], driver_id: Option<&str>, driver_name: &str, raw: u32) {
    let driver_name = driver_name.to_lowercase();
    let mut exact = devices.iter().enumerate().filter(|(_, d)| driver_id == Some(d.id.as_str()));
    let (idx, authoritative) = if let Some((idx, _)) = exact.next() {
        // A unique stable association (not merely its name) identifies the reporter.
        if exact.next().is_some() {
            return;
        }
        (idx, true)
    } else {
        // Older drivers expose no comparable identity. A longest-name match may
        // be reasonable, but ties are ambiguous including disconnected devices.
        let matches = devices.iter().enumerate().filter_map(|(idx, d)| {
            let name = d.name.to_lowercase();
            (!name.is_empty() && driver_name.strip_prefix(&name).is_some_and(|suffix| suffix.is_empty() || suffix.starts_with([' ', '(', '[']))).then_some((idx, name.len()))
        });
        let mut best = None;
        let mut ambiguous = false;
        for (idx, length) in matches {
            match best {
                None => best = Some((idx, length)),
                Some((_, previous)) if length > previous => {
                    best = Some((idx, length));
                    ambiguous = false;
                }
                Some((_, previous)) if length == previous => ambiguous = true,
                _ => {}
            }
        }
        let Some((idx, _)) = best.filter(|_| !ambiguous) else { return };
        // Names are only a fallback when one side lacks a comparable identity.
        // An unmatched same-type container/AEP id can belong to an old device.
        let device_id = &devices[idx].id;
        if driver_id.is_some_and(|reporter| ["container:", "aep:"].iter().any(|kind| reporter.starts_with(kind) && device_id.starts_with(kind))) {
            return;
        }
        (idx, false)
    };
    // Even a unique legacy name cannot distinguish duplicate stable identities.
    if devices[idx].connected && devices.iter().filter(|d| d.id == devices[idx].id).count() == 1 {
        if let Some(target) = evidence.get_mut(idx) {
            target.observe(authoritative, raw);
        }
    }
}
fn apply_batteries(devices: &mut [Bluetooth], evidence: &[BatteryEvidence]) {
    for (idx, d) in devices.iter_mut().enumerate() {
        d.battery = if d.connected { evidence.get(idx).and_then(BatteryEvidence::value) } else { None };
    }
}

// Incomplete paired inventory cannot establish unique friendly names; only an
// exact stable association may contribute (duplicate-ID ambiguity is checked
// by attach_battery as usual).
fn battery_report_allowed(complete: bool, devices: &[Bluetooth], id: Option<&str>) -> bool {
    complete || id.is_some_and(|id| devices.iter().any(|d| d.id == id))
}
const AEP_CONTAINER: &HSTRING = h!("System.Devices.Aep.ContainerId");
const PNP_CONTAINER: &HSTRING = h!("System.Devices.ContainerId");
const AEP_ID: &HSTRING = h!("System.Devices.Aep.AepId");

fn container(d: &DeviceInformation, key: &HSTRING) -> Option<String> {
    let id = d.Properties().ok()?.Lookup(key).ok()?.cast::<windows::Foundation::IReference<GUID>>().ok()?.Value().ok()?;
    // The null GUID and the reserved computer container do not identify an accessory.
    if id == GUID::default() || id == GUID::from_u128(0x00000000_0000_0000_ffff_ffffffffffff) {
        return None;
    }
    Some(format!("container:{id:?}"))
}

fn paired() -> (Vec<Bluetooth>, bool) {
    const CONNECTED: &HSTRING = h!("System.Devices.Aep.IsConnected");
    const BATTERY: &HSTRING = h!("{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2");
    let ask = |selector: Result<HSTRING>| -> Result<Vec<Bluetooth>> {
        let props: windows_collections::IIterable<HSTRING> = vec![CONNECTED.clone(), AEP_CONTAINER.clone()].into();
        let all = DeviceInformation::FindAllAsyncAqsFilterAndAdditionalProperties(&selector?, &props)?.join()?;
        Ok(all
            .into_iter()
            .filter_map(|d| {
                let on = d.Properties().ok()?.Lookup(CONNECTED).ok().and_then(|v| v.cast::<windows::Foundation::IReference<bool>>().ok()?.Value().ok()).unwrap_or(false);
                let id = container(&d, AEP_CONTAINER).or_else(|| d.Id().ok().filter(|id| !id.is_empty()).map(|id| format!("aep:{}", id.to_string_lossy().to_lowercase())))?;
                Some(Bluetooth { id, name: d.Name().ok()?.to_string(), connected: on, battery: None })
            })
            .collect())
    };
    let classic = ask(BluetoothDevice::GetDeviceSelectorFromPairingState(true));
    let le = ask(BluetoothLEDevice::GetDeviceSelectorFromPairingState(true));
    let complete = classic.is_ok() && le.is_ok();
    let mut out: Vec<Bluetooth> = vec![];
    for d in classic.unwrap_or_default().into_iter().chain(le.unwrap_or_default()) {
        match out.iter_mut().find(|o| o.id == d.id) {
            Some(o) => o.connected |= d.connected,
            None => out.push(d),
        }
    }
    // Battery levels hang on a driver-level device with a similar name.
    if out.iter().any(|d| d.connected) {
        let levels = || -> Result<Vec<(Option<String>, String, u32)>> {
            let props: windows_collections::IIterable<HSTRING> = vec![BATTERY.clone(), PNP_CONTAINER.clone(), AEP_ID.clone()].into();
            let all = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(h!("System.Devices.DeviceInstanceId:~<\"BTH\""), &props, DeviceInformationKind::Device)?.join()?;
            Ok(all
                .into_iter()
                .filter_map(|d| {
                    let value = d.Properties().ok()?.Lookup(BATTERY).ok()?;
                    let percent = value
                        .cast::<windows::Foundation::IReference<u8>>()
                        .and_then(|v| v.Value())
                        .ok()
                        .map(u32::from)
                        .or_else(|| value.cast::<windows::Foundation::IReference<u32>>().ok()?.Value().ok())?;
                    let id = container(&d, PNP_CONTAINER).or_else(|| {
                        let id = d.Properties().ok()?.Lookup(AEP_ID).ok()?.cast::<windows::Foundation::IReference<HSTRING>>().ok()?.Value().ok()?;
                        (!id.is_empty()).then(|| format!("aep:{}", id.to_string_lossy().to_lowercase()))
                    });
                    // An exact identity is sufficient even if the reporter has no display name.
                    Some((id, d.Name().map(|name| name.to_string()).unwrap_or_default(), percent))
                })
                .collect())
        };
        let mut evidence = vec![BatteryEvidence::default(); out.len()];
        for (id, name, v) in levels().unwrap_or_default() {
            if battery_report_allowed(complete, &out, id.as_deref()) {
                attach_battery(&out, &mut evidence, id.as_deref(), &name, v);
            }
        }
        apply_batteries(&mut out, &evidence);
    }
    out.retain(|d| !d.name.is_empty());
    out.sort_by_key(|d| (!d.connected, d.name.to_lowercase(), d.id.clone()));
    (out, complete)
}

pub fn start(post: Post<Net>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let own = tx.clone();
    crate::util::thread("network", move || {
        let send = own.clone();
        let _ = NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(move |_| {
            let _ = send.send(Cmd::Refresh);
            Ok(())
        }));
        for kind in [RadioKind::WiFi, RadioKind::Bluetooth] {
            if let Some(r) = radio(kind) {
                let send = own.clone();
                let _ = r.StateChanged(&windows::Foundation::TypedEventHandler::new(move |_, _| {
                    let cmd = if kind == RadioKind::Bluetooth { Cmd::BluetoothDevices } else { Cmd::Refresh };
                    let _ = send.send(cmd);
                    Ok(())
                }));
                // Keep it: the event dies with the object.
                std::mem::forget(r);
            }
        }
        let mut net = Net::default();
        let mut last = None;
        let mut cmd = Cmd::Refresh;
        loop {
            let scan = matches!(cmd, Cmd::Scan);
            let bt_scan = scan || matches!(cmd, Cmd::BluetoothDevices | Cmd::BluetoothPower(_));
            match cmd {
                Cmd::WifiPower(on) => power(RadioKind::WiFi, on),
                Cmd::BluetoothPower(on) => power(RadioKind::Bluetooth, on),
                Cmd::Connect(ssid, pw) => {
                    net.failed = None;
                    if Wlan::open().is_some_and(|w| w.connect(&ssid, pw.as_deref())) {
                        later(&own, 1500, Cmd::Check(ssid, 10));
                    }
                    later(&own, 2500, Cmd::Scan);
                }
                Cmd::Check(ssid, left) => {
                    if let Some(w) = Wlan::open() {
                        let on = w.list().is_ok_and(|l| l.iter().any(|w| w.ssid == ssid && w.connected));
                        if on {
                            later(&own, 0, Cmd::Scan);
                        } else if left > 0 {
                            later(&own, 1500, Cmd::Check(ssid, left - 1));
                        } else {
                            // A wrong password must not stay, or nobody would be asked for the right one.
                            w.forget(&ssid);
                            net.failed = Some(ssid);
                            later(&own, 0, Cmd::Scan);
                        }
                    }
                }
                Cmd::Disconnect => unsafe {
                    if let Some(w) = Wlan::open() {
                        WlanDisconnect(w.handle, &w.interface, None);
                    }
                },
                _ => {}
            }
            status(&mut net);
            let on = |k| radio(k).map(|r| r.State().is_ok_and(|s| s == RadioState::On));
            (net.wifi, net.bluetooth) = (on(RadioKind::WiFi), on(RadioKind::Bluetooth));
            if scan {
                if let Some(w) = Wlan::open() {
                    unsafe { WlanScan(w.handle, &w.interface, None, None, None) };
                    match w.list() {
                        Ok(l) => (net.networks, net.blocked) = (l, false),
                        Err(e) => net.blocked = e == ERROR_ACCESS_DENIED.0,
                    }
                }
            }
            if net.bluetooth != Some(true) {
                net.devices.clear();
                net.devices_complete = false;
            } else if bt_scan {
                (net.devices, net.devices_complete) = paired();
            }
            if last.as_ref() != Some(&net) {
                last = Some(net.clone());
                post(net.clone());
            }
            cmd = match rx.recv() {
                Ok(c) => c,
                Err(_) => break,
            };
        }
    });
    tx
}
fn later(tx: &Sender<Cmd>, ms: u64, c: Cmd) {
    let tx = tx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(ms));
        let _ = tx.send(c);
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn battery_uses_the_best_connected_match_and_ignores_unknown() {
        let device = |name: &str, connected| super::Bluetooth { id: name.into(), name: name.into(), connected, battery: None };
        let mut devices = [device("Buds", true), device("Buds Pro", true), device("Mouse", false)];
        let mut evidence = [super::BatteryEvidence::default(); 3];
        for (name, value) in [("Buds Pro (Hands-Free)", 75), ("Buds Pro", 82), ("Buds Pro", 255), ("Buds2", 90), ("Mouse", 55)] {
            super::attach_battery(&devices, &mut evidence, None, name, value);
        }
        super::apply_batteries(&mut devices, &evidence);
        assert_eq!(devices.map(|d| d.battery), [None, Some(75), None]);
    }

    #[test]
    fn stable_identity_beats_legacy_report_in_both_orders() {
        for order in [[(Some("container:fixture"), 80), (None, 20)], [(None, 20), (Some("container:fixture"), 80)]] {
            let mut devices = [super::Bluetooth { id: "container:fixture".into(), name: "Headphones".into(), connected: true, battery: None }];
            let mut evidence = [super::BatteryEvidence::default(); 1];
            for (id, value) in order {
                super::attach_battery(&devices, &mut evidence, id, "Headphones (Hands-Free)", value);
            }
            super::apply_batteries(&mut devices, &evidence);
            assert_eq!(devices[0].battery, Some(80));
        }
    }
    #[test]
    fn exact_same_rank_min_and_unknown_never_use_legacy() {
        let device = || super::Bluetooth { id: "container:fixture".into(), name: "Headphones".into(), connected: true, battery: None };
        let reports = [(None, 5), (Some("container:fixture"), 255), (Some("aep:legacy"), 30), (Some("container:fixture"), 82), (Some("container:fixture"), 76), (Some("container:fixture"), 9999)];
        // All six rotations, both directions: report arrival order is irrelevant.
        for start in 0..reports.len() {
            for reverse in [false, true] {
                let mut devices = [device()];
                let mut evidence = [super::BatteryEvidence::default(); 1];
                for i in 0..reports.len() {
                    let offset = if reverse { reports.len() - 1 - i } else { i };
                    let (id, raw) = reports[(start + offset) % reports.len()];
                    super::attach_battery(&devices, &mut evidence, id, "Headphones", raw);
                }
                super::apply_batteries(&mut devices, &evidence);
                assert_eq!(devices[0].battery, Some(76));
            }
        }
        for reports in [[(Some("container:fixture"), 255), (None, 80)], [(None, 80), (Some("container:fixture"), 101)]] {
            let mut devices = [device()];
            let mut evidence = [super::BatteryEvidence::default(); 1];
            for (id, raw) in reports {
                super::attach_battery(&devices, &mut evidence, id, "Headphones", raw);
            }
            super::apply_batteries(&mut devices, &evidence);
            assert_eq!(devices[0].battery, None);
        }
    }
    #[test]
    fn incomplete_pair_inventory_forbids_name_fallback() {
        let devices = [super::Bluetooth { id: "container:fixture".into(), name: "Headphones".into(), connected: true, battery: None }];
        assert!(!super::battery_report_allowed(false, &devices, None));
        assert!(!super::battery_report_allowed(false, &devices, Some("aep:other")));
        assert!(super::battery_report_allowed(false, &devices, Some("container:fixture")));
        assert!(super::battery_report_allowed(true, &devices, None));
    }
    #[test]
    fn battery_evidence_does_not_attach_to_duplicate_exact_ids_or_offline_devices() {
        let a = super::Bluetooth { id: "container:fixture".into(), name: "Headphones".into(), connected: true, battery: None };
        let mut devices = [a.clone(), a.clone()];
        let mut evidence = [super::BatteryEvidence::default(); 2];
        super::attach_battery(&devices, &mut evidence, Some("container:fixture"), "Headphones", 90);
        super::apply_batteries(&mut devices, &evidence);
        assert!(devices.iter().all(|d| d.battery.is_none()));
        // Even different friendly names do not make a duplicate identity safe.
        devices[1].name = "Other Headset".into();
        super::attach_battery(&devices, &mut evidence, None, "Headphones", 74);
        super::apply_batteries(&mut devices, &evidence);
        assert!(devices.iter().all(|d| d.battery.is_none()));
        let mut devices = [a];
        let mut evidence = [super::BatteryEvidence::default(); 1];
        super::attach_battery(&devices, &mut evidence, Some("container:fixture"), "", 80);
        super::apply_batteries(&mut devices, &evidence);
        assert_eq!(devices[0].battery, Some(80));
        devices[0].connected = false;
        super::apply_batteries(&mut devices, &evidence);
        assert_eq!(devices[0].battery, None);
    }
    #[test]
    fn duplicate_names_never_steal_a_battery_or_legacy_selection() {
        let device = |id: &str, connected| super::Bluetooth { id: id.into(), name: "Headphones".into(), connected, battery: None };
        let mut devices = [device("one", true), device("two", true)];
        let mut evidence = [super::BatteryEvidence::default(); 2];
        super::attach_battery(&devices, &mut evidence, None, "Headphones (Hands-Free)", 40);
        super::apply_batteries(&mut devices, &evidence);
        assert!(devices.iter().all(|d| d.battery.is_none()));
        assert!(super::selected_bluetooth(&devices, None, "Headphones").is_none());
        super::attach_battery(&devices, &mut evidence, Some("two"), "Headphones", 67);
        super::apply_batteries(&mut devices, &evidence);
        assert_eq!(super::selected_bluetooth(&devices, Some("two"), "Headphones").and_then(|d| d.battery), Some(67));
        assert_eq!(super::selected_bluetooth(&devices, Some("one"), "Headphones").and_then(|d| d.battery), None);
        devices[1].connected = false;
        super::attach_battery(&devices, &mut evidence, None, "Headphones", 99);
        super::apply_batteries(&mut devices, &evidence);
        assert!(devices[0].battery.is_none());
        assert!(super::selected_bluetooth(&devices, None, "Headphones").is_none());
        assert!(super::selected_bluetooth(&devices[..1], None, "Headphones").is_some());
        assert!(super::selected_bluetooth(&devices[..1], Some("two"), "Headphones").is_none());
        let mut incomplete = super::Net { devices: devices[..1].to_vec(), ..Default::default() };
        assert!(incomplete.selected_bluetooth(None, "Headphones").is_none());
        assert!(incomplete.selected_bluetooth(Some("one"), "Headphones").is_some());
        incomplete.devices_complete = true;
        assert!(incomplete.selected_bluetooth(None, "Headphones").is_some());
    }

    #[test]
    fn unmatched_comparable_reporter_id_cannot_bind_by_name() {
        let mut devices = [
            super::Bluetooth { id: "container:new".into(), name: "Headphones".into(), connected: true, battery: None },
            super::Bluetooth { id: "aep:new".into(), name: "Earbuds".into(), connected: true, battery: None },
        ];
        let mut evidence = [super::BatteryEvidence::default(); 2];
        super::attach_battery(&devices, &mut evidence, Some("container:old"), "Headphones", 92);
        super::attach_battery(&devices, &mut evidence, Some("aep:old"), "Earbuds", 88);
        super::apply_batteries(&mut devices, &evidence);
        assert!(devices.iter().all(|d| d.battery.is_none()));
        super::attach_battery(&devices, &mut evidence, Some("aep:unrelated-kind"), "Headphones", 51);
        super::attach_battery(&devices, &mut evidence, None, "Earbuds", 62);
        super::apply_batteries(&mut devices, &evidence);
        assert_eq!(devices[0].battery, Some(51));
        assert_eq!(devices[1].battery, Some(62));
    }

    #[test]
    #[ignore = "read-only lookup of the host's current Bluetooth battery reports"]
    fn live_headset_battery_scan() {
        unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).ok().unwrap() };
        let (paired, complete) = super::paired();
        println!("Complete paired-device scan: {complete}");
        println!(
            "connected Bluetooth devices: {}; reporting a valid battery: {}; stable IDs: {}",
            paired.iter().filter(|d| d.connected).count(),
            paired.iter().filter(|d| d.battery.is_some()).count(),
            paired.iter().filter(|d| !d.id.is_empty()).count()
        );
        assert!(paired.iter().all(|d| !d.id.is_empty()));
        assert!(paired.iter().all(|d| d.battery.is_none_or(|v| d.connected && v <= 100)));
    }

    #[test]
    fn names_cannot_break_the_profile() {
        let p = super::profile("a<b>&\"c", "p&<w");
        assert!(p.contains("<name>a&lt;b&gt;&amp;&quot;c</name>") && p.contains("<keyMaterial>p&amp;&lt;w</keyMaterial>"));
        let open = super::profile("open", "");
        assert!(!open.contains("sharedKey") && open.contains(">manual<") && p.contains(">auto<"));
    }
}
