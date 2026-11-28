# ADR 0003 — Automatic performance tiers and flat memory

Status: accepted (user, 2026-11-28)

## Context
Glare must run well on a 3rd-gen Core i3 with 2 GB of DDR3 and no dedicated GPU, and the owner
does not want to see memory jump while Glare is open or in use. The costly parts are the live
screen capture (a monitor-sized frame pool), the four-pass blur and the glass shader running every
animation frame, and the working-set trim on hide that made memory climb back on every open.

## Decision
Two tiers, chosen once at start (`performance: auto | full | lite` in settings):

| | Full | Lite |
|---|---|---|
| Backdrop | live (Windows.Graphics.Capture) | frozen at open (GDI snapshot) |
| Blur | 2 × separable passes, half resolution | 1 × separable pass, quarter resolution |
| Glass shader | 3 refraction taps (chromatic fringe) | 1 tap |
| Animations | all (60 fps) | all, the glass is only redrawn when its shape changes |

Auto picks Lite when any of: Direct3D falls back to WARP (software), physical RAM ≤ 4 GB, ≤ 2
logical processors, or the first glass pass takes > 6 ms.

Memory is kept flat: the graphics device, swap chain, backdrop textures and a reusable DIB section
for the snapshot are created at start and reused; the icon cache is bounded; the working set is no
longer emptied on hide. Open/close animations run in DirectComposition (compositor-side), so they
cost Glare no CPU and no extra memory.

## Consequences
- Weak PCs keep the liquid-glass look (refraction still runs) but the glass no longer follows video playing behind it.
- Idle memory is a little higher than right after an EmptyWorkingSet, but it never jumps.
- The self-test prints the tier, peak working set and the drift over 50 open/search/close cycles.
