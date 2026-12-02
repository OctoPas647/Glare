# Plain-GDI Emergency Fallback Window

Glare maintains a minimal, lazily created plain-GDI fallback window (`src/ui/fallback.rs`) alongside its normal Direct3D 11 / DirectComposition window (`WS_EX_NOREDIRECTIONBITMAP`) so that if both hardware D3D11 and WARP software rendering fail—or the GPU loses its device repeatedly—the Bar still appears with plain solid text and full keyboard/mouse launching. This exists because a `WS_EX_NOREDIRECTIONBITMAP` window cannot fall back to GDI painting in place, and the owner's highest priority is that summoning Glare always shows a usable screen no matter what happens to the graphics stack.

## Considered Options

- **WARP-only software fallback (previous behavior)**: Covers GPU driver failures, but leaves the Bar completely invisible if DirectComposition, DXGI swap-chain creation, or Direct2D/DirectWrite fails or device losses exceed the retry limit.
- **Drop `WS_EX_NOREDIRECTIONBITMAP` on the main window**: Allows GDI painting on the same HWND, but hurts composition efficiency and alpha behavior for the primary Liquid Glass renderer.

## Consequences

- The fallback window is only created on failure, costing zero memory or handles during normal operation.
- Visual styling changes in `view.rs` do not automatically mirror in `fallback.rs`, which intentionally stays plain and dependency-free.

## Update (0.11, Safe Open)
The fallback is also the last step when opening the bar hits a bug in Glare's own code (not the
GPU): `App::show()` contains the panic, retries with the default look, then opens this window. A
non-graphics bug can no longer leave Alt+Space doing nothing.
