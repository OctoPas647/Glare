//! Layout + Direct2D drawing of the bar, results list and preview (on top of the glass).

use super::editor::Editor;
use crate::search::result::*;
use std::collections::HashMap;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;

// ---- layout (DIPs) ----
pub const MARGIN: f32 = 36.0;
pub const WIDTH: f32 = 760.0;
pub const BAR_H: f32 = 58.0;
pub const GAP: f32 = 10.0;
pub const PANEL_H: f32 = 440.0;
pub const LIST_W: f32 = 330.0;
pub const ROW_H: f32 = 46.0;
pub const HEADER_H: f32 = 28.0;
pub const CHIP: f32 = 32.0;

pub fn window_size_dip() -> (f32, f32) {
    (WIDTH + 2.0 * MARGIN, MARGIN + BAR_H + GAP + PANEL_H + MARGIN)
}

pub fn bar_rect() -> D2D_RECT_F {
    D2D_RECT_F { left: MARGIN, top: MARGIN, right: MARGIN + WIDTH, bottom: MARGIN + BAR_H }
}

pub fn panel_rect(h: f32) -> D2D_RECT_F {
    let top = MARGIN + BAR_H + GAP;
    D2D_RECT_F { left: MARGIN, top, right: MARGIN + WIDTH, bottom: top + h }
}

pub fn chip_rect(i: usize) -> D2D_RECT_F {
    let b = bar_rect();
    let right = b.right - 14.0 - (3 - i) as f32 * (CHIP + 6.0);
    let top = b.top + (BAR_H - CHIP) / 2.0;
    D2D_RECT_F { left: right - CHIP, top, right, bottom: top + CHIP }
}

pub fn text_area() -> D2D_RECT_F {
    let b = bar_rect();
    D2D_RECT_F { left: b.left + 52.0, top: b.top, right: chip_rect(0).left - 12.0, bottom: b.bottom }
}

// ---- theme ----
#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub text: D2D1_COLOR_F,
    pub text2: D2D1_COLOR_F,
    pub text3: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub hover: D2D1_COLOR_F,
    pub line: D2D1_COLOR_F,
    pub tint: [f32; 3],
}

pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

impl Theme {
    pub fn new(dark: bool, accent: (f32, f32, f32)) -> Theme {
        if dark {
            Theme {
                dark,
                text: rgba(1.0, 1.0, 1.0, 0.95),
                text2: rgba(1.0, 1.0, 1.0, 0.62),
                text3: rgba(1.0, 1.0, 1.0, 0.42),
                accent: rgba(accent.0, accent.1, accent.2, 0.88),
                hover: rgba(1.0, 1.0, 1.0, 0.08),
                line: rgba(1.0, 1.0, 1.0, 0.10),
                tint: [0.09, 0.09, 0.11],
            }
        } else {
            Theme {
                dark,
                text: rgba(0.0, 0.0, 0.0, 0.88),
                text2: rgba(0.0, 0.0, 0.0, 0.58),
                text3: rgba(0.0, 0.0, 0.0, 0.40),
                accent: rgba(accent.0, accent.1, accent.2, 0.88),
                hover: rgba(0.0, 0.0, 0.0, 0.06),
                line: rgba(0.0, 0.0, 0.0, 0.10),
                tint: [0.97, 0.97, 0.98],
            }
        }
    }
}

// ---- text formats ----
pub struct Fonts {
    pub query: IDWriteTextFormat,
    pub title: IDWriteTextFormat,
    pub sub: IDWriteTextFormat,
    pub header: IDWriteTextFormat,
    pub p_title: IDWriteTextFormat,
    pub p_body: IDWriteTextFormat,
    pub p_mono: IDWriteTextFormat,
    pub big: IDWriteTextFormat,
    pub icon: IDWriteTextFormat,
    pub chip: IDWriteTextFormat,
}

fn font_exists(dw: &IDWriteFactory, name: &str) -> bool {
    unsafe {
        let mut coll = None;
        if dw.GetSystemFontCollection(&mut coll, false).is_err() {
            return false;
        }
        let Some(coll) = coll else { return false };
        let mut idx = 0u32;
        let mut exists = windows::core::BOOL(0);
        coll.FindFamilyName(&HSTRING::from(name), &mut idx, &mut exists).is_ok() && exists.as_bool()
    }
}

fn fmt(dw: &IDWriteFactory, family: &str, size: f32, weight: DWRITE_FONT_WEIGHT, ellipsis: bool, wrap: bool) -> IDWriteTextFormat {
    unsafe {
        let f = dw
            .CreateTextFormat(&HSTRING::from(family), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, &HSTRING::from("en-us"))
            .expect("text format");
        let _ = f.SetWordWrapping(if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
        let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        if ellipsis {
            if let Ok(sign) = dw.CreateEllipsisTrimmingSign(&f) {
                let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                let _ = f.SetTrimming(&t, &sign);
            }
        }
        f
    }
}

impl Fonts {
    pub fn new(dw: &IDWriteFactory) -> Fonts {
        let ui = if font_exists(dw, "Segoe UI Variable Text") { "Segoe UI Variable Text" } else { "Segoe UI" };
        let display = if font_exists(dw, "Segoe UI Variable Display") { "Segoe UI Variable Display" } else { "Segoe UI" };
        let mono = if font_exists(dw, "Cascadia Mono") { "Cascadia Mono" } else { "Consolas" };
        let icons = if font_exists(dw, "Segoe Fluent Icons") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" };
        let chip = fmt(dw, icons, 15.0, DWRITE_FONT_WEIGHT_NORMAL, false, false);
        let icon = fmt(dw, icons, 18.0, DWRITE_FONT_WEIGHT_NORMAL, false, false);
        unsafe {
            for f in [&chip, &icon] {
                let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            }
        }
        Fonts {
            query: fmt(dw, display, 23.0, DWRITE_FONT_WEIGHT_NORMAL, false, false),
            title: fmt(dw, ui, 14.5, DWRITE_FONT_WEIGHT_NORMAL, true, false),
            sub: fmt(dw, ui, 11.5, DWRITE_FONT_WEIGHT_NORMAL, true, false),
            header: fmt(dw, ui, 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, true, false),
            p_title: fmt(dw, display, 20.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, true, true),
            p_body: fmt(dw, ui, 13.0, DWRITE_FONT_WEIGHT_NORMAL, false, true),
            p_mono: fmt(dw, mono, 11.5, DWRITE_FONT_WEIGHT_NORMAL, false, false),
            big: fmt(dw, display, 40.0, DWRITE_FONT_WEIGHT_SEMI_LIGHT, true, true),
            icon,
            chip,
        }
    }
}

// ---- display list of the results (headers + rows) ----
#[derive(Clone)]
pub enum Line {
    Header(Category),
    Row(usize),
}

pub fn lines(results: &[SearchResult]) -> Vec<Line> {
    let mut out = Vec::with_capacity(results.len() + 8);
    let mut last: Option<Category> = None;
    for (i, r) in results.iter().enumerate() {
        if last != Some(r.category) {
            out.push(Line::Header(r.category));
            last = Some(r.category);
        }
        out.push(Line::Row(i));
    }
    out
}

pub fn line_height(l: &Line) -> f32 {
    match l {
        Line::Header(_) => HEADER_H,
        Line::Row(_) => ROW_H,
    }
}

/// y of a result row inside the list content (before scroll).
pub fn row_y(lines: &[Line], idx: usize) -> Option<(f32, f32)> {
    let mut y = 6.0;
    for l in lines {
        let h = line_height(l);
        if let Line::Row(i) = l {
            if *i == idx {
                return Some((y, h));
            }
        }
        y += h;
    }
    None
}

pub fn content_height(lines: &[Line]) -> f32 {
    6.0 + lines.iter().map(line_height).sum::<f32>() + 6.0
}

// ---- drawing helpers ----
pub struct Painter<'a> {
    pub ctx: &'a ID2D1DeviceContext,
    pub dw: &'a IDWriteFactory,
    pub fonts: &'a Fonts,
    pub theme: Theme,
    brush: ID2D1SolidColorBrush,
}

impl<'a> Painter<'a> {
    pub fn new(ctx: &'a ID2D1DeviceContext, dw: &'a IDWriteFactory, fonts: &'a Fonts, theme: Theme) -> Painter<'a> {
        let brush = unsafe { ctx.CreateSolidColorBrush(&theme.text, None).expect("brush") };
        Painter { ctx, dw, fonts, theme, brush }
    }

    pub fn color(&self, c: D2D1_COLOR_F) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&c) };
        &self.brush
    }

    pub fn text(&self, s: &str, f: &IDWriteTextFormat, r: D2D_RECT_F, c: D2D1_COLOR_F) {
        if s.is_empty() {
            return;
        }
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.ctx.DrawText(&w, f, &r, self.color(c), D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    pub fn layout(&self, s: &str, f: &IDWriteTextFormat, max_w: f32, max_h: f32) -> Option<IDWriteTextLayout> {
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe { self.dw.CreateTextLayout(&w, f, max_w, max_h).ok() }
    }

    pub fn draw_layout(&self, l: &IDWriteTextLayout, x: f32, y: f32, c: D2D1_COLOR_F) {
        unsafe { self.ctx.DrawTextLayout(windows_numerics::Vector2 { X: x, Y: y }, l, self.color(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) };
    }

    pub fn fill_round(&self, r: D2D_RECT_F, radius: f32, c: D2D1_COLOR_F) {
        unsafe {
            self.ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, self.color(c));
        }
    }

    pub fn fill(&self, r: D2D_RECT_F, c: D2D1_COLOR_F) {
        unsafe { self.ctx.FillRectangle(&r, self.color(c)) };
    }

    pub fn glyph(&self, g: char, f: &IDWriteTextFormat, r: D2D_RECT_F, c: D2D1_COLOR_F) {
        self.text(&g.to_string(), f, r, c);
    }

    pub fn bitmap(&self, b: &ID2D1Bitmap1, r: D2D_RECT_F, opacity: f32) {
        unsafe {
            self.ctx.DrawBitmap(b, Some(&r), opacity, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
        }
    }

    pub fn clip(&self, r: D2D_RECT_F) {
        unsafe { self.ctx.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    }

    pub fn unclip(&self) {
        unsafe { self.ctx.PopAxisAlignedClip() };
    }
}

/// Create a D2D bitmap from premultiplied BGRA pixels.
pub fn make_bitmap(ctx: &ID2D1DeviceContext, w: u32, h: u32, data: &[u8]) -> Option<ID2D1Bitmap1> {
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        colorContext: std::mem::ManuallyDrop::new(None),
    };
    unsafe { ctx.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(data.as_ptr() as _), w * 4, &props).ok() }
}

// ---- the frame ----
pub struct Frame<'a> {
    pub editor: &'a Editor,
    pub ghost: Option<&'a str>,
    pub caret_on: bool,
    pub filter: Filter,
    pub results: &'a [SearchResult],
    pub lines: &'a [Line],
    pub selected: usize,
    pub hover: Option<usize>,
    pub scroll: f32,
    pub panel_h: f32,
    pub text_scroll: f32,
    pub icons: &'a HashMap<String, Option<ID2D1Bitmap1>>,
    pub preview_image: Option<&'a ID2D1Bitmap1>,
    pub preview_lines: &'a [String],
    pub preview_meta: &'a str,
    pub status: &'a str,
    pub placeholder: &'a str,
    /// live PowerShell output / AI chat shown in the preview area
    pub stream: Option<StreamInfo<'a>>,
}

pub struct StreamInfo<'a> {
    pub text: &'a str,
    pub running: bool,
    pub chat: bool,
}

pub struct HitMap {
    pub rows: Vec<(D2D_RECT_F, usize)>,
    pub chips: Vec<(D2D_RECT_F, Filter)>,
}

pub const CHIPS: [(Filter, char, &str); 4] = [
    (Filter::Apps, '\u{E71D}', "Applications"),
    (Filter::Files, '\u{E8B7}', "Files"),
    (Filter::Actions, '\u{E945}', "Actions"),
    (Filter::Clipboard, '\u{E77F}', "Clipboard"),
];

pub fn icon_key(icon: &Icon) -> Option<String> {
    match icon {
        Icon::Shell(p) => Some(p.clone()),
        _ => None,
    }
}

/// Draws everything except the glass. Returns hit-test rectangles for the mouse.
pub fn draw(p: &Painter, f: &Frame) -> HitMap {
    let th = p.theme;
    let mut hit = HitMap { rows: Vec::new(), chips: Vec::new() };

    // ---------- bar ----------
    let bar = bar_rect();
    p.glyph('\u{E721}', &p.fonts.icon, D2D_RECT_F { left: bar.left + 14.0, top: bar.top, right: bar.left + 46.0, bottom: bar.bottom }, th.text2);

    let ta = text_area();
    let mut x0 = ta.left;
    // filter token (like macOS 27's scoped search)
    if let Some((_, g, name)) = CHIPS.iter().find(|c| c.0 == f.filter) {
        let label = format!("{g}  {name}");
        if let Some(l) = p.layout(name, &p.fonts.sub, 300.0, 30.0) {
            let mut m = DWRITE_TEXT_METRICS::default();
            unsafe {
                let _ = l.GetMetrics(&mut m);
            }
            let w = m.width + 34.0;
            let r = D2D_RECT_F { left: x0, top: bar.top + 15.0, right: x0 + w, bottom: bar.bottom - 15.0 };
            p.fill_round(r, 14.0, th.accent);
            p.glyph(*g, &p.fonts.chip, D2D_RECT_F { left: r.left + 4.0, top: r.top, right: r.left + 26.0, bottom: r.bottom }, rgba(1.0, 1.0, 1.0, 0.95));
            p.draw_layout(&l, r.left + 26.0, r.top + (r.bottom - r.top - m.height) / 2.0, rgba(1.0, 1.0, 1.0, 0.95));
            x0 = r.right + 10.0;
        }
        let _ = label;
    }

    let text = f.editor.text();
    let text_rect = D2D_RECT_F { left: x0, top: ta.top, right: ta.right, bottom: ta.bottom };
    p.clip(text_rect);
    if text.is_empty() {
        p.text(f.placeholder, &p.fonts.query, D2D_RECT_F { left: x0, top: ta.top + 13.0, right: ta.right, bottom: ta.bottom }, th.text3);
        if f.caret_on {
            p.fill(D2D_RECT_F { left: x0, top: ta.top + 16.0, right: x0 + 1.6, bottom: ta.bottom - 16.0 }, th.accent);
        }
    } else if let Some(l) = p.layout(&text, &p.fonts.query, 4000.0, 40.0) {
        let tx = x0 - f.text_scroll;
        let ty = ta.top + 13.0;
        // selection
        if f.editor.has_selection() {
            let (a, b) = f.editor.selection();
            let (xa, xb) = (caret_x(&l, f.editor.utf16_index(a)), caret_x(&l, f.editor.utf16_index(b)));
            let mut sel = th.accent;
            sel.a = 0.35;
            p.fill_round(D2D_RECT_F { left: tx + xa, top: ta.top + 14.0, right: tx + xb, bottom: ta.bottom - 14.0 }, 3.0, sel);
        }
        p.draw_layout(&l, tx, ty, th.text);
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut m);
        }
        if let Some(g) = f.ghost {
            if f.editor.at_end() {
                p.text(g, &p.fonts.query, D2D_RECT_F { left: tx + m.widthIncludingTrailingWhitespace, top: ty, right: ta.right + 4000.0, bottom: ta.bottom }, th.text3);
            }
        }
        if f.caret_on && !f.editor.has_selection() {
            let cx = tx + caret_x(&l, f.editor.utf16_index(f.editor.caret));
            p.fill(D2D_RECT_F { left: cx, top: ta.top + 16.0, right: cx + 1.6, bottom: ta.bottom - 16.0 }, th.accent);
        }
    }
    p.unclip();

    // category buttons
    for (i, (flt, g, _)) in CHIPS.iter().enumerate() {
        let r = chip_rect(i);
        if f.filter == *flt {
            p.fill_round(r, CHIP / 2.0, th.accent);
            p.glyph(*g, &p.fonts.chip, r, rgba(1.0, 1.0, 1.0, 0.95));
        } else {
            p.fill_round(r, CHIP / 2.0, th.hover);
            p.glyph(*g, &p.fonts.chip, r, th.text2);
        }
        hit.chips.push((r, *flt));
    }

    // ---------- panel ----------
    if f.panel_h < 8.0 {
        return hit;
    }
    let panel = panel_rect(f.panel_h);
    let list = D2D_RECT_F { left: panel.left + 8.0, top: panel.top, right: panel.left + LIST_W, bottom: panel.bottom };
    p.clip(list);
    let mut y = list.top + 6.0 - f.scroll;
    for l in f.lines {
        let h = line_height(l);
        if y + h >= list.top && y <= list.bottom {
            match l {
                Line::Header(c) => {
                    p.text(c.header(), &p.fonts.header, D2D_RECT_F { left: list.left + 12.0, top: y + 9.0, right: list.right - 8.0, bottom: y + h }, th.text3);
                }
                Line::Row(i) => {
                    let r = &f.results[*i];
                    let row = D2D_RECT_F { left: list.left, top: y + 1.0, right: list.right - 6.0, bottom: y + h - 1.0 };
                    let selected = *i == f.selected;
                    if selected {
                        p.fill_round(row, 10.0, th.accent);
                    } else if f.hover == Some(*i) {
                        p.fill_round(row, 10.0, th.hover);
                    }
                    let (tc, sc) = if selected { (rgba(1.0, 1.0, 1.0, 1.0), rgba(1.0, 1.0, 1.0, 0.78)) } else { (th.text, th.text2) };
                    let ir = D2D_RECT_F { left: row.left + 10.0, top: row.top + 8.0, right: row.left + 38.0, bottom: row.top + 36.0 };
                    draw_icon(p, &r.icon, ir, f.icons, if selected { rgba(1.0, 1.0, 1.0, 0.95) } else { th.text2 });
                    let tx = row.left + 48.0;
                    if r.subtitle.is_empty() {
                        p.text(&r.title, &p.fonts.title, D2D_RECT_F { left: tx, top: row.top + 12.0, right: row.right - 10.0, bottom: row.bottom }, tc);
                    } else {
                        p.text(&r.title, &p.fonts.title, D2D_RECT_F { left: tx, top: row.top + 4.0, right: row.right - 10.0, bottom: row.top + 24.0 }, tc);
                        p.text(&r.subtitle, &p.fonts.sub, D2D_RECT_F { left: tx, top: row.top + 24.0, right: row.right - 10.0, bottom: row.bottom - 2.0 }, sc);
                    }
                    hit.rows.push((row, *i));
                }
            }
        }
        y += h;
    }
    p.unclip();

    // separator
    p.fill(D2D_RECT_F { left: panel.left + LIST_W + 6.0, top: panel.top + 14.0, right: panel.left + LIST_W + 7.0, bottom: panel.bottom - 14.0 }, th.line);

    // ---------- preview / live output ----------
    let pv = D2D_RECT_F { left: panel.left + LIST_W + 22.0, top: panel.top + 18.0, right: panel.right - 22.0, bottom: panel.bottom - 30.0 };
    if let Some(s) = &f.stream {
        p.clip(D2D_RECT_F { left: pv.left - 4.0, top: panel.top + 8.0, right: panel.right, bottom: pv.bottom });
        draw_stream(p, s, pv);
        p.unclip();
    } else if let Some(sel) = f.results.get(f.selected) {
        p.clip(D2D_RECT_F { left: pv.left - 4.0, top: panel.top, right: panel.right, bottom: panel.bottom });
        draw_preview(p, f, sel, pv);
        p.unclip();
    }
    if !f.status.is_empty() {
        p.text(f.status, &p.fonts.sub, D2D_RECT_F { left: panel.left + LIST_W + 22.0, top: panel.bottom - 24.0, right: panel.right - 16.0, bottom: panel.bottom - 4.0 }, th.text3);
    }
    hit
}

/// Streamed text, pinned to the bottom like a terminal (newest output visible).
fn draw_stream(p: &Painter, s: &StreamInfo, pv: D2D_RECT_F) {
    let th = p.theme;
    let font = if s.chat { &p.fonts.p_body } else { &p.fonts.p_mono };
    let mut text = s.text.to_string();
    if s.running {
        text.push_str(if s.chat { " ▍" } else { "▍" });
    }
    if text.trim().is_empty() {
        p.text(if s.chat { "…" } else { "(no output yet)" }, &p.fonts.p_body, pv, th.text3);
        return;
    }
    let w = pv.right - pv.left;
    // only lay out the tail: keeps long outputs cheap
    let tail_start = text.len().saturating_sub(12_000);
    let tail_start = (tail_start..text.len()).find(|i| text.is_char_boundary(*i)).unwrap_or(0);
    let tail = &text[tail_start..];
    if let Some(l) = p.layout(tail, font, w, 100_000.0) {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut m);
        }
        let box_h = pv.bottom - pv.top;
        let y = if m.height > box_h { pv.bottom - m.height } else { pv.top };
        p.draw_layout(&l, pv.left, y, th.text);
    }
}

fn caret_x(l: &IDWriteTextLayout, pos: u32) -> f32 {
    let (mut x, mut y) = (0f32, 0f32);
    let mut m = DWRITE_HIT_TEST_METRICS::default();
    unsafe {
        let _ = l.HitTestTextPosition(pos, false, &mut x, &mut y, &mut m);
    }
    x
}

pub fn caret_x_for(p_dw: &IDWriteFactory, fonts: &Fonts, text: &str, pos: u32) -> f32 {
    let w: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        match p_dw.CreateTextLayout(&w, &fonts.query, 4000.0, 40.0) {
            Ok(l) => caret_x(&l, pos),
            Err(_) => 0.0,
        }
    }
}

/// UTF-16 position under x (for mouse clicks in the field).
pub fn hit_text(dw: &IDWriteFactory, fonts: &Fonts, text: &str, x: f32) -> u32 {
    let w: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let Ok(l) = dw.CreateTextLayout(&w, &fonts.query, 4000.0, 40.0) else { return 0 };
        let mut trailing = windows::core::BOOL(0);
        let mut inside = windows::core::BOOL(0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        if l.HitTestPoint(x, 10.0, &mut trailing, &mut inside, &mut m).is_err() {
            return 0;
        }
        m.textPosition + if trailing.as_bool() { m.length } else { 0 }
    }
}

fn draw_icon(p: &Painter, icon: &Icon, r: D2D_RECT_F, icons: &HashMap<String, Option<ID2D1Bitmap1>>, glyph_color: D2D1_COLOR_F) {
    match icon {
        Icon::Shell(k) => {
            if let Some(Some(b)) = icons.get(k) {
                p.bitmap(b, r, 1.0);
            } else {
                p.glyph('\u{E7C3}', &p.fonts.icon, r, glyph_color);
            }
        }
        Icon::Glyph(g) => p.glyph(*g, &p.fonts.icon, r, glyph_color),
        Icon::None => {}
    }
}

fn draw_preview(p: &Painter, f: &Frame, r: &SearchResult, pv: D2D_RECT_F) {
    let th = p.theme;
    let cx = (pv.left + pv.right) / 2.0;
    match &r.preview {
        Preview::Answer { big, small } => {
            p.text(small, &p.fonts.p_body, D2D_RECT_F { left: pv.left, top: pv.top + 40.0, right: pv.right, bottom: pv.top + 70.0 }, th.text2);
            p.text(big, &p.fonts.big, D2D_RECT_F { left: pv.left, top: pv.top + 70.0, right: pv.right, bottom: pv.top + 190.0 }, th.text);
            p.text("Enter copies the result", &p.fonts.sub, D2D_RECT_F { left: pv.left, top: pv.top + 200.0, right: pv.right, bottom: pv.top + 220.0 }, th.text3);
        }
        Preview::Text(t) => {
            if let Some(l) = p.layout(t, &p.fonts.p_body, pv.right - pv.left, pv.bottom - pv.top) {
                p.draw_layout(&l, pv.left, pv.top + 8.0, th.text);
            }
        }
        _ => {
            // image / icon area
            let img_r = D2D_RECT_F { left: pv.left, top: pv.top, right: pv.right, bottom: pv.top + 190.0 };
            if let Some(b) = f.preview_image {
                let size = unsafe { b.GetPixelSize() };
                let (bw, bh) = (size.width as f32, size.height as f32);
                let s = ((img_r.right - img_r.left) / bw).min((img_r.bottom - img_r.top) / bh).min(1.0 / p_scale(p));
                let (w, h) = (bw * s, bh * s);
                let dst = D2D_RECT_F { left: cx - w / 2.0, top: img_r.top + (190.0 - h) / 2.0, right: cx + w / 2.0, bottom: img_r.top + (190.0 - h) / 2.0 + h };
                p.bitmap(b, dst, 1.0);
            } else {
                draw_icon(p, &r.icon, D2D_RECT_F { left: cx - 48.0, top: img_r.top + 47.0, right: cx + 48.0, bottom: img_r.top + 143.0 }, f.icons, th.text2);
            }
            let ty = img_r.bottom + 8.0;
            p.text(&r.title, &p.fonts.p_title, D2D_RECT_F { left: pv.left, top: ty, right: pv.right, bottom: ty + 56.0 }, th.text);
            let my = ty + 58.0;
            if let Some(l) = p.layout(f.preview_meta, &p.fonts.sub, pv.right - pv.left, 80.0) {
                p.draw_layout(&l, pv.left, my, th.text2);
            }
            // text file / folder listing
            let mut ly = my + 70.0;
            for line in f.preview_lines {
                if ly > pv.bottom - 16.0 {
                    break;
                }
                p.text(line, &p.fonts.p_mono, D2D_RECT_F { left: pv.left, top: ly, right: pv.right, bottom: ly + 16.0 }, th.text2);
                ly += 16.0;
            }
        }
    }
}

fn p_scale(p: &Painter) -> f32 {
    let (mut x, mut y) = (96.0f32, 96.0f32);
    unsafe { p.ctx.GetDpi(&mut x, &mut y) };
    x / 96.0
}

#[allow(dead_code)]
fn _unused(_: PCWSTR) {}
