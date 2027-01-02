//! Xenta directly broadcasts its battery. Never send a query or open its feature
//! (configuration), keyboard, consumer or pointer collection for input.
use super::{attributes, collection_identity, io_scoped, open, preparsed, stable, usb_parent, xenta_model, Collection, Device, Kind, Source};
use super::{FILE_FLAG_OVERLAPPED, GENERIC_READ, HIDP_CAPS};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub(super) fn channel(vid: u16, pid: u16, caps: &HIDP_CAPS) -> bool {
    xenta_model::channel(vid,pid,caps.UsagePage,caps.Usage,caps.InputReportByteLength,
        caps.OutputReportByteLength,caps.FeatureReportByteLength)
}
pub(super) fn path_matches(path: &[u16]) -> bool {
    let path=String::from_utf16_lossy(path).to_ascii_lowercase();
    path.split('#').nth(1).is_some_and(|instance| instance.ends_with("&mi_02&col03"))
}
fn physical_proof(leaf:u32,parent:u32,id:&str,ancestry:impl FnOnce(u32)->Option<u32>,
    identity:impl FnOnce(u32,u32)->Option<(Option<String>,String)>)->bool {
    // Reprove the original HID leaf's USB ancestry before consulting the
    // same physical key precedence used when the collection was admitted.
    ancestry(leaf)==Some(parent) && identity(parent,leaf)
        .is_some_and(|(_,current)|current.eq_ignore_ascii_case(id))
}
fn physical_still_present(c: &Collection) -> bool {
    physical_proof(c.hid_node,c.usb_node,&c.physical_id,
        |leaf|usb_parent(leaf,c.vid,c.pid),collection_identity)
}

static QUARANTINED:AtomicBool=AtomicBool::new(false);
fn read(c: &Collection) -> Option<Device> {
    if !c.passive_xenta || !path_matches(&c.path) || !physical_still_present(c) || QUARANTINED.load(Relaxed) {return None;}
    // New read-only handle per bounded sample. Never keep a stale queue across polls.
    let handle=open(&c.path,GENERIC_READ.0,FILE_FLAG_OVERLAPPED)?;
    let attrs=attributes(&handle)?;
    let (_,caps)=preparsed(&handle)?;
    if attrs.VendorID!=c.vid || attrs.ProductID!=c.pid || !channel(c.vid,c.pid,&caps) {return None;}
    let started=Instant::now();
    let deadline=started+Duration::from_millis(6500);
    let mut burst=xenta_model::Burst::default();
    let mut known=None;
    for _ in 0..32 {
        let left=deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {break;}
        let Some(packet)=io_scoped(&QUARANTINED,&handle,vec![0;5],false,left.min(Duration::from_millis(2600))).ok()? else {break;};
        let now=Instant::now();
        if now>=deadline {break;}
        if let Some(value)=burst.feed(c.pid,&packet,now.duration_since(started)) {known=Some(value);break;}
        if burst.mixed {return None;}
    }
    let model=burst.model?;
    if !physical_still_present(c) {return None;}
    // No serial is present in the heartbeat. Scope pins to this physical receiver
    // and model; don't collapse USB cable and radio or same-model mice by name.
    let id=stable(&format!("xenta:{:04x}:{:04x}:{model:02x}:{}",c.vid,c.pid,c.physical_id.to_ascii_lowercase()))?;
    Some(Device{id,name:xenta_model::model_name(model)?.into(),kind:Kind::Mouse,
        battery:known.map(|v|v.percent), charging:known.map(|v|v.state==3), source:Source::HidBattery,
        container:c.container.clone(),estimated:known.is_some_and(|v|v.state!=1)})
}

/// Each candidate must have exactly one input-only battery collection on a
/// currently enumerated physical receiver. Sample different receivers concurrently
/// in this background scan, with at most four temporary readers and one ~6.5s
/// observation window. With more than four receivers rotate admission across scans.
pub(super) fn scan(collections: &[Collection]) -> Vec<(u32,u16,String,Device)> {
    let mut unique=BTreeMap::new();
    for c in collections.iter().filter(|c| c.passive_xenta) {
        let key=(c.physical_id.to_ascii_lowercase(),c.pid);
        unique.entry(key).and_modify(|v| *v=None).or_insert(Some(c));
    }
    let mut list:Vec<_>=unique.into_values().flatten().collect();
    if list.len()>4 {
        static NEXT:AtomicUsize=AtomicUsize::new(0);
        let start=NEXT.fetch_add(4,Relaxed)%list.len();
        list.rotate_left(start);list.truncate(4);
    }
    std::thread::scope(|scope| {
        let workers:Vec<_>=list.into_iter().filter_map(|c|
            std::thread::Builder::new().name("Xenta battery input".into()).spawn_scoped(scope,move ||read(c).map(|d|(c.usb_node,c.pid,c.physical_id.clone(),d))).ok()
        ).collect();
        workers.into_iter().filter_map(|worker|worker.join().ok().flatten()).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn xenta_revalidates_exact_hid_leaf_identity_without_crossing_usb_ancestors() {
        let leaf=21;let parent=17;let id="container:leaf";
        let on_parent=|found|{assert_eq!(found,leaf);Some(parent)};
        let identity=|root,row|{
            assert_eq!((root,row),(parent,leaf));
            super::super::identity_from_evidence(None,||Some("CONTAINER:leaf".into()),||None)
        };
        assert!(physical_proof(leaf,parent,id,on_parent,identity));
        assert!(!physical_proof(leaf,parent,id,|_|Some(18),|_,_|panic!("reparented")));
        assert!(!physical_proof(leaf,parent,id,|_|None,|_,_|panic!("missing leaf")));
        assert!(!physical_proof(leaf,parent,id,on_parent,|_,_|None));
        assert!(!physical_proof(leaf,parent,id,on_parent,|_,_|Some((None,"different".into()))));
    }
    #[test] fn only_published_battery_collection_path_is_read() {
        let path=|s:&str|s.encode_utf16().chain([0]).collect::<Vec<_>>();
        assert!(path_matches(&path(r"\\?\HID#VID_1D57&PID_FA60&MI_02&Col03#b&3&0&2#{GUID}")));
        for s in [r"\\?\HID#VID_1D57&PID_FA60&MI_02&Col04#b",
                  r"\\?\HID#VID_1D57&PID_FA60&MI_01#b&mi_02&col03",
                  r"\\?\HID#VID_1D57&PID_FA60&MI_02&Col030#b"] {
            assert!(!path_matches(&path(s)));
        }
    }
}
