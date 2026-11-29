//! Apple-style quality of service (decision 65): the threads you wait on (typing, search, the UI,
//! animation pacing) run at high QoS and *prefer* the fast cores; background work runs EcoQoS.
//!
//! - **Intel hybrid** (P + E cores): Windows reports each core's `EfficiencyClass`; the highest class
//!   is the P-cores. Interactive threads get those as their selected CPU sets — Windows' soft
//!   affinity, so a thread still runs elsewhere when the P-cores are all busy (a game).
//! - **One core type** (Ryzen 7 9700X, older Intel): there is nothing to pick between, so only the
//!   QoS is set; Windows itself puts high-QoS threads on the CPU's preferred (fastest) cores.
//! - **Background** (prewarm, browser refresh, settings index, app list, imports, update check):
//!   EcoQoS (power throttling on) — Windows runs those on E-cores and at efficient clocks.

use std::sync::OnceLock;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::*;

#[derive(Debug, Clone, Default)]
pub struct Topology {
    /// CPU-set ids of the fastest cores (empty when every core is the same kind)
    pub perf_ids: Vec<u32>,
    /// logical processors on the fastest cores
    pub perf_threads: usize,
    /// physical fastest cores
    pub perf_cores: usize,
    /// logical processors in total
    pub total: usize,
    pub hybrid: bool,
}

pub fn topology() -> &'static Topology {
    static T: OnceLock<Topology> = OnceLock::new();
    T.get_or_init(read)
}

fn read() -> Topology {
    let mut t = Topology { total: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4), ..Default::default() };
    unsafe {
        let mut len = 0u32;
        let _ = GetSystemCpuSetInformation(None, 0, &mut len, None, None);
        if len == 0 {
            return t;
        }
        // u64-aligned buffer: the records hold a u64 (AllocationTag)
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        if !GetSystemCpuSetInformation(Some(buf.as_mut_ptr() as *mut SYSTEM_CPU_SET_INFORMATION), len, &mut len, None, None).as_bool() {
            return t;
        }
        let bytes = std::slice::from_raw_parts(buf.as_ptr() as *const u8, len as usize);
        let mut sets: Vec<(u32, u8, u8, u16)> = Vec::new(); // id, efficiency class, core index, group
        let mut off = 0usize;
        while off + 8 <= bytes.len() {
            let rec = &*(bytes.as_ptr().add(off) as *const SYSTEM_CPU_SET_INFORMATION);
            let size = rec.Size as usize;
            if size == 0 || off + size > bytes.len() {
                break;
            }
            if rec.Type == CpuSetInformation {
                let c = rec.Anonymous.CpuSet;
                sets.push((c.Id, c.EfficiencyClass, c.CoreIndex, c.Group));
            }
            off += size;
        }
        if sets.is_empty() {
            return t;
        }
        t.total = sets.len();
        let max = sets.iter().map(|s| s.1).max().unwrap_or(0);
        let min = sets.iter().map(|s| s.1).min().unwrap_or(0);
        t.hybrid = max != min;
        let fast: Vec<&(u32, u8, u8, u16)> = sets.iter().filter(|s| s.1 == max).collect();
        t.perf_threads = fast.len();
        let mut cores: Vec<(u16, u8)> = fast.iter().map(|s| (s.3, s.2)).collect();
        cores.sort_unstable();
        cores.dedup();
        t.perf_cores = cores.len();
        if t.hybrid {
            t.perf_ids = fast.iter().map(|s| s.0).collect();
        }
    }
    t
}

fn throttle(on: bool) {
    unsafe {
        let st = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: if on { THREAD_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
        };
        let _ = SetThreadInformation(GetCurrentThread(), ThreadPowerThrottling, &st as *const _ as *const _, std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32);
    }
}

fn prefer_fast_cores() {
    let t = topology();
    if !t.perf_ids.is_empty() {
        unsafe {
            let _ = SetThreadSelectedCpuSets(GetCurrentThread(), &t.perf_ids);
        }
    }
}

/// The UI thread and animation pacing: high QoS, fast cores, normal priority (Windows already
/// boosts the foreground window's thread).
pub fn ui() {
    throttle(false);
    prefer_fast_cores();
}

/// Search threads (the worker and its helpers): high QoS, fast cores, a notch above normal so a
/// busy background app doesn't make typing wait.
pub fn interactive() {
    throttle(false);
    prefer_fast_cores();
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
}

/// Background work: EcoQoS (E-cores, efficient clocks). Priority is left to the caller
/// (`util::lower_thread_io_priority` also lowers disk and CPU priority).
pub fn background() {
    throttle(true);
}

/// How many extra threads the fast search pass may use (0 = search on one thread).
/// Only PCs with 4+ threads get helpers (decision 45); at most 3, never more than the fast cores.
pub fn search_helpers() -> usize {
    let t = topology();
    if t.total < 4 {
        return 0;
    }
    let fast_cores = if t.hybrid { t.perf_cores } else { (t.total / 2).max(1) };
    fast_cores.min(4).saturating_sub(1)
}

/// One line for glare.log / the self-test.
pub fn describe() -> String {
    let t = topology();
    if t.hybrid {
        format!(
            "CPU: {} P-core threads ({} cores) + {} efficient threads; search prefers the P-cores, {} search helpers",
            t.perf_threads,
            t.perf_cores,
            t.total - t.perf_threads,
            search_helpers()
        )
    } else {
        format!("CPU: {} threads, one core type: high QoS (Windows picks the preferred cores), {} search helpers", t.total, search_helpers())
    }
}
