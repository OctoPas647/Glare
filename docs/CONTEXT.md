# Glare — context

Glare is a personal, Spotlight-style launcher for Windows 11 (macOS 26 Spotlight as the reference),
written in Rust and tuned for the lowest possible RAM and latency.

Owner: OctoPas647. Machines: ASUS TUF F15 laptop (RTX 3050 Mobile) and a desktop PC (RTX 5080).

## Glossary

- **Bar** — the glass search field that appears on the hotkey.
- **Panel** — the glass area under the bar holding results and the preview.
- **Liquid glass** — the look: the screen behind is blurred *and refracted* (bent/magnified at the edges), with specular highlights, like macOS 26.
- **Provider** — a source of results (apps, files, settings, math, clipboard, actions, web, AI, PowerShell, history).
- **Top Hit** — the single best result, shown first.
- **Learning** — ranking that adapts to which result you pick for which letters you typed.
- **Prewarm** — loading an app's files into the Windows file cache before you launch it so it opens faster.
- **Ghost completion** — grey text after the cursor that Tab accepts.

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
| 22 | Look and layout follow the **newest macOS (27 "Golden Gate") Spotlight**: a "Search or Ask" glass bar; results panel with list + live preview and category buttons (Apps, Files, Actions, Clipboard; Ctrl+1–4); AI conversations open **inside the panel** (chat with follow-ups) — but only when invoked (decision 21); a **Liquid Glass slider** from ultra-clear to fully tinted, plus a "show borders" option | Q12 (corrected) |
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

## Open questions

Tracked in the grilling session; each answer becomes a row above or an ADR in `docs/adr/`.

## Builds (milestones) — all three shipped 2026-11-28

1. **Build 1 — Core + Files** (first install, replaces Flow Launcher)
   liquid-glass bar and panel with live refraction, apps, every Windows setting / Control Panel task / system tool,
   calculator + units, learning ranking, Tab autocomplete, wrong-layout fix, Windows-index file search with previews,
   imported histories (typed history, UserAssist, recent files).
2. **Build 2 — Do-stuff**: clipboard history, quick actions, timers/reminders, `command:` PowerShell, registry jump.
3. **Build 3 — Connected**: `ai:` / "Look with LLM" chat with on-demand llama.cpp, weather/currency/dictionary/time,
   browser bookmarks + history, update notifications.
