# Glare

A liquid-glass, Spotlight-style launcher for Windows 11, written in Rust and drawn natively with
Direct3D 11 + DirectComposition + DirectWrite. Press **Alt+Space**: a glass bar pops up, and results
grow underneath it in a single list as you type, just like Spotlight on macOS.

## Install

Download `Glare.exe` from the [latest release](https://github.com/OctoPas647/glare/releases/latest) and run it once.
It copies itself to `%LOCALAPPDATA%\Programs\Glare` (closing an older Glare first), adds a Start menu entry, registers to start with Windows (synced live with **Task Manager → Startup apps** and **Settings → Behaviour**), and sits in the tray.

## What it finds

| Type | Examples |
|------|----------|
| Apps (Win32 + Store) | `spo` → Spotify, `vsc` → Visual Studio Code, `wt` → Windows Terminal |
| Every Windows setting | `night light`, `mouse pointer speed`, `uninstall`, Control Panel tasks, `gpedit`, `services` |
| Registry | `HKLM\Software\Microsoft` opens Registry Editor at that key |
| Files & folders | names **and contents**, from the Windows Search index; `docs:`, `pics:`, `music:`, `videos:`, `folders:` |
| Paths | `C:\Users\`, `%appdata%`, `~\Downloads` list what's inside |
| Calculator | `2x2`, `5 times 3`, `what is 12*4`, `√16`, `3²`, `half of 80`, `20% off 50`, `80 + 15%`, `sin(30°)`, `0xff to bin` — the answer appears in the bar as you type (`= 4`) |
| Exact numbers | `2^100`, `25!`, `1/3 + 1/6` (→ 0.5), `1/7` (shows the fraction too), `gcd(12, 18)` |
| Equations | `2x+3=7` → x = 2, `x^2=9` → x = ±3, `x^2-2x-1=0` → 1 ± √2, `sin(x)=0.5`, `2+2=5` → False |
| Dates & times | `days until christmas`, `days until 25 dec`, `how long until 18:00`, `days since 1 jan`, `now + 90 min`, `18:30 - 9:15`, `3 weeks from friday`, `2 days ago`, `what day is 25.12.2027`, `week number` |
| Units | `5 km to mi`, `100f in c`, `2 cups in ml`, `1.5 gb to mb`, `60 mph` |
| History | your Glare searches plus File Explorer search, Win+R and address-bar history |

Typed in the wrong keyboard layout? `ызщешан` still finds Spotify.

## Keys

| Key | Does |
|-----|------|
| Enter | open / run (on an answer: copy it). An app that's already open is **switched to** — its last used window comes to the front, like Alt+Tab. Terminals (PowerShell, cmd, Windows Terminal, WSL, Git Bash) always open a new window. Everything starts with your current PATH and variables, like from the Start menu |
| Shift+Enter | open a new window of the app, even if it's already open (`"switch_to_open": false` makes this the default) |
| Ctrl+Enter | show in Explorer (on an answer: open it in Windows Calculator) |
| Ctrl+Shift+Enter on an answer | graph it in Desmos (copied, paste with Ctrl+V) |
| Shift+Space / Ctrl+Y | Peek: big preview of the selection (QuickLook if you have it) |
| ↑ on an empty bar | bring back your last search |
| Ctrl+Shift+Enter | run as administrator |
| Tab / → | accept the grey completion (all / next word), or take the selected name into the box |
| ↑ ↓, PgUp PgDn | move — the bar shows the selected name + its kind, like macOS |
| Ctrl+1…4 | Applications / Files / Actions / Clipboard |
| Ctrl+C | copy the result (path, answer) |
| Shift+Delete | forget a history entry |
| Ctrl+K / right-click | everything else you can do with the result: show in Explorer, run as admin, copy path, analyze with WizTree, uninstall, Geek Uninstaller, calculator, Peek |
| Esc | clear, then close |
| Ctrl+, | settings window |

## It learns

Glare remembers which result you pick for which letters (so `s` becomes Spotify for you), how often and
at what time of day you open apps, and imports Windows' own launch counts on first run. It uses this to
rank results — the bar itself always opens empty, without suggestions. Likely picks are **prewarmed** into the file cache so they open faster — this uses
standby memory only. Everything stays in `%LOCALAPPDATA%\Glare\glare.db`; nothing you type leaves the PC
unless you pick "Search the web".

## Fast on any PC

Glare searches on the CPU's fast cores, like macOS does: on Intel P/E-core CPUs the typing and
search threads prefer the P-cores and the providers of each keystroke run side by side on them,
while background work (prewarm, browser refresh, the app list, startup indexing) runs as EcoQoS on the E-cores. On CPUs
with one core type (e.g. Ryzen) Windows puts the search on the CPU's preferred cores. Animations run
at your monitor's refresh rate, and holding ↓ moves the highlight together with the list.

At startup, Glare loads on-disk **Boot Snapshots** immediately so apps, settings, recent files, browsers and tools are searchable right away, runs one background EcoQoS refresh pass to keep a bounded **Local File Index** of your main user folders fresh (auto-skipped on ≤ 4 GB RAM PCs; no continuous crawler), and preloads ranked local answers, icons and window targets for your most frequent queries in a **Hot Query Cache**. Pressing Enter while typing fast drains pending characters and waits briefly if needed so Glare launches the exact match you typed.

Glare adapts to monitors of any size (**Display Auto-Fit**, prioritizing a wider search bar), caps panel height so results never fall off the bottom of the screen, and flips the panel upward above the bar when placed near the bottom edge.

Glare measures the PC once (cached per GPU/CPU). On a strong PC the glass refracts a live view of what's behind it;
on a weak one (no GPU, ≤ 4 GB RAM, dual-core — think 3rd-gen i3 with 2 GB) the backdrop is frozen when
Glare opens and the blur is cheaper, so typing and animations stay smooth. Memory is allocated once and
reused, so it stays flat while you use Glare (the self-test checks this on every build). Force a tier with
`"performance": "full"` or `"lite"` in settings. Turning off Windows' *Animation effects* turns off Glare's
animations too.

## Never dead, adapts to the PC

If anything in the graphics ever crashes (a GPU driver, screen capture, a lost GPU), Glare writes what
happened to `%LOCALAPPDATA%\Glare\glare.log`, restarts itself and steps down one level:
**Full** (live glass) → **Snapshot** (glass over a snapshot) → **Lite** → **Software** (no GPU driver at
all) → **Emergency Fallback** (a minimal plain-GDI bar with zero GPU/DirectComposition dependencies, so Glare still opens even if the entire GPU stack is broken). Launching Glare again also detects and replaces a hung background instance automatically. The tray menu shows the level and has **Try full glass again** and **Open log file**.

Every crash leaves a **crash report** in `%LOCALAPPDATA%\Glare\crashes` that starts with what to fix:
the function and source line, the module that crashed (GPU driver? Windows? an overlay?), what Glare was
doing, your GPU + driver version, monitors and the end of the log. Click the notification to open it, or
use tray → **Open last crash report** / **Copy last crash report**. A bug in one part (a search provider,
the icon loader) is caught: it gets a report and Glare keeps running.

**Screenshots**: the bar shows up in Win+Shift+S, PrtSc, ShareX, Greenshot, Lightshot and OBS captures, and stays
open while a screenshot tool has focus, so rectangle, window and video snips catch it. The settings window has live
glass; press Win+Shift+S or PrtSc while it is focused and it shows up in that snip too.

If another launcher (Flow Launcher, PowerToys Run…) holds Alt+Space, Glare tells you which one, listens
on **Ctrl+Alt+Space** meanwhile (`fallback_hotkey`), and takes Alt+Space by itself as soon as it's free.

## Settings

**Ctrl+,** in the bar, tray → **Settings…**, or type `settings` — and `settings blur`, `settings width`, … jumps
straight to one. A glass window with **Looks**, **Behaviour**, **Integrations** and **About** and a search box.
Everything changes live: while you're on Looks, the real bar sits in the top-left corner with a few sample
results so you see each change (click it to type). Every setting has its own reset; **Ctrl+Z / Ctrl+Y** undo
and redo.

Looks has size (width, bar height, List height), corners, font and text/icon/row sizes, glass (blur,
refraction, frost, rim light, borders, light/dark, AMOLED black), accent and glow colours, smoothness
(Automatic / Full / Balanced / Lite), animations (global speed + bounciness, each animation on/off with its
own speed), the mouse (category buttons always / on hover / never, row highlight, hover selects, light follows
the cursor) and position (which monitor, draggable with snapping, remembered per monitor — double-click an
empty edge of the bar to reset). Save looks as **profiles**, load **presets**, and let profiles switch by themselves in light/dark mode, on
battery or per monitor.

Presets include the older macOS Spotlights, each with its own layout: **Tahoe 26**, **Big Sur → Sequoia** and
**Yosemite → Mojave** (a list with a preview pane on the right), **Classic Leopard → Mavericks** and **Classic
Tiger** (a dropdown from the top-right corner, category names on the left). **Era glass** and **Era motion** make
them look and move like that macOS — turn either off to keep Glare's liquid glass or springs. Plus Clear,
Frosted, AMOLED, Compact and Big.

**Behaviour** switches every search source on or off (apps, Windows settings, files, Everything, recent files,
each browser, clipboard history, PowerShell, live answers, the Windows controls…), learning, prewarm and the
Windows-history import, the bar's habits (selection echo, inline answer, Tab completion and its word lists, the
wrong-layout fix), which PowerShell `command:` uses, what Enter does on clipboard rows and Ctrl+Enter on math,
and has a Quick Keys editor. **Safety & privacy** switches (double Enter for risky actions, skipping
password-manager clipboard content, network only when asked) warn you and need a second click to turn off.
**Stored data** has Forget buttons, and **Advanced** exposes Glare's internal numbers (typing pause, learning
half-life, results per section, clipboard history size, refresh intervals…).

Everything is also in `%APPDATA%\Glare\settings.json` (tray → Settings file).

## Actions, clipboard, PowerShell, AI (builds 2–3)

| Type | Examples |
|------|----------|
| Clipboard history (Ctrl+4) | text, files and images; Enter pastes into the app you came from, Ctrl+Enter copies, Ctrl+P pins, Shift+Del forgets. Password-manager content is never recorded |
| Actions (Ctrl+3) | `timer 10m`, `remind me at 18:30 to train`, `remind me in 20 min to call mom`, `lock`, `sleep`, `restart` (Enter twice), `volume up`, `next track`, `wifi off`, `bluetooth on`, `dark mode`, `empty recycle bin`, `screenshot`, `downloads` |
| Notes & mail | `note buy protein` appends to *Documents\Glare Notes.md*; `email someone@x.com subject` |
| Quick Keys | `yt cats`, `gh`, `maps sofia`, `tr hello` — add your own in settings (`{q}` = what you type after the key) |
| PowerShell | `command: Get-Process` runs in a fresh PowerShell (pwsh 7 if installed), output streams into the panel, `cd` is remembered; Ctrl+Enter opens a terminal, Ctrl+Shift+Enter runs as admin; deleting/formatting/power commands need Enter twice; Esc stops |
| Local AI | `ai: question` or the **Look with LLM** row (off otherwise). Talks to llama.cpp at `127.0.0.1:9931`; if nothing is running Glare starts `llama-server` with the newest model in `D:\AI` and stops it after 10 idle minutes. Enter asks follow-ups, Esc ends the chat |
| Live answers (only when you clearly ask) | `100 usd to eur`, `time in tokyo`, `weather`, `weather london`, `define serendipity` |
| Browsers | bookmarks + history from Chrome, Brave, Vivaldi, Opera/GX and Firefox (read locally) |

## The rest of Windows (Version B)

| Type | Examples |
|------|----------|
| Everything | when [Everything](https://www.voidtools.com) is running, file names come from it — instant, whole PC (the Windows index still finds text *inside* files). `everything report.pdf` opens Everything on that search |
| Disk space & WizTree | `space` / `disk space` lists drives with free space (Enter analyzes with WizTree); `wiztree D:`, `analyze C:\Games`; folders get "Analyze with WizTree" in Ctrl+K |
| Uninstall | `uninstall spotify` runs the program's own uninstaller (Enter twice); Ctrl+K or the next row opens Geek Uninstaller to sweep leftovers. `uninstall` alone lists everything installed (Win32 + Store) |
| Services | `service spooler`, `restart spooler`, `stop wuauserv`, `start bits` (asks for admin) |
| Processes | `kill chrome` (force, Enter twice), `close discord` (lets it save), `top ram`, `top cpu`, `restart explorer` |
| Sound | `audio` lists outputs — Enter switches (e.g. to your WF-1000XM6); `switch to headphones`; `volume 30`, `volume up` |
| Screen | `brightness 60`, `brightness up` — laptop panel and external monitors (DDC/CI) |
| Power | `power plan`, `high performance`, `balanced` |
| Bluetooth | `bluetooth` lists paired devices and whether they're connected |
| Quick toggles | `airplane mode on/off`, `mobile hotspot on/off`, `wifi on/off`, `bluetooth on/off`, `quick settings`, `notification center`, `project` (second screen), `cast`, `live captions`, `voice typing`, `task view`, `show desktop`, `widgets`, `magnifier` |
| System info | `ip` (local IPv4/IPv6; public IP only when you press Enter on it), `battery`, `uptime`, `specs` (Windows, CPU, RAM, GPUs), `wifi` (current network, saved networks — Enter connects) |
| Terminal & WSL | your Windows Terminal profiles (`terminal ubuntu`, `wt powershell`) and WSL distros (`wsl`, `ubuntu`) |
| Startup apps | `startup` lists what starts with Windows; Enter turns it on/off exactly like Task Manager |
| Environment | `env`, `env path` (every PATH entry), `%appdata%`, "Edit environment variables" |
| Emoji | `emoji fire`, `:thumbs up` — Enter pastes into the app you came from |
| OpenRouter | `openrouter key sk-or-…` saves your key in **Windows Credential Manager** (never in settings or history), `use openrouter` / `use local ai` switches what `ai:` asks, `openrouter model google/gemini-2.5-flash` picks the model (default `openrouter/auto`) |

Updates: Glare checks this repo's releases daily and shows a notification; click it (or the tray menu) to install.

Design decisions: [`docs/CONTEXT.md`](docs/CONTEXT.md) and [`docs/adr/`](docs/adr).
