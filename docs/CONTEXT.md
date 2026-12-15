# Glare — context

Glare is a personal, Spotlight-style launcher for Windows 11 (macOS 26 Spotlight as the reference),
written in Rust and tuned for the lowest possible RAM and latency.

Owner: OctoPas647. Machines: ASUS TUF F15 laptop (RTX 3050 Mobile) and a desktop PC (RTX 5080).

Start here for code changes: **`docs/CODEMAP.md`** (what is where and how it works).

## Glossary

- **Bar** — the glass search field that appears on the hotkey.
- **Panel** — the glass area under the bar holding results and the preview.
- **Liquid glass** — the look: the screen behind is blurred *and refracted* (bent/magnified at the edges), with specular highlights, like macOS 26.
- **Provider** — a source of results (apps, files, settings, math, clipboard, actions, web, AI, PowerShell, history).
- **Top Hit** — the single best result, shown first.
- **Learning** — ranking that adapts to which result you pick for which letters you typed.
- **Prewarm** — loading an app's files into the Windows file cache before you launch it so it opens faster.
- **Ghost completion** — grey text after the cursor that Tab accepts.
- **List** — the single column of results under the bar (replaces the old list + preview split).
- **Selection echo** — the bar showing the selected result's name plus a grey " — Kind" while you arrow through the List; what you typed is kept underneath.
- **Inline answer** — grey "= 4" after the typed text when the query is math.
- **Peek** — the big preview of the selected result (Shift+Space / Ctrl+Y); QuickLook if installed, Glare's own card otherwise.
- **Tier** — the performance level Glare picks for the PC (Full or Lite), see ADR 0003.
- **Crash report** — `%LOCALAPPDATA%\Glare\crashes\crash-*.txt`: what failed, where to fix it (function + line), on which hardware, see ADR 0006.
- **Graphics level** — what the PC has proven it can run without crashing (Full → Snapshot → Lite → Software); a crash while drawing steps it down, see ADR 0005.
- **Action menu** — Ctrl+K / right-click on a result: every other thing you can do with it.
- **Explicit command** — a row that does exactly what you typed (`volume 30`); it outranks learned guesses.

## Decided

| # | Decision | Source |
|---|----------|--------|
| 1 | Language: Rust, optimised for RAM and speed | user |
| 2 | Hotkey: Alt+Space | user |
| 3 | Look: real refraction liquid glass (not just frosted blur) | user |
| 4 | Results: apps, files (names + contents), Settings pages, calculator, unit conversions, previews, keyboard navigation | user |
| 5 | Extras: clipboard history, quick actions, live answers (currency, dictionary, weather, web), local-AI answers | user |
| 6 | Learning: predict the app you want from past picks; preload likely apps | user |
| 7 | Import Windows search features and search history | user |
| 8 | `command:` prefix runs PowerShell inside Glare | user |
| 9 | Tab completes words and sentences | user |
| 10 | Delivery: GitHub repo with an automatically built .exe | user |
| 11 | Rendering: native D3D11 + DirectComposition + DirectWrite (ADR 0002) | Q1 |
| 12 | Glass refracts a **live** capture of what's behind, only while open; zero cost when hidden | Q2 |
| 13 | Files come from the **Windows Search index** (names + contents); no own index | Q3 |
| 14 | Preload = **prewarm** files into the standby cache only; never pre-launch apps | Q4 |
| 15 | Import: Windows typed history (Explorer search, Run box, address bar), UserAssist launch counts, recent files/jump lists, browser bookmarks + history | Q5 |
| 16 | Browsers read: Chrome, Firefox, Brave, Opera, Vivaldi (not Edge) | Q6 |
| 17 | `command:` starts a **fresh PowerShell per command**; Glare remembers the working folder (`cd`) between commands; output streams into the panel | Q7 |
| 18 | Ctrl+Shift+Enter runs a command **as admin** via UAC; risky commands (Remove-Item -Recurse, Format-Volume, Clear-Disk, Stop-Computer, …) need a **second Enter** | Q8 |
| 19 | AI = the **laptop's llama.cpp only** (`http://127.0.0.1:9931`, OpenAI-compatible API) | Q9 |
| 20 | Glare **starts llama-server on demand** and stops it after 10 idle minutes | Q10 |
| 22 | *(List + preview part superseded by 35)* Look and layout follow the **newest macOS (27 "Golden Gate") Spotlight**: a "Search or Ask" glass bar; results panel with list + live preview and category buttons (Apps, Files, Actions, Clipboard; Ctrl+1–4); AI conversations open **inside the panel** (chat with follow-ups) — but only when invoked (decision 21); a **Liquid Glass slider** from ultra-clear to fully tinted, plus a "show borders" option | Q12 (corrected) |
| 23 | Clipboard: **Enter pastes** into the app you came from, Ctrl+Enter only copies; images are kept; content marked private by password managers is skipped | Q13 |
| 24 | Network: **explicit only** — nothing typed leaves the PC unless the query is clearly a web/answer request (weather, currency, `define`, `time in`, "Search the web"). Weather defaults to Sofia, no location access | Q14 |
| 25 | Wrong-layout typing is fixed using the **keyboard layouts installed on the PC** (mapping built with `ToUnicodeEx`), so any Bulgarian layout works | decided by Claude |
| 26 | Updates: Glare checks GitHub Releases daily and **notifies**; installing is one click | Q15 |
| 27 | Glare **replaces Flow Launcher** in LeanStartup; Flow gets uninstalled; Glare warns if Alt+Space is taken | Q16 |
| 28 | Quick Actions v1: timers & reminders, system controls, quick create (notes, email, folders), user Quick Keys | Q17 |
| 29 | **Every Windows setting is searchable and opens on that exact setting**: the full Settings-app index, every Control Panel task, MMC/system tools (regedit, gpedit, services, …) — "full Windows access" | Q17 |
| 30 | Registry: typing a key path (`HKLM\Software\…`) **opens Registry Editor at that key**; visited keys are remembered. No registry indexing | Q18 |
| 31 | Name: **Glare**. Repo: **OctoPas647/glare**, public | Q19 |
| 32 | Theme follows Windows light/dark; the bar opens on the monitor under the mouse, about a quarter of the way down | decided by Claude |
| 21 | Tab completion is **simple autocomplete** (mostly program names, plus history, file/setting names, EN+BG words). **AI is off by default** — it only runs when the query starts with `ai:` or you pick the **"Look with LLM"** result. AI-powered completion is an opt-in setting, off by default | Q11 |

### Round 2 (2026-11-28) — Version A (items 1–7) and Version B (item 8)

| # | Decision | Source |
|---|----------|--------|
| 33 | Opens as **the bar only**; the List appears under it once you type. No suggestions/recent rows on an empty bar (learning + prewarm keep working invisibly). Filters (Ctrl+1–4) still list on an empty bar | user (item 2) |
| 34 | The 4 category buttons **appear only while the mouse is over the bar** (fade in/out); Ctrl+1–4 always work | Q20 |
| 35 | **Single-column List** like macOS Spotlight: icon, name, grey kind/path on the right, section headers. No side preview pane (supersedes the list+preview part of decision 22). PowerShell output and AI chat use the full panel width | user (item 6) |
| 36 | "High-quality previews" = **pixel-exact icons** in the List (32 DIP, fetched at the exact physical size, drawn on the pixel grid) **plus Peek**: Shift+Space or Ctrl+Y → QuickLook if installed, otherwise Glare's own large card (jumbo icon / thumbnail / text) | Q21 |
| 37 | **Selection echo**, macOS style: arrowing through the List shows the selected name + grey " — Kind" in the bar; typing continues from what you typed; → or Tab takes the shown name into the box | Q22 |
| 38 | Delivery split: **Version A** = items 1–7, **Version B** = item 8, each pushed and released separately | Q23 |
| 39 | Math understands natural input on every keystroke: `2x2`, `5 times 3`, `what is 12*4`, `√16`, `3²`, `half of 80`, `20% off 50`. Extras: **inline answer** in the bar, **equation solving** (`2x+3=7`, `x^2=9`), **date & time math** (`days until 25 dec`, `now + 90 min`, `18:30 - 9:15`, `3 weeks from friday`), **exact big numbers & fractions** (`2^100`, `1/3+1/6`, `25!`) | Q24 |
| 40 | `x` between two numbers is multiplication; a letter elsewhere next to `=` is the unknown of an equation | decided by Claude |
| 41 | Send to a calculator: **Ctrl+Enter** on a math answer opens Windows Calculator with the expression pasted in; **Ctrl+Shift+Enter** opens Desmos (expression copied, Desmos has no prefill link). Equations go to Desmos with either key, since Windows Calculator can't solve them | Q24 (user note) + Claude |
| 42 | **The full Spotlight animation set**: spring pop-in/out (compositor-side scale + fade), List grows/shrinks with a spring, rows fade + slide in staggered, selection glides between rows, buttons fade in on hover, bar text cross-fades when the selection echo changes. Windows' "Animation effects" off → no animations | Q25 |
| 43 | **Automatic performance tiers** (ADR 0003): Glare measures the PC once; weak PCs (software rendering, ≤ 4 GB RAM, ≤ 2 cores, or slow glass pass) get the backdrop frozen at open + a cheaper blur; strong PCs keep the live glass. `performance` in settings: `auto` / `full` / `lite` | Q26 |
| 44 | **Flat memory**: everything Glare needs is allocated once at start (graphics, backdrop buffers) and reused; no working-set trimming on hide (it made RAM jump back up on every open); caches are bounded. The self-test reports the peak and the change in working set over 50 open/search/close cycles | user (item 5) + Claude |
| 45 | Use what the PC has: the GPU that drives the monitor (no cross-adapter copies, no waking a laptop's dGPU), WARP only without one; the compositor (DirectComposition) runs open/close animations; providers search in parallel on PCs with 4+ threads | user (item 5) + Claude |
| 46 | AI APIs: **OpenRouter** next to the local llama.cpp; still only via `ai:` / "Look with LLM" (decision 21). The key lives in **Windows Credential Manager** (`Glare/OpenRouter`), never in settings.json | Q27 |
| 47 | **Everything** (voidtools): when it's running, file names come from it over its IPC (instant, whole PC); the Windows index still answers file *contents*. Without Everything nothing changes | user (item 8) + Claude |
| 48 | **WizTree**: drives and folders get "Analyze with WizTree"; `space`, `disk space`, `wiztree D:` open it on that drive/folder | user (item 8) + Claude |
| 49 | **Uninstall**: Glare lists installed programs (Win32 + Store); `uninstall spotify` runs the program's own uninstaller, and a second action opens **Geek Uninstaller** to sweep leftovers (Geek has no command line for a specific app) | Q28 |
| 50 | **Ctrl+K action menu** on any result lists its other actions (open, show in Explorer, run as admin, copy path, Peek, WizTree, uninstall, Geek, calculator, Desmos) | decided by Claude |
| 51 | Windows, Version B: **services & processes** (start/stop/restart services, `kill chrome`, top CPU/RAM), **devices** (audio output switch, Bluetooth connect, brightness, power plans), **system info** (IP, battery, disk space, uptime, Wi-Fi networks), **Terminal/WSL/startup** (Windows Terminal + WSL profiles, startup apps, environment variables, emoji) — and "everything the PC can do": Wi-Fi, Bluetooth and the other quick toggles from the Action Center | Q29 |

### Decided while building Version B (by Claude, within the answers above)

| # | Decision |
|---|----------|
| 52 | An **explicit command** you typed (`brightness 50`, `kill chrome`, `timer 5m`, `audio`) is listed right under the answer and beats a learned Top Hit unless that pick is very strong — Enter does what you typed |
| 53 | A query holding a secret (`openrouter key …`) reaches **only** the save-key row: no web row, no LLM row, no network, not stored in history or Up-arrow recall |
| 54 | Services are controlled through an elevated PowerShell (one UAC prompt); processes listed as Windows-critical (csrss, lsass, svchost, explorer, …) are never ended — `restart explorer` is its own action |
| 55 | `close <app>` asks windows to close (like ×); `kill <app>` force-ends it and needs Enter twice |
| 56 | Startup apps are switched exactly like Task Manager (the StartupApproved registry values); machine-wide ones go through UAC |
| 57 | Bluetooth: Glare lists paired devices and connection state; connecting a specific device opens Bluetooth settings, because Windows has no public API to connect one |
| 58 | Default audio output is switched with the same (undocumented, Vista-era) policy interface the Sound settings page uses, for all three roles (console, multimedia, communications) |
| 59 | System info is offline: the local IP is found by a UDP "connect" that sends nothing; the public IP is only fetched when you press Enter on its row |

## Open questions

Tracked in the grilling session; each answer becomes a row above or an ADR in `docs/adr/`.

### Round 3 (asked 2026-11-29) — settings + speed. Version C built (0.6), D1 built (0.7), D2 built (0.8), E1 function settings built (0.9); E2 integrations still to grill.

Request, in the owner's words (shortened):
- **Settings**, in two big groups.
  - **Looks** (how it looks and feels). While changing them, a small window opens in the **top-left of
    the screen** showing exactly what the change does to the bar. Items:
    1. animations; 2. moving the bar (static or draggable, auto-align with 2+ monitors, one main monitor
    or the one with the mouse / the open program); 3. size in px (wide, tall); 4. corner roundness;
    5. hover behaviour (do the buttons appear on mouse-over); 6. **looks of previous macOS Spotlight
    versions to choose from**; 7. transparency + frost — **every look setting LToTS has**.
  - **Other**: 1. Enter on an app that's already open **switches to it (Alt+Tab) by default**, or opens a
    new one; 2. **every earlier decision becomes a toggle**; 3. everything tweakable, plus **integrations
    with other apps, not only Windows ones**.
- **Improvements**: 1. app switching as fast as possible; 2. searching uses the **P-cores** more (like
  Apple's QoS); 3. holding ↓ — the highlight must move **with** the text, not fall behind.

Answers (grilling, 2026-11-29):

| # | Decision | Source |
|---|----------|--------|
| 60 | Settings live in a **native glass settings window** drawn by Glare's own renderer (no web view); opened from the tray, Ctrl+, or typing `settings`. While a Looks setting changes, a **live copy of the real bar** with sample results shows in the top-left corner | Q30 |
| 61 | Look presets of older Spotlights, each a full preset (shape, size, glass, fonts, where it opens): **Classic 10.4–10.9** (drops from the top-right), **Yosemite→Mojave**, **Big Sur→Sequoia**, **Tahoe 26**; today's macOS 27 look stays the default | Q31 |
| 62 | Enter on an app that's already running **brings its most recently used window to the front** (restores it if minimised) — the default; **Shift+Enter always opens a new one**; a setting switches the default to "always open new" | Q32 |
| 63 | Delivery: **Version C** = scroll fix, switch-to-open-app, faster switching, P-cores; **Version D** = settings window + Looks; **Version E** = toggles for every decision + integrations. Each pushed to main and released separately; docs pushed with `[skip ci]` | Q33 |
| 64 | Position default: **monitor under the mouse**, and the bar is **draggable**: snaps to the monitor's centre lines, the spot is remembered **per monitor**; double-click the bar's empty edge resets it. Other choices in Looks: monitor of the active program, one main monitor, fixed (old behaviour) | Q34 |
| 65 | **Apple-style QoS**: typing/search/UI threads run at high QoS and *prefer* the P-cores (Intel hybrid) or the preferred cores (Ryzen CPPC) while searching; background work (prewarm, browser refresh, imports, index, clipboard prune) runs **EcoQoS** on E-cores. Soft preference (CPU sets), never a hard pin | Q35 |
| 66 | Integrations (Version E): **game launchers** (Steam, Epic, Xbox, GOG), **dev tools** (VS Code/JetBrains recent projects, GitHub repos, Terminal/SSH hosts), **media & chat** (Spotify, Discord, Telegram), **home setup** (Tailscale devices, Immich, local AI in D:\AI), plus **smart-home systems and self-hosted apps** | Q36 |
| 67 | *(superseded by 118)* Every earlier decision becomes a toggle, **except two locked ones**: secrets typed in the bar never leave the PC (53), Windows-critical processes can't be ended (54) | Q37 |
| 68 | Holding ↓: **locked + glide** — whenever the List has to scroll, highlight and text move as one piece; the highlight glides on its own only inside the visible rows. Animations tick at the **monitor's refresh rate** instead of the ~64 Hz timer | Q38 |
| 69 | "Fast switching" = **Enter → app in front** (its window is found while you type; it comes forward before the close animation) **and Alt+Space → bar ready sooner** (capture start moved off the path to the first frame) | Q39 |
| 70 | Smart home (Version E): **Home Assistant, Xiaomi Mi Home, Google Home** | Q40 |
| 71 | Self-hosted apps (Version E): **auto-detected in the background** on the owner's own Tailscale devices (Immich, Jellyfin, Nextcloud, Home Assistant, …). This is the one exception to decision 24, limited to his tailnet, and it gets a toggle like everything else | Q41 |

### Decided while building Version C (by Claude, within the answers above)

| # | Decision |
|---|----------|
| 72 | "Most recently used window" = first non-minimised match in Z-order (else a minimised one); a window belongs to the app by its AUMID (window or packaged process), its exe (the Start shortcut's target) or, for File Explorer, its Explorer window. Only windows Alt+Tab would show count (other virtual desktops excluded) |
| 73 | The switch happens the moment the bar starts closing; if Windows refuses to bring the window forward, nothing new is launched (no duplicate) unless activation clearly failed |
| 74 | Ctrl+K on an app gets "Open a new window (Shift+Enter)"; `switch_to_open: false` in settings makes Enter always open new (until Version D's window has the toggle) |
| 75 | Fast pass helpers: 0 on PCs with < 4 threads; otherwise fast cores − 1, at most 3 (9700X: 3, 3rd-gen i3: 1). Persistent threads, created once (flat memory) |
| 76 | Animation pacing waits for the vertical blank of the monitor under the bar; capped at ~285 Hz; a 50 ms timer stays as a safety net if the wait ever stalls |
| 77 | Holding an arrow key: list scroll spring 0.07 s and one row of look-ahead; single presses keep the 0.28 s feel |

### Version D grilling (2026-11-29)

| # | Decision | Source |
|---|----------|--------|
| 78 | Settings apply **live** (the bar and the top-left preview change as you drag), each setting has its own reset, plus **Reset all** and **Ctrl+Z undo** | Q42 |
| 79 | Older Mac looks change the **full layout**: Yosemite→Mojave brings back the right-hand preview pane, Classic drops from the top-right corner with categories on the left; Big Sur→Sequoia, Tahoe 26 and 27 (default) use the single-column List | Q43 |
| 80 | Sizes are in **scaled px** (DIPs: same physical size at 100 % and 150 %); the real screen pixels are shown next to the value | Q44 |
| 81 | Animations: a **global speed** and **global bounciness**, plus **on/off + speed per animation** (pop-in, close, List grow, rows sliding in, selection glide, hover buttons fade, bar text cross-fade); Windows' "Animation effects" off still turns all off | Q45 |
| 82 | Mouse (Looks → hover), each its own toggle: category buttons **Always / On hover / Never**; **row hover highlight**; **hover moves the selection**; **light follows the cursor** (the rim highlight shifts towards the mouse); **grab-hand cursor** on the bar's empty edges | Q46 |
| 83 | Colours like LToTS: **Accent** = selection highlight + buttons, **Glow** = the glass's tint colour; HSV sliders + swatches. Accent **follows the Windows accent** by default until you pick one | Q47 |
| 84 | **Named look profiles** next to the presets (macOS 27, Tahoe 26, Big Sur→Sequoia, Yosemite→Mojave, Classic, AMOLED, …). Automatic switching rules: **light/dark**, **on battery**, **per monitor**, and a **manual-only** mode | Q48 |
| 85 | Settings window: **left sidebar** (Looks, Behaviour, Integrations, About) + a **search box** that finds any setting; typing `settings blur` in the bar jumps straight to it; opens centred-right so the top-left preview is never covered | Q49 |
| 86 | Automatic profile rules exist but are **off out of the box** (manual until you turn one on) | Q50 |
| 87 | Hover defaults: **all four on** — row hover highlight, hover moves the selection, light follows the cursor, grab-hand cursor | Q51 |
| 88 | Smoothness: **Auto / Full / Balanced / Lite**. Balanced = live glass, cheaper blur, one refraction tap; Auto picks between the three | Q52 |
| 89 | Looks also gets **font**, **text size** (bar and List separately), **icon size** (still fetched pixel-exact) and **row height / density** (Compact / Normal / Roomy or px) | Q53 |
| 90 | Preview = **the real bar at real size** in the top-left corner with **sample rows** (an app, a file, a math answer, a section header), live glass over what's really behind it; you can type in it to try things | Q54 |
| 91 | Delivery: **D1** = settings window, preview, every Looks setting, profiles, Balanced, dragging; **D2** = the older Mac looks with their own layouts. Two releases | Q55 |

### Decided while building Version D1 (by Claude, within the answers above)

| # | Decision |
|---|----------|
| 92 | The preview shows while the **Looks page or a settings search** is on screen; it hides on Behaviour / Integrations / About |
| 93 | The preview never runs anything: Enter does nothing there, Esc clears back to the sample rows; it doesn't take the keyboard until you click it |
| 94 | The settings window's own glass uses the look's tint but never clearer than 55 % frost, so its text stays readable; like the bar it's left out of screen captures |
| 95 | D1 presets: **macOS 27** (default), **Clear**, **Frosted**, **AMOLED**, **Compact**, **Big** (TV); loading a preset keeps your position settings. D2 adds the older macOS looks |
| 96 | An old settings.json's look fields (glass_tint, blur, refraction, show_borders, live_backdrop, performance, theme) become the Default profile once |
| 97 | Automatic smoothness: weak PC (software rendering, ≤ 4 GB, ≤ 2 threads, glass pass > 12 ms) → Lite; glass pass > 6 ms → Balanced; else Full |
| 98 | Hover moves the selection only on real mouse movement — a resting mouse or a list scrolling under it never changes the selection |
| 99 | "Light follows the cursor" is skipped on Lite (every mouse move would cost a full glass pass on a weak PC) |
| 100 | Dragging snaps within 14 px to the monitor's vertical centre line, its horizontal centre and the default height; the spot is stored as a share of the work area (survives resolution changes) and the bar always stays on screen |
| 101 | The "grab" cursor is Windows' move cursor (Windows has no grab-hand cursor) |
| 102 | Settings read only at start (hidden folders, file results count, weather city, currency) say "after Glare restarts" |
| 103 | Undo keeps the last 200 changes; a slider drag is one undo step; the file is saved 0.4 s after the last change and on close |

### Version D2 grilling (2026-11-29)

| # | Decision | Source |
|---|----------|--------|
| 104 | **Correction of 79**: Big Sur→Sequoia gets the right-hand **preview pane** too (as the real one had); only Tahoe 26 and 27 use the single-column List | Q56 |
| 105 | The preview pane works **like macOS**: big icon or image/document thumbnail, name, kind, size, dates, path; text files show their first lines; thumbnails load as you move (bounded cache, freed on close) — an exception to ADR 0004 for those looks only | Q57 |
| 106 | Classic comes as **two presets**: **Classic Tiger** (10.4, glossy blue Aqua) and **Classic Leopard→Mavericks** (10.5–10.9, translucent white, grey category column); both drop from the screen's top-right corner with category names in a left column | Q58 |
| 107 | Fonts: the **closest Windows fonts** — Lucida Sans Unicode for Lucida Grande, Arial for Helvetica Neue, Segoe UI Variable for San Francisco; nothing bundled | Q59 |
| 108 | **Tahoe 26** preset: category buttons always shown, clearer glass with stronger refraction, slightly taller bar | Q60 |
| 109 | Two new Looks settings, **Era glass** (that macOS version's frosting / translucency instead of Liquid Glass refraction) and **Era motion** (that version's animations instead of Glare's springs); both **on** when an older Mac preset is loaded | Q61, Q63, Q64 |
| 110 | The selection highlight is **always your accent** (Windows accent unless you pick one), on every look | Q62 |

### Decided while building Version D2 (by Claude, within the answers above)

| # | Decision |
|---|----------|
| 111 | Three layouts in Looks → Text & layout: **One column**, **List + preview**, **Classic dropdown**; plus "List width with the preview" (42 % default) and "Space under the bar" (0 joins bar and List into one window) |
| 112 | The pane follows the selection 60 ms after it settles (holding ↓ doesn't read every file); it keeps at most ~24 big pictures while open, all dropped when Glare closes; with results the List is at least 300 px tall so the preview fits |
| 113 | Classic opens 6 px from the top-right corner of the work area; its dragged spot is remembered separately (`<monitor>|top-right`), so the centred looks keep theirs |
| 114 | Classic shows each category's name once, right-aligned in a left column (26 % of the width), rows to its right with 16 px icons |
| 115 | Tiger's glossy Aqua band and white search field are drawn by Glare (a gradient), no images bundled |
| 116 | Era glass: Big Sur / Yosemite = no refraction, rim light ×0.35; Leopard = at least 78 % white tint, rim ×0.15; Tiger = solid (97 %), no blur, no rim. Era motion: Classic turns off pop-in, close, List grow, rows and selection glide; Yosemite → Sequoia = no bounce, no sliding rows, quicker fades |
| 117 | Preset list: macOS 27, Tahoe 26, Big Sur → Sequoia, Yosemite → Mojave, Classic Leopard → Mavericks, Classic Tiger, Clear, Frosted, AMOLED, Compact, Big. An "Era" choice in Looks lets any look borrow an era's glass/motion |

### Version E1 grilling — function settings (2026-11-29)

| # | Decision | Source |
|---|----------|--------|
| 118 | **Supersedes 67**: not every decision becomes a setting ("mainly the look ones", done in D). Function settings = **feature switches**, **protective switches** and **Advanced numbers**. Switching something off only disables it; no alternative behaviours are built (except decision 122) | Q65, Q66 |
| 119 | Feature switches: **each search source on/off** (apps, Windows settings, files index, Everything, recent files, browser history per browser, clipboard, emoji, Windows controls, …); **learning & prewarm** (learning on/off, prewarm on/off, Windows-history import per source); **bar behaviours** (selection echo, inline math answer, Tab completion + its word lists, wrong-layout fix, explicit commands beat learning); **tools & keys** (`command:` on/off, pwsh vs Windows PowerShell, clipboard Enter pastes vs copies, Ctrl+Enter target for math, a Quick Keys editor) | Q67 |
| 120 | Protective switches, each turned off only after a **warning + second click** (back on = one click): **double Enter for risky actions**, **skip password-manager clipboard content**, **network only when asked**. Still locked: secrets never leave the PC (53), Windows-critical processes can't be ended (54) | Q68, Q69 |
| 121 | **Advanced** section with Glare's internal numbers (typing debounce, learning half-life, prewarm threshold, results per section, clipboard history size/age, update check interval, refresh intervals…), each with reset | Q70 |
| 122 | "Network only when asked" off = Glare may fetch while you type: **definitions of single words** (dictionaryapi.dev), **time & weather for place names** (open-meteo.com), **looser currency** (`$100`, open.er-api.com) and **web search suggestions** (your search engine). The warning names these sites | Q72 |
| 123 | Switching off something that stores data (learning, clipboard history, browser history, imported Windows history) **keeps** what's stored; each gets its own **Forget** button (with confirm) | Q71 |

### Decided while building Version E1 (by Claude, within the answers above)

| # | Decision |
|---|----------|
| 124 | The function settings live on the **Behaviour** page in sections: Bar, Search sources, Browsers, Learning, Tools & keys, Quick Keys, Safety & privacy, Stored data, Advanced (next to the existing Opening apps, Keyboard, Search, Live answers, AI) |
| 125 | Switches are global (one set, in `switches` of settings.json), not per look profile |
| 126 | Rows that "network only when asked = off" adds (definitions, place time/weather, suggestions) go under **Web** with low scores, so they never push apps or files down; a place needs an exact match of its name. Web suggestions also have their own source switch |
| 127 | Turning the Clipboard source off also stops recording new items. With the AI rows off, a typed API key still reaches only its save row (decision 53 stays locked) |
| 128 | Forget buttons can't be undone (they say so and need a second click); every other change can |
| 129 | Quick Keys are edited as `key = url` rows; emptying a row deletes it; × deletes too |
| 130 | Ctrl+K's "Open in Windows Calculator" / "Graph in Desmos" rows always do what they say, whatever Ctrl+Enter is set to |

### 0.10 performance fix (2026-11-29)

Found on the owner's PC: with the bar open and idle, glare.exe used 10–18 % of the RTX 5080 and the bar
could stay open unfocused (opened as a second Glare.exe while Task Manager held the foreground) forever.
The owner asked for "a new version with the fixes".

| # | Decision | Source |
|---|----------|--------|
| 131 | **Live glass redraws at most once per refresh, and only when the screen changes behind the bar**: a captured frame is applied on the next vblank tick (not straight away on the UI thread); frames whose dirty regions miss the bar's window are skipped; capture is capped at **30 frames/s** (blurred, so it looks the same) | owner: "make me a new version with the fixes" |
| 132 | The bar's own Present **never blocks the UI thread**; a frame the swap chain can't take yet is drawn again on the next tick. Ticks redraw only when something inside the glass changed (pop-in/close stay compositor-only) | same |
| 133 | A bar that opens **without keyboard focus** (Windows refused the switch) closes when the user switches to another window, or after 8 s unless the mouse is on it. A second Glare.exe hands the foreground to the running one (`AllowSetForegroundWindow`) | same |

### 0.11 stability, startup, display scaling & speed grilling (2026-12-01)

| # | Decision | Source |
|---|----------|--------|
| 134 | **Startup Registration synced with Task Manager**: Glare registers in `HKCU\...\Run\Glare` (enabled by default on fresh install; never overrides an existing Task Manager disable on upgrade). Both Settings → Behaviour and the tray toggle read/write `HKCU\...\Explorer\StartupApproved\Run\Glare` while keeping the `Run` value intact so Glare stays controllable from Task Manager and never disagrees with it | Q1 |
| 135 | **Section Header highlight bug**: selection highlight pill is structurally prevented from landing on, crossing, overshooting onto, or stopping on a Section Header (section-bounded spring clamp, header-crossing snap, and header-exclusion guard in rendering) | Q2 |
| 136 | **Committed Enter (Smart Wait)**: pressing Enter while typing fast drains queued `WM_CHAR` messages, matches exact query generation, and waits silently (no `"Searching…"` or extra footer status text) for up-to-date fast-pass results (and cold Start menu app list if still loading). Launches immediately on any real match; bypasses the 110 ms debounce and waits up to 1.5 s for slow providers only when fast pass has no strong match. `Esc` or further typing cancels; `confirm` actions still require a second Enter | Q3, Q11 |
| 137 | **Launch no matter what & Emergency Fallback** (ADR 0008): minimal plain-GDI fallback window with zero D3D11/DComp/D2D/DWrite activates automatically if GPU + WARP fail or repeat GPU losses occur; hung singleton instances (~500 ms ping) are terminated and replaced on relaunch; early `WA_INACTIVE` (< 200 ms) is ignored; pop-in starts at 0.15 opacity and forces 1.0 after 250 ms | Q4, Q5 |
| 138 | **Display Auto-Fit & off-screen detection**: adapts to displays of various sizes (**prioritizing a wider Bar**), caps Panel max height so results never extend below the monitor work area / taskbar, and flips the Panel upward above the Bar when near the bottom edge. Controlled by *"Fit to screen"* in Looks → Position (on by default) | Q8 |
| 139 | **Two-layer Local Index (single startup pass)** (ADR 0007, supersedes #13): Boot Snapshots on disk for all fast providers (Apps, Settings + Control Panel, Recent, Browsers, Programs, Terminal/WSL) plus a bounded Local File Index of main user folders + configurable extra folders, refreshed **once at program startup** on EcoQoS (plus manual *"Rebuild local index now"* button; no continuous watcher/crawler; auto-skipped on ≤ 4 GB RAM PCs per ADR 0003) | Q10 |
| 140 | **Hot Query Cache**: tracks top frequent local queries/prefixes from `glare.db` and preloads ranked local results, shell icons, and open-window targets into RAM right after startup (refreshed on index/learning changes; toggleable in Behaviour; cleared by Forget; network stays explicit-only per #24) | Q9 |
| 141 | **Audit performance & stability fixes**: cached `RecentProvider`, pre-normalized provider indexes, cached `wt_available()`, `powercfg`/Bluetooth moved off fast pass, off-UI-thread clipboard capture & Peek/pane I/O, batched SQLite `record_pick`, cached compiled HLSL shaders, hardware-keyed cached `bench_glass`, reused D2D brush, single-layout row drawing, prioritized/cancellable icon worker, negative-edge `apply_live_frame` alignment, `DXGI_ERROR_DEVICE_HUNG` recovery, `WM_SETTINGCHANGE`/`WM_DPICHANGED` handling | Q6, Q7 |

### 0.11 crash fix (2026-12-02)

Owner: "check the current version of glare, it crashes and does not work, fix it". 0.11 registers the Run key on
every start, so at login both it and LeanStartup start Glare. The second copy pinged the first for 500 ms and,
if the first was still starting (graphics init, GPU benchmark), **terminated it** inside a graphics stage. The
breadcrumb left behind made the next start report "Glare crashed last time" and step the graphics level down,
again on every login, until the bar ran in a lowered level or the Emergency Fallback.

| # | Decision | Source |
|---|----------|--------|
| 142 | A second Glare.exe replaces the running one **only when it is really hung**: at least 30 s old and no answer to pings for ~6 s. A `--background` launch (Run key, LeanStartup) never replaces anything. Graphics levels lowered by 0.11's false takeovers are reset to Full once (`GRAPHICS_EPOCH` 2) | owner: "fix it" + Claude |

### 0.12 Quiet Start & hover grilling (2026-12-09)

Owner: "booting into Win11 takes up to 30 s because of Glare; most Windows PCs have a few slow cores" and "hovering a
result should only highlight it — right now it scrolls onto it and opens it". glare.log of 2026-12-09 showed 28 s
between the CPU line and `tier Full`: the UI thread was blocked in graphics init while its window already existed.

| # | Decision | Source |
|---|----------|--------|
| 143 | Startup goal: Glare's window **never blocks** (message loop running within ~0.1 s of start, whatever the driver does) **and** Task Manager shows **Low** startup impact | Q1 |
| 144 | **Quiet Start** for `--background` launches: lock, settings, tray, hotkey, window, message loop only; graphics and all warm-up wait until boot settles (≥ 60 s after sign-in and the CPU mostly idle), then run **one task at a time on one low-priority thread**; searches meanwhile use the Boot Snapshots | Q2 |
| 145 | A second `--startup`/`--background` Glare exits at once (one window lookup, no waiting, no ping; it still posts the "show" the Start menu shortcut relies on). The Run key now says `--startup` (= Quiet Start; old `--background` entries are rewritten, Task Manager's on/off kept); a `--background` launch < 3 min after Windows started also Quiet Starts. The owner removes Glare from LeanStartup (the Run key covers it) | Q3 + Claude (Start menu shortcut uses `--background`) |
| 146 | glare.log gets one startup-timing line (ms per step) every start | Q4 |
| 147 | **Hover never moves the Selection** and never scrolls the List; the "Hover moves the selection" setting is removed (reverses #82/#87/#98 for that item) | Q5 |
| 148 | Terms: **Selection**, **Hover Highlight**, **Quiet Start** (GLOSSARY.md) | Q7 |
| 149 | **One click on a row opens it** (= arrows to it + Enter); hovering alone never does anything | Q6, Q8 |
| 150 | Alt+Space during Quiet Start: opens **instantly as the plain Emergency Fallback** while graphics set up on a background thread; that open stays plain, the next one has glass; the UI thread never waits on the driver | Q9 |
| 151 | Quiet Start only for `--background`; a manual start, update or crash restart sets up graphics at once (off the UI thread) and starts the warm-up immediately (still one task at a time) | Q10 |
| 152 | Boot has settled = **≥ 60 s since sign-in and CPU mostly idle for ~5 s**, or 5 min at the latest. Warm-up order: graphics → apps + Windows history import → settings/programs/terminal → recent/browsers → Local File Index → Hot Cache (once) → prewarm top apps → update check | Q11 |
| 153 | Boot Snapshots load on the **first Alt+Space or at warm-up**, whichever comes first (near-zero disk in the first minute) | Q12 |
| 154 | Search helper threads are created on the **first search**; the warm-up never uses them | Q13 |

### 0.12 Updating grilling (2026-12-09)

Owner: "it just says there is a new version but it does not update". The old updater: download into RAM (a dropped
connection still counted), hidden PowerShell waits 20 s then copies, and on failure deletes the download and restarts
the old exe silently; the balloon click often doesn't arrive on Windows 11.

| # | Decision | Source |
|---|----------|--------|
| 155 | **No script**: download to `Glare.new.exe`, check it (GitHub's exact size + exe header), swap by renaming (`Glare.exe` → `Glare.old.exe`, new → `Glare.exe`; names go back on any error), start the new one with `--updated=<pid>`; it waits for the old one, deletes `Glare.old.exe`, says "Glare updated". Every step logged; a failure notifies the reason | Q1 |
| 156 | **Automatic install** (switch "Install updates automatically", on by default): once the bar has been closed ≥ 1 min and nothing of the owner's runs in Glare; the tray item stays as the manual way (supersedes "notify + one click", #26) | Q2 |
| 157 | Same branch as Quiet Start, no version bump; the installed build has the old updater, so the fixed build is installed by hand once | Q3 |

### 0.13 Sharp logo & screenshots grilling (2026-12-12)

Owner: "update the logos of the app and the settings so that everything is a vector … so they scale correctly on a 4K
monitor, I don't want to see pixels" and "make the app able to be snapshotted with Win+Shift+S". Facts found first:
`glare.ico` had 16–256 px PNG frames but every caller used `LoadIconW` (always the 32 px frame, stretched by
Windows); the settings window's own icons are Segoe Fluent Icons glyphs (already vector); the bar and the settings
window called `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` so their live glass never captured itself, and the
bar closed the moment the Snipping Tool overlay took focus.

| # | Decision | Source |
|---|----------|--------|
| 158 | **Vector master logo**: `assets/glare.svg` (faithful redraw: squircle, rainbow-ring lens, handle, highlight) + `assets/glare-small.svg` (thicker ring/handle, no highlight) for ≤ 24 px. Direct2D-safe SVG (ring = 72 arc segments, highlight/shadows = radial gradients, no filters, size from `viewBox` only). `tools/icongen` renders a committed `glare.ico` with every small/big icon size for 100–400 % (16 … 112, 128, 256); no build dependency, CI unchanged. **Every place asks for its exact size** (`win/appicon.rs`): tray (taskbar's DPI, refreshed on DPI/display/setting changes and `TaskbarCreated`), settings window small + big icon per monitor DPI, window classes, notifications (the Glare logo, big), fallback window; the .exe / Start menu take the new ICO | Q1–Q3 (round 1) |
| 159 | **About page header**: the logo drawn as a true vector by Direct2D's SVG renderer (`ID2D1DeviceContext5::DrawSvgDocument`, no new crate) + "Glare" + version | Q4 (round 1) |
| 160 | **The bar is always in screen captures** (Win+Shift+S, PrtSc, ShareX, OBS, timed snips). Its glass is a frozen snapshot that keeps refraction: grabbed while it is hidden (open) or briefly hidden from captures (one grab on resize/reopen; the whole drag). No refresh while open. The Looks "Live glass" setting and the bar's live capture are **removed** (Windows' own DWM blur was offered and turned down: no refraction) | Q5 (round 1), Q1 (round 2), Q1–Q2 (round 3) |
| 161 | **The bar stays open while a screenshot tool has focus** — Snipping Tool (Win+Shift+S, PrtSc, Win+Shift+R), ShareX, Greenshot, Lightshot — so it is in rectangle, window and video snips; afterwards the normal rules apply (focus back on the bar → as usual; anything else in front → it closes) | Q6 (round 1), Q4 (round 2) |
| 162 | **The settings window gets live glass** with the bar's old optimizations from the start: Windows.Graphics.Capture of its monitor, dirty regions (frames that don't touch it cost nothing), 30 fps cap, copy + blur + redraw on the next vblank of `glare-vsync`, nothing while minimised or fully covered by the window in front, snapshot glass on Lite / Snapshot / Software levels and low-end PCs. It is hidden from captures **except while snipping**: Win+Shift or PrtSc with the window focused freezes its glass and shows it to captures until the snip is over | Q7 (round 1: "make me a live glass, work on optimizations straight away"), Q2–Q3 (round 2) |
| 163 | Shipped as **0.13 on its own branch + PR** (not pushed to main); CI builds and runs the show test, the owner checks a real Win+Shift+S | Q8 (round 1) |

### 0.13 Fresh launches (2026-12-15)

Owner: "when I launch PowerShell through Glare after changing the paths, I want a refreshed version with all the paths
working, the same way I launch it through the Windows 11 menu". Facts found first: a program inherits the environment
of the one that starts it; Explorer rebuilds its own when a variable changes, Glare kept its copy from sign-in. And
Enter on an app that's already open switches to its old window (decision 62), which has the old PATH too.

| # | Decision | Source |
|---|----------|--------|
| 164 | **Fresh Environment**: right before starting anything, Glare rebuilds its environment from Windows (`CreateEnvironmentBlock`: machine + user + session variables, PATH merged), so every app, `command:` and a restarted Explorer get today's PATH. Also when the bar opens (`env path`). Variables that Windows never gave are left alone | user + decided by Claude |
| 165 | **Terminals always open a new window** on Enter (PowerShell, Command Prompt, Windows Terminal, WSL, Git Bash, …); every other app still switches to its open window (narrows decision 62) | Q1 |
| 166 | Goes into the open 0.13 branch, not straight to main | Q2 |

### 0.12.1 Local App Link (2026-12-12, asked while grilling IELTS Studio)

Owner wants his IELTS Studio (a local web app on the same PC) to use Glare's AI setup instead of asking for an API key,
and to let Glare start the local model for it. (Numbered 158–160 on main until 0.13 was merged with it.)

| # | Decision | Source |
|---|----------|--------|
| 167 | **Local App Link**: another program on the same PC can ask Glare to start its local AI with a `WM_COPYDATA` window message (`ai.ensure`, `ai.status`). No port, no network; same model choice and idle stop as `ai:`. Glare on OpenRouter answers "AI is off" and the caller uses OpenRouter itself | IELTS Studio grilling |
| 168 | Opening IELTS Studio from the bar needs no Glare code: IELTS Studio installs a Start-menu shortcut, which Glare's app index already finds | IELTS Studio grilling |
| 169 | Pushed straight to main as 0.12.1 (owner's choice), separate from the open 0.13 branch | IELTS Studio grilling |

Version E2 (integrations) gets its own grilling round before it is built.

LToTS look settings to carry over (from `ThemeConfig`/LookScreen): theme presets, named look profiles,
reset, accent + glow colour (HSV + swatches), blur, refraction, frost/tint, rim light, corner roundness,
dark mode, AMOLED pure black, smoothness (Auto/Full/Balanced/Light), slider outlines, "everything changes live".

## Versions after the first three builds

- **0.13 — sharp logo & screenshots** — vector master logo + generated ICO with every DPI size, exact-size icons in
  tray/taskbar/Alt+Tab/notifications, vector logo on About; the bar is in screenshots (frozen refracting glass) and
  stays open for screenshot tools; the settings window gets optimized live glass, shown to captures while snipping.

- **0.11 — stability, startup, display auto-fit & speed** — Task Manager–synced Startup Registration (Settings + tray),
  Section Header highlight fix, silent Committed Enter (Smart Wait), plain-GDI Emergency Fallback (ADR 0008) & hung-instance
  takeover, Display Auto-Fit prioritizing a wider Bar with bottom clamping & upward flip, single-startup Local Index + Boot
  Snapshots (ADR 0007), Hot Query Cache for frequent local queries, plus deep audit performance & stability hardening.
- **0.10 — performance fix** — live glass: one redraw per refresh at most, none when the change isn't behind the
  bar, 30 fps capture cap; non-blocking Present; no redraws for the pop-in; an unfocused bar no longer stays open.
- **Version E1 (0.9)** — function settings: every search source and browser on/off, learning/prewarm/imports,
  bar behaviours, tools & keys, a Quick Keys editor, protective switches with warn + confirm, Forget buttons and
  the Advanced numbers.
- **Version D2 (0.8)** — the older macOS Spotlights as full presets: Tahoe 26, Big Sur → Sequoia and Yosemite → Mojave
  (list + preview pane), Classic Leopard → Mavericks and Classic Tiger (dropdown from the top-right corner), with
  Era glass and Era motion settings.
- **Version D1 (0.7)** — native glass settings window (sidebar + search, live changes, undo), the real bar as a
  top-left preview, every Looks setting (size, corners, font/text/icon/row size, glass, colours, smoothness with
  Balanced, per-animation speed, mouse behaviour, position + dragging), look profiles with presets and rules.
- **Version C (0.6)** — scroll highlight locked to the list while it scrolls + vblank-paced animations,
  Enter switches to an already-open app (Shift+Enter = new), bar ready sooner (live capture deferred),
  Apple-style QoS with the fast search pass spread over the P-cores.
- **Version A (0.2)** — items 1–7: bar-only open, single-column List, selection echo, crisp icons + Peek, new calculator, Spotlight animations, performance tiers + flat memory.
- **Version B (0.3)** — item 8: OpenRouter, Everything, WizTree, uninstall + Geek, Ctrl+K actions, Windows services/devices/system info/terminal.
- **0.5.11 — the startup crash, found by the first crash report**: `Snap::free` recursed through `Drop` and overflowed the stack on every first open (since 0.2). Fixed; Glare bugs no longer lower the graphics level; CI runs the real app (`--showtest`).
- **0.5 — crash reports** (ADR 0006): a report per crash naming the function + source line, module, GPU/driver, stacks; symbol table appended to Glare.exe; panics in one part are contained (report + keep running).
- **0.4 — adaptive & crash-proof** (ADR 0005): fixes the startup crash on fast GPUs (0.3.7 died on the first open in Full tier), crash log + automatic graphics step-down + self-restart, hotkey takeover, install handoff, CI tests Full tier + live capture and crash recovery.

Version A shipped as 0.2.5 (2026-11-28): every self-test check passed on CI, including the flat-memory check (drift −6 MB over 50 rounds).

## Builds (milestones) — all three shipped 2026-11-28

1. **Build 1 — Core + Files** (first install, replaces Flow Launcher)
   liquid-glass bar and panel with live refraction, apps, every Windows setting / Control Panel task / system tool,
   calculator + units, learning ranking, Tab autocomplete, wrong-layout fix, Windows-index file search with previews,
   imported histories (typed history, UserAssist, recent files).
2. **Build 2 — Do-stuff**: clipboard history, quick actions, timers/reminders, `command:` PowerShell, registry jump.
3. **Build 3 — Connected**: `ai:` / "Look with LLM" chat with on-demand llama.cpp, weather/currency/dictionary/time,
   browser bookmarks + history, update notifications.
