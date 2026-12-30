//! Passive WDDM counters and DXGI metadata, scoped to visible GPU islands.
use crate::counters::Counters;
use smooth_core::gpu::{Adapter, Choice, FixedChoice, Selection};
use smooth_core::gpu_metrics::{AdapterId, AdapterMemory, Counter, Inventory, MAX_ADAPTERS, Sampler, memory_wire};
use std::collections::{BTreeMap, BTreeSet};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, FILETIME, HANDLE};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::{Performance::*, Threading::*};
use windows::core::{GUID, PCWSTR, PWSTR};

const ENGINES: GUID = GUID::from_u128(0x978c167d_4764_4d9c_9824_14747351dc81);
const MEMORY: GUID = GUID::from_u128(0xbe2139c7_ab81_424d_b107_d87f7c9322ac);
const MAX_PID_PROOFS:usize=1024;
const MAX_TOP_PROOFS:usize=256;

#[derive(Clone, Debug)]
pub struct Card {
    pub id: AdapterId,
    pub key: Adapter,
    pub name: String,
    pub load: Option<f32>,
    pub memory:Option<AdapterMemory>,
}

#[derive(Default)]
pub struct Reading {
    pub cards: Vec<Card>,
    pub shown: Option<AdapterId>,
    pub top: Vec<(String, f32)>,
    pub top_available:bool,
}
impl Reading {
    pub fn chosen(&self) -> Option<&Card> {
        self.cards.iter().find(|card| Some(card.id) == self.shown)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Demand {
    pub selected: Selection,
    /// A process-local explicit Settings choice. Saved preferences have None.
    pub explicit: Option<AdapterId>,
    pub details: bool,
}

fn inventory(f: &IDXGIFactory1, epoch: u64,live:&impl Fn()->bool) -> Option<(Inventory, Vec<Card>)> {
    let (mut raw, mut cards) = (Vec::new(), Vec::new());
    for i in 0..=MAX_ADAPTERS {
        if !live(){return None;}
        let adapter = match unsafe { f.EnumAdapters1(i as u32) } {
            Ok(adapter) if i < MAX_ADAPTERS => adapter,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => return Some((Inventory::new(epoch, true, &raw)?, cards)),
            _ => return None,
        };
        if !live(){return None;}
        let d = unsafe { adapter.GetDesc1().ok()? };
        if !live(){return None;}
        let id = AdapterId::from_windows(d.AdapterLuid.HighPart, d.AdapterLuid.LowPart)?;
        let software = d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
        raw.push((id, software));
        if !software {
            cards.push(Card { id, key: Adapter([d.VendorId, d.DeviceId, d.SubSysId, d.Revision]), name: crate::util::text(&d.Description).trim().into(), load: None, memory: None });
        }
    }
    None
}

fn registration(set:GUID,request:PerfRegInfoType,live:&impl Fn()->bool)->Option<Vec<u8>>{
    if !live(){return None;}
    let mut buffer=vec![0;8192];let mut length=0;
    let result=unsafe{PerfQueryCounterSetRegistrationInfo(PCWSTR::null(),&set,request,0x0409,Some(&mut buffer),&mut length)};
    if !live(){return None;}
    (result==ERROR_SUCCESS.0&&length as usize<=buffer.len()).then(||{
        buffer.truncate(length as usize);buffer
    })
}
fn query_registration<const N:usize>(set:GUID,required:[u32;N],live:&impl Fn()->bool)->Option<(Vec<u8>,Vec<u8>,[u32;N])>{
    let set_name=registration(set,PERF_REG_COUNTERSET_NAME_STRING,live)?;
    let names=registration(set,PERF_REG_COUNTER_NAME_STRINGS,live)?;
    let counters=registration(set,PERF_REG_COUNTERSET_STRUCT,live)?;
    let word=|offset:usize|Some(u32::from_le_bytes(counters.get(offset..offset+4)?.try_into().ok()?));
    let n:usize=word(24)?.try_into().ok()?;
    let size=size_of::<PERF_COUNTER_REG_INFO>();
    let header=size_of::<PERF_COUNTERSET_REG_INFO>();
    if n>64||header+n*size!=counters.len(){return None;}
    if word(0)?!=set.data1||u16::from_le_bytes(counters.get(4..6)?.try_into().ok()?)!=set.data2
        ||u16::from_le_bytes(counters.get(6..8)?.try_into().ok()?)!=set.data3||counters.get(8..16)?!=set.data4.as_slice(){return None;}
    let mut all=BTreeSet::new();let mut types=[0;N];
    for i in 0..n{
        let at=header+i*size;let id=word(at)?;
        if !all.insert(id){return None;}
        if let Some(slot)=required.iter().position(|&required|id==required){types[slot]=word(at+4)?;}
    }
    if types.contains(&0){return None;}
    Some((set_name,names,types))
}
fn memory_query(live:&impl Fn()->bool)->Option<Counters>{
    let (set,names,types)=query_registration(MEMORY,[2,3],live)?;
    if !memory_wire::registration(&set,&names,types){return None;}
    Counters::open(MEMORY,"*",live)
}
fn engine_query(live:&impl Fn()->bool)->Option<Counters>{
    let (set,names,[kind])=query_registration(ENGINES,[1],live)?;
    if !memory_wire::engine_registration(&set,&names,kind){return None;}
    Counters::open(ENGINES,"*",live)
}

// Minimum identity evidence only. Keep the same process handle for title
// path and birth confirmation; never infer a path from a recycled PID.
struct ProcessHandle(HANDLE);
impl Drop for ProcessHandle{fn drop(&mut self){unsafe{let _=CloseHandle(self.0);}}}
fn process(pid:u32,live:&impl Fn()->bool)->Option<ProcessHandle>{
    if !live(){return None;}
    let p=ProcessHandle(unsafe{OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,false,pid).ok()?});
    live().then_some(p)
}
fn process_birth(p:&ProcessHandle,live:&impl Fn()->bool)->Option<u64>{
    if !live(){return None;}
    let (mut created,mut exit,mut kernel,mut user)=(FILETIME::default(),FILETIME::default(),FILETIME::default(),FILETIME::default());
    unsafe{GetProcessTimes(p.0,&mut created,&mut exit,&mut kernel,&mut user).ok()?;}
    if !live()||exit.dwLowDateTime!=0||exit.dwHighDateTime!=0{return None;}
    let born=(u64::from(created.dwHighDateTime)<<32)|u64::from(created.dwLowDateTime);
    (born!=0).then_some(born)
}
fn birth(pid:u32,live:&impl Fn()->bool)->Option<u64>{
    process_birth(&process(pid,live)?,live)
}
fn exact_process_path(pid:u32,born:u64,live:&impl Fn()->bool)->Option<String>{
    let p=process(pid,live)?;
    if process_birth(&p,live)?!=born||!live(){return None;}
    let (mut b,mut n)=([0u16;1024],1024u32);
    unsafe{QueryFullProcessImageNameW(p.0,PROCESS_NAME_WIN32,PWSTR(b.as_mut_ptr()),&mut n).ok()?;}
    if !live()||process_birth(&p,live)?!=born{return None;}
    let path=String::from_utf16(b.get(..n as usize)?).ok()?;
    (!path.is_empty()&&!path.chars().any(char::is_control)).then_some(path)
}

/// All handles and sampling evidence are retired when the UI lease changes.
/// A failed initial registration/inventory is not retried on every timer.
#[derive(Default)]
pub struct Cards {
    factory: Option<IDXGIFactory1>,
    catalog: Option<(Inventory, Vec<Card>)>,
    epoch: u64,
    tried_factory: bool,
    engines: Option<Counters>,
    memory: Option<Counters>,
    tried_counters: bool,
    pids: BTreeSet<u32>,
    sampler: Sampler,
    choice: Choice,
}
impl Cards {
    fn retire_catalog_evidence(&mut self){
        self.catalog=None;self.engines=None;self.memory=None;self.tried_counters=false;
        self.sampler.clear();self.pids.clear();self.choice=Choice::default();
    }
    fn catalog_current(&self,live:&impl Fn()->bool)->bool{
        live()&&self.factory.as_ref().is_some_and(|f|unsafe{f.IsCurrent().as_bool()})&&live()
    }
    fn ensure_catalog(&mut self,live:&impl Fn()->bool)->bool{
        if !live(){return false;}
        if self.catalog.is_some()&&self.catalog_current(live){return true;}
        if self.factory.is_none()&&self.tried_factory{return false;}
        self.tried_factory=true;self.factory=None;self.retire_catalog_evidence();
        let Some(epoch)=self.epoch.checked_add(1)else{return false;};
        self.epoch=epoch;
        if !live(){return false;}
        let Ok(factory)=(unsafe{CreateDXGIFactory1::<IDXGIFactory1>()})else{return false;};
        if !live(){return false;}
        let Some(catalog)=inventory(&factory,epoch,live)else{return false;};
        if !live()||!unsafe{factory.IsCurrent().as_bool()}||!live(){return false;}
        self.factory=Some(factory);self.catalog=Some(catalog);true
    }
    pub fn sample(&mut self,lease:u64,demand:Demand,fixed:&mut FixedChoice,live:impl Fn()->bool)->Reading{
        if lease==0||!live(){*self=Default::default();return Reading::default();}
        let reading=self.sample_live(lease,demand,fixed,&live);
        if !live(){*self=Default::default();Reading::default()}else{reading}
    }
    fn sample_live(&mut self,lease:u64,demand:Demand,fixed:&mut FixedChoice,live:&impl Fn()->bool)->Reading{
        if !self.ensure_catalog(live){return Reading::default();}
        let Some((inventory,mut cards))=self.catalog.clone()else{return Reading::default();};
        if cards.is_empty()||!live(){return Reading::default();}
        if !self.tried_counters{
            self.tried_counters=true;
            self.engines=engine_query(live);
            if !live(){return Reading::default();}
            self.memory=memory_query(live);
        }
        if !live(){return Reading::default();}
        let births:BTreeMap<_,_>=self.pids.iter().take_while(|_|live()).filter_map(|&pid|Some((pid,birth(pid,live)?))).collect();
        if !live(){return Reading::default();}
        let data=self.engines.as_mut().and_then(|q|memory_wire::engines(q.read(4*1024*1024,live)?));
        if !live(){return Reading::default();}
        let load=if let Some((at,rows))=data{
            self.pids=rows.iter().filter(|(e,_)|inventory.exact(e.engine.adapter)).map(|(e,_)|e.pid).collect();
            if self.pids.len()>MAX_PID_PROOFS{
                // Refuse the whole baseline rather than launch an unbounded
                // number of process opens or rank a silently truncated set.
                self.pids.clear();self.sampler.clear();Default::default()
            }else{
            let after:BTreeMap<_,_>=self.pids.iter().take_while(|_|live()).filter_map(|&pid|Some((pid,birth(pid,live)?))).collect();
            if !live(){return Reading::default();}
            // Without every actual row's exact process lifetime, there is
            // no complete baseline. Do not retain a partial sample for a
            // later interval, including if that unproved PID disappears.
            let mut complete=true;let mut counters=Vec::new();
            for (e,time) in rows.into_iter().filter(|(e,_)|inventory.exact(e.engine.adapter)){
                let row=births.get(&e.pid).filter(|b|after.get(&e.pid)==Some(*b))
                    .and_then(|&born|Counter::with_process_birth(e,e.pid,born,time));
                if let Some(row)=row{counters.push(row);}else{complete=false;}
            }
            self.sampler.observe(lease,at,&inventory,complete,&counters)
            }
        }else{
            self.sampler.clear();self.pids.clear();Default::default()
        };
        if !live(){return Reading::default();}
        let memory=self.memory.as_mut().and_then(|q|memory_wire::decode(q.read(memory_wire::MAX_ANSWER,live)?));
        // A catalog can be invalidated while the counters are being read.
        // Never attach such counters, paths, or smoothing to the old LUIDs.
        if !self.catalog_current(live){self.retire_catalog_evidence();return Reading::default();}
        for card in &mut cards{
            card.load=load.busiest(card.id).map(|p|f32::from(p)/1000.0);
            if let Some(rows)=&memory{
                let mut matching=rows.iter().filter(|row|row.id==card.id);
                if let Some(row)=matching.next().filter(|_|matching.next().is_none()){
                    card.memory=Some(row.clone());
                }
            }
        }
        let all:Vec<_>=cards.iter().map(|card|(card.id.raw(),card.load)).collect();
        // A sole exact adapter can be named even when its load is unknown;
        // never give an unknown load a numeric zero or rank it as busiest.
        let automatic=self.choice.next(&all).or_else(||(cards.len()==1).then(||cards[0].id.raw()));
        let mut top=Vec::new();let mut top_available=false;
        // Reprove the catalog before consuming a fixed preference; binding
        // is retained across UI leases, but no reads are made when hidden.
        if !live(){return Reading::default();}
        let mut candidate=fixed.clone();
        let shown_id=candidate.resolve(demand.selected,demand.explicit.map(AdapterId::raw),automatic,cards.iter().map(|card|(card.key,card.id.raw())));
        let shown=shown_id.and_then(|id|cards.iter().find(|c|c.id.raw()==id)).map(|card|card.id);
        if let Some(id)=shown.filter(|id|demand.details&&live()&&load.busiest(*id).is_some()){
            let mut apps=BTreeMap::<String,Vec<(u32,u64)>>::new();let mut complete=true;
            for (n,(pid,born)) in load.processes(id).enumerate(){
                if !live(){return Reading::default();}
                if n>=MAX_TOP_PROOFS{complete=false;break;}
                if let Some(path)=exact_process_path(pid,born,live){
                    apps.entry(path).or_default().push((pid,born));
                }else{complete=false;break;}
            }
            // A missing active process label can be the busiest one. Never
            // call the remaining subset a complete ranking.
            if complete{
                top_available=true;
                top.extend(apps.into_iter().map(|(path,pids)|(path,load.program(id,&pids))));
                top.sort_by(|a,b|b.1.total_cmp(&a.1).then_with(||a.0.cmp(&b.0)));
                top.truncate(6);
            }
        }
        if !self.catalog_current(live){self.retire_catalog_evidence();return Reading::default();}
        // A discarded observation must not commit a stale fixed binding.
        *fixed=candidate;
        Reading{cards,shown,top,top_available}
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn disabled_or_revoked_lease_never_initializes_native_gpu_queries(){
        let mut cards=Cards::default();let mut fixed=FixedChoice::default();
        for (lease,enabled) in [(0,true),(0,false),(9,false)]{
            let reading=cards.sample(lease,Demand{selected:Selection::Automatic,explicit:None,details:true},&mut fixed,||enabled);
            assert!(reading.cards.is_empty()&&reading.shown.is_none()&&!reading.top_available);
            assert!(cards.factory.is_none()&&cards.engines.is_none()&&cards.memory.is_none());
            assert!(!cards.tried_factory&&!cards.tried_counters);
        }
    }
}
