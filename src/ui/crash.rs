//! Crash reports: `%LOCALAPPDATA%\Glare\crashes\crash-YYYY-MM-DD_HH-MM-SS.txt` (+ a minidump for
//! real crashes). Written by `ui::guard` for every crash and every contained failure.
//!
//! A report answers "what do I fix": the first Glare function on the stack with its source line
//! (from the symbol table the release build appends to Glare.exe, see `crate::symtab`), the module
//! that crashed (driver? Windows? an overlay?), what Glare was doing, the GPU + driver version,
//! the monitors, third-party DLLs injected into Glare, settings and the end of glare.log.
//!
//! It is written in steps and flushed after each, so even if walking a broken stack fails,
//! the top of the report is already on disk.

use crate::config;
use crate::symtab::SymTab;
use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Threading::*;

pub const MAX_FRAMES: usize = 48;
const KEEP_REPORTS: usize = 10;
const KEEP_DUMPS: usize = 3;
/// contained (non-fatal) failures: at most this many reports per run
const MAX_CONTAINED: u32 = 5;

static SYSINFO: OnceLock<String> = OnceLock::new();
static SYMBOLS: OnceLock<Option<SymTab>> = OnceLock::new();
static MAIN_THREAD: AtomicIsize = AtomicIsize::new(0);
static MAIN_TID: AtomicU32 = AtomicU32::new(0);
static STARTED: OnceLock<std::time::Instant> = OnceLock::new();
static CONTAINED: AtomicU32 = AtomicU32::new(0);
static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);

pub fn dir() -> PathBuf {
    config::data_dir().join("crashes")
}

/// Call on the UI thread at start: lets a crash on another thread also show what the UI was doing.
pub fn remember_main_thread() {
    let _ = STARTED.set(std::time::Instant::now());
    unsafe {
        MAIN_TID.store(GetCurrentThreadId(), Ordering::Release);
        let mut h = HANDLE::default();
        let me = GetCurrentProcess();
        if DuplicateHandle(me, GetCurrentThread(), me, &mut h, 0, false, DUPLICATE_SAME_ACCESS).is_ok() {
            MAIN_THREAD.store(h.0 as isize, Ordering::Release);
        }
    }
}

/// Gather GPU/driver/monitor/system details once, on a background thread, so a crash report
/// never has to talk to the GPU driver while the process is falling over.
pub fn collect_system_info_later() {
    std::thread::Builder::new()
        .name("glare-sysinfo".into())
        .spawn(|| {
            crate::win::util::com_init_mta();
            let _ = SYSINFO.set(system_info());
        })
        .ok();
}

fn system_info() -> String {
    use crate::win::sysinfo;
    use std::fmt::Write as _;
    let mut s = String::new();
    let _ = writeln!(s, "Windows       : {}", sysinfo::windows_version());
    let _ = writeln!(s, "CPU           : {}", sysinfo::cpu_name());
    let _ = writeln!(s, "RAM           : {:.1} GB", sysinfo::ram_gb());
    s.push_str(&gpu_info());
    s
}

/// Every GPU with driver version, and every monitor (resolution, scaling, HDR).
fn gpu_info() -> String {
    use std::fmt::Write as _;
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::Win32::Graphics::Dxgi::*;
    use windows::Win32::UI::HiDpi::*;
    let mut s = String::new();
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            s.push_str("GPU           : (DXGI unavailable)\n");
            return s;
        };
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            let Ok(d) = a.GetDesc1() else { break };
            let name = String::from_utf16_lossy(&d.Description).trim_end_matches('\0').to_string();
            let soft = d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
            let drv = a
                .CheckInterfaceSupport(&IDXGIDevice::IID)
                .map(|v| {
                    let p = [(v >> 48) & 0xffff, (v >> 32) & 0xffff, (v >> 16) & 0xffff, v & 0xffff];
                    let full = format!("{}.{}.{}.{}", p[0], p[1], p[2], p[3]);
                    if d.VendorId == 0x10DE {
                        // NVIDIA's own numbering: last 5 digits of the last two parts, e.g. 566.14
                        let tail = format!("{}{:04}", p[2] % 10, p[3]);
                        format!("{full} (NVIDIA {}.{})", &tail[..3], &tail[3..])
                    } else {
                        full
                    }
                })
                .unwrap_or_else(|_| "unknown".into());
            let vendor = match d.VendorId {
                0x10DE => "NVIDIA",
                0x1002 | 0x1022 => "AMD",
                0x8086 => "Intel",
                0x1414 => "Microsoft",
                _ => "other",
            };
            let _ = writeln!(
                s,
                "GPU {i}         : {name} [{vendor} {:04X}:{:04X}], {:.0} GB, driver {drv}{}",
                d.VendorId,
                d.DeviceId,
                d.DedicatedVideoMemory as f64 / 1_073_741_824.0,
                if soft { " (software)" } else if i == 0 { "  <- Glare draws here" } else { "" }
            );
            let mut o = 0;
            while let Ok(out) = a.EnumOutputs(o) {
                o += 1;
                if let Ok(o6) = out.cast::<IDXGIOutput6>() {
                    if let Ok(od) = o6.GetDesc1() {
                        let r = od.DesktopCoordinates;
                        let (mut dx, mut dy) = (96u32, 96u32);
                        let _ = GetDpiForMonitor(od.Monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
                        let hdr = od.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
                        let _ = writeln!(
                            s,
                            "  monitor     : {}x{} at ({}, {}), scale {}%, {} bit{}",
                            r.right - r.left,
                            r.bottom - r.top,
                            r.left,
                            r.top,
                            dx * 100 / 96,
                            od.BitsPerColor,
                            if hdr { ", HDR on" } else { "" }
                        );
                    }
                }
            }
            i += 1;
        }
    }
    s
}

fn symbols() -> Option<&'static SymTab> {
    SYMBOLS.get_or_init(|| std::env::current_exe().ok().and_then(|p| SymTab::read_from(&p))).as_ref()
}

// ------------------------------------------------------------------ stacks

#[repr(C, align(16))]
struct AlignedContext(CONTEXT);

/// Walk a thread's stack from a register context (x64 unwind data; no symbols needed).
#[cfg(target_arch = "x86_64")]
fn walk(start: &CONTEXT) -> Vec<usize> {
    let mut frames = Vec::with_capacity(MAX_FRAMES);
    let mut ctx = AlignedContext(*start);
    unsafe {
        let me = GetCurrentProcess();
        while frames.len() < MAX_FRAMES {
            let pc = ctx.0.Rip;
            if pc == 0 {
                break;
            }
            frames.push(pc as usize);
            let sp = ctx.0.Rsp;
            let mut base = 0u64;
            let f = RtlLookupFunctionEntry(pc, &mut base, None);
            if f.is_null() {
                // leaf function: the return address is on top of the stack (read safely)
                let mut ret = 0u64;
                if ReadProcessMemory(me, sp as *const _, &mut ret as *mut u64 as *mut _, 8, None).is_err() {
                    break;
                }
                ctx.0.Rip = ret;
                ctx.0.Rsp = sp + 8;
            } else {
                let mut handler_data = std::ptr::null_mut();
                let mut frame = 0u64;
                RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, pc, f, &mut ctx.0, &mut handler_data, &mut frame, None);
            }
            if ctx.0.Rsp <= sp && ctx.0.Rip == pc {
                break; // no progress: corrupt stack
            }
        }
    }
    frames
}

#[cfg(not(target_arch = "x86_64"))]
fn walk(_start: &CONTEXT) -> Vec<usize> {
    Vec::new()
}

/// The stack where an exception happened.
///
/// # Safety
/// `info` must be the pointer the exception filter received (or null).
pub unsafe fn stack_of(info: *const EXCEPTION_POINTERS) -> Vec<usize> {
    unsafe {
        match info.as_ref().and_then(|i| i.ContextRecord.as_ref()) {
            Some(ctx) => walk(ctx),
            None => Vec::new(),
        }
    }
}

/// The current thread's stack (panics).
pub fn stack_here() -> Vec<usize> {
    let mut buf = [std::ptr::null_mut(); MAX_FRAMES];
    let n = unsafe { RtlCaptureStackBackTrace(1, &mut buf, None) } as usize;
    buf[..n].iter().map(|p| *p as usize).collect()
}

/// The UI thread's stack, when the crash happened on another thread.
fn main_thread_stack() -> Option<Vec<usize>> {
    let h = MAIN_THREAD.load(Ordering::Acquire);
    if h == 0 || unsafe { GetCurrentThreadId() } == MAIN_TID.load(Ordering::Acquire) {
        return None;
    }
    let h = HANDLE(h as _);
    unsafe {
        if SuspendThread(h) == u32::MAX {
            return None;
        }
        let mut ctx = AlignedContext(std::mem::zeroed());
        ctx.0.ContextFlags = CONTEXT_FULL_AMD64;
        let ok = GetThreadContext(h, &mut ctx.0).is_ok();
        // walk while it's still stopped (the walk itself doesn't allocate beyond its Vec)
        let frames = if ok { Some(walk(&ctx.0)) } else { None };
        ResumeThread(h);
        frames
    }
}

/// (module file name, module path, base address) for an address.
fn module_of(addr: usize) -> Option<(String, String, usize)> {
    unsafe {
        let mut h = HMODULE::default();
        let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        GetModuleHandleExW(flags, PCWSTR(addr as *const u16), &mut h).ok()?;
        let mut buf = [0u16; 520];
        let n = GetModuleFileNameW(Some(h), &mut buf) as usize;
        let path = String::from_utf16_lossy(&buf[..n]);
        let name = path.rsplit('\\').next().unwrap_or(&path).to_string();
        Some((name, path, h.0 as usize))
    }
}

/// The address is in Glare's own code (glare.exe), not a DLL.
pub fn in_glare(addr: usize) -> bool {
    module_of(addr).map(|(_, _, base)| base == own_base()).unwrap_or(false)
}

fn own_base() -> usize {
    unsafe { GetModuleHandleW(None).map(|h| h.0 as usize).unwrap_or(0) }
}

/// One stack line: "glare.exe+0x1A2B3  glare::ui::app::App::render +0x45  (src\ui\app.rs:1712)".
/// `ret`: a return address (all frames but the first): look up the call instruction before it.
pub fn describe(addr: usize, ret: bool) -> (String, Option<String>) {
    let Some((name, _, base)) = module_of(addr) else { return (format!("0x{addr:X}"), None) };
    let at = format!("{name}+0x{:X}", addr - base);
    if base == own_base() {
        if let Some(t) = symbols() {
            let rva = (addr - base - usize::from(ret)) as u32;
            if let Some(h) = t.lookup(rva) {
                let place = h.file.map(|f| format!("{f}:{}", h.line));
                let sym = format!("{} +0x{:X}{}", h.function, h.offset + u32::from(ret), place.as_ref().map(|p| format!("  ({p})")).unwrap_or_default());
                return (format!("{at:<26} {sym}"), Some(format!("{}{}", h.function, place.map(|p| format!(" ({p})")).unwrap_or_default())));
            }
        }
    }
    (at, None)
}

fn module_kind(name: &str, path: &str) -> &'static str {
    let n = name.to_lowercase();
    let p = path.to_lowercase();
    let windir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()).to_lowercase();
    match n.as_str() {
        x if x.starts_with("nvwgf2um") || x.starts_with("nvd3dum") || x.starts_with("nvldumd") || x.starts_with("nvoglv") || x.starts_with("nvgpucomp") => "NVIDIA graphics driver",
        x if x.starts_with("atidxx") || x.starts_with("amdxx") || x.starts_with("aticfx") || x.starts_with("amdxc") || x.starts_with("amdihk") => "AMD graphics driver",
        x if x.starts_with("igd10") || x.starts_with("igd12") || x.starts_with("igdumd") || x.starts_with("igc64") => "Intel graphics driver",
        "d3d11.dll" | "dxgi.dll" | "d3d10warp.dll" | "d3d11on12.dll" | "d2d1.dll" | "dwrite.dll" | "dcomp.dll" | "d3dcompiler_47.dll" => "Windows graphics",
        "windows.graphics.capture.dll" | "graphicscapture.dll" => "Windows screen capture (live glass)",
        "glare.exe" => "Glare itself",
        "ntdll.dll" | "kernelbase.dll" | "kernel32.dll" | "ucrtbase.dll" | "vcruntime140.dll" | "msvcrt.dll" => "Windows core",
        _ if p.starts_with(&windir) => "a Windows component",
        _ => "a third-party DLL (overlay/hook?)",
    }
}

/// DLLs from outside Windows loaded into Glare: overlays and hooks (NVIDIA overlay, Discord,
/// RivaTuner/Afterburner, Overwolf, Steam…) inject into Direct3D apps and can crash them.
fn injected_modules() -> Vec<String> {
    use windows::Win32::System::ProcessStatus::*;
    let windir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()).to_lowercase();
    let me = std::env::current_exe().ok().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut out = Vec::new();
    unsafe {
        let mut mods = [HMODULE::default(); 512];
        let mut needed = 0u32;
        if EnumProcessModules(GetCurrentProcess(), mods.as_mut_ptr(), std::mem::size_of_val(&mods) as u32, &mut needed).is_err() {
            return out;
        }
        let n = (needed as usize / std::mem::size_of::<HMODULE>()).min(mods.len());
        for m in &mods[..n] {
            let mut buf = [0u16; 520];
            let len = GetModuleFileNameW(Some(*m), &mut buf) as usize;
            let path = String::from_utf16_lossy(&buf[..len]);
            let lower = path.to_lowercase();
            if !lower.starts_with(&windir) && lower != me && !path.is_empty() {
                out.push(path);
            }
        }
    }
    out
}

// ------------------------------------------------------------------ the report

pub struct Report<'a> {
    /// ended Glare (true) or was contained and Glare kept running (false)
    pub fatal: bool,
    /// "exception 0xC0000005 (access violation)" / "panic: index out of bounds"
    pub error: String,
    /// extra detail lines (access violation address, panic location)
    pub detail: String,
    pub stage: &'a str,
    pub area: Option<&'a str>,
    /// panics: the exact source location Rust reported ("src\ui\app.rs:1712:9")
    pub location: Option<&'a str>,
    pub thread: String,
    pub graphics: String,
    pub restarting: bool,
}

fn stage_text(stage: &str) -> &'static str {
    match stage {
        "gfx:init" => "creating the graphics (Direct3D / DirectComposition)",
        "show" => "opening the bar",
        "live:start" => "starting live screen capture (full glass)",
        "draw:full" => "drawing the bar with full live glass",
        "draw:lite" => "drawing the bar (lite glass)",
        "live:frame" => "using a captured screen frame",
        "live:active" => "live capture was running (its frames arrive on a Windows thread)",
        "" => "not in a graphics step",
        _ => "",
    }
}

fn hints(kind: &str, first_glare: &Option<String>, r: &Report, injected: &[String]) -> Vec<String> {
    let mut h = Vec::new();
    match kind {
        "NVIDIA graphics driver" | "AMD graphics driver" | "Intel graphics driver" => {
            h.push(format!("The crash is inside the {kind}. Most often Glare handed Direct3D something at the wrong time or from the wrong thread; sometimes it's a driver bug."));
            h.push("Fix in Glare: look at the first Glare frame below; that call into Direct3D/DXGI is what the driver choked on.".into());
            h.push("Also try: update the GPU driver (version below). Glare has already stepped its graphics down.".into());
        }
        "Windows graphics" => h.push("Windows' graphics stack rejected a call. The first Glare frame below is the call to fix (wrong size, released object, wrong thread).".into()),
        "Windows screen capture (live glass)" => h.push("Live screen capture crashed. Glare switches live glass off after this; the first Glare frame shows how it was used.".into()),
        "Glare itself" => h.push("A bug in Glare's own code: the function and line below are where to fix it.".into()),
        "Windows core" => h.push("The error was raised inside Windows on Glare's behalf; the cause is the first Glare frame below.".into()),
        "a third-party DLL (overlay/hook?)" => h.push("The crash is in a DLL that is neither Windows nor Glare: usually an overlay or hook (NVIDIA overlay, Discord, RivaTuner/MSI Afterburner, Overwolf, Steam). Exclude Glare in that program or turn its overlay off.".into()),
        _ => {}
    }
    if r.error.starts_with("panic") {
        h.push("A Rust panic: the message and location say what went wrong; the stack shows how Glare got there.".into());
    }
    if first_glare.is_none() && !r.fatal {
        h.push("No Glare frame resolved: the build has no symbol table (dev build) or the crash was outside Glare's code.".into());
    }
    if !injected.is_empty() && kind != "Glare itself" {
        h.push(format!("{} third-party DLL(s) are loaded into Glare (list below); overlays are a common cause of Direct3D crashes.", injected.len()));
    }
    h
}

fn timestamp() -> (String, String) {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    (
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond),
        format!("{:04}-{:02}-{:02}_{:02}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond),
    )
}

fn log_tail(lines: usize) -> Vec<String> {
    let text = std::fs::read_to_string(config::data_dir().join("glare.log")).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].iter().map(|s| s.to_string()).collect()
}

/// Contained failures: one report per place per run, and only a few per run.
pub fn should_report_contained(key: &str) -> bool {
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = g.get_or_insert_with(HashSet::new);
    if !seen.insert(key.to_string()) {
        return false;
    }
    CONTAINED.fetch_add(1, Ordering::AcqRel) < MAX_CONTAINED
}

/// Write the report (and for real crashes a minidump). Returns the report path.
pub fn write(r: &Report, stack: &[usize], exc: Option<*const EXCEPTION_POINTERS>) -> Option<PathBuf> {
    let dir = dir();
    std::fs::create_dir_all(&dir).ok()?;
    let (when, stamp) = timestamp();
    let mut path = dir.join(format!("crash-{stamp}.txt"));
    let mut k = 2;
    while path.exists() {
        path = dir.join(format!("crash-{stamp}-{k}.txt"));
        k += 1;
    }
    let mut f = std::fs::File::create(&path).ok()?;

    // the crashing module and the first frame in Glare's code: the two things to look at
    let top = stack.first().copied().unwrap_or(0);
    let (top_name, top_path) = module_of(top).map(|(n, p, _)| (n, p)).unwrap_or_else(|| ("unknown".into(), String::new()));
    let kind = module_kind(&top_name, &top_path);
    let described: Vec<(String, Option<String>)> = stack.iter().enumerate().map(|(i, a)| describe(*a, i > 0)).collect();
    // the crash/panic handling itself is on the stack too: skip it
    let machinery = ["glare::ui::guard::install", "glare::ui::guard::on_", "glare::ui::guard::contained", "glare::ui::crash::", "glare::catch::"];
    let first_glare = described.iter().find_map(|(_, g)| g.clone().filter(|s| s.starts_with("glare::") && !machinery.iter().any(|m| s.starts_with(m))));
    let first_any = described.iter().find_map(|(_, g)| g.clone());
    let up = STARTED.get().map(|t| t.elapsed().as_secs()).unwrap_or(0);

    let _ = writeln!(f, "Glare crash report");
    let _ = writeln!(f, "==================");
    let _ = writeln!(
        f,
        "What happened : {}",
        if r.fatal {
            if r.restarting { "Glare crashed and restarted itself" } else { "Glare crashed" }
        } else {
            "a part of Glare failed; Glare caught it and kept running"
        }
    );
    let _ = writeln!(f, "When          : {when} (Glare had been running {up} s)");
    let _ = writeln!(f, "Version       : {}", crate::win::update::version());
    // a panic in Glare's own code knows its exact line; otherwise the first Glare frame
    let own_location = r.location.filter(|l| l.starts_with("src")).map(|l| match &first_glare {
        Some(g) => format!("{l}  (in {})", g.split(" (").next().unwrap_or(g)),
        None => l.to_string(),
    });
    let fix_here = own_location.or(first_glare.clone()).or(first_any.clone()).unwrap_or_else(|| "(no Glare function on the stack — see below)".into());
    let _ = writeln!(f, "Fix here      : {fix_here}");
    let _ = writeln!(f, "Crashed in    : {} ({kind})", describe(top, false).0);
    let _ = writeln!(f, "Error         : {}", r.error);
    if !r.detail.is_empty() {
        for l in r.detail.lines() {
            let _ = writeln!(f, "                {l}");
        }
    }
    if let Some(a) = r.area {
        let _ = writeln!(f, "Part          : {a}");
    }
    let _ = writeln!(f, "Doing         : {}{}", if r.stage.is_empty() { "-" } else { r.stage }, match stage_text(r.stage) {
        "" => String::new(),
        t => format!(" — {t}"),
    });
    let _ = writeln!(f, "Thread        : {}", r.thread);
    let _ = writeln!(f, "Graphics      : {}", r.graphics);
    let _ = f.flush();

    let injected = injected_modules();
    let _ = writeln!(f, "\nWhat this points to\n-------------------");
    for h in hints(kind, &first_glare, r, &injected) {
        let _ = writeln!(f, "- {h}");
    }

    let _ = writeln!(f, "\nStack of the {} thread\n{}", if r.fatal { "crashing" } else { "failing" }, "-".repeat(30));
    if stack.is_empty() {
        let _ = writeln!(f, "  (no stack)");
    }
    for (i, (line, _)) in described.iter().enumerate() {
        let _ = writeln!(f, "  #{i:<2} {line}");
    }
    let _ = f.flush();

    if r.fatal {
        if let Some(main) = main_thread_stack() {
            let _ = writeln!(f, "\nStack of the UI thread at that moment\n-------------------------------------");
            for (i, a) in main.iter().enumerate() {
                let _ = writeln!(f, "  #{i:<2} {}", describe(*a, i > 0).0);
            }
            let _ = f.flush();
        }
    }

    let _ = writeln!(f, "\nSystem\n------");
    match SYSINFO.get() {
        Some(s) => {
            let _ = write!(f, "{s}");
        }
        None => {
            let _ = writeln!(f, "Windows       : {}", crate::win::sysinfo::windows_version());
            let _ = writeln!(f, "(GPU details were still being collected when this happened)");
        }
    }
    let _ = writeln!(f, "Symbols       : {}", symbols().map(|t| format!("{} functions in Glare.exe", t.function_count())).unwrap_or_else(|| "none (dev build)".into()));

    let _ = writeln!(f, "\nThird-party DLLs loaded into Glare\n----------------------------------");
    if injected.is_empty() {
        let _ = writeln!(f, "  (none)");
    }
    for m in &injected {
        let _ = writeln!(f, "  {m}");
    }

    let _ = writeln!(f, "\nSettings\n--------");
    let settings = std::fs::read_to_string(config::Config::path()).unwrap_or_else(|_| "(no settings file)".into());
    let _ = writeln!(f, "{}", settings.trim());

    let _ = writeln!(f, "\nLast lines of glare.log\n-----------------------");
    for l in log_tail(40) {
        let _ = writeln!(f, "  {l}");
    }
    let _ = f.flush();

    if r.fatal {
        let dmp = path.with_extension("dmp");
        if write_minidump(&dmp, exc) {
            let _ = writeln!(
                f,
                "\nMinidump      : {}\n                (open in Visual Studio or WinDbg with glare.pdb from the same release)",
                dmp.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
            );
        }
    }
    drop(f);
    prune(&dir);
    Some(path)
}

fn write_minidump(path: &std::path::Path, exc: Option<*const EXCEPTION_POINTERS>) -> bool {
    use std::os::windows::io::AsRawHandle;
    let Ok(file) = std::fs::File::create(path) else { return false };
    unsafe {
        let info = exc.map(|e| MINIDUMP_EXCEPTION_INFORMATION { ThreadId: GetCurrentThreadId(), ExceptionPointers: e as *mut _, ClientPointers: false.into() });
        let ty = MINIDUMP_TYPE(MiniDumpNormal.0 | MiniDumpWithThreadInfo.0 | MiniDumpWithUnloadedModules.0);
        MiniDumpWriteDump(
            GetCurrentProcess(),
            GetCurrentProcessId(),
            HANDLE(file.as_raw_handle() as _),
            ty,
            info.as_ref().map(|i| i as *const _),
            None,
            None,
        )
        .is_ok()
    }
}

/// Keep the newest reports and dumps.
fn prune(dir: &std::path::Path) {
    for (ext, keep) in [("txt", KEEP_REPORTS), ("dmp", KEEP_DUMPS)] {
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().map(|e| e == ext).unwrap_or(false))
            .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
            .collect();
        files.sort_by_key(|f| std::cmp::Reverse(f.0));
        for (_, p) in files.into_iter().skip(keep) {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Newest report, if any.
pub fn latest() -> Option<PathBuf> {
    std::fs::read_dir(dir())
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|e| e == "txt").unwrap_or(false))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p)
}

pub fn count() -> usize {
    std::fs::read_dir(dir()).map(|d| d.flatten().filter(|e| e.path().extension().map(|x| x == "txt").unwrap_or(false)).count()).unwrap_or(0)
}

/// Access-violation detail from an exception record.
///
/// # Safety
/// `info` must be the pointer the exception filter received (or null).
pub unsafe fn exception_detail(info: *const EXCEPTION_POINTERS) -> String {
    unsafe {
        let Some(rec) = info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) else { return String::new() };
        let code = rec.ExceptionCode.0 as u32;
        if (code == 0xC000_0005 || code == 0xC000_0006) && rec.NumberParameters >= 2 {
            let op = match rec.ExceptionInformation[0] {
                0 => "reading",
                1 => "writing",
                8 => "executing",
                _ => "accessing",
            };
            let addr = rec.ExceptionInformation[1];
            let null = if addr < 0x10000 { " (a null pointer)" } else { "" };
            return format!("{op} address 0x{addr:X}{null}");
        }
        String::new()
    }
}

pub fn thread_name() -> String {
    let t = std::thread::current();
    let main = unsafe { GetCurrentThreadId() } == MAIN_TID.load(Ordering::Acquire);
    match t.name() {
        _ if main => "UI thread (main)".into(),
        Some(n) => format!("{n} (Glare thread)"),
        None => format!("thread {} — not started by Glare (e.g. a Windows/driver worker)", unsafe { GetCurrentThreadId() }),
    }
}
