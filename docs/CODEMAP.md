# Glare — code map (what is where, and how it works)

**Read this first before changing Glare.** It describes the code as it is on `main` (0.6 =
Version C, 2026-11-29; first written from `b1b8b60`, 0.5.11). Every later change adds a line to the
change log at the bottom and updates the section it touched, so this file always matches `main`.

Companion documents (grill-with-docs style):
- `docs/CONTEXT.md` — glossary + every decision the owner made (numbered rows, `Qn` = grilling question).
- `docs/adr/000N-*.md` — the big, hard-to-reverse decisions with their reasons.
- This file — the *code*: which file does what, how data flows, where to change things.

Rule of the project: **ask the owner before building**. New requests are grilled one question at a
time, each answer becomes a row in CONTEXT.md (or an ADR), and only then is code written.

---

## 1. Shape of the project

```
Cargo.toml            one crate "glare" (lib + bin), Rust 2021, windows-rs 0.62
build.rs              embeds assets/glare.rc (icon + manifest: per-monitor DPI v2, asInvoker) on Windows only
src/main.rs           calls glare::ui::app::run() (Windows); prints a note elsewhere
src/lib.rs            modules; search/config/adapt/catch/symtab are platform-free → `cargo test` runs anywhere
src/search/           the search core (pure Rust, unit-tested)
src/win/              Windows integration: providers, actions, shell, system, network
src/ui/               the native renderer, window, event loop, animations, crash safety
src/adapt.rs          graphics levels Full → Snapshot → Lite → Software (ADR 0005)
src/catch.rs          `guarded(area, f)`: contain a panic in one part (ADR 0006)
src/config.rs         settings.json model + defaults
src/symtab.rs         reads the symbol table appended to Glare.exe (crash reports)
tools/symtab/         CI tool: glare.pdb → compact symbol table appended to the exe
resources/            words_en.txt / words_bg.txt (Tab completion, include_str!'d into the exe)
assets/               glare.ico, glare.rc, glare.manifest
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
   `--background`, `--recovered=<pid>`).
2. `guard::install` — panic hook + unhandled-exception filter + graphics breadcrumbs.
3. Install/handoff (`win::install`): a new Glare.exe asks the running one to quit
   (`WM_APP_QUIT`), copies itself to `%LOCALAPPDATA%\Programs\Glare`, Start menu shortcut.
   Single-instance lock; a second start just posts `WM_APP_SHOW`.
4. `Config::load()` (§7), `Store::open(%LOCALAPPDATA%\Glare\glare.db)`.
5. Build the `Engine` and add providers (order matters only for ties):
   Apps, Settings, Recent, Files, Quick, Clipboard, Command, AiRow, Live, Browser, then
   `add_windows_providers` (Everything, programs/uninstall, services, devices, sysinfo, terminal, tools),
   then `engine.use_threads(qos::search_helpers(), search_thread_init)` (helper pool, §3).
6. `prewarm::start()` (one low-I/O-priority thread).
7. `create_window()` — `WS_POPUP`, `WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`
   (no taskbar button, drawn only through DirectComposition).
8. Workers: `running::start` (`glare-windows`, open-window snapshots), `spawn_vsync`
   (`glare-vsync`, animation pacing), `spawn_search_worker` (thread `glare-search`, + helpers
   `glare-search-1..3`), `spawn_icon_worker` (`glare-icons`), clipboard listener, PowerShell runner.
   `log(qos::describe())` writes the CPU layout to glare.log.
9. `init_graphics()` → `Gfx::new` once at start (flat memory, ADR 0003) → `pick_tier()`.
10. Tray icon, hotkey (`register_hotkey`, fallback `Ctrl+Alt+Space` + retry timer `T_HOTKEY`),
    imports on a thread (UserAssist, typed history), reminder/update timers.
11. Message loop. `wndproc` → `catch::guarded("window", handle_message)` so one bad message can't
    kill the app.

Global state: one `App` struct behind `static mut APP` (UI thread only). Workers talk to it only by
channels + `PostMessageW(WM_APP_*)`.

### Window messages / timers (top of app.rs)
| id | meaning |
|---|---|
| `WM_APP_SHOW` | open the bar (hotkey, second instance, Start menu) |
| `WM_APP_FRAME` (capture.rs) | a new live-capture frame arrived |
| `WM_APP_RESULTS` | search worker posted results |
| `WM_APP_ICON` | icon worker posted pixels |
| `WM_APP_TRAY`, `WM_APP_RELOAD`, `WM_APP_UPDATE`, `WM_APP_REPORT`, `WM_APP_QUIT` | tray, app list reloaded, update found, crash report ready, quit |
| `WM_APP_TICK` (WM_APP+10) | one animation frame, posted by `glare-vsync` once per monitor refresh (coalesced by `TICK_QUEUED`) |
| `T_ANIM` | 8 ms animation tick only when the vsync thread couldn't start; otherwise a 50 ms safety net that ticks only if no frame came for 40 ms |
| `T_LIVE` (10 ms, low-priority WM_TIMER) | starts live capture after the first frame, once no input is waiting (`start_live`) |
| `T_CARET` (530 ms) | caret blink |
| `T_TRIM` | 1.5 s after hide: drop big thumbnails only |
| `T_STARTUP`, `T_REMIND`, `T_AI`, `T_UPDATE`, `T_HOTKEY`, `T_SHOWTEST` | startup work, reminders, AI idle stop, update check, hotkey retry, CI show test |

---

## 3. Open → type → results → Enter (the hot path)

### Open — `App::show()` (~line 1464)
- Remembers the foreground window (`prev_foreground`, for clipboard paste-back).
- **Position**: monitor under the mouse (`MonitorFromPoint(GetCursorPos)`), DPI of that monitor,
  horizontally centred in its work area, top at **20 % of the work-area height** minus `MARGIN`.
  Window is always the *full* size (`view::window_size_dip()` = 792 × 572 DIP); what you see is
  clipped by `update_region()` (a GDI round-rect region around bar + panel).
- GDI snapshot of what's behind (`capture::Snap::grab`) → `upload_backdrop` → `blur_backdrop`,
  before the window is visible.
- Resets the editor/results/springs (opens as the bar alone, decision 33).
- Stores `mon`/`mon_origin` and sets `T_LIVE`; **live capture no longer starts inside `show()`**.
  `start_live()` runs from that low-priority timer (Full tier + `live_backdrop` + level allows →
  `capture::Live::start`), so the first frame (on the snapshot, same look) and typing never wait for it.
- `running::refresh()` — background snapshot of open windows for switch-to-app.
- `open_s` spring 0.94 → 1.0 + fade, applied as a **DirectComposition transform** (`gfx.set_visual`)
  so the pop-in costs no redraw.
- `SetForegroundWindow` + focus, caret timer, `search()` with the empty text.

### Hide — `hide()` / `finish_hide()`
Drops live capture, 140 ms shrink + fade (`tick_anim`), then `SW_HIDE`. No working-set trim.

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
     them by `qos::search_helpers()`), results put back in provider order (identical ranking to one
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
  (admin: `runas` on the exe). Shift+Enter = always new.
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
  - bar radius = `BAR_H / 2` (fully pill-shaped), panel radius = **24 DIP** (hard-coded),
  - tint alpha from `cfg.glass_tint` (dark: 0.05 + 0.6·t, light: 0.12 + 0.62·t),
  - refraction = `cfg.refraction`, bezel = 22 DIP, rim/highlight 0.55 (dark) / 0.8 (light),
  - blur mix 0.55 + 0.45·t, shadow 0.38/0.18 alpha, 26 DIP, saturation 1.25,
  - `show_borders`, dark flag, quality (Full = 3 taps).
  Blur radius comes from `cfg.blur / 14.0` in `show()` and `on_frame()`.
- **view.rs**: all layout constants (DIP) at the top —
  `MARGIN 36, WIDTH 720, BAR_H 56, GAP 8, MAX_PANEL_H 436, ROW_H 44, ANSWER_H 60, HEADER_H 26,
  ICON 32, CHIP 32, PAD 6, FOOTER_H 26`. They are `const`, so size/shape is not configurable yet.
  `Theme::new(dark, accent)` (colours from Windows accent + light/dark), `Fonts` (Segoe UI Variable),
  `draw()` → bar (text, caret, ghost, inline answer, selection echo, 4 category chips) + `draw_list`
  (selection highlight, rows, icons, headers) / stream view (PowerShell, AI chat) / Peek card / footer.
  Returns a `HitMap` for mouse hit-testing.
- **`App::render()`** (~2003): only when something changed; snaps panel height to whole pixels,
  draws glass, then Direct2D, `Present`, `update_region`. GPU loss → `on_gpu_error` → rebuild / step down.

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
**Pacing** (decision 68): `start_anim` sets `ANIM_WANTED`, stores the bar's centre in `VSYNC_AT` and
unparks `glare-vsync`, which waits on `IDXGIOutput::WaitForVBlank` of the monitor under the bar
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

### Hover
`mouse_move` / `mouse_leave` (~2824/2846) with `TrackMouseEvent`; `mouse_in_bar` drives the `chips`
spring (buttons only while hovering the bar). Row hover = `hover` index → lighter fill.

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

Executors/helpers: `actions.rs` (runs an `Action`), `ops.rs` (`Action::Do` off-thread),
`system.rs` (lock/sleep/volume/radios/dark mode/notifications/notes), `clipboard.rs` (history +
paste-back via `SetForegroundWindow(prev)`), `command.rs` (fresh PowerShell per command, streamed),
`ai.rs` (llama.cpp on demand / OpenRouter), `creds.rs` (Credential Manager), `http.rs` (WinHTTP),
`icons.rs` (exact-pixel shell icons/thumbnails), `prewarm.rs`, `import.rs` (UserAssist, typed history),
`layouts.rs`, `install.rs`, `update.rs` (GitHub Releases), `util.rs` (wide strings, shell_open, …),
`qos.rs` (CPU topology from `GetSystemCpuSetInformation`, thread QoS), `running.rs` (open windows,
switch-to-app).

---

## 7. Settings today — `src/config.rs`

`%APPDATA%\Glare\settings.json`, `#[serde(default)]` so new fields appear on the next load
(`load()` re-saves). **There is no settings window**: tray → "Settings file" / Ctrl+, opens the JSON,
tray → "Reload settings" calls `Config::load()` again (line ~2904). Some values (glass) apply on the
next render; others (providers, quick keys, hotkey) are read only at start.

| field | default | used in |
|---|---|---|
| `hotkey` / `fallback_hotkey` | Alt+Space / Ctrl+Alt+Space | `register_hotkey` |
| `theme` | System | `read_theme` |
| `glass_tint` | 0.25 | `glass_consts` |
| `refraction` | 26.0 | `glass_consts` |
| `blur` | 18.0 | `show`, `on_frame` |
| `show_borders` | false | `glass_consts` |
| `live_backdrop` | true | `show` |
| `performance` | auto | `pick_tier` |
| `web_search_url`, `default_city`, `default_currency` | Google / Sofia / EUR | Web, Live |
| `excluded_paths`, `max_file_results` | AppData, node_modules, .git, … / 12 | Files |
| `prewarm_top_apps` | 8 | prewarm at start |
| `switch_to_open` | true | `execute_result` (Enter switches to an open app) |
| `ai_endpoint`, `ai_server_exe`, `ai_model_path`, `ai_idle_minutes`, `ai_tab_completion`, `ai_provider`, `openrouter_model` | local llama.cpp, 10 min, off | `ai.rs` |
| `quick_keys` | yt, gh, maps, tr | Quick |

Hard-coded behaviour that is **not** a setting yet (candidates for "make my decisions toggleable"):
bar-only open (33), chips only on hover (34), single column (35), selection echo (37), inline answer
(39), `x` = multiply (40), explicit command beats learning (52), all animations (42), position 20 %
down on the mouse's monitor (32), window/row/corner sizes (view.rs consts, panel radius 24),
debounce 110 ms, prewarm threshold 0.85, clipboard Enter-pastes (23), network rules (24),
ghost completion sources (21), `kill` double-Enter (55), update check daily (26), etc.

---

## 8. Crash safety (don't break it)

- Every graphics step runs inside `guard::enter(Stage::…)`; a crash there steps the level down
  (only if it happened outside Glare's own code). New drawing code must run inside a stage.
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

## 10. Where to change things (quick index)

| want to change | go to |
|---|---|
| window size, row height, bar height, paddings | `src/ui/view.rs` consts (top) |
| corner radius, glass look numbers | `App::glass_consts` (app.rs ~1986), `shaders.hlsl` |
| where the bar opens / which monitor | `App::show` (app.rs ~1464) |
| clickable/visible region | `App::update_region` (app.rs ~2115) |
| animation feel | spring constants in `run()` (~398), `tick_anim` |
| selection/scroll behaviour | `move_sel`, `retarget`, `ensure_visible`, `view::draw_list` |
| hover behaviour | `mouse_move`, `mouse_leave`, `chips` spring, `view::draw` chips |
| what Enter does for an app | `execute_result` (switch, `win/running.rs`), `win/actions.rs::execute` (launch) |
| search threading | `spawn_search_worker`, `Engine::search_fast` / `search`, `search/pool.rs` |
| thread QoS / P-cores | `win/qos.rs` (`ui`, `interactive`, `background`, `search_helpers`) |
| animation frame pacing | `spawn_vsync`, `start_anim` / `stop_anim`, `WM_APP_TICK` |
| a new setting | `config.rs` (field + default), then read it where it's used |
| a new provider | implement `Provider` in `search/` (pure) or `win/` (Windows), `engine.add` in `run()` |

---

## Change log

- 2026-11-29 — this file created from the code at `b1b8b60`. No code changed.
- 2026-11-29 — **Version C (0.6)**: locked + glide selection and held-key scrolling (`retarget`,
  `ensure_visible`, `Spring::retune`); vblank-paced animation (`spawn_vsync`, `WM_APP_TICK`);
  switch to an open app on Enter, Shift+Enter / Ctrl+K "Open a new window" for a new one
  (`win/running.rs`, `switch_to_open`); live capture deferred to `T_LIVE`; Apple-style QoS
  (`win/qos.rs`) and the parallel fast pass (`search/pool.rs`, `Engine::search_fast`); self-test
  reports CPU layout, parallel vs one-thread timing and the open-window scan; show test holds ↓.
