//! Passive WDDM counters and DXGI metadata, scoped to visible GPU islands.
use crate::counters::Counters;
use smooth_core::gpu::{Adapter, Choice, Selection, selected};
use smooth_core::gpu_metrics::{AdapterId, Counter, Inventory, MAX_ADAPTERS, Sampler, memory_wire};
use std::collections::{BTreeMap, BTreeSet};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, FILETIME};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::{Performance::*, Threading::*};
use windows::core::{GUID, PCWSTR};

const ENGINES: GUID = GUID::from_u128(0x978c167d_4764_4d9c_9824_14747351dc81);
const MEMORY: GUID = GUID::from_u128(0xbe2139c7_ab81_424d_b107_d87f7c9322ac);

#[derive(Clone, Debug)]
pub struct Card {
    pub id: AdapterId,
    pub key: Adapter,
    pub name: String,
    pub load: Option<f32>,
    pub memory: Option<(u64, u64)>,
}

#[derive(Default)]
pub struct Reading {
    pub cards: Vec<Card>,
    pub shown: Option<AdapterId>,
    pub top: Vec<(String, f32)>,
}
impl Reading {
    pub fn chosen(&self) -> Option<&Card> {
        self.cards.iter().find(|card| Some(card.id) == self.shown)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Demand {
    pub selected: Selection,
    pub details: bool,
}

fn inventory(f: &IDXGIFactory1, epoch: u64) -> Option<(Inventory, Vec<Card>)> {
    let (mut raw, mut cards) = (Vec::new(), Vec::new());
    for i in 0..=MAX_ADAPTERS {
        let adapter = match unsafe { f.EnumAdapters1(i as u32) } {
            Ok(adapter) if i < MAX_ADAPTERS => adapter,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => return Some((Inventory::new(epoch, true, &raw)?, cards)),
            _ => return None,
        };
        let d = unsafe { adapter.GetDesc1().ok()? };
        let id = AdapterId::from_windows(d.AdapterLuid.HighPart, d.AdapterLuid.LowPart)?;
        let software = d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
        raw.push((id, software));
        if !software {
            cards.push(Card { id, key: Adapter([d.VendorId, d.DeviceId, d.SubSysId, d.Revision]), name: crate::util::text(&d.Description).trim().into(), load: None, memory: None });
        }
    }
    None
}

fn registration(request: PerfRegInfoType) -> Option<Vec<u8>> {
    let mut buffer = vec![0; 8192];
    let mut length = 0;
    let result = unsafe { PerfQueryCounterSetRegistrationInfo(PCWSTR::null(), &MEMORY, request, 0x0409, Some(&mut buffer), &mut length) };
    (result == ERROR_SUCCESS.0 && length as usize <= buffer.len()).then(|| {
        buffer.truncate(length as usize);
        buffer
    })
}
fn memory_query() -> Option<Counters> {
    let set = registration(PERF_REG_COUNTERSET_NAME_STRING)?;
    let names = registration(PERF_REG_COUNTER_NAME_STRINGS)?;
    let counters = registration(PERF_REG_COUNTERSET_STRUCT)?;
    let word = |offset: usize| Some(u32::from_le_bytes(counters.get(offset..offset + 4)?.try_into().ok()?));
    let n: usize = word(24)?.try_into().ok()?;
    let size = size_of::<PERF_COUNTER_REG_INFO>();
    let header = size_of::<PERF_COUNTERSET_REG_INFO>();
    if n > 64 || header + n * size != counters.len() {
        return None;
    }
    let mut types = [0; 2];
    for i in 0..n {
        let at = header + i * size;
        if let Some(slot) = [2, 3].iter().position(|&id| word(at) == Some(id)) {
            if types[slot] != 0 {
                return None;
            }
            types[slot] = word(at + 4)?;
        }
    }
    memory_wire::registration(&set, &names, types).then(|| Counters::open(MEMORY, "*")).flatten()
}

fn birth(pid: u32) -> Option<u64> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut created, mut exit, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let result = GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user);
        let _ = CloseHandle(handle);
        result.ok()?;
        if exit.dwLowDateTime != 0 || exit.dwHighDateTime != 0 {
            return None;
        }
        Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }
}

/// All handles and identity evidence are retired when the UI lease changes.
#[derive(Default)]
pub struct Cards {
    factory: Option<IDXGIFactory1>,
    catalog: Option<(Inventory, Vec<Card>)>,
    epoch: u64,
    engines: Option<Counters>,
    memory: Option<Counters>,
    tried_counters: bool,
    pids: BTreeSet<u32>,
    sampler: Sampler,
    choice: Choice,
}
impl Cards {
    pub fn sample(&mut self, lease: u64, demand: Demand, live: impl Fn() -> bool) -> Reading {
        if !live() {
            return Reading::default();
        }
        if self.factory.as_ref().is_none_or(|f| !unsafe { f.IsCurrent().as_bool() }) {
            self.epoch = self.epoch.wrapping_add(1).max(1);
            self.factory = unsafe { CreateDXGIFactory1().ok() };
            self.catalog = self.factory.as_ref().and_then(|f| inventory(f, self.epoch));
            if self.catalog.is_none() {
                self.factory = None;
            }
            self.sampler.clear();
            self.pids.clear();
        }
        let Some((inventory, mut cards)) = self.catalog.clone() else {
            return Reading::default();
        };
        if cards.is_empty() || !live() {
            return Reading::default();
        }
        if !self.tried_counters {
            self.tried_counters = true;
            self.engines = Counters::open(ENGINES, "*");
            self.memory = memory_query();
        }
        let births: BTreeMap<_, _> = self.pids.iter().filter_map(|&pid| Some((pid, birth(pid)?))).collect();
        let data = self.engines.as_mut().filter(|_| live()).and_then(|q| memory_wire::engines(q.read(4 * 1024 * 1024)?));
        let mut denied = BTreeSet::new();
        let load = if let Some((at, rows)) = data {
            self.pids = rows.iter().filter(|(e, _)| inventory.exact(e.engine.adapter)).map(|(e, _)| e.pid).collect();
            let after: BTreeMap<_, _> = self.pids.iter().filter_map(|&pid| Some((pid, birth(pid)?))).collect();
            let mut counters = Vec::new();
            for (e, time) in rows.into_iter().filter(|(e, _)| inventory.exact(e.engine.adapter)) {
                let row = births.get(&e.pid).filter(|b| after.get(&e.pid) == Some(*b)).and_then(|&born| Counter::with_process_birth(e, e.pid, born, time));
                if let Some(row) = row {
                    counters.push(row);
                } else {
                    denied.insert(e.engine.adapter);
                }
            }
            self.sampler.observe(lease, at, &inventory, true, &counters)
        } else {
            self.sampler.clear();
            self.pids.clear();
            Default::default()
        };
        let memory = self.memory.as_mut().filter(|_| live()).and_then(|q| memory_wire::decode(q.read(memory_wire::MAX_ANSWER)?));
        for card in &mut cards {
            card.load = load.busiest(card.id).filter(|_| !denied.contains(&card.id)).map(|p| f32::from(p) / 1000.0);
            if let Some(rows) = &memory {
                let mut matching = rows.iter().filter(|row| row.id == card.id);
                if let Some(row) = matching.next().filter(|_| matching.next().is_none()) {
                    card.memory = Some((row.dedicated, row.shared));
                }
            }
        }
        let all: Vec<_> = cards.iter().map(|card| (card.id.raw(), card.load.unwrap_or_default())).collect();
        let automatic = self.choice.next(&all).and_then(|id| cards.iter().find(|c| c.id.raw() == id)).map(|card| card.id);
        let shown = selected(demand.selected, automatic, cards.iter().map(|card| (card.key, card.id)));
        let mut top = Vec::new();
        if let Some(id) = shown.filter(|id| demand.details && !denied.contains(id) && live()) {
            let mut apps = BTreeMap::<String, Vec<(u32, u64)>>::new();
            for (pid, born) in load.processes(id) {
                if let Some(path) = crate::util::process_path(pid).filter(|_| birth(pid) == Some(born)) {
                    apps.entry(path).or_default().push((pid, born));
                }
            }
            top.extend(apps.into_iter().map(|(path, pids)| (path, load.program(id, &pids))));
            top.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            top.truncate(6);
        }
        Reading { cards, shown, top }
    }
}
