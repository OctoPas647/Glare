//! Quiet Start (decisions 143–154): Glare's window answers messages from the first moment, and
//! nothing heavy runs while Windows is still signing in.
//!
//! * The graphics device is never created on the UI thread at start: a background thread builds
//!   it (`build_and_post`) and hands it over with `WM_APP_GFX`; the UI thread adopts it
//!   (`App::adopt_built_gfx`). If the bar is opened before that, it opens as the plain
//!   Emergency Fallback bar and the glass arrives with the next open (decision 150).
//! * Everything else (Boot Snapshots, app list, imports, settings, programs, terminal, recent
//!   files, browsers, the Local File Index, system info, Hot Cache, prewarm) runs **one task at
//!   a time on one low-priority thread** (`spawn_warmup`). A sign-in launch first waits until
//!   the PC has settled: ≥ 60 s and ~5 s of a mostly idle CPU, 5 min at the latest (decision 152).
//! * `Steps` writes one timing line per start and one per warm-up into glare.log (decision 146).

use super::*;
use std::sync::atomic::AtomicU8;

/// the background thread finished building the graphics (or failed); see `GFX_SLOT`
pub(super) const WM_APP_GFX: u32 = WM_APP + 13;
/// the warm-up finished: start the update check schedule
pub(super) const WM_APP_WARMED: u32 = WM_APP + 14;
/// a manual start waits this long for the glass before opening the bar plain
pub(super) const T_GFXWAIT: usize = 14;

/// 0 = not started, 1 = being built, 2 = handled (adopted, failed, or made on the UI thread)
static GFX_STATE: AtomicU8 = AtomicU8::new(0);
static GFX_SLOT: Mutex<Option<Built>> = Mutex::new(None);
/// the warm-up has run (or this start never had one): normal refreshes on open are allowed
static WARMED: AtomicBool = AtomicBool::new(false);
/// an early open already started reading the Boot Snapshots
static SNAPSHOTS_ASKED: AtomicBool = AtomicBool::new(false);

/// Graphics built on another thread. The COM objects inside have no thread affinity (D3D11 is
/// free-threaded, DirectComposition and DirectWrite are thread-safe, the Direct2D factory is
/// single-threaded = used by one thread at a time); after the hand-over only the UI thread
/// touches them.
struct Built(Result<Gfx, String>);
unsafe impl Send for Built {}

/// What the graphics are built for (taken on the UI thread, used on the builder thread).
#[derive(Clone, Copy)]
pub(super) struct GfxParams {
    hwnd: isize,
    w: u32,
    h: u32,
    scale: f32,
    soft: bool,
}

pub(super) fn warmed() -> bool {
    WARMED.load(Ordering::Acquire)
}

/// The graphics are still to come from the background (not started or being built).
pub(super) fn gfx_pending() -> bool {
    GFX_STATE.load(Ordering::Acquire) != 2
}

/// Graphics were made on the UI thread (a later rebuild, Try full glass again): nothing to wait for.
pub(super) fn gfx_made_here() {
    let _ = GFX_STATE.compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire);
}

fn build(p: GfxParams) -> Result<Gfx, String> {
    let _st = guard::enter_off_thread(Stage::GfxInit);
    let hwnd = HWND(p.hwnd as _);
    Gfx::new(hwnd, p.w, p.h, p.scale, p.soft)
        .or_else(|e| {
            if p.soft {
                return Err(e);
            }
            // any step failed on the GPU (device, swap chain, composition, Direct2D): try WARP
            log(&format!("GPU graphics failed ({e:?}); using software rendering for this run"));
            Gfx::new(hwnd, p.w, p.h, p.scale, true)
        })
        .map_err(|e| format!("{e:?}"))
}

/// Build the graphics on the calling thread unless that has started already, then hand them
/// to the UI thread. Returns false when someone else is (or was) building them.
fn build_and_post(p: GfxParams) -> bool {
    if GFX_STATE.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return false;
    }
    let r = crate::catch::guarded("gfx:build", || build(p)).unwrap_or_else(|| Err("a bug while building the graphics".into()));
    *GFX_SLOT.lock() = Some(Built(r));
    unsafe {
        let _ = PostMessageW(Some(HWND(p.hwnd as _)), WM_APP_GFX, WPARAM(0), LPARAM(0));
    }
    true
}

impl App {
    pub(super) fn gfx_params(&self) -> GfxParams {
        let (wd, hd) = view::window_size_dip();
        GfxParams {
            hwnd: self.hwnd.0 as isize,
            w: (wd * self.scale).round().max(1.0) as u32,
            h: (hd * self.scale).round().max(1.0) as u32,
            scale: self.scale,
            soft: self.level.software(),
        }
    }

    /// Start building the graphics on their own (normal priority) thread, unless that has
    /// started already. The UI thread never waits for the driver (decision 143).
    pub(super) fn request_gfx(&self) {
        if GFX_STATE.load(Ordering::Acquire) != 0 {
            return;
        }
        let p = self.gfx_params();
        let spawned = std::thread::Builder::new().name("glare-gfx".into()).spawn(move || {
            build_and_post(p);
        });
        if spawned.is_err() {
            build_and_post(p); // no thread to be had: build here rather than never
        }
    }

    /// `WM_APP_GFX`: take the new graphics now, or with the next open while the plain bar is on
    /// screen (that open stays plain, decision 150).
    pub(super) fn on_gfx_built(&mut self) {
        if self.visible && self.gfx.is_none() {
            return;
        }
        self.adopt_built_gfx();
        if self.show_when_ready {
            self.show_when_ready = false;
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_GFXWAIT);
            }
            self.show();
        }
    }

    /// Move finished background graphics into the app. True if there were any.
    pub(super) fn adopt_built_gfx(&mut self) -> bool {
        let Some(Built(r)) = GFX_SLOT.lock().take() else { return false };
        GFX_STATE.store(2, Ordering::Release);
        match r {
            Ok(g) if self.gfx.is_none() => {
                if self.fonts.is_none() {
                    self.fonts = Some(Fonts::new(&g.dwrite, &self.look.font));
                }
                self.icons.clear();
                self.icon_pending.clear();
                self.gfx = Some(g);
                self.exit_fallback();
                // tier (ADR 0003): the measurement is cached per adapter, so this is cheap
                let _stage = guard::enter(Stage::GfxInit);
                self.measure_pc();
                self.tier = self.tier_for(&self.look);
                if let Some(g) = &mut self.gfx {
                    g.set_lite(self.tier != Tier::Full);
                }
            }
            Ok(_) => {} // made on the UI thread meanwhile: keep that one
            Err(e) => {
                log(&format!("graphics init failed: {e}; falling back to plain GDI"));
                if self.gfx.is_none() {
                    self.enter_fallback();
                }
            }
        }
        true
    }

    /// Boot Snapshots: read on the first open or by the warm-up, whichever comes first
    /// (decision 153). On an open they're read on a short-lived thread, so the bar never waits
    /// for the disk; each provider loads its snapshot once.
    pub(super) fn load_snapshots(&self) {
        if SNAPSHOTS_ASKED.swap(true, Ordering::AcqRel) {
            return;
        }
        let (a, s, r, b, p, t, l) = (self.apps.clone(), self.settings_prov.clone(), self.recent.clone(), self.browser.clone(), self.programs_prov.clone(), self.terminal_prov.clone(), self.local_index.clone());
        let hv = self.hwnd.0 as isize;
        let spawned = std::thread::Builder::new().name("glare-snapshots".into()).spawn(move || {
            let _ = crate::catch::guarded("snapshots", || load_snapshots(&a, &s, &r, &b, &p, &t, &l));
            unsafe {
                // results typed meanwhile are searched again with the snapshots in place
                let _ = PostMessageW(Some(HWND(hv as _)), WM_APP_RELOAD, WPARAM(0), LPARAM(0));
            }
        });
        if spawned.is_err() {
            SNAPSHOTS_ASKED.store(false, Ordering::Release); // the warm-up loads them
        }
    }

    /// `WM_APP_WARMED`: the update check runs now and then on its usual schedule.
    pub(super) fn on_warmed(&mut self) {
        let hours = crate::switches::with(|s| s.update_hours.max(1));
        unsafe {
            let _ = SetTimer(Some(self.hwnd), T_UPDATE, hours * 3600 * 1000, None);
        }
        spawn_update_check(self.hwnd, false);
    }
}

fn load_snapshots(
    apps: &AppsProvider,
    settings_prov: &settings::SettingsProvider,
    recent: &files::RecentProvider,
    browser: &browser::BrowserProvider,
    programs_prov: &programs::ProgramsProvider,
    terminal_prov: &terminal::TerminalProvider,
    local_index: &LocalIndexProvider,
) {
    apps.load_snapshot();
    settings_prov.load_snapshot();
    recent.load_snapshot();
    browser.load_snapshot();
    programs_prov.load_snapshot();
    terminal_prov.load_snapshot();
    local_index.load_snapshot();
}

/// Milliseconds per named step, written to glare.log as one line (decision 146).
pub(super) struct Steps {
    start: Instant,
    last: Instant,
    parts: Vec<(&'static str, u128)>,
}

impl Steps {
    pub(super) fn new() -> Steps {
        let now = Instant::now();
        Steps { start: now, last: now, parts: Vec::new() }
    }

    pub(super) fn started(&self) -> Instant {
        self.start
    }

    /// The step that just ended.
    pub(super) fn mark(&mut self, name: &'static str) {
        let now = Instant::now();
        self.parts.push((name, now.duration_since(self.last).as_millis()));
        self.last = now;
    }

    /// Run one step and time it.
    fn run(&mut self, name: &'static str, f: impl FnOnce()) {
        self.last = Instant::now();
        let _ = crate::catch::guarded(name, f);
        self.mark(name);
    }

    pub(super) fn line(&self) -> String {
        let parts: Vec<String> = self.parts.iter().map(|(n, ms)| format!("{n} {ms}")).collect();
        format!("{} · total {} ms", parts.join(" · "), self.start.elapsed().as_millis())
    }
}

/// Everything the warm-up needs (all shared, thread-safe handles).
pub(super) struct Warm {
    pub quiet: bool,
    pub started: Instant,
    pub gfx: Option<GfxParams>,
    pub hwnd: isize,
    pub engine: Arc<Engine>,
    pub store: Arc<Store>,
    pub hot_cache: Arc<HotCache>,
    pub apps: Arc<AppsProvider>,
    pub settings_prov: Arc<settings::SettingsProvider>,
    pub recent: Arc<files::RecentProvider>,
    pub browser: Arc<browser::BrowserProvider>,
    pub programs_prov: Arc<programs::ProgramsProvider>,
    pub terminal_prov: Arc<terminal::TerminalProvider>,
    pub local_index: Arc<LocalIndexProvider>,
    pub excluded: Vec<String>,
    pub index_paths: Vec<String>,
    pub prewarm_top: usize,
}

/// The one warm-up thread: low CPU, disk and memory priority (EcoQoS), one task at a time.
pub(super) fn spawn_warmup(w: Warm) {
    let spawned = std::thread::Builder::new().name("glare-warmup".into()).spawn(move || {
        util::com_init_sta();
        util::lower_thread_io_priority();
        let waited = if w.quiet { wait_until_settled(w.started) } else { Duration::ZERO };
        warm_up(&w, waited);
    });
    if spawned.is_err() {
        log("warm-up: could not start its thread; searching uses the Boot Snapshots");
        WARMED.store(true, Ordering::Release);
    }
}

fn warm_up(w: &Warm, waited: Duration) {
    let hv = w.hwnd;
    let post = |msg: u32| unsafe {
        let _ = PostMessageW(Some(HWND(hv as _)), msg, WPARAM(0), LPARAM(0));
    };
    let mut t = Steps::new();
    t.run("snapshots", || load_snapshots(&w.apps, &w.settings_prov, &w.recent, &w.browser, &w.programs_prov, &w.terminal_prov, &w.local_index));
    if let Some(p) = w.gfx {
        t.run("graphics", || {
            // the device is needed for the very next open: normal memory priority for it
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
            }
            build_and_post(p);
            util::lower_thread_io_priority();
        });
    }
    capture::request_borderless();
    prewarm::start();
    t.run("apps", || {
        w.apps.refresh_blocking();
        tools::set_known_exes(w.apps.apps().iter().filter_map(|a| a.exe.clone()).collect());
        let (ua, typed) = crate::switches::with(|s| (s.import_userassist, s.import_typed));
        if ua && w.store.meta("imported_userassist").is_none() {
            let n = import::import_userassist(&w.store, &w.apps.apps());
            w.store.set_meta("imported_userassist", &n.to_string());
        }
        if typed {
            import::import_typed_history(&w.store);
        }
        w.store.maintenance();
    });
    post(WM_APP_RELOAD);
    t.run("settings", || w.settings_prov.refresh_blocking());
    t.run("programs", || w.programs_prov.refresh_blocking());
    t.run("terminal", || w.terminal_prov.refresh_blocking());
    t.run("recent", || w.recent.refresh_blocking());
    t.run("browsers", || w.browser.refresh_blocking());
    let mut files = None;
    t.run("index", || files = w.local_index.build_blocking(w.excluded.clone(), w.index_paths.clone()));
    t.run("sysinfo", || {
        crash::collect_system_info_now();
        clipboard::prune(&w.store);
        if update::old_exe().exists() {
            update::remove_old(); // left over from an update that didn't finish its cleanup
        }
    });
    t.run("hotcache", || hot_warm_now(&w.engine, &w.store, &w.hot_cache, hv));
    t.run("prewarm", || {
        for l in w.store.top_launched(w.prewarm_top, "app:") {
            if let Some(p) = l.path {
                prewarm::warm_now(&p);
            }
        }
    });
    WARMED.store(true, Ordering::Release);
    post(WM_APP_RELOAD);
    post(WM_APP_WARMED);
    let files = files.map(|n| format!(", {n} files indexed")).unwrap_or_default();
    log(&format!("warm-up after {} s{files}: {}", waited.as_secs(), t.line()));
}

/// A sign-in launch waits until Windows has settled: at least 60 s since Glare started and then
/// ~5 s in a row of a mostly idle CPU (under 25 % busy), 5 minutes at the latest (decision 152).
fn wait_until_settled(started: Instant) -> Duration {
    const MIN: Duration = Duration::from_secs(60);
    const MAX: Duration = Duration::from_secs(300);
    const CALM_SECONDS: u32 = 5;
    const BUSY_MAX: f64 = 0.25;
    if let Some(rest) = MIN.checked_sub(started.elapsed()) {
        std::thread::sleep(rest);
    }
    let mut calm = 0;
    let mut prev = cpu_times();
    while started.elapsed() < MAX {
        std::thread::sleep(Duration::from_secs(1));
        let now = cpu_times();
        let busy = match (prev, now) {
            (Some((i0, t0)), Some((i1, t1))) if t1 > t0 => 1.0 - (i1.saturating_sub(i0)) as f64 / (t1 - t0) as f64,
            _ => 0.0,
        };
        prev = now;
        calm = if busy < BUSY_MAX { calm + 1 } else { 0 };
        if calm >= CALM_SECONDS {
            break;
        }
    }
    started.elapsed()
}

/// (idle, total) CPU time of all cores, in 100 ns units.
fn cpu_times() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    let ft = |f: &FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()? };
    // kernel time includes the idle time
    Some((ft(&idle), ft(&kernel) + ft(&user)))
}

/// Should this launch Quiet Start? The sign-in launch (`--startup`, the Run key) always does;
/// a `--background` launch (an older Run entry, a startup script) does when Windows started
/// less than 3 minutes ago.
pub(super) fn is_quiet_launch(startup: bool, background: bool) -> bool {
    startup || (background && unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } < 180_000)
}
