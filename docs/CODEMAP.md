# Glare — code map (what is where, and how it works)

**Read this first before changing Glare.** It describes the code as it is on `main` (0.13 =
sharp logo & screenshots, 2026-12-12; 0.12 = Quiet Start, Hover Highlight, updates that install; first written
from `b1b8b60`, 0.5.11). Every later change adds a line to the
change log at the bottom and updates the section it touched, so this file always matches `main`.

Companion documents (grill-with-docs style):
- `GLOSSARY.md` — root domain glossary (strictly domain terms, no implementation details).
- `docs/CONTEXT.md` — glossary + every decision the owner made (numbered rows, `Qn` = grilling question).
- `docs/adr/000N-*.md` — the big, hard-to-reverse decisions with their reasons (0007 Local Index, 0008 Emergency Fallback).
- This file — the *code*: which file does what, how data flows, where to change things.

Rule of the project: **ask the owner before building**. New requests are grilled one question at a
time, each answer becomes a row in CONTEXT.md (or an ADR), and only then is code written.

---

## 1. Shape of the project

```
Cargo.toml            one crate "glare" (lib + bin), Rust 2021, windows-rs 0.62
build.rs              embeds assets/glare.rc (icon + manifest: per-monitor DPI v2, asInvoker) on Windows only
src/main.rs           calls glare::ui::app::run() (Windows); prints a note elsewhere
src/lib.rs            modules; search/config/looks/prefs/switches/adapt/catch/symtab are platform-free → `cargo test` runs anywhere
src/search/           the search core (pure Rust, unit-tested)
src/win/              Windows integration: providers, actions, shell, system, network
src/ui/               the native renderer, window, event loop, animations, crash safety
src/adapt.rs          graphics levels Full → Snapshot → Lite → Software (ADR 0005)
src/catch.rs          `guarded(area, f)`: contain a panic in one part (ADR 0006)
src/config.rs         settings.json model + defaults, profiles, migration of ≤ 0.6 files
src/looks.rs          one complete look (`Looks`), its `Metrics`, animations math, profiles, rules, presets
src/switches.rs       function settings (feature + protective switches, Advanced numbers), read anywhere via `switches::with`
src/prefs.rs          every setting as data (page/section/label/help/get/set), settings search, `settings blur` bar rows
src/symtab.rs         reads the symbol table appended to Glare.exe (crash reports)
tools/symtab/         CI tool: glare.pdb → compact symbol table appended to the exe
tools/icongen/        run by hand: assets/glare.svg (+ glare-small.svg ≤ 24 px) → assets/glare.ico, 19 sizes (decision 158)
resources/            words_en.txt / words_bg.txt (Tab completion, include_str!'d into the exe)
assets/               glare.svg (master logo, also drawn on the About page), glare-small.svg, glare.ico (generated,
                      committed), glare.rc, glare.manifest
.github/workflows/build.yml   the only build/release pipeline (see §9)
```

Release profile: `opt-level=3`, `lto="fat"`, `codegen-units=1`, `panic="unwind"` (needed by
`catch`), `debug="line-tables-only"` (into the PDB, not the exe).

Dependencies are deliberately few: `rusqlite` (bundled SQLite), `serde`/`serde_json`, `parking_lot`,
`crossbeam-channel`, `num-*` (exact calculator), `windows`/`windows-core`/`windows-numerics`.
No UI framework, no async runtime, no HTTP crate (WinHTTP is used).

---

## 2. Process lifecycle — `src/ui/app.rs::run()` (line ~255)

1. Per-monitor DPI v2, COM STA, `qos::ui()` on the UI thread, parse args (`--selftest=`, `--showtest`, `--crashtest`,
   `--startup` (the Run key: sign-in launch), `--background` (tray only: Start menu shortcut, older Run entries),
   `--show`, `--recovered=<pid>`). `quiet::Steps` starts timing the start (decision 146).
2. `guard::install` — panic hook + unhandled-exception filter + graphics breadcrumbs.
3. Install/handoff (`win::install`): a new Glare.exe asks the running one to quit
   (`WM_APP_QUIT`), copies itself to `%LOCALAPPDATA%\Programs\Glare`, Start menu shortcut; `ensure_startup_registered`
   rewrites an old `--background` Run entry to `--startup` (Task Manager's on/off kept).
   Single-instance lock. A second `--startup`/`--background` copy does one `find_glare_window`, posts `WM_APP_SHOW`
   (wParam 1: ignored in the running copy's first minute) and exits at once — no waiting, no ping (decision 145).
   Any other second start posts `WM_APP_SHOW`; it replaces the running copy only when that one is really hung
   (≥ 30 s old, no answer for ~6 s, decision 142).
4. **Quiet Start?** `quiet::is_quiet_launch`: `--startup`, or `--background` less than 3 min after Windows started
   (never in tests, `--show` or a crash restart). Decisions 143–154.
5. `Config::load()` (§7), `Store::open(%LOCALAPPDATA%\Glare\glare.db)`.
6. Build the `Engine` and add providers (order matters only for ties):
   Apps, Settings, Recent, Files, Quick, Clipboard, Command, AiRow, Live, Browser, then
   `add_windows_providers(.., deferred = true)` (Everything, programs/uninstall, services, devices, sysinfo, terminal, tools).
   The snapshot providers are made with `deferred()`: empty, no disk read, no refresh thread (decision 153).
   `engine.use_threads(qos::search_helpers(), search_thread_init)` only records the count: the helper threads start on
   the first `search_fast` (decision 154, §3).
7. `create_window()` — `WS_POPUP`, `WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`
   (no taskbar button, drawn only through DirectComposition). **Not** excluded from screen captures since 0.13
   (decision 160): Win+Shift+S, PrtSc, ShareX, OBS see the bar.
8. Workers (all idle until asked): `running::start` (`glare-windows`, open-window snapshots), `spawn_vsync`
   (`glare-vsync`, animation pacing), `spawn_search_worker` (thread `glare-search`), `spawn_icon_worker`
   (`glare-icons`), `glare-peek`, clipboard listener, PowerShell runner. `log(qos::describe())` writes the CPU layout.
9. Tray icon, hotkey (`register_hotkey`, fallback `Ctrl+Alt+Space` + retry timer `T_HOTKEY`), reminder/AI timers.
10. **Graphics are never created on the UI thread at start** (the 2026-12-09 log showed the driver blocking it for
    28 s at sign-in, decision 143). Normal start: `request_gfx()` builds them on `glare-gfx`; a bar that should open
    at once waits for them (`show_when_ready`, `T_GFXWAIT` 2 s, then plain). Quiet Start: the warm-up builds them.
    Either way `quiet::build_and_post` → `WM_APP_GFX` → `on_gfx_built` / `adopt_built_gfx` (fonts, `measure_pc`,
    tier). Failure → Emergency Fallback (ADR 0008).
11. `quiet::spawn_warmup` — **one** thread `glare-warmup` (COM STA, `lower_thread_io_priority` = EcoQoS + background
    CPU/disk/memory priority). Quiet Start first waits in `wait_until_settled` (≥ 60 s since start, then 5 s in a row
    under 25 % CPU via `GetSystemTimes`, 5 min at the latest). Then one task at a time, each timed: Boot Snapshots →
    graphics (+ `capture::request_borderless`) → apps (`refresh_blocking`, known exes, UserAssist/typed imports,
    `store.maintenance`) → settings → programs → terminal → recent → browsers → Local File Index (`build_blocking`) →
    system info for crash reports + clipboard prune → Hot Cache (`hot_warm_now`, once) → prewarm top apps
    (`prewarm::warm_now`). Then `WARMED`, `WM_APP_RELOAD`, `WM_APP_WARMED` (→ `on_warmed`: update check now, then
    `T_UPDATE` on its schedule) and one `warm-up after N s: …` line in glare.log.
12. `startup (…): lock · config · providers · window · tray+hotkey · total` line in glare.log, then the message loop.
    `wndproc` → `catch::guarded("window", handle_message)` so one bad message can't kill the app.

Global state: one `App` struct behind `static mut APP` (UI thread only). Workers talk to it only by
channels + `PostMessageW(WM_APP_*)`.

### Window messages / timers (top of app.rs)
| id | meaning |
|---|---|
| `WM_APP_SHOW` | open the bar (hotkey, second instance, Start menu) |
| `WM_APP_FRAME` (capture.rs) | goes to the **settings window**: a live-capture frame arrived; `settings_frame_arrived` sets `SETTINGS_FRAME` + unparks `glare-vsync`; the next `WM_APP_TICK` applies it (`apply_settings_frame`). The bar has no live capture since 0.13 |
| `WM_APP_RESULTS` | search worker posted results |
| `WM_APP_ICON` | icon worker posted pixels (or skipped stale generation) |
| `WM_APP_PEEK` (WM_APP+11) | off-UI-thread `glare-peek` worker finished building Peek / preview pane metadata |
| `WM_APP_HOTCACHE` (WM_APP+12) | `glare-hotcache` / the warm-up finished warming frequent queries; UI queues low-priority icon preloads |
| `quiet::WM_APP_GFX` (WM_APP+13) | graphics built off the UI thread are waiting in `GFX_SLOT`: adopt now, or at the next open while the plain bar is on screen |
| `quiet::WM_APP_WARMED` (WM_APP+14) | the warm-up finished: update check + `T_UPDATE` schedule |
| `WM_APP_TRAY`, `WM_APP_RELOAD`, `WM_APP_UPDATE`, `WM_APP_REPORT`, `WM_APP_QUIT` | tray, app/index list reloaded, update found, crash report ready, quit |
| `WM_APP_TICK` (WM_APP+10) | one animation frame, posted by `glare-vsync` once per monitor refresh (coalesced by `TICK_QUEUED`) while the bar animates or a settings-window frame waits |
| `T_ANIM` | 8 ms animation tick only when the vsync thread couldn't start; otherwise a 50 ms safety net that ticks only if no frame came for 40 ms |
| `T_SNIP` (250 ms) | only while **Snipping** (a screenshot tool took focus from the bar): `check_snipping` keeps the bar open while the tool is in front, ends on the bar regaining focus, hides when anything else is in front (decision 161) |
| `TaskbarCreated` (registered) | Explorer rebuilt the taskbar: `add_tray_icon` again, at the new size |
| `T_CARET` (530 ms) | caret blink |
| `T_TRIM` | 1.5 s after hide: drop big thumbnails only |
| `T_FOCUS` (250 ms) | only while the bar is open *without* keyboard focus (`take_focus` failed): `check_focus` hides it when the foreground window changes, or after 8 s unless the mouse is on it |
| `T_ENTER` (1500 ms) | Committed Enter (Smart Wait) timeout: executes whatever current result is available if slow providers haven't finished |
| `quiet::T_GFXWAIT` (2 s) | a normal start that should open the bar gave up waiting for the glass: open plain |
| `updating::T_AUTOUPDATE` (20 s) | an update waits for Glare to be idle, then installs |
| `T_REMIND`, `T_AI`, `T_UPDATE`, `T_HOTKEY`, `T_SHOWTEST` | reminders, AI idle stop, update check (set by `on_warmed`), hotkey retry, CI show test (step 0 waits while the glass is being built) |

---

## 3. Open → type → results → Enter (the hot path)

### Open — `App::show()` → `show_inner()`
- **Safe Open**: `show()` runs `show_inner()` inside `catch::guarded("show")`. A bug while opening is
  contained (report + "Something in Glare failed" notification, Glare stays in the tray) and the bar
  opens anyway: `safe_show` 1 = `Looks::default()`, 2 = plain Emergency Fallback (no gfx). Any
  setting change (`settings_applied`, tray "Reload settings") → `clear_safe_show()` back to 0.
- **Look first** (Version D): `pick_monitor()` (Looks → Position → Opens on: mouse / active
  program / main; the settings window's monitor in preview), then `looks::choose(profiles, active,
  rules, dark, on_battery(), monitor name)` → `apply_looks` if it differs. In preview the edited
  profile is used. `bar_position()` = top-left corner (preview), the dragged spot for this monitor
  (`cfg.positions`), or centred at `look.top`.
- Remembers the foreground window (`prev_foreground`, for clipboard paste-back).
- **Before the warm-up** (`!quiet::warmed()`): no browser/recent/app refreshes on open; `load_snapshots()` reads the
  Boot Snapshots once on a short-lived `glare-snapshots` thread, then posts `WM_APP_RELOAD` (decision 153).
- **Graphics**: `adopt_built_gfx()` first (graphics built off the UI thread); still none and `quiet::gfx_pending()` →
  `request_gfx()` + `enter_fallback()`: this open is the plain Emergency Fallback bar, the next has the glass
  (decision 150). After that, `ensure_gfx` as before (resize; synchronous rebuild after a device loss).
- **Position**: monitor under the mouse (`MonitorFromPoint(GetCursorPos)`), DPI of that monitor,
  horizontally centred in its work area, top at **20 % of the work-area height** minus `MARGIN`.
  Window is always the *full* size (`view::window_size_dip()` = 792 × 572 DIP); what you see is
  clipped by `update_region()` (a GDI round-rect region around bar + panel).
- GDI snapshot of what's behind (`capture::Snap::grab`) → `upload_backdrop` → `blur_backdrop`,
  before the window is visible: the bar's **Frozen Glass**, its only glass since 0.13. `regrab_backdrop` (reopen,
  resize) hides the visible bar from captures for that one grab (`capture::set_excluded` + `DwmFlush`), never
  while Snipping (decision 160).
- Resets the editor/results/springs (opens as the bar alone, decision 33).
- Stores `mon`/`mon_origin`. No live capture for the bar (0.13, decision 160).
- `running::refresh()` — background snapshot of open windows for switch-to-app.
- `open_s` spring 0.94 → 1.0 + fade, applied as a **DirectComposition transform** (`gfx.set_visual`)
  so the pop-in costs no redraw.
- `take_focus()`: `SetForegroundWindow`; if Windows refuses, one `AttachThreadInput` retry; still unfocused →
  `unfocused` + `T_FOCUS` (not in `--showtest`). A second Glare.exe calls `AllowSetForegroundWindow(pid)` before
  posting `WM_APP_SHOW`. Then caret timer, `search()` with the empty text.

### Hide — `hide()` / `finish_hide()`
Ends Snipping, 140 ms shrink + fade (`tick_anim`), then `SW_HIDE`. No working-set trim.

### Screenshots — `src/ui/snip.rs` (decisions 160–162)
`WM_ACTIVATE` (inactive, after the 200 ms grace) → `screenshot_starting()` = `snip::tool_in_front()` (foreground
exe is ScreenClippingHost / SnippingTool / ScreenSketch / ShareX / Greenshot / Lightshot, via
`running::exe_of_window`) or a screenshot key in the bar in the last 3 s (`snip_keys`, set by `snip::is_snip_key`:
Win+Shift pair, PrtSc down/up, Alt+PrtSc) → `start_snipping` (stay open, `T_SNIP`) instead of `hide()`.
`check_focus` (unfocused open) does the same. The bar is in captures anyway; Snipping only keeps it open.

### Typing — `key_down`, `char_input`, `edited()`
`WM_KEYDOWN` sets `key_repeat` from lParam bit 30 (held key); `WM_KEYUP` clears it and resets the
scroll spring.
`ui/editor.rs` is the text model (chars, caret, selection, word jumps). Every edit calls `search()`.

### Search — `App::search()` + `spawn_search_worker()` (~1020)
- UI thread: cancels the previous request (`AtomicBool`), bumps `gen`, sends `SearchReq`.
- Worker: drains to the newest request, `Query::parse` (prefixes like `docs:`, `command:`, `ai:`,
  filter Ctrl+1–4).
  1. **fast pass**: `engine.search_fast(q)` — the accepting non-slow providers are dealt
     round-robin over the worker + its helper pool (`search/pool.rs`, persistent threads, 0–3 of
     them by `qos::search_helpers()`, started by the first `search_fast`, decision 154), results put back in provider order (identical ranking to one
     thread; unit test `parallel_fast_pass_matches_one_thread`) → `engine.rank` → post.
  2. **slow pass** (index, Everything, network): waits 110 ms of no typing (debounce), then
     `engine.search(q, slow=true)` — slow providers **in parallel with `std::thread::scope`** when the
     PC has ≥ 4 threads — merged with fast results, ranked, posted again.
- Ghost completion (`search/complete.rs`) and inline math answer are computed here.
- **QoS** (`win/qos.rs`, decision 65): worker, helpers and slow-pass threads call
  `search_thread_init` = COM MTA + `qos::interactive()` (power throttling off = high QoS, selected
  CPU sets = the highest `EfficiencyClass` cores on hybrid CPUs, priority above normal). UI and vsync
  threads: `qos::ui()` (same, normal priority). Background threads (`util::lower_thread_io_priority`
  callers: prewarm, browsers, settings index; plus the app-list/import thread and the update
  check): `qos::background()` = EcoQoS. One core type (Ryzen): no CPU sets, QoS only.

### Ranking — `search/engine.rs::rank`
De-dup by key → learning boost (`Store::boost`, per-prefix picks with 30-day half-life) → Top Hit →
explicit commands beat learned guesses (decision 52) → section order (`Category::order`) and caps.
Matching itself: `search/matcher.rs` (exact > prefix > word start > initials > substring > fuzzy).

### Results arrive — `on_results()` (~1719)
Keeps only the newest `gen`; builds `lines` (`view::lines`: headers + rows); new rows get a
staggered birth time (22 ms apart, max 8); keeps selection on the same key if the user navigated;
`retarget()`; requests icons; prewarms the Top Hit if `final_score ≥ 0.85`.

### Enter — `execute()` → `execute_result()` (~2264 / 2289) → `win/actions.rs::execute`
- Confirm rows (`r.confirm`) need a second Enter.
- `record_pick` (learning), add to history, `hide()`, then run the `Action`.
- **Apps** (decision 62): if `cfg.switch_to_open` and no Ctrl/Shift and the row isn't Ctrl+K's
  `menu:new`: `running::find(parsing, exe)` → `running::activate(hwnd)` right after `hide()` starts
  the close animation. Otherwise `Action::LaunchApp` → `shell_open("shell:AppsFolder\\<parsing>")`
  (admin: `runas` on the exe). Shift+Enter = always new. `find` returns None for terminals (`is_terminal`), so they
  always open new (decision 165); `shell_open` calls `environ::refresh` first, so the app gets today's PATH (164).
- `win/running.rs`: snapshot of Alt+Tab-eligible windows (visible, not cloaked, not tool/owned,
  titled; Glare, desktop and taskbar excluded) in Z-order with exe + AUMIDs (window property,
  packaged process, Store-app CoreWindow child). `prefetch` resolves the exe behind AUMID-only Start
  entries (`System.Link.TargetParsingPath`) while you type (`on_results`, top 4 rows). `pick` =
  first non-minimised match (most recently used), else a minimised one; snapshot older than 2 s is
  retaken. `activate` = `ShowWindowAsync(SW_RESTORE)` if minimised + `SetForegroundWindow`
  (fallback `SwitchToThisWindow`).
- Ctrl+Enter: reveal in Explorer; Ctrl+Shift+Enter: run as admin; `Action::Do` → `win/ops.rs` on a
  background thread.

---

## 4. Rendering — `src/ui/gfx.rs`, `shaders.hlsl`, `view.rs`

- **gfx.rs**: one D3D11 device (`SetMultithreadProtected(TRUE)`, ADR 0005), a premultiplied-alpha
  composition swap chain on a DirectComposition visual, Direct2D device context + DirectWrite on the
  same back buffer. Backdrop textures (sharp + blurred, half/quarter res by tier) created once.
  `set_visual(opacity, scale, cx, cy)` = the compositor transform used by open/close.
- **shaders.hlsl**: `BlurPS` (separable 17-tap Gaussian via 9 bilinear taps), `GlassPS` (rounded-rect
  SDF for bar and panel: refraction at the edges, chromatic fringe (Full only), tint, specular rim,
  soft shadow, optional border).
- **`App::glass_consts()`** (~1986) is *where every glass parameter is decided*:
  - bar / panel radius from the look's metrics,
  - tint alpha from `look.frost` (dark: 0.05 + 0.6·t, light: 0.12 + 0.62·t, AMOLED 0.93),
  - refraction = `look.refraction`, bezel = 22 DIP, rim 0.55 (dark) / 0.8 (light) × `rim_light / 0.7`,
  - `quality.yzw` = mouse position + on, for "light follows the cursor" (shader turns the key light towards it),
  - blur mix 0.55 + 0.45·t, shadow 0.38/0.18 alpha, 26 DIP, saturation 1.25,
  - `show_borders`, dark flag, quality (Full = 3 taps).
  Blur radius comes from `look.blur / 14.0` (`regrab_backdrop`, `on_frame`).
- **view.rs**: sizes come from `view::m()` (a thread-local `looks::Metrics`, set by
  `set_metrics`): margin, width, bar_h, gap, list_h, row_h, answer_h, header_h, icon, chip, pad,
  footer_h, bar/panel/selection radius, bar/list text size (defaults = 0.6's constants). The bar's
  text line is centred with `text_top()`. `Theme::for_looks(look, windows_dark, win_accent)`,
  `Fonts::new(dw, family)` / `with_metrics`, `font_families(dw)` (font picker),
  `draw()` → bar (text, caret, ghost, inline answer, selection echo, 4 category chips) + `draw_list`
  (selection highlight, rows, icons, headers) / stream view (PowerShell, AI chat) / Peek card / footer.
  Returns a `HitMap` for mouse hit-testing.
- **`App::render()`**: only when something changed; snaps panel height to whole pixels,
  draws glass, then Direct2D, `present_nowait` (`DXGI_PRESENT_DO_NOT_WAIT`: never blocks the UI thread; a frame the
  swap chain can't take sets `needs_render` and is drawn on the next tick), `update_region`. Clears `needs_render`. GPU loss → `on_gpu_error` → rebuild / step down.

### Looks → the bar — `App::apply_looks(Looks)` (Version D)
Sets `view::set_metrics(look.metrics())` (all sizes), rebuilds `Fonts::new(dw, font)` when sizes or
font change, `Theme::for_looks` (appearance, accent/glow, AMOLED), retunes every spring from
`look.anim.spring(anim, design response, design damping)`, recomputes the tier when Smoothness
changes (`tier_for`, from the one-time `measure_pc`), and if the bar is visible resizes it
(`resize_visible`), regrabs the backdrop (`regrab_backdrop`) and redraws. `anim_on(anim)` = Windows
animations on && the look's master switch && that animation. Tiers: **Full / Balanced / Lite**
(Balanced = live glass + cheaper blur + 1 tap).
`self.anim` = `look.motion()`: the look's animations adjusted by **Era motion**; every animation
check/duration reads `self.anim`, never `look.anim` directly.

### Layouts and eras (Version D2)
`Metrics.layout` 0 = one column, 1 = List + preview, 2 = Classic; `Metrics.era` 0 none, 1 Tahoe,
2 Big Sur, 3 Yosemite, 4 Leopard, 5 Tiger; `Metrics.split` = the List's share in layout 1.
- **List + preview**: `view::draw` splits the panel at `split`, `draw_list` on the left, divider,
  `draw_pane` on the right from `Frame.pane`. `App.pane` (a `Peek`) is filled by `update_pane`
  (same `build_peek` as Peek), scheduled by `retarget` → `schedule_pane` → `T_PANE` (60 ms debounce);
  big pictures are capped at ~24 while open. With results the panel is at least 300 px tall.
- **Classic**: `view::lines` adds no header lines; `draw_list` draws each category name once in a
  left column (`sub_right`, right-aligned) and the rows right of it. `bar_position` anchors it to the
  top-right corner; dragged spots use `position_key` = `<monitor>|top-right`.
- **Tiger**: `view::draw` paints the glossy Aqua band (`Painter::fill_gradient`) and a white field.
- **Era glass** (`look.glass_era()`): `glass_consts` drops refraction and the chromatic taps for the
  pre-Tahoe eras and scales the rim; Leopard/Tiger raise the tint; `blur_spread()` is 0 for Tiger.

### Animations — `src/ui/anim.rs` + springs in `App`
`Spring { response, damping }`, sub-stepped at 240 Hz so it's frame-rate independent.
Springs created in `run()` (~line 398):

| spring | response s | damping | animates |
|---|---|---|---|
| `open_s` | 0.36 | 0.68 | pop-in scale (compositor) |
| `panel` | 0.34 | 0.86 | List height |
| `sel_y` / `sel_h` | 0.22 | 0.88 / 0.9 | selection highlight position/height (content coordinates) |
| `scroll` | 0.28 | 1.0 | list scroll offset |
| `chips` | 0.24 | 1.0 | category buttons fade on hover (decision 34) |
| `echo_t` | 0.20 | 1.0 | bar text cross-fade (selection echo) |
| `content` | 0.22 | 1.0 | list ↔ output/peek fade |

Plus: row birth fade+slide (220 ms, `ease_out`), close 140 ms. Windows "Animation effects" off →
everything jumps (`self.motion`).
**What a tick draws** (0.10, decision 132): `start_anim` = `needs_render = true` + `ensure_ticking` (ticks without a
redraw request). `tick_anim` applies a waiting live frame, steps the springs and calls `render()` only if
`needs_render`, a row fade changed, or `inner_state()` (panel, selection, scroll, chips, echo, content springs)
changed — the pop-in/close transform alone never redraws. It stops when nothing moves and nothing is pending.
**Live frames** (decisions 131, 162 — the settings window only since 0.13): `capture::Live` sets `MinUpdateInterval`
33 ms and dirty-region mode `ReportOnly` (24H2+, ignored elsewhere); `Live::latest(&behind)` drains all waiting frames
and returns None when none of their dirty rectangles touches the window's rectangle (monitor coordinates), so changes
elsewhere cost nothing. Each `Live` has its own `pending` flag (one `WM_APP_FRAME` in flight).
**Pacing** (decision 68): `start_anim` sets `ANIM_WANTED` (or a settings frame sets `settings_win::SETTINGS_FRAME`),
stores the bar's (settings window's) centre in `VSYNC_AT` and unparks `glare-vsync`, which waits on `IDXGIOutput::WaitForVBlank` of the monitor under the bar
(outputs re-enumerated when `VSYNC_EPOCH` changes on `WM_DISPLAYCHANGE`), never faster than 3.5 ms
(8 ms without an output), and posts `WM_APP_TICK`. `stop_anim` clears the flag (thread parks).
`Spring::retune(response, damping)` changes a spring's speed without a jump.

### Selection & scrolling — `move_sel()` (~2178), `retarget()` (~1790), `ensure_visible()` (~2245)
Arrow key → `selected ± 1` → `retarget`. Drawing (`view::draw_list`): text at
`list_top − scroll.v + y`, highlight at `list_top − scroll.v + sel_y.v`.
**Locked + glide** (decision 68, fixes "highlight falls behind"): `retarget` runs `ensure_visible`
*first*; if the scroll target moved or the scroll spring is still moving, `sel_y`/`sel_h` are
**set** to the row (highlight and text then share one spring, `scroll`, and move as one piece);
only when nothing scrolls does `sel_y` glide (`to`). While a key is held (`key_repeat`),
`move_sel` retunes `scroll` to 0.07 s (`SCROLL_RESPONSE_HELD`, normal `SCROLL_RESPONSE` 0.28 s) and
`ensure_visible` keeps one `ROW_H` of room past the selection, so the selected row never slides
out of view. (Before: two springs, 0.22 s vs 0.28 s, drifted apart and never caught up at ~30
repeats/s.) Mouse wheel: `wheel()`.

### Hover, dragging (Looks → Mouse / Position)
`mouse_move` / `mouse_leave` with `TrackMouseEvent`. `look.buttons` = hover / always / never drives
the `chips` spring. `row_hover` → `Frame.row_hover` = the **Hover Highlight** only: the mouse never
moves the Selection and never scrolls the List (decision 147; the old `hover_selects` setting is gone,
an old settings.json value is ignored). **One click on a row opens it** (`mouse_down` → `selected = i`,
`navigated`, `execute`, decision 149); the second click of a double-click lands while closing and is
swallowed. `light_follows` stores `light` (px) and redraws. Dragging: `in_drag_zone` = the bar's empty edges (left of / right of `text_area`, not a
chip); `mouse_down` → `Drag` + `SetCapture`, `drag_to` (snap to centre lines / default height,
`clamp_to` keeps the bar on screen, regrabs the snapshot each move; the bar is hidden from captures for the whole
drag: `hide_from_capture(true)` on `mouse_down`), `WM_LBUTTONUP` → `end_drag` saves `cfg.positions[monitor]` (share
of the work area) and shows the bar to captures again; double-click on an edge → `reset_position`. `WM_SETCURSOR` shows `IDC_SIZEALL` there.

---

## 5. Search core — `src/search/`

| file | what |
|---|---|
| `result.rs` | `SearchResult` (key, title, subtitle, category, icon, action, preview, score, completion, reveal, prewarm, confirm, learnable), `Action`, `Icon`, `Preview`, `Category` (headers + order), `Query::parse`, `Filter` |
| `engine.rs` | `Provider` trait (`name`, `slow`, `accepts`, `search`), `Engine::search/rank`, failure counting (3 panics → provider off), `MathProvider`, `HistoryProvider`, `WebProvider` |
| `matcher.rs` | normalisation (diacritics fold), scoring tiers, initials |
| `store.rs` | SQLite `glare.db`: picks per prefix, launches by hour, history, reminders, clipboard, meta; in-memory mirrors for ranking |
| `math.rs` | calculator (exact big rationals, natural language, equations, `ans`) |
| `datecalc.rs` | date/time math |
| `units.rs` | unit conversion |
| `quick.rs` | timers, reminders, system actions, quick create, Quick Keys |
| `extra.rs` | clipboard rows, `command:` row + risky-command list, "Look with LLM" row, secret detection |
| `complete.rs` | Tab ghost completion (top result → history → EN/BG word lists) |
| `pool.rs` | persistent helper threads for the fast pass; `map` keeps job order, survives a panic |
| `layout.rs` | wrong-keyboard-layout fixer |
| `emoji.rs` | emoji search |

## 6. Windows layer — `src/win/`

Providers: `apps.rs` (shell:AppsFolder, Win32 + Store, refresh every 10 min on open),
`settings.rs` (Settings index, Control Panel, MMC tools, regedit jump), `files.rs` (Windows Search
index via WinRT, typed paths, Recent), `everything.rs` (Everything IPC), `browser.rs` (bookmarks +
history, 30 min refresh), `programs.rs` (installed programs, uninstall, Geek), `services.rs`
(services, processes, `EnumWindows`), `devices.rs` (audio output, volume, brightness/DDC-CI, power
plans, Bluetooth), `sysinfo.rs`, `terminal.rs` (WT profiles, WSL, startup apps, env vars, emoji),
`tools.rs` (finds Everything/WizTree/Geek), `live.rs` (currency, time, weather, define — network only
on clear requests).

Executors/helpers: `appicon.rs` (the logo at the exact pixel size for a DPI: `icon(px)`, `small(dpi)`, `big(dpi)`,
`tray_px()` at the taskbar's DPI, `set_window_icons(hwnd)`; `LoadImageW` frames cached for the process,
decision 158), `actions.rs` (runs an `Action`), `ops.rs` (`Action::Do` off-thread),
`system.rs` (lock/sleep/volume/radios/dark mode/notifications/notes), `clipboard.rs` (history +
paste-back via `SetForegroundWindow(prev)`), `command.rs` (fresh PowerShell per command, streamed),
`ai.rs` (llama.cpp on demand / OpenRouter), `creds.rs` (Credential Manager), `http.rs` (WinHTTP),
`icons.rs` (exact-pixel shell icons/thumbnails), `prewarm.rs`, `import.rs` (UserAssist, typed history),
`layouts.rs`, `install.rs`, `update.rs` (GitHub Releases: `check`/`latest`, `install` = streamed download checked
against GitHub's size + MZ/PE header, then the rename swap `Glare.exe` → `Glare.old.exe`, `Glare.new.exe` → `Glare.exe`;
`rollback`, `remove_old`, `test_download` for the self-test), `util.rs` (wide strings, shell_open, …),
`qos.rs` (CPU topology from `GetSystemCpuSetInformation`, thread QoS), `running.rs` (open windows,
switch-to-app, `is_terminal`; `exe_of_window` for screenshot-tool detection), `environ.rs` (Fresh Environment: `refresh()`
puts Windows' current variables into this process; called by `shell_open`, `open_shell_item`, `command.rs`, the Explorer
restart and `glare-windows` at its start and on every open. **Anything new that starts a user's program must call it**,
decision 164), `link.rs` (Local App Link: `WM_COPYDATA` with `dwData = 'GLAI'` → `ai.ensure` /
`ai.status`, so a local app such as IELTS Studio can have Glare start llama-server; `allow` lets the message past
UIPI; hooked in `handle_message`, decision 167).

---

## 7. Settings — `src/config.rs`, `src/looks.rs`, `src/prefs.rs`, `src/ui/settings.rs`

`%APPDATA%\Glare\settings.json`, `#[serde(default)]` so new fields appear on the next load
(`load()` → `migrate()` → re-save). Looks live in `profiles: Vec<Profile { name, looks }>`,
`active_profile`, `profile_rules` (light/dark/battery/monitors, all empty = manual) and
`positions` (dragged spots). `cfg.looks()` / `looks_mut()` = the active profile's look.

**The settings window** (`src/ui/settings.rs`, a child module `settings_win` of `ui::app`, so it
works on `App` directly): opened by Ctrl+, in the bar, tray → Settings…, `settings` / `settings blur`
in the bar (`prefs::GlareSettingsProvider` → `Action::Do{op:"glare_settings"}`). Own HWND
(`GlareSettings`, taskbar button, its small + big icon per monitor DPI via `appicon::set_window_icons`), own `Gfx`,
own text formats — all dropped on close. **Live Glass** (decision 162): `settings_sync_live` starts `Live` on the
window's monitor when `settings_live_allowed` (hardware device, not minimised, not Snipping, tier ≠ Lite,
`level.allows_live()`, capture never failed); `WM_SIZE`, `WM_EXITSIZEMOVE` (new monitor), tier/level changes resync it;
frames go through the vblank (see §4) and are drained but not drawn while `covered` (a window in front covers it).
The snapshot (`grab_backdrop`) is still the first glass and the one after a move. The window is excluded from
captures except **Snipping**: `snip::is_snip_key` in `WM_KEYDOWN`/`WM_SYSKEYDOWN` (or PrtSc up) →
`settings_snip_begin` (live stops, glass frozen, `set_excluded(false)`, `T_SNIPS` 250 ms) → `settings_snip_check`
ends it when the keys are up and the window is in front again, or after 2 s without a screenshot tool →
`settings_snip_end` (excluded again, live again). About page: `paint_about_header` draws `assets/glare.svg` with
`ID2D1DeviceContext5::DrawSvgDocument` (`make_logo`, made on first use; no logo before Windows 10 1703) +
"Glare" + version (decision 159). Immediate-mode drawing: `paint` →
sidebar (search, pages, undo/redo) + header + the page's `prefs::items()` (or `prefs::search`) →
`item()` per kind (slider, toggle, pills, text, hotkey, colour HSV strips + swatches, font list,
profiles/presets/rules, buttons, info). Hits are rebuilt every frame (`hits`, `hit_at`). Changes:
`settings_change(f)` (undo point + apply) / `settings_live(f)` (slider drags) → `settings_applied`
(hotkey re-register, AI label, `apply_looks` when the look changed, save timer). Undo/redo stacks of
whole `Config`s. **Preview** (`sync_preview`): `App.preview = true` + `show()` = the real bar at the
top-left of the settings window's monitor with `preview_samples()` rows; `hide()` and `execute()` are
no-ops while previewing; `end_preview` on other pages / close.
Tray → "Settings file" still opens the JSON; "Reload settings" reloads and applies the look.

| field | default | used in |
|---|---|---|
| `hotkey` / `fallback_hotkey` | Alt+Space / Ctrl+Alt+Space | `register_hotkey` |
| `profiles`, `active_profile`, `profile_rules`, `positions` | one "Default" profile, manual | `show`, settings window |
| ~~`theme`, `glass_tint`, `refraction`, `blur`, `show_borders`, `live_backdrop`, `performance`~~ | — | read once into the Default profile (`migrate`), never written |
| `web_search_url`, `default_city`, `default_currency` | Google / Sofia / EUR | Web, Live |
| `excluded_paths`, `max_file_results` | AppData, node_modules, .git, … / 12 | Files |
| `prewarm_top_apps` | 8 | prewarm, last task of the warm-up (`quiet.rs`) |
| `switch_to_open` | true | `execute_result` (Enter switches to an open app) |
| `ai_endpoint`, `ai_server_exe`, `ai_model_path`, `ai_idle_minutes`, `ai_tab_completion`, `ai_provider`, `openrouter_model` | local llama.cpp, 10 min, off | `ai.rs` |
| `quick_keys` | yt, gh, maps, tr | Quick |

**Function settings** (`src/switches.rs`, Version E1): `cfg.switches` is published with
`switches::set` (start, settings changes, tray reload) and read with `switches::with(|s| …)`:
`Engine::search/search_fast` skip `off_sources` (by provider name; the secret-key path is exempt),
`Engine::rank` (learning, commands_first, `cap()` for results per section), `Store::decayed`
(half-life), `complete` (tab completion, EN/BG words), `Query::parse` (layout fix), `prewarm::request`,
`clipboard::capture` (source off = no recording; skip_private_clips) and `prune` (days/max),
`command::shell_exe` (pwsh choice), `BrowserProvider::search` (off_browsers) and its refresh,
`LiveProvider` (`loose()` when network_when_asked is off) + `WebSuggestProvider` (`websuggest`),
and in app.rs: record_pick (learning), double Enter, echo, inline answer, prewarm threshold,
debounce, update interval, app list refresh, clipboard Enter/Ctrl+Enter, math Ctrl+Enter target,
imports. Quick Keys are an `Arc<RwLock<BTreeMap>>` shared by `QuickProvider` and `App.quick_keys`.
Settings window kinds for them: `Source`, `Browser`, `Guard` (warn + second click to turn off,
`SettingsWin.confirm`), `Danger` (Forget buttons → `settings_forget`), `QuickKeys` (edit rows as
`key = url`, `Focus::QuickKey`).

Still hard-coded (decision 118: not every decision becomes a setting): bar-only open (33), single column (35),
selection echo (37), inline answer (39), `x` = multiply (40), explicit command beats learning (52),
debounce 110 ms, prewarm threshold 0.85, clipboard Enter-pastes (23), network rules (24), ghost
completion sources (21), `kill` double-Enter (55), update check daily (26), etc.

---

## 8. Crash safety (don't break it)

- Every graphics step runs inside `guard::enter(Stage::…)`; a crash there steps the level down
  (only if it happened outside Glare's own code). New drawing code must run inside a stage. Graphics built on
  another thread use `guard::enter_off_thread` (its own `OFF_STAGE`, so the UI thread's stages can't overwrite it).
- Every provider runs in `catch::guarded` via `Engine::run`. New providers get this for free.
- `Snap::free` must not assign `*self = …` (that recursion was the 0.5.11 bug).
- CI's self-test, show test and crash test must keep passing or the release becomes a pre-release.

## 9. Build, test, release

- Linux/any OS: `cargo test --lib` (search core, adapt, symtab). The Windows parts only compile on
  Windows (no cross-check in CI).
- CI (`.github/workflows/build.yml`, on every push to `main`): unit tests → `cargo build --release`
  with `GLARE_BUILD=<run number>` → symtab appended → `--selftest` → `--showtest` (real app) →
  `--crashtest` → package `Glare.exe` + `glare.pdb` + `selftest.txt` → GitHub Release
  `v<major.minor>.<run>` (pre-release if any test failed, so auto-update skips it).
- Version shown = `Cargo.toml` major.minor + CI run number (`update::version()`).
- **Updating** (`src/ui/updating.rs`, decisions 155–157): `WM_APP_UPDATE` → `on_update_found` (logs; with
  `switches.auto_update` on (default) arms `T_AUTOUPDATE` (20 s) → `auto_update_tick` installs once the bar has been
  closed ≥ 60 s (`last_closed`) and no command / AI answer / settings window is running; off, or "Check for updates"
  clicked → the notice + `Balloon::Update`). `install_update(manual)` (tray item 7, notice click, bar row, or the
  timer) runs `update::install` on `glare-update`, starts the new exe with `--updated=<pid>`, posts `WM_APP_QUIT`;
  a failure logs `update failed: …`, notifies the reason and rolls back. The new process: `wait_for_old(pid)` (15 s,
  then ends it) before the lock, starts like a tray launch (not Quiet Start), `finish_update` notifies "Glare updated"
  and deletes `Glare.old.exe` (the warm-up also clears a leftover). No PowerShell. The CI self-test downloads the
  newest release the same way (`update download` line).

## 10. Where to change things (quick index)

| want to change | go to |
|---|---|
| a new setting | `prefs.rs` (one `Item`), the field in `looks.rs` (look) or `config.rs` (behaviour), use it where it applies |
| window size, row height, bar height, paddings | `looks::Looks::metrics` (clamps + derived sizes), read via `view::m()` |
| presets / profile rules | `looks::presets`, `looks::choose` |
| a layout or an era's look | `view::draw` / `draw_list` / `draw_pane`, `App::glass_consts`, `Looks::motion` |
| the settings window | `src/ui/settings.rs` (`paint`, `item`, `settings_click`, `settings_key`) |
| a new on/off for a feature | a field in `switches.rs` + one `stoggle!`/`snum!` item in `prefs.rs` + read it with `switches::with` |
| corner radius, glass look numbers | `App::glass_consts` (app.rs ~1986), `shaders.hlsl` |
| the logo / app icon | edit `assets/glare.svg` (+ `glare-small.svg`), run `cargo run --release --manifest-path tools/icongen/Cargo.toml`, commit `assets/glare.ico`; sizes per DPI: `win/appicon.rs` |
| screenshots (what is in captures, staying open for a tool) | `src/ui/snip.rs`, `App::start_snipping` / `check_snipping`, `regrab_backdrop` / `hide_from_capture`; settings: `settings_snip_*` |
| the settings window's live glass | `settings_sync_live`, `settings_frame_arrived`, `apply_settings_frame` (settings.rs) |
| where the bar opens / which monitor | `App::show` (app.rs ~1464) |
| clickable/visible region | `App::update_region` (app.rs ~2115) |
| animation feel | spring constants in `run()` (~398), `tick_anim` |
| selection/scroll behaviour | `move_sel`, `retarget`, `ensure_visible`, `view::draw_list` |
| hover behaviour | `mouse_move`, `mouse_leave`, `chips` spring, `view::draw` chips |
| what Enter does for an app | `execute_result` (switch, `win/running.rs`), `win/actions.rs::execute` (launch) |
| which apps count as terminals (always a new window) | `win/running.rs::is_terminal` |
| the PATH / variables a started app gets | `win/environ.rs` |
| search threading | `spawn_search_worker`, `Engine::search_fast` / `search`, `search/pool.rs` |
| thread QoS / P-cores | `win/qos.rs` (`ui`, `interactive`, `background`, `search_helpers`) |
| what runs at start / at sign-in, the warm-up order, graphics off the UI thread | `src/ui/quiet.rs` (`spawn_warmup`, `warm_up`, `wait_until_settled`, `request_gfx`, `adopt_built_gfx`), `run()` |
| animation frame pacing | `spawn_vsync`, `start_anim` / `stop_anim`, `WM_APP_TICK` |
| a new setting | `config.rs` (field + default), then read it where it's used |
| a new provider | implement `Provider` in `search/` (pure) or `win/` (Windows), `engine.add` in `run()` |

---

## Change log

- 2026-12-15 — **Fresh launches** (0.13; decisions 164–166). New `src/win/environ.rs` (`refresh`, pure `changes` with
  tests) hooked into `util::shell_open` / `open_shell_item`, `command::Runner::run`, `restart_explorer` and the
  `glare-windows` thread; `running::is_terminal` makes `find` skip terminals. Self-test: `fresh environment`, and on CI
  only `fresh_path_launch_test` (edits the user's PATH, then opens PowerShell from the app list and asks it).
- 2026-12-12 — **Sharp logo & screenshots** (0.13; decisions 158–163). New: `assets/glare.svg` + `glare-small.svg`
  (Direct2D-safe vector logo), `tools/icongen` (→ `glare.ico`, 19 sizes, 16–256), `src/win/appicon.rs` (exact-size
  icons: window classes, settings window per DPI, tray at the taskbar's DPI + refresh + `TaskbarCreated`,
  notifications with the logo), About header with the SVG logo (`make_logo`, `paint_about_header`). Bar: no
  `WDA_EXCLUDEFROMCAPTURE`, no live capture (`start_live`, `T_LIVE`, `on_frame`, `apply_live_frame`, `frame_waiting`,
  `App.live` and the Looks `live_backdrop` setting removed), `regrab_backdrop` hides it from captures per grab,
  `hide_from_capture` for drags, `src/ui/snip.rs` + `start_snipping` / `check_snipping` / `T_SNIP`. Settings window:
  live glass (`settings_sync_live`, `SETTINGS_FRAME` through `glare-vsync`, `covered`), Snipping (`T_SNIPS`).
  `capture::set_excluded`; `Live` keeps its own `pending` flag (the thread-local is gone).
- 2026-12-12 — **Local App Link** (0.12.1; decisions 167–169, first numbered 158–160). `win/link.rs` answers `WM_COPYDATA`
  (`dwData` 'GLAI'): `ai.ensure` starts llama-server in the background via `ai::ensure_up_with` (new: `ensure_up`
  minus the bar), `ai.status` says whether it came up. `link::allow` adds the UIPI filter after `create_window`.
  Used by IELTS Studio so it needs no API key on this PC.

- 2026-12-09 — **Updates that actually install** (0.12; decisions 155–157). The old updater
  downloaded into RAM (a dropped connection still counted), then a hidden PowerShell script waited 20 s, and if the
  copy failed it deleted the download and restarted the old version silently; the "click to install" balloon click
  often never arrives on Windows 11. Now: `update::install` (streamed + checked download, rename swap, rollback),
  `src/ui/updating.rs` (automatic install when idle, `--updated=<pid>` hand-over, "Glare updated" notice, log lines),
  switch `auto_update` (Behaviour → Updates), self-test `update download`. Removed `http::download`.

- 2026-12-09 — **Quiet Start & Hover Highlight** (0.12; decisions 143–154). The
  2026-12-09 glare.log showed the UI thread stuck 28 s in graphics init at sign-in while its window existed.
  New `src/ui/quiet.rs`: graphics built off the UI thread (`request_gfx` / `build_and_post` / `adopt_built_gfx`,
  `WM_APP_GFX`, `guard::enter_off_thread`); early open = plain fallback bar; `--startup` Run entry (`install::STARTUP_ARG`,
  old `--background` entries rewritten) = Quiet Start; one `glare-warmup` thread (EcoQoS, waits for ≥ 60 s + 5 s idle
  CPU, 5 min max) runs snapshots → graphics → apps/imports → settings → programs → terminal → recent → browsers →
  Local File Index → sysinfo/clipboard prune → Hot Cache (once, single-threaded `engine.search`) → prewarm, then the
  update check; providers get `deferred()` / `load_snapshot()` / `refresh_blocking()` (`build_blocking` for the
  index); lazy search helper pool (`Engine::pool()` `OnceLock`); a second `--startup`/`--background` copy exits at
  once; `startup (…)` and `warm-up after …` timing lines in glare.log. Removed `T_STARTUP`, the 90 s update timer,
  `crash::collect_system_info_later` (now `collect_system_info_now`). Mouse: `hover_selects` removed, hover only
  highlights, one click opens. GLOSSARY: Selection, Hover Highlight, Quiet Start.

- 2026-12-02 — **Safe Open (non-graphics crashes)**: a bug inside `show` (e.g. the width > 980 panic) used to
  end Glare: the startup `a.show()` in `run()` was unguarded, the restart reopened (`--show`) into the
  same bug, the cooldown then stopped restarts, and the crash notification vanished with the process.
  `show()` is now guarded with two fallbacks (default look → Emergency Fallback), see §2 "Open".
- 2026-12-02 — **0.11 crash fix (Display Auto-Fit)**: `Looks::fit_for_display` panicked on every show when the
  look's width was > 980 (`clamp(min = width, max = 980)`); the wide floor is now `min(980).max(width)`.
  Test `display_auto_fit_never_panics_for_any_width` sweeps widths × screens × fit on/off.
- 2026-12-02 — **0.11 crash fix (instance takeover)**: `run()` no longer kills a busy Glare — a second copy replaces
  the running one only if it is ≥ 30 s old and unanswered for ~6 s (`instance_responds`, `really_hung`,
  `process_age_secs`); a `--background` launch never replaces anything. `adapt::GRAPHICS_EPOCH` = 2 resets graphics
  levels lowered by the false takeovers once. Decision 142.

- 2026-12-02 — **0.11 stability, startup, display auto-fit & speed**: Task Manager–synced Startup Registration
  (`win/install.rs`, `prefs::Kind::SystemToggle`); Section Header highlight fix (`view::row_section_bounds`,
  `tick_anim` clamp, header-exclusion render guard); silent Committed Enter (`WM_CHAR` drain, `PendingEnter`,
  `URGENT_ENTER`, `T_ENTER`); plain-GDI Emergency Fallback (`ui/fallback.rs`, ADR 0008) & hung-instance ping/takeover;
  Display Auto-Fit (`Looks::fit_for_display`, `App::apply_display_fit`, `Metrics.flipped`, wide-Bar priority, bottom
  clamping & upward flip); two-layer Local Index (`win/index.rs`, ADR 0007: Boot Snapshots across all fast providers +
  bounded single-startup `LocalIndexProvider`); Hot Query Cache (`search/hotcache.rs`, `Store::top_queries`,
  `WM_APP_HOTCACHE`); audit perf fixes (cached `RecentProvider`, `SlowDevicesProvider`, off-UI `glare-clip` &
  `glare-peek`, batched `record_pick`, cached HLSL shaders & `bench_glass`, reused `d2d_brush`, single-layout rows,
  prioritized/cancellable `glare-icons`, negative-edge `copy_backdrop_from`, `DXGI_ERROR_DEVICE_HUNG`, `WM_SETTINGCHANGE`,
  `WM_DPICHANGED`). Decisions 134–141.

- 2026-11-29 — **0.10 performance fix**: live frames go through the vblank tick (`on_frame` → `frame_waiting`,
  `apply_live_frame`), dirty regions + 30 fps cap in `capture.rs` (`Live::latest(&RECT)`, `capture::WHOLE` for the
  self-test), `Gfx::present_nowait`, `needs_render` / `ensure_ticking` / `inner_state` in the tick, `take_focus` +
  `T_FOCUS` + `AllowSetForegroundWindow` in the second-instance handoff. Decisions 131–133.

- 2026-11-29 — this file created from the code at `b1b8b60`. No code changed.
- 2026-11-29 — **Version E1 (0.9)**: `src/switches.rs`; switches wired into engine, store, complete,
  layout fix, prewarm, clipboard, PowerShell, browsers, live answers (+ `WebSuggestProvider`) and app
  behaviour; Store `forget_learning` / `forget_imported_history`; settings kinds Source, Browser,
  Guard, Danger, QuickKeys; show test switches a source off, adds a Quick Key and undoes.
- 2026-11-29 — **Version D2 (0.8)**: `Looks.layout/era/era_glass/era_motion/gap/pane_split`,
  `Looks::motion()`, 5 era presets, `Metrics.layout/era/split`; view: preview pane, Classic column,
  Tiger gloss, `Painter::fill_gradient`; app: `pane` + `T_PANE`, era glass in `glass_consts`,
  `blur_spread`, Classic top-right anchor + `position_key`; ADR 0004 update.
- 2026-11-29 — **Version D1 (0.7)**: `looks.rs` + `prefs.rs` (platform-free, tested), Config profiles
  + migration, dynamic metrics in `view.rs`, `apply_looks`, Balanced tier, per-animation springs,
  hover/drag/position options, light-follows-cursor in the shader, the settings window
  (`src/ui/settings.rs`) with live preview, `settings blur` bar rows; show test opens the settings,
  changes width + a preset, undoes/redoes and closes.
- 2026-11-29 — **Version C (0.6)**: locked + glide selection and held-key scrolling (`retarget`,
  `ensure_visible`, `Spring::retune`); vblank-paced animation (`spawn_vsync`, `WM_APP_TICK`);
  switch to an open app on Enter, Shift+Enter / Ctrl+K "Open a new window" for a new one
  (`win/running.rs`, `switch_to_open`); live capture deferred to `T_LIVE`; Apple-style QoS
  (`win/qos.rs`) and the parallel fast pass (`search/pool.rs`, `Engine::search_fast`); self-test
  reports CPU layout, parallel vs one-thread timing and the open-window scan; show test holds ↓.
