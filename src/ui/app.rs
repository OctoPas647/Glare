//! The Glare process: single instance, tray icon, Alt+Space, the glass window and its event loop,
//! plus the background workers (search, icons). Rendering happens only when something changed.

use super::capture::{self, Live};
use super::editor::Editor;
use super::anim::{ease_out, Spring};
use super::fallback;
use super::gfx::{GlassConsts, Gfx};
use super::crash;
use super::guard::{self, Stage};
use super::snip;
use crate::adapt::Level;
use super::view::{self, Fonts, Frame, HitMap, Line, Painter, Theme};
use crate::config::{self, Config};
use crate::looks::{self, Looks};
use crate::search::complete;
use crate::search::engine::Engine;
use crate::search::hotcache::{self, HotCache};
use crate::search::result::*;
use crate::search::store::Store;
use crate::search::extra::{AiRowProvider, ClipboardProvider, CommandProvider};
use crate::search::quick::QuickProvider;
use crate::win::{actions, ai, appicon, apps::AppsProvider, browser, clipboard, command, devices, environ, everything, files, icons, import, index::{self, LocalIndexProvider}, install, layouts, link, live, ops, prewarm, programs, qos, running, services, settings, sysinfo, system, terminal, tools, update, util};
use crossbeam_channel::{unbounded, Receiver, Sender};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[path = "settings.rs"]
mod settings_win;
#[path = "quiet.rs"]
mod quiet;
#[path = "updating.rs"]
mod updating;

const WM_APP_SHOW: u32 = WM_APP + 1;
const WM_APP_RESULTS: u32 = WM_APP + 3;
const WM_APP_ICON: u32 = WM_APP + 4;
const WM_APP_TRAY: u32 = WM_APP + 5;
const WM_APP_RELOAD: u32 = WM_APP + 6;
const WM_APP_PEEK: u32 = WM_APP + 11;
const WM_APP_HOTCACHE: u32 = WM_APP + 12;

const T_ANIM: usize = 1;
const T_CARET: usize = 2;
const T_TRIM: usize = 3;
const T_REMIND: usize = 5;
const T_AI: usize = 6;
const T_UPDATE: usize = 7;
/// retry the hotkey while another app holds it
const T_HOTKEY: usize = 8;
/// `--showtest`: drives the real app through open → search → close → reopen (CI)
const T_SHOWTEST: usize = 9;
/// while a screenshot tool has focus: is it still there, or did the user move on (decision 161)
const T_SNIP: usize = 10;
/// List + preview layout: update the pane a moment after the selection settles (holding ↓
/// shouldn't read every file it passes)
const T_PANE: usize = 11;
/// the bar opened without keyboard focus (Windows refused the switch): hide it when the user
/// moves on, instead of leaving it open (and capturing the screen) forever
const T_FOCUS: usize = 12;
/// Committed Enter timeout: max wait for pending results before acting on what is available
const T_ENTER: usize = 13;
/// list scroll spring: normal, and while an arrow key is held (decision 68)
const SCROLL_RESPONSE: f32 = 0.28;
const SCROLL_RESPONSE_HELD: f32 = 0.07;
/// an animation frame, paced by the monitor's vertical blank (decision 68)
const WM_APP_TICK: u32 = WM_APP + 10;
static SHOWTEST_STEP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// latest icon request generation (stale live requests < this are skipped by the icon worker)
static ICON_GEN: AtomicU64 = AtomicU64::new(0);
/// Committed Enter is waiting for results: skip slow-provider debounce and wait briefly for cold apps
static URGENT_ENTER: AtomicBool = AtomicBool::new(false);
/// deduplicates background Hot Query Cache refreshes
static HOT_WARMING: AtomicBool = AtomicBool::new(false);
static HOT_PRELOAD: Mutex<Vec<SearchResult>> = Mutex::new(Vec::new());
const WM_APP_UPDATE: u32 = WM_APP + 8;
const WM_CLIPBOARDUPDATE: u32 = 0x031D;
const NIN_BALLOONUSERCLICK: u32 = 0x0405;

static UPDATE_FOUND: Mutex<Option<update::Update>> = Mutex::new(None);

/// What clicking the last tray notification does.
enum Balloon {
    None,
    Update,
    Open(std::path::PathBuf),
}

/// Live output shown in the preview area (PowerShell or an AI chat).
struct StreamView {
    key: String,
    text: String,
    status: String,
    running: bool,
    chat: bool,
    answer_start: usize,
}
const HOTKEY_ID: i32 = 1;
/// used only while the configured hotkey is taken by another app
const HOTKEY_FALLBACK_ID: i32 = 2;
/// quit (update installer, a newer Glare.exe taking over)
const WM_APP_QUIT: u32 = WM_CLOSE + 0x1000;
const CLASS: PCWSTR = w!("GlareWindow");

// ------------------------------------------------------------------ logging

pub fn log(msg: &str) {
    use std::io::Write;
    let p = config::data_dir().join("glare.log");
    if std::fs::metadata(&p).map(|m| m.len() > 512 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(&p);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = writeln!(f, "[{}] {}", crate::search::store::now(), msg);
    }
}

// ------------------------------------------------------------------ worker messages

struct SearchReq {
    gen: u64,
    raw: String,
    filter: Filter,
    cancel: Arc<AtomicBool>,
    urgent: bool,
}

struct SearchResp {
    gen: u64,
    results: Vec<SearchResult>,
    ghost: Option<String>,
    /// "= 4" shown right after the query
    inline: Option<String>,
    norm: String,
    /// true when no slow pass will follow for this generation
    final_pass: bool,
}

struct IconReq {
    key: String,
    parsing: String,
    size: i32,
    thumb: bool,
    /// 0 = background Hot Query Cache preload; > 0 = live search generation
    gen: u64,
}

struct IconResp {
    key: String,
    px: Option<icons::Pixels>,
    /// true when skipped because a newer live generation superseded it
    skipped: bool,
}

struct PeekReq {
    gen: u64,
    for_pane: bool,
    result: SearchResult,
    scale: f32,
}

struct PeekResp {
    gen: u64,
    for_pane: bool,
    peek: Peek,
    icon_req: Option<(String, String, i32, bool)>,
}

/// Committed Enter (Smart Wait): remember an Enter press while waiting silently for current results.
struct PendingEnter {
    gen: u64,
    ctrl: bool,
    shift: bool,
}

// ------------------------------------------------------------------ state

/// Performance tier (ADR 0003).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tier {
    Full,
    /// cheaper blur, one refraction tap (decision 88)
    Balanced,
    Lite,
}

/// What Glare measured about this PC once at start (the tier is picked from it and the look).
#[derive(Clone, Default)]
struct PcInfo {
    bench_ms: f32,
    software: bool,
    ram_gb: f32,
    cores: usize,
}

/// Dragging the bar by its empty edges (decision 64).
struct Drag {
    cursor: POINT,
    win: RECT,
}

/// Ctrl+K: the other things you can do with the selected result.
struct Menu {
    saved: Vec<SearchResult>,
    saved_selected: usize,
    origin: SearchResult,
}

/// The big preview card (when QuickLook isn't installed).
struct Peek {
    key: String,
    meta: String,
    lines: Vec<String>,
    image_key: Option<String>,
}

struct App {
    hwnd: HWND,
    /// Plain-GDI Emergency Fallback window (ADR 0008): created only if GPU + WARP fail
    fallback_hwnd: Option<HWND>,
    /// Safe Open after a bug while opening the bar: 0 normal, 1 default look, 2 plain Emergency
    /// Fallback. Back to 0 when a setting changes (the setting may have been what broke it).
    safe_show: u8,
    cfg: Config,
    store: Arc<Store>,
    engine: Arc<Engine>,
    hot_cache: Arc<HotCache>,
    apps: Arc<AppsProvider>,
    local_index: Arc<LocalIndexProvider>,
    recent: Arc<files::RecentProvider>,
    settings_prov: Arc<settings::SettingsProvider>,
    programs_prov: Arc<programs::ProgramsProvider>,
    terminal_prov: Arc<terminal::TerminalProvider>,
    gfx: Option<Gfx>,
    fonts: Option<Fonts>,
    theme: Theme,
    /// the look in use for this open (chosen by the profile rules, or the one being edited)
    look: Looks,
    windows_dark: bool,
    win_accent: (f32, f32, f32),
    pc: PcInfo,
    /// device name of the monitor the bar is on (\\.\DISPLAY1), for per-monitor profiles/positions
    monitor_name: String,
    /// the settings window is open and the bar is its live preview (decision 90)
    preview: bool,
    drag: Option<Drag>,
    /// mouse in window pixels, for "light follows the cursor" (None = not over the window)
    light: Option<(f32, f32)>,
    settings: Option<Box<settings_win::SettingsWin>>,
    /// Quick Keys, shared with the Quick provider (the settings editor changes them live)
    quick_keys: Arc<parking_lot::RwLock<std::collections::BTreeMap<String, String>>>,
    /// the animations in use: the look's, adjusted to its era (Era motion, decision 109)
    anim: looks::Animations,
    /// List + preview layout: the right-hand pane's content (follows the selection, debounced)
    pane: Option<Peek>,
    tier: Tier,
    /// Windows' "Animation effects" is on
    motion: bool,

    editor: Editor,
    ghost: Option<String>,
    inline: Option<String>,
    filter: Filter,
    results: Vec<SearchResult>,
    lines: Vec<Line>,
    selected: usize,
    hover: Option<usize>,
    text_scroll: f32,
    norm: String,
    last_query: String,
    /// the user moved through the List (arrow keys / click): the bar echoes the selection
    navigated: bool,
    echo: Option<view::Echo>,
    echo_prev: Option<view::Echo>,

    gen: u64,
    results_gen: u64,
    results_final: bool,
    pending_enter: Option<PendingEnter>,
    cancel: Arc<AtomicBool>,
    req_tx: Sender<SearchReq>,
    resp_rx: Receiver<SearchResp>,
    icon_tx: Sender<IconReq>,
    icon_rx: Receiver<IconResp>,
    icon_gen: u64,
    peek_tx: Sender<PeekReq>,
    peek_rx: Receiver<PeekResp>,
    peek_gen: u64,

    visible: bool,
    closing: Option<Instant>,
    opened_at: Instant,
    anim_running: bool,
    last_tick: Instant,
    last_visual: (f32, f32),
    caret_on: bool,
    // springs
    open_s: Spring,
    panel: Spring,
    sel_y: Spring,
    sel_h: Spring,
    scroll: Spring,
    chips: Spring,
    echo_t: Spring,
    content: Spring,
    row_born: HashMap<String, Instant>,
    row_anim: Vec<f32>,

    icons: HashMap<String, Option<ID2D1Bitmap1>>,
    icon_pending: HashSet<String>,
    peek: Option<Peek>,
    menu: Option<Menu>,
    quicklook: Option<String>,
    status: String,

    hit: HitMap,
    snap: capture::Snap,
    win: RECT,
    work_rect: RECT,
    scale: f32,
    region_h: i32,
    hotkey_ok: bool,
    /// the fallback hotkey is registered because the real one is taken
    hotkey_fallback: bool,
    /// adaptive graphics level (crate::adapt): what this PC has proven it can run
    level: Level,
    started: Instant,
    /// GPU resets/removals seen in this run
    device_losses: u32,
    /// live capture (the settings window's glass) failed to start once in this run: don't retry
    live_failed: bool,
    /// a screenshot key (Win+Shift, PrtSc) was pressed while the bar had focus (decision 161)
    snip_keys: Option<Instant>,
    /// the bar stays open because a screenshot tool has focus; `T_SNIP` watches it (decision 161)
    snipping: Option<Instant>,
    /// the bar is hidden from screen captures right now (only during a drag)
    capture_hidden: bool,
    /// something changed that the next tick must draw (cleared by every render)
    needs_render: bool,
    /// opened without keyboard focus: (foreground window at open, since). Watched by `T_FOCUS`
    unfocused: Option<(isize, Instant)>,
    balloon: Balloon,
    mouse_in_bar: bool,
    tracking_mouse: bool,
    swallow_space: bool,
    /// the last WM_KEYDOWN was an auto-repeat (a held key)
    key_repeat: bool,
    /// the monitor the bar is open on (live capture starts on it right after the first frame)
    mon: HMONITOR,
    mon_origin: (i32, i32),

    runner: Arc<command::Runner>,
    out_tx: Sender<command::Out>,
    out_rx: Receiver<command::Out>,
    out_gen: u64,
    stream: Option<StreamView>,
    chat: Vec<ai::Msg>,
    pending_confirm: Option<String>,
    prev_foreground: isize,
    update: Option<update::Update>,
    browser: Arc<browser::BrowserProvider>,
    /// a manual start opens the bar once the background-built glass arrives (or after `T_GFXWAIT`)
    show_when_ready: bool,
    /// when the bar last finished closing (an automatic update waits for a minute of this)
    last_closed: Instant,
}

static mut APP: *mut App = std::ptr::null_mut();

#[allow(static_mut_refs)]
fn app() -> Option<&'static mut App> {
    unsafe { APP.as_mut() }
}

// ------------------------------------------------------------------ entry

pub fn run() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    util::com_init_sta();
    qos::ui();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let selftest = args.iter().find(|a| a.starts_with("--selftest")).cloned();
    let crashtest = args.iter().any(|a| a == "--crashtest");
    let showtest = args.iter().any(|a| a == "--showtest");
    let testing = selftest.is_some() || crashtest || showtest;
    // crash log + graphics step-down + self-restart (see ui::guard)
    guard::install(guard::Opts { restart: !testing, quiet: testing });
    if crashtest {
        guard::crash_test();
    }
    if let Some(a) = selftest {
        let out = a.strip_prefix("--selftest=").map(str::to_string).unwrap_or_else(|| format!("{}\\glare-selftest.txt", std::env::var("TEMP").unwrap_or(".".into())));
        std::process::exit(self_test(&out));
    }
    let mut steps = quiet::Steps::new();
    // `--startup` = the sign-in launch (Run key); `--background` = tray only (Start menu shortcut,
    // older Run entries, startup scripts). Neither opens the bar.
    let startup = args.iter().any(|a| a == install::STARTUP_ARG);
    // started by the updater: the old version (this pid) is quitting (decision 155)
    let updated = args.iter().find_map(|a| a.strip_prefix("--updated=")).and_then(|p| p.parse::<u32>().ok());
    if let Some(pid) = updated {
        updating::wait_for_old(pid);
    }
    let background = startup || updated.is_some() || args.iter().any(|a| a == "--background");
    let show_now = args.iter().any(|a| a == "--show");
    // restarted after a crash: the old process still holds the single-instance lock for a moment
    let recovered = args.iter().find_map(|a| a.strip_prefix("--recovered=")).and_then(|p| p.parse::<u32>().ok());
    if let Some(pid) = recovered {
        // Windows may still be writing its crash report for the old process
        wait_for_exit(pid, 30_000);
    }

    // a new Glare.exe (Downloads, a manual update) replaces the one running in the tray, then
    // starts the installed copy. Done before taking the single-instance lock, so the installed
    // copy never finds the lock still held by this process.
    if install::needs_install() && !showtest {
        quit_running_glare();
        let pass: Vec<&str> = args.iter().map(String::as_str).filter(|a| !a.starts_with("--recovered") && !a.starts_with("--updated")).collect();
        if install::install_and_launch(&pass.join(" ")) {
            return;
        }
    }
    if !testing {
        install::ensure_startup_registered();
    }

    // single instance: tell a responsive running copy to show itself, or replace a hung one
    unsafe {
        let mut mutex = CreateMutexW(None, true, w!("Local\\Glare.Singleton"));
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        if exists && background {
            // A second sign-in/tray launch (two startup entries, the Start menu shortcut): one
            // look for the running Glare, no waiting and no ping, then exit at once (decision
            // 145). The running one opens the bar unless it started less than a minute ago.
            if let Some(h) = find_glare_window() {
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                if pid != 0 {
                    let _ = AllowSetForegroundWindow(pid);
                }
                let _ = PostMessageW(Some(h), WM_APP_SHOW, WPARAM(1), LPARAM(0));
            }
            return;
        }
        if exists {
            let mut existing = None;
            for _ in 0..20 {
                if let Some(h) = find_glare_window() {
                    existing = Some(h);
                    break;
                }
                std::thread::sleep(Duration::from_millis(75));
            }
            if let Some(h) = existing {
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                // If the existing instance answers, hand it focus. Only a copy that is really hung
                // is replaced: a busy one (still starting: graphics init, GPU benchmark, a slow
                // login) must never be killed — that left a graphics breadcrumb behind and the
                // next start stepped the graphics down for a crash that never happened (0.11).
                // (A --startup/--background launch never gets here: it never replaces anything.)
                let alive = instance_responds(h, pid) || !really_hung(h, pid);
                if alive {
                    if pid != 0 {
                        let _ = AllowSetForegroundWindow(pid);
                    }
                    let _ = PostMessageW(Some(h), WM_APP_SHOW, WPARAM(0), LPARAM(0));
                    return;
                }
                // Unresponsive / hung instance: terminate and take over cleanly so Glare always launches.
                log(&format!("existing Glare (pid {pid}) is unresponsive; terminating and taking over"));
                if pid != 0 && pid != std::process::id() {
                    if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid) {
                        let _ = TerminateProcess(p, 1);
                        let _ = WaitForSingleObject(p, 2000);
                        let _ = CloseHandle(p);
                    }
                }
                if let Ok(m) = mutex {
                    let _ = CloseHandle(m);
                }
                mutex = CreateMutexW(None, true, w!("Local\\Glare.Singleton"));
            } else {
                return;
            }
        }
        std::mem::forget(mutex);
    }
    steps.mark("lock");
    // Quiet Start (decisions 143–154): only what Alt+Space needs now; the rest on the warm-up thread
    let quiet = !testing && !show_now && recovered.is_none() && updated.is_none() && quiet::is_quiet_launch(startup, background);

    let graphics_note = guard::init();
    let cfg = Config::load();
    crate::switches::set(cfg.switches.clone());
    *live::SEARCH_URL.write() = cfg.web_search_url.clone();
    layouts::install_from_system();
    let offset = local_utc_offset();
    let store = Arc::new(Store::open(&config::data_dir().join("glare.db"), offset).unwrap_or_else(|_| Store::in_memory()));

    steps.mark("config");

    // providers start empty: Boot Snapshots load on the first open or in the warm-up (decision 153)
    let apps = AppsProvider::deferred();
    let settings_prov = settings::SettingsProvider::deferred();
    let recent = files::RecentProvider::deferred();
    let local_index = LocalIndexProvider::deferred(cfg.max_file_results);
    let mut engine = Engine::new(store.clone());
    engine.add(apps.clone());
    engine.add(settings_prov.clone());
    engine.add(recent.clone());
    engine.add(local_index.clone());
    engine.add(files::FilesProvider::new(cfg.excluded_paths.clone(), cfg.max_file_results));
    let quick_keys = Arc::new(parking_lot::RwLock::new(cfg.quick_keys.clone()));
    engine.add(Arc::new(QuickProvider { quick_keys: quick_keys.clone(), utc_offset: offset, notes_path: system::notes_path(), store: store.clone() }));
    engine.add(Arc::new(ClipboardProvider { store: store.clone() }));
    engine.add(Arc::new(CommandProvider));
    engine.add(Arc::new(AiRowProvider));
    engine.add(Arc::new(live::LiveProvider::new(cfg.default_city.clone(), cfg.default_currency.clone())));
    let browser = browser::BrowserProvider::deferred();
    engine.add(browser.clone());
    let (programs_prov, terminal_prov) = add_windows_providers(&mut engine, &apps, &cfg, true);
    engine.add(Arc::new(crate::prefs::GlareSettingsProvider));
    engine.add(Arc::new(live::WebSuggestProvider));
    // the helper threads start with the first search (decision 154)
    engine.use_threads(qos::search_helpers(), Some(search_thread_init));
    let engine = Arc::new(engine);
    let hot_cache = HotCache::new();
    *crate::search::extra::AI_LABEL.write() = ai::provider_label(&cfg);
    steps.mark("providers");

    let Some(hwnd) = create_window() else {
        log("failed to create Glare window");
        return;
    };
    // 0.13: the bar is NOT excluded from screen captures, so Win+Shift+S, PrtSc, ShareX, OBS …
    // see it (decision 160). Its glass is a snapshot taken while the window is hidden (open) or
    // briefly excluded (drag): it never sees itself.
    guard::set_window(hwnd);
    link::allow(hwnd);
    running::start(hwnd);
    spawn_vsync(hwnd);
    log(&qos::describe());

    // workers
    let (req_tx, req_rx) = unbounded::<SearchReq>();
    let (resp_tx, resp_rx) = unbounded::<SearchResp>();
    spawn_search_worker(engine.clone(), store.clone(), hot_cache.clone(), apps.clone(), req_rx, resp_tx, hwnd);
    let (icon_tx, icon_req_rx) = unbounded::<IconReq>();
    let (icon_resp_tx, icon_rx) = unbounded::<IconResp>();
    spawn_icon_worker(icon_req_rx, icon_resp_tx, hwnd);
    let (peek_tx, peek_req_rx) = unbounded::<PeekReq>();
    let (peek_resp_tx, peek_rx) = unbounded::<PeekResp>();
    spawn_peek_worker(store.clone(), peek_req_rx, peek_resp_tx, hwnd);

    let scale = primary_scale();
    let (windows_dark, win_accent) = system_theme();
    let look = cfg.looks().clone();
    let look_anim = look.motion();
    view::set_metrics(look.metrics());
    let theme = Theme::for_looks(&look, windows_dark, win_accent);
    let (out_tx, out_rx) = unbounded::<command::Out>();
    clipboard::start_listening(hwnd);
    let motion = super::anim::system_animations_on();
    let mut a = Box::new(App {
        hwnd,
        fallback_hwnd: None,
        safe_show: 0,
        cfg,
        store: store.clone(),
        engine: engine.clone(),
        hot_cache: hot_cache.clone(),
        apps: apps.clone(),
        local_index: local_index.clone(),
        recent,
        settings_prov,
        programs_prov,
        terminal_prov,
        gfx: None,
        fonts: None,
        theme,
        look,
        windows_dark,
        win_accent,
        pc: PcInfo::default(),
        monitor_name: String::new(),
        preview: false,
        drag: None,
        light: None,
        settings: None,
        anim: look_anim,
        quick_keys: quick_keys.clone(),
        pane: None,
        tier: Tier::Full,
        motion,
        editor: Editor::default(),
        ghost: None,
        inline: None,
        filter: Filter::None,
        results: Vec::new(),
        lines: Vec::new(),
        selected: 0,
        hover: None,
        text_scroll: 0.0,
        norm: String::new(),
        last_query: String::new(),
        navigated: false,
        echo: None,
        echo_prev: None,
        gen: 0,
        results_gen: 0,
        results_final: true,
        pending_enter: None,
        cancel: Arc::new(AtomicBool::new(false)),
        req_tx,
        resp_rx,
        icon_tx,
        icon_rx,
        icon_gen: 0,
        peek_tx,
        peek_rx,
        peek_gen: 0,
        visible: false,
        closing: None,
        opened_at: Instant::now(),
        anim_running: false,
        last_tick: Instant::now(),
        last_visual: (-1.0, -1.0),
        caret_on: true,
        // Apple-like springs: response (s), damping ratio
        open_s: Spring::new(1.0, 0.36, 0.68),
        panel: Spring::new(0.0, 0.34, 0.86),
        sel_y: Spring::new(0.0, 0.22, 0.88),
        sel_h: Spring::new(0.0, 0.22, 0.9),
        scroll: Spring::new(0.0, SCROLL_RESPONSE, 1.0),
        chips: Spring::new(0.0, 0.24, 1.0),
        echo_t: Spring::new(1.0, 0.2, 1.0),
        content: Spring::new(1.0, 0.22, 1.0),
        row_born: HashMap::new(),
        row_anim: Vec::new(),
        icons: HashMap::new(),
        icon_pending: HashSet::new(),
        peek: None,
        menu: None,
        quicklook: find_quicklook(),
        status: String::new(),
        hit: HitMap { rows: vec![], chips: vec![] },
        snap: capture::Snap::new(),
        win: RECT::default(),
        work_rect: RECT::default(),
        scale,
        region_h: -1,
        hotkey_ok: false,
        hotkey_fallback: false,
        level: guard::level(),
        started: Instant::now(),
        device_losses: 0,
        live_failed: false,
        snip_keys: None,
        snipping: None,
        capture_hidden: false,
        needs_render: false,
        unfocused: None,
        balloon: Balloon::None,
        mouse_in_bar: false,
        tracking_mouse: false,
        swallow_space: false,
        key_repeat: false,
        mon: HMONITOR::default(),
        mon_origin: (0, 0),
        runner: command::Runner::new(),
        out_tx,
        out_rx,
        out_gen: 0,
        stream: None,
        chat: Vec::new(),
        pending_confirm: None,
        prev_foreground: 0,
        update: None,
        browser,
        show_when_ready: false,
        last_closed: Instant::now(),
    });
    unsafe { APP = &mut *a };

    let a = app().unwrap();
    steps.mark("window");
    add_tray_icon(hwnd);
    a.register_hotkey();
    steps.mark("tray+hotkey");
    // Graphics are created once and reused (flat memory), but never on this thread at start: the
    // driver can take half a minute while Windows signs in, and a window that doesn't answer
    // stalls other programs (decision 143). A manual start builds them right away on their own
    // thread; a sign-in start leaves them to the warm-up. Failure → Emergency Fallback (ADR 0008).
    if !quiet {
        a.request_gfx();
    }
    let gfx_for_warmup = if quiet { Some(a.gfx_params()) } else { None };
    quiet::spawn_warmup(quiet::Warm {
        quiet,
        started: steps.started(),
        gfx: gfx_for_warmup,
        hwnd: hwnd.0 as isize,
        engine: engine.clone(),
        store: store.clone(),
        hot_cache: hot_cache.clone(),
        apps: apps.clone(),
        settings_prov: a.settings_prov.clone(),
        recent: a.recent.clone(),
        browser: a.browser.clone(),
        programs_prov: a.programs_prov.clone(),
        terminal_prov: a.terminal_prov.clone(),
        local_index: local_index.clone(),
        excluded: a.cfg.excluded_paths.clone(),
        index_paths: a.cfg.index_paths.clone(),
        prewarm_top: a.cfg.prewarm_top_apps,
    });
    unsafe {
        SetTimer(Some(hwnd), T_REMIND, 5_000, None);
        SetTimer(Some(hwnd), T_AI, 60_000, None);
    }

    log(&format!("started {} | graphics: {} | hotkey {}: {}", update::version(), a.level.label(), a.cfg.hotkey, if a.hotkey_ok { "ok" } else { "taken" }));
    if updated.is_some() {
        updating::finish_update(hwnd);
    }
    log(&format!("startup ({}): {}", if quiet { "Quiet Start, warm-up waits for the PC to settle" } else { "normal" }, steps.line()));
    if let Some(report) = guard::take_unseen_report() {
        let st = guard::state();
        let level = if st.level == Level::Full { String::new() } else { format!(" Graphics now: {}.", st.level.label()) };
        let title = if recovered.is_some() { "Glare restarted after a crash" } else { "Glare crashed last time" };
        a.notify_open(title, &format!("Click to open the crash report: it says what failed and where.{level}"), report);
    } else if let Some(n) = graphics_note {
        system::notify(hwnd, "Glare", &n);
    }
    if show_now || (!background && recovered.is_none()) {
        if a.gfx.is_none() && quiet::gfx_pending() {
            // the glass is being built: open with it as soon as it's ready, or plain after 2 s
            a.show_when_ready = true;
            unsafe {
                SetTimer(Some(hwnd), quiet::T_GFXWAIT, 2_000, None);
            }
        } else {
            a.show();
        }
    }
    if showtest {
        SHOWTEST.store(true, Ordering::Relaxed);
        log("showtest: started");
        unsafe {
            SetTimer(Some(hwnd), T_SHOWTEST, 700, None);
        }
    }
    if !a.hotkey_ok {
        // non-blocking: the old message box stopped Glare until you clicked OK
        system::notify(hwnd, "Glare is in the tray", &a.hotkey_message());
    }

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    remove_tray_icon(hwnd);
    if let Some(a) = app() {
        a.runner.stop();
    }
    ai::shutdown();
    guard::clean_exit();
}

/// Wait (up to `ms`) for a process to end.
fn wait_for_exit(pid: u32, ms: u32) {
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(h, ms);
            let _ = CloseHandle(h);
        }
    }
}

/// One quick ping (500 ms) of a running Glare's window.
fn instance_responds(h: HWND, _pid: u32) -> bool {
    unsafe { SendMessageTimeoutW(h, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, 500, None).0 != 0 }
}

/// A running Glare counts as hung only when it is at least 30 s old (past its own start-up)
/// and still hasn't answered after about 6 s of pings. Anything less is just busy.
fn really_hung(h: HWND, pid: u32) -> bool {
    if pid == 0 || pid == std::process::id() || process_age_secs(pid).map_or(true, |s| s < 30) {
        return false;
    }
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(6) {
        if instance_responds(h, pid) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    true
}

/// Seconds since a process started (None if it can't be read).
fn process_age_secs(pid: u32) -> Option<u64> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let ok = GetProcessTimes(p, &mut c, &mut e, &mut k, &mut u).is_ok();
        let _ = CloseHandle(p);
        if !ok {
            return None;
        }
        let ft = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        let now = ft(windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime());
        Some(now.saturating_sub(ft(c)) / 10_000_000)
    }
}

/// Find an existing Glare main or Emergency Fallback window.
fn find_glare_window() -> Option<HWND> {
    unsafe {
        FindWindowW(CLASS, PCWSTR::null())
            .ok()
            .filter(|h| !h.is_invalid())
            .or_else(|| FindWindowW(fallback::CLASS_FALLBACK, PCWSTR::null()).ok().filter(|h| !h.is_invalid()))
    }
}

/// Ask a running Glare to quit and wait for it, so its exe can be replaced.
fn quit_running_glare() {
    unsafe {
        let Some(h) = find_glare_window() else { return };
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return;
        }
        let _ = PostMessageW(Some(h), WM_APP_QUIT, WPARAM(0), LPARAM(0));
        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid) {
            if WaitForSingleObject(p, 5000) != WAIT_OBJECT_0 {
                let _ = TerminateProcess(p, 0); // hung: it can't be saved anyway
                let _ = WaitForSingleObject(p, 2000);
            }
            let _ = CloseHandle(p);
        }
    }
}

/// Which launcher probably holds the hotkey (they all default to Alt+Space).
fn hotkey_owner_guess() -> Option<&'static str> {
    let known = [
        ("flow.launcher.exe", "Flow Launcher"),
        ("powertoys.powerlauncher.exe", "PowerToys Run"),
        ("powertoys.cmdpal.ui.exe", "PowerToys Command Palette"),
        ("wox.exe", "Wox"),
        ("listary.exe", "Listary"),
        ("raycast.exe", "Raycast"),
        ("keypirinha-x64.exe", "Keypirinha"),
        ("everything.exe", "Everything"),
    ];
    let procs = services::processes();
    known.iter().find(|(exe, _)| procs.iter().any(|p| p.exe.eq_ignore_ascii_case(exe))).map(|(_, n)| *n)
}

/// CI only: another program adds a folder to the user's PATH while Glare runs; the PowerShell that
/// Glare then opens from its app list must find a tool in it (decision 164).
fn fresh_path_launch_test(engine: &Engine, cancel: &AtomicBool) -> (bool, String) {
    use std::os::windows::process::CommandExt;
    let dir = std::env::temp_dir().join(format!("glare-path-{}", std::process::id()));
    let out = dir.join("found.txt");
    let d = dir.to_string_lossy().to_string();
    if std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join("glarefresh.cmd"), "@echo off\r\n")).is_err() {
        return (false, "couldn't write the test tool".into());
    }
    let ps = |script: &str| {
        std::process::Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", script]).creation_flags(0x0800_0000).status().map(|s| s.success()).unwrap_or(false)
    };
    // the opened window reports through its profile, then closes
    let Some(docs) = util::known_folder("{FDD39AD0-238F-46AF-ADB4-6C85480369C7}") else { return (false, "no Documents folder".into()) };
    let profile = std::path::PathBuf::from(docs).join("WindowsPowerShell").join("profile.ps1");
    if profile.exists() {
        return (false, "a PowerShell profile is already there".into());
    }
    let _ = std::fs::create_dir_all(profile.parent().unwrap());
    let script = format!("$c = Get-Command glarefresh -ErrorAction SilentlyContinue\r\n\"found=$($c.Source) end\" | Set-Content -LiteralPath '{}'\r\n[Environment]::Exit(0)\r\n", out.display());
    let _ = std::fs::write(&profile, script);

    let set = ps(&format!("[Environment]::SetEnvironmentVariable('Path', [Environment]::GetEnvironmentVariable('Path','User') + ';{d}', 'User')"));
    let stale = !environ::path_has(&d);
    let qq = Query::parse("windows powershell", Filter::None);
    let app = engine.rank(&qq, engine.search(&qq, false, cancel)).into_iter().map(|x| x.action).find(|a| matches!(a, Action::LaunchApp { parsing, .. } if parsing.to_lowercase().ends_with("\\powershell.exe")));
    let launched = app.as_ref().map(|a| actions::execute(a, &actions::Mods { ctrl: false, admin: false }, &Config::default())).unwrap_or(false);
    let t = Instant::now();
    let mut found = String::new();
    while launched && t.elapsed() < Duration::from_secs(45) {
        found = std::fs::read_to_string(&out).unwrap_or_default();
        if found.contains(" end") {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let took = t.elapsed();
    // never leave its window open: CI waits for every process the self-test started
    ps(&format!("Get-CimInstance Win32_Process -Filter \"ParentProcessId={} AND Name='powershell.exe'\" | Where-Object ProcessId -ne $PID | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force }}", std::process::id()));

    let _ = std::fs::remove_file(&profile);
    ps(&format!("[Environment]::SetEnvironmentVariable('Path', ([Environment]::GetEnvironmentVariable('Path','User') -replace [regex]::Escape(';{d}'), ''), 'User')"));
    let _ = environ::refresh();
    let cleaned = !environ::path_has(&d);
    let _ = std::fs::remove_dir_all(&dir);
    let ok = set && stale && launched && found.to_lowercase().contains("glarefresh.cmd") && cleaned;
    (ok, format!("PATH edited: {set}, Glare's own copy was old: {stale}, launched {app:?}: {launched}, {} after {took:?}, removed again: {cleaned}", found.trim()))
}

/// `glare.exe --selftest=report.txt`: exercises graphics (shaders, glass, text) and every provider
/// without showing anything. Used by CI on a GPU-less runner (falls back to WARP).
fn self_test(out: &str) -> i32 {
    use std::fmt::Write as _;
    let mut r = String::new();
    let mut ok = true;
    let mut check = |name: &str, pass: bool, detail: String, r: &mut String| {
        let _ = writeln!(r, "[{}] {name}: {detail}", if pass { "PASS" } else { "FAIL" });
        if !pass {
            ok = false;
        }
    };

    layouts::install_from_system();
    let sc = super::gfx::compile_check();
    check("shaders compile", sc.is_ok(), format!("{sc:?}"), &mut r);
    check("emergency fallback (plain GDI)", fallback::self_test(), "created + painted without GPU".into(), &mut r);
    let Some(hwnd) = create_window() else {
        check("create window", false, "CreateWindowExW failed".into(), &mut r);
        let _ = std::fs::write(out, &r);
        return 1;
    };
    let (wd, hd) = view::window_size_dip();
    let t = Instant::now();
    let mut gfx_fonts: Option<(Gfx, Fonts)> = None;
    match Gfx::new(hwnd, wd as u32, hd as u32, 1.0, false) {
        Ok(mut g) => {
            check("graphics", true, format!("device + shaders in {:?}{}", t.elapsed(), if g.software { " (WARP, no GPU)" } else { "" }), &mut r);
            let px = vec![128u8; (g.width * g.height * 4) as usize];
            g.upload_backdrop(&px, g.width, g.height);
            g.blur_backdrop(1.3);
            let k = test_glass(&g, true);
            let ms = g.bench_glass(&k);
            let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0);
            let ram = total_ram_gb();
            let lite = g.software || ms > 6.0 || ram <= 4.1 || threads <= 2;
            let _ = writeln!(r, "[INFO] tier: {} (glass pass {ms:.2} ms, {}, {ram:.1} GB RAM, {threads} threads)", if lite { "Lite" } else { "Full" }, if g.software { "software" } else { "GPU" });
            let fonts = Fonts::new(&g.dwrite, "");
            let end = draw_test_frame(&g, &fonts, &sample_results(), true);
            check("direct2d frame (list)", end.is_ok(), format!("{end:?}"), &mut r);
            g.set_lite(true);
            g.blur_backdrop(1.3);
            let end = draw_test_frame(&g, &fonts, &sample_results(), false);
            check("lite tier frame", end.is_ok(), format!("{end:?}"), &mut r);
            g.set_lite(false);
            let _ = g.present();

            // Live capture hands frames to us from a Windows worker thread while we draw on this
            // one; the device must be multithread-protected (0.3.x crashed in the driver without it).
            use windows::core::Interface as _;
            let mt = g.device.cast::<windows::Win32::Graphics::Direct3D11::ID3D11Multithread>().map(|m| unsafe { m.GetMultithreadProtected().as_bool() });
            check("device multithread-protected", matches!(mt, Ok(true)), format!("{mt:?}"), &mut r);

            // Full tier exactly like opening Glare on a fast PC: live capture running while frames
            // are drawn and presented as fast as they come.
            let mon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
            match Live::start(&g.dxgi_device, mon, (0, 0), hwnd) {
                Ok(live) => {
                    let t = Instant::now();
                    let (mut frames, mut drawn) = (0, 0);
                    let mut err = None;
                    while t.elapsed() < Duration::from_secs(3) {
                        if let Some(tex) = live.latest(&capture::WHOLE) {
                            frames += 1;
                            g.copy_backdrop_from(&tex, 0, 0, 0, 0);
                            g.blur_backdrop(1.3);
                        }
                        if let Err(e) = draw_test_frame(&g, &fonts, &sample_results(), true).and_then(|_| g.present()) {
                            err = Some(e);
                            break;
                        }
                        drawn += 1;
                    }
                    drop(live);
                    check("full tier + live capture", err.is_none(), format!("{frames} captured frames, {drawn} frames drawn in 3 s{}", err.map(|e| format!(", error {e:?}")).unwrap_or_default()), &mut r);
                }
                Err(e) => {
                    let _ = writeln!(r, "[INFO] live capture unavailable here ({e:?}): Glare uses snapshot glass on such PCs");
                }
            }
            // its own window: DirectComposition allows one composition target per window
            if let Some(hwnd_sw) = create_window() {
                match Gfx::new(hwnd_sw, wd as u32, hd as u32, 1.0, true) {
                    Ok(sw) => {
                        let end = draw_test_frame(&sw, &fonts, &sample_results(), false).and_then(|_| sw.present());
                        check("software rendering (safe level)", end.is_ok() && sw.software, format!("{end:?}"), &mut r);
                    }
                    Err(e) => check("software rendering (safe level)", false, format!("{e:?}"), &mut r),
                }
                unsafe {
                    let _ = DestroyWindow(hwnd_sw);
                }
            } else {
                check("software rendering (safe level)", false, "CreateWindowExW failed".into(), &mut r);
            }
            let st = guard::state();
            let _ = writeln!(r, "[INFO] graphics level on this machine: {} {}", st.level.label(), st.reason);

            // the snapshot of what's behind the bar: grab, grab at a new size, free (0.2–0.5.10
            // overflowed the stack here on the first open)
            let mut snap = capture::Snap::new();
            let a1 = snap.grab(0, 0, 640, 200).is_some();
            let a2 = snap.grab(10, 10, 800, 320).is_some();
            let a3 = snap.grab(10, 10, 800, 320).is_some();
            drop(snap);
            check("snapshot buffer (grab, resize, reuse, free)", a1 && a2 && a3, format!("{a1} {a2} {a3}"), &mut r);

            // a bug in one part is contained: report written, Glare keeps running
            let caught: Option<u32> = crate::catch::guarded("self-test", || panic!("contained panic (self-test)"));
            let report = crash::latest().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
            let fix = report.lines().find(|l| l.starts_with("Fix here")).unwrap_or("").to_string();
            check(
                "contained panic → report, keeps running",
                caught.is_none() && report.contains("kept running") && fix.contains("app.rs"),
                if fix.is_empty() { "no report".into() } else { fix },
                &mut r,
            );
            gfx_fonts = Some((g, fonts));
        }
        // build machines have no desktop/GPU: report, don't fail (shaders are checked above)
        Err(e) => {
            let _ = writeln!(r, "[WARN] graphics device unavailable here: {e:?}");
        }
    }

    let store = Arc::new(Store::in_memory());
    let apps = AppsProvider::new();
    let (tx, rx) = std::sync::mpsc::channel();
    apps.refresh_if_stale(Duration::ZERO, move || {
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(Duration::from_secs(60));
    let n_apps = apps.apps().len();
    check("apps", n_apps > 5, format!("{n_apps} Start menu apps"), &mut r);
    let sp = settings::SettingsProvider::new();
    std::thread::sleep(Duration::from_secs(8));
    check("settings", sp.count() > 80, format!("{} settings/control panel entries", sp.count()), &mut r);

    let mut engine = Engine::new(store.clone());
    engine.add(apps.clone());
    engine.add(sp);
    engine.add(files::RecentProvider::new());
    engine.add(files::FilesProvider::new(vec![], 12));
    engine.add(Arc::new(QuickProvider { quick_keys: Arc::new(parking_lot::RwLock::new(Config::default().quick_keys)), utc_offset: 7200, notes_path: system::notes_path(), store: store.clone() }));
    engine.add(Arc::new(ClipboardProvider { store: store.clone() }));
    engine.add(Arc::new(CommandProvider));
    engine.add(Arc::new(AiRowProvider));
    engine.add(Arc::new(live::LiveProvider::new("Sofia".into(), "EUR".into())));
    add_windows_providers(&mut engine, &apps, &Config::default(), false);
    let br = browser::BrowserProvider::new();
    br.load_now();
    let _ = writeln!(r, "[INFO] browsers: {} bookmarks/history entries", br.count());
    engine.add(br);
    let cancel = AtomicBool::new(false);
    for (q, expect) in [("notepad", "Notepad"), ("2+2*3", "8"), ("5 km to mi", "3.1"), ("mouse", ""), ("hklm\\software", "HKEY_LOCAL_MACHINE\\software"), ("C:\\Windows\\", "")] {
        let qq = Query::parse(q, Filter::None);
        let t = Instant::now();
        let mut all = engine.search(&qq, false, &cancel);
        all.extend(engine.search(&qq, true, &cancel));
        let res = engine.rank(&qq, all);
        let top = res.first().map(|x| x.title.clone()).unwrap_or_default();
        let pass = !res.is_empty() && (expect.is_empty() || top.starts_with(expect));
        check(&format!("search '{q}'"), pass, format!("{} results in {:?}, top = {top}", res.len(), t.elapsed()), &mut r);
    }
    // Version C: QoS + parallel fast pass on the fast cores, open-window scan (decisions 62, 65)
    let _ = writeln!(r, "[INFO] {}", qos::describe());
    {
        let queries = ["notepad", "s", "set", "control", "2+2*3"];
        let time_fast = |e: &Engine, c: &Arc<AtomicBool>| {
            let t = Instant::now();
            let mut keys = Vec::new();
            for _ in 0..10 {
                for q in queries {
                    let qq = Query::parse(q, Filter::None);
                    // the top rows (the tail can differ by a recent file between runs)
                    keys.push(e.rank(&qq, e.search_fast(&qq, c)).into_iter().take(3).map(|x| x.key).collect::<Vec<_>>());
                }
            }
            (t.elapsed() / (10 * queries.len() as u32), keys)
        };
        let c = Arc::new(AtomicBool::new(false));
        let (one_t, one_k) = time_fast(&engine, &c);
        engine.use_threads(qos::search_helpers(), Some(search_thread_init));
        let (many_t, many_k) = time_fast(&engine, &c);
        check(
            "parallel fast pass = one-thread results",
            one_k == many_k,
            format!("{} helpers: {many_t:?} per search vs {one_t:?} on one thread", engine.helper_threads()),
            &mut r,
        );
    }
    let t = Instant::now();
    let wins = running::scan_now();
    let sw = running::find("Microsoft.Windows.Explorer", None);
    check("open-window scan", true, format!("{} switchable windows in {:?}, Explorer window: {}", wins.len(), t.elapsed(), sw.is_some()), &mut r);

    let qq = Query::parse("spo", Filter::None);
    let g = complete::complete(&qq.text, Some("Spotify"), &store);
    check("tab completion", g.as_deref() == Some("tify"), format!("{g:?}"), &mut r);
    let hc = HotCache::new();
    let pre = hc.warm(&engine, &store, &["notepad".into(), "2+2*3".into()]);
    let hc_hit = hc.get("notepad", Filter::None).and_then(|e| e.results.first().map(|x| x.title.clone()));
    check("hot query cache", hc_hit.as_deref() == Some("Notepad") && !pre.is_empty(), format!("top = {hc_hit:?}, {} preloaded", pre.len()), &mut r);
    let li = LocalIndexProvider::new(12);
    let _ = writeln!(r, "[INFO] local file index snapshot: {} entries", li.count());
    let n = import::import_typed_history(&store);
    check("history import", true, format!("{n} typed entries"), &mut r);

    // build 2/3 pieces
    for (q, expect) in [
        ("timer 5m", "Start a 5 min timer"),
        ("remind me in 10 min to stretch", "Remind me"),
        ("lock", "Lock PC"),
        ("downloads", "Downloads"),
        ("command: Get-Date", "Get-Date"),
        ("ai: hello", "hello"),
        ("yt cats", "yt: cats"),
        ("weather sofia", ""),
        ("100 usd to eur", ""),
        ("define serendipity", "serendipity"),
        ("time in tokyo", ""),
    ] {
        let qq = Query::parse(q, Filter::None);
        let t = Instant::now();
        let mut all = engine.search(&qq, false, &cancel);
        all.extend(engine.search(&qq, true, &cancel));
        let res = engine.rank(&qq, all);
        let top = res.first().map(|x| format!("{} | {}", x.title, x.subtitle)).unwrap_or_default();
        let pass = res.first().map(|x| expect.is_empty() || x.title.starts_with(expect)).unwrap_or(false);
        check(&format!("search '{q}'"), pass, format!("{} results in {:?}, top = {top}", res.len(), t.elapsed()), &mut r);
    }
    // Version B: integrations with the rest of Windows
    for (q, min, expect) in [
        ("uninstall", 2usize, "Uninstall"),
        ("top ram", 3, ""),
        ("service spooler", 1, ""),
        ("restart spooler", 1, "Restart"),
        ("ip", 2, ""),
        ("specs", 3, ""),
        ("emoji fire", 1, "🔥"),
        ("env path", 2, ""),
        ("startup", 1, ""),
        ("space", 1, ""),
        ("power plan", 1, ""),
        ("volume 30", 1, "Set volume to 30%"),
        ("brightness 50", 1, "Set brightness to 50%"),
        ("battery", 1, ""),
        ("uptime", 1, "Up "),
        ("wifi", 1, ""),
        ("restart explorer", 1, "Restart Windows Explorer"),
        ("airplane mode on", 1, "Airplane mode on"),
        ("use openrouter", 1, "Answer ai: with OpenRouter"),
        ("top cpu", 2, "CPU"),
    ] {
        let qq = Query::parse(q, Filter::None);
        let t = Instant::now();
        let mut all = engine.search(&qq, false, &cancel);
        all.extend(engine.search(&qq, true, &cancel));
        let res = engine.rank(&qq, all);
        let top = res.first().map(|x| format!("{} | {}", x.title, x.subtitle)).unwrap_or_default();
        // the expected row must be first (commands outrank learned guesses)
        let pass = res.len() >= min && res.first().map(|x| expect.is_empty() || x.title.starts_with(expect)).unwrap_or(false);
        check(&format!("search '{q}'"), pass, format!("{} results in {:?}, top = {top}", res.len(), t.elapsed()), &mut r);
    }
    // a typed key must reach nothing but the save row
    let qq = Query::parse("openrouter key sk-or-v1-0000000000000000000000", Filter::None);
    let mut all = engine.search(&qq, false, &cancel);
    all.extend(engine.search(&qq, true, &cancel));
    let res = engine.rank(&qq, all);
    check("secret query isolated", res.len() == 1 && res[0].title == "Save OpenRouter API key", format!("{} rows: {:?}", res.len(), res.iter().map(|x| x.title.clone()).collect::<Vec<_>>()), &mut r);
    let saved = crate::win::creds::save("Glare/SelfTest", "secret-123").is_ok();
    let back = crate::win::creds::load("Glare/SelfTest");
    let gone = crate::win::creds::delete("Glare/SelfTest");
    check("credential manager", saved && back.as_deref() == Some("secret-123") && gone, format!("save {saved}, load {:?}, delete {gone}", back.map(|_| "ok")), &mut r);
    let procs = services::processes();
    check("processes", procs.len() > 10, format!("{} programs running, biggest {} ({})", procs.len(), procs.first().map(|g| g.exe.clone()).unwrap_or_default(), procs.first().map(|g| services::mb(g.mem)).unwrap_or_default()), &mut r);
    check("protected processes", services::kill("csrss.exe").is_err(), "csrss.exe refused".into(), &mut r);
    let svcs = services::services();
    check("services", svcs.len() > 50, format!("{} services", svcs.len()), &mut r);
    let _ = writeln!(r, "[INFO] audio outputs: {:?}, volume {:?}", devices::outputs().iter().map(|d| d.name.clone()).collect::<Vec<_>>(), devices::volume());
    let _ = writeln!(r, "[INFO] power plans: {:?}", devices::plans().iter().map(|p| format!("{}{}", p.name, if p.active { " *" } else { "" })).collect::<Vec<_>>());
    let _ = writeln!(r, "[INFO] bluetooth devices: {}", devices::bluetooth_devices().len());
    let _ = writeln!(r, "[INFO] installed programs: {}", programs::installed(&apps).len());
    let _ = writeln!(r, "[INFO] Everything running: {}, WizTree: {:?}, Geek: {:?}", everything::available(), tools::find(tools::Tool::WizTree), tools::find(tools::Tool::Geek));
    let _ = writeln!(r, "[INFO] terminal profiles: {:?}, WSL: {:?}", terminal::terminal_profiles(), terminal::wsl_distros());
    let _ = writeln!(r, "[INFO] startup items: {}", terminal::startup_items().len());
    let _ = writeln!(r, "[INFO] {} · {} · {:.0} GB RAM · GPUs {:?}", sysinfo::windows_version(), sysinfo::cpu_name(), sysinfo::ram_gb(), sysinfo::gpus());
    let _ = writeln!(r, "[INFO] drives: {:?}", tools::drives().iter().map(|d| format!("{} {} free", d.root, tools::gb(d.free))).collect::<Vec<_>>());

    let qq = Query::parse("anything", Filter::Actions);
    let n_actions = engine.search(&Query::parse("", Filter::Actions), false, &cancel).len();
    let _ = qq;
    check("actions list (Ctrl+3)", n_actions > 20, format!("{n_actions} actions"), &mut r);

    let t = Instant::now();
    let resp = crate::win::http::get("https://api.github.com/repos/OctoPas647/glare", 8000);
    check("https (WinHTTP)", resp.as_ref().map(|x| x.status == 200).unwrap_or(false), format!("{:?} in {:?}", resp.map(|x| x.status), t.elapsed()), &mut r);

    util::set_clipboard_text("glare self-test clip");
    clipboard::capture(&store);
    let clips = store.clips(Some("self-test"), 5);
    check("clipboard capture", clips.len() == 1, format!("{} clip(s)", clips.len()), &mut r);
    let qq = Query::parse("", Filter::Clipboard);
    let res = engine.search(&qq, false, &cancel);
    check("clipboard list (Ctrl+4)", !res.is_empty(), format!("{} rows", res.len()), &mut r);

    let t = Instant::now();
    let fresh = environ::refresh();
    check("fresh environment", fresh, format!("{:?}", t.elapsed()), &mut r);
    // only on the CI machine: it edits the account's PATH and PowerShell profile
    if std::env::var_os("GITHUB_ACTIONS").is_some() {
        let (ok, how) = fresh_path_launch_test(&engine, &cancel);
        check("PATH changed after start reaches a launched PowerShell", ok, how, &mut r);
    }

    let (tx, rx) = unbounded::<command::Out>();
    let runner = command::Runner::new();
    let t = Instant::now();
    runner.run("Write-Output (6*7); Set-Location $env:TEMP", command::Sink { tx, hwnd: hwnd.0 as isize, gen: 1 });
    let mut cmd_out = String::new();
    let mut done = String::new();
    while t.elapsed() < Duration::from_secs(60) {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(command::Out::Text(_, s)) => cmd_out.push_str(&s),
            Ok(command::Out::Done(_, s)) => {
                done = s;
                break;
            }
            _ => {}
        }
    }
    let cwd = runner.cwd.lock().clone();
    check(
        "command: PowerShell",
        cmd_out.contains("42") && cwd.to_lowercase().contains("temp"),
        format!("{} → {:?}, cwd now {cwd}, {done}, {:?}", command::shell_exe(), cmd_out.trim(), t.elapsed()),
        &mut r,
    );
    let _ = writeln!(r, "[INFO] local AI at default endpoint: {}", if ai::is_up(&Config::default()) { "up" } else { "not running (expected here)" });
    let _ = writeln!(r, "[INFO] update check: {:?} (this build {})", update::check().map(|u| u.name), update::version());
    let dl = update::test_download();
    check("update download (streamed, size + exe header)", dl.is_ok(), dl.unwrap_or_else(|e| e), &mut r);
    let _ = writeln!(r, "[INFO] notes file: {}", system::notes_path());

    // flat memory: 50 rounds of searching + drawing must not grow the working set
    let queries = ["spo", "2x2", "notepad", "days until christmas", "mouse", "x^2=9", "c:\\windows\\", "20% off 50"];
    let mut samples = Vec::new();
    for round in 0..50 {
        for q in queries {
            let qq = Query::parse(q, Filter::None);
            let mut all = engine.search(&qq, false, &cancel);
            if round % 10 == 0 {
                all.extend(engine.search(&qq, true, &cancel));
            }
            let res = engine.rank(&qq, all);
            if let Some((g, f)) = &gfx_fonts {
                let _ = draw_test_frame(g, f, &res, round % 2 == 0);
                let _ = g.present();
            }
        }
        samples.push(working_set_mb());
    }
    let (first, last) = (samples[1], *samples.last().unwrap());
    let peak = samples.iter().cloned().fold(0.0f64, f64::max);
    let drift = last - first;
    let _ = writeln!(
        r,
        "[{}] memory over 50 search+draw rounds: {first:.1} MB -> {last:.1} MB (peak {peak:.1} MB, drift {drift:+.1} MB)",
        if drift < 6.0 { "PASS" } else { "WARN" }
    );
    let mut mem = windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS::default();
    unsafe {
        let _ = windows::Win32::System::ProcessStatus::GetProcessMemoryInfo(GetCurrentProcess(), &mut mem, std::mem::size_of_val(&mem) as u32);
    }
    let _ = writeln!(r, "[INFO] working set {:.1} MB, private {:.1} MB", mem.WorkingSetSize as f64 / 1048576.0, mem.PagefileUsage as f64 / 1048576.0);
    let _ = std::fs::write(out, &r);
    if ok {
        0
    } else {
        1
    }
}

/// Version B: Everything, WizTree/drives, programs (uninstall), services & processes, devices,
/// system info, Terminal/WSL/startup/env/emoji.
/// `deferred`: Quiet Start (no Boot Snapshot read, no refresh thread until the warm-up).
fn add_windows_providers(engine: &mut Engine, apps: &Arc<AppsProvider>, cfg: &Config, deferred: bool) -> (Arc<programs::ProgramsProvider>, Arc<terminal::TerminalProvider>) {
    engine.add(everything::EverythingProvider::new(cfg.excluded_paths.clone(), cfg.max_file_results));
    engine.add(tools::shared());
    let programs_prov = if deferred { programs::ProgramsProvider::deferred(apps.clone()) } else { programs::ProgramsProvider::new(apps.clone()) };
    engine.add(programs_prov.clone());
    engine.add(Arc::new(services::ServicesProvider));
    engine.add(Arc::new(services::CpuProvider));
    engine.add(Arc::new(devices::DevicesProvider));
    engine.add(Arc::new(devices::SlowDevicesProvider));
    engine.add(Arc::new(sysinfo::SysInfoProvider));
    engine.add(Arc::new(sysinfo::WifiProvider));
    let terminal_prov = if deferred { terminal::TerminalProvider::deferred() } else { terminal::TerminalProvider::new() };
    engine.add(terminal_prov.clone());
    (programs_prov, terminal_prov)
}

fn working_set_mb() -> f64 {
    let mut mem = windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS::default();
    unsafe {
        let _ = windows::Win32::System::ProcessStatus::GetProcessMemoryInfo(GetCurrentProcess(), &mut mem, std::mem::size_of_val(&mem) as u32);
    }
    mem.WorkingSetSize as f64 / 1_048_576.0
}

fn test_glass(g: &Gfx, full: bool) -> GlassConsts {
    let mut k = GlassConsts::default();
    let b = view::bar_rect();
    let p = view::panel_rect(300.0);
    k.bar = [b.left, b.top, b.right - b.left, b.bottom - b.top];
    k.panel = [p.left, p.top, p.right - p.left, 300.0];
    k.radii = [28.0, 24.0, 1.0, 1.0];
    k.params = [26.0, 22.0, 0.7, 0.6];
    k.params2 = [g.width as f32, g.height as f32, 0.0, 1.0];
    k.params3 = [0.3, 26.0, 1.25, 1.0];
    k.quality = [if full { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0];
    k
}

fn sample_results() -> Vec<SearchResult> {
    let mut v = vec![
        SearchResult::new("calc:2x2", "4", Category::Answer).sub("2 × 2").icon(Icon::Glyph('\u{E8EF}')),
        SearchResult::new("app:notepad", "Notepad", Category::TopHit).sub("Application").icon(Icon::Glyph('\u{E7C3}')),
        SearchResult::new("file:c:\\x.txt", "x.txt", Category::Documents).sub("C:\\Users\\me\\Documents\\very\\long\\path\\to\\x.txt"),
    ];
    for i in 0..12 {
        v.push(SearchResult::new(format!("set:{i}"), format!("Setting number {i}"), Category::Settings).sub("Settings"));
    }
    v
}

/// One full frame (glass + bar + list with echo/inline) like the app draws it.
fn draw_test_frame(g: &Gfx, fonts: &Fonts, results: &[SearchResult], full: bool) -> windows::core::Result<()> {
    let k = test_glass(g, full);
    g.draw_glass(&k);
    let lines = view::lines(results);
    let anim: Vec<f32> = (0..results.len()).map(|i| if i % 3 == 0 { 0.5 } else { 1.0 }).collect();
    let mut ed = Editor::default();
    ed.set("2x2");
    let icons = HashMap::new();
    let echo = view::Echo { typed: "no".into(), name: "Notepad".into(), kind: "Application".into() };
    let f = Frame {
        editor: &ed,
        ghost: None,
        inline: Some("= 4"),
        echo: if full { Some(&echo) } else { None },
        echo_prev: None,
        echo_t: 0.5,
        caret_on: true,
        filter: Filter::None,
        results,
        lines: &lines,
        selected: 1.min(results.len().saturating_sub(1)),
        sel_y: 60.0,
        sel_h: view::m().row_h,
        hover: Some(2),
        row_hover: true,
        scroll: 0.0,
        panel_h: view::panel_height_for(&lines, results, false),
        text_scroll: 0.0,
        icons: &icons,
        row_anim: &anim,
        chips_alpha: if full { 0.7 } else { 0.0 },
        content_alpha: 1.0,
        status: "",
        placeholder: "Search or Ask",
        stream: None,
        peek: None,
        pane: None,
    };
    unsafe {
        g.d2d.BeginDraw();
        let p = Painter::new(&g.d2d, &g.d2d_brush, &g.dwrite, fonts, Theme::new(true, (0.0, 0.47, 0.84)), 1.0);
        view::draw(&p, &f);
        g.d2d.EndDraw(None, None)
    }
}

fn local_utc_offset() -> i64 {
    use windows::Win32::System::Time::*;
    unsafe {
        let mut tz = TIME_ZONE_INFORMATION::default();
        let r = GetTimeZoneInformation(&mut tz);
        let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { tz.StandardBias };
        -(bias as i64) * 60
    }
}

fn create_window() -> Option<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: appicon::class_icons().0,
            hIconSm: appicon::class_icons().1,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let (w, h) = view::window_size_dip();
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CLASS,
            w!("Glare"),
            WS_POPUP,
            0,
            0,
            w as i32,
            h as i32,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .or_else(|_| {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                CLASS,
                w!("Glare"),
                WS_POPUP,
                0,
                0,
                w as i32,
                h as i32,
                None,
                None,
                Some(hinst.into()),
                None,
            )
        })
        .ok()
    }
}

// ------------------------------------------------------------------ workers

static HOT_WARM_AGAIN: AtomicBool = AtomicBool::new(false);

fn spawn_hot_warm(engine: Arc<Engine>, store: Arc<Store>, hot_cache: Arc<HotCache>, hwnd: HWND) {
    if !crate::switches::with(|s| s.hot_cache) {
        hot_cache.invalidate();
        return;
    }
    if HOT_WARMING.swap(true, Ordering::AcqRel) {
        HOT_WARM_AGAIN.store(true, Ordering::Release);
        return;
    }
    let hv = hwnd.0 as isize;
    let spawned = std::thread::Builder::new().name("glare-hotcache".into()).spawn(move || {
        util::com_init_mta();
        qos::background();
        hot_warm_held(&engine, &store, &hot_cache, hv);
    });
    if spawned.is_err() {
        HOT_WARMING.store(false, Ordering::Release);
    }
}

/// Warm the Hot Query Cache on the calling thread (the warm-up thread, decision 152).
fn hot_warm_now(engine: &Engine, store: &Store, hot_cache: &HotCache, hv: isize) {
    if !crate::switches::with(|s| s.hot_cache) {
        hot_cache.invalidate();
        return;
    }
    if HOT_WARMING.swap(true, Ordering::AcqRel) {
        HOT_WARM_AGAIN.store(true, Ordering::Release);
        return;
    }
    hot_warm_held(engine, store, hot_cache, hv);
}

/// The warming loop; the caller holds `HOT_WARMING`, released here.
fn hot_warm_held(engine: &Engine, store: &Store, hot_cache: &HotCache, hv: isize) {
    loop {
        HOT_WARM_AGAIN.store(false, Ordering::Release);
        let _ = crate::catch::guarded("hotcache", || {
            let queries = store.top_queries(hotcache::MAX_HOT_QUERIES);
            let preload = hot_cache.warm(engine, store, &queries);
            for r in preload.iter().take(12) {
                if let Action::LaunchApp { parsing, exe: None } = &r.action {
                    running::prefetch(parsing);
                }
            }
            *HOT_PRELOAD.lock() = preload;
            unsafe {
                let _ = PostMessageW(Some(HWND(hv as _)), WM_APP_HOTCACHE, WPARAM(0), LPARAM(0));
            }
        });
        if !HOT_WARM_AGAIN.swap(false, Ordering::AcqRel) {
            break;
        }
    }
    HOT_WARMING.store(false, Ordering::Release);
}

fn spawn_search_worker(
    engine: Arc<Engine>,
    store: Arc<Store>,
    hot_cache: Arc<HotCache>,
    apps: Arc<AppsProvider>,
    rx: Receiver<SearchReq>,
    tx: Sender<SearchResp>,
    hwnd: HWND,
) {
    let hv = hwnd.0 as isize;
    std::thread::Builder::new()
        .name("glare-search".into())
        .spawn(move || {
            search_thread_init();
            while let Ok(mut req) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    req = newer;
                }
                // one bad search (a bug, odd data) is reported and skipped; the worker lives on
                crate::catch::guarded("search", || {
                    let q = Query::parse(&req.raw, req.filter);
                    // an empty bar shows nothing (no suggestions) unless a category is picked
                    if q.is_empty() && q.filter == Filter::None && q.prefix.is_none() {
                        let _ = tx.send(SearchResp { gen: req.gen, results: Vec::new(), ghost: None, inline: None, norm: String::new(), final_pass: true });
                        unsafe {
                            let _ = PostMessageW(Some(HWND(hv as _)), WM_APP_RESULTS, WPARAM(0), LPARAM(0));
                        }
                        return;
                    }
                    // On a cold first run (no Boot Snapshot yet), if the user already pressed Enter,
                    // wait briefly for the initial Start menu app list before ranking.
                    if (req.urgent || URGENT_ENTER.load(Ordering::Acquire)) && !apps.is_ready() {
                        let t = Instant::now();
                        while !apps.is_ready() && t.elapsed() < Duration::from_millis(600) {
                            if req.cancel.load(Ordering::Relaxed) || !rx.is_empty() {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    }
                    let fast = engine.search_fast(&q, &req.cancel);
                    if req.cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let has_slow = engine.has_slow(&q);
                    let post = |results: Vec<SearchResult>, final_pass: bool, cache_fast: bool| {
                        let entry = hotcache::build_entry(&q, &req.raw, results, has_slow, &store);
                        if cache_fast && hotcache::is_cacheable(&q) {
                            hot_cache.put(&req.raw, req.filter, entry.clone());
                        }
                        let _ = tx.send(SearchResp {
                            gen: req.gen,
                            results: entry.results,
                            ghost: entry.ghost,
                            inline: entry.inline,
                            norm: entry.norm,
                            final_pass,
                        });
                        unsafe {
                            let _ = PostMessageW(Some(HWND(hv as _)), WM_APP_RESULTS, WPARAM(0), LPARAM(0));
                        }
                    };
                    let ranked = engine.rank(&q, fast.clone());
                    post(ranked, !has_slow, true);
                    if has_slow {
                        // debounce: wait unless Committed Enter is waiting urgently
                        if !req.urgent && !URGENT_ENTER.load(Ordering::Acquire) {
                            let t = Instant::now();
                            let wait = Duration::from_millis(crate::switches::with(|s| s.debounce_ms) as u64);
                            while t.elapsed() < wait {
                                if URGENT_ENTER.load(Ordering::Acquire) {
                                    break;
                                }
                                if req.cancel.load(Ordering::Relaxed) || !rx.is_empty() {
                                    return;
                                }
                                std::thread::sleep(Duration::from_millis(10));
                            }
                        }
                        if req.cancel.load(Ordering::Relaxed) || !rx.is_empty() {
                            return;
                        }
                        let slow = engine.search(&q, true, &req.cancel);
                        if req.cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        let mut all = fast;
                        all.extend(slow);
                        post(engine.rank(&q, all), true, false);
                    }
                });
            }
        })
        .ok();
}

/// Every thread that searches: COM (MTA) + high QoS on the fast cores (decision 65).
fn search_thread_init() {
    util::com_init_mta();
    qos::interactive();
}

// ---------------- animation pacing (decision 68) ----------------
// Windows timers tick every ~15.6 ms at best (≈ 64 Hz) and drift against the screen. While
// something moves, a small thread waits for the monitor's vertical blank and posts one
// WM_APP_TICK per refresh (coalesced: never more than one waiting), so springs advance once per
// frame the monitor actually shows — 60, 144 or 240 Hz. Idle, the thread sleeps (parked).

static ANIM_WANTED: AtomicBool = AtomicBool::new(false);
/// CI's --showtest drives the bar itself: no focus watching (its window may not get the foreground)
static SHOWTEST: AtomicBool = AtomicBool::new(false);
static TICK_QUEUED: AtomicBool = AtomicBool::new(false);
static VSYNC: std::sync::OnceLock<std::thread::Thread> = std::sync::OnceLock::new();
/// bar position in screen pixels (which monitor to wait on), packed x << 32 | y
static VSYNC_AT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
/// bumped on WM_DISPLAYCHANGE: find the outputs again
static VSYNC_EPOCH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn spawn_vsync(hwnd: HWND) {
    let hv = hwnd.0 as isize;
    let t = std::thread::Builder::new().name("glare-vsync".into()).stack_size(128 * 1024).spawn(move || {
        qos::ui();
        let mut outputs: Vec<(RECT, windows::Win32::Graphics::Dxgi::IDXGIOutput)> = Vec::new();
        let mut epoch = u32::MAX;
        let mut last = Instant::now();
        loop {
            // the bar animating, or a settings-window live frame waiting for its vblank (decision 162)
            if !ANIM_WANTED.load(Ordering::Acquire) && !settings_win::SETTINGS_FRAME.load(Ordering::Acquire) {
                std::thread::park();
                continue;
            }
            let e = VSYNC_EPOCH.load(Ordering::Relaxed);
            if e != epoch {
                epoch = e;
                outputs = crate::catch::guarded("vsync", dxgi_outputs).unwrap_or_default();
            }
            let at = VSYNC_AT.load(Ordering::Relaxed);
            let (x, y) = ((at >> 32) as i32, at as i32);
            let out = outputs.iter().find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).or(outputs.first());
            let waited = out.map(|(_, o)| unsafe { o.WaitForVBlank().is_ok() }).unwrap_or(false);
            // no output (remote desktop) or a vblank that didn't wait: never spin faster than 240 Hz
            let min = Duration::from_micros(if waited { 3_500 } else { 8_000 });
            let el = last.elapsed();
            if el < min {
                std::thread::sleep(min - el);
            }
            last = Instant::now();
            let wanted = ANIM_WANTED.load(Ordering::Acquire) || settings_win::SETTINGS_FRAME.load(Ordering::Acquire);
            if wanted && !TICK_QUEUED.swap(true, Ordering::AcqRel) {
                unsafe {
                    let _ = PostMessageW(Some(HWND(hv as _)), WM_APP_TICK, WPARAM(0), LPARAM(0));
                }
            }
        }
    });
    if let Ok(h) = t {
        let _ = VSYNC.set(h.thread().clone());
    }
}

fn dxgi_outputs() -> Vec<(RECT, windows::Win32::Graphics::Dxgi::IDXGIOutput)> {
    use windows::Win32::Graphics::Dxgi::*;
    let mut v = Vec::new();
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return v };
        let mut ai = 0;
        while let Ok(ad) = f.EnumAdapters1(ai) {
            let mut oi = 0;
            while let Ok(o) = ad.EnumOutputs(oi) {
                if let Ok(d) = o.GetDesc() {
                    v.push((d.DesktopCoordinates, o));
                }
                oi += 1;
            }
            ai += 1;
        }
    }
    v
}

fn spawn_icon_worker(rx: Receiver<IconReq>, tx: Sender<IconResp>, hwnd: HWND) {
    let hv = hwnd.0 as isize;
    std::thread::Builder::new()
        .name("glare-icons".into())
        .spawn(move || {
            util::com_init_sta();
            let mut queue: Vec<IconReq> = Vec::new();
            loop {
                if queue.is_empty() {
                    let Ok(r) = rx.recv() else { break };
                    queue.push(r);
                }
                while queue.len() < 64 {
                    match rx.try_recv() {
                        Ok(r) => queue.push(r),
                        Err(_) => break,
                    }
                }
                let live_gen = ICON_GEN.load(Ordering::Acquire);
                // Drop stale live requests from superseded searches so icons for the current list
                // never wait behind old typing frames, and notify UI to clear icon_pending.
                let mut skipped_any = false;
                let mut keep = Vec::with_capacity(queue.len());
                for r in queue.drain(..) {
                    if r.gen > 0 && r.gen < live_gen {
                        let _ = tx.send(IconResp { key: r.key, px: None, skipped: true });
                        skipped_any = true;
                    } else {
                        keep.push(r);
                    }
                }
                queue = keep;
                if skipped_any {
                    unsafe {
                        let _ = PostMessageW(Some(HWND(hv as _)), WM_APP_ICON, WPARAM(0), LPARAM(0));
                    }
                }
                if queue.is_empty() {
                    continue;
                }
                // Always serve live search icons (gen > 0) ahead of Hot Query Cache preloads (gen == 0).
                let idx = queue.iter().position(|r| r.gen > 0).unwrap_or(0);
                let r = queue.remove(idx);
                let px = crate::catch::guarded("icons", || icons::load(&r.parsing, r.size, r.thumb)).flatten();
                let _ = tx.send(IconResp { key: r.key, px, skipped: false });
                unsafe {
                    let _ = PostMessageW(Some(HWND(hv as _)), WM_APP_ICON, WPARAM(0), LPARAM(0));
                }
            }
        })
        .ok();
}

/// Off-UI-thread Peek / Preview Pane worker: keeps `.lnk` COM resolution, `fs::metadata`,
/// `read_dir`, and text file reads completely off the UI message loop.
fn spawn_peek_worker(store: Arc<Store>, rx: Receiver<PeekReq>, tx: Sender<PeekResp>, hwnd: HWND) {
    let hv = hwnd.0 as isize;
    std::thread::Builder::new()
        .name("glare-peek".into())
        .spawn(move || {
            util::com_init_sta();
            util::lower_thread_io_priority();
            while let Ok(mut req) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    req = newer;
                }
                crate::catch::guarded("peek", || {
                    let r = &req.result;
                    let mut path = match &r.preview {
                        Preview::File { path } | Preview::Folder { path } => Some(path.clone()),
                        Preview::App { exe } => exe.clone(),
                        _ => None,
                    };
                    if let Some(p) = &path {
                        if p.to_lowercase().ends_with(".lnk") {
                            if let Some(t) = actions::resolve_lnk(p) {
                                path = Some(t);
                            }
                        }
                    }
                    let mut meta = String::new();
                    let mut lines = Vec::new();
                    let mut image_key = None;
                    let mut icon_req = None;
                    let big = (256.0 * req.scale).round().min(512.0) as i32;
                    match &r.preview {
                        Preview::App { exe } => {
                            let (count, last) = store.launch_count(&r.key);
                            if count >= 1.0 {
                                meta.push_str(&format!("Opened {} times · last {}\n", count.round(), ago(last)));
                            }
                            meta.push_str(exe.as_deref().map(util::short_home).as_deref().unwrap_or("Microsoft Store app"));
                        }
                        Preview::File { .. } | Preview::Folder { .. } => {
                            let p = path.clone().unwrap_or_default();
                            let md = std::fs::metadata(&p);
                            if let Ok(md) = &md {
                                if md.is_file() {
                                    meta.push_str(&format!("{} · ", human_size(md.len())));
                                }
                                if let Ok(t) = md.modified() {
                                    let secs = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
                                    meta.push_str(&format!("modified {}\n", ago(secs)));
                                }
                            }
                            meta.push_str(&util::short_home(&p));
                            if md.as_ref().map(|m| m.is_dir()).unwrap_or(false) {
                                if let Ok(rd) = std::fs::read_dir(&p) {
                                    let mut names: Vec<String> = rd.flatten().take(200).map(|e| e.file_name().to_string_lossy().to_string()).collect();
                                    names.sort_by_key(|n| n.to_lowercase());
                                    lines = names.into_iter().take(18).collect();
                                }
                            } else if is_text_file(&p) {
                                if let Ok(mut f) = std::fs::File::open(&p) {
                                    use std::io::Read;
                                    let mut buf = vec![0u8; 16 * 1024];
                                    let n = f.read(&mut buf).unwrap_or(0);
                                    let s = String::from_utf8_lossy(&buf[..n]);
                                    lines = s.lines().take(40).map(|l| l.replace('\t', "    ").chars().take(120).collect()).collect();
                                }
                            } else if !p.is_empty() {
                                let key = format!("thumb|{p}");
                                icon_req = Some((key.clone(), p.clone(), big, true));
                                image_key = Some(key);
                            }
                        }
                        _ => {
                            meta = r.subtitle.clone();
                        }
                    }
                    if image_key.is_none() {
                        if let Icon::Shell(k) = &r.icon {
                            let key = format!("big|{k}");
                            icon_req = Some((key.clone(), k.clone(), big, false));
                            image_key = Some(key);
                        }
                    }
                    if let Some(p) = &r.prewarm {
                        if r.category == Category::Applications || r.category == Category::TopHit {
                            prewarm::request(p);
                        }
                    }
                    let _ = tx.send(PeekResp {
                        gen: req.gen,
                        for_pane: req.for_pane,
                        peek: Peek { key: r.key.clone(), meta, lines, image_key },
                        icon_req,
                    });
                    unsafe {
                        let _ = PostMessageW(Some(HWND(hv as _)), WM_APP_PEEK, WPARAM(0), LPARAM(0));
                    }
                });
            }
        })
        .ok();
}

// ------------------------------------------------------------------ theme

fn reg_dword(root: windows::Win32::System::Registry::HKEY, path: &str, name: &str) -> Option<u32> {
    use windows::Win32::System::Registry::*;
    let mut v = 0u32;
    let mut size = 4u32;
    unsafe {
        RegGetValueW(root, &HSTRING::from(path), &HSTRING::from(name), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut size))
            .ok()
            .map(|_| v)
            .ok()
    }
}

/// Windows' dark mode and accent colour.
fn system_theme() -> (bool, (f32, f32, f32)) {
    use windows::Win32::System::Registry::HKEY_CURRENT_USER;
    let light = reg_dword(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme").unwrap_or(0) == 1;
    // AccentColor is ABGR
    let accent = reg_dword(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\DWM", "AccentColor")
        .map(|c| ((c & 0xFF) as f32 / 255.0, ((c >> 8) & 0xFF) as f32 / 255.0, ((c >> 16) & 0xFF) as f32 / 255.0))
        .unwrap_or((0.0, 0.47, 0.84));
    (!light, accent)
}

/// Running on battery (for the "on battery" profile rule).
fn on_battery() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut st = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut st).is_ok() && st.ACLineStatus == 0 }
}

// ------------------------------------------------------------------ App behaviour

/// Everything else you can do with a result (Ctrl+K / right-click).
fn build_menu(r: &SearchResult, quicklook: bool) -> Vec<SearchResult> {
    let mut v: Vec<SearchResult> = Vec::new();
    let mut add = |key: &str, title: String, glyph: char, action: Action, confirm: bool| {
        let mut row = SearchResult::new(format!("menu:{key}"), title, Category::Actions).icon(Icon::Glyph(glyph)).action(action).not_learnable();
        if confirm {
            row = row.confirm().sub("Enter twice");
        }
        v.push(row);
    };
    if !matches!(r.action, Action::None) {
        add("open", format!("Open {}", r.title), '\u{E8A7}', r.action.clone(), r.confirm);
    }
    let path = r.reveal.clone().or_else(|| match &r.preview {
        Preview::File { path } | Preview::Folder { path } => Some(path.clone()),
        Preview::App { exe } => exe.clone(),
        _ => None,
    });
    let is_app = r.key.starts_with("app:") || matches!(r.preview, Preview::App { .. });
    if let Some(p) = &path {
        let is_dir = matches!(r.preview, Preview::Folder { .. }) || std::path::Path::new(p).is_dir();
        add("reveal", "Show in File Explorer".into(), '\u{E838}', Action::Do { op: "reveal".into(), arg: p.clone() }, false);
        add("copypath", "Copy path".into(), '\u{E8C8}', Action::Do { op: "copy".into(), arg: p.clone() }, false);
        if is_app || p.to_lowercase().ends_with(".exe") {
            add("admin", "Run as administrator".into(), '\u{E7EF}', Action::Do { op: "admin".into(), arg: p.clone() }, false);
        }
        if is_dir {
            let w = tools::wiztree_row(p, tools::find(tools::Tool::WizTree).is_some(), 0.5);
            add("wiztree", w.title, '\u{EDA2}', w.action, false);
        }
    }
    if is_app {
        if let Action::LaunchApp { .. } = &r.action {
            add("new", "Open a new window (Shift+Enter)".into(), '\u{E8A7}', r.action.clone(), false);
        }
        add("uninstall", format!("Uninstall {}…", r.title), '\u{E74D}', Action::SetQuery(format!("uninstall {}", r.title)), false);
        add("geek", "Clean up with Geek Uninstaller".into(), '\u{E74D}', Action::Do { op: "geek".into(), arg: if path.is_none() { "store".into() } else { String::new() } }, false);
    }
    for (i, (t, a)) in r.extra.iter().enumerate() {
        let risky = matches!(a, Action::Do { op, .. } if op == "kill" || op == "uninstall");
        add(&format!("x{i}"), t.clone(), '\u{E8A7}', a.clone(), risky);
    }
    if let Action::Calc { copy, input, .. } = &r.action {
        add("calc", "Open in Windows Calculator".into(), '\u{E8EF}', Action::Do { op: "calc".into(), arg: input.clone() }, false);
        add("desmos", "Graph in Desmos".into(), '\u{E9D2}', Action::Do { op: "desmos".into(), arg: input.clone() }, false);
        if !copy.is_empty() {
            add("copy", format!("Copy {copy}"), '\u{E8C8}', Action::Do { op: "copy".into(), arg: copy.clone() }, false);
        }
    } else if let Some(c) = &r.copy {
        if path.as_deref() != Some(c.as_str()) {
            add("copy", format!("Copy “{}”", c.chars().take(60).collect::<String>()), '\u{E8C8}', Action::Do { op: "copy".into(), arg: c.clone() }, false);
        }
    }
    if path.is_some() || !matches!(r.preview, Preview::None) {
        add("peek", if quicklook { "Peek in QuickLook (Shift+Space)".into() } else { "Peek (Shift+Space)".into() }, '\u{E8FF}', Action::Do { op: "peek".into(), arg: r.key.clone() }, false);
    }
    for (i, row) in v.iter_mut().enumerate() {
        row.score = 1.0 - i as f64 * 0.01;
    }
    v
}

fn primary_scale() -> f32 {
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        dx as f32 / 96.0
    }
}

fn total_ram_gb() -> f32 {
    use windows::Win32::System::SystemInformation::*;
    let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe {
        if GlobalMemoryStatusEx(&mut m).is_ok() {
            return m.ullTotalPhys as f32 / 1_073_741_824.0;
        }
    }
    8.0
}

/// QuickLook (github.com/QL-Win/QuickLook) if installed: Peek hands the file to it.
fn find_quicklook() -> Option<String> {
    let mut c = Vec::new();
    if let Ok(l) = std::env::var("LOCALAPPDATA") {
        c.push(format!("{l}\\Programs\\QuickLook\\QuickLook.exe"));
    }
    for v in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(p) = std::env::var(v) {
            c.push(format!("{p}\\QuickLook\\QuickLook.exe"));
        }
    }
    c.into_iter().find(|p| std::path::Path::new(p).exists())
}

/// Windows Calculator understands * / + - ^ ( ) when pasted.
fn calculator_text(input: &str) -> String {
    let chars: Vec<char> = input.chars().filter(|c| !c.is_whitespace()).collect();
    let mut out = String::with_capacity(chars.len());
    for (i, &c) in chars.iter().enumerate() {
        let between_digits = i > 0 && i + 1 < chars.len() && chars[i - 1].is_ascii_digit() && (chars[i + 1].is_ascii_digit() || chars[i + 1] == '(');
        match c {
            'x' | 'X' if between_digits => out.push('*'),
            '×' | '·' => out.push('*'),
            '÷' => out.push('/'),
            '−' => out.push('-'),
            c => out.push(c),
        }
    }
    out
}

/// Ctrl+Enter on a math answer: open Windows Calculator and paste the expression into it.
fn open_in_calculator(expr: &str, glare: HWND) {
    util::set_clipboard_text(expr);
    if !util::shell_open("calculator:", None, None) {
        system::notify(glare, "Calculator", &format!("{expr} is on the clipboard."));
        return;
    }
    let t = Instant::now();
    let mut target = HWND::default();
    while t.elapsed() < Duration::from_secs(6) {
        std::thread::sleep(Duration::from_millis(100));
        let fg = unsafe { GetForegroundWindow() };
        if fg.is_invalid() || fg == glare {
            continue;
        }
        let mut cls = [0u16; 128];
        let mut title = [0u16; 128];
        let (nc, nt) = unsafe { (GetClassNameW(fg, &mut cls), GetWindowTextW(fg, &mut title)) };
        let cls = String::from_utf16_lossy(&cls[..nc.max(0) as usize]);
        let title = String::from_utf16_lossy(&title[..nt.max(0) as usize]).to_lowercase();
        // the Store Calculator lives in an ApplicationFrameWindow titled "Calculator" (or localized)
        if cls.contains("Calc") || (cls == "ApplicationFrameWindow" && (title.contains("calc") || title.contains("калк") || title.contains("rechner"))) {
            target = fg;
            break;
        }
    }
    if target.is_invalid() {
        system::notify(glare, "Calculator", &format!("{expr} is on the clipboard — paste it with Ctrl+V."));
        return;
    }
    std::thread::sleep(Duration::from_millis(450)); // let it finish starting
    clipboard::paste_into(target);
}

const WM_MOUSELEAVE_: u32 = 0x02A3;

impl App {
    /// Registers the hotkey. If another app holds it, Glare keeps retrying in the background
    /// (and takes it the moment it's free) and meanwhile listens on the fallback hotkey.
    fn register_hotkey(&mut self) {
        unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_ID);
            let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_FALLBACK_ID);
        }
        self.hotkey_fallback = false;
        let (mods, vk) = parse_hotkey(&self.cfg.hotkey);
        self.hotkey_ok = unsafe { RegisterHotKey(Some(self.hwnd), HOTKEY_ID, mods | MOD_NOREPEAT, vk).is_ok() };
        unsafe {
            if self.hotkey_ok {
                let _ = KillTimer(Some(self.hwnd), T_HOTKEY);
                return;
            }
            SetTimer(Some(self.hwnd), T_HOTKEY, 10_000, None);
            let fb = self.cfg.fallback_hotkey.trim().to_string();
            if !fb.is_empty() && !fb.eq_ignore_ascii_case(&self.cfg.hotkey) {
                let (m, v) = parse_hotkey(&fb);
                self.hotkey_fallback = RegisterHotKey(Some(self.hwnd), HOTKEY_FALLBACK_ID, m | MOD_NOREPEAT, v).is_ok();
            }
        }
        log(&format!("hotkey {} is taken{}", self.cfg.hotkey, if self.hotkey_fallback { format!(", using {} until it's free", self.cfg.fallback_hotkey) } else { String::new() }));
    }

    /// `--showtest`: the real app, the way a person uses it. Each step runs on the UI thread like
    /// real input; a crash anywhere ends the process with a crash report and CI fails.
    fn showtest_step(&mut self) {
        let step = SHOWTEST_STEP.fetch_add(1, Ordering::AcqRel);
        log(&format!("showtest: step {step}"));
        match step {
            0 => {
                if self.gfx.is_none() && quiet::gfx_pending() {
                    // the glass is still being built off the UI thread: try again next tick
                    SHOWTEST_STEP.fetch_sub(1, Ordering::AcqRel);
                    return;
                }
                if !self.visible {
                    self.show();
                }
            }
            1 => {
                self.editor.set("notepad");
                self.edited();
            }
            2 => {
                self.move_sel(1);
                // a held ↓ (auto-repeat): the fast scroll path and the locked highlight
                self.key_repeat = true;
                for _ in 0..6 {
                    self.move_sel(1);
                }
                self.key_repeat = false;
                self.scroll.retune(self.scroll_response(false), 1.0);
                self.render();
            }
            3 => {
                self.editor.set("2+2*3");
                self.edited();
            }
            4 => self.finish_hide(),
            5 => self.show(), // reopen: snapshot buffer reused
            6 => {
                self.editor.set("settings");
                self.edited();
            }
            7 => self.finish_hide(),
            // Version D: the settings window, its live preview, a change, undo, pages, close
            8 => self.open_settings(Some("blur")),
            9 => {
                if let Some(crate::prefs::Item { kind: crate::prefs::Kind::Slider { set, .. }, .. }) = crate::prefs::item("width") {
                    let set = *set;
                    self.settings_change(|c| set(c, 900.0));
                }
                self.settings_change(|c| crate::prefs::apply_preset(c, &crate::looks::presets()[3].2));
                self.editor.set("note");
                self.edited();
            }
            10 => {
                self.settings_undo(false);
                self.settings_undo(false);
                self.settings_undo(true);
                // D2: the Classic dropdown (Tiger gloss, category column) and back to the pane
                if let Some((_, _, l)) = crate::looks::presets().into_iter().find(|p| p.0 == "Classic Tiger") {
                    self.settings_change(|c| crate::prefs::apply_preset(c, &l));
                }
                self.editor.set("set");
                self.edited();
                self.settings_render();
            }
            11 => {
                // E1: function switches apply at once (a source off, echo off, a new Quick Key)
                self.settings_change(|c| {
                    c.switches.off_sources.insert("apps".into());
                    c.switches.echo = false;
                    c.quick_keys.insert("tt".into(), "https://example.com/?q={q}".into());
                });
                self.editor.set("tt hello");
                self.edited();
                self.settings_undo(false);
                let ok = self.preview && self.visible && self.settings.is_some();
                log(&format!("showtest: settings open, preview {ok}, look width {}", self.look.width));
                self.close_settings();
            }
            _ => {
                log(&format!("showtest: ok (graphics {}, tier {:?}, {} results last search)", self.level.label(), self.tier, self.results.len()));
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), T_SHOWTEST);
                    PostQuitMessage(0);
                }
            }
        }
    }

    /// A notification that opens `path` when clicked.
    fn notify_open(&mut self, title: &str, text: &str, path: std::path::PathBuf) {
        system::notify(self.hwnd, title, text);
        self.balloon = Balloon::Open(path);
    }

    /// T_HOTKEY: try to take the real hotkey back.
    fn retry_hotkey(&mut self) {
        let (mods, vk) = parse_hotkey(&self.cfg.hotkey);
        if unsafe { RegisterHotKey(Some(self.hwnd), HOTKEY_ID, mods | MOD_NOREPEAT, vk).is_ok() } {
            self.hotkey_ok = true;
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_HOTKEY);
                if self.hotkey_fallback {
                    let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_FALLBACK_ID);
                }
            }
            self.hotkey_fallback = false;
            log(&format!("hotkey {} is free again: taken", self.cfg.hotkey));
            system::notify(self.hwnd, "Glare", &format!("{} opens Glare again.", self.cfg.hotkey));
        }
    }

    fn hotkey_message(&self) -> String {
        let who = hotkey_owner_guess().unwrap_or("another app");
        let meanwhile = if self.hotkey_fallback { format!(" Until then press {}.", self.cfg.fallback_hotkey) } else { " Until then click the tray icon.".into() };
        format!("{} is used by {who}. Glare takes it over automatically as soon as it's free.{meanwhile}", self.cfg.hotkey)
    }

    /// The window currently shown on screen: the glass window normally, or the plain-GDI
    /// Emergency Fallback window (ADR 0008) when GPU + WARP graphics are unavailable.
    fn active_hwnd(&self) -> HWND {
        if self.gfx.is_none() {
            self.fallback_hwnd.unwrap_or(self.hwnd)
        } else {
            self.hwnd
        }
    }

    fn enter_fallback(&mut self) {
        if self.fallback_hwnd.is_none() {
            if let Some(fh) = fallback::create_fallback_window(Some(wndproc)) {
                self.fallback_hwnd = Some(fh);
                log("entered plain-GDI Emergency Fallback mode (ADR 0008)");
            }
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.region_h = -1;
    }

    fn exit_fallback(&mut self) {
        if let Some(fh) = self.fallback_hwnd.take() {
            unsafe {
                let _ = ShowWindow(fh, SW_HIDE);
                let _ = DestroyWindow(fh);
            }
        }
        self.region_h = -1;
    }

    /// Re-warm the Hot Query Cache on a background EcoQoS thread.
    pub(super) fn refresh_hot_cache(&self) {
        spawn_hot_warm(self.engine.clone(), self.store.clone(), self.hot_cache.clone(), self.hwnd);
    }

    /// Rebuild only the Local File Index (called when `local_index` toggle or indexed paths change).
    pub(super) fn rebuild_local_file_index(&mut self) {
        if !crate::switches::with(|s| s.local_index) {
            self.local_index.clear();
            self.refresh_hot_cache();
            return;
        }
        let hv = self.hwnd.0 as isize;
        let eng = self.engine.clone();
        let st = self.store.clone();
        let hc = self.hot_cache.clone();
        self.local_index.build_once(self.cfg.excluded_paths.clone(), self.cfg.index_paths.clone(), move |n| {
            log(&format!("local file index rebuilt: {n} items"));
            spawn_hot_warm(eng, st, hc, HWND(hv as _));
            unsafe {
                let _ = PostMessageW(Some(HWND(hv as _)), WM_APP_RELOAD, WPARAM(0), LPARAM(0));
            }
        });
    }

    /// Manual "Rebuild local index now" button in Settings → Behaviour: refreshes all local
    /// Boot Snapshots and rebuilds the Local File Index once in the background.
    pub(super) fn rebuild_local_index(&mut self) {
        let hv = self.hwnd.0 as isize;
        let ap = self.apps.clone();
        let eng = self.engine.clone();
        let st = self.store.clone();
        let hc = self.hot_cache.clone();
        self.apps.refresh_if_stale(Duration::ZERO, move || {
            tools::set_known_exes(ap.apps().iter().filter_map(|a| a.exe.clone()).collect());
            spawn_hot_warm(eng, st, hc, HWND(hv as _));
            unsafe {
                let _ = PostMessageW(Some(HWND(hv as _)), WM_APP_RELOAD, WPARAM(0), LPARAM(0));
            }
        });
        self.recent.refresh_if_stale(Duration::ZERO);
        self.settings_prov.refresh_async();
        self.browser.refresh_now();
        self.programs_prov.refresh_async();
        self.terminal_prov.refresh_async();
        self.rebuild_local_file_index();
    }

    /// Preload icons for the top Hot Query Cache results at low priority (`gen == 0`) so frequent
    /// picks draw with crisp icons on their very first frame.
    fn on_hot_preload(&mut self) {
        let items = std::mem::take(&mut *HOT_PRELOAD.lock());
        if self.gfx.is_none() || items.is_empty() {
            return;
        }
        let size = (view::m().icon * self.scale).round() as i32;
        for r in items.into_iter().take(24) {
            if let Some(k) = view::icon_key(&r.icon) {
                if !self.icons.contains_key(&k) && self.icon_pending.insert(k.clone()) {
                    let _ = self.icon_tx.send(IconReq { key: k.clone(), parsing: k, size, thumb: false, gen: 0 });
                }
            }
        }
    }

    fn ensure_gfx(&mut self, w: u32, h: u32) {
        if let Some(g) = &mut self.gfx {
            if g.resize(w, h, self.scale).is_err() {
                self.gfx = None;
            }
        }
        if self.gfx.is_none() {
            let _st = guard::enter(Stage::GfxInit);
            let soft = self.level.software();
            let made = Gfx::new(self.hwnd, w, h, self.scale, soft).or_else(|e| {
                if soft {
                    return Err(e);
                }
                // any step failed on the GPU (device, swap chain, composition, Direct2D): try WARP
                log(&format!("GPU graphics failed ({e:?}); using software rendering for this run"));
                Gfx::new(self.hwnd, w, h, self.scale, true)
            });
            match made {
                Ok(mut g) => {
                    if self.fonts.is_none() {
                        self.fonts = Some(Fonts::new(&g.dwrite, &self.look.font));
                    }
                    g.set_lite(self.tier != Tier::Full);
                    self.icons.clear();
                    self.icon_pending.clear();
                    self.gfx = Some(g);
                    self.exit_fallback();
                    quiet::gfx_made_here();
                }
                Err(e) => {
                    log(&format!("graphics init failed: {e:?}; falling back to plain GDI"));
                    self.enter_fallback();
                }
            }
        }
    }

    /// Create the graphics once at start (flat memory) and pick the performance tier.
    fn init_graphics(&mut self) {
        let _stage = guard::enter(Stage::GfxInit);
        let (wd, hd) = view::window_size_dip();
        let (w, h) = ((wd * self.scale).round() as u32, (hd * self.scale).round() as u32);
        self.ensure_gfx(w, h);
        self.measure_pc();
        self.tier = self.tier_for(&self.look);
        if let Some(g) = &mut self.gfx {
            g.set_lite(self.tier != Tier::Full);
        }
    }

    /// Measure the PC once (ADR 0003): GPU or software, glass pass (cached per adapter/cores), RAM, threads.
    fn measure_pc(&mut self) {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct BenchCache {
            adapter: String,
            software: bool,
            cores: usize,
            ms: f32,
        }
        let mut pc = PcInfo { ram_gb: total_ram_gb(), cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4), ..Default::default() };
        if let Some(g) = &self.gfx {
            pc.software = g.software;
            let adapter = g.adapter_name();
            let cached = index::load_cache::<BenchCache>("gpu-bench")
                .filter(|b| b.adapter == adapter && b.software == g.software && b.cores == pc.cores && b.ms.is_finite() && b.ms >= 0.0)
                .map(|b| b.ms);
            pc.bench_ms = match cached {
                Some(ms) => ms,
                None => {
                    let ms = g.bench_glass(&self.glass_consts(g, view::m().list_h));
                    index::save_cache("gpu-bench", &BenchCache { adapter, software: g.software, cores: pc.cores, ms });
                    ms
                }
            };
        }
        self.pc = pc;
    }

    /// The tier for a look: its Smoothness setting, or (Automatic) what the PC can do.
    /// Weak PC → Lite; a glass pass over 6 ms → Balanced; else Full. A graphics level the PC
    /// proved it needs (after a crash) always wins.
    fn tier_for(&self, look: &Looks) -> Tier {
        let pc = &self.pc;
        let mut why = Vec::new();
        if pc.software {
            why.push("no GPU (software rendering)".to_string());
        }
        if pc.ram_gb <= 4.1 {
            why.push(format!("{:.1} GB RAM", pc.ram_gb));
        }
        if pc.cores <= 2 {
            why.push(format!("{} CPU threads", pc.cores));
        }
        if pc.bench_ms > 12.0 {
            why.push(format!("glass pass {:.1} ms", pc.bench_ms));
        }
        let safe = self.level.forces_lite();
        let tier = match look.forced_tier() {
            _ if safe => Tier::Lite,
            Some("full") => Tier::Full,
            Some("balanced") => Tier::Balanced,
            Some(_) => Tier::Lite,
            None if !why.is_empty() => Tier::Lite,
            None if pc.bench_ms > 6.0 => Tier::Balanced,
            None => Tier::Full,
        };
        log(&format!(
            "tier {tier:?} ({}; glass {:.2} ms, {:.1} GB, {} threads, smoothness \"{}\", graphics level {:?})",
            if why.is_empty() { "fast PC".into() } else { why.join(", ") },
            pc.bench_ms,
            pc.ram_gb,
            pc.cores,
            look.smoothness,
            self.level
        ));
        tier
    }

    /// Is this animation on (Windows' Animation effects, the look's master switch and its own)?
    fn anim_on(&self, a: &looks::Anim) -> bool {
        self.motion && self.anim.runs(a)
    }

    /// Everything that follows from the look: sizes, fonts, colours, springs, tier.
    /// Called on every open (profile rules) and live from the settings window.
    fn apply_looks(&mut self, l: Looks) {
        let size_changed = l.metrics() != self.look.metrics() || l.font != self.look.font || l.fit_to_screen != self.look.fit_to_screen || l.top != self.look.top;
        let tier_changed = l.smoothness != self.look.smoothness;
        let layout_changed = l.layout != self.look.layout;
        self.look = l;
        self.anim = self.look.motion();
        if layout_changed {
            self.pane = None;
        }
        if !self.visible {
            view::set_metrics(self.look.metrics());
        }
        self.theme = Theme::for_looks(&self.look, self.windows_dark, self.win_accent);
        if size_changed {
            if !self.visible {
                if let Some(g) = &self.gfx {
                    self.fonts = Some(Fonts::new(&g.dwrite, &self.look.font));
                }
            }
            self.lines = view::lines(&self.results);
            self.icons.clear();
            self.icon_pending.clear();
        }
        // springs: design values × the look's speed / bounciness (decision 81)
        let a = self.anim.clone();
        let (r, d) = a.spring(&a.pop_in, 0.36, 0.68);
        self.open_s.retune(r, d);
        let (r, d) = a.spring(&a.list_grow, 0.34, 0.86);
        self.panel.retune(r, d);
        let (r, d) = a.spring(&a.selection, 0.22, 0.88);
        self.sel_y.retune(r, d);
        let (r, d) = a.spring(&a.selection, 0.22, 0.9);
        self.sel_h.retune(r, d);
        let (r, d) = a.spring(&a.buttons, 0.24, 1.0);
        self.chips.retune(r, d);
        let (r, d) = a.spring(&a.text_fade, 0.2, 1.0);
        self.echo_t.retune(r, d);
        let g = looks::Anim::default();
        let (r, d) = a.spring(&g, 0.22, 1.0);
        self.content.retune(r, d);
        self.scroll.retune(self.scroll_response(false), 1.0);
        if tier_changed && self.gfx.is_some() {
            self.tier = self.tier_for(&self.look);
            let lite = self.tier != Tier::Full;
            if let Some(g) = &mut self.gfx {
                g.set_lite(lite);
            }
            self.settings_sync_live();
        }
        if self.look.buttons == "always" {
            self.chips.set(1.0);
        } else if self.look.buttons == "never" || !self.mouse_in_bar {
            self.chips.to(0.0);
        }
        if self.visible {
            if size_changed {
                self.resize_visible();
                if let Some(g) = &self.gfx {
                    self.fonts = Some(Fonts::new(&g.dwrite, &self.look.font));
                }
                self.lines = view::lines(&self.results);
            }
            self.region_h = -1;
            self.retarget(false);
            self.request_icons();
            self.render();
        }
    }

    /// The list scroll spring's response: normal, or while an arrow key is held.
    fn scroll_response(&self, held: bool) -> f32 {
        let s = self.anim.speed.clamp(0.1, 10.0);
        (if held { SCROLL_RESPONSE_HELD } else { SCROLL_RESPONSE }) / s
    }

    /// Display Auto-Fit: adapt metrics to `work` (prioritizing a wider Bar, capping Panel height
    /// so results stay on screen, and flipping the Panel upward when near the bottom edge), apply
    /// the fitted metrics, and return the window's `(x, y)` in physical pixels.
    fn apply_display_fit(&mut self, work: &RECT, allow_flip: bool) -> (i32, i32) {
        let s = self.scale.max(0.5);
        let work_w_dip = ((work.right - work.left).max(320)) as f32 / s;
        let work_h_dip = ((work.bottom - work.top).max(200)) as f32 / s;
        // Provisional metrics give exact fitted Bar width & height before measuring room above/below.
        let m0 = self.look.fit_for_display(work_w_dip, work_h_dip, work_h_dip, 0.0, false);
        let bw_px = (m0.width * s).round() as i32;
        let bh_px = (m0.bar_h * s).round() as i32;

        let (mut bar_left, mut bar_top) = if self.preview {
            (work.left + (16.0 * s).round() as i32, work.top + (16.0 * s).round() as i32)
        } else if self.look.draggable {
            if let Some(&(fx, fy)) = self.cfg.positions.get(&self.position_key(&self.monitor_name)) {
                let cx = work.left as f32 + fx * (work.right - work.left) as f32;
                let cy = work.top as f32 + fy * (work.bottom - work.top) as f32;
                ((cx - bw_px as f32 * 0.5).round() as i32, (cy - bh_px as f32 * 0.5).round() as i32)
            } else if m0.layout == 2 {
                (work.right - bw_px - (6.0 * s).round() as i32, work.top + (4.0 * s).round() as i32)
            } else {
                (
                    work.left + ((work.right - work.left) - bw_px) / 2,
                    work.top + ((work.bottom - work.top) as f32 * self.look.top.clamp(0.0, 0.9)).round() as i32,
                )
            }
        } else if m0.layout == 2 {
            (work.right - bw_px - (6.0 * s).round() as i32, work.top + (4.0 * s).round() as i32)
        } else {
            (
                work.left + ((work.right - work.left) - bw_px) / 2,
                work.top + ((work.bottom - work.top) as f32 * self.look.top.clamp(0.0, 0.9)).round() as i32,
            )
        };
        bar_left = bar_left.clamp(work.left, (work.right - bw_px).max(work.left));
        bar_top = bar_top.clamp(work.top, (work.bottom - bh_px).max(work.top));

        let avail_below_dip = (work.bottom - (bar_top + bh_px)).max(0) as f32 / s;
        let avail_above_dip = (bar_top - work.top).max(0) as f32 / s;
        let fitted = self.look.fit_for_display(work_w_dip, work_h_dip, avail_below_dip, avail_above_dip, allow_flip && !self.preview);
        let prev = view::m();
        view::set_metrics(fitted);
        if fitted.bar_text != prev.bar_text || fitted.list_text != prev.list_text || fitted.layout != prev.layout || fitted.row_h != prev.row_h {
            if let Some(g) = &self.gfx {
                self.fonts = Some(Fonts::new(&g.dwrite, &self.look.font));
            }
            self.lines = view::lines(&self.results);
        }
        let br = view::bar_rect();
        let win_x = bar_left - (br.left * s).round() as i32;
        let win_y = bar_top - (br.top * s).round() as i32;
        (win_x, win_y)
    }

    /// The look or DPI changed while open: re-apply Display Auto-Fit, resize window + graphics,
    /// and re-grab the backdrop.
    fn resize_visible(&mut self) {
        let work = if self.work_rect.right > self.work_rect.left {
            self.work_rect
        } else {
            unsafe {
                let mon = MonitorFromWindow(self.active_hwnd(), MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                let _ = GetMonitorInfoW(mon, &mut mi);
                mi.rcWork
            }
        };
        self.work_rect = work;
        let (x, y) = self.apply_display_fit(&work, !self.preview);
        let (wd, hd) = view::window_size_dip();
        let (w, h) = ((wd * self.scale).round() as i32, (hd * self.scale).round() as i32);
        self.win = RECT { left: x, top: y, right: x + w, bottom: y + h };
        self.ensure_gfx(w as u32, h as u32);
        let ah = self.active_hwnd();
        unsafe {
            let _ = SetWindowPos(ah, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
        }
        self.region_h = -1;
        self.regrab_backdrop();
    }

    /// Blur spread for the backdrop pass (Tiger's solid Aqua has none).
    fn blur_spread(&self) -> f32 {
        if self.look.glass_era() == "tiger" {
            0.0
        } else {
            self.look.blur / 14.0
        }
    }

    /// Snapshot what's behind the window again (open, move, resize). The bar is in screen
    /// captures since 0.13, so while it is on screen it hides from them for just this grab
    /// (a drag keeps it hidden for the whole drag instead), and not at all while a screenshot
    /// tool is open: then the glass keeps what it has and the bar stays in the shot (decision 160).
    fn regrab_backdrop(&mut self) {
        if self.gfx.is_none() || self.snipping.is_some() {
            return;
        }
        let ah = self.active_hwnd();
        let temp = !self.capture_hidden && unsafe { IsWindowVisible(ah).as_bool() };
        if temp {
            capture::set_excluded(ah, true, true);
        }
        let RECT { left: x, top: y, right, bottom } = self.win;
        if let Some(g) = &self.gfx {
            if let Some(px) = self.snap.grab(x, y, right - x, bottom - y) {
                g.upload_backdrop(px, (right - x) as u32, (bottom - y) as u32);
                g.blur_backdrop(self.blur_spread());
            }
        }
        if temp {
            capture::set_excluded(ah, false, false);
        }
    }

    /// Hide the bar from screen captures for a while (a drag regrabs on every move) or show it
    /// in them again.
    fn hide_from_capture(&mut self, on: bool) {
        if self.capture_hidden != on {
            self.capture_hidden = on;
            capture::set_excluded(self.active_hwnd(), on, on);
        }
    }

    fn bar_center_px(&self) -> (f32, f32) {
        let b = view::bar_rect();
        (((b.left + b.right) / 2.0) * self.scale, ((b.top + b.bottom) / 2.0) * self.scale)
    }

    /// Looks → Position → Opens on: under the mouse, the active program's monitor, or the main one.
    /// The preview always sits on the settings window's monitor.
    fn pick_monitor(&self) -> HMONITOR {
        unsafe {
            if self.preview {
                if let Some(h) = settings_win::hwnd() {
                    return MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
                }
            }
            match self.cfg.looks().monitor.as_str() {
                "active" => {
                    let fg = HWND(self.prev_foreground as _);
                    if !fg.is_invalid() && fg != self.hwnd && Some(fg) != self.fallback_hwnd {
                        return MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
                    }
                }
                "main" => return MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY),
                _ => {}
            }
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        }
    }

    /// Dragged spots are kept per monitor, and separately for the Classic (top-right) layout.
    fn position_key(&self, monitor: &str) -> String {
        if self.look.layout == "classic" {
            format!("{monitor}|top-right")
        } else {
            monitor.to_string()
        }
    }

    /// Keep the bar itself (not its transparent margin or flipped panel above it) on the work area.
    fn clamp_to(&self, work: &RECT, x: i32, y: i32) -> (i32, i32) {
        let s = self.scale;
        let br = view::bar_rect();
        let bl = (br.left * s).round() as i32;
        let bt = (br.top * s).round() as i32;
        let bw = ((br.right - br.left) * s).round() as i32;
        let bh = ((br.bottom - br.top) * s).round() as i32;
        (
            x.clamp(work.left - bl, (work.right - bl - bw).max(work.left - bl)),
            y.clamp(work.top - bt, (work.bottom - bt - bh).max(work.top - bt)),
        )
    }

    /// The bar's empty edges, where it can be dragged (and the grab cursor shows).
    fn in_drag_zone(&self, x: f32, y: f32) -> bool {
        if !self.look.draggable || self.preview {
            return false;
        }
        let b = view::bar_rect();
        let ta = view::text_area();
        let in_bar = x >= b.left && x <= b.right && y >= b.top && y <= b.bottom;
        let on_chip = self.hit.chips.iter().any(|(r, _)| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom);
        in_bar && !on_chip && (x < ta.left || x > ta.right)
    }

    fn drag_to(&mut self, cursor: POINT) {
        let Some(d) = &self.drag else { return };
        let (mut x, mut y) = (d.win.left + cursor.x - d.cursor.x, d.win.top + cursor.y - d.cursor.y);
        let (w, h) = (d.win.right - d.win.left, d.win.bottom - d.win.top);
        let s = self.scale;
        let br = view::bar_rect();
        let bcx = (br.left + br.right) * 0.5 * s;
        let bcy = (br.top + br.bottom) * 0.5 * s;
        let bh = (br.bottom - br.top) * s;
        let ah = self.active_hwnd();
        unsafe {
            let mon = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let work = mi.rcWork;
            if self.look.snap {
                // snap the bar's centre to the monitor's centre lines and to the default height
                let cx = x as f32 + bcx;
                let cy = y as f32 + bcy;
                let wcx = (work.left + work.right) as f32 / 2.0;
                let wcy = (work.top + work.bottom) as f32 / 2.0;
                let dflt = work.top as f32 + (work.bottom - work.top) as f32 * self.look.top + bh * 0.5;
                let r = 14.0 * s;
                if (cx - wcx).abs() < r {
                    x = (wcx - bcx) as i32;
                }
                for line in [wcy, dflt] {
                    if (cy - line).abs() < r {
                        y = (line - bcy) as i32;
                    }
                }
            }
            (x, y) = self.clamp_to(&work, x, y);
            self.win = RECT { left: x, top: y, right: x + w, bottom: y + h };
            let _ = SetWindowPos(ah, Some(HWND_TOPMOST), x, y, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE);
        }
        self.regrab_backdrop();
        self.render();
    }

    /// Drop: remember the spot for this monitor (as a share of its work area) and re-run Display
    /// Auto-Fit so dragging near the bottom automatically flips the Panel upward above the Bar.
    fn end_drag(&mut self) {
        if self.drag.take().is_none() {
            return;
        }
        self.hide_from_capture(false);
        unsafe {
            let _ = ReleaseCapture();
        }
        let s = self.scale;
        let br = view::bar_rect();
        let bcx = ((br.left + br.right) * 0.5 * s) as i32;
        let bcy = ((br.top + br.bottom) * 0.5 * s) as i32;
        unsafe {
            let c = POINT { x: self.win.left + bcx, y: self.win.top + bcy };
            let mon = MonitorFromPoint(c, MONITOR_DEFAULTTONEAREST);
            let mut mix = MONITORINFOEXW::default();
            mix.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            let _ = GetMonitorInfoW(mon, &mut mix as *mut MONITORINFOEXW as *mut MONITORINFO);
            let work = mix.monitorInfo.rcWork;
            let name = util::from_wide_buf(&mix.szDevice);
            let fx = (c.x - work.left) as f32 / (work.right - work.left).max(1) as f32;
            let fy = (c.y - work.top) as f32 / (work.bottom - work.top).max(1) as f32;
            let key = self.position_key(&name);
            self.cfg.positions.insert(key, (fx, fy));
            self.cfg.save();
            self.work_rect = work;
            let mon_changed = name != self.monitor_name;
            if mon_changed {
                self.monitor_name = name;
                self.mon = mon;
                self.mon_origin = (mix.monitorInfo.rcMonitor.left, mix.monitorInfo.rcMonitor.top);
                let (mut dx, mut dy) = (96u32, 96u32);
                let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
                self.scale = dx as f32 / 96.0;
            }
            self.resize_visible();
            self.retarget(true);
            self.render();
        }
    }

    /// Double-click on an empty edge: forget the dragged spot on this monitor.
    fn reset_position(&mut self) {
        let key = self.position_key(&self.monitor_name);
        self.cfg.positions.remove(&key);
        self.cfg.save();
        unsafe {
            let mon = MonitorFromWindow(self.active_hwnd(), MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            self.work_rect = mi.rcWork;
        }
        self.resize_visible();
        self.retarget(true);
        self.render();
    }

    /// Open the bar, whatever goes wrong inside (ADR 0008: summoning always shows a usable screen).
    /// A bug while opening is contained, reported (notification + crash report) and Glare keeps
    /// running; the bar then opens with the default look, and if that fails too, as the plain
    /// Emergency Fallback bar. Before 0.11.x a bug here ended Glare: the startup open was not
    /// guarded, the restart reopened straight into the same bug, and Glare was gone.
    fn show(&mut self) {
        if self.safe_show == 0 {
            if crate::catch::guarded("show", || self.show_inner()).is_some() {
                return;
            }
            log("opening the bar failed: opening it with the default look instead");
            self.safe_show = 1;
            self.reset_after_failed_show();
        }
        if self.safe_show == 1 {
            if crate::catch::guarded("show (default look)", || self.show_inner()).is_some() {
                return;
            }
            log("opening the bar failed again: opening the plain Emergency Fallback bar");
            self.safe_show = 2;
            self.reset_after_failed_show();
        }
        self.gfx = None;
        if crate::catch::guarded("show (fallback)", || self.show_inner()).is_none() {
            log("could not open even the plain Emergency Fallback bar");
            self.reset_after_failed_show();
        }
    }

    /// A show that panicked halfway: forget its half-done state so the next try starts clean.
    fn reset_after_failed_show(&mut self) {
        self.visible = false;
        self.closing = None;
        self.region_h = -1;
    }

    /// A setting changed: try the normal open again (the old setting may have been the bug).
    pub(super) fn clear_safe_show(&mut self) {
        if self.safe_show != 0 {
            log("settings changed: opening the bar normally again");
            self.safe_show = 0;
        }
    }

    fn show_inner(&mut self) {
        if self.visible && self.closing.is_none() {
            return;
        }
        let reopening = self.closing.take().is_some();
        let _stage = guard::enter(Stage::Show);
        if quiet::warmed() {
            self.browser.refresh_if_stale();
            self.recent.refresh_if_stale(Duration::from_secs(120));
        } else {
            // opened before the warm-up: the Boot Snapshots now (a few ms), refreshes later (decision 153)
            self.load_snapshots();
        }
        unsafe {
            let fg = GetForegroundWindow();
            if fg != self.hwnd && Some(fg) != self.fallback_hwnd {
                self.prev_foreground = fg.0 as isize;
            }
            if !reopening {
                let (dark, accent) = system_theme();
                self.windows_dark = dark;
                self.win_accent = accent;
                // which monitor (Looks → Position), then which look (profile rules, decision 84)
                let mon = self.pick_monitor();
                let mut mix = MONITORINFOEXW::default();
                mix.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
                let _ = GetMonitorInfoW(mon, &mut mix as *mut MONITORINFOEXW as *mut MONITORINFO);
                let mi = mix.monitorInfo;
                self.work_rect = mi.rcWork;
                self.monitor_name = util::from_wide_buf(&mix.szDevice);
                let look = if self.safe_show > 0 {
                    Looks::default()
                } else if self.preview {
                    self.cfg.looks().clone()
                } else {
                    looks::choose(&self.cfg.profiles, &self.cfg.active_profile, &self.cfg.profile_rules, dark, on_battery(), &self.monitor_name).map(|p| p.looks.clone()).unwrap_or_default()
                };
                if look != self.look {
                    self.apply_looks(look);
                }
                self.theme = Theme::for_looks(&self.look, dark, accent);
                let (mut dx, mut dy) = (96u32, 96u32);
                let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
                self.scale = dx as f32 / 96.0;
                let (x, y) = self.apply_display_fit(&mi.rcWork, true);
                let (wd, hd) = view::window_size_dip();
                let (w, h) = ((wd * self.scale).round() as i32, (hd * self.scale).round() as i32);
                self.win = RECT { left: x, top: y, right: x + w, bottom: y + h };
                if self.device_losses <= 6 && self.safe_show < 2 {
                    if self.gfx.is_none() {
                        self.adopt_built_gfx();
                    }
                    if self.gfx.is_none() && quiet::gfx_pending() {
                        // the glass isn't built yet (Quiet Start): open plain now, never wait for
                        // the driver here; the next open has the glass (decision 150)
                        self.request_gfx();
                        self.enter_fallback();
                    } else {
                        self.ensure_gfx(w as u32, h as u32);
                    }
                } else {
                    self.enter_fallback();
                }
                let ah = self.active_hwnd();
                let _ = SetWindowPos(ah, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);

                // what's behind us, before we appear (into the reused buffer)
                self.regrab_backdrop();
                // opens as the bar alone
                if !self.editor.is_empty() && !crate::search::extra::is_secret_query(&self.editor.text()) {
                    self.last_query = self.editor.text();
                }
                self.editor.set("");
                self.filter = Filter::None;
                self.results.clear();
                self.lines.clear();
                self.row_anim.clear();
                self.row_born.clear();
                self.selected = 0;
                self.navigated = false;
                self.echo = None;
                self.echo_prev = None;
                self.inline = None;
                self.ghost = None;
                self.peek = None;
                self.pane = None;
                self.menu = None;
                self.status.clear();
                self.pending_confirm = None;
                self.cancel_pending_enter();
                if self.stream.as_ref().map(|s| !s.running).unwrap_or(false) {
                    self.stream = None;
                    self.chat.clear();
                }
                self.panel.set(0.0);
                self.sel_y.set(0.0);
                self.sel_h.set(0.0);
                self.scroll.set(0.0);
                self.chips.set(if self.look.buttons == "always" { 1.0 } else { 0.0 });
                self.echo_t.set(1.0);
                self.content.set(1.0);
                self.mouse_in_bar = false;
                self.region_h = -1;
                // the glass stays the snapshot from this open: no live capture for the bar since
                // 0.13, so it shows up in screenshots (decision 160)
                self.mon = mon;
                self.mon_origin = (mi.rcMonitor.left, mi.rcMonitor.top);
                // which windows are open, for Enter → switch to the app (decision 62)
                running::refresh();
            }
            self.visible = true;
            self.opened_at = Instant::now();
            self.caret_on = true;
            if self.anim_on(&self.anim.pop_in) && self.gfx.is_some() {
                self.open_s.set(if reopening { self.last_visual.1.max(0.9) } else { 0.94 });
                self.open_s.to(1.0);
            } else {
                self.open_s.set(1.0);
            }
            let (cx, cy) = self.bar_center_px();
            if let Some(g) = &self.gfx {
                // Never start at 0.0 opacity: even if the first animation tick is delayed, the bar is visible immediately.
                let o = if self.anim_on(&self.anim.pop_in) { 0.15 } else { 1.0 };
                g.set_visual(o, self.open_s.v, cx, cy);
                self.last_visual = (o, self.open_s.v);
            }
            self.render();
            let ah = self.active_hwnd();
            if self.preview {
                // the settings window keeps the keyboard; click the preview to type in it
                let _ = ShowWindow(ah, SW_SHOWNA);
            } else {
                let _ = ShowWindow(ah, SW_SHOW);
                self.take_focus();
            }
            KillTimer(Some(self.hwnd), T_TRIM).ok();
            SetTimer(Some(self.hwnd), T_CARET, 530, None);
            self.start_anim();
        }
        if quiet::warmed() {
            let apps = self.apps.clone();
            let hv = self.hwnd.0 as isize;
            let every = Duration::from_secs(crate::switches::with(|s| s.apps_refresh_min.max(1)) as u64 * 60);
            apps.refresh_if_stale(every, move || unsafe {
                let _ = PostMessageW(Some(HWND(hv as _)), WM_APP_RELOAD, WPARAM(0), LPARAM(0));
            });
        }
        if !reopening {
            self.search();
        }
    }

    /// Bring the bar to the front with the keyboard. Windows may refuse when Glare wasn't started
    /// by the hotkey (a second Glare.exe, the Start menu while another app holds the foreground):
    /// then borrow the foreground thread's input once, and if that fails too, watch with
    /// `T_FOCUS` so an unfocused bar closes as soon as the user moves on.
    unsafe fn take_focus(&mut self) {
        let ah = self.active_hwnd();
        let _ = BringWindowToTop(ah);
        let _ = SetForegroundWindow(ah);
        let fg = GetForegroundWindow();
        if fg != ah && !fg.is_invalid() {
            let theirs = GetWindowThreadProcessId(fg, None);
            let ours = GetCurrentThreadId();
            if theirs != 0 && theirs != ours && AttachThreadInput(ours, theirs, true).as_bool() {
                let _ = BringWindowToTop(ah);
                let _ = SetForegroundWindow(ah);
                let _ = AttachThreadInput(ours, theirs, false);
            }
        }
        let _ = SetFocus(Some(ah));
        let fg = GetForegroundWindow();
        if fg == ah {
            self.unfocused = None;
        } else {
            if !SHOWTEST.load(Ordering::Relaxed) {
                self.unfocused = Some((fg.0 as isize, Instant::now()));
                let _ = SetTimer(Some(self.hwnd), T_FOCUS, 250, None);
            }
            log("opened without keyboard focus (Windows kept another window in front)");
        }
    }

    /// `T_FOCUS`: the bar is open but another window has the keyboard. Close it when the user
    /// switches to yet another window, or after 8 s unless the mouse is on it.
    fn check_focus(&mut self) {
        let fg = unsafe { GetForegroundWindow() };
        let ah = self.active_hwnd();
        let done = match self.unfocused {
            _ if !self.visible || self.closing.is_some() => true,
            None => true,
            Some(_) if fg == ah => true,
            Some((at_open, since)) => {
                if fg.0 as isize != at_open && snip::tool_in_front() {
                    // a screenshot tool, not the user moving on: stay in the shot (decision 161)
                    self.start_snipping();
                    true
                } else {
                    if fg.0 as isize != at_open || (since.elapsed() > Duration::from_secs(8) && !self.mouse_in_bar) {
                        self.hide();
                    }
                    false
                }
            }
        };
        if done || !self.visible || self.closing.is_some() {
            self.unfocused = None;
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_FOCUS);
            }
        }
    }

    /// The bar lost focus: is that a screenshot starting? A screenshot tool in front, or a
    /// screenshot key pressed in the bar during the last 3 s (the tool may not be in front yet).
    fn screenshot_starting(&self) -> bool {
        snip::tool_in_front() || self.snip_keys.map(|t| t.elapsed() < Duration::from_secs(3)).unwrap_or(false)
    }

    /// Stay open while a screenshot tool has focus (decision 161). `T_SNIP` checks four times a
    /// second whether it still has; the glass keeps its snapshot meanwhile.
    fn start_snipping(&mut self) {
        if !self.visible || self.closing.is_some() {
            return;
        }
        if self.snipping.is_none() {
            self.snipping = Some(Instant::now());
            log("screenshot tool in front: the bar stays open for it");
        }
        unsafe {
            SetTimer(Some(self.hwnd), T_SNIP, 250, None);
        }
    }

    fn end_snipping(&mut self) {
        self.snip_keys = None;
        if self.snipping.take().is_some() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_SNIP);
            }
        }
    }

    /// `T_SNIP`: the tool is still in front → wait. The bar is in front again → normal rules
    /// (`WM_ACTIVATE` already ended it). Anything else → the user moved on: close, as a click
    /// elsewhere would have. A key-started snip gets 2 s for its tool to come up.
    fn check_snipping(&mut self) {
        let Some(since) = self.snipping else {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_SNIP);
            }
            return;
        };
        if !self.visible || self.closing.is_some() {
            self.end_snipping();
            return;
        }
        let fg = unsafe { GetForegroundWindow() };
        if fg == self.active_hwnd() {
            self.end_snipping();
            return;
        }
        if snip::tool_in_front() {
            return;
        }
        let keyed = self.snip_keys.is_some();
        if keyed && since.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.end_snipping();
        self.hide();
    }

    /// Starts the close animation (a quick shrink + fade); the window hides when it ends.
    fn hide(&mut self) {
        // the settings window's preview stays until the settings close
        if !self.visible || self.closing.is_some() || self.preview {
            return;
        }
        self.cancel_pending_enter();
        self.end_snipping();
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_CARET);
        }
        if !self.anim_on(&self.anim.close) || self.gfx.is_none() {
            self.finish_hide();
            return;
        }
        self.closing = Some(Instant::now());
        self.start_anim();
    }

    fn finish_hide(&mut self) {
        self.end_snipping();
        self.hide_from_capture(false);
        self.closing = None;
        self.visible = false;
        self.last_closed = Instant::now();
        self.cancel_pending_enter();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            if let Some(fh) = self.fallback_hwnd {
                let _ = ShowWindow(fh, SW_HIDE);
            }
            SetTimer(Some(self.hwnd), T_TRIM, 1500, None);
        }
        self.stop_anim();
        self.peek = None;
        self.mouse_in_bar = false;
        self.tracking_mouse = false;
    }

    /// After hiding: drop big images only. The working set is NOT emptied: paging everything
    /// back in on the next open is exactly the memory jump we don't want.
    fn trim(&mut self) {
        self.icons.retain(|k, _| !k.starts_with("thumb|") && !k.starts_with("big|"));
        if self.icons.len() > 400 {
            self.icons.clear();
        }
    }

    /// Something changed: draw it on the next vblank tick (and keep ticking while springs move).
    fn start_anim(&mut self) {
        self.needs_render = true;
        self.ensure_ticking();
    }

    /// Make sure vblank ticks are coming, without asking for a redraw by itself (a live frame
    /// that turns out not to touch the bar draws nothing).
    fn ensure_ticking(&mut self) {
        if !self.anim_running {
            self.anim_running = true;
            self.last_tick = Instant::now();
            match VSYNC.get() {
                Some(t) => {
                    let (x, y) = ((self.win.left + self.win.right) / 2, (self.win.top + self.win.bottom) / 2);
                    VSYNC_AT.store(((x as i64) << 32) | (y as u32 as i64), Ordering::Relaxed);
                    ANIM_WANTED.store(true, Ordering::Release);
                    t.unpark();
                    // safety net only: ticks if the vblank wait ever stalls (monitor asleep)
                    unsafe {
                        SetTimer(Some(self.hwnd), T_ANIM, 50, None);
                    }
                }
                None => unsafe {
                    SetTimer(Some(self.hwnd), T_ANIM, 8, None);
                },
            }
        }
    }

    fn stop_anim(&mut self) {
        self.anim_running = false;
        ANIM_WANTED.store(false, Ordering::Release);
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_ANIM);
        }
    }

    fn tick_anim(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32().clamp(0.0, 0.05);
        self.last_tick = now;
        let mut moving = false;

        // open / close (compositor transform: no re-render needed for these)
        let (opacity, scale) = if let Some(c) = self.closing {
            let t = c.elapsed().as_secs_f32() / self.anim.duration(&self.anim.close, 0.14);
            if t >= 1.0 {
                self.finish_hide();
                return;
            }
            moving = true;
            let e = ease_out(t);
            (1.0 - e, self.open_s.v * (1.0 - 0.035 * e))
        } else {
            let elapsed = self.opened_at.elapsed();
            let t = elapsed.as_secs_f32() / self.anim.duration(&self.anim.pop_in, 0.16);
            if t < 1.0 && elapsed <= Duration::from_millis(250) {
                moving = true;
            }
            moving |= self.open_s.step(dt);
            // Guarantee full opacity after 250 ms even if frames were delayed
            let o = if elapsed > Duration::from_millis(250) { 1.0 } else { (0.15 + 0.85 * ease_out(t)).min(1.0) };
            (o, self.open_s.v)
        };
        // what the glass shows inside (not the compositor transform above): only a change here
        // needs a redraw (0.10: the pop-in used to redraw everything every frame)
        let inner_before = self.inner_state();
        // animations that are off jump straight to where they're going (decision 81)
        let an = self.anim.clone();
        let on = |a: &looks::Anim| self.motion && an.runs(a);
        let all = self.motion && an.on;
        let (pop, grow, sel, btn, txt) = (on(&an.pop_in), on(&an.list_grow), on(&an.selection), on(&an.buttons), on(&an.text_fade));
        for (s, run) in [(&mut self.open_s, pop), (&mut self.panel, grow), (&mut self.sel_y, sel), (&mut self.sel_h, sel), (&mut self.scroll, all), (&mut self.chips, btn), (&mut self.echo_t, txt), (&mut self.content, all)] {
            if !run {
                s.set(s.target);
            }
        }
        let (o, sc) = if pop || self.closing.is_some() { (opacity, scale) } else { (1.0, 1.0) };
        if (o, sc) != self.last_visual {
            let (cx, cy) = self.bar_center_px();
            if let Some(g) = &self.gfx {
                g.set_visual(o, sc, cx, cy);
            }
            self.last_visual = (o, sc);
        }
        if self.closing.is_some() && moving {
            return; // nothing inside changes while closing
        }
        moving |= self.panel.step(dt);
        moving |= self.sel_y.step(dt);
        moving |= self.sel_h.step(dt);
        // Hard clamp: spring overshoot can never push the selection highlight onto a Section Header.
        if let Some((_, _, smin, smax)) = view::row_section_bounds(&self.lines, &self.results, self.selected) {
            let hi = (smax - self.sel_h.v.max(1.0)).max(smin);
            if self.sel_y.v < smin || self.sel_y.v > hi {
                self.sel_y.v = self.sel_y.v.clamp(smin, hi);
                self.sel_y.vel = 0.0;
            }
        }
        moving |= self.scroll.step(dt);
        moving |= self.chips.step(dt);
        moving |= self.echo_t.step(dt);
        moving |= self.content.step(dt);

        // staggered rows: fade + slide in
        self.row_anim.resize(self.results.len(), 1.0);
        let rows_on = self.anim_on(&self.anim.rows);
        let row_len = self.anim.duration(&self.anim.rows, 0.22);
        for (i, r) in self.results.iter().enumerate() {
            let a = match self.row_born.get(&r.key) {
                Some(b) if rows_on => {
                    if now < *b {
                        0.0
                    } else {
                        ease_out((now - *b).as_secs_f32() / row_len)
                    }
                }
                _ => 1.0,
            };
            if a < 1.0 {
                moving = true;
            }
            if self.row_anim[i] != a {
                self.needs_render = true;
            }
            self.row_anim[i] = a;
        }

        if self.needs_render || self.inner_state() != inner_before {
            self.render();
        }
        // a frame that couldn't be presented (busy swap chain) asks for one more tick
        if !moving && !self.needs_render {
            self.stop_anim();
        }
    }

    /// The spring values the drawing depends on (compared before/after a tick).
    fn inner_state(&self) -> [f32; 7] {
        [self.panel.v, self.sel_y.v, self.sel_h.v, self.scroll.v, self.chips.v, self.echo_t.v, self.content.v]
    }

    // ---------------- search ----------------

    fn search(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.gen += 1;
        self.results_final = false;
        let raw = self.editor.text();
        // Hot Query Cache: serve preloaded local fast-pass results straight from RAM (< 1 ms)
        if let Some(entry) = self.hot_cache.get(&raw, self.filter) {
            let has_slow = entry.has_slow;
            let gen = self.gen;
            self.apply_search_response(SearchResp {
                gen,
                results: entry.results,
                ghost: entry.ghost,
                inline: entry.inline,
                norm: entry.norm,
                final_pass: !has_slow,
            });
            if !has_slow {
                return;
            }
        }
        let _ = self.req_tx.send(SearchReq { gen: self.gen, raw, filter: self.filter, cancel: self.cancel.clone(), urgent: false });
    }

    fn on_results(&mut self) {
        let mut latest = None;
        while let Ok(r) = self.resp_rx.try_recv() {
            if r.gen == self.gen {
                latest = Some(r);
            }
        }
        let Some(r) = latest else { return };
        self.apply_search_response(r);
    }

    fn apply_search_response(&mut self, mut r: SearchResp) {
        if self.closing.is_some() {
            return;
        }
        if self.preview && self.editor.is_empty() && self.filter == Filter::None {
            r.results = App::preview_samples();
            r.final_pass = true;
        }
        self.results_gen = r.gen;
        self.results_final = r.final_pass;
        if let Some(m) = &mut self.menu {
            m.saved = r.results; // keep the menu on screen; Esc goes back to fresh results
            return;
        }
        let prev_key = self.results.get(self.selected).map(|x| x.key.clone());
        let was_empty = self.results.is_empty();
        let prev_keys: HashSet<String> = self.results.iter().map(|r| r.key.clone()).collect();
        self.results = r.results;
        self.ghost = r.ghost;
        self.inline = if crate::switches::with(|s| s.inline_answer) { r.inline } else { None };
        self.norm = r.norm;
        self.lines = view::lines(&self.results);

        // new rows appear staggered; rows that were already there stay put
        let now = Instant::now();
        let mut k = 0u64;
        let stagger = self.anim.duration(&self.anim.rows, 0.022);
        for r in &self.results {
            if !prev_keys.contains(&r.key) {
                self.row_born.insert(r.key.clone(), now + Duration::from_secs_f32(k.min(8) as f32 * stagger));
                k += 1;
            }
        }
        let keys: HashSet<&str> = self.results.iter().map(|r| r.key.as_str()).collect();
        self.row_born.retain(|k, _| keys.contains(k.as_str()));

        // keep the selection on the same item while you navigate, else the top
        self.selected = if self.results.is_empty() {
            0
        } else if self.navigated {
            prev_key.and_then(|k| self.results.iter().position(|x| x.key == k)).unwrap_or(0)
        } else {
            0
        };
        if self.selected == 0 {
            self.scroll.to(0.0);
        }
        if self.navigated {
            self.update_echo();
        }
        self.retarget(was_empty || !self.navigated);

        // Committed Enter (Smart Wait): as soon as up-to-date results arrive with a real match
        // (or the final pass finishes), execute immediately without extra delay.
        if let Some(pe) = self.pending_enter.as_ref() {
            if pe.gen == self.gen && (self.results_final || has_strong_match(&self.results)) {
                let (ctrl, shift) = (pe.ctrl, pe.shift);
                self.cancel_pending_enter();
                self.execute_now(ctrl, shift);
                return;
            }
        }

        self.request_icons();
        // apps known only by an AUMID: find their exe now, so Enter can switch at once
        for r in self.results.iter().take(4) {
            if let Action::LaunchApp { parsing, exe: None } = &r.action {
                running::prefetch(parsing);
            }
        }
        // likely pick -> warm it up
        if let Some(top) = self.results.first() {
            if top.final_score >= crate::switches::with(|s| s.prewarm_threshold) as f64 {
                if let Some(p) = &top.prewarm {
                    prewarm::request(p);
                }
            }
        }
        self.start_anim();
        self.render();
    }

    fn footer_text(&self) -> &str {
        if self.status.is_empty() {
            self.stream.as_ref().map(|s| s.status.as_str()).unwrap_or("")
        } else {
            &self.status
        }
    }

    fn stream_visible(&self) -> bool {
        self.stream.as_ref().map(|s| s.chat || self.results.get(self.selected).map(|r| r.key == s.key).unwrap_or(false)).unwrap_or(false)
    }

    /// Point every spring at where the layout wants it now.
    fn retarget(&mut self, jump: bool) {
        let footer = !self.footer_text().is_empty();
        let mut target = if self.stream_visible() || self.peek.is_some() { view::m().list_h } else { view::panel_height_for(&self.lines, &self.results, footer) };
        if view::m().layout == 1 && !self.results.is_empty() {
            // List + preview: tall enough for the preview whatever the number of rows
            target = target.max(300f32.min(view::m().list_h));
            self.schedule_pane();
        }
        self.panel.to(target);
        if self.results.is_empty() {
            self.selected = 0;
            self.sel_y.set(0.0);
            self.sel_h.set(0.0);
            self.scroll.to(0.0);
            self.start_anim();
            return;
        }
        self.selected = self.selected.min(self.results.len() - 1);
        // Scroll first: when the List has to move, the highlight is locked to its row and moves
        // with the text as one piece (both are drawn at `y - scroll`). It glides on its own only
        // between rows that are already visible within the same section (never crossing a Section Header).
        let before = self.scroll.target;
        self.ensure_visible();
        let scrolling = (self.scroll.target - before).abs() > 0.5 || !self.scroll.settled();
        if let Some((y, h, smin, smax)) = view::row_section_bounds(&self.lines, &self.results, self.selected) {
            let crossing_header = self.sel_y.v < smin - 0.5 || self.sel_y.v + self.sel_h.v > smax + 0.5;
            if jump || self.sel_h.v < 1.0 || scrolling || crossing_header || !self.anim_on(&self.anim.selection) {
                self.sel_y.set(y);
                self.sel_h.set(h);
            } else {
                self.sel_y.to(y);
                self.sel_h.to(h);
            }
        } else {
            self.sel_y.set(0.0);
            self.sel_h.set(0.0);
        }
        self.start_anim();
    }

    fn request_icons(&mut self) {
        if self.gfx.is_none() {
            return;
        }
        self.icon_gen += 1;
        let gen = self.icon_gen;
        ICON_GEN.store(gen, Ordering::Release);
        let size = (view::m().icon * self.scale).round() as i32;
        for r in &self.results {
            if let Some(k) = view::icon_key(&r.icon) {
                if !self.icons.contains_key(&k) && self.icon_pending.insert(k.clone()) {
                    let _ = self.icon_tx.send(IconReq { key: k.clone(), parsing: k, size, thumb: false, gen });
                }
            }
        }
    }

    fn on_icons(&mut self) {
        let mut changed = false;
        while let Ok(r) = self.icon_rx.try_recv() {
            self.icon_pending.remove(&r.key);
            if r.skipped {
                continue;
            }
            let bmp = match (&self.gfx, r.px) {
                (Some(g), Some(px)) => view::make_bitmap(&g.d2d, px.width, px.height, &px.data),
                _ => None,
            };
            self.icons.insert(r.key, bmp);
            changed = true;
        }
        // bounded cache: forget icons nobody is looking at
        if self.icons.len() > 400 {
            let keep: HashSet<String> = self.results.iter().filter_map(|r| view::icon_key(&r.icon)).collect();
            self.icons.retain(|k, _| keep.contains(k));
        }
        if changed && self.visible {
            self.render();
        }
    }

    // ---------------- selection echo ----------------

    fn update_echo(&mut self) {
        let e = if self.navigated && crate::switches::with(|s| s.echo) {
            self.results.get(self.selected).map(|r| view::Echo { typed: self.editor.text(), name: r.title.clone(), kind: view::kind_label(r) })
        } else {
            None
        };
        self.set_echo(e);
    }

    fn set_echo(&mut self, e: Option<view::Echo>) {
        if e == self.echo {
            return;
        }
        self.echo_prev = self.echo.take();
        let had_something = self.echo_prev.is_some() || e.is_some();
        self.echo = e;
        if had_something && self.anim_on(&self.anim.text_fade) {
            self.echo_t.set(0.0);
            self.echo_t.to(1.0);
            self.start_anim();
        } else {
            self.echo_t.set(1.0);
        }
    }

    /// → / Tab while the bar echoes a selection: take that name into the box.
    fn accept_echo(&mut self) {
        if let Some(e) = self.echo.clone() {
            self.editor.set(&e.name);
            self.edited();
        }
    }

    // ---------------- peek ----------------

    fn toggle_peek(&mut self) {
        if self.menu.is_some() {
            return;
        }
        if self.peek.is_some() {
            self.peek = None;
            self.content.set(0.0);
            self.content.to(1.0);
            self.retarget(false);
            self.render();
            return;
        }
        let Some(r) = self.results.get(self.selected).cloned() else { return };
        if let Some(ql) = &self.quicklook {
            let mut path = match &r.preview {
                Preview::File { path } | Preview::Folder { path } => Some(path.clone()),
                Preview::App { exe } => exe.clone(),
                _ => None,
            };
            if let Some(p) = &path {
                if p.to_lowercase().ends_with(".lnk") {
                    if let Some(t) = actions::resolve_lnk(p) {
                        path = Some(t);
                    }
                }
            }
            if let Some(p) = &path {
                if std::path::Path::new(p).exists() {
                    let _ = std::process::Command::new(ql).arg(p).spawn();
                    return;
                }
            }
        }
        self.peek_gen += 1;
        let _ = self.peek_tx.send(PeekReq { gen: self.peek_gen, for_pane: false, result: r, scale: self.scale });
    }

    fn schedule_pane(&mut self) {
        let key = self.results.get(self.selected).map(|r| r.key.as_str());
        if self.pane.as_ref().map(|p| Some(p.key.as_str()) == key).unwrap_or(false) {
            return;
        }
        unsafe {
            SetTimer(Some(self.hwnd), T_PANE, if self.pane.is_none() { 10 } else { 60 }, None);
        }
    }

    /// Fill the preview pane for the selected result off the UI thread (decision 105).
    fn update_pane(&mut self) {
        if view::m().layout != 1 || !self.visible {
            self.pane = None;
            return;
        }
        let Some(r) = self.results.get(self.selected).cloned() else {
            self.pane = None;
            return;
        };
        self.peek_gen += 1;
        let _ = self.peek_tx.send(PeekReq { gen: self.peek_gen, for_pane: true, result: r, scale: self.scale });
    }

    fn on_peek(&mut self) {
        let mut latest = None;
        while let Ok(resp) = self.peek_rx.try_recv() {
            if resp.gen == self.peek_gen {
                latest = Some(resp);
            }
        }
        let Some(resp) = latest else { return };
        if !self.visible || self.closing.is_some() {
            return;
        }
        let sel_key = self.results.get(self.selected).map(|r| r.key.as_str());
        if sel_key != Some(resp.peek.key.as_str()) {
            return;
        }
        if let Some((key, parsing, size, thumb)) = resp.icon_req {
            if self.gfx.is_some() && !self.icons.contains_key(&key) && self.icon_pending.insert(key.clone()) {
                let gen = self.icon_gen.max(1);
                let _ = self.icon_tx.send(IconReq { key, parsing, size, thumb, gen });
            }
        }
        if resp.for_pane {
            let keep = resp.peek.image_key.clone();
            let big = self.icons.keys().filter(|k| k.starts_with("thumb|") || k.starts_with("big|")).count();
            if big > 24 {
                self.icons.retain(|k, _| !(k.starts_with("thumb|") || k.starts_with("big|")) || Some(k) == keep.as_ref());
            }
            self.pane = Some(resp.peek);
            self.render();
        } else {
            self.peek = Some(resp.peek);
            self.content.set(0.0);
            self.content.to(1.0);
            self.retarget(false);
            self.render();
        }
    }

    // ---------------- rendering ----------------

    fn glass_consts(&self, g: &Gfx, panel_h: f32) -> GlassConsts {
        let s = self.scale;
        let m = view::m();
        let l = &self.look;
        let bar = view::bar_rect();
        let pr = view::panel_rect(panel_h);
        let t = l.frost.clamp(0.0, 1.0);
        let dark = self.theme.dark;
        // Era glass (decision 109): before Tahoe there was no refraction — Yosemite → Sequoia frosted
        // vibrancy, Leopard translucent white, Tiger solid Aqua
        let era = l.glass_era();
        let old = matches!(era, "bigsur" | "yosemite" | "leopard" | "tiger");
        let mut tint_a = if l.pure_black { 0.93 } else if dark { 0.05 + 0.6 * t } else { 0.12 + 0.62 * t };
        match era {
            "leopard" => tint_a = tint_a.max(0.78),
            "tiger" => tint_a = 0.97,
            _ => {}
        }
        let rim = if dark { 0.55 } else { 0.8 }
            * (l.rim_light.clamp(0.0, 1.0) / 0.7)
            * match era {
                "bigsur" | "yosemite" => 0.35,
                "leopard" => 0.15,
                "tiger" => 0.0,
                _ => 1.0,
            };
        // the rim light turns towards the mouse (Looks → Mouse); not on Lite, where every
        // mouse move would cost a full glass pass
        let light = if l.light_follows && self.tier != Tier::Lite { self.light } else { None };
        GlassConsts {
            bar: [bar.left * s, bar.top * s, (bar.right - bar.left) * s, (bar.bottom - bar.top) * s],
            panel: [pr.left * s, pr.top * s, (pr.right - pr.left) * s, if panel_h < 1.0 { 0.0 } else { panel_h * s }],
            radii: [m.bar_radius * s, m.panel_radius * s, (panel_h / 40.0).clamp(0.0, 1.0), 1.0],
            tint: [self.theme.tint[0], self.theme.tint[1], self.theme.tint[2], tint_a],
            params: [if old { 0.0 } else { l.refraction * s }, 22.0 * s, 0.55 + 0.45 * t, rim],
            params2: [g.width as f32, g.height as f32, if l.show_borders { 1.0 } else { 0.0 }, if dark { 1.0 } else { 0.0 }],
            params3: [if dark { 0.38 } else { 0.18 }, 26.0 * s, 1.25, s],
            quality: [if self.tier == Tier::Full && !old { 1.0 } else { 0.0 }, light.map(|p| p.0).unwrap_or(0.0), light.map(|p| p.1).unwrap_or(0.0), if light.is_some() { 1.0 } else { 0.0 }],
        }
    }

    fn render(&mut self) {
        if !self.visible {
            return;
        }
        // panel height snapped to whole pixels: the glass cache hits more often
        let panel_h = ((self.panel.v.max(0.0) * self.scale).round() / self.scale).min(view::m().list_h + 4.0);
        if self.gfx.is_none() {
            if let Some(fh) = self.fallback_hwnd {
                let status = self.footer_text().to_string();
                let placeholder = if self.stream.as_ref().map(|s| s.chat).unwrap_or(false) { "Ask a follow-up…" } else { "Search or Ask" };
                let ac = self.theme.accent;
                let accent_rgb = ((ac.r * 255.0).clamp(0.0, 255.0) as u8, (ac.g * 255.0).clamp(0.0, 255.0) as u8, (ac.b * 255.0).clamp(0.0, 255.0) as u8);
                let st = fallback::FallbackState {
                    dark: self.theme.dark,
                    accent_rgb,
                    scale: self.scale,
                    editor: &self.editor,
                    placeholder,
                    results: &self.results,
                    lines: &self.lines,
                    selected: self.selected,
                    scroll: self.scroll.v,
                    panel_h,
                    status: &status,
                    caret_on: self.caret_on && self.echo.is_none(),
                };
                self.hit = fallback::paint(fh, &st);
                self.needs_render = false;
                self.update_region(panel_h);
            }
            return;
        }
        let Some(g) = &self.gfx else { return };
        let Some(fonts) = &self.fonts else { return };
        let _stage = guard::enter(if self.tier != Tier::Lite { Stage::DrawFull } else { Stage::DrawLite });
        let k = self.glass_consts(g, panel_h);
        g.draw_glass(&k);

        // keep the caret visible in a long query
        let area = view::text_area();
        let aw = area.right - area.left - 24.0;
        let cx = if self.editor.is_empty() {
            0.0
        } else {
            view::caret_x_for(&g.dwrite, fonts, &self.editor.text(), self.editor.utf16_index(self.editor.caret))
        };
        if cx - self.text_scroll > aw {
            self.text_scroll = cx - aw;
        } else if cx < self.text_scroll {
            self.text_scroll = cx;
        }

        let peek = self.peek.as_ref().and_then(|pk| {
            self.results.iter().find(|r| r.key == pk.key).map(|r| view::PeekInfo {
                result: r,
                image: pk.image_key.as_ref().and_then(|k| self.icons.get(k)).and_then(|b| b.as_ref()),
                meta: &pk.meta,
                lines: &pk.lines,
            })
        });
        let pane = self.pane.as_ref().and_then(|pk| {
            self.results.iter().find(|r| r.key == pk.key).map(|r| view::PeekInfo {
                result: r,
                image: pk.image_key.as_ref().and_then(|k| self.icons.get(k)).and_then(|b| b.as_ref()),
                meta: &pk.meta,
                lines: &pk.lines,
            })
        });
        let status = self.footer_text().to_string();
        let frame = Frame {
            editor: &self.editor,
            ghost: if self.echo.is_some() { None } else { self.ghost.as_deref() },
            inline: if self.echo.is_some() { None } else { self.inline.as_deref() },
            echo: self.echo.as_ref(),
            echo_prev: self.echo_prev.as_ref(),
            echo_t: self.echo_t.v,
            caret_on: self.caret_on && self.echo.is_none(),
            filter: self.filter,
            results: &self.results,
            lines: &self.lines,
            selected: self.selected,
            sel_y: self.sel_y.v,
            sel_h: self.sel_h.v,
            hover: self.hover,
            row_hover: self.look.row_hover,
            scroll: self.scroll.v,
            panel_h,
            text_scroll: self.text_scroll,
            icons: &self.icons,
            row_anim: &self.row_anim,
            chips_alpha: self.chips.v.clamp(0.0, 1.0),
            content_alpha: self.content.v.clamp(0.0, 1.0),
            status: &status,
            placeholder: if self.stream.as_ref().map(|s| s.chat).unwrap_or(false) { "Ask a follow-up…" } else { "Search or Ask" },
            stream: if self.stream_visible() {
                self.stream.as_ref().map(|s| view::StreamInfo { text: &s.text, running: s.running, chat: s.chat })
            } else {
                None
            },
            peek,
            pane,
        };
        unsafe {
            g.d2d.BeginDraw();
            let p = Painter::new(&g.d2d, &g.d2d_brush, &g.dwrite, fonts, self.theme, self.scale);
            self.hit = view::draw(&p, &frame);
            if let Err(e) = g.d2d.EndDraw(None, None) {
                self.on_gpu_error(&format!("Direct2D: {e:?}"));
                return;
            }
        }
        self.needs_render = false;
        match g.present_nowait() {
            Ok(true) => {}
            // the swap chain was still busy: show this state on the next vblank tick instead of
            // blocking the UI thread (keys and scrolling would wait behind it)
            Ok(false) => {
                self.needs_render = true;
                self.ensure_ticking();
            }
            Err(e) => {
                if g.device_lost()
                    || e.code() == windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED
                    || e.code() == windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_RESET
                    || e.code() == windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_HUNG
                    || e.code() == D2DERR_RECREATE_TARGET
                {
                    self.on_gpu_error(&format!("present: {e:?}"));
                    return;
                }
            }
        }
        self.update_region(panel_h);
    }

    /// The GPU was reset or removed (driver update or crash, GPU switched, remote desktop).
    /// Rebuild everything; if it keeps happening, step down and ultimately drop into plain-GDI
    /// Emergency Fallback so Glare stays visible and usable.
    fn on_gpu_error(&mut self, what: &str) {
        self.device_losses += 1;
        log(&format!("graphics device lost ({what}), #{} in this run", self.device_losses));
        self.gfx = None;
        if self.device_losses == 3 && guard::step_down("the GPU was lost 3 times in one run").is_some() {
            self.level = guard::level();
            self.tier = Tier::Lite;
        }
        if self.visible {
            if self.device_losses <= 6 {
                // reopen at once: new device, new snapshot of what's behind
                self.finish_hide();
                self.show();
            } else {
                // GPU stack keeps failing: switch to plain-GDI Emergency Fallback instead of disappearing
                self.enter_fallback();
                if let Some(fh) = self.fallback_hwnd {
                    let RECT { left: x, top: y, right, bottom } = self.win;
                    unsafe {
                        let _ = SetWindowPos(fh, Some(HWND_TOPMOST), x, y, right - x, bottom - y, SWP_NOACTIVATE);
                        let _ = ShowWindow(fh, SW_SHOW);
                        self.take_focus();
                    }
                    self.render();
                }
            }
        }
    }

    /// Apply a new graphics level now (tray → Try full glass again).
    fn apply_level(&mut self) {
        self.level = guard::level();
        self.live_failed = false;
        self.device_losses = 0;
        if let Some(sw) = &mut self.settings {
            sw.stop_live();
        }
        self.settings_sync_live();
        if self.visible {
            self.finish_hide();
        }
        self.gfx = None;
        self.init_graphics();
        if self.gfx.is_none() {
            self.enter_fallback();
        }
    }

    /// Clicks outside the glass (or outside the Bar/Panel in Emergency Fallback) go to the windows underneath.
    fn update_region(&mut self, panel_h: f32) {
        let h = panel_h.round() as i32;
        if h == self.region_h {
            return;
        }
        self.region_h = h;
        let s = self.scale;
        let fallback = self.gfx.is_none();
        let pad = if fallback { 2.0 } else { 18.0 };
        let b = view::bar_rect();
        let ah = self.active_hwnd();
        unsafe {
            let rgn = CreateRoundRectRgn(
                ((b.left - pad) * s) as i32,
                ((b.top - pad) * s) as i32,
                ((b.right + pad) * s) as i32,
                ((b.bottom + pad) * s) as i32,
                ((2.0 * if fallback { view::m().bar_radius.min(18.0) } else { view::m().bar_radius } + pad) * s) as i32,
                ((2.0 * if fallback { view::m().bar_radius.min(18.0) } else { view::m().bar_radius } + pad) * s) as i32,
            );
            if h > 4 {
                let p = view::panel_rect(panel_h);
                let extra = if fallback { 0.0 } else { 8.0 };
                let r2 = CreateRoundRectRgn(
                    ((p.left - pad) * s) as i32,
                    ((p.top - pad / 2.0) * s) as i32,
                    ((p.right + pad) * s) as i32,
                    ((p.bottom + pad + extra) * s) as i32,
                    ((2.0 * if fallback { view::m().panel_radius.min(16.0) } else { view::m().panel_radius } + if fallback { 2.0 } else { 12.0 }) * s) as i32,
                    ((2.0 * if fallback { view::m().panel_radius.min(16.0) } else { view::m().panel_radius } + if fallback { 2.0 } else { 12.0 }) * s) as i32,
                );
                CombineRgn(Some(rgn), Some(rgn), Some(r2), RGN_OR);
                let _ = DeleteObject(r2.into());
            }
            SetWindowRgn(ah, Some(rgn), true); // the system owns rgn now
        }
    }

    // ---------------- input ----------------

    fn edited(&mut self) {
        self.cancel_pending_enter();
        self.pending_confirm = None;
        self.status.clear();
        self.caret_on = true;
        self.selected = 0;
        self.navigated = false;
        self.set_echo(None);
        self.ghost = None;
        self.inline = None;
        self.peek = None;
        self.menu = None;
        self.search();
        if let Some((y, h)) = view::row_y(&self.lines, &self.results, 0) {
            self.sel_y.set(y);
            self.sel_h.set(h);
        } else {
            self.sel_y.set(0.0);
            self.sel_h.set(0.0);
        }
        self.render();
    }

    fn move_sel(&mut self, delta: i32) {
        self.cancel_pending_enter();
        if self.results.is_empty() {
            return;
        }
        let n = self.results.len() as i32;
        self.selected = (self.selected as i32 + delta).clamp(0, n - 1) as usize;
        self.navigated = true;
        // held key: the list keeps up with the selection (and scrolls a row ahead, below)
        self.scroll.retune(self.scroll_response(self.key_repeat), 1.0);
        self.update_echo();
        self.retarget(false);
        if self.peek.is_some() {
            // Peek follows the selection
            self.peek = None;
            self.toggle_peek();
        }
        self.render();
    }

    // ---------------- Ctrl+K action menu ----------------

    fn toggle_menu(&mut self) {
        if self.menu.is_some() {
            self.close_menu();
            return;
        }
        let Some(r) = self.results.get(self.selected).cloned() else { return };
        let rows = build_menu(&r, self.quicklook.is_some());
        let saved = std::mem::replace(&mut self.results, rows);
        self.menu = Some(Menu { saved, saved_selected: self.selected, origin: r.clone() });
        self.status = format!("Actions for “{}” · Esc goes back", r.title);
        self.after_list_swap();
    }

    fn close_menu(&mut self) {
        let Some(m) = self.menu.take() else { return };
        self.results = m.saved;
        self.selected = m.saved_selected.min(self.results.len().saturating_sub(1));
        if let Some(i) = self.results.iter().position(|x| x.key == m.origin.key) {
            self.selected = i;
        }
        self.status.clear();
        self.pending_confirm = None;
        self.after_list_swap();
    }

    fn after_list_swap(&mut self) {
        self.lines = view::lines(&self.results);
        let now = Instant::now();
        self.row_born.clear();
        for (k, r) in self.results.iter().enumerate() {
            self.row_born.insert(r.key.clone(), now + Duration::from_millis((k as u64).min(8) * 18));
        }
        if self.menu.is_some() {
            self.selected = 0;
            self.navigated = false;
            self.set_echo(None);
        }
        self.scroll.to(0.0);
        self.retarget(true);
        self.request_icons();
        self.render();
    }

    fn view_height(&self) -> f32 {
        let footer = if self.footer_text().is_empty() { 0.0 } else { view::m().footer_h };
        (self.panel.target - 2.0 * view::m().pad - footer).max(view::m().row_h)
    }

    fn ensure_visible(&mut self) {
        let max = (view::content_height(&self.lines, &self.results) - self.view_height()).max(0.0);
        if let Some((y, h)) = view::row_y(&self.lines, &self.results, self.selected) {
            let view_h = self.view_height();
            // while a key is held, keep one row of room past the selection so the scroll spring's
            // small lag never hides the highlighted row
            let ahead = if self.key_repeat && view_h >= 3.0 * view::m().row_h { view::m().row_h } else { 0.0 };
            let mut target = self.scroll.target;
            // include the section header above the first row of a section
            let header_above = self.selected > 0 && self.lines.iter().position(|l| matches!(l, Line::Row(i) if *i == self.selected)).map(|p| p > 0 && matches!(self.lines[p - 1], Line::Header(_))).unwrap_or(false);
            let top = if self.selected == 0 { 0.0 } else if header_above { y - view::m().header_h } else { y };
            if top - ahead < target {
                target = (top - ahead).max(0.0);
            } else if y + h + ahead > target + view_h {
                target = y + h + ahead - view_h;
            }
            self.scroll.to(target.clamp(0.0, max));
        } else {
            self.scroll.to(self.scroll.target.clamp(0.0, max));
        }
    }

    fn cancel_pending_enter(&mut self) {
        if self.pending_enter.take().is_some() {
            URGENT_ENTER.store(false, Ordering::Release);
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_ENTER);
            }
        }
    }

    fn on_enter_timeout(&mut self) {
        let Some(pe) = self.pending_enter.take() else {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_ENTER);
            }
            return;
        };
        URGENT_ENTER.store(false, Ordering::Release);
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_ENTER);
        }
        if !self.visible || self.closing.is_some() {
            return;
        }
        if self.results_gen == pe.gen && !self.results.is_empty() {
            self.execute_now(pe.ctrl, pe.shift);
        }
    }

    fn execute(&mut self, ctrl: bool, shift: bool) {
        if self.preview {
            return; // the settings preview only shows things
        }
        // in an AI chat, Enter sends a follow-up
        if self.stream.as_ref().map(|s| s.chat && !s.running).unwrap_or(false) && !ctrl {
            let t = self.editor.text();
            if !t.trim().is_empty() {
                self.ask_ai(t.trim().trim_start_matches("ai:").trim());
            }
            return;
        }
        // Ctrl+K menu items are already local & current
        if self.menu.is_some() {
            self.execute_now(ctrl, shift);
            return;
        }
        if self.editor.is_empty() && self.filter == Filter::None && self.results.is_empty() {
            return;
        }
        let current = self.results_gen == self.gen;
        let ready = if self.navigated && current {
            true
        } else if current {
            has_strong_match(&self.results) || (self.results_final && self.apps.is_ready())
        } else {
            false
        };
        if ready {
            self.cancel_pending_enter();
            self.execute_now(ctrl, shift);
            return;
        }
        // Committed Enter (Smart Wait): wait silently (no extra status UI) for results matching
        // the exact query generation (and skip slow-provider debounce if needed).
        let already_waiting = self.pending_enter.is_some();
        self.pending_enter = Some(PendingEnter { gen: self.gen, ctrl, shift });
        URGENT_ENTER.store(true, Ordering::Release);
        if current && self.results_final && !self.apps.is_ready() {
            // Cold first-start edge case: fast pass already ran before Start menu apps finished loading
            let _ = self.req_tx.send(SearchReq { gen: self.gen, raw: self.editor.text(), filter: self.filter, cancel: self.cancel.clone(), urgent: true });
        }
        if !already_waiting {
            unsafe {
                SetTimer(Some(self.hwnd), T_ENTER, 1500, None);
            }
        }
    }

    fn execute_now(&mut self, ctrl: bool, shift: bool) {
        let Some(r) = self.results.get(self.selected).cloned() else { return };
        if r.confirm && crate::switches::with(|s| s.double_enter) && self.pending_confirm.as_deref() != Some(r.key.as_str()) {
            self.pending_confirm = Some(r.key.clone());
            self.status = format!("Press Enter again to run “{}”", r.title);
            self.retarget(false);
            self.render();
            return;
        }
        self.pending_confirm = None;
        self.status.clear();
        if self.menu.is_some() {
            self.close_menu();
        }
        self.execute_result(r, ctrl, shift);
    }

    fn execute_result(&mut self, r: SearchResult, ctrl: bool, shift: bool) {
        let text = self.editor.text();
        match &r.action {
            Action::Do { op, arg } => {
                let (op, arg) = (op.clone(), arg.clone());
                match op.as_str() {
                    "peek" => {
                        if let Some(i) = self.results.iter().position(|x| x.key == arg) {
                            self.selected = i;
                        }
                        self.toggle_peek();
                        return;
                    }
                    "glare_settings" => {
                        // `settings blur` in the bar: open the settings window at that setting
                        self.hide();
                        self.open_settings(if arg.is_empty() { None } else { Some(&arg) });
                        return;
                    }
                    "ai_provider" | "ai_model" => {
                        if op == "ai_provider" {
                            self.cfg.ai_provider = arg.clone();
                        } else {
                            self.cfg.openrouter_model = arg.clone();
                            self.cfg.ai_provider = "openrouter".into();
                        }
                        self.cfg.save();
                        *crate::search::extra::AI_LABEL.write() = ai::provider_label(&self.cfg);
                        system::notify(self.hwnd, "Glare AI", &format!("ai: now asks {}", ai::provider_label(&self.cfg)));
                        self.hide();
                        return;
                    }
                    "calc" | "desmos" => {
                        let calc = Action::Calc { copy: String::new(), input: arg, equation: op == "desmos" };
                        let r2 = SearchResult::new("calc:menu", "", Category::Answer).action(calc);
                        self.execute_result(r2, true, op == "desmos");
                        return;
                    }
                    _ => {}
                }
                if op == "save_key" {
                    // the key never stays anywhere: not in the box, history or recall
                    self.editor.set("");
                    self.last_query.clear();
                }
                self.hide();
                let hv = self.hwnd.0 as isize;
                std::thread::spawn(move || match ops::run(&op, &arg) {
                    Ok(m) if !m.is_empty() => system::notify(HWND(hv as _), "Glare", &m),
                    Err(e) => system::notify(HWND(hv as _), "Glare", &e),
                    _ => {}
                });
                return;
            }
            Action::Paste(t) => {
                util::set_clipboard_text(t);
                let prev = HWND(self.prev_foreground as _);
                self.hide();
                if !ctrl {
                    clipboard::paste_into(prev);
                }
                return;
            }
            Action::SetQuery(s) => {
                self.editor.set(s);
                self.edited();
                return;
            }
            Action::AskAi(q) => {
                let q = q.clone();
                self.ask_ai(&q);
                return;
            }
            Action::RunCommand(cmd) => {
                self.store.add_history(text.trim(), "command", None, 1.0);
                if ctrl {
                    self.runner.run_in_terminal(cmd, shift);
                    self.hide();
                } else {
                    let sink = self.start_stream(&r.key, false);
                    self.runner.run(cmd, sink);
                    self.render();
                }
                return;
            }
            Action::PasteClip(id) => {
                if let Some(c) = self.store.clip(*id) {
                    clipboard::restore(&c);
                    let prev = HWND(self.prev_foreground as _);
                    self.hide();
                    // Enter pastes, Ctrl+Enter only copies — or the other way round (Tools & keys)
                    if crate::switches::with(|s| s.clip_enter_pastes) != ctrl {
                        clipboard::paste_into(prev);
                    }
                }
                return;
            }
            Action::Calc { copy, input, equation } => {
                if let Ok(v) = copy.parse::<f64>() {
                    crate::search::math::set_ans(v);
                }
                self.store.add_history(text.trim(), "glare", None, 1.0);
                let hv = self.hwnd.0 as isize;
                // Ctrl+Enter: Windows Calculator, Desmos or copy the expression (Tools & keys);
                // Ctrl+K's own rows always do what they say
                let target = if r.key == "calc:menu" { "calculator".to_string() } else { crate::switches::with(|s| s.math_ctrl_enter.clone()) };
                if ctrl && !shift && !*equation && target == "copy" {
                    util::set_clipboard_text(input);
                } else if ctrl && (shift || *equation || target == "desmos") {
                    // Desmos has no "open with this expression" link: copy it, open Desmos
                    util::set_clipboard_text(input);
                    util::shell_open("https://www.desmos.com/calculator", None, None);
                    system::notify(self.hwnd, "Desmos", &format!("{input} is copied — press Ctrl+V in Desmos to graph it."));
                } else if ctrl {
                    let expr = calculator_text(input);
                    std::thread::spawn(move || open_in_calculator(&expr, HWND(hv as _)));
                } else {
                    util::set_clipboard_text(copy);
                }
                self.hide();
                return;
            }
            Action::Timer { secs, label } => {
                self.store.add_reminder(crate::search::store::now() + *secs as i64, label);
                system::notify(self.hwnd, "Timer started", &format!("{label} — I'll tell you when it's done."));
                self.hide();
                return;
            }
            Action::Remind { due, text } => {
                self.store.add_reminder(*due, text);
                system::notify(self.hwnd, "Reminder set", &format!("{} at {}", text, crate::search::quick::fmt_clock(*due, system::local_offset())));
                self.hide();
                return;
            }
            Action::CancelReminder(id) => {
                self.store.delete_reminder(*id);
                self.search();
                return;
            }
            Action::System(id) => {
                let id = id.clone();
                self.hide();
                let hv = self.hwnd.0 as isize;
                std::thread::spawn(move || match system::run(&id) {
                    Ok(m) if !m.is_empty() => system::notify(HWND(hv as _), "Glare", &m),
                    Err(e) => system::notify(HWND(hv as _), "Glare", &e),
                    _ => {}
                });
                return;
            }
            Action::Note(t) => {
                let ok = system::add_note(t);
                system::notify(self.hwnd, if ok { "Note saved" } else { "Couldn't save the note" }, t);
                self.hide();
                return;
            }
            Action::InstallUpdate => {
                self.install_update(true);
                return;
            }
            _ => {}
        }
        self.hide();
        // already open → bring its window forward, right as the bar starts closing (decision 62);
        // Shift+Enter (and the Ctrl+K "Open new window" row) always start a new one, and so do
        // terminals (decision 165, in `find`)
        let mut handled = false;
        if let Action::LaunchApp { parsing, exe } = &r.action {
            if self.cfg.switch_to_open && !ctrl && !shift && r.key != "menu:new" {
                if let Some(w) = running::find(parsing, exe.as_deref()) {
                    if running::activate(w) {
                        handled = true;
                    }
                }
            }
        }
        if !handled && ctrl && !shift {
            let target = r.reveal.clone().or_else(|| match &r.action {
                Action::Open(p) => Some(p.clone()),
                Action::LaunchApp { exe, .. } => exe.clone(),
                _ => None,
            });
            if let Some(t) = target {
                actions::reveal_path(&t);
                handled = true;
            }
        }
        if !handled {
            if let Action::Copy(c) = &r.action {
                if let Ok(v) = c.parse::<f64>() {
                    crate::search::math::set_ans(v);
                }
            }
            actions::execute(&r.action, &actions::Mods { ctrl, admin: ctrl && shift }, &self.cfg);
        }
        // Record pick & history after launching so SQLite never sits on the launch critical path
        let mut learned = false;
        if r.learnable && crate::switches::with(|s| s.learning) {
            self.store.record_pick(&r.key, &r.title, r.reveal.as_deref().or(r.prewarm.as_deref()), &self.norm);
            learned = true;
        }
        if text.trim().chars().count() >= 2 && r.category != Category::Answer {
            self.store.add_history(text.trim(), "glare", None, 1.0);
            learned = true;
        }
        if learned {
            self.refresh_hot_cache();
        }
    }

    fn start_stream(&mut self, key: &str, chat: bool) -> command::Sink {
        self.out_gen += 1;
        let keep = if chat { self.stream.take().filter(|s| s.chat).map(|s| s.text).unwrap_or_default() } else { String::new() };
        let fresh = keep.is_empty();
        self.stream = Some(StreamView { key: key.to_string(), text: keep.clone(), status: String::new(), running: true, chat, answer_start: keep.len() });
        self.peek = None;
        if fresh {
            self.content.set(0.0);
            self.content.to(1.0);
        }
        self.retarget(false);
        command::Sink { tx: self.out_tx.clone(), hwnd: self.hwnd.0 as isize, gen: self.out_gen }
    }

    fn ask_ai(&mut self, q: &str) {
        if q.trim().is_empty() {
            return;
        }
        self.chat.push(ai::Msg { role: "user", content: q.to_string() });
        let sink = self.start_stream("ai:ask", true);
        if let Some(s) = &mut self.stream {
            if !s.text.is_empty() {
                s.text.push_str("\n\n");
            }
            s.text.push_str(&format!("› {q}\n\n"));
            s.answer_start = s.text.len();
        }
        self.editor.set("");
        self.ghost = None;
        self.inline = None;
        self.navigated = false;
        self.set_echo(None);
        ai::CANCEL.store(false, Ordering::Relaxed);
        let cfg = self.cfg.clone();
        let history = self.chat.clone();
        std::thread::spawn(move || {
            if let Err(e) = ai::chat(&cfg, &history, &sink) {
                sink.done(format!("⚠ {e}"));
            }
        });
        self.search();
        self.render();
    }

    fn on_output(&mut self) {
        let mut changed = false;
        while let Ok(o) = self.out_rx.try_recv() {
            let Some(s) = &mut self.stream else { continue };
            match o {
                command::Out::Text(g, t) if g == self.out_gen => {
                    s.text.push_str(&t);
                    if s.text.len() > 300_000 {
                        let cut = s.text.len() - 200_000;
                        let cut = (cut..s.text.len()).find(|i| s.text.is_char_boundary(*i)).unwrap_or(cut);
                        s.text.drain(..cut);
                        s.answer_start = s.answer_start.saturating_sub(cut);
                    }
                }
                command::Out::Status(g, t) if g == self.out_gen => s.status = t,
                command::Out::Done(g, t) if g == self.out_gen => {
                    s.running = false;
                    s.status = t;
                    if s.chat {
                        let answer = s.text.get(s.answer_start..).unwrap_or("").trim().to_string();
                        if !answer.is_empty() {
                            self.chat.push(ai::Msg { role: "assistant", content: answer });
                        }
                    }
                }
                _ => continue,
            }
            changed = true;
        }
        if changed && self.visible {
            self.retarget(false);
            self.render();
        }
    }

    fn check_reminders(&mut self) {
        let now = crate::search::store::now();
        for (id, due, text) in self.store.reminders() {
            if due <= now {
                system::notify(self.hwnd, "⏰ Glare", &text);
                self.store.delete_reminder(id);
            }
        }
    }

    fn key_down(&mut self, vk: u16) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => {
                if self.pending_enter.is_some() {
                    self.cancel_pending_enter();
                } else if self.menu.is_some() {
                    self.close_menu();
                } else if self.peek.is_some() {
                    self.toggle_peek();
                } else if self.stream.as_ref().map(|s| s.running).unwrap_or(false) {
                    self.runner.stop();
                    ai::CANCEL.store(true, Ordering::Relaxed);
                } else if self.stream.is_some() {
                    self.stream = None;
                    self.chat.clear();
                    self.content.set(0.0);
                    self.content.to(1.0);
                    self.retarget(false);
                    self.render();
                } else if self.echo.is_some() {
                    // first Esc drops the echo, back to what you typed
                    self.navigated = false;
                    self.set_echo(None);
                    self.render();
                } else if !self.editor.is_empty() {
                    self.editor.set("");
                    self.edited();
                } else if self.filter != Filter::None {
                    self.filter = Filter::None;
                    self.edited();
                } else {
                    self.hide();
                }
            }
            VK_RETURN => self.execute(ctrl, shift),
            VK_SPACE if shift && !ctrl && !self.results.is_empty() => {
                self.swallow_space = true;
                self.toggle_peek();
            }
            VK_UP if self.results.is_empty() && self.editor.is_empty() && !self.last_query.is_empty() => {
                let q = self.last_query.clone();
                self.editor.set(&q);
                self.editor.select_all();
                self.edited();
            }
            VK_UP => self.move_sel(-1),
            VK_DOWN => self.move_sel(1),
            VK_PRIOR => self.move_sel(-8),
            VK_NEXT => self.move_sel(8),
            VK_TAB => {
                if self.echo.is_some() && !shift {
                    self.accept_echo();
                } else if let Some(g) = self.ghost.take() {
                    self.editor.end(false);
                    self.editor.insert(&g);
                    self.edited();
                } else if shift {
                    self.move_sel(-1);
                } else {
                    self.move_sel(1);
                }
            }
            VK_RIGHT => {
                if self.echo.is_some() && !shift {
                    self.accept_echo();
                } else if self.editor.at_end() && self.ghost.is_some() && !shift {
                    // accept the next word of the ghost
                    let g = self.ghost.clone().unwrap();
                    let lead = g.len() - g.trim_start().len();
                    let word_end = g[lead..].find(' ').map(|i| i + lead + 1).unwrap_or(g.len());
                    self.editor.insert(&g[..word_end]);
                    self.edited();
                } else {
                    self.editor.right(ctrl, shift);
                    self.caret_on = true;
                    self.render();
                }
            }
            VK_LEFT => {
                if self.echo.is_some() {
                    self.navigated = false;
                    self.set_echo(None);
                }
                self.editor.left(ctrl, shift);
                self.caret_on = true;
                self.render();
            }
            VK_HOME => {
                self.editor.home(shift);
                self.render();
            }
            VK_END => {
                self.editor.end(shift);
                self.render();
            }
            VK_BACK => {
                if self.echo.is_some() {
                    // like macOS: Backspace first removes the echoed completion
                    self.navigated = false;
                    self.set_echo(None);
                    self.render();
                    return true;
                }
                if self.editor.is_empty() && self.filter != Filter::None {
                    self.filter = Filter::None;
                } else {
                    self.editor.backspace(ctrl);
                }
                self.edited();
            }
            VK_DELETE => {
                if shift {
                    // forget a history entry
                    if let Some(r) = self.results.get(self.selected) {
                        if let Some(h) = r.key.strip_prefix("hist:") {
                            self.store.delete_history(h);
                            self.search();
                            return true;
                        }
                        if let Some(id) = r.key.strip_prefix("clip:").and_then(|i| i.parse::<i64>().ok()) {
                            if let Some(f) = self.store.delete_clip(id) {
                                let _ = std::fs::remove_file(f);
                            }
                            self.search();
                            return true;
                        }
                    }
                }
                self.editor.delete(ctrl);
                self.edited();
            }
            k if ctrl && k.0 == 'Y' as u16 => self.toggle_peek(),
            k if ctrl && k.0 == 'K' as u16 => self.toggle_menu(),
            k if ctrl && k.0 == 'P' as u16 => {
                // pin / unpin a clipboard item
                if let Some(id) = self.results.get(self.selected).and_then(|r| r.key.strip_prefix("clip:")).and_then(|i| i.parse::<i64>().ok()) {
                    let pinned = self.store.clip(id).map(|c| c.pinned).unwrap_or(false);
                    self.store.pin_clip(id, !pinned);
                    self.search();
                }
            }
            k if ctrl && k.0 == 'A' as u16 => {
                self.editor.select_all();
                self.render();
            }
            k if ctrl && k.0 == 'C' as u16 => {
                if self.editor.has_selection() {
                    util::set_clipboard_text(&self.editor.selected_text());
                } else if let Some(r) = self.results.get(self.selected) {
                    util::set_clipboard_text(r.copy.as_deref().unwrap_or(&r.title));
                    self.hide();
                }
            }
            k if ctrl && k.0 == 'X' as u16 => {
                if self.editor.has_selection() {
                    util::set_clipboard_text(&self.editor.selected_text());
                    self.editor.backspace(false);
                    self.edited();
                }
            }
            k if ctrl && k.0 == 'V' as u16 => {
                if let Some(t) = util::get_clipboard_text() {
                    self.editor.insert(&t);
                    self.edited();
                }
            }
            k if ctrl && (0x31..=0x34).contains(&k.0) => {
                let f = view::CHIPS[(k.0 - 0x31) as usize].0;
                self.filter = if self.filter == f { Filter::None } else { f };
                self.edited();
            }
            k if ctrl && k.0 == 0xBC => {
                // Ctrl+, : the settings window
                self.hide();
                self.open_settings(None);
            }
            _ => return false,
        }
        true
    }

    fn char_input(&mut self, c: u32) {
        if c < 0x20 || c == 0x7F {
            return;
        }
        if self.swallow_space && c == 0x20 {
            self.swallow_space = false; // that Shift+Space opened Peek
            return;
        }
        self.swallow_space = false;
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
        if ctrl && !alt {
            return; // AltGr = Ctrl+Alt still types
        }
        if let Some(ch) = char::from_u32(c) {
            if self.echo.is_some() {
                // typing continues from what you typed, not from the echoed name
                self.editor.end(false);
            }
            self.editor.insert(&ch.to_string());
            self.edited();
        }
    }

    fn mouse_down(&mut self, x: f32, y: f32, double: bool) {
        let pt = |r: &D2D_RECT_F| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
        if self.in_drag_zone(x, y) {
            if double {
                self.reset_position();
            } else {
                let mut c = POINT::default();
                let ah = self.active_hwnd();
                unsafe {
                    let _ = GetCursorPos(&mut c);
                    SetCapture(ah);
                }
                self.drag = Some(Drag { cursor: c, win: self.win });
                self.hide_from_capture(true);
            }
            return;
        }
        if let Some((_, f)) = self.hit.chips.iter().find(|(r, _)| pt(r)).cloned() {
            self.filter = if self.filter == f { Filter::None } else { f };
            self.edited();
            return;
        }
        if let Some((_, i)) = self.hit.rows.iter().find(|(r, _)| pt(r)).cloned() {
            // one click opens the row, exactly like arrows to it + Enter (decision 149);
            // the second click of a double-click lands while closing and is swallowed
            let _ = double;
            self.selected = i;
            self.navigated = true;
            self.execute(false, false);
            return;
        }
        let ta = view::text_area();
        if pt(&ta) {
            if self.echo.is_some() {
                self.navigated = false;
                self.set_echo(None);
            }
            if let (Some(g), Some(f)) = (&self.gfx, &self.fonts) {
                let text = self.editor.text();
                let u = view::hit_text(&g.dwrite, f, &text, x - ta.left + self.text_scroll);
                self.editor.caret = self.editor.char_index_from_utf16(u);
                self.editor.anchor = self.editor.caret;
                self.caret_on = true;
                self.render();
            }
            return;
        }
        let panel = view::panel_rect(self.panel.v);
        if !pt(&view::bar_rect()) && !(self.panel.v > 4.0 && pt(&panel)) {
            self.hide();
        }
    }

    fn right_click(&mut self, x: f32, y: f32) {
        if let Some((_, i)) = self.hit.rows.iter().find(|(r, _)| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom).cloned() {
            if self.menu.is_some() {
                self.close_menu();
            }
            self.selected = i;
            self.toggle_menu();
        }
    }

    fn mouse_move(&mut self, x: f32, y: f32) {
        if !self.tracking_mouse {
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.active_hwnd(), dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking_mouse = true;
        }
        if self.drag.is_some() {
            let mut c = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut c);
            }
            self.drag_to(c);
            return;
        }
        let b = view::bar_rect();
        let in_bar = x >= b.left - 4.0 && x <= b.right + 4.0 && y >= b.top - 4.0 && y <= b.bottom + 4.0;
        if in_bar != self.mouse_in_bar {
            self.mouse_in_bar = in_bar;
            if self.look.buttons == "hover" {
                self.chips.to(if in_bar { 1.0 } else { 0.0 });
                self.start_anim();
            }
        }
        let mut redraw = false;
        if self.look.light_follows && self.tier != Tier::Lite {
            self.light = Some((x * self.scale, y * self.scale));
            redraw = true;
        }
        let h = self.hit.rows.iter().find(|(r, _)| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom).map(|(_, i)| *i);
        if h != self.hover {
            self.hover = h;
            redraw = true;
        }
        // the mouse only draws the Hover Highlight: it never moves the Selection and never
        // scrolls the List (decision 147)
        if redraw {
            self.render();
        }
    }

    fn mouse_leave(&mut self) {
        self.tracking_mouse = false;
        if self.light.take().is_some() {
            self.render();
        }
        if self.mouse_in_bar || self.hover.is_some() {
            self.mouse_in_bar = false;
            self.hover = None;
            if self.look.buttons == "hover" {
                self.chips.to(0.0);
            }
            self.start_anim();
        }
    }

    fn wheel(&mut self, delta: i16) {
        let max = (view::content_height(&self.lines, &self.results) - self.view_height()).max(0.0);
        let t = (self.scroll.target - delta as f32 / 120.0 * view::m().row_h * 1.5).clamp(0.0, max);
        self.scroll.to(t);
        self.start_anim();
    }

    fn tray_menu(&mut self) {
        unsafe {
            let Ok(m) = CreatePopupMenu() else { return };
            let auto = install::autostart_enabled();
            let _ = AppendMenuW(m, MF_STRING, 1, w!("Open Glare\tAlt+Space"));
            let _ = AppendMenuW(m, MF_STRING, 2, w!("Settings…\tCtrl+,"));
            let _ = AppendMenuW(m, MF_STRING, 16, w!("Settings file"));
            let _ = AppendMenuW(m, MF_STRING, 3, w!("Reload settings"));
            let _ = AppendMenuW(m, MF_STRING, 4, w!("Re-import Windows history"));
            let _ = AppendMenuW(m, MF_STRING | if auto { MF_CHECKED } else { MF_UNCHECKED }, 5, w!("Start with Windows"));
            let _ = AppendMenuW(m, MF_STRING, 6, w!("Clear clipboard history"));
            if let Some(u) = &self.update {
                let _ = AppendMenuW(m, MF_STRING, 7, &HSTRING::from(format!("Install update: {}", u.name)));
            } else {
                let _ = AppendMenuW(m, MF_STRING, 8, &HSTRING::from(format!("Check for updates (you have {})", update::version())));
            }
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
            let st = guard::state();
            let gfx_label = if self.gfx.is_none() && self.fallback_hwnd.is_some() {
                "Emergency fallback (GDI)"
            } else {
                st.level.label()
            };
            let _ = AppendMenuW(m, MF_STRING | MF_GRAYED, 10, &HSTRING::from(format!("Graphics: {gfx_label}")));
            if st.level != Level::Full || self.fallback_hwnd.is_some() {
                let _ = AppendMenuW(m, MF_STRING, 11, w!("Try full glass again"));
            }
            let _ = AppendMenuW(m, MF_STRING, 12, w!("Open log file"));
            let reports = crash::count();
            if reports > 0 {
                let _ = AppendMenuW(m, MF_STRING, 13, w!("Open last crash report"));
                let _ = AppendMenuW(m, MF_STRING, 14, w!("Copy last crash report"));
                let _ = AppendMenuW(m, MF_STRING, 15, &HSTRING::from(format!("Crash reports folder ({reports})")));
            }
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(m, MF_STRING, 9, w!("Quit Glare"));
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, None, self.hwnd, None);
            let _ = DestroyMenu(m);
            match cmd.0 {
                1 => self.show(),
                2 => self.open_settings(None),
                16 => {
                    util::shell_open(&Config::path().to_string_lossy(), None, None);
                }
                3 => {
                    self.cfg = Config::load();
                    self.clear_safe_show();
                    crate::switches::set(self.cfg.switches.clone());
                    *live::SEARCH_URL.write() = self.cfg.web_search_url.clone();
                    *self.quick_keys.write() = self.cfg.quick_keys.clone();
                    let l = self.cfg.looks().clone();
                    self.apply_looks(l);
                    self.register_hotkey();
                    self.refresh_hot_cache();
                    if !self.hotkey_ok {
                        system::notify(self.hwnd, "Glare", &self.hotkey_message());
                    }
                }
                11 => {
                    guard::reset();
                    self.apply_level();
                    system::notify(self.hwnd, "Glare", "Full glass is back on. If Glare crashes again it steps down by itself.");
                }
                12 => {
                    util::shell_open(&config::data_dir().join("glare.log").to_string_lossy(), None, None);
                }
                13 => {
                    if let Some(p) = crash::latest() {
                        util::shell_open(&p.to_string_lossy(), None, None);
                    }
                }
                14 => {
                    let text = crash::latest().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
                    if !text.is_empty() && util::set_clipboard_text(&text) {
                        system::notify(self.hwnd, "Glare", "Crash report copied: paste it wherever you want to look into it.");
                    }
                }
                15 => {
                    util::shell_open(&crash::dir().to_string_lossy(), None, None);
                }
                4 => {
                    let n = if crate::switches::with(|s| s.import_userassist) { import::import_userassist(&self.store, &self.apps.apps()) } else { 0 };
                    let h = if crate::switches::with(|s| s.import_typed) { import::import_typed_history(&self.store) } else { 0 };
                    util::message_box(&format!("Imported launch history for {n} apps and {h} new searches."), "Glare");
                }
                5 => {
                    install::set_autostart(!auto);
                    if self.settings.is_some() {
                        self.settings_render();
                    }
                }
                6 => {
                    for f in self.store.prune_clips(-1, 0) {
                        let _ = std::fs::remove_file(f);
                    }
                }
                7 => self.install_update(true),
                8 => spawn_update_check(self.hwnd, true),
                9 => PostQuitMessage(0),
                _ => {}
            }
        }
    }
}

/// True when the top result is a genuine local match/answer rather than a low-priority
/// "Search the web" or implicit "Look with LLM" fallback row.
fn has_strong_match(results: &[SearchResult]) -> bool {
    let Some(top) = results.first() else { return false };
    if top.key.starts_with("web:") || (top.key == "ai:ask" && top.score < 0.5) {
        return false;
    }
    top.final_score >= 0.45 || top.category == Category::Answer || top.category == Category::TopHit
}

fn spawn_update_check(hwnd: HWND, manual: bool) {
    let hv = hwnd.0 as isize;
    std::thread::spawn(move || {
        qos::background();
        let u = update::check();
        *UPDATE_FOUND.lock() = u;
        unsafe {
            let _ = PostMessageW(Some(HWND(hv as _)), WM_APP_UPDATE, WPARAM(manual as usize), LPARAM(0));
        }
    });
}

fn parse_hotkey(s: &str) -> (HOT_KEY_MODIFIERS, u32) {
    let mut mods = HOT_KEY_MODIFIERS(0);
    let mut vk = VK_SPACE.0 as u32;
    for part in s.split('+').map(|p| p.trim().to_lowercase()) {
        match part.as_str() {
            "alt" => mods |= MOD_ALT,
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "win" | "windows" => mods |= MOD_WIN,
            "space" => vk = VK_SPACE.0 as u32,
            k if k.len() == 1 => vk = k.to_uppercase().chars().next().unwrap() as u32,
            k if k.starts_with('f') && k[1..].parse::<u32>().is_ok() => vk = 0x70 + k[1..].parse::<u32>().unwrap() - 1,
            _ => {}
        }
    }
    (mods, vk)
}

fn ago(ts: i64) -> String {
    if ts <= 0 {
        return "never".into();
    }
    let d = crate::search::store::now() - ts;
    match d {
        d if d < 60 => "just now".into(),
        d if d < 3600 => format!("{} min ago", d / 60),
        d if d < 86400 => format!("{} h ago", d / 3600),
        d if d < 86400 * 30 => format!("{} days ago", d / 86400),
        d => format!("{} months ago", d / (86400 * 30)),
    }
}

fn human_size(b: u64) -> String {
    let f = b as f64;
    match b {
        b if b < 1024 => format!("{b} B"),
        b if b < 1 << 20 => format!("{:.0} KB", f / 1024.0),
        b if b < 1 << 30 => format!("{:.1} MB", f / 1048576.0),
        _ => format!("{:.2} GB", f / 1073741824.0),
    }
}

fn is_text_file(p: &str) -> bool {
    let ext = std::path::Path::new(p).extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    matches!(
        ext.as_str(),
        "txt" | "md" | "log" | "json" | "xml" | "csv" | "ini" | "toml" | "yaml" | "yml" | "rs" | "cs" | "py" | "js" | "ts" | "kt" | "java"
            | "c" | "cpp" | "h" | "ps1" | "bat" | "cmd" | "html" | "css" | "sql" | "sh" | "gradle" | "properties" | "cfg" | "conf"
    )
}

// ------------------------------------------------------------------ tray

fn tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_APP_TRAY,
        ..Default::default()
    };
    // exact frame for the taskbar's scale (decision 158), not the stretched 32 px one
    nid.hIcon = appicon::icon(appicon::tray_px());
    let tip: Vec<u16> = "Glare — Alt+Space".encode_utf16().collect();
    nid.szTip[..tip.len()].copy_from_slice(&tip);
    nid
}

fn add_tray_icon(hwnd: HWND) {
    TRAY_PX.store(appicon::tray_px(), Ordering::Relaxed);
    taskbar_created_msg();
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &tray_data(hwnd));
    }
}

/// Tray icon size last handed to the shell; `refresh_tray_icon` only talks to it when this changes.
static TRAY_PX: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
/// "TaskbarCreated": Explorer restarted (or rebuilt the taskbar after a scaling change) — add the
/// tray icon again, at the new size.
static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn taskbar_created_msg() -> u32 {
    let m = TASKBAR_CREATED.load(Ordering::Relaxed);
    if m != 0 {
        return m;
    }
    let m = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    TASKBAR_CREATED.store(m, Ordering::Relaxed);
    m
}

/// Scaling or the taskbar's monitor changed: give the tray the icon frame for the new size.
fn refresh_tray_icon(hwnd: HWND) {
    let px = appicon::tray_px();
    if TRAY_PX.swap(px, Ordering::Relaxed) == px {
        return;
    }
    let mut nid = tray_data(hwnd);
    nid.uFlags = NIF_ICON;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn remove_tray_icon(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &tray_data(hwnd));
    }
}

// ------------------------------------------------------------------ window procedure

/// Every window message runs guarded: a bug in one handler gets a crash report and Glare keeps
/// running, instead of the panic ending the whole process.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    crate::catch::guarded("window", || unsafe { handle_message(hwnd, msg, wp, lp) }).unwrap_or(LRESULT(0))
}

unsafe fn handle_message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(a) = app() else { return DefWindowProcW(hwnd, msg, wp, lp) };
    let scale = a.scale;
    let xy = |lp: LPARAM| -> (f32, f32) {
        let x = (lp.0 & 0xFFFF) as i16 as f32;
        let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
        (x / scale, y / scale)
    };
    if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::Relaxed) {
        add_tray_icon(hwnd);
        return LRESULT(0);
    }
    match msg {
        WM_HOTKEY => {
            if a.visible && a.closing.is_none() {
                a.hide();
            } else {
                a.show();
            }
            LRESULT(0)
        }
        WM_APP_SHOW => {
            // wParam 1: a second --background launch. Right after our own start that's a second
            // startup entry (ignore); later it's the Start menu shortcut: open.
            if wp.0 != 1 || a.started.elapsed() > Duration::from_secs(60) {
                a.show();
            }
            LRESULT(0)
        }
        WM_APP_RESULTS => {
            a.on_results();
            LRESULT(0)
        }
        WM_APP_TICK => {
            TICK_QUEUED.store(false, Ordering::Release);
            if settings_win::SETTINGS_FRAME.swap(false, Ordering::AcqRel) {
                a.apply_settings_frame();
            }
            if a.anim_running {
                a.tick_anim();
            }
            LRESULT(0)
        }
        WM_APP_ICON => {
            a.on_icons();
            LRESULT(0)
        }
        WM_APP_PEEK => {
            a.on_peek();
            LRESULT(0)
        }
        WM_APP_HOTCACHE => {
            a.on_hot_preload();
            LRESULT(0)
        }
        WM_CLIPBOARDUPDATE => {
            clipboard::capture_async(&a.store);
            LRESULT(0)
        }
        command::WM_APP_OUTPUT => {
            a.on_output();
            LRESULT(0)
        }
        WM_APP_UPDATE => {
            let found = UPDATE_FOUND.lock().take();
            match found {
                Some(u) => a.on_update_found(u, wp.0 == 1),
                None if wp.0 == 1 => system::notify(hwnd, "Glare", &format!("You're on the newest version ({}).", update::version())),
                None => {}
            }
            LRESULT(0)
        }
        guard::WM_APP_REPORT => {
            if let Some((path, area)) = guard::take_pending_report() {
                a.notify_open(&format!("Something in Glare failed: {area}"), "Glare caught it and kept running. Click to open the report.", path);
            }
            LRESULT(0)
        }
        WM_APP_QUIT => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_COPYDATA => match link::on_copydata(&a.cfg, lp) {
            Some(r) => r,
            None => DefWindowProcW(hwnd, msg, wp, lp),
        },
        quiet::WM_APP_GFX => {
            a.on_gfx_built();
            LRESULT(0)
        }
        quiet::WM_APP_WARMED => {
            a.on_warmed();
            LRESULT(0)
        }
        WM_APP_RELOAD => {
            tools::set_known_exes(a.apps.apps().iter().filter_map(|x| x.exe.clone()).collect());
            if a.visible {
                a.search();
            }
            LRESULT(0)
        }
        WM_APP_TRAY => {
            match (lp.0 & 0xFFFF) as u32 {
                WM_LBUTTONUP => a.show(),
                NIN_BALLOONUSERCLICK => match std::mem::replace(&mut a.balloon, Balloon::None) {
                    Balloon::Update if a.update.is_some() => a.install_update(true),
                    Balloon::Open(p) => {
                        util::shell_open(&p.to_string_lossy(), None, None);
                    }
                    _ => {}
                },
                WM_RBUTTONUP | WM_CONTEXTMENU => a.tray_menu(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match wp.0 {
                // with vblank pacing this timer is only a safety net
                T_ANIM if VSYNC.get().is_none() || a.last_tick.elapsed() > Duration::from_millis(40) => a.tick_anim(),
                T_SNIP => {
                    a.check_snipping();
                }
                T_PANE => {
                    let _ = KillTimer(Some(hwnd), T_PANE);
                    a.update_pane();
                }
                T_FOCUS => a.check_focus(),
                T_ENTER => a.on_enter_timeout(),
                T_CARET => {
                    a.caret_on = !a.caret_on;
                    a.render();
                }
                T_TRIM => {
                    let _ = KillTimer(Some(hwnd), T_TRIM);
                    a.trim();
                }
                T_REMIND => a.check_reminders(),
                T_AI => ai::stop_if_idle(&a.cfg),
                T_HOTKEY => a.retry_hotkey(),
                T_SHOWTEST => a.showtest_step(),
                T_UPDATE => {
                    let hours = crate::switches::with(|s| s.update_hours.max(1));
                    let _ = SetTimer(Some(hwnd), T_UPDATE, hours * 3600 * 1000, None);
                    spawn_update_check(hwnd, false);
                }
                updating::T_AUTOUPDATE => a.auto_update_tick(),
                quiet::T_GFXWAIT => {
                    let _ = KillTimer(Some(hwnd), quiet::T_GFXWAIT);
                    if std::mem::take(&mut a.show_when_ready) {
                        a.show(); // still no glass: open plain now (decision 150)
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_PAINT => {
            if a.fallback_hwnd == Some(hwnd) {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(hwnd, &mut ps);
                let _ = EndPaint(hwnd, &ps);
                a.render();
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        WM_ACTIVATE => {
            if hwnd == a.active_hwnd() && (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                // Grace window: ignore spurious early deactivation right after show()
                if a.opened_at.elapsed() >= Duration::from_millis(200) {
                    if a.screenshot_starting() {
                        // a screenshot tool took focus: stay in the shot (decision 161)
                        a.start_snipping();
                    } else {
                        a.hide();
                    }
                }
            } else if hwnd == a.active_hwnd() && a.snipping.is_some() {
                a.end_snipping(); // back to the bar after the snip: normal rules again
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_CHAR | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MOUSEWHEEL if a.closing.is_some() => LRESULT(0),
        WM_KEYDOWN => {
            if snip::is_snip_key(wp.0 as u16) {
                a.snip_keys = Some(Instant::now());
            }
            // bit 30: the key was already down (auto-repeat while held)
            a.key_repeat = (lp.0 >> 30) & 1 == 1;
            // Committed Enter: drain any WM_CHAR messages still queued ahead of/alongside Enter
            // so rapid typing never drops the last character(s) before executing.
            if wp.0 as u16 == VK_RETURN.0 {
                let mut ch_msg = MSG::default();
                while PeekMessageW(&mut ch_msg, Some(hwnd), WM_CHAR, WM_CHAR, PM_REMOVE).as_bool() {
                    a.char_input(ch_msg.wParam.0 as u32);
                }
            }
            if a.key_down(wp.0 as u16) {
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        WM_KEYUP => {
            // PrtSc often arrives only as a key-up (the shell takes the key-down as its hotkey)
            if wp.0 as u16 == VK_SNAPSHOT.0 {
                a.snip_keys = Some(Instant::now());
            }
            if a.key_repeat {
                a.key_repeat = false;
                let r = a.scroll_response(false);
                a.scroll.retune(r, 1.0);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_SYSKEYUP if wp.0 as u16 == VK_SNAPSHOT.0 => {
            a.snip_keys = Some(Instant::now()); // Alt+PrtSc
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_SYSKEYDOWN => {
            if wp.0 as u16 == VK_SNAPSHOT.0 {
                a.snip_keys = Some(Instant::now());
            }
            if wp.0 as u16 == VK_F4.0 {
                a.hide();
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_SYSCHAR => LRESULT(0), // no beep on Alt+Space while focused
        WM_CHAR => {
            a.char_input(wp.0 as u32);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy(lp);
            a.mouse_down(x, y, false);
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let (x, y) = xy(lp);
            a.mouse_down(x, y, true);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy(lp);
            a.mouse_move(x, y);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            a.end_drag();
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if a.drag.is_some() {
                a.end_drag();
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN if a.closing.is_none() => {
            let (x, y) = xy(lp);
            a.right_click(x, y);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            a.wheel(((wp.0 >> 16) & 0xFFFF) as i16);
            LRESULT(0)
        }
        WM_MOUSELEAVE_ => {
            a.mouse_leave();
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let (x, y) = ((pt.x - a.win.left) as f32 / scale, (pt.y - a.win.top) as f32 / scale);
            let ta = view::text_area();
            let over_chip = a.hit.chips.iter().any(|(r, _)| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom);
            let cur = if a.drag.is_some() || (a.look.grab_cursor && a.in_drag_zone(x, y)) {
                IDC_SIZEALL
            } else if !over_chip && x >= ta.left && x <= ta.right && y >= ta.top && y <= ta.bottom {
                IDC_IBEAM
            } else {
                IDC_ARROW
            };
            SetCursor(LoadCursorW(None, cur).ok());
            LRESULT(1)
        }
        WM_CLOSE => {
            a.hide();
            LRESULT(0)
        }
        WM_DPICHANGED => {
            refresh_tray_icon(hwnd);
            let dpi = (wp.0 & 0xFFFF) as u32;
            if dpi >= 48 {
                a.scale = dpi as f32 / 96.0;
                if a.visible {
                    a.resize_visible();
                    a.render();
                }
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            refresh_tray_icon(hwnd);
            a.motion = super::anim::system_animations_on();
            let (dark, accent) = system_theme();
            if dark != a.windows_dark || accent != a.win_accent {
                a.windows_dark = dark;
                a.win_accent = accent;
                a.theme = Theme::for_looks(&a.look, dark, accent);
                if a.visible {
                    a.render();
                }
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_DISPLAYCHANGE => {
            // monitors or GPU changed: rebuild the graphics on the next open
            VSYNC_EPOCH.fetch_add(1, Ordering::Relaxed);
            refresh_tray_icon(hwnd);
            if let Some(sw) = &mut a.settings {
                sw.stop_live(); // restarts on the next frame request with the new monitor layout
            }
            if !a.visible {
                a.gfx = None;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_QUERYENDSESSION => {
            guard::clean_exit();
            LRESULT(1)
        }
        WM_ENDSESSION => {
            guard::clean_exit();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[allow(dead_code)]
fn _keep(_: &Mutex<()>) {}
