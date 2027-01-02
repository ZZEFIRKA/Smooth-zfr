//! Passive Windows profile/endpoint battery reports, plus an opt-in-to-this-
//! scan standard BAS fallback. See Microsoft's Bluetooth accessory guidelines:
//! Classic HFP may report a level without the device exposing a BLE BAS.
use super::{apply_batteries, battery_report_allowed, attach_battery, bt_bas, bt_identity::{self, Address, AddressClaim, Alias, Match}, container, BatteryEvidence, Bluetooth, AEP_CONTAINER, AEP_ID, PNP_CONTAINER};
use std::{collections::BTreeMap, sync::{atomic::{AtomicBool,AtomicUsize,Ordering},mpsc}, time::{Duration,Instant}};
use windows::core::*;
use windows::Devices::{Bluetooth::{BluetoothDevice,BluetoothLEDevice}, Enumeration::{DeviceInformation,DeviceInformationKind}};
use windows::Foundation::IPropertyValue;

const CONNECTED: &HSTRING = h!("System.Devices.Aep.IsConnected");
const PRESENT: &HSTRING = h!("System.Devices.Present");
const AEP_ADDRESS: &HSTRING = h!("System.Devices.Aep.DeviceAddress");
// PKEY_DeviceInterface_Bluetooth_DeviceAddress; some drivers surface it on a profile devnode too.
const PROFILE_ADDRESS: &HSTRING = h!("System.DeviceInterface.Bluetooth.DeviceAddress");
const HFP_LEVEL: &HSTRING = h!("{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2");
const BATTERY_LIFE: &HSTRING = h!("System.Devices.BatteryLife");
const BATTERY_PLUS_CHARGING: &HSTRING = h!("System.Devices.BatteryPlusCharging");
const INSTANCE: &HSTRING = h!("System.Devices.DeviceInstanceId");
const ENABLED: &HSTRING = h!("System.Devices.InterfaceEnabled");
const AEP_CONTAINER_ID: &HSTRING = h!("System.Devices.AepContainer.ContainerId");
const AEP_CONTAINER_PAIRED: &HSTRING = h!("System.Devices.AepContainer.IsPaired");

fn prop(d: &DeviceInformation, key: &HSTRING) -> Option<IPropertyValue> {
    d.Properties().ok()?.Lookup(key).ok()?.cast().ok()
}
fn level(d: &DeviceInformation, key: &HSTRING) -> Option<u32> {
    let v=prop(d,key)?;
    v.GetUInt8().map(u32::from).or_else(|_| v.GetUInt32()).ok()
}
fn levels(d: &DeviceInformation) -> impl Iterator<Item=u32> + '_ {
    [HFP_LEVEL,BATTERY_LIFE].into_iter().filter_map(move |k|level(d,k))
}
// Microsoft's byte property also encodes charging (101..=200) and unknown
// (201+). Only the directly represented percentage is supported here.
// https://learn.microsoft.com/windows/win32/properties/props-system-devices-batterypluscharging
fn combined_percent(value:u8)->Option<u8> { (value<=100).then_some(value) }
fn combined_level(d:&DeviceInformation)->Option<u8> {
    prop(d,BATTERY_PLUS_CHARGING)?.GetUInt8().ok()
}

#[derive(Clone, Copy, Default)]
struct Combined {
    value: Option<u8>,
    conflict: bool,
}
fn record_combined(out:&[Bluetooth], rows:&mut [Combined], id:&str, value:Option<u8>) {
    let Some(value)=value.and_then(combined_percent) else{return;};
    let mut same=out.iter().enumerate().filter(|(_,d)| d.id==id);
    let Some((i,d))=same.next() else{return;};
    if !d.connected || same.next().is_some(){return;}
    let Some(row)=rows.get_mut(i) else{return;};
    row.conflict|=row.value.is_some_and(|old|old!=value);
    row.value=Some(value);
}
fn apply_combined(out:&[Bluetooth], direct:&mut [BatteryEvidence], rows:&[Combined], os_cached:&mut Vec<String>) {
    for ((d,e),candidate) in out.iter().zip(direct).zip(rows) {
        // Preserve the established direct level and standard BAS paths, and
        // never turn shell metadata of unknown age into a fresh measurement.
        if !d.connected||e.exact.is_some()||candidate.conflict{continue;}
        if let Some(value)=candidate.value {
            e.observe(true,u32::from(value));
            os_cached.push(d.id.clone());
        }
    }
}

fn address(d: &DeviceInformation, key: &HSTRING) -> Option<Address> {
    Address::parse(&prop(d,key)?.GetString().ok()?.to_string_lossy())
}
struct Endpoint {
    alias: Alias,
    raw_id: HSTRING,
    row: Bluetooth,
    levels: Vec<u32>,
    combined: Option<u8>,
    le: bool,
}
fn enumerate(selector: Result<HSTRING>, le: bool) -> Result<(Vec<Endpoint>, bool)> {
    let props: windows_collections::IIterable<HSTRING> = vec![CONNECTED.clone(),AEP_CONTAINER.clone(),AEP_ADDRESS.clone(),HFP_LEVEL.clone(),BATTERY_LIFE.clone(),BATTERY_PLUS_CHARGING.clone()].into();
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
                raw_id, row:Bluetooth{id:owner,name,connected,battery:None},levels:levels(&d).collect(),combined:combined_level(&d),le,
            })
        })() else {complete=false;continue};
        rows.push(e);
    }
    Ok((rows,complete))
}
fn container_guid(id:&str) -> Option<&str> {
    let g=id.strip_prefix("container:")?.trim_matches(['{','}']);
    (g.len()==36 && g.bytes().enumerate().all(|(i,b)| if [8,13,18,23].contains(&i){b==b'-'}else{b.is_ascii_hexdigit()})).then_some(g)
}
fn guid_filter(id:&str) -> Option<String> {
    let g=container_guid(id)?;
    Some(format!(r#"System.Devices.ContainerId:="{{{g}}}""#))
}
// Unsupported Windows providers may stall. Reuse a single optional
// metadata-worker slot; its late result is never handed to another scan.
fn metadata_read<R:Default+Send+'static>(read:impl FnOnce(Instant)->R+Send+'static)->R {
    static BUSY:AtomicBool=AtomicBool::new(false);
    struct Slot;
    impl Drop for Slot {fn drop(&mut self){BUSY.store(false,Ordering::Release);}}
    if BUSY.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).is_err(){return R::default();}
    let slot=Slot;
    let (send,recv)=mpsc::sync_channel(1);
    let deadline=Instant::now()+Duration::from_millis(200);
    let _=std::thread::Builder::new().name("BT battery metadata".into()).spawn(move||{
        let _slot=slot;
        use windows::Win32::System::Com::{CoInitializeEx,CoUninitialize,COINIT_MULTITHREADED};
        if unsafe{CoInitializeEx(None,COINIT_MULTITHREADED)}.is_err(){return;}
        let result=read(deadline);
        unsafe{CoUninitialize()};
        if Instant::now()<deadline{let _=send.send(result);}
    });
    recv.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap_or_default()
}
fn profile_addresses(ids:Vec<String>,deadline:Instant)->BTreeMap<String,AddressClaim> {
    // DeviceInterface.DeviceAddress and DeviceInstanceId refer to the exact
    // parent profile, not to an arbitrary interface with the same name.
    let mut ids:BTreeMap<_,_>=ids.into_iter().map(|id|(id,AddressClaim::Missing)).collect();
    if ids.is_empty() || Instant::now()>=deadline{return ids;}
    let query=ids.keys().map(|id|format!(r#"System.Devices.DeviceInstanceId:="{id}""#)).collect::<Vec<_>>().join(" OR ");
    let query=HSTRING::from(format!("({query}) AND System.Devices.InterfaceEnabled:=System.StructuredQueryType.Boolean#True"));
    let props:windows_collections::IIterable<HSTRING>=vec![INSTANCE.clone(),PROFILE_ADDRESS.clone(),ENABLED.clone()].into();
    let Ok(result)=DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&query,&props,DeviceInformationKind::DeviceInterface).and_then(|op|op.join()) else{return ids};
    let Ok(count)=result.Size() else{return ids};
    if count>256 || Instant::now()>=deadline{return ids;}
    // An unreadable second row is not evidence that the first is unique.
    let Ok(rows)=(0..count).map(|i|result.GetAt(i)).collect::<Result<Vec<_>>>() else{return ids};
    for d in rows {
        if prop(&d,ENABLED).and_then(|p|p.GetBoolean().ok())!=Some(true){continue;}
        let Some(id)=prop(&d,INSTANCE).and_then(|p|p.GetString().ok()).and_then(|x|bt_identity::profile_instance(&x.to_string_lossy())) else{continue};
        if let (Some(claim),Some(mac))=(ids.get_mut(&id),address(&d,PROFILE_ADDRESS)){claim.observe(mac);}
    }
    ids
}
fn drivers(out:&[Bluetooth], aliases:&[Alias], complete:bool, active_battery:bool, evidence:&mut [BatteryEvidence], combined:&mut [Combined]) {
    // Also admit HID/media/other profile siblings *of an exact paired
    // container*. Some audio nodes do not have a BTH-prefixed instance ID.
    let mut filters=vec![r#"System.Devices.DeviceInstanceId:~<"BTH""#.to_string()];
    filters.extend(out.iter().filter(|d| d.connected).filter_map(|d|guid_filter(&d.id)).take(64));
    let selector=HSTRING::from(format!("({}) AND System.Devices.Present:=System.StructuredQueryType.Boolean#True",filters.join(" OR ")));
    let props:windows_collections::IIterable<HSTRING>=vec![HFP_LEVEL.clone(),BATTERY_LIFE.clone(),BATTERY_PLUS_CHARGING.clone(),PNP_CONTAINER.clone(),AEP_ID.clone(),PROFILE_ADDRESS.clone(),PRESENT.clone()].into();
    let Ok(all)=DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&selector,&props,DeviceInformationKind::Device).and_then(|op|op.join()) else{return};
    let Ok(count)=all.Size() else{return};
    if count>4096 {return;}
    let mut unresolved=Vec::new();
    for i in 0..count {
        let Ok(d)=all.GetAt(i) else{continue};
        if prop(&d,PRESENT).and_then(|p|p.GetBoolean().ok())!=Some(true){continue;}
        let reports:Vec<_>=levels(&d).collect();
        let fallback=combined_level(&d);
        if reports.is_empty()&&fallback.is_none(){continue;}
        let c=container(&d,PNP_CONTAINER);
        let a=prop(&d,AEP_ID).and_then(|v|v.GetString().ok()).filter(|v|!v.is_empty()).map(|v|format!("aep:{}",v.to_string_lossy().to_lowercase()));
        let mac=address(&d,PROFILE_ADDRESS);
        match bt_identity::match_report(aliases,c.as_deref(),a.as_deref(),mac,complete) {
            Match::Exact(id) if battery_report_allowed(complete,out,Some(id))=>{
                for n in reports {attach_battery(out,evidence,Some(id),"",n)}
                record_combined(out,combined,id,fallback);
            },
            Match::Legacy if a.is_none() && mac.is_none()=>{
                let Some(hfp)=level(&d,HFP_LEVEL) else{continue};
                let id=d.Id().ok().map(|s|s.to_string_lossy()).unwrap_or_default();
                if !id.get(..3).is_some_and(|p|p.eq_ignore_ascii_case("BTH")){continue;}
                let name=d.Name().map(|n|n.to_string()).unwrap_or_default();
                unresolved.push((bt_identity::profile_instance(&id),c,hfp,name,fallback));
            }
            _=>{}
        }
    }
    // Never open an interface or start GATT. This is a bounded read of
    // enabled interface metadata only, on a dedicated battery refresh.
    let ids:Vec<_>=unresolved.iter().filter_map(|(id,_,_,_,_)|id.clone()).take(32).collect();
    let interfaces=if active_battery && complete && !ids.is_empty() {
        metadata_read(move|deadline|profile_addresses(ids,deadline))
    }else{BTreeMap::new()};
    for (instance,container,hfp,name,fallback) in unresolved {
        match instance.as_ref().and_then(|id|interfaces.get(id)).copied().unwrap_or_default() {
            AddressClaim::Known(mac)=>{
                if let Match::Exact(id)=bt_identity::match_report(aliases,container.as_deref(),None,Some(mac),complete) {
                    if battery_report_allowed(complete,out,Some(id)){
                        attach_battery(out,evidence,Some(id),"",hfp);
                        record_combined(out,combined,id,fallback);
                    }
                }
            }
            AddressClaim::Conflict=>{}
            AddressClaim::Missing if battery_report_allowed(complete,out,None)=>{
                // Keep old display-only HFP name fallback for incomparable
                // identities with no contradictory exact Windows metadata.
                attach_battery(out,evidence,container.as_deref(),&name,hfp);
            }
            AddressClaim::Missing=>{}
        }
    }
}

// Some drivers project BatteryLife only on Windows' physical DeviceContainer,
// not onto an AEP or any single HFP child. Query just the typed GUIDs of the
// connected devices that still have no authoritative reading.
fn containers(out:&[Bluetooth], evidence:&mut [BatteryEvidence], combined:&mut [Combined]) {
    let ids:Vec<_>=out.iter().zip(evidence.iter()).filter(|(d,e)|d.connected && e.exact.is_none())
        .filter_map(|(d,_)|guid_filter(&d.id)).take(64).collect();
    if ids.is_empty(){return;}
    let query=HSTRING::from(ids.join(" OR "));
    let props:windows_collections::IIterable<HSTRING>=vec![PNP_CONTAINER.clone(),BATTERY_LIFE.clone(),BATTERY_PLUS_CHARGING.clone()].into();
    let Ok(result)=DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&query,&props,DeviceInformationKind::DeviceContainer).and_then(|op|op.join()) else{return};
    let Ok(count)=result.Size() else{return};
    if count>64{return;}
    for i in 0..count {
        let Ok(d)=result.GetAt(i) else{continue};
        let Some(id)=container(&d,PNP_CONTAINER) else{continue};
        // Never attach by name or by interpreting a GUID as a display value.
        if !out.iter().any(|d|d.connected && d.id==id){continue;}
        if let Some(n)=level(&d,BATTERY_LIFE) {
            attach_battery(out,evidence,Some(&id),"",n);
        }
        record_combined(out,combined,&id,combined_level(&d));
    }
}

// A PnP DeviceContainer property is not the self id of an AEP container.
// Query the documented AEP kind/id and insist on the current paired GUID.
fn aep_containers(out:&[Bluetooth], evidence:&mut [BatteryEvidence], combined:&mut [Combined]) {
    static NEXT:AtomicUsize=AtomicUsize::new(0);
    let ids:Vec<_>=out.iter().zip(evidence.iter()).filter(|(d,e)|d.connected && e.exact.is_none())
        .filter_map(|(d,_)|container_guid(&d.id).map(|id|(d.id.clone(),id.into()))).collect();
    if ids.is_empty(){return;}
    let start=NEXT.fetch_add(1,Ordering::Relaxed)%ids.len();
    let ids=(0..ids.len().min(8)).map(|offset|ids[(start+offset)%ids.len()].clone()).collect();
    for (id,n,fallback) in metadata_read(move|deadline|aep_levels(ids,deadline)) {
        if let Some(n)=n {attach_battery(out,evidence,Some(&id),"",n);}
        record_combined(out,combined,&id,fallback);
    }
}
fn aep_levels(ids:Vec<(String,String)>,deadline:Instant)->Vec<(String,Option<u32>,Option<u8>)> {
    let props:windows_collections::IIterable<HSTRING>=vec![AEP_CONTAINER_ID.clone(),AEP_CONTAINER_PAIRED.clone(),BATTERY_LIFE.clone(),BATTERY_PLUS_CHARGING.clone()].into();
    let mut result=Vec::new();
    for (owner,guid) in ids {
        if Instant::now()>=deadline{break;}
        let query=HSTRING::from(format!("{{{guid}}}"));
        // A per-id metadata lookup, not a network enumeration or BLE open.
        let Ok(d)=DeviceInformation::CreateFromIdAsyncWithKindAndAdditionalProperties(&query,&props,DeviceInformationKind::AssociationEndpointContainer).and_then(|op|op.join()) else{continue};
        if prop(&d,AEP_CONTAINER_PAIRED).and_then(|p|p.GetBoolean().ok())!=Some(true)
            || container(&d,AEP_CONTAINER_ID).as_deref()!=Some(owner.as_str()){continue;}
        let Some(raw)=d.Id().ok().map(|s|s.to_string_lossy()) else{continue};
        if !guid.eq_ignore_ascii_case(raw.trim_matches(['{','}'])){continue;}
        let (n,fallback)=(level(&d,BATTERY_LIFE),combined_level(&d));
        if n.is_some()||fallback.is_some(){result.push((owner,n,fallback));}
    }
    result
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
    let mut combined=vec![Combined::default();out.len()];
    for e in entries.iter().filter(|e|e.row.connected) {
        if bt_identity::match_report(&aliases,None,Some(&e.alias.endpoint),e.alias.address,complete) != Match::Exact(&e.row.id){continue;}
        for &v in &e.levels{attach_battery(&out,&mut evidence,Some(&e.row.id),"",v);}
        record_combined(&out,&mut combined,&e.row.id,e.combined);
    }
    if out.iter().any(|d| d.connected) {
        drivers(&out,&aliases,complete,active_battery,&mut evidence,&mut combined);
        containers(&out,&mut evidence,&mut combined);
        if active_battery && complete {aep_containers(&out,&mut evidence,&mut combined);}
    }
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
    apply_combined(&out,&mut evidence,&combined,&mut os_cached);
    let weak=out.iter().zip(&evidence).filter(|(d,e)| d.connected && !e.exact_seen && e.legacy.is_some()).map(|(d,_)|d.id.clone()).collect();
    apply_batteries(&mut out,&evidence);
    out.sort_by_key(|d|(!d.connected,d.name.to_lowercase(),d.id.clone()));
    (out,complete,weak,os_cached)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn combined_windows_battery_accepts_only_direct_percentage_band() {
        for value in 0..=u8::MAX {
            assert_eq!(combined_percent(value), (value<=100).then_some(value));
        }
    }

    #[test]
    fn combined_windows_battery_is_exact_cached_fallback_only() {
        let row=|id:&str,connected|Bluetooth{id:id.into(),name:"Same name".into(),connected,battery:None};
        let mut out=[row("aep:primary",true),row("aep:fallback",true),row("aep:off",false),
            row("aep:duplicate",true),row("aep:duplicate",false),row("container:conflict",true)];
        let mut resolved=[BatteryEvidence::default();6];
        let mut fallback=[Combined::default();6];
        // Strong existing provider wins even if a projection reports less.
        resolved[0].observe(true,89);
        resolved[1].observe(true,101); // existing authoritative unknown
        for (id,value) in [("aep:primary",0),("aep:fallback",73),("aep:fallback",73),("aep:off",44),
            ("aep:duplicate",41),("aep:absent",44),("aep:fallback",101),("aep:fallback",201),
            ("container:conflict",10),("container:conflict",11)] {
            record_combined(&out,&mut fallback,id,Some(value));
        }
        let mut cached=vec!["aep:existing".into()];
        apply_combined(&out,&mut resolved,&fallback,&mut cached);
        apply_batteries(&mut out,&resolved);
        assert_eq!(out.map(|d|d.battery),[Some(89),Some(73),None,None,None,None]);
        assert_eq!(cached,["aep:existing","aep:fallback"]);
        assert!(resolved[1].exact_seen);
    }
}
