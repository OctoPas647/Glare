//! Crash safety for the renderer (see `crate::adapt` and docs/adr/0005-adaptive-graphics.md).
//!
//! - Every crash, a Rust panic or a native exception (e.g. inside a GPU driver), gets a crash
//!   report (`ui::crash`: function + source line, module, GPU/driver, stacks) and a line in glare.log.
//! - A panic inside a guarded part (`crate::catch`: search providers, icon loading, window
//!   messages) is contained: it gets a report, and Glare keeps running.
//! - Risky graphics stages leave a small breadcrumb file until they have worked once in this
//!   process. If Glare dies inside one, even in a way no handler sees, the next start finds it.
//! - A crash in a graphics stage steps the graphics level down one notch (live glass → snapshot
//!   glass → lite → software) and Glare restarts itself once, so Alt+Space keeps working.

use crate::adapt::{GraphicsState, Level};
use crate::config;
use crate::ui::app::log;
use crate::ui::crash;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::OnceLock;
use std::sync::atomic::AtomicIsize;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Posted to Glare's window after a contained failure was reported (show a notification).
pub const WM_APP_REPORT: u32 = WM_APP + 9;
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static PENDING_REPORT: Mutex<Option<(std::path::PathBuf, String)>> = Mutex::new(None);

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
/// a stage running on a background thread (graphics built off the UI thread, Quiet Start);
/// kept apart from `STAGE` so the UI thread's stages can't overwrite or resurrect it
static OFF_STAGE: AtomicU8 = AtomicU8::new(0);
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
    crash::remember_main_thread();
    std::panic::set_hook(Box::new(|info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".into());
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let t = std::thread::current();
        let main = MAIN_THREAD.get() == Some(&t.id());
        let stack = crash::stack_here();
        match crate::catch::area() {
            // inside a guarded part: caught right after this hook, Glare keeps running
            Some(area) => contained(area, &msg, &at, &stack),
            // an unguarded Glare thread just ends; the app goes on without it
            None if !main && !cfg!(panic = "abort") => contained("background thread", &msg, &at, &stack),
            None => on_fatal(&format!("panic: {msg}"), &format!("at {at}"), Some(&at), &stack, None),
        }
    }));
    unsafe {
        let _ = SetUnhandledExceptionFilter(Some(on_exception));
        if opts.quiet {
            SetErrorMode(SEM_NOGPFAULTERRORBOX | SEM_FAILCRITICALERRORS);
        }
    }
}

/// Glare's window: contained failures are announced to it.
pub fn set_window(hwnd: HWND) {
    WINDOW.store(hwnd.0 as isize, Ordering::Release);
}

/// (report, what failed) for the notification after WM_APP_REPORT.
pub fn take_pending_report() -> Option<(std::path::PathBuf, String)> {
    PENDING_REPORT.lock().take()
}

/// A panic that `crate::catch` contains: report it (once per place per run), keep running.
fn contained(area: &'static str, msg: &str, at: &str, stack: &[usize]) {
    log(&format!("FAILURE in {area} (contained, Glare keeps running): {msg} at {at}"));
    if !crash::should_report_contained(&format!("{area}|{at}")) {
        return;
    }
    let stage = current_stage();
    let report = crash::Report {
        fatal: false,
        error: format!("panic: {msg}"),
        detail: format!("at {at}"),
        stage: &stage,
        area: Some(area),
        location: Some(at),
        thread: crash::thread_name(),
        graphics: level().label().to_string(),
        restarting: false,
    };
    if let Some(p) = crash::write(&report, stack, None) {
        log(&format!("report: {}", p.display()));
        *PENDING_REPORT.lock() = Some((p, area.to_string()));
        let w = WINDOW.load(Ordering::Acquire);
        if w != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(w as _)), WM_APP_REPORT, WPARAM(0), LPARAM(0));
            }
        }
    }
}

unsafe extern "system" fn on_exception(info: *const EXCEPTION_POINTERS) -> i32 {
    let code = unsafe { info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()).map(|r| r.ExceptionCode.0 as u32).unwrap_or(0) };
    let what = match code {
        0xC000_0005 => " (access violation)",
        0xC000_00FD => " (stack overflow)",
        0xC000_0409 => " (fail-fast)",
        0xC000_001D => " (illegal instruction)",
        _ => "",
    };
    let (stack, detail) = unsafe { (crash::stack_of(info), crash::exception_detail(info)) };
    on_fatal(&format!("exception 0x{code:08X}{what}"), &detail, None, &stack, Some(info));
    if OPTS.get().map(|o| o.quiet).unwrap_or(false) {
        1 // EXCEPTION_EXECUTE_HANDLER: end quietly, no Windows report
    } else {
        0 // EXCEPTION_CONTINUE_SEARCH: Windows still records its crash report
    }
}

fn current_stage() -> String {
    let s = Stage::from_u8(STAGE.load(Ordering::Acquire));
    if s != Stage::Idle {
        return s.name().into();
    }
    let off = Stage::from_u8(OFF_STAGE.load(Ordering::Acquire));
    if off != Stage::Idle {
        return off.name().into();
    }
    if LIVE.load(Ordering::Acquire) {
        return "live:active".into();
    }
    String::new()
}

/// A crash that ends Glare: step the graphics down if it happened in a graphics stage, write the
/// crash report, and restart.
fn on_fatal(error: &str, detail: &str, location: Option<&str>, stack: &[usize], exc: Option<*const EXCEPTION_POINTERS>) {
    if HANDLING.swap(true, Ordering::AcqRel) {
        return;
    }
    let stage = current_stage();
    let now = crate::search::store::now();
    let mut st = load_file();
    let before = st.level;
    // only a crash outside Glare's code says something about the GPU/driver/capture
    let outside_glare = exc.is_some() && !stack.first().map(|a| crash::in_glare(*a)).unwrap_or(false);
    let lowered = st.record_crash(&stage, format!("{error} {detail}").trim(), outside_glare, build(), now);
    let opts = OPTS.get().copied().unwrap_or_default();
    let restart = opts.restart && st.may_restart(lowered, now);
    if restart {
        st.last_restart = now;
    }
    // the essentials first, in case writing the report itself fails
    save_file(&st);
    let _ = std::fs::remove_file(stage_path());
    let _ = std::fs::remove_file(live_path());
    log(&format!(
        "CRASH {error} {detail} | stage: {} | graphics: {} | version {}",
        if stage.is_empty() { "idle" } else { &stage },
        before.label(),
        crate::win::update::version()
    ));
    if lowered {
        log(&format!("graphics stepped down: {} -> {}", before.label(), st.level.label()));
    }
    let graphics = if lowered { format!("{} -> now {}", before.label(), st.level.label()) } else { before.label().to_string() };
    let report = crash::Report {
        fatal: true,
        error: error.to_string(),
        detail: detail.to_string(),
        stage: &stage,
        area: None,
        location,
        thread: crash::thread_name(),
        graphics,
        restarting: restart,
    };
    if let Some(p) = crash::write(&report, stack, exc) {
        log(&format!("crash report: {}", p.display()));
        st.last_report = p.to_string_lossy().to_string();
        st.unseen_report = true;
        save_file(&st);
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
    let epoch = st.epoch;
    let reset = st.migrate(build());
    if st.epoch != epoch {
        save_file(&st);
    }
    if reset {
        log("graphics reset to Full: the old level came from a Glare bug fixed in this version");
    }
    let left = std::fs::read_to_string(stage_path()).ok().filter(|s| !s.trim().is_empty());
    let left_live = live_path().exists();
    let _ = std::fs::remove_file(stage_path());
    let _ = std::fs::remove_file(live_path());
    let mut msg = None;
    let stage = left.map(|s| s.trim().to_string()).or_else(|| left_live.then(|| "live:active".to_string()));
    if let Some(stage) = stage {
        let before = st.level;
        let lowered = st.record_crash(&stage, "the previous run ended without a crash report", true, build(), crate::search::store::now());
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

/// The newest crash report the user hasn't been told about yet (marks it as told).
pub fn take_unseen_report() -> Option<std::path::PathBuf> {
    let mut g = STATE.lock();
    let st = g.get_or_insert_with(load_file);
    if !st.unseen_report || st.last_report.is_empty() {
        return None;
    }
    st.unseen_report = false;
    save_file(st);
    Some(std::path::PathBuf::from(&st.last_report)).filter(|p| p.exists())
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

/// Like `enter`, for a stage that runs on a background thread (the graphics built during Quiet
/// Start) while the UI thread keeps working with its own stages.
#[must_use]
pub struct OffThreadStage {
    stage: Stage,
    wrote: bool,
}

pub fn enter_off_thread(stage: Stage) -> OffThreadStage {
    OFF_STAGE.store(stage as u8, Ordering::Release);
    let wrote = !VERIFIED[stage as usize].load(Ordering::Acquire);
    if wrote {
        let _ = std::fs::create_dir_all(config::data_dir());
        let _ = std::fs::write(stage_path(), stage.name());
    }
    OffThreadStage { stage, wrote }
}

impl Drop for OffThreadStage {
    fn drop(&mut self) {
        OFF_STAGE.store(0, Ordering::Release);
        if self.wrote {
            VERIFIED[self.stage as usize].store(true, Ordering::Release);
            if STAGE.load(Ordering::Acquire) == Stage::Idle as u8 {
                let _ = std::fs::remove_file(stage_path());
            }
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
    OFF_STAGE.store(0, Ordering::Release);
    LIVE.store(false, Ordering::Release);
    let _ = std::fs::remove_file(stage_path());
    let _ = std::fs::remove_file(live_path());
}

/// `glare.exe --crashtest`: crash inside a graphics stage on purpose (CI checks the result).
#[inline(never)]
pub fn crash_test() -> ! {
    let _g = enter(Stage::DrawFull);
    unsafe {
        RaiseException(0xC000_0005, 0, None);
    }
    std::process::exit(3) // only reached if the handler didn't end the process
}
