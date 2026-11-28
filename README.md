# Glare

A liquid-glass, Spotlight-style launcher for Windows 11, written in Rust and drawn natively with
Direct3D 11 + DirectComposition + DirectWrite. Press **Alt+Space**.

## Install

Download `Glare.exe` from the [latest release](https://github.com/OctoPas647/glare/releases/latest) and run it once.
It copies itself to `%LOCALAPPDATA%\Programs\Glare`, adds a Start menu entry and sits in the tray.

## What it finds (build 1)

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

## Roadmap

- Build 2: clipboard history, quick actions, timers & reminders, `command:` PowerShell
- Build 3: `ai:` / "Look with LLM" (local llama.cpp, on demand), weather / currency / dictionary,
  browser bookmarks & history, update notifications

Design decisions: [`docs/CONTEXT.md`](docs/CONTEXT.md) and [`docs/adr/`](docs/adr).
