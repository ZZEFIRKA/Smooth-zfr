//! Processor, memory, disks, network traffic. Read only while something shows them.
use std::time::Instant;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp,NET_LUID_LH};
#[path="stats_traffic.rs"] mod traffic_model;
#[path="stats_disk_activity.rs"] mod disk_model;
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
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Stats {
    /// 0–1.
    pub cpu: f32,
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
    pub cpu: f32,
    pub memory: u64,
}

#[derive(Default)]
pub struct Sampler {
    cpu: (u64, u64),
    net: traffic_model::Counter,
    disk_activity: Option<DiskQuery>,
    per_process: std::collections::HashMap<u32, u64>,
    process_total: u64,
}

fn ft(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}
fn cpu_times() -> (u64, u64) {
    let (mut i, mut k, mut u) = Default::default();
    unsafe {
        let _ = GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u));
    }
    // Kernel time includes idle time.
    (ft(i), ft(k) + ft(u))
}

impl Sampler {
    pub fn sample(&mut self) -> Stats {
        self.sample_with_disk_activity(false)
    }

    /// Ask for logical-volume activity only while the UI exposes it.
    pub fn sample_with_disk_activity(&mut self, activity: bool) -> Stats {
        let (idle, total) = cpu_times();
        let (di, dt) = (idle.saturating_sub(self.cpu.0), total.saturating_sub(self.cpu.1));
        let first = self.cpu.1 == 0;
        self.cpu = (idle, total);
        let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        unsafe {
            let _ = GlobalMemoryStatusEx(&mut m);
        }
        let rate=self.net.observe(traffic(),Instant::now());
        let (down,up)=rate.map_or((None,None),|(rx,tx)|(Some(rx),Some(tx)));
        let (mut disks, mounts) = read_disks(activity);
        if activity { self.measure_disks(&mut disks, mounts); }
        else { self.clear_disk_activity(); }
        Stats { cpu: if first || dt == 0 { 0.0 } else { 1.0 - di as f32 / dt as f32 }, mem_used: m.ullTotalPhys - m.ullAvailPhys, mem_total: m.ullTotalPhys, disks, down, up }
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
        }
    }

    /// The hungriest programs, processes of one program added together.
    pub fn top(&mut self, n: usize, by_memory: bool) -> Vec<Process> {
        let mut out: Vec<Process> = vec![];
        let mut seen = std::collections::HashMap::new();
        let (_, total) = cpu_times();
        let dt = total.saturating_sub(self.process_total).max(1);
        unsafe {
            let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
            let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(s, &mut e).is_ok();
            while more {
                let pid = e.th32ProcessID;
                if let Some(p) = (pid > 4).then(|| OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()).flatten() {
                    let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
                    let _ = GetProcessMemoryInfo(p, &mut c as *mut _ as _, size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32);
                    let (mut a, mut b, mut k, mut u) = Default::default();
                    let _ = GetProcessTimes(p, &mut a, &mut b, &mut k, &mut u);
                    let (mut buf, mut len) = ([0u16; 1024], 1024u32);
                    let exe = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).map(|_| String::from_utf16_lossy(&buf[..len as usize])).unwrap_or_default();
                    let _ = CloseHandle(p);
                    let used = ft(k) + ft(u);
                    let cpu = self.per_process.get(&pid).map_or(0.0, |old| used.saturating_sub(*old) as f32 / dt as f32);
                    seen.insert(pid, used);
                    if !exe.is_empty() {
                        match out.iter_mut().find(|o| o.exe == exe) {
                            Some(o) => {
                                o.cpu += cpu;
                                o.memory += c.PrivateUsage as u64;
                            }
                            None => out.push(Process { exe, cpu, memory: c.PrivateUsage as u64 }),
                        }
                    }
                }
                more = Process32NextW(s, &mut e).is_ok();
            }
            let _ = CloseHandle(s);
        }
        self.per_process = seen;
        self.process_total = total;
        if by_memory {
            out.sort_by_key(|p| std::cmp::Reverse(p.memory));
        } else {
            out.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)));
        }
        out.truncate(n);
        out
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
        disks.push(Disk { letter, label: crate::util::text(&b), free, total, busy: None });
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
