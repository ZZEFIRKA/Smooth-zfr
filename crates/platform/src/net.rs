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
#[path = "net_wifi.rs"]
mod wifi;
#[path = "net_wifi_scan.rs"]
mod scan_model;
use scan_model::{AdapterLease,Freshness,ScanGate};
use wifi::{Flow, Poll, Wlan};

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
/// Scan state distinguishes an actual completed scan from Windows' cache,
/// failed access, and an intentionally in-progress asynchronous request.
#[derive(Clone,Copy,Debug,PartialEq,Eq,Default)]
pub enum WifiScan {#[default] Idle,Scanning,Fresh,Cached,Failed}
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
    pub wifi_scan: WifiScan,
    pub wifi_adapter: Option<u64>,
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
#[derive(Clone)]
pub enum Cmd {
    Refresh,
    /// Look around for networks and devices.
    Scan,
    /// Refresh paired Bluetooth devices and battery without scanning Wi-Fi.
    BluetoothDevices,
    WifiPower(bool),
    BluetoothPower(bool),
    /// The in-process ticket of the adapter which produced the rendered row.
    Connect(u64, String, Option<String>),
    /// Check the exact current connection generation; stale timers do nothing.
    Check(u64, u8),
    Disconnect(u64,String),
    #[doc(hidden)]
    ScanFinished(u64,WifiScanResult),
}
/// Internal worker result, with network labels kept out of Cmd's Debug.
#[doc(hidden)]
#[derive(Clone)]
pub struct WifiScanResult(Option<std::result::Result<(GUID,Vec<Wifi>,Freshness),u32>>);

/// Erase an owned draft when a rendered adapter lease is no longer valid.
pub fn discard_wifi_password(password:Option<String>){wifi::discard_password(password);}

// Passwords and network names are private; do not format credentials into Debug.
impl std::fmt::Debug for Cmd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refresh => f.write_str("Refresh"),
            Self::Scan => f.write_str("Scan"),
            Self::BluetoothDevices => f.write_str("BluetoothDevices"),
            Self::WifiPower(on) => f.debug_tuple("WifiPower").field(on).finish(),
            Self::BluetoothPower(on) => f.debug_tuple("BluetoothPower").field(on).finish(),
            Self::Connect(_, _, pw) => f.debug_struct("Connect").field("has_password", &pw.is_some()).finish_non_exhaustive(),
            Self::Check(g, left) => f.debug_tuple("Check").field(g).field(left).finish(),
            Self::Disconnect(..) => f.write_str("Disconnect"),
            Self::ScanFinished(g,_)=>f.debug_tuple("ScanFinished").field(g).finish(),
        }
    }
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
    // Saved profile names may differ from the actual broadcast SSID, including
    // deliberately separate profiles created to preserve an older saved one.
    n.name = (if n.wireless { p.WlanConnectionProfileDetails().and_then(|d| d.GetConnectedSsid()).ok().filter(|s| !s.is_empty()) } else { None })
        .or_else(|| p.ProfileName().ok())
        .map(|s| s.to_string())
        .unwrap_or_default();
    n.bars = p.GetSignalBars().and_then(|b| b.Value()).unwrap_or(4).min(4);
}

// One snapshot is authoritative only after a successful adapter/list lookup.
// An unavailable adapter or denied/failed scan cannot leave old selectable rows.
fn update_wifi_list(net: &mut Net, lease:&mut AdapterLease<GUID>, result:WifiScanResult) {
    let previous=lease.adapter();
    net.networks.clear();net.blocked=false;
    match result.0 {
        Some(Ok((id,rows,freshness)))=>{
            net.wifi_adapter=lease.update(Some(id));
            if net.wifi_adapter.is_some(){net.networks=rows;net.wifi_scan=match freshness {Freshness::Fresh=>WifiScan::Fresh,Freshness::Cached=>WifiScan::Cached};}
            else {net.wifi_scan=WifiScan::Failed;}
        }
        Some(Err(code))=>{
            net.wifi_adapter=lease.update(None);net.blocked=code==ERROR_ACCESS_DENIED.0;net.wifi_scan=WifiScan::Failed;
        }
        None=>{net.wifi_adapter=lease.update(None);net.wifi_scan=WifiScan::Idle;}
    }
    if previous!=lease.adapter(){net.failed=None;}
}
fn scan_async(tx:&Sender<Cmd>,generation:u64,preferred:Option<GUID>){
    let send=tx.clone();
    // This worker owns its native WLAN session. The network/control worker
    // remains responsive to radio power and connection actions during wait.
    if std::thread::Builder::new().name("wifi scan".into()).spawn(move||{
        let result=WifiScanResult(wifi::scan_snapshot(preferred));
        let _=send.send(Cmd::ScanFinished(generation,result));
    }).is_err(){let _=tx.send(Cmd::ScanFinished(generation,WifiScanResult(Some(Err(ERROR_GEN_FAILURE.0)))));}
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
        let mut attempts = Flow::default();
        let mut adapter=AdapterLease::<GUID>::default();
        let mut scans=ScanGate::default();
        let mut last = None;
        let mut cmd = Cmd::Refresh;
        loop {
            let mut scan = matches!(cmd, Cmd::Scan);
            let mut scan_result=None;
            let bt_scan = scan || matches!(cmd, Cmd::BluetoothDevices | Cmd::BluetoothPower(_));
            match cmd {
                Cmd::WifiPower(on) => {
                    attempts.cancel();scans.cancel();
                    net.failed = None;
                    // Power changes revoke the rendered adapter lease even if
                    // the same adapter becomes visible again shortly after.
                    update_wifi_list(&mut net,&mut adapter,WifiScanResult(None));
                    power(RadioKind::WiFi, on);
                    if on {
                        later(&own, 500, Cmd::Scan);
                    }
                }
                Cmd::BluetoothPower(on) => power(RadioKind::Bluetooth, on),
                Cmd::Connect(ticket,ssid,pw) => {
                    if let Some(id)=adapter.verify(ticket){
                        net.failed=None;scans.cancel();
                        // The ticket came from the rendered row/password
                        // dialog. Never reinterpret it on a newer adapter.
                        let w=Wlan::open(Some(id));
                        if w.is_none(){update_wifi_list(&mut net,&mut adapter,WifiScanResult(None));}
                        if let Some(generation)=attempts.begin(w.as_ref(),&ssid,pw){later(&own,1500,Cmd::Check(generation,10));}
                        else if adapter.verify(ticket).is_some(){net.failed=Some(ssid);}
                        later(&own,2500,Cmd::Scan);
                    }else{wifi::discard_password(pw);}
                }
                Cmd::Check(generation, left) => {
                    let w = attempts.interface(generation).and_then(|id| Wlan::open(Some(id)));
                    match attempts.poll(generation, left == 0, w.as_ref()) {
                        Poll::Stale => {}
                        Poll::Waiting => later(&own, 1500, Cmd::Check(generation, left.saturating_sub(1))),
                        Poll::Connected => {
                            scans.cancel();net.failed = None;
                            later(&own, 0, Cmd::Scan);
                        }
                        Poll::Failed(ssid) => {
                            scans.cancel();net.failed = Some(ssid);
                            later(&own, 0, Cmd::Scan);
                        }
                    }
                }
                Cmd::Disconnect(ticket,ssid) => {
                    if let Some(id)=adapter.verify(ticket){
                        if let Some(w)=Wlan::open(Some(id)){
                            if w.disconnect(&ssid){attempts.cancel();scans.cancel();net.failed=None;}
                        }else{scans.cancel();update_wifi_list(&mut net,&mut adapter,WifiScanResult(None));}
                        later(&own,500,Cmd::Scan);
                    }
                }
                Cmd::ScanFinished(g,result)=>scan_result=Some((g,result)),
                _ => {}
            }
            status(&mut net);
            let on = |k| radio(k).map(|r| r.State().is_ok_and(|s| s == RadioState::On));
            (net.wifi, net.bluetooth) = (on(RadioKind::WiFi), on(RadioKind::Bluetooth));
            if net.wifi != Some(true) {
                attempts.cancel();scans.cancel();
                update_wifi_list(&mut net,&mut adapter,WifiScanResult(None));net.failed=None;
            }
            if let Some((generation,result))=scan_result {
                if let Some(done)=scans.finish(generation){
                    if net.wifi==Some(true) && done.accept {
                        // After the callback/timeout wait, confirm the result's
                        // exact adapter still exists. Never publish it under a
                        // different interface ticket after removal or radio off.
                        let result=match result.0 {
                            Some(Ok((id,rows,freshness))) if Wlan::open(Some(id)).is_some() => WifiScanResult(Some(Ok((id,rows,freshness)))),
                            Some(Ok(_)) => WifiScanResult(None),
                            other=>WifiScanResult(other),
                        };
                        let unavailable=result.0.is_none();
                        update_wifi_list(&mut net,&mut adapter,result);
                        if unavailable {net.wifi_scan=WifiScan::Failed;}
                    }
                    scan|=done.again;
                }
            }
            if net.wifi==Some(true) && scan {
                if let Some(generation)=scans.request(){
                    // Cached rows remain visible while refreshing the SAME
                    // adapter. Control actions retain its exact ticket.
                    net.blocked=false;
                    scan_async(&own,generation,adapter.adapter());
                }
            }
            if scans.scanning(){net.wifi_scan=WifiScan::Scanning;}
            else if net.wifi_scan==WifiScan::Scanning{
                net.wifi_scan=if net.networks.is_empty(){WifiScan::Idle}else{WifiScan::Cached};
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
    fn stale_wifi_rows_and_interface_clear_on_denied_error_or_missing_radio() {
        let mut net = super::Net::default();
        let mut lease=super::AdapterLease::default();
        let id = windows::core::GUID::from_u128(1);
        let fixture = || vec![super::Wifi { ssid: "fixture".into(), ..Default::default() }];
        for failure in [Some(Err(windows::Win32::Foundation::ERROR_ACCESS_DENIED.0)), Some(Err(windows::Win32::Foundation::ERROR_INVALID_DATA.0)), None] {
            super::update_wifi_list(&mut net,&mut lease,super::WifiScanResult(Some(Ok((id,fixture(),super::Freshness::Fresh)))));
            assert_eq!(net.networks.len(),1);assert_eq!(lease.adapter(),Some(id));assert!(!net.blocked);
            let ticket=net.wifi_adapter.unwrap();assert_eq!(lease.verify(ticket),Some(id));
            let blocked=matches!(failure,Some(Err(code)) if code==windows::Win32::Foundation::ERROR_ACCESS_DENIED.0);
            super::update_wifi_list(&mut net,&mut lease,super::WifiScanResult(failure));
            assert!(net.networks.is_empty());assert!(lease.adapter().is_none());assert!(lease.verify(ticket).is_none());assert!(net.wifi_adapter.is_none());assert_eq!(net.blocked,blocked);
        }
    }
    #[test]
    fn cached_wifi_snapshot_is_distinct_and_never_retargets_old_lease() {
        use super::{AdapterLease,Freshness,Net,Wifi,WifiScan,WifiScanResult,update_wifi_list};
        let mut net=Net::default();let mut lease=AdapterLease::default();let a=windows::core::GUID::from_u128(1);let b=windows::core::GUID::from_u128(2);
        let rows=||vec![Wifi{ssid:"synthetic".into(),..Default::default()}];
        update_wifi_list(&mut net,&mut lease,WifiScanResult(Some(Ok((a,rows(),Freshness::Cached)))));
        let first=net.wifi_adapter.unwrap();assert_eq!(net.wifi_scan,WifiScan::Cached);
        update_wifi_list(&mut net,&mut lease,WifiScanResult(Some(Ok((a,rows(),Freshness::Fresh)))));
        assert_eq!(net.wifi_adapter,Some(first));assert_eq!(net.wifi_scan,WifiScan::Fresh);
        update_wifi_list(&mut net,&mut lease,WifiScanResult(Some(Ok((b,rows(),Freshness::Fresh)))));
        assert_eq!(lease.verify(first),None);assert_ne!(net.wifi_adapter,Some(first));
    }
    #[test]
    fn wifi_connection_debug_does_not_leak_password_or_network() {
        let cmd = super::Cmd::Connect(1,"fixture-private-network".into(), Some("fixture-private-password".into()));
        let debug = format!("{cmd:?}");
        assert!(!debug.contains("fixture-private"));
        assert!(debug.contains("has_password"));
        let disconnect=super::Cmd::Disconnect(2,"fixture-private-network".into());
        let scan=super::Cmd::ScanFinished(42,super::WifiScanResult(Some(Ok((windows::core::GUID::from_u128(3),vec![super::Wifi{ssid:"fixture-private-network".into(),..Default::default()}],super::Freshness::Fresh)))));
        assert!(!format!("{disconnect:?}{scan:?}").contains("fixture-private"));
    }
}
