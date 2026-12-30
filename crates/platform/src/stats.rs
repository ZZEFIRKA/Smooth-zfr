//! Processor, memory, disks, network traffic. Read only while something shows them.
use std::{collections::HashMap, time::Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp,NET_LUID_LH};
#[path="stats_traffic.rs"] mod traffic_model;
#[path="stats_disk_activity.rs"] mod disk_model;
pub use disk_model::ActivityVolume;
#[path="stats_process.rs"] mod process_model;
#[path="stats_location.rs"] mod location;
pub use location::{open_location, ProcessLocation};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::*;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Disk {
    pub letter: char,
    pub label: String,
    pub free: u64,
    pub total: u64,
    /// Logical-volume activity, 0–1. None is unmeasured, not idle.
    pub busy: Option<f32>,
    /// A proved unique current mount only from the same existing Activity
    /// sample. Capacity-only reads never publish a volume identity.
    pub activity_identity:Option<ActivityVolume>,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Stats {
    /// 0–1.
    pub cpu: f32,
    /// The same collected system-time interval, but only when both counter
    /// observations establish a real monotonic measured fraction. Legacy
    /// full-mode consumers retain the existing cpu field unchanged.
    pub cpu_observed:Option<f32>,
    /// Seconds since Windows boot, sampled only with the existing statistics.
    pub uptime: Option<i64>,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disks: Vec<Disk>,
    /// Bytes per second. None is unavailable, not a measured idle connection.
    pub down: Option<f64>,
    pub up: Option<f64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub exe: String,
    /// A complete measured group total; missing is not 0% or 0 bytes.
    pub cpu: Option<f32>,
    pub memory: Option<u64>,
    pub location: Option<ProcessLocation>,
}

#[derive(Default)]
pub struct Sampler {
    cpu: (u64, u64),
    net: traffic_model::Counter,
    disk_activity: Option<DiskQuery>,
    processes: process_model::History,
}

fn ft(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}
fn measured_cpu_times() -> Option<(u64, u64)> {
    let (mut i, mut k, mut u) = Default::default();
    unsafe { GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)).ok()?; }
    // Kernel time includes idle time.
    let idle = ft(i);
    let total = ft(k).checked_add(ft(u))?;
    (total > 0 && idle <= total).then_some((idle, total))
}

impl Sampler {
    pub fn sample(&mut self) -> Stats {
        self.sample_with_disk_activity(false)
    }

    /// Ask for logical-volume activity only while the UI exposes it.
    pub fn sample_with_disk_activity(&mut self, activity: bool) -> Stats {
        self.sample_for(true, activity)
    }

    /// Capacity and activity are separate visibility demands. Activity cannot
    /// open a provider query when the disk data itself is not requested.
    pub fn sample_for(&mut self, capacity: bool, activity: bool) -> Stats {
        let activity = capacity && activity;
        // A single existing GetSystemTimes call serves both views.
        let current=measured_cpu_times();
        let cpu_observed=smooth_core::meter_model::cpu_delta(self.cpu,current);
        let (idle,total)=current.unwrap_or_default();
        let (di, dt) = (idle.saturating_sub(self.cpu.0), total.saturating_sub(self.cpu.1));
        let first = self.cpu.1 == 0;
        self.cpu = (idle, total);
        let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        unsafe {
            let _ = GlobalMemoryStatusEx(&mut m);
        }
        let rate=self.net.observe(traffic(),Instant::now());
        let (down,up)=rate.map_or((None,None),|(rx,tx)|(Some(rx),Some(tx)));
        let (mut disks, mounts) = if capacity { read_disks(activity) } else { (vec![], vec![]) };
        if activity { self.measure_disks(&mut disks, mounts); }
        else { self.clear_disk_activity(); }
        let uptime = Some((unsafe { GetTickCount64() } / 1000) as i64);
        Stats { uptime, cpu: if first || dt == 0 { 0.0 } else { 1.0 - di as f32 / dt as f32 }, cpu_observed, mem_used: m.ullTotalPhys - m.ullAvailPhys, mem_total: m.ullTotalPhys, disks, down, up }
    }

    /// Close PDH and drop every baseline when activity is no longer demanded,
    /// including when the UI stops the stats timer altogether.
    pub fn clear_disk_activity(&mut self) { self.disk_activity = None; }

    fn measure_disks(&mut self, disks: &mut [Disk], mounts: Vec<disk_model::Mount>) {
        let mounts = disk_model::unique_mounts(mounts);
        let still_mounted = |m: &[disk_model::Mount]| m.iter().all(|&(letter, id)| volume(letter) == Some(id));
        if !still_mounted(&mounts) {
            self.clear_disk_activity();
            return;
        }
        match disk_model::query_plan(self.disk_activity.as_ref().map(|q| q.mounts.as_slice()), &mounts) {
            disk_model::QueryPlan::Close => { self.clear_disk_activity(); return; }
            disk_model::QueryPlan::Open => { self.clear_disk_activity(); self.disk_activity = DiskQuery::open(mounts); }
            disk_model::QueryPlan::Continue => {}
        }
        let Some(query) = self.disk_activity.as_mut() else { return; };
        let Some(values) = query.sample() else { self.clear_disk_activity(); return; };
        // A letter changed, disappeared, or is no longer a proven fixed local
        // mount during this sample. Discard values and the entire old query.
        if !still_mounted(&query.mounts) {
            self.clear_disk_activity();
            return;
        }
        for d in disks {
            d.busy = values.iter().find(|(letter, _)| *letter == d.letter).map(|(_, value)| *value);
            d.activity_identity=disk_model::activity_volume(&query.mounts,d.letter,d.busy);
        }
    }

    pub fn clear_top(&mut self) { self.processes.clear(); }

    /// The hungriest programs, processes of one program added together. A
    /// process handle supplies timing and path for the same process, and its
    /// creation time guards against reused PIDs between samples.
    pub fn top(&mut self, n: usize, by_memory: bool) -> Vec<Process> {
        let at = Instant::now();
        let total = measured_cpu_times().map(|(_, total)| total);
        let elapsed = self.processes.elapsed(at, total);
        let mut by_exe = HashMap::<String,(process_model::Totals,Option<(u32,u64)>)>::new();
        let mut seen = HashMap::new();
        let mut buf = [0u16; 1024];
        unsafe {
            let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { self.clear_top(); return vec![]; };
            let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(snapshot, &mut e);
            while more.is_ok() {
                let pid = e.th32ProcessID;
                if let Some(p) = (pid > 4).then(|| OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()).flatten() {
                    let mut c = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
                    let memory = GetProcessMemoryInfo(p, &mut c as *mut _ as _, size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32).ok().map(|_| c.PrivateUsage as u64);
                    let (mut created, mut exit, mut kernel, mut user) = Default::default();
                    let times = GetProcessTimes(p, &mut created, &mut exit, &mut kernel, &mut user).ok()
                        .and_then(|_| process_model::Times::new(ft(created), ft(kernel), ft(user)));
                    let mut len = buf.len() as u32;
                    let raw = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).ok()
                        .and_then(|_| buf.get(..len as usize)).unwrap_or_default();
                    let exact = String::from_utf16(raw);let valid=exact.is_ok();
                    let exe=exact.unwrap_or_else(|_|String::from_utf16_lossy(raw));
                    let member=times.filter(|_|valid).map(|_|(pid,ft(created)));
                    let _ = CloseHandle(p);
                    let cpu = times.and_then(|times| {
                        seen.insert(pid, times);
                        self.processes.fraction(pid, times, elapsed)
                    });
                    if !exe.is_empty() {
                        // Every identified contributor counts: a failed member
                        // measurement cannot silently lower a reported total.
                        use std::collections::hash_map::Entry;
                        let group=match by_exe.entry(exe){
                            Entry::Vacant(e)=>e.insert((Default::default(),member)),
                            Entry::Occupied(e)=>{let g=e.into_mut();g.1=None;g},
                        };
                        group.0.add(cpu, memory);
                    }
                }
                more = Process32NextW(snapshot, &mut e);
            }
            let _ = CloseHandle(snapshot);
            if !more.as_ref().err().is_some_and(|e| e.code() == ERROR_NO_MORE_FILES.to_hresult()) {
                self.clear_top();
                return vec![];
            }
        }
        self.processes.finish(at, total, seen);
        let mut out:Vec<_>=by_exe.into_iter().collect();
        // Keep existing metric sorting. Only the displayed rows acquire a
        // small path receipt; no new process queries in the sampler.
        out.sort_by(|(a,(left,_)),(b,(right,_))|{
            let memory=right.memory.cmp(&left.memory);
            if by_memory{memory.then(a.cmp(b))}
            else{process_model::compare_cpu(right.cpu,left.cpu).then(memory).then(a.cmp(b))}
        });
        out.truncate(n);
        out.into_iter().map(|(exe,(totals,member))|{
            let measured=if by_memory{totals.memory.is_some()}else{totals.cpu.is_some()};
            let location=member.filter(|_|measured).and_then(|(pid,birth)|ProcessLocation::observed(pid,birth,&exe));
            Process{exe,cpu:totals.cpu,memory:totals.memory,location}
        }).collect()
    }
}

/// Route lookup and counters are local IP Helper reads, not an internet
/// request. Use LUID as the primary lookup key and verify route/index again
/// before accepting the sample; never sum stacked Wi-Fi/VPN interfaces.
fn traffic()->Option<traffic_model::Sample>{
    unsafe{
        let mut index=0;
        if GetBestInterface(u32::from_le_bytes([1,1,1,1]),&mut index)!=0||index==0{return None;}
        let mut luid=NET_LUID_LH::default();
        ConvertInterfaceIndexToLuid(index,&mut luid).ok().ok()?;
        let value=luid.Value;
        if value==0{return None;}
        let mut row=MIB_IF_ROW2{InterfaceLuid:luid,..Default::default()};
        GetIfEntry2(&mut row).ok().ok()?;
        let guid=row.InterfaceGuid.to_u128();
        if row.InterfaceIndex!=index||row.InterfaceLuid.Value!=value||guid==0||row.OperStatus!=IfOperStatusUp{return None;}
        let mut current=0;
        if GetBestInterface(u32::from_le_bytes([1,1,1,1]),&mut current)!=0||current!=index{return None;}
        let mut again=NET_LUID_LH::default();
        ConvertInterfaceIndexToLuid(current,&mut again).ok().ok()?;
        if again.Value!=value{return None;}
        Some(traffic_model::Sample{interface:traffic_model::Interface{luid:value,guid},rx:row.InOctets,tx:row.OutOctets})
    }
}

const DRIVE_FIXED: u32 = 3;

fn volume(letter: char) -> Option<disk_model::VolumeId> {
    let root = HSTRING::from(format!("{letter}:\\"));
    let mut name = [0u16; 64];
    unsafe {
        if GetDriveTypeW(&root) != DRIVE_FIXED { return None; }
        GetVolumeNameForVolumeMountPointW(&root, &mut name).ok()?;
    }
    disk_model::volume_id(&name)
}

pub fn disks() -> Vec<Disk> {
    read_disks(false).0
}

fn read_disks(bind_mounts: bool) -> (Vec<Disk>, Vec<disk_model::Mount>) {
    let mask = unsafe { GetLogicalDrives() };
    let mut disks = Vec::new();
    let mut mounts = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 { continue; }
        let letter = (b'A' + i as u8) as char;
        let root = HSTRING::from(format!("{letter}:\\"));
        if unsafe { GetDriveTypeW(&root) } != DRIVE_FIXED { continue; }
        let mount = bind_mounts.then(|| volume(letter)).flatten();
        let (mut free, mut total) = (0u64, 0u64);
        if unsafe { GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut total), None) }.is_err() || total == 0 {
            continue;
        }
        let mut b = [0u16; 64];
        let _ = unsafe { GetVolumeInformationW(&root, Some(&mut b), None, None, None, None) };
        disks.push(Disk { letter, label: crate::util::text(&b), free, total, busy: None, activity_identity:None });
        if let Some(id) = mount { mounts.push((letter, id)); }
    }
    (disks, mounts)
}

// PDH reads logical-volume provider counters. This deliberately does not use
// IOCTL_DISK_PERFORMANCE, which enables driver statistics on every request.
// A query belongs to the existing stats worker; none is opened for capacity.
struct DiskQuery {
    handle: PDH_HQUERY,
    mounts: Vec<disk_model::Mount>,
    counters: Vec<DiskCounter>,
}
struct DiskCounter {
    letter: char,
    handle: PDH_HCOUNTER,
    previous: Option<(disk_model::Reading, PDH_RAW_COUNTER)>,
}
impl DiskQuery {
    fn open(mounts: Vec<disk_model::Mount>) -> Option<Self> {
        let mut handle = PDH_HQUERY::default();
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut handle) } != 0 || handle.is_invalid() { return None; }
        let mut query = Self { handle, mounts, counters: Vec::new() };
        for &(letter, _) in &query.mounts {
            // Fixed ASCII drive letter from the volume enumeration, not a
            // user-supplied path, wildcard, or remote computer name.
            let path = HSTRING::from(format!(r"\LogicalDisk({letter}:)\% Idle Time"));
            let mut handle = PDH_HCOUNTER::default();
            if unsafe { PdhAddEnglishCounterW(query.handle, &path, 0, &mut handle) } == 0 && !handle.is_invalid() {
                query.counters.push(DiskCounter { letter, handle, previous: None });
            }
        }
        (!query.counters.is_empty()).then_some(query)
    }
    fn sample(&mut self) -> Option<Vec<(char, f32)>> {
        if unsafe { PdhCollectQueryData(self.handle) } != 0 { return None; }
        let at = Instant::now();
        Some(self.counters.iter_mut().filter_map(|counter| counter.sample(at).map(|v| (counter.letter, v))).collect())
    }
}
impl Drop for DiskQuery {
    fn drop(&mut self) { let _ = unsafe { PdhCloseQuery(self.handle) }; }
}
fn pdh_valid(status: u32) -> bool { matches!(status, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA) }
impl DiskCounter {
    fn sample(&mut self, at: Instant) -> Option<f32> {
        let mut raw = PDH_RAW_COUNTER::default();
        if unsafe { PdhGetRawCounterValue(self.handle, None, &mut raw) } != 0 || !pdh_valid(raw.CStatus) {
            self.previous = None;
            return None;
        }
        let now = disk_model::Reading { at, stamp: ft(raw.TimeStamp), first: raw.FirstValue, second: raw.SecondValue };
        if !now.valid() { self.previous = None; return None; }
        let (old, prior) = self.previous.replace((now, raw))?;
        if !now.follows(old) { return None; }
        // WinSDK pdh.h PDH_FMT_NOCAP100 is not projected by windows-rs
        // 0.62.2. Do not silently clamp an anomalous value to measured idle.
        const PDH_FMT_NOCAP100: u32 = 0x0000_8000;
        let mut value = PDH_FMT_COUNTERVALUE::default();
        if unsafe { PdhCalculateCounterFromRawValue(self.handle, PDH_FMT(PDH_FMT_DOUBLE.0 | PDH_FMT_NOCAP100), &raw, &prior, &mut value) } != 0
            || !pdh_valid(value.CStatus) {
            self.previous = None;
            return None;
        }
        // The API was asked for the double union member and validated above.
        let busy = disk_model::active_fraction(unsafe { value.Anonymous.doubleValue });
        if busy.is_none() { self.previous = None; }
        busy
    }
}

#[cfg(test)]
#[test]
fn no_capacity_demand_cannot_open_an_activity_query() {
    // CPU/memory/route metadata in the hosted test runner is read-only. The
    // test does not enumerate its volumes or open a disk provider query.
    let mut sampler = Sampler::default();
    let now = sampler.sample_for(false, true);
    assert!(now.disks.is_empty());
    assert!(sampler.disk_activity.is_none());
}
