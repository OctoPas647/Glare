# ADR 0005 — Adaptive graphics and crash recovery

Status: accepted (user, 2026-11-28)

## Context
0.3.7 passed every CI check but crashed on the owner's PC (RTX 5080) the first time the bar opened,
every time, silently: no window, no tray icon, Alt+Space did nothing. glare.log stopped right after
"tier Full", and Windows kept AppCrash_glare.exe reports. CI could not catch it: the runner has no
GPU, so it only ever exercised the Lite tier, and the self-test never ran live capture.

The likely cause: live capture uses a free-threaded `Direct3D11CaptureFramePool`, so Windows uses
Glare's D3D11 device from a worker thread while Glare draws on the UI thread. The device was not
multithread-protected, and the first captured frame collides with the first drawn frame inside the
GPU driver. That only happens with live capture (Full tier) on a real GPU.

## Decision
1. **Fix**: `ID3D11Multithread::SetMultithreadProtected(TRUE)` right after creating the device.
2. **Never crash silently again** (`ui::guard`): a panic hook and an unhandled-exception filter write
   `CRASH …` to glare.log with the module + offset (e.g. `nvwgf2umx.dll+0x1A2B3C`) and the stage
   Glare was in (`gfx:init`, `show`, `live:start`, `draw:full`, `draw:lite`, `live:frame`, `live:active`).
3. **Adapt** (`adapt::Level`, stored in `%LOCALAPPDATA%\Glare\graphics.json`):
   Full (live glass) → Snapshot (glass over a snapshot) → Lite → Software (WARP, no GPU driver).
   A crash in a graphics stage steps down one level; a crash anywhere else doesn't change it.
   A stage writes a small breadcrumb file until it has worked once in that process, so even a death
   no handler sees (driver fail-fast, killed mid-draw) is noticed on the next start. After it has
   worked once, a stage costs one atomic store — no disk I/O.
4. **Recover**: after a crash Glare restarts itself (`--recovered=<pid>`, reopening the bar if it
   crashed while opening) and says what it switched to. A restart only happens when the level went
   down or the last one was more than 5 minutes ago, so it can never loop.
5. **Runtime fallbacks**: any failure creating the GPU pipeline → software rendering for that run;
   live capture failing → snapshot glass for that run; a lost GPU (driver reset, GPU switch) →
   rebuild and reopen, and after 3 losses in one run step down a level; display changes rebuild
   the graphics on the next open.
6. Tray menu shows the current level and offers **Try full glass again**, plus **Open log file**.
7. **CI covers it**: the self-test now runs Full tier with live capture while drawing, checks the
   device is multithread-protected and that software rendering works; a separate step crashes
   `glare.exe --crashtest` on purpose and checks the crash is logged and the level stepped down.
   A failure marks the release as a pre-release (no auto-update).

## Also in 0.4
- **Hotkey**: if another launcher holds Alt+Space, Glare no longer blocks on a message box. It
  names the app it finds (Flow Launcher, PowerToys Run, …), listens on `fallback_hotkey`
  (Ctrl+Alt+Space) and retries every 10 s, taking Alt+Space the moment it's free.
- **Install/handoff**: a new Glare.exe asks a running one to quit before replacing it (an old 0.3
  in the tray used to swallow the new version), and installs before taking the single-instance
  lock (the installed copy could exit silently when it started before the installer had exited).
- **Start menu**: clicking Glare while it's running opens the bar (the shortcut's `--background`
  only means "don't open" right after startup).

## Consequences
- A PC that can't run live glass ends up on snapshot glass after one crash instead of Glare being dead.
- A real fix in a later version doesn't restore Full automatically; the tray item does.
- glare.log is now the first place to look: every start logs the version, level and hotkey state.

## Update (0.5.11): the real cause
The first crash report from the owner's PC (ADR 0006) showed the actual crash: a stack overflow in
`Snap::free` (src/ui/capture.rs). It reset itself with `*self = Snap::new()`, which drops the old
value and so runs `Drop` → `free` → assign → … forever, on the first open of the bar. It was in
Glare's own code since 0.2, not in the GPU driver; CI never opened the bar, so it never ran.
- Fixed by resetting the fields one by one.
- A crash in Glare's own code no longer lowers the graphics level (only crashes in a driver,
  Windows graphics, screen capture or an overlay do); levels stored before this fix are reset
  once (`GRAPHICS_EPOCH`).
- CI now runs the real app (`--showtest`: open, search, move the selection, close, reopen) and
  the self-test grabs/resizes/frees the snapshot buffer. Either crashing blocks the release.
- The multithread protection from 0.4 stays: it is still required for live capture.
