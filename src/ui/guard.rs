//! Crash safety for the renderer (see `crate::adapt` and docs/adr/0005-adaptive-graphics.md).
//!
//! - Every crash, a Rust panic or a native exception (e.g. inside a GPU driver), is written to
//!   glare.log with the module, offset and the stage Glare was in.
//! - Risky graphics stages leave a small breadcrumb file until they have worked once in this
//!   process. If Glare dies inside one, even in a way no handler sees, the next start finds it.
//! - A crash in a graphics stage steps the graphics level down one notch (live glass → snapshot
//!   glass → lite → software) and Glare restarts itself once, so Alt+Space keeps working.

use crate::adapt::{GraphicsState, Level};
use crate::config;
use crate::ui::app::log;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::OnceLock;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::LibraryLoader::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Stage {
    Idle = 0,
    GfxInit = 1,
    Show = 2,
    LiveStart = 3,
    DrawFull = 4,
    DrawLite = 5,
    LiveFrame = 6,
}

const STAGES: usize = 7;

impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Stage::Idle => "",
            Stage::GfxInit => "gfx:init",
            Stage::Show => "show",
            Stage::LiveStart => "live:start",
            Stage::DrawFull => "draw:full",
            Stage::DrawLite => "draw:lite",
            Stage::LiveFrame => "live:frame",
        }
    }

    fn from_u8(v: u8) -> Stage {
        match v {
            1 => Stage::GfxInit,
            2 => Stage::Show,
            3 => Stage::LiveStart,
            4 => Stage::DrawFull,
            5 => Stage::DrawLite,
            6 => Stage::LiveFrame,
            _ => Stage::Idle,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Opts {
    /// restart Glare after a crash (the real app; not the self-test)
    pub restart: bool,
    /// no Windows crash dialog / report (CI crash test)
    pub quiet: bool,
}

static OPTS: OnceLock<Opts> = OnceLock::new();
static STATE: Mutex<Option<GraphicsState>> = Mutex::new(None);
static STAGE: AtomicU8 = AtomicU8::new(0);
static VERIFIED: [AtomicBool; STAGES] = [const { AtomicBool::new(false) }; STAGES];
/// live capture is running (its frames arrive on a Windows worker thread)
static LIVE: AtomicBool = AtomicBool::new(false);
static LIVE_VERIFIED: AtomicBool = AtomicBool::new(false);
static HANDLING: AtomicBool = AtomicBool::new(false);
static MAIN_THREAD: OnceLock<std::thread::ThreadId> = OnceLock::new();

fn state_path() -> std::path::PathBuf {
    config::data_dir().join("graphics.json")
}
fn stage_path() -> std::path::PathBuf {
    config::data_dir().join("stage")
}
fn live_path() -> std::path::PathBuf {
    config::data_dir().join("stage-live")
}

fn load_file() -> GraphicsState {
    std::fs::read_to_string(state_path()).map(|s| GraphicsState::from_json(&s)).unwrap_or_default()
}

fn save_file(s: &GraphicsState) {
    let _ = std::fs::create_dir_all(config::data_dir());
    let _ = std::fs::write(state_path(), s.to_json());
}

fn build() -> u32 {
    crate::win::update::BUILD
}

/// Panic hook + native crash handler. Call first thing in `main`.
pub fn install(opts: Opts) {
    let _ = OPTS.set(opts);
    let _ = MAIN_THREAD.set(std::thread::current().id());
    std::panic::set_hook(Box::new(|info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".into());
        let at = info.location().map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
        let t = std::thread::current();
        let main = MAIN_THREAD.get() == Some(&t.id());
        // release builds use panic = "abort": any panic ends the whole process
        let fatal = main || cfg!(panic = "abort");
        let who = if main { "main thread".to_string() } else { format!("thread {}", t.name().unwrap_or("?")) };
        if fatal {
            on_crash(&format!("panic on {who}: {msg}{at}"));
        } else {
            log(&format!("panic on {who} (thread ended, Glare keeps running): {msg}{at}"));
        }
    }));
    unsafe {
        let _ = SetUnhandledExceptionFilter(Some(on_exception));
        if opts.quiet {
            SetErrorMode(SEM_NOGPFAULTERRORBOX | SEM_FAILCRITICALERRORS);
        }
    }
}

unsafe extern "system" fn on_exception(info: *const EXCEPTION_POINTERS) -> i32 {
    let (code, addr) = unsafe {
        match info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) {
            Some(r) => (r.ExceptionCode.0 as u32, r.ExceptionAddress as usize),
            None => (0, 0),
        }
    };
    let what = match code {
        0xC000_0005 => " (access violation)",
        0xC000_00FD => " (stack overflow)",
        0xC000_0409 => " (fail-fast)",
        0xC000_001D => " (illegal instruction)",
        _ => "",
    };
    on_crash(&format!("exception 0x{code:08X}{what} at {}", module_at(addr)));
    if OPTS.get().map(|o| o.quiet).unwrap_or(false) {
        1 // EXCEPTION_EXECUTE_HANDLER: end quietly, no Windows report
    } else {
        0 // EXCEPTION_CONTINUE_SEARCH: Windows still records its crash report
    }
}

/// "nvwgf2umx.dll+0x1A2B3C"
fn module_at(addr: usize) -> String {
    if addr == 0 {
        return "unknown address".into();
    }
    unsafe {
        let mut h = HMODULE::default();
        let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        if GetModuleHandleExW(flags, windows::core::PCWSTR(addr as *const u16), &mut h).is_ok() {
            let mut buf = [0u16; 260];
            let n = GetModuleFileNameW(Some(h), &mut buf) as usize;
            let path = String::from_utf16_lossy(&buf[..n]);
            let name = path.rsplit('\\').next().unwrap_or(&path).to_string();
            return format!("{name}+0x{:X}", addr - h.0 as usize);
        }
    }
    format!("0x{addr:X}")
}

fn current_stage() -> String {
    let s = Stage::from_u8(STAGE.load(Ordering::Acquire));
    if s != Stage::Idle {
        return s.name().into();
    }
    if LIVE.load(Ordering::Acquire) {
        return "live:active".into();
    }
    String::new()
}

/// Record a crash, step the graphics down if it happened in a graphics stage, and restart.
fn on_crash(detail: &str) {
    if HANDLING.swap(true, Ordering::AcqRel) {
        return;
    }
    let stage = current_stage();
    let now = crate::search::store::now();
    let mut st = load_file();
    let before = st.level;
    let lowered = st.record_crash(&stage, detail, build(), now);
    let opts = OPTS.get().copied().unwrap_or_default();
    let restart = opts.restart && st.may_restart(lowered, now);
    if restart {
        st.last_restart = now;
    }
    save_file(&st);
    let _ = std::fs::remove_file(stage_path());
    let _ = std::fs::remove_file(live_path());
    log(&format!(
        "CRASH {detail} | stage: {} | graphics: {} | version {}",
        if stage.is_empty() { "idle" } else { &stage },
        before.label(),
        crate::win::update::version()
    ));
    if lowered {
        log(&format!("graphics stepped down: {} -> {}", before.label(), st.level.label()));
    }
    if restart {
        restart_after_crash(stage.starts_with("show") || stage.starts_with("draw") || stage.starts_with("live"));
    }
}

fn restart_after_crash(show: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let mut args = vec![format!("--recovered={}", std::process::id())];
    if show {
        args.push("--show".into());
    }
    match std::process::Command::new(exe).args(&args).spawn() {
        Ok(_) => log("restarting Glare after the crash"),
        Err(e) => log(&format!("could not restart after the crash: {e}")),
    }
}

/// Load the graphics level at startup. A breadcrumb left behind means the previous run died
/// inside that stage without any handler running (driver fail-fast, killed mid-draw): count it.
/// Returns a message for the user when the level changed since the last run.
pub fn init() -> Option<String> {
    let mut st = load_file();
    let left = std::fs::read_to_string(stage_path()).ok().filter(|s| !s.trim().is_empty());
    let left_live = live_path().exists();
    let _ = std::fs::remove_file(stage_path());
    let _ = std::fs::remove_file(live_path());
    let mut msg = None;
    let stage = left.map(|s| s.trim().to_string()).or_else(|| left_live.then(|| "live:active".to_string()));
    if let Some(stage) = stage {
        let before = st.level;
        let lowered = st.record_crash(&stage, "the previous run ended without a crash report", build(), crate::search::store::now());
        save_file(&st);
        log(&format!("previous run ended inside {stage} | graphics: {} -> {}", before.label(), st.level.label()));
        if lowered {
            msg = Some(format!("Glare stopped unexpectedly last time while drawing, so it now uses: {}.", st.level.label()));
        }
    }
    *STATE.lock() = Some(st);
    msg
}

pub fn level() -> Level {
    STATE.lock().as_ref().map(|s| s.level).unwrap_or_default()
}

pub fn state() -> GraphicsState {
    STATE.lock().clone().unwrap_or_else(load_file)
}

/// Lower the level for a reason other than a crash. Returns the new level if it changed.
pub fn step_down(reason: &str) -> Option<Level> {
    let mut g = STATE.lock();
    let st = g.get_or_insert_with(load_file);
    if st.step_down(reason, build()) {
        save_file(st);
        log(&format!("graphics stepped down to {}: {reason}", st.level.label()));
        return Some(st.level);
    }
    None
}

/// Tray → "Try full glass again".
pub fn reset() {
    let mut g = STATE.lock();
    let st = g.get_or_insert_with(load_file);
    st.reset(build());
    save_file(st);
    for v in &VERIFIED {
        v.store(false, Ordering::Release);
    }
    LIVE_VERIFIED.store(false, Ordering::Release);
    log("graphics reset to Full by the user");
}

/// Marks a stage as running until the returned value is dropped. The breadcrumb file is only
/// written until the stage has completed once in this process, so normal use costs no disk I/O.
#[must_use]
pub struct StageGuard {
    stage: Stage,
    prev: Stage,
    wrote: bool,
}

pub fn enter(stage: Stage) -> StageGuard {
    let prev = Stage::from_u8(STAGE.swap(stage as u8, Ordering::AcqRel));
    let wrote = !VERIFIED[stage as usize].load(Ordering::Acquire);
    if wrote {
        let _ = std::fs::create_dir_all(config::data_dir());
        let _ = std::fs::write(stage_path(), stage.name());
    }
    StageGuard { stage, prev, wrote }
}

impl Drop for StageGuard {
    fn drop(&mut self) {
        STAGE.store(self.prev as u8, Ordering::Release);
        if self.wrote {
            VERIFIED[self.stage as usize].store(true, Ordering::Release);
        }
        if self.prev != Stage::Idle && !VERIFIED[self.prev as usize].load(Ordering::Acquire) {
            let _ = std::fs::write(stage_path(), self.prev.name());
        } else if self.wrote {
            let _ = std::fs::remove_file(stage_path());
        }
    }
}

/// Live capture started / stopped. Its frames are produced on a Windows worker thread, so a
/// crash there counts as a live-capture crash even when the UI thread is idle.
pub fn live_running(on: bool) {
    LIVE.store(on, Ordering::Release);
    if LIVE_VERIFIED.load(Ordering::Acquire) {
        return;
    }
    if on {
        let _ = std::fs::write(live_path(), "live:active");
    } else {
        // a whole open/close cycle with live capture went fine
        LIVE_VERIFIED.store(true, Ordering::Release);
        let _ = std::fs::remove_file(live_path());
    }
}

/// Normal exit or Windows shutting down: nothing to report next time.
pub fn clean_exit() {
    STAGE.store(0, Ordering::Release);
    LIVE.store(false, Ordering::Release);
    let _ = std::fs::remove_file(stage_path());
    let _ = std::fs::remove_file(live_path());
}

/// `glare.exe --crashtest`: crash inside a graphics stage on purpose (CI checks the result).
pub fn crash_test() -> ! {
    let _g = enter(Stage::DrawFull);
    unsafe {
        RaiseException(0xC000_0005, 0, None);
    }
    std::process::exit(3) // only reached if the handler didn't end the process
}
