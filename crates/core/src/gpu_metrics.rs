//! Pure foundation for opt-in GPU sampling. Adapted from fursonek/smooth
//! v0.7.1 gpu.rs (0b93af7), with exact identity and no native reads.
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_ADAPTERS: usize = 32;
pub const MAX_COUNTERS: usize = 8192;
const MIN_INTERVAL: u64 = 500_000; // 50 ms, in 100 ns units
const MAX_INTERVAL: u64 = 100_000_000; // 10 s

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AdapterId(u64);
impl AdapterId {
    /// Match DXGI's signed high half bit-for-bit, without friendly-name matching.
    pub fn from_windows(high: i32, low: u32) -> Option<Self> {
        let v = (u64::from(high as u32) << 32) | u64::from(low);
        (v != 0).then_some(Self(v))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct EngineId {
    pub adapter: AdapterId,
    pub physical: u32,
    pub engine: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineInstance {
    pub pid: u32,
    pub engine: EngineId,
}

fn number(text: &str) -> Option<u32> {
    (!text.is_empty() && text.len() <= 10 && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok()).flatten()
}
fn hex(text: &str) -> Option<u32> {
    let v = text.strip_prefix("0x")?;
    (!v.is_empty() && v.len() <= 8 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(v, 16).ok()).flatten()
}
fn adapter(parts: &mut std::str::Split<'_, char>) -> Option<(AdapterId, u32)> {
    if parts.next()? != "luid" { return None; }
    let id = AdapterId::from_windows(hex(parts.next()?)? as i32, hex(parts.next()?)?)?;
    if parts.next()? != "phys" { return None; }
    Some((id, number(parts.next()?)?))
}

/// Parse the documented/observed performance-counter instance convention.
/// Keep physical and engine values separate; packing into 16-bit lanes would
/// alias values above 65535. Engine type is descriptive, not an identifier.
pub fn engine_instance(s: &str) -> Option<EngineInstance> {
    if s.len() > 256 || s.chars().any(char::is_control) { return None; }
    let (left, _label) = s.split_once("_engtype_")?;
    let mut parts = left.split('_');
    if parts.next()? != "pid" { return None; }
    let pid = number(parts.next()?)?;
    if pid == 0 { return None; }
    let (adapter, physical) = adapter(&mut parts)?;
    if parts.next()? != "eng" { return None; }
    let engine = number(parts.next()?)?;
    parts.next().is_none().then_some(EngineInstance { pid, engine: EngineId { adapter, physical, engine } })
}

pub fn memory_instance(s: &str) -> Option<(AdapterId, u32)> {
    if s.len() > 128 { return None; }
    let mut parts = s.split('_');
    let which = adapter(&mut parts)?;
    parts.next().is_none().then_some(which)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inventory {
    epoch: u64,
    hardware: BTreeSet<AdapterId>,
}
impl Inventory {
    /// A native caller must supply a complete current enumeration. Reject
    /// aliases, including disagreement about whether the same LUID is real.
    pub fn new(epoch: u64, complete: bool, rows: &[(AdapterId, bool)]) -> Option<Self> {
        if epoch == 0 || !complete || rows.len() > MAX_ADAPTERS { return None; }
        let mut seen = BTreeSet::new();
        let mut hardware = BTreeSet::new();
        for &(id, software) in rows {
            if !seen.insert(id) { return None; }
            if !software { hardware.insert(id); }
        }
        Some(Self { epoch, hardware })
    }
    pub fn exact(&self, id: AdapterId) -> bool { self.hardware.contains(&id) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Process {
    pid: u32,
    born: u64,
}
#[derive(Clone, Copy, Debug)]
pub struct Counter {
    instance: EngineInstance,
    process: Process,
    running_100ns: u64,
}
impl Counter {
    /// A PID alone is not authority. The native caller must reprove the
    /// exact lifetime across the observation before constructing this row.
    pub fn with_process_birth(instance: EngineInstance, birth_pid: u32, born: u64, running_100ns: u64) -> Option<Self> {
        (instance.pid == birth_pid && born != 0).then_some(Self {
            instance, process: Process { pid: birth_pid, born }, running_100ns,
        })
    }
}
type Rows = BTreeMap<(EngineId, Process), u64>;
struct Sample {
    lease: u64,
    at: u64,
    adapters: Inventory,
    rows: Rows,
}
impl Sample {
    fn new(lease: u64, at: u64, adapters: &Inventory, complete: bool, rows: &[Counter]) -> Option<Self> {
        if lease == 0 || at == 0 || !complete || rows.len() > MAX_COUNTERS { return None; }
        let mut by = Rows::new();
        let mut births = BTreeMap::new();
        for row in rows.iter().filter(|r| adapters.exact(r.instance.engine.adapter)) {
            if births.insert(row.process.pid, row.process.born).is_some_and(|was| was != row.process.born)
                || by.insert((row.instance.engine, row.process), row.running_100ns).is_some() { return None; }
        }
        Some(Self { lease, at, adapters: adapters.clone(), rows: by })
    }
}

#[derive(Default)]
pub struct Sampler(Option<Sample>);
#[derive(Default)]
pub struct Load(BTreeMap<AdapterId, u16>, BTreeMap<(EngineId, Process), u64>, u64);
impl Load {
    /// Permille of the busiest covered engine, or unavailable. Missing or
    /// incomplete observations are never presented as an idle card.
    pub fn busiest(&self, id: AdapterId) -> Option<u16> { self.0.get(&id).copied() }

    /// The exact process identities that contributed to a measured adapter.
    pub fn processes(&self, id: AdapterId) -> impl Iterator<Item = (u32, u64)> + '_ {
        let processes: BTreeSet<_> = self.1.keys().filter(|(engine, _)| engine.adapter == id).map(|(_, process)| (process.pid, process.born)).collect();
        processes.into_iter()
    }

    pub fn program(&self, id: AdapterId, processes: &[(u32, u64)]) -> f32 {
        if self.2 == 0 { return 0.0; }
        let mut engines = BTreeMap::<EngineId, u64>::new();
        for ((engine, process), ran) in &self.1 {
            if engine.adapter == id && processes.contains(&(process.pid,process.born)) {
                *engines.entry(*engine).or_default() += ran;
            }
        }
        engines.values().copied().max().unwrap_or_default() as f32 / self.2 as f32
    }
}
impl Sampler {
    /// Retire the baseline at the moment an opt-in surface stops polling.
    pub fn clear(&mut self) { self.0 = None; }
    pub fn observe(&mut self, lease: u64, at: u64, inventory: &Inventory, complete: bool, rows: &[Counter]) -> Load {
        let Some(next) = Sample::new(lease, at, inventory, complete, rows) else {
            self.clear();
            return Load::default();
        };
        let Some(was) = self.0.replace(next) else { return Load::default(); };
        let now = self.0.as_ref().unwrap();
        let Some(elapsed) = now.at.checked_sub(was.at).filter(|n| (MIN_INTERVAL..=MAX_INTERVAL).contains(n)) else { return Load::default(); };
        if now.lease != was.lease || now.adapters != was.adapters { return Load::default(); }

        let mut unavailable = BTreeSet::new();
        let mut processes = BTreeMap::new();
        let mut engines: BTreeMap<EngineId,u64> = BTreeMap::new();
        for key in was.rows.keys().filter(|k| !now.rows.contains_key(k)) { unavailable.insert(key.0.adapter); }
        for (&key, &total) in &now.rows {
            let engine = key.0;
            let Some(delta) = was.rows.get(&key).and_then(|v| total.checked_sub(*v)) else {
                unavailable.insert(engine.adapter);
                continue;
            };
            if delta > 0 { processes.insert(key, delta); }
            let sum = engines.entry(engine).or_default();
            if let Some(ok) = sum.checked_add(delta).filter(|v| *v <= elapsed) { *sum = ok; }
            else { unavailable.insert(engine.adapter); }
        }
        processes.retain(|(engine,_), _| !unavailable.contains(&engine.adapter));
        let mut load = Load(BTreeMap::new(), processes, elapsed);
        for (engine, ran) in engines.into_iter().filter(|(e, _)| !unavailable.contains(&e.adapter)) {
            let per_mille = ((1000u128 * u128::from(ran)) / u128::from(elapsed)) as u16;
            let busiest = load.0.entry(engine.adapter).or_default();
            *busiest = (*busiest).max(per_mille);
        }
        load
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn id(low: u32) -> AdapterId { AdapterId::from_windows(0, low).unwrap() }
    fn row(pid: u32, born: u64, card: u32, physical: u32, engine: u32, ran: u64) -> Counter {
        let instance = EngineInstance { pid, engine: EngineId { adapter: id(card), physical, engine } };
        Counter::with_process_birth(instance, pid, born, ran).unwrap()
    }
    fn cards(epoch: u64) -> Inventory {
        Inventory::new(epoch, true, &[(id(1), false), (id(2), false), (id(3), true)]).unwrap()
    }
    const T: u64 = 10_000_000;

    #[test]
    fn exact_windows_names_preserve_full_luid_and_engine_numbers() {
        let p = engine_instance("pid_4_luid_0xFFFFFFFF_0x000000A1_phys_65536_eng_65537_engtype_Video Decode").unwrap();
        assert_eq!(p.engine.adapter, AdapterId::from_windows(-1, 0xA1).unwrap());
        assert_eq!((p.pid, p.engine.physical, p.engine.engine), (4, 65536, 65537));
        assert_eq!(memory_instance("luid_0xFFFFFFFF_0xa1_phys_0"), Some((p.engine.adapter, 0)));
        assert!(memory_instance("luid_0xFFFFFFFF_0xa1_phys_0_suffix").is_none());
        for malformed in ["pid_0_luid_0x0_0x1_phys_0_eng_0_engtype_3D",
            "pid_4_luid_0x0_0x1_phys_0_eng_4294967296_engtype_3D",
            "pid_4_luid_0x0_0x000000001_phys_0_eng_1_engtype_3D",
            "pid_4_luid_0x0_0x1_phys_0_eng_1_extra_engtype_3D",
            "pid_4_luid_0x0_0x1_phys_0_eng_1_engtype_3D\n"] {
            assert!(engine_instance(malformed).is_none());
        }
    }

    #[test]
    fn partial_duplicate_and_software_inventory_cannot_claim_a_card() {
        assert!(Inventory::new(1, false, &[(id(1), false)]).is_none());
        assert!(Inventory::new(1, true, &[(id(1), false), (id(1), true)]).is_none());
        let inventory = cards(1);
        assert!(inventory.exact(id(2)) && !inventory.exact(id(3)) && !inventory.exact(id(4)));
    }

    #[test]
    fn busiest_engine_sums_processes_but_not_other_engines_or_adapters() {
        let mut s = Sampler::default();
        let initial = [row(4, 11, 1, 0, 7, T), row(5, 10, 1, 0, 7, T),
            row(4, 11, 1, 1, 7, T), row(6, 9, 2, 0, 7, T), row(7, 8, 3, 0, 7, T)];
        assert_eq!(s.observe(1, T, &cards(1), true, &initial).busiest(id(1)), None);
        let mut next = initial;
        for (r, work) in next.iter_mut().zip([2, 3, 4, 0, 10]) { r.running_100ns += work * T / 10; }
        let l = s.observe(1, 2*T, &cards(1), true, &next);
        assert_eq!([l.busiest(id(1)), l.busiest(id(2)), l.busiest(id(3))], [Some(500), Some(0), None]);
    }

    #[test]
    fn pid_reuse_disappearance_and_unproved_lifetime_do_not_make_usage() {
        let mut s = Sampler::default();
        let old = [row(4, 11, 1, 0, 0, T), row(5, 10, 2, 0, 0, T)];
        s.observe(1, T, &cards(1), true, &old);
        let l = s.observe(1, 2*T, &cards(1), true, &[row(4, 12, 1, 0, 0, 2*T), old[1]]);
        assert_eq!(l.busiest(id(1)), None, "recycled PID cannot reuse the previous counter");
        assert_eq!(l.busiest(id(2)), Some(0), "unrelated card has complete evidence");
        assert_eq!(s.observe(1, 3*T, &cards(1), true, &[old[1]]).busiest(id(1)), None);
        assert!(Counter::with_process_birth(old[0].instance, 5, 11, T).is_none());
        assert!(Counter::with_process_birth(old[0].instance, 4, 0, T).is_none());
    }

    #[test]
    fn duplicate_rows_partial_reads_scope_change_and_epoch_change_reset() {
        let mut s = Sampler::default();
        let r = row(4, 11, 1, 0, 0, T);
        for (lease, time, epoch, complete, duplicate) in [
            (1, T, 1, true, false), (1, 2*T, 1, false, false), (1, 3*T, 1, true, false),
            (1, 4*T, 1, true, true), (1, 5*T, 1, true, false), (2, 6*T, 1, true, false),
            (2, 7*T, 2, true, false),
        ] {
            let rows = [r, r];
            assert_eq!(s.observe(lease, time, &cards(epoch), complete, &rows[..if duplicate { 2 } else { 1 }]).busiest(id(1)), None);
        }
    }

    #[test]
    fn incomplete_pid_observation_cannot_be_a_baseline_after_denied_pid_disappears(){
        let mut s=Sampler::default();
        let other=|ran|row(4,11,1,0,0,ran);
        let old=[other(T),row(5,12,1,0,0,T)];
        assert_eq!(s.observe(1,T,&cards(1),true,&old).busiest(id(1)),None);
        // Native consumer lost proof of PID 5. This must not be used as
        // a complete baseline even if PID 5 disappears on the next read.
        assert_eq!(s.observe(1,2*T,&cards(1),false,&[other(2*T)]).busiest(id(1)),None);
        assert_eq!(s.observe(1,3*T,&cards(1),true,&[other(3*T)]).busiest(id(1)),None);
        assert_eq!(s.observe(1,4*T,&cards(1),true,&[other(3*T+T/2)]).busiest(id(1)),Some(500));
    }

    #[test]
    fn impossible_arithmetic_counter_rollback_or_clock_gap_stays_unknown() {
        let one = |ran| row(4, 11, 1, 0, 0, ran);
        let mut s = Sampler::default();
        assert_eq!(s.observe(1, T, &cards(1), true, &[one(1)]).busiest(id(1)), None);
        assert_eq!(s.observe(1, 2*T, &cards(1), true, &[one(u64::MAX)]).busiest(id(1)), None);
        assert_eq!(s.observe(1, 3*T, &cards(1), true, &[one(1)]).busiest(id(1)), None);
        assert_eq!(s.observe(1, 50*T, &cards(1), true, &[one(1)]).busiest(id(1)), None);
        assert_eq!(s.observe(1, 49*T, &cards(1), true, &[one(1)]).busiest(id(1)), None);
        assert_eq!(s.observe(1, 50*T, &cards(1), true, &[one(T+1)]).busiest(id(1)), Some(1000));
    }
}

/// One exact adapter/physical-instance raw memory reading. No inferred device
/// name, hardware-vs-software claim, total VRAM, or cross-instance summation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterMemory {
    pub id: AdapterId,
    pub physical: u32,
    pub dedicated: u64,
    pub shared: u64,
}
impl AdapterId {
    pub fn raw(self) -> u64 { self.0 }
    pub fn session_label(self)->String { format!("{:016X}", self.0) }
}

pub mod memory_wire {
    //! Bounded decoder for the single, registered GPU Adapter Memory query.
    //! Windows PerfLib v2 layout; never default missing counters to zero.
    use super::*;
    pub const MAX_ANSWER:usize=256*1024;
    const MAX_ROWS:usize=64;
    const REQUIRED:[(u32,&str);2]=[(2,"Dedicated Usage"),(3,"Shared Usage")];
    const DATA_HEADER:usize=48;
    const COUNTER_HEADER:usize=16;
    fn u32_at(b:&[u8],at:usize)->Option<u32>{
        Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
    }
    fn u64_at(b:&[u8],at:usize)->Option<u64>{
        Some(u64::from_le_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
    }
    fn length(b:&[u8],at:usize)->Option<usize>{Some(u32_at(b,at)? as usize)}
    fn block(b:&[u8],at:usize,n:usize,minimum:usize)->Option<&[u8]>{
        (n>=minimum&&n%8==0).then_some(())?;
        b.get(at..at.checked_add(n)?)
    }
    pub fn wide_name(b:&[u8])->Option<String>{
        let mut words=Vec::new();
        for bytes in b.chunks_exact(2).take(257){
            let word=u16::from_le_bytes([bytes[0],bytes[1]]);
            if word==0{return String::from_utf16(&words).ok();}
            words.push(word);
        }
        None
    }
    fn registered_names<const N:usize>(set:&[u8],names:&[u8],expected_set:&str,required:[(u32,&str);N],case_sensitive:bool)->Option<()>{
        let same=|a:&str,b:&str|if case_sensitive{a==b}else{a.eq_ignore_ascii_case(b)};
        if !same(&wide_name(set)?,expected_set){return None;}
        let b=names;
        if length(b,0)?!=b.len()||b.len()>MAX_ANSWER{return None;}
        let n=length(b,4)?;
        if n>64{return None;}
        let floor=8usize.checked_add(n.checked_mul(8)?)?;
        let mut ids=BTreeSet::new();
        let mut found=[false;N];
        for i in 0..n {
            let id=u32_at(b,8+i*8)?;
            if !ids.insert(id){return None;}
            if let Some(which)=required.iter().position(|(r,_)|*r==id){
                let offset=length(b,12+i*8)?;
                if offset<floor||offset%2!=0{return None;}
                if !same(&wide_name(b.get(offset..)?)?,required[which].1){return None;}
                found[which]=true;
            }
        }
        found.into_iter().all(|yes|yes).then_some(())
    }
    /// Exact provider-side English identity, independent of OS locale.
    pub fn registration(set:&[u8],names:&[u8],types:[u32;2])->bool{
        types==[0x10100;2]&&registered_names(set,names,"GPU Adapter Memory",REQUIRED,true).is_some()
    }
    /// Verify the actual GPU Engine Running Time registration before reading
    /// its 64-bit cumulative value. 0x10100 is PERF_COUNTER_LARGE_RAWCOUNT;
    /// 0x20510500 is the cumulative 100ns timer numerator. Unknown
    /// registration, arbitrary rate, or another counter is unavailable.
    pub fn engine_registration(set:&[u8],names:&[u8],kind:u32)->bool{
        matches!(kind,0x10100|0x20510500)&&registered_names(set,names,"GPU Engine",[(1,"Running Time")],false).is_some()
    }
    fn counters<const N: usize>(b:&[u8], required:[u32;N], max_rows:usize, max_answer:usize)->Option<(u64,Vec<(String,[u64;N])>)>{
        if b.len()>max_answer||length(b,0)?!=b.len()||u32_at(b,4)?!=1||u64_at(b,16)?==0{return None;}
        let h=b.get(DATA_HEADER..)?;
        if u32_at(h,0)?!=0||u32_at(h,4)?!=6||length(h,8)?!=h.len(){return None;}
        let data=h.get(COUNTER_HEADER..)?;
        let head=length(data,0)?;
        let n=length(data,4)?;
        if n < N || n > 64{return None;}
        let counters=block(data,0,head,8+n*4)?;
        if head!=(8+n*4).next_multiple_of(8){return None;}
        let mut ids=Vec::with_capacity(n);
        for i in 0..n {
            let id=u32_at(counters,8+4*i)?;
            if ids.contains(&id){return None;}
            ids.push(id);
        }
        let slots = required.map(|id| ids.iter().position(|v|*v==id));
        if slots.iter().any(Option::is_none) { return None; }
        let all=data.get(head..)?;
        if length(all,0)?!=all.len(){return None;}
        let count=length(all,4)?;
        if count>max_rows{return None;}
        let mut at=8;
        let mut rows=Vec::new();
        let mut instance_ids=BTreeSet::new();
        for _ in 0..count {
            let name_block=block(all,at,length(all,at)?,16)?;
            let name=wide_name(name_block.get(8..)?)?;
            let instance=u32_at(name_block,4)?;
            if !instance_ids.insert((name.clone(),instance)){return None;}
            at+=name_block.len();
            let mut raw=[0;N];
            for j in 0..n{
                let len=length(all,at)?;
                let val=block(all,at,length(all,at+4)?,8)?;
                if len>val.len()-8||!matches!(len,0|4|8){return None;}
                if let Some(which)=slots.iter().position(|slot| *slot==Some(j)){
                    if len!=8||val.len()!=16{return None;}
                    raw[which]=u64_at(val,8)?;
                }
                at+=val.len();
            }
            // Ignore only a provider's explicit total, never sum it.
            if name=="_Total"{continue;}
            rows.push((name,raw));
        }
        (at == all.len()).then(||(u64_at(b,16).unwrap(),rows))
    }

    pub fn engines(b: &[u8]) -> Option<(u64,Vec<(EngineInstance,u64)>)> {
        let (at,rows)=counters(b,[1],MAX_COUNTERS,4*1024*1024)?;
        let rows=rows.into_iter().map(|(name,[time])|Some((engine_instance(&name)?,time))).collect::<Option<_>>()?;
        Some((at,rows))
    }

    pub fn decode(b:&[u8])->Option<Vec<AdapterMemory>>{
        let (_, readings)=counters(b,[2,3],MAX_ROWS,MAX_ANSWER)?;
        let mut rows = BTreeMap::new();
        for (name,[dedicated,shared]) in readings {
            let (id,physical)=memory_instance(&name)?;
            let row=AdapterMemory{id,physical,dedicated,shared};
            if rows.insert((id,physical),row).is_some(){return None;}
        }
        (!rows.is_empty()).then(||rows.into_values().collect())
    }

    #[cfg(test)]
    mod tests{
        use super::*;
        fn put(b:&mut [u8],at:usize,n:u32){b[at..at+4].copy_from_slice(&n.to_le_bytes());}
        fn wide(s:&str)->Vec<u8>{s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()}
        fn names(shared:&str)->Vec<u8>{
            let mut b=vec![0;24];
            put(&mut b,4,2);put(&mut b,8,2);put(&mut b,12,24);
            let next=24+wide("Dedicated Usage").len();
            put(&mut b,16,3);put(&mut b,20,next as u32);
            b.extend(wide("Dedicated Usage"));b.extend(wide(shared));
            let n=b.len();put(&mut b,0,n as u32);b
        }
        fn answer(ids:[u32;2],rows:&[(&str,u64,u64)])->Vec<u8>{
            let mut b=vec![0;88];
            put(&mut b,4,1);put(&mut b,16,1);
            put(&mut b,52,6);put(&mut b,64,16);put(&mut b,68,2);
            put(&mut b,72,ids[0]);put(&mut b,76,ids[1]);put(&mut b,84,rows.len() as u32);
            for (i,(name,dedicated,shared)) in rows.iter().enumerate(){
                let name=wide(name);
                let size=(8+name.len()).next_multiple_of(8);
                let at=b.len();b.resize(at+size,0);
                put(&mut b,at,size as u32);put(&mut b,at+4,i as u32);
                b[at+8..at+8+name.len()].copy_from_slice(&name);
                for value in [*dedicated,*shared]{
                    b.extend(8u32.to_le_bytes());b.extend(16u32.to_le_bytes());b.extend(value.to_le_bytes());
                }
            }
            let n=b.len();put(&mut b,0,n as u32);put(&mut b,56,(n-48) as u32);put(&mut b,80,(n-80) as u32);b
        }
        #[test]
        fn engine_registration_never_accepts_another_or_unproven_counter(){
            let one=|id:u32,label:&str|{
                let mut b=vec![0;16];
                put(&mut b,4,1);put(&mut b,8,id);put(&mut b,12,16);
                b.extend(wide(label));let n=b.len();put(&mut b,0,n as u32);b
            };
            let set=wide("GPU Engine");let names=one(1,"Running Time");
            assert!(engine_registration(&set,&names,0x10100));
            assert!(engine_registration(&set,&names,0x20510500));
            assert!(!engine_registration(&set,&names,0x10000));
            assert!(!engine_registration(&set,&one(2,"Running Time"),0x10100));
            assert!(!engine_registration(&set,&one(1,"Utilization Percentage"),0x10100));
            assert!(!engine_registration(&wide("GPU Process Memory"),&names,0x10100));
        }
        #[test]
        fn name_registration_and_raw_64bit_type_must_match(){
            let set=wide("GPU Adapter Memory");
            assert!(registration(&set,&names("Shared Usage"),[0x10100;2]));
            assert!(!registration(&set,&names("Shared Budget"),[0x10100;2]));
            assert!(!registration(&set,&names("Shared Usage"),[0x10100,0x10000]));
            assert!(!registration(&wide("GPU Process Memory"),&names("Shared Usage"),[0x10100;2]));
        }
        #[test]
        fn complete_filtered_rows_preserve_exact_physical_instance_and_measured_zero(){
            let values=[("luid_0x0_0x1_phys_65536",1<<40,0),("luid_0x0_0x1_phys_0",7,8),
                ("luid_0x0_0x2_phys_0",33,44),("_Total",0,0)];
            let result=decode(&answer([2,3],&values)).unwrap();
            assert_eq!(result.len(),3);
            assert_eq!((result[1].physical,result[1].dedicated,result[1].shared),(65536,1<<40,0));
            let result=decode(&answer([3,2],&values)).unwrap();
            assert_eq!((result[1].dedicated,result[1].shared),(0,1<<40));
            assert!(decode(&answer([2,4],&values)).is_none());
        }
        #[test]
        fn incomplete_missing_or_duplicate_data_never_yields_apparent_idle(){
            let rows=[("luid_0x0_0x1_phys_0",0,8)];
            let good=answer([2,3],&rows);
            for n in 0..good.len(){assert!(decode(&good[..n]).is_none());}
            for offset in [0,4,48,52,56,64,68,76,80,84,88,good.len()-12]{
                let mut bad=good.clone();put(&mut bad,offset,u32::MAX);
                assert!(decode(&bad).is_none());
            }
            let repeated=[rows[0],rows[0]];
            assert!(decode(&answer([2,3],&repeated)).is_none());
            assert!(decode(&answer([2,3],&[("_Total",0,0)])).is_none());
        }
    }
}
