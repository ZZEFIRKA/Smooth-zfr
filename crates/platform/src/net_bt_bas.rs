//! Read a single OS-cached SIG Battery Level from an already-installed BAS
//! service interface. No pairing, scan, RFCOMM, mic, notification subscription,
//! MaintainConnection, UI-thread FromIdAsync, driver install or GATT writes.
//! See Windows BluetoothGATTGetCharacteristicValue (FORCE_READ_FROM_CACHE).
use super::{container, AEP_CONTAINER, PNP_CONTAINER};
use std::sync::{atomic::{AtomicBool, Ordering}, mpsc};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Devices::Enumeration::*;
use windows::Foundation::IPropertyValue;
use windows::Win32::Devices::Bluetooth::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;

const CLASS: &HSTRING = h!("System.Devices.InterfaceClassGuid");
const SERVICE: &HSTRING = h!("System.DeviceInterface.Bluetooth.ServiceGuid");
const INSTANCE: &HSTRING = h!("System.Devices.DeviceInstanceId");
const GATT:GUID = GUID::from_u128(0x6e3bb679_4372_40c8_9eaa_4509df260cd8);
const PAIRED: &HSTRING = h!("System.Devices.Aep.IsPaired");
const CONNECTED: &HSTRING = h!("System.Devices.Aep.IsConnected");
const BAS:GUID = GUID::from_u128(0x0000180f_0000_1000_8000_00805f9b34fb);
const LEVEL:GUID = GUID::from_u128(0x00002a19_0000_1000_8000_00805f9b34fb);
static BUSY:AtomicBool=AtomicBool::new(false);
struct Worker;
impl Drop for Worker {fn drop(&mut self){BUSY.store(false,Ordering::Release);}}
struct File(HANDLE);
impl Drop for File {fn drop(&mut self){unsafe{let _=CloseHandle(self.0);}}}
fn prop(d:&DeviceInformation,k:&HSTRING)->Option<IPropertyValue>{ d.Properties().ok()?.Lookup(k).ok()?.cast().ok() }
fn live(id:&HSTRING,owner:&str)->bool{
    let props:windows_collections::IIterable<HSTRING>=vec![CONNECTED.clone(),PAIRED.clone(),AEP_CONTAINER.clone()].into();
    let Ok(d)=DeviceInformation::CreateFromIdAsyncWithKindAndAdditionalProperties(id,&props,DeviceInformationKind::AssociationEndpoint).and_then(|op|op.join()) else{return false};
    d.Id().is_ok_and(|s|s==*id) && container(&d,AEP_CONTAINER).as_deref()==Some(owner) &&
        [PAIRED,CONNECTED].iter().all(|k|prop(&d,k).and_then(|p|p.GetBoolean().ok())==Some(true))
}
fn bas_class(class:GUID,service:Option<GUID>)->bool {
    (class==BAS && service.is_none_or(|s|s==BAS)) || (class==GATT && service==Some(BAS))
}
fn service_path(d:&DeviceInformation,owner:&str)->Option<(String,HSTRING,GUID)>{
    if container(d,PNP_CONTAINER).as_deref()!=Some(owner) || !d.IsEnabled().ok()? {return None;}
    let class=prop(d,CLASS)?.GetGuid().ok()?;
    let service=prop(d,SERVICE).and_then(|v|v.GetGuid().ok());
    if !bas_class(class,service){return None;}
    let path=d.Id().ok()?;
    let s=path.to_string_lossy().to_ascii_lowercase();
    let node=prop(d,INSTANCE)?.GetString().ok()?.to_string_lossy().to_ascii_lowercase();
    let suffix=if class==BAS{"#{0000180f-0000-1000-8000-00805f9b34fb}"}else{"#{6e3bb679-4372-40c8-9eaa-4509df260cd8}"};
    // The returned path is OS metadata, not assembled from a name/address.
    (node.starts_with(r"bthledevice\") && node.len()<=1024 &&
     s.len()<4096 && s.starts_with(r"\\?\bthledevice#") && !s.bytes().any(|b|b<32) &&
     s.ends_with(suffix)).then_some((node,path,class))
}
fn read(d:&DeviceInformation,id:&HSTRING,owner:&str,deadline:Instant)->Option<u8>{
    let (_,s,_)=service_path(d,owner)?;
    if Instant::now()>=deadline || !live(id,owner) || Instant::now()>=deadline{return None;}
    // OS-enumerated device-interface path, exact BAS class + physical
    // container. Open shared read-only; never take exclusive ownership.
    let f=File(unsafe{CreateFileW(PCWSTR(s.as_ptr()),GENERIC_READ.0,FILE_SHARE_READ|FILE_SHARE_WRITE,None,OPEN_EXISTING,FILE_ATTRIBUTE_NORMAL,None)}.ok()?);
    if Instant::now()>=deadline{return None;}
    let mut chars=[BTH_LE_GATT_CHARACTERISTIC::default();32];
    let mut count=0u16;
    // The existing service handle is the parent. Use only its declared
    // characteristics; no fabricated handle, recursive discovery or writes.
    unsafe{BluetoothGATTGetCharacteristics(f.0,None,Some(&mut chars),&mut count,BLUETOOTH_GATT_FLAG_NONE)}.ok()?;
    let mut chars=chars.get(..usize::from(count))?.iter().filter(|c|unsafe{
        if c.CharacteristicUuid.IsShortUuid{c.CharacteristicUuid.Value.ShortUuid==0x2a19}else{c.CharacteristicUuid.Value.LongUuid==LEVEL}
    });
    let c=chars.next()?;
    if !c.IsReadable || c.AttributeHandle==0 || c.CharacteristicValueHandle==0 || chars.next().is_some() || Instant::now()>=deadline{return None;}
    let mut val=BTH_LE_GATT_CHARACTERISTIC_VALUE::default();
    let mut used=0u16;
    // Refuse to fall back to a live read if Windows has never cached this
    // characteristic. A cache miss is not an empty battery. DataSize is
    // native-endian, followed by the SIG-defined single octet (0..100).
    unsafe{BluetoothGATTGetCharacteristicValue(f.0,c,std::mem::size_of_val(&val) as u32,Some(&mut val),Some(&mut used),BLUETOOTH_GATT_FLAG_FORCE_READ_FROM_CACHE)}.ok()?;
    if !(5..=std::mem::size_of_val(&val)).contains(&usize::from(used)) || val.DataSize!=1 || val.Data[0]>100 || Instant::now()>=deadline || !live(id,owner){return None;}
    (Instant::now()<deadline).then_some(val.Data[0])
}
fn collect(eligible:&[(String,HSTRING)],deadline:Instant)->Vec<(String,u8)>{
    let props:windows_collections::IIterable<HSTRING>=vec![CLASS.clone(),SERVICE.clone(),INSTANCE.clone(),PNP_CONTAINER.clone()].into();
    let query=h!("(System.Devices.InterfaceClassGuid:=\"{0000180f-0000-1000-8000-00805f9b34fb}\" OR (System.Devices.InterfaceClassGuid:=\"{6e3bb679-4372-40c8-9eaa-4509df260cd8}\" AND System.DeviceInterface.Bluetooth.ServiceGuid:=\"{0000180f-0000-1000-8000-00805f9b34fb}\")) AND System.Devices.InterfaceEnabled:=System.StructuredQueryType.Boolean#True");
    let Ok(all)=DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(query,&props,DeviceInformationKind::DeviceInterface).and_then(|op|op.join()) else{return vec![]};
    let Ok(n)=all.Size() else{return vec![]};
    if n>128 || Instant::now()>=deadline{return vec![];}
    // A missing second interface is not proof of a unique battery source.
    let Ok(services)=(0..n).map(|i|all.GetAt(i)).collect::<Result<Vec<_>>>() else{return vec![]};
    let mut result=Vec::new();
    for (owner,id) in eligible {
        if Instant::now()>=deadline{break;}
        let mut chosen:Option<(String,GUID,&DeviceInformation)>=None;
        let mut ambiguous=false;
        for d in services.iter().filter(|d|container(d,PNP_CONTAINER).as_ref()==Some(owner)) {
            let Some((node,_,class))=service_path(d,owner) else{ambiguous=true;break};
            if let Some((old,old_class,_))=&chosen {
                // Both the generic and per-service interfaces may refer to
                // the same native devnode. Two distinct BAS instances are
                // ambiguous (e.g. left/right/case), even inside one container.
                if *old!=node || *old_class==class {ambiguous=true;break;}
                if *old_class==BAS {continue;}
            }
            chosen=Some((node,class,d));
        }
        if !ambiguous {
            if let Some((_,_,d))=chosen {
                if let Some(n)=read(d,id,owner,deadline){result.push((owner.clone(),n));}
            }
        }
    }
    result
}
pub(super) fn cached(eligible:Vec<(String,HSTRING)>)->Vec<(String,u8)>{
    if eligible.is_empty() || BUSY.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).is_err(){return vec![];}
    let worker=Worker;
    let (send,recv)=mpsc::sync_channel(1);
    let deadline=Instant::now()+Duration::from_millis(250);
    let _=std::thread::Builder::new().name("BAS cache".into()).spawn(move||{
        let _worker=worker;
        // The helper has one COM apartment. A stalled driver can occupy only
        // this one optional worker; late data cannot enter a newer snapshot.
        use windows::Win32::System::Com::{CoInitializeEx,CoUninitialize,COINIT_MULTITHREADED};
        if unsafe{CoInitializeEx(None,COINIT_MULTITHREADED)}.is_err(){return;}
        let values=collect(&eligible,deadline);
        unsafe{CoUninitialize()};
        if Instant::now()<deadline{let _=send.send(values);}
    });
    recv.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap_or_default()
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn generic_gatt_interface_requires_the_exact_battery_service() {
        assert!(bas_class(BAS,None));
        assert!(bas_class(BAS,Some(BAS)));
        assert!(bas_class(GATT,Some(BAS)));
        assert!(!bas_class(GATT,None));
        assert!(!bas_class(GATT,Some(LEVEL)));
        assert!(!bas_class(BAS,Some(LEVEL)));
        assert!(!bas_class(LEVEL,Some(BAS)));
    }
}
