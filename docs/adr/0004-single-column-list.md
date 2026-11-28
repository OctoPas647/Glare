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
