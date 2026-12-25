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

fn attach_battery(devices: &mut [Bluetooth], driver_id: Option<&str>, driver_name: &str, percent: u8) {
    // 255 means unknown on devices using the UCHAR property. It is not 100%.
    if percent > 100 {
        return;
    }
    let driver_name = driver_name.to_lowercase();
    let mut exact = devices.iter().enumerate().filter(|(_, d)| driver_id == Some(d.id.as_str()));
    let idx = if let Some((idx, _)) = exact.next() {
        // A stable association (not merely its name) identifies the reporter.
        if exact.next().is_some() {
            return;
        }
        idx
    } else {
        // Older drivers expose no usable identity. A longest-name match may be reasonable,
        // but ties are ambiguous even if one of the devices is currently disconnected.
        let matches = devices.iter().enumerate().filter(|(_, d)| {
            let name = d.name.to_lowercase();
            !name.is_empty() && driver_name.strip_prefix(&name).is_some_and(|suffix| suffix.is_empty() || suffix.starts_with([' ', '(', '[']))
        });
        let mut best = None;
        let mut ambiguous = false;
        for (idx, d) in matches {
            let length = d.name.len();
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
        // Names are only a fallback when one side lacks a comparable identity. An unmatched
        // authoritative container/AEP id can belong to a previously paired same-named device.
        let device_id = &devices[idx].id;
        if driver_id.is_some_and(|reporter| {
            ["container:", "aep:"].iter().any(|kind| reporter.starts_with(kind) && device_id.starts_with(kind))
        }) {
            return;
        }
        idx
    };
    if devices[idx].connected {
        let d = &mut devices[idx];
        d.battery = Some(d.battery.map_or(percent, |old| old.min(percent)));
    }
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
        let levels = || -> Result<Vec<(Option<String>, String, u8)>> {
            let props: windows_collections::IIterable<HSTRING> = vec![BATTERY.clone(), PNP_CONTAINER.clone(), AEP_ID.clone()].into();
            let all = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(h!("System.Devices.DeviceInstanceId:~<\"BTH\""), &props, DeviceInformationKind::Device)?.join()?;
            Ok(all
                .into_iter()
                .filter_map(|d| {
                    let value = d.Properties().ok()?.Lookup(BATTERY).ok()?;
                    let percent = value.cast::<windows::Foundation::IReference<u8>>().and_then(|v| v.Value()).ok().or_else(|| {
                        value.cast::<windows::Foundation::IReference<u32>>().ok()?.Value().ok()?.try_into().ok()
                    })?;
                    let id = container(&d, PNP_CONTAINER).or_else(|| {
                        let id = d.Properties().ok()?.Lookup(AEP_ID).ok()?.cast::<windows::Foundation::IReference<HSTRING>>().ok()?.Value().ok()?;
                        (!id.is_empty()).then(|| format!("aep:{}", id.to_string_lossy().to_lowercase()))
                    });
                    Some((id, d.Name().ok()?.to_string(), percent))
                })
                .collect())
        };
        for (id, name, v) in levels().unwrap_or_default() {
            if complete || id.as_ref().is_some_and(|id| out.iter().any(|d| d.id == *id)) {
                attach_battery(&mut out, id.as_deref(), &name, v);
            }
        }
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
        for (name, value) in [("Buds Pro (Hands-Free)", 75), ("Buds Pro", 82), ("Buds Pro", 255), ("Buds2", 90), ("Mouse", 55)] {
            super::attach_battery(&mut devices, None, name, value);
        }
        assert_eq!(devices.map(|d| d.battery), [None, Some(75), None]);
    }

    #[test]
    fn duplicate_names_never_steal_a_battery_or_legacy_selection() {
        let device = |id: &str, connected| super::Bluetooth { id: id.into(), name: "Headphones".into(), connected, battery: None };
        let mut devices = [device("one", true), device("two", true)];
        super::attach_battery(&mut devices, None, "Headphones (Hands-Free)", 40);
        assert!(devices.iter().all(|d| d.battery.is_none()));
        assert!(super::selected_bluetooth(&devices, None, "Headphones").is_none());
        super::attach_battery(&mut devices, Some("two"), "Headphones", 67);
        assert_eq!(super::selected_bluetooth(&devices, Some("two"), "Headphones").and_then(|d| d.battery), Some(67));
        assert_eq!(super::selected_bluetooth(&devices, Some("one"), "Headphones").and_then(|d| d.battery), None);
        devices[1].connected = false;
        super::attach_battery(&mut devices, None, "Headphones", 99);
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
        super::attach_battery(&mut devices, Some("container:old"), "Headphones", 92);
        super::attach_battery(&mut devices, Some("aep:old"), "Earbuds", 88);
        assert!(devices.iter().all(|d| d.battery.is_none()));
        super::attach_battery(&mut devices, Some("aep:unrelated-kind"), "Headphones", 51);
        super::attach_battery(&mut devices, None, "Earbuds", 62);
        assert_eq!(devices[0].battery, Some(51));
        assert_eq!(devices[1].battery, Some(62));
    }

    #[test]
    #[ignore = "read-only lookup of the host's current Bluetooth battery reports"]
    fn live_headset_battery_scan() {
        unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).ok().unwrap() };
        let (paired, complete) = super::paired();
        println!("Complete paired-device scan: {complete}");
        println!("connected Bluetooth devices: {}; reporting a valid battery: {}; stable IDs: {}", paired.iter().filter(|d| d.connected).count(), paired.iter().filter(|d| d.battery.is_some()).count(), paired.iter().filter(|d| !d.id.is_empty()).count());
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
