//! Passive Windows profile/endpoint battery reports, plus an opt-in-to-this-
//! scan standard BAS fallback. See Microsoft's Bluetooth accessory guidelines:
//! Classic HFP may report a level without the device exposing a BLE BAS.
use super::{apply_batteries, battery_report_allowed, attach_battery, bt_bas, bt_identity::{self, Address, Alias, Match}, container, BatteryEvidence, Bluetooth, AEP_CONTAINER, AEP_ID, PNP_CONTAINER};
use windows::core::*;
use windows::Devices::{Bluetooth::{BluetoothDevice,BluetoothLEDevice}, Enumeration::{DeviceInformation,DeviceInformationKind}};
use windows::Foundation::IPropertyValue;

const CONNECTED: &HSTRING = h!("System.Devices.Aep.IsConnected");
const PRESENT: &HSTRING = h!("System.Devices.Present");
const AEP_ADDRESS: &HSTRING = h!("System.Devices.Aep.DeviceAddress");
// DEVPKEY_Bluetooth_DeviceAddress; also exposed on HFP profile devnodes.
const PROFILE_ADDRESS: &HSTRING = h!("System.DeviceInterface.Bluetooth.DeviceAddress");
const HFP_LEVEL: &HSTRING = h!("{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2");
const BATTERY_LIFE: &HSTRING = h!("System.Devices.BatteryLife");

fn prop(d: &DeviceInformation, key: &HSTRING) -> Option<IPropertyValue> {
    d.Properties().ok()?.Lookup(key).ok()?.cast().ok()
}
fn levels(d: &DeviceInformation) -> impl Iterator<Item=u32> {
    [HFP_LEVEL,BATTERY_LIFE].into_iter().filter_map(|k| {
        let v=prop(d,k)?;
        v.GetUInt8().map(u32::from).or_else(|_| v.GetUInt32()).ok()
    }).collect::<Vec<_>>().into_iter()
}
fn address(d: &DeviceInformation, key: &HSTRING) -> Option<Address> {
    Address::parse(&prop(d,key)?.GetString().ok()?.to_string_lossy())
}
struct Endpoint {
    alias: Alias,
    raw_id: HSTRING,
    row: Bluetooth,
    levels: Vec<u32>,
    le: bool,
}
fn enumerate(selector: Result<HSTRING>, le: bool) -> Result<(Vec<Endpoint>, bool)> {
    let props: windows_collections::IIterable<HSTRING> = vec![CONNECTED.clone(),AEP_CONTAINER.clone(),AEP_ADDRESS.clone(),HFP_LEVEL.clone(),BATTERY_LIFE.clone()].into();
    let all=DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&selector?, &props, DeviceInformationKind::AssociationEndpoint)?.join()?;
    let count=all.Size()?;
    let mut complete=count <= 512;
    let mut rows=Vec::new();
    for i in 0..count.min(512) {
        let Some(e) = (||{
            let d=all.GetAt(i).ok()?;
            let connected=prop(&d,CONNECTED)?.GetBoolean().ok()?;
            let raw_id=d.Id().ok().filter(|s| !s.is_empty())?;
            let endpoint=format!("aep:{}",raw_id.to_string_lossy().to_lowercase());
            let owner=container(&d,AEP_CONTAINER).unwrap_or_else(||endpoint.clone());
            let name=d.Name().ok()?.to_string();
            if name.is_empty(){return None;}
            Some(Endpoint{
                alias:Alias{owner:owner.clone(),endpoint,address:address(&d,AEP_ADDRESS)},
                raw_id, row:Bluetooth{id:owner,name,connected,battery:None},levels:levels(&d).collect(),le,
            })
        })() else {complete=false;continue};
        rows.push(e);
    }
    Ok((rows,complete))
}
fn guid_filter(id:&str) -> Option<String> {
    // All candidates originate from a typed GUID, never a displayed name.
    let g=id.strip_prefix("container:")?.trim_matches(['{','}']);
    if g.len()!=36 || !g.bytes().enumerate().all(|(i,b)| if [8,13,18,23].contains(&i){b==b'-'}else{b.is_ascii_hexdigit()}){return None;}
    Some(format!(r#"System.Devices.ContainerId:="{{{g}}}""#))
}
fn drivers(out:&[Bluetooth], aliases:&[Alias], complete:bool, evidence:&mut [BatteryEvidence]) {
    // Also admit HID/media/other profile siblings *of an exact paired
    // container*. Some audio nodes do not have a BTH-prefixed instance ID.
    let mut filters=vec![r#"System.Devices.DeviceInstanceId:~<"BTH""#.to_string()];
    filters.extend(out.iter().filter(|d| d.connected).filter_map(|d|guid_filter(&d.id)).take(64));
    let selector=HSTRING::from(format!("({}) AND System.Devices.Present:=System.StructuredQueryType.Boolean#True",filters.join(" OR ")));
    let props:windows_collections::IIterable<HSTRING>=vec![HFP_LEVEL.clone(),BATTERY_LIFE.clone(),PNP_CONTAINER.clone(),AEP_ID.clone(),PROFILE_ADDRESS.clone(),PRESENT.clone()].into();
    let Ok(all)=DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&selector,&props,DeviceInformationKind::Device).and_then(|op|op.join()) else{return};
    let Ok(count)=all.Size() else{return};
    if count>4096 {return;}
    for i in 0..count {
        let Ok(d)=all.GetAt(i) else{continue};
        if !prop(&d,PRESENT).and_then(|p|p.GetBoolean().ok()).unwrap_or(false){continue;}
        let reports:Vec<_>=levels(&d).collect();
        if reports.is_empty(){continue;}
        let c=container(&d,PNP_CONTAINER);
        let a=prop(&d,AEP_ID).and_then(|v|v.GetString().ok()).filter(|v|!v.is_empty()).map(|v|format!("aep:{}",v.to_string_lossy().to_lowercase()));
        let mac=address(&d,PROFILE_ADDRESS);
        match bt_identity::match_report(aliases,c.as_deref(),a.as_deref(),mac,complete) {
            Match::Exact(id) if battery_report_allowed(complete,out,Some(id))=>for n in reports {attach_battery(out,evidence,Some(id),"",n)},
            Match::Legacy if battery_report_allowed(complete,out,None) && a.is_none() && mac.is_none() &&
                d.Id().is_ok_and(|s|s.to_string_lossy().get(..3).is_some_and(|p|p.eq_ignore_ascii_case("BTH")))=>{
                    // A legacy AEP-only headset and a driver with only a PnP
                    // container have incomparable IDs. Preserve the previous
                    // longest unique-name fallback for HFP ONLY; giving the
                    // driver container to attach_battery still rejects a
                    // mismatched known container. Never guess a generic battery.
                    if let Some(v)=prop(&d,HFP_LEVEL).and_then(|p|p.GetUInt8().map(u32::from).or_else(|_|p.GetUInt32()).ok()) {
                        attach_battery(out,evidence,c.as_deref(),&d.Name().map(|n|n.to_string()).unwrap_or_default(),v);
                    }
                }
            _=>{}
        }
    }
}

// Some drivers project BatteryLife only on Windows' physical DeviceContainer,
// not onto an AEP or any single HFP child. Query just the typed GUIDs of the
// connected devices that still have no authoritative reading.
fn containers(out:&[Bluetooth], evidence:&mut [BatteryEvidence]) {
    let ids:Vec<_>=out.iter().zip(evidence.iter()).filter(|(d,e)|d.connected && e.exact.is_none())
        .filter_map(|(d,_)|guid_filter(&d.id)).take(64).collect();
    if ids.is_empty(){return;}
    let query=HSTRING::from(ids.join(" OR "));
    let props:windows_collections::IIterable<HSTRING>=vec![PNP_CONTAINER.clone(),BATTERY_LIFE.clone()].into();
    let Ok(result)=DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&query,&props,DeviceInformationKind::DeviceContainer).and_then(|op|op.join()) else{return};
    let Ok(count)=result.Size() else{return};
    if count>64{return;}
    for i in 0..count {
        let Ok(d)=result.GetAt(i) else{continue};
        let Some(id)=container(&d,PNP_CONTAINER) else{continue};
        // Never attach by name or by interpreting a GUID as a display value.
        if !out.iter().any(|d|d.connected && d.id==id){continue;}
        if let Some(n)=prop(&d,BATTERY_LIFE).and_then(|v|v.GetUInt8().map(u32::from).or_else(|_|v.GetUInt32()).ok()){
            attach_battery(out,evidence,Some(&id),"",n);
        }
    }
}

pub(super) fn paired(active_battery:bool) -> (Vec<Bluetooth>, bool, Vec<String>, Vec<String>) {
    let (mut entries,classic_ok)=enumerate(BluetoothDevice::GetDeviceSelectorFromPairingState(true),false).unwrap_or_default();
    let (le,le_ok)=enumerate(BluetoothLEDevice::GetDeviceSelectorFromPairingState(true),true).unwrap_or_default();
    entries.extend(le);
    let mut out:Vec<Bluetooth>=Vec::new();
    for e in &entries {
        if let Some(d)=out.iter_mut().find(|d|d.id==e.row.id) {d.connected |= e.row.connected;}
        else {out.push(e.row.clone());}
    }
    let complete=classic_ok && le_ok;
    let aliases:Vec<_>=entries.iter().map(|e|e.alias.clone()).collect();
    let mut evidence=vec![BatteryEvidence::default();out.len()];
    for e in entries.iter().filter(|e|e.row.connected) {
        if bt_identity::match_report(&aliases,None,Some(&e.alias.endpoint),e.alias.address,complete) != Match::Exact(&e.row.id){continue;}
        for &v in &e.levels{attach_battery(&out,&mut evidence,Some(&e.row.id),"",v);}
    }
    if out.iter().any(|d| d.connected) {drivers(&out,&aliases,complete,&mut evidence);containers(&out,&mut evidence);}
    let mut os_cached=Vec::new();
    if active_battery {
        // Fairness: a stalled first device must not starve every subsequent
        // device on every refresh. Ordinary WLAN inventory never starts GATT.
        use std::sync::atomic::{AtomicUsize,Ordering};
        static NEXT:AtomicUsize=AtomicUsize::new(0);
        let eligible:Vec<_>=entries.iter().filter(|e|e.le && e.row.connected && e.row.id.starts_with("container:") &&
            entries.iter().filter(|o|o.le && o.row.id==e.row.id).count()==1 &&
            out.iter().position(|d|d.id==e.row.id).is_some_and(|i|evidence[i].exact.is_none()) &&
            bt_identity::match_report(&aliases,None,Some(&e.alias.endpoint),e.alias.address,complete)==Match::Exact(&e.row.id)).collect();
        if !eligible.is_empty() {
            let start=NEXT.fetch_add(1,Ordering::Relaxed)%eligible.len();
            let requests=(0..eligible.len().min(8)).map(|k|eligible[(start+k)%eligible.len()]).map(|e|(e.row.id.clone(),e.raw_id.clone())).collect();
            for (id,n) in bt_bas::cached(requests){
                attach_battery(&out,&mut evidence,Some(&id),"",u32::from(n));
                os_cached.push(id);
            }
        }
    }
    let weak=out.iter().zip(&evidence).filter(|(d,e)| d.connected && !e.exact_seen && e.legacy.is_some()).map(|(d,_)|d.id.clone()).collect();
    apply_batteries(&mut out,&evidence);
    out.sort_by_key(|d|(!d.connected,d.name.to_lowercase(),d.id.clone()));
    (out,complete,weak,os_cached)
}
