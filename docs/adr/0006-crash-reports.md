# ADR 0006 — Crash reports that say what to fix, and contained failures

Status: accepted (user, 2026-11-28)

## Context
0.4.9 still crashed on the owner's PC and there was no way to see why from the outside: the log
had one line, Windows' own reports hold only an offset into a stripped exe, and the release build
used `panic = "abort"`, so a panic anywhere — including a background search provider meeting data
CI never has — ended the whole app.

## Decision
1. **A report per crash** in `%LOCALAPPDATA%\Glare\crashes\crash-<date>_<time>.txt` (newest 10 kept)
   plus a minidump for real crashes (newest 3). The top of the report is the answer:
   - **Fix here** — the panic's own source location, or the first Glare function on the stack with
     file:line (the crash handler's own frames are skipped);
   - **Crashed in** — the module (NVIDIA/AMD/Intel driver, Windows graphics, screen capture, Windows
     core, Glare, or a third-party DLL) and what that usually means;
   - **Error** (exception code + address / panic message), **Doing** (graphics stage), thread,
     graphics level before → after, whether Glare restarted.
   Then: stacks of the crashing thread and of the UI thread, Windows/CPU/RAM, every GPU with its
   driver version (NVIDIA numbering too), monitors (resolution, scale, HDR), third-party DLLs
   injected into Glare (overlays), settings, the last 40 lines of glare.log.
   It is flushed section by section, so a broken stack can't cost the top of the report.
2. **Symbols without shipping a PDB**: release builds keep line tables (`debug = "line-tables-only"`,
   in glare.pdb, not the exe). CI runs `tools/symtab`, which turns the PDB into a compact table
   (functions + Glare's own source lines) appended after the exe's last section (`src/symtab.rs`).
   Windows ignores it; it's read only when a report is written. glare.pdb is also a release asset
   for opening minidumps.
3. **Contained failures** (`crate::catch`, `panic = "unwind"`): search providers, the search worker,
   the icon loader and every window message run guarded. A panic there writes a report (once per
   place per run, at most 5 per run), shows "Something in Glare failed — Glare kept running", and
   Glare goes on. A provider that panics 3 times is switched off until restart.
4. **Seeing reports**: the notification after a crash (or on the next start) opens the report when
   clicked; tray → Open last crash report / Copy last crash report / Crash reports folder.
5. **CI proves it**: the crash test must produce a report whose "Fix here" names
   `glare::ui::guard::crash_test` with `guard.rs:<line>` (i.e. the symbol table works) and a
   minidump; the self-test checks a contained panic produces a report and Glare keeps running.
   The crash-test report is appended to selftest.txt in every release.

## Consequences
- Glare.exe grows by the symbol table (functions of Glare + std + windows-rs, Glare's lines only).
- Unwinding adds a little code size; memory use is unchanged.
- A contained failure can leave that one part without results for the rest of the run, but the
  bar, hotkey and every other provider keep working — and the report says what to fix.
