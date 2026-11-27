# ADR 0002 — Native rendering: Direct3D 11 + DirectComposition + DirectWrite

Status: accepted (user, 2026-11-28)

## Options
1. **Native** — `windows` crate; D3D11 device, DirectComposition visual tree with a premultiplied-alpha swap chain, Direct2D/DirectWrite for text and shapes, HLSL pixel shader for the glass. ~10–20 MB idle.
2. egui + wgpu — ready widgets, ~40–70 MB idle.

## Decision
Native. Every widget (search field with caret/selection/IME, results list, scrolling, preview pane) is hand-built on Direct2D.

## Consequences
- Lowest RAM and latency; text rendering identical to Windows' own (ClearType/grayscale AA, Segoe UI Variable).
- More code to own; v1 scope must be prioritised.
- Shaders compile at build time (fxc/`D3DCompile`), no runtime compiler dependency beyond what ships with Windows.
