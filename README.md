# Glare

A liquid-glass, Spotlight-style launcher for Windows 11, written in Rust and drawn natively with
Direct3D 11 + DirectComposition + DirectWrite. Press **Alt+Space**.

## Install

Download `Glare.exe` from the [latest release](https://github.com/OctoPas647/glare/releases/latest) and run it once.
It copies itself to `%LOCALAPPDATA%\Programs\Glare`, adds a Start menu entry and sits in the tray.

## What it finds

| Type | Examples |
|------|----------|
| Apps (Win32 + Store) | `spo` → Spotify, `vsc` → Visual Studio Code, `wt` → Windows Terminal |
| Every Windows setting | `night light`, `mouse pointer speed`, `uninstall`, Control Panel tasks, `gpedit`, `services` |
| Registry | `HKLM\Software\Microsoft` opens Registry Editor at that key |
| Files & folders | names **and contents**, from the Windows Search index; `docs:`, `pics:`, `music:`, `videos:`, `folders:` |
| Paths | `C:\Users\`, `%appdata%`, `~\Downloads` list what's inside |
| Calculator | `2^10`, `80 + 15%`, `15% of 80`, `sqrt(2)`, `sin(30°)`, `0xff to bin` |
| Units | `5 km to mi`, `100f in c`, `2 cups in ml`, `1.5 gb to mb`, `60 mph` |
| History | your Glare searches plus File Explorer search, Win+R and address-bar history |

Typed in the wrong keyboard layout? `ызщешан` still finds Spotify.

## Keys

| Key | Does |
|-----|------|
| Enter | open / run |
| Ctrl+Enter | show in Explorer |
| Ctrl+Shift+Enter | run as administrator |
| Tab / → | accept the grey completion (all / next word) |
| ↑ ↓, PgUp PgDn | move |
| Ctrl+1…4 | Applications / Files / Actions / Clipboard |
| Ctrl+C | copy the result (path, answer) |
| Shift+Delete | forget a history entry |
| Esc | clear, then close |
| Ctrl+, | settings file |

## It learns

Glare remembers which result you pick for which letters (so `s` becomes Spotify for you), how often and
at what time of day you open apps (suggestions when the box is empty), and imports Windows' own launch
counts on first run. Likely picks are **prewarmed** into the file cache so they open faster — this uses
standby memory only. Everything stays in `%LOCALAPPDATA%\Glare\glare.db`; nothing you type leaves the PC
unless you pick "Search the web".

## Settings

`%APPDATA%\Glare\settings.json` (tray → Settings file, or Ctrl+,): hotkey, `glass_tint` (0 = ultra-clear,
1 = fully tinted), `refraction`, `blur`, `show_borders`, `live_backdrop`, excluded paths, and more.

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

Updates: Glare checks this repo's releases daily and shows a notification; click it (or the tray menu) to install.

Design decisions: [`docs/CONTEXT.md`](docs/CONTEXT.md) and [`docs/adr/`](docs/adr).
