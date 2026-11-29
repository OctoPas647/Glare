# ADR 0004 — Bar-only open and a single-column List

Status: accepted (user, 2026-11-28); supersedes the list + preview layout in decision 22.

## Decision
Glare opens as the glass bar alone. Typing grows a single-column List under it (macOS Spotlight).
The right-hand preview pane is gone; its job moves to **Peek** (Shift+Space / Ctrl+Y: QuickLook when
installed, Glare's own large card otherwise) and to the **selection echo** in the bar.
PowerShell output and AI chat take the full width of the panel.

## Consequences
- The window is narrower in feel, results are scannable, and thumbnails are only decoded on Peek
  (less memory and disk work while typing).
- File metadata (size, modified) moves into the row's grey text for files, and into Peek.

## Update (0.8, Version D2): a layout per look
The single column stays Glare's default (macOS 27, Tahoe 26). The older-macOS presets bring back
their own layouts on purpose (decisions 104–106): **List + preview** for Big Sur → Sequoia and
Yosemite → Mojave — there thumbnails do load as you arrow (debounced, at most ~24 kept, freed on
close) — and the **Classic dropdown**. The memory/disk argument above still holds for the default.
