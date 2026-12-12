//! The settings window (Version D1, decisions 60, 78–90): a native glass window drawn by Glare's
//! own renderer. Left sidebar (Looks, Behaviour, Integrations, About) with a search box on top;
//! every setting comes from `crate::prefs`. Changes apply **live** — the real bar sits in the
//! top-left corner as a preview with sample rows while the Looks page is open — and each one can
//! be undone (Ctrl+Z / Ctrl+Y). Nothing exists while it's closed: the window, its graphics and
//! its fonts are made on open and dropped on close.
//!
//! A child module of `ui::app`, so it works directly on `App` (the config, the bar).

use super::*;
use crate::looks::{Hsv, Profile};
use crate::prefs::{self, ColorWhich, Item, Kind, Page};
use std::sync::atomic::AtomicIsize;
use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;

const CLASS_S: PCWSTR = w!("GlareSettings");
const W: f32 = 900.0;
const H: f32 = 660.0;
/// transparent room around the glass for its shadow
const INSET: f32 = 14.0;
const SIDEBAR: f32 = 214.0;
const HEADER: f32 = 58.0;
const T_SAVE: usize = 1;
const T_BLINK: usize = 2;
/// while snipping: is the screenshot still going (decision 162)
const T_SNIPS: usize = 3;
/// copy + blur once the next vblank comes (the bar's `glare-vsync` thread posts it, decision 162)
pub(super) static SETTINGS_FRAME: AtomicBool = AtomicBool::new(false);
/// the snip-only rule gives a screenshot tool this long to come up after the keys
const SNIP_GRACE: Duration = Duration::from_secs(2);
const MAX_UNDO: usize = 200;

static HWND_S: AtomicIsize = AtomicIsize::new(0);

/// The settings window's handle while it's open (the preview uses its monitor).
pub fn hwnd() -> Option<HWND> {
    let h = HWND_S.load(Ordering::Relaxed);
    (h != 0).then_some(HWND(h as _))
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Focus {
    None,
    Search,
    Text(&'static str),
    FontFilter,
    Rename,
    /// editing a Quick Key ("key = url"): Some(row) or the "add" field
    QuickKey(Option<usize>),
}

#[derive(Clone, PartialEq, Debug)]
enum Hit {
    Page(Page),
    Close,
    Search,
    Undo,
    Redo,
    /// item, track left, track right
    Slider(&'static str, f32, f32),
    Toggle(&'static str),
    Pill(&'static str, &'static str),
    Reset(&'static str),
    Text(&'static str),
    Hotkey(u8),
    ColorFollow(ColorWhich),
    ColorSlider(ColorWhich, u8, f32, f32),
    Swatch(ColorWhich, usize),
    FontToggle,
    FontFilter,
    FontPick(String),
    Profile(usize),
    ProfileNew,
    ProfileDup,
    ProfileRename,
    ProfileDelete,
    RenameBox,
    Preset(usize),
    /// 0 light, 1 dark, 2 battery, 3 this monitor; None = no rule
    Rule(u8, Option<String>),
    Button(&'static str),
    Source(&'static str),
    Browser(&'static str),
    Guard(&'static str),
    Danger(&'static str),
    SystemToggle(&'static str),
    QuickEdit(Option<usize>),
    QuickDel(String),
}

/// Extra text formats for the window (the bar's `Fonts` covers icons and body text).
struct SFonts {
    title: IDWriteTextFormat,
    section: IDWriteTextFormat,
    label: IDWriteTextFormat,
    help: IDWriteTextFormat,
    value: IDWriteTextFormat,
    pill: IDWriteTextFormat,
    glyph: IDWriteTextFormat,
    glyph_small: IDWriteTextFormat,
}

impl SFonts {
    fn new(dw: &IDWriteFactory) -> SFonts {
        let ui = if view::font_exists(dw, "Segoe UI Variable Text") { "Segoe UI Variable Text" } else { "Segoe UI" };
        let display = if view::font_exists(dw, "Segoe UI Variable Display") { "Segoe UI Variable Display" } else { "Segoe UI" };
        let icons = if view::font_exists(dw, "Segoe Fluent Icons") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" };
        let f = |fam: &str, size: f32, w: DWRITE_FONT_WEIGHT, ell: bool, wrap: bool| view::fmt(dw, fam, size, w, ell, wrap);
        let s = SFonts {
            title: f(display, 22.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, true, false),
            section: f(ui, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, true, false),
            label: f(ui, 14.0, DWRITE_FONT_WEIGHT_NORMAL, true, false),
            help: f(ui, 11.5, DWRITE_FONT_WEIGHT_NORMAL, false, true),
            value: f(ui, 12.5, DWRITE_FONT_WEIGHT_NORMAL, true, false),
            pill: f(ui, 12.5, DWRITE_FONT_WEIGHT_NORMAL, true, false),
            glyph: f(icons, 16.0, DWRITE_FONT_WEIGHT_NORMAL, false, false),
            glyph_small: f(icons, 12.0, DWRITE_FONT_WEIGHT_NORMAL, false, false),
        };
        unsafe {
            for x in [&s.label, &s.value, &s.pill, &s.glyph, &s.glyph_small, &s.section] {
                let _ = x.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            }
            let _ = s.value.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
            for x in [&s.pill, &s.glyph, &s.glyph_small] {
                let _ = x.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            }
        }
        s
    }
}

pub struct SettingsWin {
    pub hwnd: HWND,
    gfx: Option<Gfx>,
    fonts: Option<(Fonts, SFonts)>,
    scale: f32,
    page: Page,
    scroll: f32,
    content_h: f32,
    search: Editor,
    focus: Focus,
    text: Editor,
    caret_on: bool,
    hits: Vec<(D2D_RECT_F, Hit)>,
    hot: Option<Hit>,
    dragging: Option<Hit>,
    /// the last slider you touched: ←/→ move it
    kbd: Option<&'static str>,
    undo: Vec<Config>,
    redo: Vec<Config>,
    jump: Option<&'static str>,
    flash: Option<(&'static str, Instant)>,
    font_list: Vec<String>,
    font_open: bool,
    font_filter: Editor,
    capture_hotkey: Option<u8>,
    /// a protective switch or a Forget button waiting for its second click
    confirm: Option<&'static str>,
    snap: capture::Snap,
    mouse: (f32, f32),
    /// live glass (decision 162): the monitor under the window, while it is not minimised
    live: Option<Live>,
    /// a screenshot key was pressed with the window focused: glass frozen, window in captures
    snip: Option<Instant>,
    minimized: bool,
    /// the logo on the About page, drawn as a vector by Direct2D (decision 159); made on first use
    logo: Option<ID2D1SvgDocument>,
}

/// The master logo (also what `tools/icongen` turns into glare.ico).
const LOGO_SVG: &str = include_str!("../../assets/glare.svg");
/// Logo size on the About page, in DIPs.
const LOGO_DIP: f32 = 64.0;

/// Parse the logo for Direct2D's SVG renderer (Windows 10 1703+; None elsewhere: no logo).
fn make_logo(ctx: &ID2D1DeviceContext) -> Option<ID2D1SvgDocument> {
    unsafe {
        let ctx5: ID2D1DeviceContext5 = ctx.cast().ok()?;
        let stream = windows::Win32::UI::Shell::SHCreateMemStream(Some(LOGO_SVG.as_bytes()))?;
        ctx5.CreateSvgDocument(&stream, windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F { width: LOGO_DIP, height: LOGO_DIP }).ok()
    }
}

fn inside(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: l, top: t, right: r, bottom: b }
}

fn hsv_color(h: Hsv, a: f32) -> D2D1_COLOR_F {
    let (r, g, b) = h.rgb();
    view::rgba(r, g, b, a)
}

fn fade(mut c: D2D1_COLOR_F, a: f32) -> D2D1_COLOR_F {
    c.a *= a;
    c
}

/// A horizontal gradient strip (colour sliders).
fn gradient(p: &Painter, r: D2D_RECT_F, radius: f32, stops: &[(f32, D2D1_COLOR_F)]) {
    unsafe {
        let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(pos, c)| D2D1_GRADIENT_STOP { position: *pos, color: *c }).collect();
        let rt: &ID2D1RenderTarget = &p.ctx;
        let Ok(coll) = rt.CreateGradientStopCollection(&st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return };
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: windows_numerics::Vector2 { X: r.left, Y: r.top }, endPoint: windows_numerics::Vector2 { X: r.right, Y: r.top } };
        let Ok(b) = p.ctx.CreateLinearGradientBrush(&props, None, &coll) else { return };
        p.ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &b);
    }
}

fn circle(p: &Painter, x: f32, y: f32, r: f32, c: D2D1_COLOR_F) {
    unsafe {
        p.ctx.FillEllipse(&D2D1_ELLIPSE { point: windows_numerics::Vector2 { X: x, Y: y }, radiusX: r, radiusY: r }, p.color(c));
    }
}

fn outline(p: &Painter, r: D2D_RECT_F, radius: f32, c: D2D1_COLOR_F, w: f32) {
    unsafe {
        p.ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, p.color(c), w, None);
    }
}

/// The Win32 name of a key for a hotkey string ("Alt+Space", "Ctrl+Shift+K", "Win+F2").
fn key_name(vk: u16) -> Option<String> {
    match vk {
        0x20 => Some("Space".into()),
        0x30..=0x39 | 0x41..=0x5A => Some((vk as u8 as char).to_string()),
        0x70..=0x87 => Some(format!("F{}", vk - 0x6F)),
        _ => None,
    }
}

impl App {
    // ------------------------------------------------------------------ open / close

    /// Open the settings window (or bring it forward), optionally at one setting.
    pub(super) fn open_settings(&mut self, item: Option<&str>) {
        let item = item.and_then(prefs::item);
        if let Some(sw) = &mut self.settings {
            if let Some(i) = item {
                sw.page = i.page;
                sw.jump = Some(i.id);
                sw.search.set("");
            }
            let h = sw.hwnd;
            unsafe {
                let _ = ShowWindow(h, SW_RESTORE);
                let _ = SetForegroundWindow(h);
            }
            self.settings_render();
            self.sync_preview();
            return;
        }
        if self.visible {
            self.finish_hide();
        }
        let hwnd = create_settings_window();
        if hwnd.is_invalid() {
            return;
        }
        HWND_S.store(hwnd.0 as isize, Ordering::Relaxed);
        let (scale, x, y) = unsafe {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let (mut dx, mut dy) = (96u32, 96u32);
            let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            let s = dx as f32 / 96.0;
            let w = (W * s) as i32;
            let h = (H * s) as i32;
            let work = mi.rcWork;
            // centred-right, never over the preview in the top-left (decision 85)
            let preview_right = work.left + ((16.0 + self.cfg.looks().metrics().width + 24.0) * s) as i32;
            let x = (work.left + (work.right - work.left - w) / 2 + ((work.right - work.left) as f32 * 0.12) as i32).max(preview_right).min(work.right - w).max(work.left);
            let y = (work.top + (work.bottom - work.top - h) / 2).max(work.top);
            (s, x, y)
        };
        let (w, h) = ((W * scale) as i32, (H * scale) as i32);
        let mut sw = Box::new(SettingsWin {
            hwnd,
            gfx: None,
            fonts: None,
            scale,
            page: item.map(|i| i.page).unwrap_or(Page::Looks),
            scroll: 0.0,
            content_h: 0.0,
            search: Editor::default(),
            focus: Focus::None,
            text: Editor::default(),
            caret_on: true,
            hits: Vec::new(),
            hot: None,
            dragging: None,
            kbd: None,
            undo: Vec::new(),
            redo: Vec::new(),
            jump: item.map(|i| i.id),
            flash: None,
            font_list: Vec::new(),
            font_open: false,
            font_filter: Editor::default(),
            capture_hotkey: None,
            confirm: None,
            snap: capture::Snap::new(),
            mouse: (-1.0, -1.0),
            live: None,
            snip: None,
            minimized: false,
            logo: None,
        });
        unsafe {
            let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            let rgn = CreateRoundRectRgn(((INSET - 4.0) * scale) as i32, ((INSET - 4.0) * scale) as i32, w - ((INSET - 4.0) * scale) as i32, h - ((INSET - 4.0) * scale) as i32, (44.0 * scale) as i32, (44.0 * scale) as i32);
            SetWindowRgn(hwnd, Some(rgn), false);
        }
        let made = Gfx::new(hwnd, w as u32, h as u32, scale, self.level.software()).or_else(|_| Gfx::new(hwnd, w as u32, h as u32, scale, true));
        match made {
            Ok(g) => {
                let fonts = Fonts::with_metrics(&g.dwrite, "", looks::Metrics::default());
                let sf = SFonts::new(&g.dwrite);
                sw.font_list = view::font_families(&g.dwrite);
                sw.fonts = Some((fonts, sf));
                sw.gfx = Some(g);
            }
            Err(e) => log(&format!("settings window graphics failed: {e:?}")),
        }
        sw.grab_backdrop();
        self.settings = Some(sw);
        self.settings_render();
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            SetTimer(Some(hwnd), T_BLINK, 530, None);
        }
        self.sync_preview();
        self.settings_sync_live();
    }

    // ------------------------------------------------------------------ live glass (decision 162)

    /// May the settings window's glass be live right now? Same rule as the bar's old live glass:
    /// not on Lite / Snapshot / Software graphics levels (low-end PCs), not on a software device,
    /// not after capture failed once; plus: not while minimised or snipping.
    fn settings_live_allowed(&self) -> bool {
        let Some(sw) = &self.settings else { return false };
        let hw = sw.gfx.as_ref().map(|g| !g.software).unwrap_or(false);
        hw && !sw.minimized && sw.snip.is_none() && self.tier != Tier::Lite && self.level.allows_live() && !self.live_failed
    }

    /// Start or stop the live glass to match `settings_live_allowed`.
    pub(super) fn settings_sync_live(&mut self) {
        let allowed = self.settings_live_allowed();
        let Some(sw) = &mut self.settings else { return };
        if !allowed {
            sw.stop_live();
            return;
        }
        if sw.live.is_some() {
            return;
        }
        let Some(g) = &sw.gfx else { return };
        let (mon, origin) = unsafe {
            let mon = MonitorFromWindow(sw.hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            (mon, (mi.rcMonitor.left, mi.rcMonitor.top))
        };
        let _live = guard::enter(Stage::LiveStart);
        match Live::start(&g.dxgi_device, mon, origin, sw.hwnd) {
            Ok(l) => sw.live = Some(l),
            Err(e) => {
                self.live_failed = true;
                log(&format!("live capture unavailable, the settings window uses a snapshot: {e:?}"));
            }
        }
    }

    /// WM_APP_FRAME on the settings window: only note it; the next vblank applies it, so a busy
    /// screen costs at most one copy + blur + redraw per refresh (30 a second at most: capture's
    /// own limit), and none when the change isn't behind the window.
    fn settings_frame_arrived(&mut self) {
        let Some(sw) = &self.settings else { return };
        if sw.live.is_none() {
            return;
        }
        SETTINGS_FRAME.store(true, Ordering::Release);
        if !self.anim_running {
            // the vsync thread waits on the monitor under this point
            let mut r = RECT::default();
            unsafe {
                let _ = GetWindowRect(sw.hwnd, &mut r);
            }
            let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            VSYNC_AT.store(((x as i64) << 32) | (y as u32 as i64), Ordering::Relaxed);
        }
        if let Some(t) = VSYNC.get() {
            t.unpark();
        } else {
            // no vsync thread on this PC: apply now (capture already limits it to 30 a second)
            SETTINGS_FRAME.store(false, Ordering::Release);
            self.apply_settings_frame();
        }
    }

    /// A vblank after a frame arrived: copy the part of the monitor behind the window, blur, draw.
    /// Skipped (frames still drained) while another window covers this one completely.
    pub(super) fn apply_settings_frame(&mut self) {
        let Some(sw) = &self.settings else { return };
        let (Some(live), Some(g)) = (&sw.live, &sw.gfx) else { return };
        let _stage = guard::enter(Stage::LiveFrame);
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(sw.hwnd, &mut r);
        }
        let (ox, oy) = live.origin;
        let behind = RECT { left: r.left - ox, top: r.top - oy, right: r.right - ox, bottom: r.bottom - oy };
        let Some(tex) = live.latest(&behind) else { return };
        if covered(sw.hwnd, &r) {
            return; // nobody can see the glass: no copy, no blur, no redraw
        }
        g.copy_backdrop_from(&tex, behind.left.max(0) as u32, behind.top.max(0) as u32, (-behind.left).max(0) as u32, (-behind.top).max(0) as u32);
        g.blur_backdrop(30.0 / 14.0);
        self.settings_render();
    }

    // ------------------------------------------------------------------ snipping (decision 162)

    /// A screenshot key with the window focused: freeze the glass and show the window to
    /// captures, until the snip is over (`T_SNIPS`).
    fn settings_snip_begin(&mut self) {
        let Some(sw) = &mut self.settings else { return };
        if sw.snip.is_none() {
            sw.stop_live(); // the glass keeps its last frame
            capture::set_excluded(sw.hwnd, false, false);
            log("screenshot keys in the settings window: shown to captures for this snip");
        }
        sw.snip = Some(Instant::now());
        unsafe {
            SetTimer(Some(sw.hwnd), T_SNIPS, 250, None);
        }
    }

    /// `T_SNIPS`: a screenshot tool in front, or the keys still held → keep going. Back in this
    /// window with the keys up after the grace time, or somewhere else after it → over.
    fn settings_snip_check(&mut self) {
        let Some(sw) = &self.settings else { return };
        let Some(since) = sw.snip else { return };
        let held = snip_keys_held();
        if snip::tool_in_front() || held || since.elapsed() < Duration::from_millis(400) {
            return;
        }
        let fg = unsafe { GetForegroundWindow() };
        if fg != sw.hwnd && since.elapsed() < SNIP_GRACE {
            return; // the tool may still be on its way
        }
        self.settings_snip_end();
    }

    fn settings_snip_end(&mut self) {
        let Some(sw) = &mut self.settings else { return };
        if sw.snip.take().is_none() {
            return;
        }
        unsafe {
            let _ = KillTimer(Some(sw.hwnd), T_SNIPS);
        }
        capture::set_excluded(sw.hwnd, true, false);
        self.settings_sync_live();
    }

    pub(super) fn close_settings(&mut self) {
        let Some(sw) = self.settings.take() else { return };
        HWND_S.store(0, Ordering::Relaxed);
        self.cfg.save();
        self.end_preview();
        unsafe {
            let _ = DestroyWindow(sw.hwnd);
        }
        drop(sw); // graphics, fonts, snapshot buffer: all gone
        // back to the look the rules pick for the next open
        let l = self.cfg.looks().clone();
        self.apply_looks(l);
    }

    /// The preview is the real bar in the top-left with sample rows (decision 90). It shows while
    /// the Looks page (or a search) is on screen.
    fn sync_preview(&mut self) {
        let want = self.settings.as_ref().map(|s| s.page.previews() || !s.search.is_empty()).unwrap_or(false);
        if want && !self.preview {
            self.preview = true;
            self.visible = false;
            self.closing = None;
            self.show();
        } else if !want && self.preview {
            self.end_preview();
        }
    }

    fn end_preview(&mut self) {
        if self.preview {
            self.preview = false;
            if self.visible {
                self.finish_hide();
            }
        }
    }

    /// Sample rows for the preview with an empty bar.
    pub(super) fn preview_samples() -> Vec<SearchResult> {
        let sys = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        vec![
            SearchResult::new("preview:calc", "4", Category::Answer).sub("2 × 2").icon(Icon::Glyph('\u{E8EF}')),
            SearchResult::new("preview:notepad", "Notepad", Category::TopHit).sub("Application").icon(Icon::Shell(format!("{sys}\\System32\\notepad.exe"))).preview(Preview::App { exe: Some(format!("{sys}\\System32\\notepad.exe")) }),
            SearchResult::new("preview:explorer", "File Explorer", Category::Applications).sub("Application").icon(Icon::Shell(format!("{sys}\\explorer.exe"))),
            SearchResult::new("preview:display", "Display", Category::Settings).sub("System").icon(Icon::Glyph('\u{E7F4}')),
            SearchResult::new("preview:folder", "Windows", Category::Folders).sub(sys.clone()).icon(Icon::Shell(sys.clone())).preview(Preview::Folder { path: sys }),
        ]
    }

    // ------------------------------------------------------------------ changes

    /// Make a change to the settings with undo, then apply it live.
    pub(super) fn settings_change(&mut self, f: impl FnOnce(&mut Config)) {
        let before = self.cfg.clone();
        f(&mut self.cfg);
        if let Some(sw) = &mut self.settings {
            sw.undo.push(before.clone());
            if sw.undo.len() > MAX_UNDO {
                sw.undo.remove(0);
            }
            sw.redo.clear();
        }
        self.settings_applied(&before);
    }

    /// A slider drag: undo point only at the start (`settings_change` on mouse down), then this.
    fn settings_live(&mut self, f: impl FnOnce(&mut Config)) {
        let before = self.cfg.clone();
        f(&mut self.cfg);
        self.settings_applied(&before);
    }

    fn settings_applied(&mut self, before: &Config) {
        self.clear_safe_show();
        if before.hotkey != self.cfg.hotkey || before.fallback_hotkey != self.cfg.fallback_hotkey {
            self.register_hotkey();
            if !self.hotkey_ok {
                system::notify(self.hwnd, "Glare", &self.hotkey_message());
            }
        }
        if before.switches != self.cfg.switches {
            crate::switches::set(self.cfg.switches.clone());
            if before.switches.off_sources != self.cfg.switches.off_sources || before.switches.off_browsers != self.cfg.switches.off_browsers {
                self.search(); // the open bar / preview shows the change at once
            }
            if before.switches.local_index != self.cfg.switches.local_index {
                self.rebuild_local_file_index();
            }
            if before.switches.hot_cache != self.cfg.switches.hot_cache
                || before.switches.off_sources != self.cfg.switches.off_sources
                || before.switches.off_browsers != self.cfg.switches.off_browsers
                || before.switches.learning != self.cfg.switches.learning
            {
                self.refresh_hot_cache();
            }
        }
        if before.index_paths != self.cfg.index_paths || before.excluded_paths != self.cfg.excluded_paths {
            self.rebuild_local_file_index();
        }
        if before.web_search_url != self.cfg.web_search_url {
            *live::SEARCH_URL.write() = self.cfg.web_search_url.clone();
        }
        if before.quick_keys != self.cfg.quick_keys {
            *self.quick_keys.write() = self.cfg.quick_keys.clone();
            self.refresh_hot_cache();
        }
        if before.ai_provider != self.cfg.ai_provider || before.openrouter_model != self.cfg.openrouter_model {
            *crate::search::extra::AI_LABEL.write() = ai::provider_label(&self.cfg);
        }
        let l = self.cfg.looks().clone();
        if l != self.look {
            self.apply_looks(l);
        }
        if let Some(sw) = &self.settings {
            unsafe {
                SetTimer(Some(sw.hwnd), T_SAVE, 400, None);
            }
        }
        self.settings_render();
    }

    pub(super) fn settings_undo(&mut self, redo: bool) {
        let Some(sw) = &mut self.settings else { return };
        let (from, to) = if redo { (&mut sw.redo, &mut sw.undo) } else { (&mut sw.undo, &mut sw.redo) };
        let Some(prev) = from.pop() else { return };
        to.push(self.cfg.clone());
        let before = std::mem::replace(&mut self.cfg, prev);
        self.settings_applied(&before);
    }

    // ------------------------------------------------------------------ drawing

    pub(super) fn settings_render(&mut self) {
        let Some(mut sw) = self.settings.take() else { return };
        sw.draw(self);
        // a jump to one setting: scroll to it once its place is known, and flash it
        if let Some(id) = sw.jump.take() {
            if let Some(y) = sw.hits.iter().find_map(|(r, h)| match h {
                Hit::Slider(i, ..) | Hit::Toggle(i) | Hit::SystemToggle(i) | Hit::Text(i) | Hit::Reset(i) | Hit::Pill(i, _) | Hit::Guard(i) | Hit::Danger(i) if *i == id => Some(r.top),
                _ => None,
            }) {
                sw.scroll = (sw.scroll + y - (INSET + HEADER + 90.0)).clamp(0.0, (sw.content_h - (H - HEADER - 2.0 * INSET)).max(0.0));
            }
            sw.flash = Some((id, Instant::now()));
            sw.draw(self);
        }
        self.settings = Some(sw);
    }
}

/// Win or Shift still down (Win+Shift+S being typed): the snip hasn't started yet.
fn snip_keys_held() -> bool {
    unsafe { GetAsyncKeyState(VK_LWIN.0 as i32) < 0 || GetAsyncKeyState(VK_RWIN.0 as i32) < 0 || GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 }
}

/// Is `hwnd` (at screen rect `r`) hidden behind the foreground window, or minimised?
fn covered(hwnd: HWND, r: &RECT) -> bool {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return true;
        }
        let fg = GetForegroundWindow();
        if fg.is_invalid() || fg == hwnd || IsIconic(fg).as_bool() {
            return false;
        }
        let mut f = RECT::default();
        if GetWindowRect(fg, &mut f).is_err() {
            return false;
        }
        // only a window in front of this one can cover it
        let mut z = GetWindow(hwnd, GW_HWNDPREV).ok();
        let mut in_front = false;
        while let Some(h) = z {
            if h == fg {
                in_front = true;
                break;
            }
            z = GetWindow(h, GW_HWNDPREV).ok();
        }
        in_front && f.left <= r.left && f.top <= r.top && f.right >= r.right && f.bottom >= r.bottom
    }
}

impl SettingsWin {
    /// About page header: the vector logo, "Glare", the version. Returns the y below it.
    fn paint_about_header(&self, p: &Painter, sf: &SFonts, x: f32, y: f32, w: f32) -> f32 {
        let th = p.theme;
        if let Some(doc) = &self.logo {
            unsafe {
                if let Ok(ctx5) = p.ctx.cast::<ID2D1DeviceContext5>() {
                    let mut old = windows_numerics::Matrix3x2::default();
                    p.ctx.GetTransform(&mut old);
                    p.ctx.SetTransform(&windows_numerics::Matrix3x2::translation(x, y + 4.0));
                    ctx5.DrawSvgDocument(doc);
                    p.ctx.SetTransform(&old);
                }
            }
        }
        let tx = x + LOGO_DIP + 18.0;
        p.text("Glare", &sf.title, rect(tx, y + 8.0, x + w, y + 40.0), th.text);
        p.text(&format!("Version {}  ·  liquid-glass launcher for Windows", update::version()), &sf.label, rect(tx, y + 42.0, x + w, y + 66.0), th.text2);
        y + LOGO_DIP + 24.0
    }

    pub(super) fn stop_live(&mut self) {
        self.live = None;
    }

    fn grab_backdrop(&mut self) {
        let Some(g) = &self.gfx else { return };
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut r);
        }
        if let Some(px) = self.snap.grab(r.left, r.top, r.right - r.left, r.bottom - r.top) {
            g.upload_backdrop(px, (r.right - r.left) as u32, (r.bottom - r.top) as u32);
            g.blur_backdrop(30.0 / 14.0);
        }
    }

    fn draw(&mut self, a: &App) {
        let (Some(g), Some((fonts, sf))) = (&self.gfx, &self.fonts) else { return };
        let s = self.scale;
        let look = a.cfg.looks();
        let theme = Theme::for_looks(look, a.windows_dark, a.win_accent);
        // the window's own glass: the look's tint, but never so clear that text gets hard to read
        let t = look.frost.clamp(0.0, 1.0).max(0.55);
        let k = GlassConsts {
            bar: [INSET * s, INSET * s, (W - 2.0 * INSET) * s, (H - 2.0 * INSET) * s],
            panel: [0.0; 4],
            radii: [20.0 * s, 0.0, 0.0, 1.0],
            tint: [theme.tint[0], theme.tint[1], theme.tint[2], if look.pure_black { 0.95 } else if theme.dark { 0.05 + 0.6 * t } else { 0.12 + 0.62 * t }],
            params: [14.0 * s, 18.0 * s, 0.95, if theme.dark { 0.45 } else { 0.7 }],
            params2: [g.width as f32, g.height as f32, if look.show_borders { 1.0 } else { 0.0 }, if theme.dark { 1.0 } else { 0.0 }],
            params3: [if theme.dark { 0.38 } else { 0.18 }, 26.0 * s, 1.2, s],
            quality: [0.0; 4],
        };
        g.draw_glass(&k);
        if self.page == Page::About && self.logo.is_none() {
            self.logo = make_logo(&g.d2d);
        }
        self.hits.clear();
        unsafe {
            g.d2d.BeginDraw();
            let p = Painter::new(&g.d2d, &g.d2d_brush, &g.dwrite, fonts, theme, s);
            let mut hits = Vec::new();
            let content_h = self.paint(&p, sf, a, &mut hits);
            self.hits = hits;
            self.content_h = content_h;
            let _ = g.d2d.EndDraw(None, None);
        }
        let _ = g.present();
    }

    /// Everything inside the glass. Returns the content height (for scrolling).
    fn paint(&self, p: &Painter, sf: &SFonts, a: &App, hits: &mut Vec<(D2D_RECT_F, Hit)>) -> f32 {
        let th = p.theme;
        let (l, t, r, b) = (INSET, INSET, W - INSET, H - INSET);
        // ---- sidebar
        p.fill_round(rect(l + 8.0, t + 8.0, l + SIDEBAR, b - 8.0), 14.0, th.hover);
        p.text("Glare", &sf.title, rect(l + 24.0, t + 14.0, l + SIDEBAR, t + 46.0), th.text);
        // search box
        let sr = rect(l + 18.0, t + 54.0, l + SIDEBAR - 10.0, t + 86.0);
        p.fill_round(sr, 9.0, if self.focus == Focus::Search { fade(th.accent, 0.22) } else { th.hover });
        p.glyph('\u{E721}', &sf.glyph_small, rect(sr.left + 4.0, sr.top, sr.left + 28.0, sr.bottom), th.text3);
        let st = self.search.text();
        if st.is_empty() && self.focus != Focus::Search {
            p.text("Find a setting", &sf.pill, rect(sr.left + 30.0, sr.top + 8.0, sr.right, sr.bottom), th.text3);
        } else {
            self.edit_text(p, &sf.label, &self.search, self.focus == Focus::Search, rect(sr.left + 30.0, sr.top, sr.right - 8.0, sr.bottom));
        }
        hits.push((sr, Hit::Search));
        let mut y = t + 100.0;
        for pg in Page::ALL {
            let pr = rect(l + 14.0, y, l + SIDEBAR - 6.0, y + 38.0);
            let on = self.page == pg && st.is_empty();
            if on {
                p.fill_round(pr, 9.0, th.accent);
            } else if self.hot == Some(Hit::Page(pg)) {
                p.fill_round(pr, 9.0, th.hover);
            }
            let c = if on { view::rgba(1.0, 1.0, 1.0, 0.96) } else { th.text };
            p.glyph(pg.glyph(), &sf.glyph, rect(pr.left + 6.0, pr.top, pr.left + 34.0, pr.bottom), c);
            p.text(pg.title(), &sf.label, rect(pr.left + 40.0, pr.top, pr.right, pr.bottom), c);
            hits.push((pr, Hit::Page(pg)));
            y += 42.0;
        }
        // undo / redo
        let (un, re) = (!self.undo.is_empty(), !self.redo.is_empty());
        let ur = rect(l + 18.0, b - 52.0, l + 104.0, b - 20.0);
        let rr = rect(l + 110.0, b - 52.0, l + SIDEBAR - 10.0, b - 20.0);
        for (rc, on, label, glyph, hit) in [(ur, un, "Undo", '\u{E7A7}', Hit::Undo), (rr, re, "Redo", '\u{E7A6}', Hit::Redo)] {
            p.fill_round(rc, 9.0, if on && self.hot == Some(hit.clone()) { th.line } else { th.hover });
            let c = if on { th.text2 } else { th.text3 };
            p.glyph(glyph, &sf.glyph_small, rect(rc.left + 4.0, rc.top, rc.left + 26.0, rc.bottom), c);
            p.text(label, &sf.pill, rect(rc.left + 26.0, rc.top, rc.right - 4.0, rc.bottom), c);
            if on {
                hits.push((rc, hit));
            }
        }

        // ---- header + close
        let cx = l + SIDEBAR + 26.0;
        let title = if st.is_empty() { self.page.title().to_string() } else { format!("Settings matching “{st}”") };
        p.text(&title, &sf.title, rect(cx, t + 14.0, r - 60.0, t + 48.0), th.text);
        let close = rect(r - 46.0, t + 14.0, r - 14.0, t + 46.0);
        if self.hot == Some(Hit::Close) {
            p.fill_round(close, 16.0, view::rgba(0.9, 0.2, 0.2, 0.85));
        }
        p.glyph('\u{E711}', &sf.glyph_small, close, if self.hot == Some(Hit::Close) { view::rgba(1.0, 1.0, 1.0, 1.0) } else { th.text2 });
        hits.push((close, Hit::Close));
        if self.page == Page::Looks && st.is_empty() {
            p.text("Everything here changes live — the bar in the top-left corner shows it.", &sf.help, rect(cx, t + 44.0, r - 30.0, t + 62.0), th.text3);
        }

        // ---- content
        let area = rect(l + SIDEBAR + 10.0, t + HEADER + 8.0, r - 10.0, b - 8.0);
        p.clip(area);
        let x = cx;
        let w = r - 34.0 - x;
        let top = area.top + 6.0 - self.scroll;
        let mut y = top;
        let items: Vec<&'static Item> = if st.is_empty() { prefs::items().iter().filter(|i| i.page == self.page).collect() } else { prefs::search(&st) };
        if items.is_empty() {
            p.text("No setting matches that.", &sf.label, rect(x, y, x + w, y + 30.0), th.text3);
        }
        if self.page == Page::About && st.is_empty() {
            y = self.paint_about_header(p, sf, x, y, w);
        }
        let mut section = String::new();
        let mut row_hits = Vec::new();
        for it in items {
            let sec = if st.is_empty() { it.section.to_string() } else { format!("{} › {}", it.page.title(), it.section) };
            if sec != section {
                y += if y > top { 14.0 } else { 0.0 };
                p.text(&sec.to_uppercase(), &sf.section, rect(x, y, x + w, y + 22.0), th.text3);
                y += 26.0;
                section = sec;
            }
            let h = self.item(p, sf, a, it, x, y, w, &mut row_hits);
            if let Some((id, at)) = self.flash {
                if id == it.id && at.elapsed() < Duration::from_millis(1600) {
                    p.fill_round(rect(x - 10.0, y - 3.0, x + w + 10.0, y + h + 1.0), 10.0, fade(th.accent, 0.16));
                }
            }
            y += h + 4.0;
        }
        p.unclip();
        // hits only where the content is visible
        for (rc, h) in row_hits {
            if rc.bottom >= area.top && rc.top <= area.bottom {
                hits.push((rc, h));
            }
        }
        // scroll hint
        let content_h = y - top + 24.0;
        let view_h = area.bottom - area.top;
        if content_h > view_h {
            let frac = view_h / content_h;
            let bar_h = (view_h * frac).max(30.0);
            let pos = (self.scroll / (content_h - view_h)).clamp(0.0, 1.0) * (view_h - bar_h);
            p.fill_round(rect(r - 16.0, area.top + pos, r - 12.0, area.top + pos + bar_h), 2.0, th.line);
        }
        content_h
    }

    /// A text field's content with caret / selection when focused.
    fn edit_text(&self, p: &Painter, f: &IDWriteTextFormat, e: &Editor, focused: bool, r: D2D_RECT_F) {
        let th = p.theme;
        let text = e.text();
        let cy = (r.top + r.bottom) / 2.0;
        if focused && e.has_selection() {
            let (s0, s1) = e.selection();
            let a: String = text.chars().take(s0).collect();
            let b: String = text.chars().take(s1).collect();
            let (xa, xb) = (p.width_of(&a, f), p.width_of(&b, f));
            p.fill_round(rect(r.left + xa, cy - 9.0, r.left + xb, cy + 9.0), 3.0, fade(th.accent, 0.35));
        }
        p.clip(r);
        p.text(&text, f, r, th.text);
        p.unclip();
        if focused && self.caret_on {
            let before: String = text.chars().take(e.caret).collect();
            let cx = p.snap(r.left + p.width_of(&before, f));
            p.fill(rect(cx, cy - 9.0, cx + 1.5, cy + 9.0), th.accent);
        }
    }

    fn label(&self, p: &Painter, sf: &SFonts, it: &Item, x: f32, y: f32, w: f32) -> f32 {
        let th = p.theme;
        p.text(it.label, &sf.label, rect(x, y, x + w, y + 24.0), th.text);
        if it.help.is_empty() {
            return 26.0;
        }
        if let Some(lay) = p.layout(it.help, &sf.help, w, 60.0) {
            let mut m = DWRITE_TEXT_METRICS::default();
            unsafe {
                let _ = lay.GetMetrics(&mut m);
            }
            p.draw_layout(&lay, x, y + 24.0, th.text3);
            return 28.0 + m.height;
        }
        26.0
    }

    fn reset_button(&self, p: &Painter, sf: &SFonts, it: &Item, cfg: &Config, x: f32, y: f32, hits: &mut Vec<(D2D_RECT_F, Hit)>) {
        if !it.resettable() || it.is_default(cfg) {
            return;
        }
        let r = rect(x, y, x + 26.0, y + 26.0);
        let hot = self.hot == Some(Hit::Reset(it.id));
        p.fill_round(r, 13.0, if hot { p.theme.line } else { p.theme.hover });
        p.glyph('\u{E777}', &sf.glyph_small, r, p.theme.text2);
        hits.push((r, Hit::Reset(it.id)));
    }

    fn pills(&self, p: &Painter, sf: &SFonts, x: f32, y: f32, w: f32, options: &[(String, String)], current: &str, mk: &dyn Fn(&str) -> Hit, hits: &mut Vec<(D2D_RECT_F, Hit)>) -> f32 {
        let th = p.theme;
        let (mut px, mut py) = (x, y);
        for (val, label) in options {
            let pw = p.width_of(label, &sf.pill) + 26.0;
            if px + pw > x + w && px > x {
                px = x;
                py += 34.0;
            }
            let r = rect(px, py, px + pw, py + 28.0);
            let on = val == current;
            let h = mk(val);
            if on {
                p.fill_round(r, 14.0, th.accent);
            } else {
                p.fill_round(r, 14.0, if self.hot.as_ref() == Some(&h) { th.line } else { th.hover });
            }
            p.text(label, &sf.pill, r, if on { view::rgba(1.0, 1.0, 1.0, 0.96) } else { th.text });
            hits.push((r, h));
            px += pw + 8.0;
        }
        py + 28.0 - y
    }

    /// One setting. Returns its height.
    #[allow(clippy::too_many_arguments)]
    fn item(&self, p: &Painter, sf: &SFonts, a: &App, it: &'static Item, x: f32, y: f32, w: f32, hits: &mut Vec<(D2D_RECT_F, Hit)>) -> f32 {
        let th = p.theme;
        let cfg = &a.cfg;
        let lw = (w * 0.42).min(300.0);
        let cx = x + lw + 16.0; // controls column
        let cw = x + w - 34.0 - cx;
        match it.kind {
            Kind::Slider { min, max, unit, get, .. } => {
                let h = self.label(p, sf, it, x, y, lw);
                let v = get(cfg);
                let vw = 76.0;
                let track = rect(cx, y + 11.0, cx + cw - vw - 10.0, y + 15.0);
                let f = ((v - min) / (max - min)).clamp(0.0, 1.0);
                let kx = track.left + f * (track.right - track.left);
                p.fill_round(track, 2.0, th.line);
                p.fill_round(rect(track.left, track.top, kx, track.bottom), 2.0, th.accent);
                let dragging = self.dragging.as_ref().map(|d| matches!(d, Hit::Slider(i, ..) if *i == it.id)).unwrap_or(false);
                let hot = dragging || matches!(&self.hot, Some(Hit::Slider(i, ..)) if *i == it.id);
                circle(p, kx, (track.top + track.bottom) / 2.0, if hot { 9.0 } else { 8.0 }, view::rgba(1.0, 1.0, 1.0, 0.98));
                outline(p, rect(kx - 8.0, track.top - 6.0, kx + 8.0, track.bottom + 6.0), 8.0, fade(th.text, 0.18), 1.0);
                p.text(&prefs::fmt_value(v, unit), &sf.value, rect(track.right + 4.0, y, cx + cw, y + 26.0), th.text2);
                hits.push((rect(track.left - 10.0, y, track.right + 10.0, y + 26.0), Hit::Slider(it.id, track.left, track.right)));
                self.reset_button(p, sf, it, cfg, x + w - 26.0, y, hits);
                h.max(28.0)
            }
            Kind::Toggle { get, .. } => {
                let h = self.label(p, sf, it, x, y, lw + cw - 60.0);
                let on = get(cfg);
                let r = rect(x + w - 34.0 - 46.0, y + 2.0, x + w - 34.0, y + 26.0);
                p.fill_round(r, 12.0, if on { th.accent } else { th.line });
                let kx = if on { r.right - 12.0 } else { r.left + 12.0 };
                circle(p, kx, (r.top + r.bottom) / 2.0, 9.0, view::rgba(1.0, 1.0, 1.0, 0.98));
                hits.push((rect(x, y, x + w - 34.0, y + h.max(28.0)), Hit::Toggle(it.id)));
                self.reset_button(p, sf, it, cfg, x + w - 26.0, y, hits);
                h.max(28.0)
            }
            Kind::Choice { options, get, .. } => {
                let h = self.label(p, sf, it, x, y, lw);
                let opts: Vec<(String, String)> = options.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect();
                let cur = get(cfg);
                let id = it.id;
                let ph = self.pills(p, sf, cx, y, cw, &opts, &cur, &move |v| Hit::Pill(id, prefs_static(id, v)), hits);
                self.reset_button(p, sf, it, cfg, x + w - 26.0, y, hits);
                h.max(ph)
            }
            Kind::Text { get, .. } => {
                let h = self.label(p, sf, it, x, y, lw);
                let r = rect(cx, y, cx + cw, y + 28.0);
                let focused = self.focus == Focus::Text(it.id);
                p.fill_round(r, 8.0, if focused { fade(th.accent, 0.18) } else { th.hover });
                if focused {
                    outline(p, r, 8.0, th.accent, 1.2);
                    self.edit_text(p, &sf.label, &self.text, true, rect(r.left + 10.0, r.top, r.right - 8.0, r.bottom));
                } else {
                    p.text(&get(cfg), &sf.label, rect(r.left + 10.0, r.top, r.right - 8.0, r.bottom), th.text);
                }
                hits.push((r, Hit::Text(it.id)));
                self.reset_button(p, sf, it, cfg, x + w - 26.0, y, hits);
                h.max(28.0)
            }
            Kind::Hotkey(which) => {
                let h = self.label(p, sf, it, x, y, lw);
                let r = rect(cx, y, cx + 180.0, y + 28.0);
                let cap = self.capture_hotkey == Some(which);
                p.fill_round(r, 8.0, if cap { fade(th.accent, 0.25) } else { th.hover });
                let shown = if cap { "Press the new keys…".to_string() } else { prefs::value_text(it, cfg) };
                p.text(&shown, &sf.pill, r, th.text);
                hits.push((r, Hit::Hotkey(which)));
                self.reset_button(p, sf, it, cfg, x + w - 26.0, y, hits);
                h.max(28.0)
            }
            Kind::Source(name) => self.switch(p, sf, it, cfg, cfg.switches.source_on(name), Hit::Source(name), x, y, w, lw, hits),
            Kind::Browser(name) => self.switch(p, sf, it, cfg, !cfg.switches.off_browsers.contains(name), Hit::Browser(name), x, y, w, lw, hits),
            Kind::SystemToggle(id) => {
                let on = match id {
                    "autostart" => install::autostart_enabled(),
                    _ => false,
                };
                self.switch(p, sf, it, cfg, on, Hit::SystemToggle(id), x, y, w, lw, hits)
            }
            Kind::Guard { get, warning, .. } => {
                let on = get(cfg);
                let mut h = self.switch(p, sf, it, cfg, on, Hit::Guard(it.id), x, y, w, lw, hits);
                // the warning: red while waiting for the confirming click, grey while it's off
                let waiting = self.confirm == Some(it.id);
                if waiting || !on {
                    let msg = if waiting { format!("{warning}  Click the switch again to turn it off.") } else { warning.to_string() };
                    if let Some(lay) = p.layout(&msg, &sf.help, w - 40.0, 80.0) {
                        let mut m = DWRITE_TEXT_METRICS::default();
                        unsafe {
                            let _ = lay.GetMetrics(&mut m);
                        }
                        let r = rect(x - 6.0, y + h + 2.0, x + w - 34.0, y + h + 10.0 + m.height);
                        p.fill_round(r, 8.0, view::rgba(0.9, 0.2, 0.2, if waiting { 0.22 } else { 0.12 }));
                        p.draw_layout(&lay, x + 4.0, y + h + 6.0, if waiting { view::rgba(0.95, 0.3, 0.3, 1.0) } else { th.text2 });
                        h += m.height + 14.0;
                    }
                }
                h
            }
            Kind::Danger(id) => {
                let waiting = self.confirm == Some(id);
                let label = if waiting { "Click again to forget — this can't be undone" } else { it.label };
                let bw = p.width_of(label, &sf.pill) + 34.0;
                let r = rect(x, y, x + bw, y + 30.0);
                let hd = Hit::Danger(id);
                let red = view::rgba(0.86, 0.22, 0.22, if waiting { 0.95 } else if self.hot.as_ref() == Some(&hd) { 0.35 } else { 0.18 });
                p.fill_round(r, 15.0, red);
                p.text(label, &sf.pill, r, if waiting { view::rgba(1.0, 1.0, 1.0, 1.0) } else { th.text });
                hits.push((r, hd));
                if !it.help.is_empty() {
                    if let Some(lay) = p.layout(it.help, &sf.help, (x + w - r.right - 14.0).max(80.0), 60.0) {
                        p.draw_layout(&lay, r.right + 14.0, y + 2.0, th.text3);
                    }
                }
                36.0
            }
            Kind::QuickKeys => self.quick_keys(p, sf, it, cfg, x, y, w, hits),
            Kind::Color(which) => self.color(p, sf, it, cfg, which, x, y, w, lw, hits),
            Kind::Font => self.font(p, sf, it, cfg, x, y, w, lw, hits),
            Kind::Profiles => self.profiles(p, sf, a, x, y, w, hits),
            Kind::Button(id) => {
                let bw = p.width_of(it.label, &sf.pill) + 34.0;
                let r = rect(x, y, x + bw, y + 30.0);
                let hb = Hit::Button(id);
                p.fill_round(r, 15.0, if self.hot.as_ref() == Some(&hb) { th.accent } else { th.hover });
                p.text(it.label, &sf.pill, r, if self.hot.as_ref() == Some(&hb) { view::rgba(1.0, 1.0, 1.0, 0.96) } else { th.text });
                hits.push((r, hb));
                if !it.help.is_empty() {
                    p.text(it.help, &sf.help, rect(r.right + 14.0, y + 8.0, x + w, y + 26.0), th.text3);
                }
                32.0
            }
            Kind::Info(what) => {
                let text = info_text(what, a);
                let h = self.label(p, sf, it, x, y, lw);
                if let Some(lay) = p.layout(&text, &sf.help, cw, 400.0) {
                    let mut m = DWRITE_TEXT_METRICS::default();
                    unsafe {
                        let _ = lay.GetMetrics(&mut m);
                    }
                    p.draw_layout(&lay, cx, y + 4.0, th.text2);
                    return h.max(m.height + 8.0);
                }
                h
            }
        }
    }

    /// A toggle row whose value isn't a plain getter (sources, browsers, guarded switches).
    #[allow(clippy::too_many_arguments)]
    fn switch(&self, p: &Painter, sf: &SFonts, it: &Item, cfg: &Config, on: bool, hit: Hit, x: f32, y: f32, w: f32, lw: f32, hits: &mut Vec<(D2D_RECT_F, Hit)>) -> f32 {
        let th = p.theme;
        let _ = lw;
        let h = self.label(p, sf, it, x, y, w - 120.0);
        let r = rect(x + w - 34.0 - 46.0, y + 2.0, x + w - 34.0, y + 26.0);
        p.fill_round(r, 12.0, if on { th.accent } else { th.line });
        let kx = if on { r.right - 12.0 } else { r.left + 12.0 };
        circle(p, kx, (r.top + r.bottom) / 2.0, 9.0, view::rgba(1.0, 1.0, 1.0, 0.98));
        hits.push((rect(x, y, x + w - 34.0, y + h.max(28.0)), hit));
        self.reset_button(p, sf, it, cfg, x + w - 26.0, y, hits);
        h.max(28.0)
    }

    /// Quick Keys: one row per key ("key → url"), click to edit as "key = url", × deletes, and an
    /// empty row at the end adds one.
    #[allow(clippy::too_many_arguments)]
    fn quick_keys(&self, p: &Painter, sf: &SFonts, it: &Item, cfg: &Config, x: f32, y: f32, w: f32, hits: &mut Vec<(D2D_RECT_F, Hit)>) -> f32 {
        let th = p.theme;
        let mut yy = y + self.label(p, sf, it, x, y, w - 60.0) + 4.0;
        let fw = w - 34.0 - 40.0;
        for (i, (k, v)) in cfg.quick_keys.iter().enumerate() {
            let r = rect(x, yy, x + fw, yy + 28.0);
            let editing = self.focus == Focus::QuickKey(Some(i));
            p.fill_round(r, 8.0, if editing { fade(th.accent, 0.18) } else { th.hover });
            if editing {
                outline(p, r, 8.0, th.accent, 1.2);
                self.edit_text(p, &sf.label, &self.text, true, rect(r.left + 10.0, r.top, r.right - 8.0, r.bottom));
            } else {
                let kw = p.width_of(k, &sf.label) + 8.0;
                p.text(k, &sf.label, rect(r.left + 10.0, r.top, r.left + 10.0 + kw, r.bottom), th.text);
                p.text(&format!("→  {v}"), &sf.label, rect(r.left + 16.0 + kw, r.top, r.right - 8.0, r.bottom), th.text2);
            }
            hits.push((r, Hit::QuickEdit(Some(i))));
            let d = rect(r.right + 8.0, yy + 1.0, r.right + 34.0, yy + 27.0);
            let hd = Hit::QuickDel(k.clone());
            p.fill_round(d, 13.0, if self.hot.as_ref() == Some(&hd) { view::rgba(0.86, 0.22, 0.22, 0.35) } else { th.hover });
            p.glyph('\u{E711}', &sf.glyph_small, d, th.text2);
            hits.push((d, hd));
            yy += 34.0;
        }
        let r = rect(x, yy, x + fw, yy + 28.0);
        let editing = self.focus == Focus::QuickKey(None);
        p.fill_round(r, 8.0, if editing { fade(th.accent, 0.18) } else { th.hover });
        if editing {
            outline(p, r, 8.0, th.accent, 1.2);
            self.edit_text(p, &sf.label, &self.text, true, rect(r.left + 10.0, r.top, r.right - 8.0, r.bottom));
        } else {
            p.text("Add: key = https://…{q}…", &sf.label, rect(r.left + 10.0, r.top, r.right - 8.0, r.bottom), th.text3);
        }
        hits.push((r, Hit::QuickEdit(None)));
        self.reset_button(p, sf, it, cfg, x + w - 26.0, y, hits);
        yy + 34.0 - y
    }

    #[allow(clippy::too_many_arguments)]
    fn color(&self, p: &Painter, sf: &SFonts, it: &Item, cfg: &Config, which: ColorWhich, x: f32, y: f32, w: f32, lw: f32, hits: &mut Vec<(D2D_RECT_F, Hit)>) -> f32 {
        let th = p.theme;
        let h0 = self.label(p, sf, it, x, y, lw);
        let l = cfg.looks();
        let cur = match which {
            ColorWhich::Accent => l.accent,
            ColorWhich::Glow => l.glow,
        };
        let cx = x + lw + 16.0;
        let cw = x + w - 34.0 - cx;
        // "follow" pill
        let follow = if which == ColorWhich::Accent { "Windows accent" } else { "Theme default" };
        let fr = rect(cx, y, cx + p.width_of(follow, &sf.pill) + 26.0, y + 28.0);
        let fh = Hit::ColorFollow(which);
        p.fill_round(fr, 14.0, if cur.is_none() { th.accent } else if self.hot.as_ref() == Some(&fh) { th.line } else { th.hover });
        p.text(follow, &sf.pill, fr, if cur.is_none() { view::rgba(1.0, 1.0, 1.0, 0.96) } else { th.text });
        hits.push((fr, fh));
        // current colour chip
        let shown = cur.unwrap_or_else(|| {
            if which == ColorWhich::Accent {
                Hsv::from_rgb(th.accent.r, th.accent.g, th.accent.b)
            } else {
                Hsv::from_rgb(th.tint[0], th.tint[1], th.tint[2])
            }
        });
        circle(p, fr.right + 22.0, y + 14.0, 12.0, hsv_color(shown, 1.0));
        outline(p, rect(fr.right + 10.0, y + 2.0, fr.right + 34.0, y + 26.0), 12.0, th.line, 1.0);
        let mut yy = y + 38.0;
        // hue / saturation / brightness strips (each changes only its own value)
        let rows: [(&str, u8); 3] = [("Hue", 0), ("Saturation", 1), ("Brightness", 2)];
        for (name, ch) in rows {
            p.text(name, &sf.pill, rect(cx - 2.0, yy, cx + 86.0, yy + 20.0), th.text2);
            let tr = rect(cx + 92.0, yy + 4.0, cx + cw - 10.0, yy + 16.0);
            let stops: Vec<(f32, D2D1_COLOR_F)> = match ch {
                0 => (0..=6).map(|i| (i as f32 / 6.0, hsv_color(Hsv { h: i as f32 * 60.0, s: 1.0, v: 1.0 }, 1.0))).collect(),
                1 => vec![(0.0, hsv_color(Hsv { s: 0.0, v: shown.v.max(0.35), ..shown }, 1.0)), (1.0, hsv_color(Hsv { s: 1.0, v: shown.v.max(0.35), ..shown }, 1.0))],
                _ => vec![(0.0, view::rgba(0.0, 0.0, 0.0, 1.0)), (1.0, hsv_color(Hsv { v: 1.0, ..shown }, 1.0))],
            };
            gradient(p, tr, 6.0, &stops);
            let f = match ch {
                0 => shown.h / 360.0,
                1 => shown.s,
                _ => shown.v,
            };
            let kx = tr.left + f.clamp(0.0, 1.0) * (tr.right - tr.left);
            circle(p, kx, (tr.top + tr.bottom) / 2.0, 8.0, view::rgba(1.0, 1.0, 1.0, 0.98));
            outline(p, rect(kx - 8.0, tr.top - 2.0, kx + 8.0, tr.bottom + 2.0), 8.0, view::rgba(0.0, 0.0, 0.0, 0.35), 1.0);
            hits.push((rect(tr.left - 8.0, yy, tr.right + 8.0, yy + 20.0), Hit::ColorSlider(which, ch, tr.left, tr.right)));
            yy += 28.0;
        }
        // swatches
        let mut sx = cx + 92.0;
        for (i, (r, g, b)) in prefs_swatches().iter().enumerate() {
            let c = view::rgba(*r, *g, *b, 1.0);
            let hs = Hit::Swatch(which, i);
            circle(p, sx + 11.0, yy + 11.0, if self.hot.as_ref() == Some(&hs) { 11.0 } else { 9.5 }, c);
            outline(p, rect(sx + 1.0, yy + 1.0, sx + 21.0, yy + 21.0), 10.0, th.line, 1.0);
            hits.push((rect(sx, yy, sx + 22.0, yy + 22.0), hs));
            sx += 28.0;
        }
        self.reset_button(p, sf, it, cfg, x + w - 26.0, y, hits);
        (yy + 26.0 - y).max(h0)
    }

    #[allow(clippy::too_many_arguments)]
    fn font(&self, p: &Painter, sf: &SFonts, it: &Item, cfg: &Config, x: f32, y: f32, w: f32, lw: f32, hits: &mut Vec<(D2D_RECT_F, Hit)>) -> f32 {
        let th = p.theme;
        let h0 = self.label(p, sf, it, x, y, lw);
        let cx = x + lw + 16.0;
        let cw = x + w - 34.0 - cx;
        let r = rect(cx, y, cx + cw, y + 28.0);
        p.fill_round(r, 8.0, if self.font_open { fade(th.accent, 0.18) } else { th.hover });
        p.text(&prefs::value_text(it, cfg), &sf.label, rect(r.left + 10.0, r.top, r.right - 30.0, r.bottom), th.text);
        p.glyph(if self.font_open { '\u{E70E}' } else { '\u{E70D}' }, &sf.glyph_small, rect(r.right - 28.0, r.top, r.right - 6.0, r.bottom), th.text2);
        hits.push((r, Hit::FontToggle));
        self.reset_button(p, sf, it, cfg, x + w - 26.0, y, hits);
        if !self.font_open {
            return h0.max(28.0);
        }
        // filter + the matching fonts (each drawn in itself would cost a text format each: plain list)
        let fr = rect(cx, y + 34.0, cx + cw, y + 60.0);
        p.fill_round(fr, 8.0, th.hover);
        if self.font_filter.is_empty() && self.focus != Focus::FontFilter {
            p.text("Type to filter", &sf.pill, rect(fr.left + 10.0, fr.top + 6.0, fr.right, fr.bottom), th.text3);
        } else {
            self.edit_text(p, &sf.label, &self.font_filter, self.focus == Focus::FontFilter, rect(fr.left + 10.0, fr.top, fr.right - 8.0, fr.bottom));
        }
        hits.push((fr, Hit::FontFilter));
        let filt = self.font_filter.text().to_lowercase();
        let mut yy = fr.bottom + 6.0;
        let cur = cfg.looks().font.clone();
        let mut shown = 0;
        for name in std::iter::once("").chain(self.font_list.iter().map(|s| s.as_str())).filter(|n| filt.is_empty() || n.to_lowercase().contains(&filt)) {
            if shown >= 10 {
                break;
            }
            let label = if name.is_empty() { "Segoe UI Variable (default)" } else { name };
            let rr = rect(cx, yy, cx + cw, yy + 26.0);
            let h = Hit::FontPick(name.to_string());
            if name == cur {
                p.fill_round(rr, 7.0, fade(th.accent, 0.3));
            } else if self.hot.as_ref() == Some(&h) {
                p.fill_round(rr, 7.0, th.hover);
            }
            p.text(label, &sf.label, rect(rr.left + 10.0, rr.top, rr.right, rr.bottom), th.text);
            hits.push((rr, h));
            yy += 27.0;
            shown += 1;
        }
        yy - y
    }

    #[allow(clippy::too_many_arguments)]
    fn profiles(&self, p: &Painter, sf: &SFonts, a: &App, x: f32, y: f32, w: f32, hits: &mut Vec<(D2D_RECT_F, Hit)>) -> f32 {
        let th = p.theme;
        let cfg = &a.cfg;
        let mut yy = y;
        p.text("Your looks", &sf.label, rect(x, yy, x + w, yy + 24.0), th.text);
        yy += 28.0;
        // profile pills
        let (mut px, mut py) = (x, yy);
        for (i, pr) in cfg.profiles.iter().enumerate() {
            let on = pr.name == cfg.active_profile;
            let renaming = on && self.focus == Focus::Rename;
            let label = if renaming { self.text.text() } else { pr.name.clone() };
            let pw = (p.width_of(&label, &sf.pill) + 30.0).max(if renaming { 140.0 } else { 0.0 });
            if px + pw > x + w && px > x {
                px = x;
                py += 36.0;
            }
            let r = rect(px, py, px + pw, py + 30.0);
            let h = if renaming { Hit::RenameBox } else { Hit::Profile(i) };
            if renaming {
                p.fill_round(r, 15.0, fade(th.accent, 0.22));
                outline(p, r, 15.0, th.accent, 1.2);
                self.edit_text(p, &sf.pill, &self.text, true, rect(r.left + 14.0, r.top, r.right - 10.0, r.bottom));
            } else {
                p.fill_round(r, 15.0, if on { th.accent } else if self.hot.as_ref() == Some(&h) { th.line } else { th.hover });
                p.text(&label, &sf.pill, r, if on { view::rgba(1.0, 1.0, 1.0, 0.96) } else { th.text });
            }
            hits.push((r, h));
            px += pw + 8.0;
        }
        // actions
        for (g, label, h) in [('\u{E710}', "New", Hit::ProfileNew), ('\u{E8C8}', "Duplicate", Hit::ProfileDup), ('\u{E8AC}', "Rename", Hit::ProfileRename), ('\u{E74D}', "Delete", Hit::ProfileDelete)] {
            if h == Hit::ProfileDelete && cfg.profiles.len() < 2 {
                continue;
            }
            let pw = p.width_of(label, &sf.pill) + 40.0;
            if px + pw > x + w && px > x {
                px = x;
                py += 36.0;
            }
            let r = rect(px, py, px + pw, py + 30.0);
            p.fill_round(r, 15.0, if self.hot.as_ref() == Some(&h) { th.line } else { view::rgba(0.0, 0.0, 0.0, 0.0) });
            outline(p, r, 15.0, th.line, 1.0);
            p.glyph(g, &sf.glyph_small, rect(r.left + 6.0, r.top, r.left + 26.0, r.bottom), th.text2);
            p.text(label, &sf.pill, rect(r.left + 22.0, r.top, r.right - 2.0, r.bottom), th.text2);
            hits.push((r, h));
            px += pw + 8.0;
        }
        yy = py + 44.0;

        // presets
        p.text("Presets — loads that look into the profile above (Ctrl+Z undoes it)", &sf.label, rect(x, yy, x + w, yy + 24.0), th.text);
        yy += 30.0;
        let cols = 3.0;
        let cw = (w - 2.0 * 10.0) / cols;
        for (i, (name, desc, l)) in looks::presets().iter().enumerate() {
            let col = (i % 3) as f32;
            let row = (i / 3) as f32;
            let r = rect(x + col * (cw + 10.0), yy + row * 66.0, x + col * (cw + 10.0) + cw, yy + row * 66.0 + 58.0);
            let h = Hit::Preset(i);
            let same = cfg.looks() == l;
            p.fill_round(r, 12.0, if self.hot.as_ref() == Some(&h) { th.line } else { th.hover });
            if same {
                outline(p, r, 12.0, th.accent, 2.0);
            }
            // a tiny bar in the preset's own shape and tint
            let lm = l.metrics();
            let bh = 14.0;
            let bw = (cw - 24.0) * (lm.width / 960.0).clamp(0.4, 1.0);
            let rad = (lm.bar_radius / lm.bar_h * bh).min(bh / 2.0);
            let tint = if l.pure_black { view::rgba(0.0, 0.0, 0.0, 0.95) } else { fade(if th.dark { view::rgba(1.0, 1.0, 1.0, 1.0) } else { view::rgba(0.0, 0.0, 0.0, 1.0) }, 0.10 + 0.3 * l.frost) };
            let br = rect(r.left + 12.0, r.top + 10.0, r.left + 12.0 + bw, r.top + 10.0 + bh);
            p.fill_round(br, rad, tint);
            if l.show_borders {
                outline(p, br, rad, th.text3, 1.0);
            }
            p.text(name, &sf.pill, rect(r.left + 12.0, r.top + 26.0, r.right - 8.0, r.top + 42.0), th.text);
            p.text(desc, &sf.help, rect(r.left + 12.0, r.top + 41.0, r.right - 8.0, r.bottom), th.text3);
            hits.push((r, h));
        }
        let n = looks::presets().len() as f32;
        yy += (n / cols).ceil() * 66.0 + 8.0;

        // rules
        p.text("Switch by itself", &sf.label, rect(x, yy, x + w, yy + 24.0), th.text);
        p.text(
            if cfg.profile_rules.manual() { "Off: Glare always uses the profile you picked above." } else { "A monitor rule beats battery, battery beats light/dark." },
            &sf.help,
            rect(x, yy + 22.0, x + w, yy + 40.0),
            th.text3,
        );
        yy += 44.0;
        let mon = monitor_of(self.hwnd);
        let r = &cfg.profile_rules;
        let rules: [(u8, String, Option<String>); 4] = [
            (0, "In light mode".into(), r.light.clone()),
            (1, "In dark mode".into(), r.dark.clone()),
            (2, "On battery".into(), r.battery.clone()),
            (3, format!("On this monitor ({})", mon.trim_start_matches("\\\\.\\")), r.monitors.get(&mon).cloned()),
        ];
        let lw = (w * 0.3).min(220.0);
        for (k, name, cur) in rules {
            p.text(&name, &sf.pill, rect(x, yy, x + lw, yy + 28.0), th.text2);
            let mut opts = vec![("".to_string(), "—".to_string())];
            opts.extend(cfg.profiles.iter().map(|p| (p.name.clone(), p.name.clone())));
            let cur_s = cur.unwrap_or_default();
            let ph = self.pills(p, sf, x + lw + 10.0, yy, w - lw - 10.0, &opts, &cur_s, &move |v| Hit::Rule(k, (!v.is_empty()).then(|| v.to_string())), hits);
            yy += ph + 8.0;
        }
        yy - y
    }

    // ------------------------------------------------------------------ input

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| inside(r, x, y)).map(|(_, h)| h.clone())
    }
}

/// Choice values live in `prefs` as &'static str; find the static one for a hit.
fn prefs_static(id: &str, v: &str) -> &'static str {
    if let Some(Item { kind: Kind::Choice { options, .. }, .. }) = prefs::item(id) {
        if let Some(o) = options.iter().find(|o| o.0 == v) {
            return o.0;
        }
    }
    ""
}

fn prefs_swatches() -> &'static [(f32, f32, f32)] {
    &looks::SWATCHES
}

fn monitor_of(h: HWND) -> String {
    unsafe {
        let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut mix = MONITORINFOEXW::default();
        mix.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let _ = GetMonitorInfoW(mon, &mut mix as *mut MONITORINFOEXW as *mut MONITORINFO);
        util::from_wide_buf(&mix.szDevice)
    }
}

fn info_text(what: &str, a: &App) -> String {
    match what {
        "tools" => {
            let yes = |b: bool| if b { "found" } else { "not installed" };
            format!(
                "Everything: {}{}\nWizTree: {}\nGeek Uninstaller: {}\nQuickLook: {}",
                yes(tools::find(tools::Tool::Everything).is_some()),
                if everything::available() { " (running: file names come from it)" } else { "" },
                yes(tools::find(tools::Tool::WizTree).is_some()),
                yes(tools::find(tools::Tool::Geek).is_some()),
                yes(a.quicklook.is_some()),
            )
        }
        "next" => String::new(),
        "version" => format!("Glare {}\n{}", update::version(), qos::describe()),
        "graphics" => {
            let st = guard::state();
            format!("{} · tier {:?}", st.level.label(), a.tier)
        }
        _ => String::new(),
    }
}

fn create_settings_window() -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(settings_wndproc),
            hInstance: hinst.into(),
            lpszClassName: CLASS_S,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: crate::win::appicon::class_icons().0,
            hIconSm: crate::win::appicon::class_icons().1,
            ..Default::default()
        };
        RegisterClassExW(&wc); // fails harmlessly when already registered
        let h = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | WS_EX_APPWINDOW, CLASS_S, w!("Glare Settings"), WS_POPUP | WS_MINIMIZEBOX | WS_SYSMENU, 0, 0, 100, 100, None, None, Some(hinst.into()), None).unwrap_or_default();
        if !h.is_invalid() {
            // not in screen captures, so its live glass never sees itself; a screenshot key with
            // the window focused shows it to captures for that snip (decision 162)
            capture::set_excluded(h, true, false);
            crate::win::appicon::set_window_icons(h);
        }
        h
    }
}

unsafe extern "system" fn settings_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    crate::catch::guarded("settings", || unsafe { settings_message(hwnd, msg, wp, lp) }).unwrap_or(LRESULT(0))
}

unsafe fn settings_message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(a) = app() else { return unsafe { DefWindowProcW(hwnd, msg, wp, lp) } };
    if a.settings.as_ref().map(|s| s.hwnd != hwnd).unwrap_or(true) {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    let scale = a.settings.as_ref().map(|s| s.scale).unwrap_or(1.0);
    let xy = |lp: LPARAM| -> (f32, f32) { (((lp.0 & 0xFFFF) as i16) as f32 / scale, (((lp.0 >> 16) & 0xFFFF) as i16) as f32 / scale) };
    match msg {
        WM_NCHITTEST => {
            // the header strip moves the window (not the close button)
            let mut r = RECT::default();
            unsafe {
                let _ = GetWindowRect(hwnd, &mut r);
            }
            let x = (((lp.0 & 0xFFFF) as i16) as i32 - r.left) as f32 / scale;
            let y = ((((lp.0 >> 16) & 0xFFFF) as i16) as i32 - r.top) as f32 / scale;
            let on_hit = a.settings.as_ref().map(|s| s.hit_at(x, y).is_some()).unwrap_or(false);
            if y < INSET + HEADER - 8.0 && !on_hit && x > INSET + SIDEBAR {
                return LRESULT(HTCAPTION as isize);
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_EXITSIZEMOVE => {
            if let Some(sw) = &mut a.settings {
                if sw.snip.is_none() {
                    sw.grab_backdrop();
                }
                sw.stop_live(); // capture again from the monitor it is on now
            }
            a.settings_sync_live();
            a.settings_render();
            // the preview follows the window to another monitor
            if a.preview {
                a.end_preview();
                a.sync_preview();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = xy(lp);
            unsafe {
                SetCapture(hwnd);
            }
            a.settings_click(x, y);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Some(sw) = &mut a.settings {
                if sw.dragging.take().is_some() {
                    a.settings_render();
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy(lp);
            a.settings_move(x, y);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let d = ((wp.0 >> 16) & 0xFFFF) as i16 as f32;
            if let Some(sw) = &mut a.settings {
                let max = (sw.content_h - (H - HEADER - 2.0 * INSET - 16.0)).max(0.0);
                sw.scroll = (sw.scroll - d / 120.0 * 60.0).clamp(0.0, max);
            }
            a.settings_render();
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if snip::is_snip_key(wp.0 as u16) {
                a.settings_snip_begin();
            }
            if a.settings_key(wp.0 as u16) {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_CHAR => {
            a.settings_char(wp.0 as u32);
            LRESULT(0)
        }
        WM_SYSCHAR => LRESULT(0),
        WM_KEYUP | WM_SYSKEYUP if wp.0 as u16 == VK_SNAPSHOT.0 => {
            // PrtSc often arrives only as a key-up (the shell takes the key-down as its hotkey)
            a.settings_snip_begin();
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        capture::WM_APP_FRAME => {
            a.settings_frame_arrived();
            LRESULT(0)
        }
        WM_SIZE => {
            let min = wp.0 as u32 == SIZE_MINIMIZED;
            if let Some(sw) = &mut a.settings {
                sw.minimized = min;
            }
            a.settings_sync_live();
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_DPICHANGED => {
            crate::win::appicon::set_window_icons(hwnd);
            LRESULT(0)
        }
        WM_TIMER => {
            match wp.0 {
                T_SAVE => {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), T_SAVE);
                    }
                    a.cfg.save();
                }
                T_SNIPS => a.settings_snip_check(),
                T_BLINK => {
                    if let Some(sw) = &mut a.settings {
                        sw.caret_on = !sw.caret_on;
                        let redraw = sw.focus != Focus::None || sw.flash.map(|f| f.1.elapsed() < Duration::from_millis(1800)).unwrap_or(false);
                        if redraw {
                            a.settings_render();
                        }
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let mut r = RECT::default();
            unsafe {
                let _ = GetCursorPos(&mut pt);
                let _ = GetWindowRect(hwnd, &mut r);
            }
            let (x, y) = ((pt.x - r.left) as f32 / scale, (pt.y - r.top) as f32 / scale);
            let h = a.settings.as_ref().and_then(|s| s.hit_at(x, y));
            let cur = match h {
                Some(Hit::Text(_)) | Some(Hit::Search) | Some(Hit::FontFilter) | Some(Hit::RenameBox) | Some(Hit::QuickEdit(_)) => IDC_IBEAM,
                Some(_) => IDC_HAND,
                None => IDC_ARROW,
            };
            unsafe {
                SetCursor(LoadCursorW(None, cur).ok());
            }
            LRESULT(1)
        }
        0x02A3 => {
            // WM_MOUSELEAVE
            if let Some(sw) = &mut a.settings {
                if sw.hot.take().is_some() {
                    a.settings_render();
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xFFFF) as u32 != WA_INACTIVE {
                // Re-read live OS toggles (e.g. Task Manager Startup status) when returning to Settings
                a.settings_render();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            a.close_settings();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

impl App {
    fn settings_move(&mut self, x: f32, y: f32) {
        let Some(sw) = &mut self.settings else { return };
        sw.mouse = (x, y);
        if let Some(d) = sw.dragging.clone() {
            self.settings_drag(&d, x);
            return;
        }
        let h = sw.hit_at(x, y);
        if h != sw.hot {
            sw.hot = h;
            sw.track_mouse();
            self.settings_render();
        }
    }

    /// Slider / colour strip value under x.
    fn settings_drag(&mut self, d: &Hit, x: f32) {
        match d {
            Hit::Slider(id, l, r) => {
                let Some(Item { kind: Kind::Slider { min, max, step, set, .. }, .. }) = prefs::item(id) else { return };
                let f = ((x - l) / (r - l)).clamp(0.0, 1.0);
                let v = prefs::snap(min + f * (max - min), *min, *max, *step);
                let set = *set;
                self.settings_live(|c| set(c, v));
            }
            Hit::ColorSlider(which, ch, l, r) => {
                let f = ((x - l) / (r - l)).clamp(0.0, 1.0);
                let (which, ch) = (*which, *ch);
                let th = self.theme;
                self.settings_live(|c| {
                    let lk = c.looks_mut();
                    let slot = match which {
                        ColorWhich::Accent => &mut lk.accent,
                        ColorWhich::Glow => &mut lk.glow,
                    };
                    let mut hsv = slot.unwrap_or_else(|| if which == ColorWhich::Accent { Hsv::from_rgb(th.accent.r, th.accent.g, th.accent.b) } else { Hsv::from_rgb(th.tint[0], th.tint[1], th.tint[2]) });
                    match ch {
                        0 => hsv.h = f * 360.0,
                        1 => hsv.s = f,
                        _ => hsv.v = f,
                    }
                    *slot = Some(hsv);
                });
            }
            _ => {}
        }
    }

    fn settings_click(&mut self, x: f32, y: f32) {
        let Some(sw) = &mut self.settings else { return };
        let hit = sw.hit_at(x, y);
        // leaving a text field commits it
        let was = sw.focus;
        if !matches!(hit, Some(Hit::Text(_)) | Some(Hit::Search) | Some(Hit::FontFilter) | Some(Hit::RenameBox) | Some(Hit::QuickEdit(_))) && was != Focus::None {
            self.settings_commit_text();
        }
        let Some(sw) = &mut self.settings else { return };
        if !matches!(hit, Some(Hit::Hotkey(_))) {
            sw.capture_hotkey = None;
        }
        if !matches!(hit, Some(Hit::Guard(_)) | Some(Hit::Danger(_))) {
            sw.confirm = None;
        }
        let Some(h) = hit else {
            self.settings_render();
            return;
        };
        match h.clone() {
            Hit::Page(p) => {
                sw.page = p;
                sw.scroll = 0.0;
                sw.search.set("");
                sw.focus = Focus::None;
                self.settings_render();
                self.sync_preview();
            }
            Hit::Close => self.close_settings(),
            Hit::Search => {
                sw.focus = Focus::Search;
                sw.caret_on = true;
                self.settings_render();
            }
            Hit::Undo => self.settings_undo(false),
            Hit::Redo => self.settings_undo(true),
            Hit::Slider(id, ..) => {
                sw.dragging = Some(h.clone());
                sw.kbd = Some(id);
                // one undo point for the whole drag
                self.settings_change(|_| {});
                self.settings_drag(&h, x);
            }
            Hit::ColorSlider(..) => {
                sw.dragging = Some(h.clone());
                self.settings_change(|_| {});
                self.settings_drag(&h, x);
            }
            Hit::Toggle(id) => {
                if let Some(Item { kind: Kind::Toggle { get, set }, .. }) = prefs::item(id) {
                    let (get, set) = (*get, *set);
                    self.settings_change(|c| {
                        let v = get(c);
                        set(c, !v)
                    });
                }
            }
            Hit::Pill(id, v) => {
                if let Some(Item { kind: Kind::Choice { set, .. }, .. }) = prefs::item(id) {
                    let set = *set;
                    self.settings_change(|c| set(c, v));
                }
            }
            Hit::Reset(id) => {
                if let Some(it) = prefs::item(id) {
                    self.settings_change(|c| it.reset(c));
                }
            }
            Hit::Text(id) => {
                if let Some(Item { kind: Kind::Text { get, .. }, .. }) = prefs::item(id) {
                    sw.text.set(&get(&self.cfg));
                    sw.text.select_all();
                    sw.focus = Focus::Text(id);
                    sw.caret_on = true;
                }
                self.settings_render();
            }
            Hit::Hotkey(which) => {
                sw.capture_hotkey = if sw.capture_hotkey == Some(which) { None } else { Some(which) };
                self.settings_render();
            }
            Hit::ColorFollow(which) => self.settings_change(|c| match which {
                ColorWhich::Accent => c.looks_mut().accent = None,
                ColorWhich::Glow => c.looks_mut().glow = None,
            }),
            Hit::Swatch(which, i) => {
                let (r, g, b) = looks::SWATCHES[i];
                let hsv = Hsv::from_rgb(r, g, b);
                self.settings_change(|c| match which {
                    ColorWhich::Accent => c.looks_mut().accent = Some(hsv),
                    ColorWhich::Glow => c.looks_mut().glow = Some(hsv),
                });
            }
            Hit::FontToggle => {
                sw.font_open = !sw.font_open;
                if sw.font_open {
                    sw.focus = Focus::FontFilter;
                    sw.font_filter.set("");
                }
                self.settings_render();
            }
            Hit::FontFilter => {
                sw.focus = Focus::FontFilter;
                self.settings_render();
            }
            Hit::FontPick(name) => {
                sw.font_open = false;
                sw.focus = Focus::None;
                self.settings_change(|c| c.looks_mut().font = name);
            }
            Hit::Profile(i) => {
                if let Some(n) = self.cfg.profiles.get(i).map(|p| p.name.clone()) {
                    self.settings_change(|c| c.active_profile = n);
                }
            }
            Hit::ProfileNew | Hit::ProfileDup => {
                let base = if h == Hit::ProfileNew { "Profile".to_string() } else { format!("{} copy", self.cfg.active_profile) };
                let mut name = base.clone();
                let mut k = 2;
                while self.cfg.profiles.iter().any(|p| p.name == name) {
                    name = format!("{base} {k}");
                    k += 1;
                }
                let looks = if h == Hit::ProfileNew { Looks::default() } else { self.cfg.looks().clone() };
                self.settings_change(|c| {
                    c.profiles.push(Profile { name: name.clone(), looks });
                    c.active_profile = name;
                });
            }
            Hit::ProfileRename => {
                sw.text.set(&self.cfg.active_profile);
                sw.text.select_all();
                sw.focus = Focus::Rename;
                self.settings_render();
            }
            Hit::RenameBox => self.settings_render(),
            Hit::ProfileDelete => {
                if self.cfg.profiles.len() > 1 {
                    let gone = self.cfg.active_profile.clone();
                    self.settings_change(|c| {
                        c.profiles.retain(|p| p.name != gone);
                        c.active_profile = c.profiles[0].name.clone();
                        let r = &mut c.profile_rules;
                        for slot in [&mut r.light, &mut r.dark, &mut r.battery] {
                            if slot.as_deref() == Some(gone.as_str()) {
                                *slot = None;
                            }
                        }
                        r.monitors.retain(|_, v| *v != gone);
                    });
                }
            }
            Hit::Preset(i) => {
                if let Some((_, _, l)) = looks::presets().into_iter().nth(i) {
                    self.settings_change(|c| prefs::apply_preset(c, &l));
                }
            }
            Hit::Rule(k, v) => {
                let mon = monitor_of(sw.hwnd);
                self.settings_change(|c| {
                    let r = &mut c.profile_rules;
                    match k {
                        0 => r.light = v,
                        1 => r.dark = v,
                        2 => r.battery = v,
                        _ => match v {
                            Some(p) => {
                                r.monitors.insert(mon, p);
                            }
                            None => {
                                r.monitors.remove(&mon);
                            }
                        },
                    }
                });
            }
            Hit::Button(id) => self.settings_button(id),
            Hit::Source(name) => self.settings_change(|c| {
                if !c.switches.off_sources.remove(name) {
                    c.switches.off_sources.insert(name.to_string());
                }
            }),
            Hit::Browser(name) => self.settings_change(|c| {
                if !c.switches.off_browsers.remove(name) {
                    c.switches.off_browsers.insert(name.to_string());
                }
            }),
            Hit::Guard(id) => {
                if let Some(Item { kind: Kind::Guard { get, set, .. }, .. }) = prefs::item(id) {
                    let (get, set) = (*get, *set);
                    if !get(&self.cfg) {
                        sw.confirm = None;
                        self.settings_change(|c| set(c, true));
                    } else if sw.confirm == Some(id) {
                        sw.confirm = None;
                        self.settings_change(|c| set(c, false));
                    } else {
                        sw.confirm = Some(id);
                        self.settings_render();
                    }
                }
            }
            Hit::Danger(id) => {
                if sw.confirm == Some(id) {
                    sw.confirm = None;
                    self.settings_forget(id);
                } else {
                    sw.confirm = Some(id);
                    self.settings_render();
                }
            }
            Hit::SystemToggle(id) => {
                if id == "autostart" {
                    let cur = install::autostart_enabled();
                    install::set_autostart(!cur);
                    self.settings_render();
                }
            }
            Hit::QuickEdit(row) => {
                let text = row.and_then(|i| self.cfg.quick_keys.iter().nth(i)).map(|(k, v)| format!("{k} = {v}")).unwrap_or_default();
                sw.text.set(&text);
                sw.text.end(false);
                sw.focus = Focus::QuickKey(row);
                sw.caret_on = true;
                self.settings_render();
            }
            Hit::QuickDel(key) => self.settings_change(|c| {
                c.quick_keys.remove(&key);
            }),
        }
    }

    /// Forget buttons (decision 123): wipes stored data — not undoable, hence the second click.
    fn settings_forget(&mut self, id: &str) {
        match id {
            "forget_learning" => {
                self.store.forget_learning();
                self.hot_cache.invalidate();
            }
            "forget_clips" => {
                for f in self.store.prune_clips(-1, 0) {
                    let _ = std::fs::remove_file(f);
                }
            }
            "forget_imported" => {
                self.store.forget_imported_history();
                self.hot_cache.invalidate();
            }
            "forget_searches" => {
                self.store.clear_history();
                self.last_query.clear();
                self.hot_cache.invalidate();
            }
            _ => {}
        }
        system::notify(self.hwnd, "Glare", "Forgotten.");
        self.settings_render();
    }

    fn settings_button(&mut self, id: &str) {
        match id {
            "check_update" => spawn_update_check(self.hwnd, true),
            "rebuild_index" => {
                self.rebuild_local_index();
                system::notify(self.hwnd, "Glare", "Refreshing local index in the background.");
            }
            "try_full" => {
                guard::reset();
                self.apply_level();
                system::notify(self.hwnd, "Glare", "Full glass is back on. If Glare crashes again it steps down by itself.");
            }
            "open_log" => {
                util::shell_open(&config::data_dir().join("glare.log").to_string_lossy(), None, None);
            }
            "crash_folder" => {
                util::shell_open(&crash::dir().to_string_lossy(), None, None);
            }
            "open_file" => {
                self.cfg.save();
                util::shell_open(&Config::path().to_string_lossy(), None, None);
            }
            "reset_all" => {
                let positions = self.cfg.positions.clone();
                self.settings_change(|c| {
                    *c = Config::default();
                    c.positions = positions;
                });
            }
            _ => {}
        }
        self.settings_render();
    }

    /// Enter / leaving the field: write what was typed into the setting (or rename the profile).
    fn settings_commit_text(&mut self) {
        let Some(sw) = &mut self.settings else { return };
        let focus = std::mem::replace(&mut sw.focus, Focus::None);
        let text = sw.text.text();
        match focus {
            Focus::Text(id) => {
                if let Some(Item { kind: Kind::Text { get, set }, .. }) = prefs::item(id) {
                    let (get, set) = (*get, *set);
                    if get(&self.cfg) != text {
                        self.settings_change(|c| set(c, &text));
                    }
                }
            }
            Focus::QuickKey(row) => {
                // "key = url"; an emptied row deletes the key
                let old = row.and_then(|i| self.cfg.quick_keys.keys().nth(i).cloned());
                let parsed = text.split_once('=').map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string())).filter(|(k, v)| !k.is_empty() && !k.contains(' ') && !v.is_empty());
                match (old, parsed) {
                    (old, Some((k, v))) => {
                        if self.cfg.quick_keys.get(&k) != Some(&v) || old.as_deref() != Some(k.as_str()) {
                            self.settings_change(|c| {
                                if let Some(o) = old {
                                    c.quick_keys.remove(&o);
                                }
                                c.quick_keys.insert(k, v);
                            });
                        }
                    }
                    (Some(o), None) if text.trim().is_empty() => self.settings_change(|c| {
                        c.quick_keys.remove(&o);
                    }),
                    _ => {}
                }
            }
            Focus::Rename => {
                let new = text.trim().to_string();
                let old = self.cfg.active_profile.clone();
                if !new.is_empty() && new != old && !self.cfg.profiles.iter().any(|p| p.name == new) {
                    self.settings_change(|c| {
                        for p in c.profiles.iter_mut().filter(|p| p.name == old) {
                            p.name = new.clone();
                        }
                        c.active_profile = new.clone();
                        let r = &mut c.profile_rules;
                        for slot in [&mut r.light, &mut r.dark, &mut r.battery] {
                            if slot.as_deref() == Some(old.as_str()) {
                                *slot = Some(new.clone());
                            }
                        }
                        for v in r.monitors.values_mut() {
                            if *v == old {
                                *v = new.clone();
                            }
                        }
                    });
                }
            }
            _ => {}
        }
        self.settings_render();
    }

    fn settings_key(&mut self, vk: u16) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
        let win = unsafe { GetKeyState(VK_LWIN.0 as i32) < 0 || GetKeyState(VK_RWIN.0 as i32) < 0 };
        let Some(sw) = &mut self.settings else { return false };
        // capturing a new hotkey: the next real key with at least one modifier
        if let Some(which) = sw.capture_hotkey {
            if vk == VK_ESCAPE.0 {
                sw.capture_hotkey = None;
                self.settings_render();
                return true;
            }
            if let Some(k) = key_name(vk) {
                let mut parts = Vec::new();
                if ctrl {
                    parts.push("Ctrl");
                }
                if alt {
                    parts.push("Alt");
                }
                if shift {
                    parts.push("Shift");
                }
                if win {
                    parts.push("Win");
                }
                if !parts.is_empty() || k.starts_with('F') {
                    let s = format!("{}{}{}", parts.join("+"), if parts.is_empty() { "" } else { "+" }, k);
                    sw.capture_hotkey = None;
                    self.settings_change(|c| if which == 0 { c.hotkey = s } else { c.fallback_hotkey = s });
                }
            }
            return true;
        }
        if ctrl && vk == 0x5A {
            self.settings_undo(shift);
            return true;
        }
        if ctrl && vk == 0x59 {
            self.settings_undo(true);
            return true;
        }
        if ctrl && vk == 0x46 {
            sw.focus = Focus::Search;
            sw.search.select_all();
            self.settings_render();
            return true;
        }
        let editing = sw.focus != Focus::None;
        if editing {
            let e = match sw.focus {
                Focus::Search => &mut sw.search,
                Focus::FontFilter => &mut sw.font_filter,
                _ => &mut sw.text,
            };
            match VIRTUAL_KEY(vk) {
                VK_LEFT => e.left(ctrl, shift),
                VK_RIGHT => e.right(ctrl, shift),
                VK_HOME => e.home(shift),
                VK_END => e.end(shift),
                VK_BACK => e.backspace(ctrl),
                VK_DELETE => e.delete(ctrl),
                k if ctrl && k.0 == 0x41 => e.select_all(),
                k if ctrl && k.0 == 0x56 => {
                    if let Some(t) = util::get_clipboard_text() {
                        e.insert(t.lines().next().unwrap_or(""));
                    }
                }
                VK_RETURN => {
                    if matches!(sw.focus, Focus::Text(_) | Focus::Rename | Focus::QuickKey(_)) {
                        self.settings_commit_text();
                        return true;
                    }
                    if sw.focus == Focus::FontFilter {
                        // Enter picks the first matching font
                        let f = sw.font_filter.text().to_lowercase();
                        if let Some(name) = sw.font_list.iter().find(|n| n.to_lowercase().contains(&f)).cloned() {
                            sw.font_open = false;
                            sw.focus = Focus::None;
                            self.settings_change(|c| c.looks_mut().font = name);
                        }
                        return true;
                    }
                }
                VK_ESCAPE => {
                    if sw.focus == Focus::Search && !sw.search.is_empty() {
                        sw.search.set("");
                    } else {
                        sw.focus = Focus::None;
                        sw.font_open = false;
                    }
                    self.settings_render();
                    self.sync_preview();
                    return true;
                }
                _ => return false,
            }
            self.settings_render();
            self.sync_preview();
            return true;
        }
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => {
                self.close_settings();
                true
            }
            VK_LEFT | VK_RIGHT => {
                // nudge the last slider you touched (Shift: ×10)
                let Some(id) = sw.kbd else { return false };
                if let Some(Item { kind: Kind::Slider { min, max, step, get, set, .. }, .. }) = prefs::item(id) {
                    let d = if vk == VK_LEFT.0 { -step } else { *step } * if shift { 10.0 } else { 1.0 };
                    let (min, max, step, get, set) = (*min, *max, *step, *get, *set);
                    self.settings_change(|c| {
                        let v = prefs::snap(get(c) + d, min, max, step);
                        set(c, v)
                    });
                }
                true
            }
            _ => false,
        }
    }

    fn settings_char(&mut self, c: u32) {
        let Some(sw) = &mut self.settings else { return };
        if sw.capture_hotkey.is_some() {
            return;
        }
        let Some(ch) = char::from_u32(c) else { return };
        if ch.is_control() {
            return;
        }
        // typing with nothing focused searches the settings
        if sw.focus == Focus::None {
            sw.focus = Focus::Search;
        }
        let e = match sw.focus {
            Focus::Search => &mut sw.search,
            Focus::FontFilter => &mut sw.font_filter,
            _ => &mut sw.text,
        };
        e.insert(&ch.to_string());
        if sw.focus == Focus::Search {
            sw.scroll = 0.0;
        }
        sw.caret_on = true;
        self.settings_render();
        self.sync_preview();
    }
}

impl SettingsWin {
    fn track_mouse(&self) {
        let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
        unsafe {
            let _ = TrackMouseEvent(&mut tme);
        }
    }
}
