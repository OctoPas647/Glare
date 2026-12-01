//! Layout + Direct2D drawing of the bar and the single-column List (on top of the glass),
//! macOS Spotlight style: opens as the bar alone, results grow underneath in one column.

use super::editor::Editor;
use crate::search::result::*;
use std::collections::HashMap;
use windows::core::HSTRING;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;

// ---- layout (DIPs) ----
// Every size comes from the active look (`crate::looks::Metrics`, Version D). The UI thread sets
// it with `set_metrics` whenever the look changes; defaults are Glare 0.6's sizes.
pub use crate::looks::Metrics;

thread_local! {
    static M: std::cell::Cell<Metrics> = std::cell::Cell::new(Metrics::default());
}

/// The current sizes.
pub fn m() -> Metrics {
    M.with(|c| c.get())
}

pub fn set_metrics(x: Metrics) {
    M.with(|c| c.set(x));
}

/// Where the typed text's line starts inside the bar (centred for any bar height / text size).
pub fn text_top() -> f32 {
    let m = m();
    bar_rect().top + ((m.bar_h - m.bar_text * 1.33) / 2.0).max(1.0)
}

pub fn window_size_dip() -> (f32, f32) {
    (m().width + 2.0 * m().margin, m().margin + m().bar_h + m().gap + m().list_h + m().margin)
}

pub fn bar_rect() -> D2D_RECT_F {
    let m = m();
    let top = if m.flipped { m.margin + m.list_h + m.gap } else { m.margin };
    D2D_RECT_F { left: m.margin, top, right: m.margin + m.width, bottom: top + m.bar_h }
}

pub fn panel_rect(h: f32) -> D2D_RECT_F {
    let m = m();
    if m.flipped {
        let bottom = m.margin + m.list_h;
        D2D_RECT_F { left: m.margin, top: bottom - h, right: m.margin + m.width, bottom }
    } else {
        let top = m.margin + m.bar_h + m.gap;
        D2D_RECT_F { left: m.margin, top, right: m.margin + m.width, bottom: top + h }
    }
}

/// Where the list content starts (y of content 0) for a panel currently at height `panel_h`.
pub fn list_top(panel_h: f32) -> f32 {
    panel_rect(panel_h).top + m().pad
}

pub fn chip_rect(i: usize) -> D2D_RECT_F {
    let b = bar_rect();
    let right = b.right - 12.0 - (3 - i) as f32 * (m().chip + 6.0);
    let top = b.top + (m().bar_h - m().chip) / 2.0;
    D2D_RECT_F { left: right - m().chip, top, right, bottom: top + m().chip }
}

pub fn text_area() -> D2D_RECT_F {
    let b = bar_rect();
    D2D_RECT_F { left: b.left + 50.0, top: b.top, right: b.right - 18.0, bottom: b.bottom }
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

fn fade(mut c: D2D1_COLOR_F, a: f32) -> D2D1_COLOR_F {
    c.a *= a.clamp(0.0, 1.0);
    c
}

impl Theme {
    /// The theme for a look: its appearance, accent (or Windows' `win_accent`), glow and AMOLED.
    pub fn for_looks(l: &crate::looks::Looks, windows_dark: bool, win_accent: (f32, f32, f32)) -> Theme {
        let dark = l.pure_black
            || match l.appearance.as_str() {
                "dark" => true,
                "light" => false,
                _ => windows_dark,
            };
        let accent = l.accent.map(|h| h.rgb()).unwrap_or(win_accent);
        let mut t = Theme::new(dark, accent);
        if let Some(g) = l.glow {
            let (r, gg, b) = g.rgb();
            t.tint = [r, gg, b];
        }
        if l.pure_black {
            t.tint = [0.0, 0.0, 0.0];
        }
        t
    }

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
    pub sub_right: IDWriteTextFormat,
    pub sub: IDWriteTextFormat,
    pub header: IDWriteTextFormat,
    pub answer: IDWriteTextFormat,
    pub p_title: IDWriteTextFormat,
    pub p_body: IDWriteTextFormat,
    pub p_mono: IDWriteTextFormat,
    pub icon: IDWriteTextFormat,
    pub icon_big: IDWriteTextFormat,
    pub chip: IDWriteTextFormat,
}

/// Every font family installed (for the settings window's font picker), sorted.
pub fn font_families(dw: &IDWriteFactory) -> Vec<String> {
    let mut v = Vec::new();
    unsafe {
        let mut coll = None;
        if dw.GetSystemFontCollection(&mut coll, false).is_err() {
            return v;
        }
        let Some(coll) = coll else { return v };
        for i in 0..coll.GetFontFamilyCount() {
            let Ok(fam) = coll.GetFontFamily(i) else { continue };
            let Ok(names) = fam.GetFamilyNames() else { continue };
            let mut idx = 0u32;
            let mut exists = windows::core::BOOL(0);
            let _ = names.FindLocaleName(&HSTRING::from("en-us"), &mut idx, &mut exists);
            if !exists.as_bool() {
                idx = 0;
            }
            let len = names.GetStringLength(idx).unwrap_or(0);
            let mut buf = vec![0u16; len as usize + 1];
            if names.GetString(idx, &mut buf).is_ok() {
                v.push(String::from_utf16_lossy(&buf[..len as usize]));
            }
        }
    }
    v.sort_by_key(|s| s.to_lowercase());
    v.dedup();
    v
}

pub fn font_exists(dw: &IDWriteFactory, name: &str) -> bool {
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

pub fn fmt(dw: &IDWriteFactory, family: &str, size: f32, weight: DWRITE_FONT_WEIGHT, ellipsis: bool, wrap: bool) -> IDWriteTextFormat {
    unsafe {
        let f = dw
            .CreateTextFormat(&HSTRING::from(family), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size.max(6.0), &HSTRING::from("en-us"))
            .or_else(|_| dw.CreateTextFormat(&HSTRING::from("Segoe UI"), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size.max(6.0), &HSTRING::from("en-us")))
            .or_else(|_| dw.CreateTextFormat(&HSTRING::from(""), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size.max(6.0), &HSTRING::from("")))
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
    /// Text formats for the current sizes (`m()`) and font family (empty = Segoe UI Variable).
    pub fn new(dw: &IDWriteFactory, family: &str) -> Fonts {
        Fonts::with_metrics(dw, family, m())
    }

    pub fn with_metrics(dw: &IDWriteFactory, family: &str, mm: Metrics) -> Fonts {
        let (bt, lt, k) = (mm.bar_text, mm.list_text, mm.list_text / 15.0);
        let custom = !family.is_empty() && font_exists(dw, family);
        let ui = if custom { family } else if font_exists(dw, "Segoe UI Variable Text") { "Segoe UI Variable Text" } else { "Segoe UI" };
        let display = if custom { family } else if font_exists(dw, "Segoe UI Variable Display") { "Segoe UI Variable Display" } else { "Segoe UI" };
        let mono = if font_exists(dw, "Cascadia Mono") { "Cascadia Mono" } else { "Consolas" };
        let icons = if font_exists(dw, "Segoe Fluent Icons") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" };
        let chip = fmt(dw, icons, (mm.chip * 0.47).round(), DWRITE_FONT_WEIGHT_NORMAL, false, false);
        let icon = fmt(dw, icons, (mm.icon * 0.594).round(), DWRITE_FONT_WEIGHT_NORMAL, false, false);
        let icon_big = fmt(dw, icons, 64.0, DWRITE_FONT_WEIGHT_NORMAL, false, false);
        let sub_right = fmt(dw, ui, 12.5 * k, DWRITE_FONT_WEIGHT_NORMAL, true, false);
        let title = fmt(dw, ui, lt, DWRITE_FONT_WEIGHT_NORMAL, true, false);
        let answer = fmt(dw, display, 23.0 * k, DWRITE_FONT_WEIGHT_SEMI_BOLD, true, false);
        unsafe {
            for f in [&chip, &icon, &icon_big] {
                let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            }
            let _ = sub_right.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
            for f in [&sub_right, &title, &answer] {
                let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            }
        }
        Fonts {
            query: fmt(dw, display, bt, DWRITE_FONT_WEIGHT_NORMAL, false, false),
            title,
            sub_right,
            sub: fmt(dw, ui, 12.0 * k, DWRITE_FONT_WEIGHT_NORMAL, true, false),
            header: fmt(dw, ui, 11.5 * k, DWRITE_FONT_WEIGHT_SEMI_BOLD, true, false),
            answer,
            p_title: fmt(dw, display, 20.0 * k, DWRITE_FONT_WEIGHT_SEMI_BOLD, true, true),
            p_body: fmt(dw, ui, 13.0 * k, DWRITE_FONT_WEIGHT_NORMAL, false, true),
            p_mono: fmt(dw, mono, 11.5, DWRITE_FONT_WEIGHT_NORMAL, false, false),
            icon,
            icon_big,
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
    if m().layout == 2 {
        // Classic: the category names sit in a column on the left, not on lines of their own
        out.extend((0..results.len()).map(Line::Row));
        return out;
    }
    let mut last: Option<Category> = None;
    for (i, r) in results.iter().enumerate() {
        if last != Some(r.category) {
            // the answer row speaks for itself; everything else gets a small section title
            if r.category != Category::Answer || i > 0 {
                out.push(Line::Header(r.category));
            }
            last = Some(r.category);
        }
        out.push(Line::Row(i));
    }
    out
}

pub fn line_height(l: &Line, results: &[SearchResult]) -> f32 {
    match l {
        Line::Header(_) => m().header_h,
        Line::Row(i) if results.get(*i).map(|r| r.category == Category::Answer).unwrap_or(false) => m().answer_h,
        Line::Row(_) => m().row_h,
    }
}

/// y of a result row inside the list content (before scroll), and its height.
pub fn row_y(lines: &[Line], results: &[SearchResult], idx: usize) -> Option<(f32, f32)> {
    row_section_bounds(lines, results, idx).map(|(y, h, _, _)| (y, h))
}

/// Returns `(row_y, row_h, section_min_y, section_max_y)` for result `idx`, where
/// `[section_min_y, section_max_y]` is the contiguous run of selectable rows around `idx`
/// strictly bounded between Section Headers. Used to ensure the selection highlight can never
/// cross, overshoot onto, or stop on a Section Header.
pub fn row_section_bounds(lines: &[Line], results: &[SearchResult], idx: usize) -> Option<(f32, f32, f32, f32)> {
    let mut y = 0.0f32;
    let mut sec_start = 0.0f32;
    let mut found: Option<(f32, f32, f32)> = None;
    for l in lines {
        let h = line_height(l, results);
        match l {
            Line::Header(_) => {
                if let Some((ry, rh, smin)) = found {
                    return Some((ry, rh, smin, y));
                }
                y += h;
                sec_start = y;
            }
            Line::Row(i) => {
                if *i == idx {
                    found = Some((y, h, sec_start));
                }
                y += h;
            }
        }
    }
    found.map(|(ry, rh, smin)| (ry, rh, smin, y))
}

pub fn content_height(lines: &[Line], results: &[SearchResult]) -> f32 {
    lines.iter().map(|l| line_height(l, results)).sum::<f32>()
}

/// Panel height for this content: grows with the results up to the maximum.
pub fn panel_height_for(lines: &[Line], results: &[SearchResult], footer: bool) -> f32 {
    if lines.is_empty() {
        return 0.0;
    }
    (content_height(lines, results) + 2.0 * m().pad + if footer { m().footer_h } else { 0.0 }).min(m().list_h)
}

/// What a result is, for the selection echo: "Application", "Folder", "Settings", ...
pub fn kind_label(r: &SearchResult) -> String {
    let k = r.key.as_str();
    let by_key = if k.starts_with("app:") {
        Some("Application")
    } else if k.starts_with("set:") || k.starts_with("cpl:") {
        Some("Settings")
    } else if k.starts_with("clip:") {
        Some("Clipboard")
    } else if k.starts_with("hist:") {
        Some("Search History")
    } else if k.starts_with("url:") {
        Some("Website")
    } else if k.starts_with("web:") {
        Some("Search the web")
    } else {
        None
    };
    if let Some(s) = by_key {
        return s.into();
    }
    match r.category {
        Category::Applications => "Application",
        Category::Settings => "Settings",
        Category::Documents => "Document",
        Category::Folders => "Folder",
        Category::Images => "Image",
        Category::Videos => "Video",
        Category::Music => "Music",
        Category::OtherFiles => "File",
        Category::Actions => "Action",
        Category::System => "System",
        Category::Clipboard => "Clipboard",
        Category::Browser => "Bookmark",
        Category::History | Category::Recent => "Search History",
        Category::Web => "Web",
        Category::Command => "PowerShell",
        Category::Ai => "Ask",
        Category::Answer => "Answer",
        Category::TopHit | Category::Suggested => match &r.preview {
            Preview::App { .. } => "Application",
            Preview::Folder { .. } => "Folder",
            Preview::File { .. } => "File",
            _ => "Top Hit",
        },
    }
    .into()
}

// ---- drawing helpers ----
pub struct Painter<'a> {
    pub ctx: &'a ID2D1DeviceContext,
    pub dw: &'a IDWriteFactory,
    pub fonts: &'a Fonts,
    pub theme: Theme,
    pub scale: f32,
    brush: &'a ID2D1SolidColorBrush,
}

impl<'a> Painter<'a> {
    pub fn new(ctx: &'a ID2D1DeviceContext, brush: &'a ID2D1SolidColorBrush, dw: &'a IDWriteFactory, fonts: &'a Fonts, theme: Theme, scale: f32) -> Painter<'a> {
        Painter { ctx, dw, fonts, theme, scale, brush }
    }

    /// Round a DIP coordinate to the physical pixel grid (sharp edges and icons).
    pub fn snap(&self, v: f32) -> f32 {
        (v * self.scale).round() / self.scale
    }

    pub fn color(&self, c: D2D1_COLOR_F) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&c) };
        self.brush
    }

    pub fn text(&self, s: &str, f: &IDWriteTextFormat, r: D2D_RECT_F, c: D2D1_COLOR_F) {
        if s.is_empty() || c.a <= 0.003 {
            return;
        }
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.ctx.DrawText(&w, f, &r, self.color(c), D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    pub fn layout(&self, s: &str, f: &IDWriteTextFormat, max_w: f32, max_h: f32) -> Option<IDWriteTextLayout> {
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe { self.dw.CreateTextLayout(&w, f, max_w.max(1.0), max_h.max(1.0)).ok() }
    }

    pub fn width_of(&self, s: &str, f: &IDWriteTextFormat) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        self.layout(s, f, 4000.0, 60.0)
            .map(|l| {
                let mut m = DWRITE_TEXT_METRICS::default();
                unsafe {
                    let _ = l.GetMetrics(&mut m);
                }
                m.widthIncludingTrailingWhitespace
            })
            .unwrap_or(0.0)
    }

    pub fn draw_layout(&self, l: &IDWriteTextLayout, x: f32, y: f32, c: D2D1_COLOR_F) {
        unsafe { self.ctx.DrawTextLayout(windows_numerics::Vector2 { X: x, Y: y }, l, self.color(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) };
    }

    pub fn fill_round(&self, r: D2D_RECT_F, radius: f32, c: D2D1_COLOR_F) {
        if c.a <= 0.003 {
            return;
        }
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

    /// Draws a bitmap; when it maps 1:1 onto physical pixels it is copied untouched (sharpest).
    pub fn bitmap(&self, b: &ID2D1Bitmap1, r: D2D_RECT_F, opacity: f32) {
        unsafe {
            let size = b.GetPixelSize();
            let r = D2D_RECT_F { left: self.snap(r.left), top: self.snap(r.top), right: self.snap(r.right), bottom: self.snap(r.bottom) };
            let exact = ((r.right - r.left) * self.scale - size.width as f32).abs() < 0.5 && ((r.bottom - r.top) * self.scale - size.height as f32).abs() < 0.5;
            let mode = if exact { D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR } else { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC };
            self.ctx.DrawBitmap(b, Some(&r), opacity, mode, None, None);
        }
    }

    /// A gradient fill (Tiger's Aqua gloss, colour strips). `vertical`: top → bottom.
    pub fn fill_gradient(&self, r: D2D_RECT_F, radius: f32, stops: &[(f32, D2D1_COLOR_F)], vertical: bool) {
        unsafe {
            let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(pos, c)| D2D1_GRADIENT_STOP { position: *pos, color: *c }).collect();
            let rt: &ID2D1RenderTarget = self.ctx;
            let Ok(coll) = rt.CreateGradientStopCollection(&st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return };
            let end = if vertical { windows_numerics::Vector2 { X: r.left, Y: r.bottom } } else { windows_numerics::Vector2 { X: r.right, Y: r.top } };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: windows_numerics::Vector2 { X: r.left, Y: r.top }, endPoint: end };
            let Ok(b) = rt.CreateLinearGradientBrush(&props, None, &coll) else { return };
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &b);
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

/// The bar showing the selected result (macOS selection echo).
#[derive(Clone, PartialEq, Default)]
pub struct Echo {
    pub typed: String,
    pub name: String,
    pub kind: String,
}

pub struct Frame<'a> {
    pub editor: &'a Editor,
    pub ghost: Option<&'a str>,
    /// "= 4" after the query
    pub inline: Option<&'a str>,
    pub echo: Option<&'a Echo>,
    pub echo_prev: Option<&'a Echo>,
    /// 0..1 cross-fade from echo_prev to echo (or to the typed text)
    pub echo_t: f32,
    pub caret_on: bool,
    pub filter: Filter,
    pub results: &'a [SearchResult],
    pub lines: &'a [Line],
    pub selected: usize,
    /// animated selection highlight (content y, height)
    pub sel_y: f32,
    pub sel_h: f32,
    pub hover: Option<usize>,
    /// Looks → Mouse: lighter fill under the mouse
    pub row_hover: bool,
    pub scroll: f32,
    pub panel_h: f32,
    pub text_scroll: f32,
    pub icons: &'a HashMap<String, Option<ID2D1Bitmap1>>,
    /// per result: appear progress 0..1 (staggered fade + slide)
    pub row_anim: &'a [f32],
    /// category buttons, faded in while the mouse is over the bar
    pub chips_alpha: f32,
    /// 0..1: list content fade (switching between list / output / peek)
    pub content_alpha: f32,
    pub status: &'a str,
    pub placeholder: &'a str,
    /// live PowerShell output / AI chat, full width
    pub stream: Option<StreamInfo<'a>>,
    /// big preview card
    pub peek: Option<PeekInfo<'a>>,
    /// List + preview layout: what the right-hand pane shows (the selected result)
    pub pane: Option<PeekInfo<'a>>,
}

pub struct StreamInfo<'a> {
    pub text: &'a str,
    pub running: bool,
    pub chat: bool,
}

pub struct PeekInfo<'a> {
    pub result: &'a SearchResult,
    pub image: Option<&'a ID2D1Bitmap1>,
    pub meta: &'a str,
    pub lines: &'a [String],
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
    let mm = m();
    if mm.era == 5 {
        // Tiger: glossy blue Aqua band with a white search field in it
        let r = mm.bar_radius;
        p.fill_gradient(
            bar,
            r,
            &[(0.0, rgba(0.62, 0.79, 0.97, 1.0)), (0.48, rgba(0.36, 0.60, 0.92, 1.0)), (0.52, rgba(0.20, 0.47, 0.86, 1.0)), (1.0, rgba(0.38, 0.66, 0.96, 1.0))],
            true,
        );
        let ta = text_area();
        p.fill_round(D2D_RECT_F { left: ta.left - 8.0, top: bar.top + 5.0, right: ta.right, bottom: bar.bottom - 5.0 }, (mm.bar_h - 10.0) / 2.0, rgba(1.0, 1.0, 1.0, 0.97));
    }
    p.glyph('\u{E721}', &p.fonts.icon, D2D_RECT_F { left: bar.left + 12.0, top: bar.top, right: bar.left + 46.0, bottom: bar.bottom }, th.text2);

    let ta = text_area();
    let mut x0 = ta.left;
    // filter token (like macOS' scoped search)
    if let Some((_, g, name)) = CHIPS.iter().find(|c| c.0 == f.filter) {
        let w = p.width_of(name, &p.fonts.sub) + 34.0;
        let th_ = (m().bar_h - 28.0).clamp(20.0, 28.0) / 2.0;
        let cy = (bar.top + bar.bottom) / 2.0;
        let r = D2D_RECT_F { left: x0, top: cy - th_, right: x0 + w, bottom: cy + th_ };
        p.fill_round(r, th_, th.accent);
        p.glyph(*g, &p.fonts.chip, D2D_RECT_F { left: r.left + 4.0, top: r.top, right: r.left + 26.0, bottom: r.bottom }, rgba(1.0, 1.0, 1.0, 0.95));
        p.text(name, &p.fonts.sub, D2D_RECT_F { left: r.left + 26.0, top: cy - 8.0, right: r.right, bottom: r.bottom }, rgba(1.0, 1.0, 1.0, 0.95));
        x0 = r.right + 10.0;
    }

    let chips_on = f.chips_alpha > 0.01;
    let text_right = if chips_on { ta.right - f.chips_alpha * (4.0 * (m().chip + 6.0) + 4.0) } else { ta.right };
    let text_rect = D2D_RECT_F { left: x0, top: ta.top, right: text_right.max(x0 + 40.0), bottom: ta.bottom };
    let ty = text_top();
    p.clip(text_rect);
    let t = f.echo_t.clamp(0.0, 1.0);
    match (f.echo, f.echo_prev) {
        (Some(e), prev) => {
            if let Some(pe) = prev.filter(|_| t < 1.0) {
                draw_echo(p, pe, x0, ty - 5.0 * t, 1.0 - t);
            } else if t < 1.0 {
                draw_typed(p, f, x0, ty - 5.0 * t, 1.0 - t, text_rect);
            }
            draw_echo(p, e, x0, ty + 5.0 * (1.0 - t), t);
        }
        (None, Some(pe)) if t < 1.0 => {
            draw_echo(p, pe, x0, ty - 5.0 * t, 1.0 - t);
            draw_typed(p, f, x0, ty + 5.0 * (1.0 - t), t, text_rect);
        }
        _ => draw_typed(p, f, x0, ty, 1.0, text_rect),
    }
    p.unclip();

    // category buttons: only while the mouse is over the bar
    if chips_on {
        for (i, (flt, g, _)) in CHIPS.iter().enumerate() {
            let mut r = chip_rect(i);
            // slide in from the right a little while fading
            let dx = (1.0 - f.chips_alpha) * 10.0 * (4 - i) as f32;
            r.left += dx;
            r.right += dx;
            if f.filter == *flt {
                p.fill_round(r, m().chip / 2.0, fade(th.accent, f.chips_alpha));
                p.glyph(*g, &p.fonts.chip, r, rgba(1.0, 1.0, 1.0, 0.95 * f.chips_alpha));
            } else {
                p.fill_round(r, m().chip / 2.0, fade(th.hover, f.chips_alpha));
                p.glyph(*g, &p.fonts.chip, r, fade(th.text2, f.chips_alpha));
            }
            if f.chips_alpha > 0.5 {
                hit.chips.push((r, *flt));
            }
        }
    }

    // ---------- panel ----------
    if f.panel_h < 8.0 {
        return hit;
    }
    let panel = panel_rect(f.panel_h);
    let ca = f.content_alpha;
    if let Some(s) = &f.stream {
        let pv = D2D_RECT_F { left: panel.left + 22.0, top: panel.top + 16.0, right: panel.right - 22.0, bottom: panel.bottom - if f.status.is_empty() { 14.0 } else { m().footer_h + 4.0 } };
        p.clip(D2D_RECT_F { left: panel.left + 4.0, top: panel.top + 6.0, right: panel.right - 4.0, bottom: pv.bottom });
        draw_stream(p, s, pv, ca);
        p.unclip();
    } else if let Some(pk) = &f.peek {
        p.clip(D2D_RECT_F { left: panel.left, top: panel.top, right: panel.right, bottom: panel.bottom });
        draw_peek(p, f, pk, panel, ca);
        p.unclip();
    } else if m().layout == 1 {
        // List + preview (Yosemite → Sequoia): the List on the left, the selection on the right
        let split = panel.left + (panel.right - panel.left) * m().split;
        draw_list(p, f, D2D_RECT_F { right: split, ..panel }, &mut hit);
        let bottom = if f.status.is_empty() { panel.bottom } else { panel.bottom - m().footer_h };
        p.fill(D2D_RECT_F { left: split, top: panel.top + 10.0, right: split + 1.0, bottom: bottom - 10.0 }, th.line);
        if let Some(pk) = &f.pane {
            let pr = D2D_RECT_F { left: split + 1.0, top: panel.top, right: panel.right, bottom };
            p.clip(pr);
            draw_pane(p, f, pk, pr, ca);
            p.unclip();
        }
    } else {
        draw_list(p, f, panel, &mut hit);
    }
    if !f.status.is_empty() {
        p.fill(D2D_RECT_F { left: panel.left + 16.0, top: panel.bottom - m().footer_h, right: panel.right - 16.0, bottom: panel.bottom - m().footer_h + 1.0 }, th.line);
        p.text(f.status, &p.fonts.sub, D2D_RECT_F { left: panel.left + 20.0, top: panel.bottom - m().footer_h + 6.0, right: panel.right - 20.0, bottom: panel.bottom - 2.0 }, th.text3);
    }
    hit
}

/// The query as typed: selection, text, ghost completion, inline answer, caret.
fn draw_typed(p: &Painter, f: &Frame, x0: f32, ty: f32, alpha: f32, area: D2D_RECT_F) {
    let th = p.theme;
    let text = f.editor.text();
    if alpha <= 0.003 {
        return;
    }
    if text.is_empty() {
        p.text(f.placeholder, &p.fonts.query, D2D_RECT_F { left: x0, top: ty, right: area.right, bottom: area.bottom }, fade(th.text3, alpha));
        if f.caret_on && alpha > 0.5 {
            p.fill(D2D_RECT_F { left: p.snap(x0), top: ty + m().bar_text * 0.1, right: p.snap(x0) + 1.6, bottom: ty + m().bar_text * 1.2 }, th.accent);
        }
        return;
    }
    let Some(l) = p.layout(&text, &p.fonts.query, 4000.0, m().bar_text * 2.0) else { return };
    let tx = x0 - f.text_scroll;
    if f.editor.has_selection() {
        let (a, b) = f.editor.selection();
        let (xa, xb) = (caret_x(&l, f.editor.utf16_index(a)), caret_x(&l, f.editor.utf16_index(b)));
        p.fill_round(D2D_RECT_F { left: tx + xa, top: ty - 1.0, right: tx + xb, bottom: ty + m().bar_text * 1.27 }, 3.0, fade(th.accent, 0.35 * alpha));
    }
    p.draw_layout(&l, tx, ty, fade(th.text, alpha));
    let mut m = DWRITE_TEXT_METRICS::default();
    unsafe {
        let _ = l.GetMetrics(&mut m);
    }
    if f.editor.at_end() {
        let after = tx + m.widthIncludingTrailingWhitespace;
        if let Some(g) = f.ghost {
            p.text(g, &p.fonts.query, D2D_RECT_F { left: after, top: ty, right: area.right + 4000.0, bottom: area.bottom }, fade(th.text3, alpha));
        } else if let Some(ans) = f.inline {
            let gap = if text.ends_with(' ') { 0.0 } else { 6.0 };
            p.text(ans, &p.fonts.query, D2D_RECT_F { left: after + gap, top: ty, right: area.right + 4000.0, bottom: area.bottom }, fade(th.text3, alpha));
        }
    }
    if f.caret_on && !f.editor.has_selection() && alpha > 0.5 {
        let cx = p.snap(tx + caret_x(&l, f.editor.utf16_index(f.editor.caret)));
        p.fill(D2D_RECT_F { left: cx, top: ty + self::m().bar_text * 0.1, right: cx + 1.6, bottom: ty + self::m().bar_text * 1.2 }, th.accent);
    }
}

/// "spo" + "tify" (highlighted like a completion) + " — Application"
fn draw_echo(p: &Painter, e: &Echo, x: f32, ty: f32, alpha: f32) {
    if alpha <= 0.003 {
        return;
    }
    let th = p.theme;
    let font = &p.fonts.query;
    let bt = m().bar_text;
    let r = |x: f32| D2D_RECT_F { left: x, top: ty, right: x + 4000.0, bottom: ty + bt * 1.6 };
    let typed = e.typed.trim_start();
    let starts = !typed.is_empty() && e.name.to_lowercase().starts_with(&typed.to_lowercase());
    let mut cx = x;
    if starts {
        let head: String = e.name.chars().take(typed.chars().count()).collect();
        let tail: String = e.name.chars().skip(typed.chars().count()).collect();
        p.text(&head, font, r(cx), fade(th.text, alpha));
        cx += p.width_of(&head, font);
        let tw = p.width_of(&tail, font);
        if tw > 0.0 {
            p.fill_round(D2D_RECT_F { left: cx, top: ty + 1.0, right: cx + tw, bottom: ty + bt * 1.3 }, 3.0, fade(th.accent, 0.30 * alpha));
        }
        p.text(&tail, font, r(cx), fade(th.text, alpha));
        cx += tw;
    } else {
        p.text(&e.name, font, r(cx), fade(th.text, alpha));
        cx += p.width_of(&e.name, font);
    }
    if !e.kind.is_empty() {
        p.text(&format!(" — {}", e.kind), font, r(cx), fade(th.text3, alpha));
    }
}

fn draw_list(p: &Painter, f: &Frame, panel: D2D_RECT_F, hit: &mut HitMap) {
    let th = p.theme;
    let ca = f.content_alpha;
    let bottom = if f.status.is_empty() { panel.bottom } else { panel.bottom - m().footer_h };
    let list = D2D_RECT_F { left: panel.left + 8.0, top: panel.top + 2.0, right: panel.right - 8.0, bottom: bottom - 2.0 };
    p.clip(list);
    let top = list_top(f.panel_h) - f.scroll;
    // Classic: a column of category names on the left; rows start right of it
    let classic = m().layout == 2;
    let col = if classic { ((list.right - list.left) * 0.26).clamp(80.0, 130.0) } else { 0.0 };
    let list = D2D_RECT_F { left: list.left + col, ..list };
    if classic {
        p.fill(D2D_RECT_F { left: list.left - 4.0, top: list.top, right: list.left - 3.0, bottom: list.bottom }, th.line);
    }

    // gliding selection highlight — strictly clamped inside the selected row's section so it can
    // never land on, overshoot onto, or overlap a Section Header
    if let Some((ry, rh, smin, smax)) = row_section_bounds(f.lines, f.results, f.selected) {
        let (sy, sh) = if f.sel_h > 1.0 && f.sel_y >= smin - 0.5 && f.sel_y + f.sel_h <= smax + 0.5 {
            (f.sel_y.clamp(smin, (smax - f.sel_h).max(smin)), f.sel_h)
        } else {
            (ry, rh)
        };
        let r = D2D_RECT_F { left: list.left, top: top + sy + 1.0, right: list.right, bottom: top + sy + sh - 1.0 };
        p.fill_round(r, m().sel_radius, fade(th.accent, ca));
    }

    let mut y = top;
    let mut last_cat: Option<Category> = None;
    for l in f.lines {
        let h = line_height(l, f.results);
        if classic {
            if let Line::Row(i) = l {
                let c = f.results[*i].category;
                if last_cat != Some(c) {
                    last_cat = Some(c);
                    if y + h >= list.top - 12.0 && y <= list.bottom + 12.0 {
                        let a = f.row_anim.get(*i).copied().unwrap_or(1.0) * ca;
                        p.text(c.header(), &p.fonts.sub_right, D2D_RECT_F { left: list.left - col, top: y, right: list.left - 10.0, bottom: y + h }, fade(th.text3, a));
                    }
                }
            }
        }
        if y + h >= list.top - 12.0 && y <= list.bottom + 12.0 {
            match l {
                Line::Header(c) => {
                    p.text(c.header(), &p.fonts.header, D2D_RECT_F { left: list.left + 12.0, top: y + 8.0, right: list.right - 8.0, bottom: y + h }, fade(th.text3, ca));
                }
                Line::Row(i) => {
                    let r = &f.results[*i];
                    let a = f.row_anim.get(*i).copied().unwrap_or(1.0) * ca;
                    let dy = (1.0 - f.row_anim.get(*i).copied().unwrap_or(1.0)) * 8.0;
                    let row = D2D_RECT_F { left: list.left, top: y + 1.0 + dy, right: list.right, bottom: y + h - 1.0 + dy };
                    let selected = *i == f.selected;
                    if !selected && f.row_hover && f.hover == Some(*i) {
                        p.fill_round(row, m().sel_radius, fade(th.hover, a));
                    }
                    draw_row(p, f, r, row, selected, a);
                    hit.rows.push((D2D_RECT_F { left: row.left, top: y + 1.0, right: row.right, bottom: y + h - 1.0 }, *i));
                }
            }
        }
        y += h;
    }
    p.unclip();
}

fn draw_row(p: &Painter, f: &Frame, r: &SearchResult, row: D2D_RECT_F, selected: bool, a: f32) {
    let th = p.theme;
    let (tc, sc) = if selected { (rgba(1.0, 1.0, 1.0, a), rgba(1.0, 1.0, 1.0, 0.78 * a)) } else { (fade(th.text, a), fade(th.text2, a)) };
    let h = row.bottom - row.top;
    let ix = row.left + 10.0;
    let iy = row.top + (h - m().icon) / 2.0;
    let ir = D2D_RECT_F { left: p.snap(ix), top: p.snap(iy), right: p.snap(ix) + m().icon, bottom: p.snap(iy) + m().icon };
    draw_icon(p, &r.icon, ir, f.icons, if selected { rgba(1.0, 1.0, 1.0, 0.95 * a) } else { fade(th.text2, a) }, a);
    let tx = ir.right + 12.0;
    let right = row.right - 14.0;
    let avail = (right - tx).max(1.0);
    if r.category == Category::Answer {
        if r.subtitle.is_empty() {
            p.text(&r.title, &p.fonts.answer, D2D_RECT_F { left: tx, top: row.top, right, bottom: row.bottom }, tc);
        } else if let Some(l) = p.layout(&r.title, &p.fonts.answer, avail, h) {
            let mut tm = DWRITE_TEXT_METRICS::default();
            unsafe {
                let _ = l.GetMetrics(&mut tm);
            }
            let tw = tm.widthIncludingTrailingWhitespace.min(avail * 0.62).max(1.0);
            unsafe {
                let _ = l.SetMaxWidth(tw + 2.0);
            }
            p.draw_layout(&l, tx, row.top, tc);
            p.text(&r.subtitle, &p.fonts.sub_right, D2D_RECT_F { left: tx + tw + 18.0, top: row.top, right, bottom: row.bottom }, sc);
        }
        return;
    }
    if r.subtitle.is_empty() {
        p.text(&r.title, &p.fonts.title, D2D_RECT_F { left: tx, top: row.top, right, bottom: row.bottom }, tc);
        return;
    }
    // Single DirectWrite layout per text (measure + draw with the same layout, halving per-frame churn)
    let sub_lay = p.layout(&r.subtitle, &p.fonts.sub_right, avail, h);
    let sub_w = sub_lay
        .as_ref()
        .map(|l| {
            let mut tm = DWRITE_TEXT_METRICS::default();
            unsafe {
                let _ = l.GetMetrics(&mut tm);
            }
            tm.widthIncludingTrailingWhitespace
        })
        .unwrap_or(0.0);
    let title_cap = (avail - sub_w.min(avail * 0.38) - 16.0).max(avail * 0.45).min(avail);
    let tw = if let Some(l) = p.layout(&r.title, &p.fonts.title, avail, h) {
        let mut tm = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut tm);
        }
        let tw = tm.widthIncludingTrailingWhitespace.min(title_cap).max(avail * 0.45).min(avail);
        unsafe {
            let _ = l.SetMaxWidth(tw + 1.0);
        }
        p.draw_layout(&l, tx, row.top, tc);
        tw
    } else {
        title_cap
    };
    if let Some(l) = sub_lay {
        let sub_left = tx + tw + 16.0;
        if sub_left < right {
            unsafe {
                let _ = l.SetMaxWidth((right - sub_left).max(1.0));
            }
            p.draw_layout(&l, sub_left, row.top, sc);
        }
    }
}

/// Streamed text, pinned to the bottom like a terminal (newest output visible).
fn draw_stream(p: &Painter, s: &StreamInfo, pv: D2D_RECT_F, alpha: f32) {
    let th = p.theme;
    let font = if s.chat { &p.fonts.p_body } else { &p.fonts.p_mono };
    let mut text = s.text.to_string();
    if s.running {
        text.push_str(if s.chat { " ▍" } else { "▍" });
    }
    if text.trim().is_empty() {
        p.text(if s.chat { "…" } else { "(no output yet)" }, &p.fonts.p_body, pv, fade(th.text3, alpha));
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
        p.draw_layout(&l, pv.left, y, fade(th.text, alpha));
    }
}

fn draw_peek(p: &Painter, f: &Frame, pk: &PeekInfo, panel: D2D_RECT_F, alpha: f32) {
    let th = p.theme;
    let r = pk.result;
    let inner = D2D_RECT_F { left: panel.left + 24.0, top: panel.top + 20.0, right: panel.right - 24.0, bottom: panel.bottom - 20.0 };
    if let Preview::Text(t) = &r.preview {
        p.text(&r.title, &p.fonts.p_title, D2D_RECT_F { left: inner.left, top: inner.top, right: inner.right, bottom: inner.top + 30.0 }, fade(th.text, alpha));
        if let Some(l) = p.layout(t, &p.fonts.p_body, inner.right - inner.left, inner.bottom - inner.top - 40.0) {
            p.draw_layout(&l, inner.left, inner.top + 40.0, fade(th.text, alpha));
        }
        return;
    }
    // image / big icon on the left, details on the right
    let side = (inner.bottom - inner.top).min(256.0);
    let img_r = D2D_RECT_F { left: inner.left, top: inner.top, right: inner.left + side, bottom: inner.top + side };
    if let Some(b) = pk.image {
        let size = unsafe { b.GetPixelSize() };
        let (bw, bh) = (size.width as f32 / p.scale, size.height as f32 / p.scale);
        let s = (side / bw).min(side / bh).min(1.0);
        let (w, h) = (bw * s, bh * s);
        let x = img_r.left + (side - w) / 2.0;
        let y = img_r.top + (side - h) / 2.0;
        p.bitmap(b, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }, alpha);
    } else {
        match &r.icon {
            Icon::Glyph(g) => p.glyph(*g, &p.fonts.icon_big, img_r, fade(th.text2, alpha)),
            _ => draw_icon(p, &r.icon, D2D_RECT_F { left: img_r.left + side / 2.0 - 48.0, top: img_r.top + side / 2.0 - 48.0, right: img_r.left + side / 2.0 + 48.0, bottom: img_r.top + side / 2.0 + 48.0 }, f.icons, fade(th.text2, alpha), alpha),
        }
    }
    let x = img_r.right + 24.0;
    let w = inner.right - x;
    p.text(&r.title, &p.fonts.p_title, D2D_RECT_F { left: x, top: inner.top, right: inner.right, bottom: inner.top + 56.0 }, fade(th.text, alpha));
    let mut y = inner.top + 58.0;
    if let Some(l) = p.layout(pk.meta, &p.fonts.sub, w, 90.0) {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut m);
        }
        p.draw_layout(&l, x, y, fade(th.text2, alpha));
        y += m.height + 14.0;
    }
    for line in pk.lines {
        if y > inner.bottom - 14.0 {
            break;
        }
        p.text(line, &p.fonts.p_mono, D2D_RECT_F { left: x, top: y, right: inner.right, bottom: y + 16.0 }, fade(th.text2, alpha));
        y += 16.0;
    }
    p.text("Shift+Space or Esc closes", &p.fonts.sub, D2D_RECT_F { left: x, top: inner.bottom - 14.0, right: inner.right, bottom: inner.bottom + 4.0 }, fade(th.text3, alpha));
}

/// The right-hand preview pane (List + preview layout): picture on top, then name, details and
/// the first lines of a text file / a folder's contents — like Spotlight from Yosemite to Sequoia.
fn draw_pane(p: &Painter, f: &Frame, pk: &PeekInfo, r: D2D_RECT_F, alpha: f32) {
    let th = p.theme;
    let res = pk.result;
    let inner = D2D_RECT_F { left: r.left + 20.0, top: r.top + 18.0, right: r.right - 18.0, bottom: r.bottom - 12.0 };
    let w = inner.right - inner.left;
    if let Preview::Answer { big, small } = &res.preview {
        p.text(big, &p.fonts.p_title, D2D_RECT_F { left: inner.left, top: inner.top + 20.0, right: inner.right, bottom: inner.top + 60.0 }, fade(th.text, alpha));
        p.text(small, &p.fonts.p_body, D2D_RECT_F { left: inner.left, top: inner.top + 64.0, right: inner.right, bottom: inner.top + 90.0 }, fade(th.text2, alpha));
        return;
    }
    let side = (w * 0.5).min((inner.bottom - inner.top) * 0.42).max(32.0);
    let cx = (inner.left + inner.right) / 2.0;
    let img = D2D_RECT_F { left: cx - side / 2.0, top: inner.top, right: cx + side / 2.0, bottom: inner.top + side };
    if let Some(b) = pk.image {
        let size = unsafe { b.GetPixelSize() };
        let (bw, bh) = (size.width as f32 / p.scale, size.height as f32 / p.scale);
        let s = (side / bw).min(side / bh).min(1.0);
        let (iw, ih) = (bw * s, bh * s);
        p.bitmap(b, D2D_RECT_F { left: cx - iw / 2.0, top: img.top + (side - ih) / 2.0, right: cx + iw / 2.0, bottom: img.top + (side + ih) / 2.0 }, alpha);
    } else {
        match &res.icon {
            Icon::Glyph(g) => p.glyph(*g, &p.fonts.icon_big, img, fade(th.text2, alpha)),
            _ => draw_icon(p, &res.icon, D2D_RECT_F { left: cx - 32.0, top: img.top + side / 2.0 - 32.0, right: cx + 32.0, bottom: img.top + side / 2.0 + 32.0 }, f.icons, fade(th.text2, alpha), alpha),
        }
    }
    let mut y = img.bottom + 12.0;
    if let Some(l) = p.layout(&res.title, &p.fonts.p_title, w, 56.0) {
        unsafe {
            let _ = l.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        }
        let mut mt = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut mt);
        }
        p.draw_layout(&l, inner.left, y, fade(th.text, alpha));
        y += mt.height.min(56.0) + 4.0;
    }
    let meta = if pk.meta.is_empty() { kind_label(res) } else { pk.meta.to_string() };
    if let Some(l) = p.layout(&meta, &p.fonts.sub, w, 80.0) {
        unsafe {
            let _ = l.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        }
        let mut mt = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut mt);
        }
        p.draw_layout(&l, inner.left, y, fade(th.text2, alpha));
        y += mt.height + 12.0;
    }
    if !pk.lines.is_empty() {
        p.fill(D2D_RECT_F { left: inner.left, top: y - 6.0, right: inner.right, bottom: y - 5.0 }, th.line);
    }
    for line in pk.lines {
        if y > inner.bottom - 14.0 {
            break;
        }
        p.text(line, &p.fonts.p_mono, D2D_RECT_F { left: inner.left, top: y, right: inner.right, bottom: y + 16.0 }, fade(th.text2, alpha));
        y += 16.0;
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
        match p_dw.CreateTextLayout(&w, &fonts.query, 4000.0, 200.0) {
            Ok(l) => caret_x(&l, pos),
            Err(_) => 0.0,
        }
    }
}

/// UTF-16 position under x (for mouse clicks in the field).
pub fn hit_text(dw: &IDWriteFactory, fonts: &Fonts, text: &str, x: f32) -> u32 {
    let w: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let Ok(l) = dw.CreateTextLayout(&w, &fonts.query, 4000.0, 200.0) else { return 0 };
        let mut trailing = windows::core::BOOL(0);
        let mut inside = windows::core::BOOL(0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        if l.HitTestPoint(x, 10.0, &mut trailing, &mut inside, &mut m).is_err() {
            return 0;
        }
        m.textPosition + if trailing.as_bool() { m.length } else { 0 }
    }
}

fn draw_icon(p: &Painter, icon: &Icon, r: D2D_RECT_F, icons: &HashMap<String, Option<ID2D1Bitmap1>>, glyph_color: D2D1_COLOR_F, alpha: f32) {
    match icon {
        Icon::Shell(k) => {
            if let Some(Some(b)) = icons.get(k) {
                p.bitmap(b, r, alpha);
            } else {
                p.glyph('\u{E7C3}', &p.fonts.icon, r, glyph_color);
            }
        }
        Icon::Glyph(g) => p.glyph(*g, &p.fonts.icon, r, glyph_color),
        Icon::None => {}
    }
}
