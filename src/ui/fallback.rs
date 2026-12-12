//! Plain-GDI Emergency Fallback renderer (ADR 0008):
//! Zero D3D11, zero DirectComposition, zero Direct2D, zero DirectWrite.
//! Activated automatically only if GPU + WARP graphics cannot initialize or fail repeatedly,
//! so Glare ALWAYS displays a crisp, usable Bar and List no matter what happens to the GPU stack.

use super::editor::Editor;
use super::view::{self, HitMap, Line};
use crate::search::result::*;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const CLASS_FALLBACK: PCWSTR = w!("GlareFallback");

pub struct FallbackState<'a> {
    pub dark: bool,
    pub accent_rgb: (u8, u8, u8),
    pub scale: f32,
    pub editor: &'a Editor,
    pub placeholder: &'a str,
    pub results: &'a [SearchResult],
    pub lines: &'a [Line],
    pub selected: usize,
    pub scroll: f32,
    pub panel_h: f32,
    pub status: &'a str,
    pub caret_on: bool,
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

pub fn create_fallback_window(wndproc: WNDPROC) -> Option<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: wndproc,
            hInstance: hinst.into(),
            lpszClassName: CLASS_FALLBACK,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: crate::win::appicon::class_icons().0,
            hIconSm: crate::win::appicon::class_icons().1,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let (w, h) = view::window_size_dip();
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CLASS_FALLBACK,
            w!("Glare"),
            WS_POPUP,
            0,
            0,
            w as i32,
            h as i32,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .ok()
    }
}

/// Paint the plain-GDI emergency UI directly into `hwnd` using a double-buffered memory DC
/// and return the hit map for mouse clicks.
pub fn paint(hwnd: HWND, st: &FallbackState) -> HitMap {
    let mut hit = HitMap { rows: Vec::new(), chips: Vec::new() };
    let s = st.scale.max(0.5);
    let px = |v: f32| (v * s).round() as i32;
    let m = view::m();
    let bar = view::bar_rect();
    let has_panel = st.panel_h >= 8.0;
    let panel = view::panel_rect(st.panel_h);
    let (ww, wh) = view::window_size_dip();
    let (w, h) = (px(ww).max(1), px(wh).max(1));

    unsafe {
        let hdc = GetDC(Some(hwnd));
        if hdc.is_invalid() {
            return hit;
        }
        let mem = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        if mem.is_invalid() || bmp.is_invalid() {
            if !bmp.is_invalid() {
                let _ = DeleteObject(bmp.into());
            }
            if !mem.is_invalid() {
                let _ = DeleteDC(mem);
            }
            ReleaseDC(Some(hwnd), hdc);
            return hit;
        }
        let old_bmp = SelectObject(mem, bmp.into());

        let bg = if st.dark { rgb(28, 28, 32) } else { rgb(246, 246, 248) };
        let border = if st.dark { rgb(72, 72, 80) } else { rgb(200, 200, 208) };
        let text_c = if st.dark { rgb(245, 245, 247) } else { rgb(20, 20, 24) };
        let sub_c = if st.dark { rgb(170, 170, 178) } else { rgb(95, 95, 105) };
        let sel_bg = rgb(st.accent_rgb.0, st.accent_rgb.1, st.accent_rgb.2);
        let sel_fg = rgb(255, 255, 255);

        let bg_br = CreateSolidBrush(bg);
        let bd_pen = CreatePen(PS_SOLID, px(1.0).max(1), border);
        let sel_br = CreateSolidBrush(sel_bg);
        let full = RECT { left: 0, top: 0, right: w, bottom: h };
        FillRect(mem, &full, bg_br);

        let old_br = SelectObject(mem, bg_br.into());
        let old_pen = SelectObject(mem, bd_pen.into());
        let _ = SetBkMode(mem, TRANSPARENT);

        let f_bar = make_font(px(m.bar_text * 1.15), 400);
        let f_title = make_font(px(m.list_text * 1.15), 400);
        let f_sub = make_font(px((m.list_text * 0.92).max(11.0)), 400);
        let f_hdr = make_font(px((m.list_text * 0.85).max(10.0)), 600);

        // Bar frame + query text
        let br = RECT { left: px(bar.left), top: px(bar.top), right: px(bar.right), bottom: px(bar.bottom) };
        let rad = px(m.bar_radius.min(18.0));
        let _ = RoundRect(mem, br.left, br.top, br.right, br.bottom, rad, rad);

        let old_f = SelectObject(mem, f_bar.into());
        let query = st.editor.text();
        let shown = if query.is_empty() {
            st.placeholder.to_string()
        } else if st.caret_on {
            format!("{query}|")
        } else {
            query.clone()
        };
        let _ = SetTextColor(mem, if query.is_empty() { sub_c } else { text_c });
        let mut tr = RECT { left: px(bar.left + 18.0), top: br.top, right: px(bar.right - 16.0), bottom: br.bottom };
        draw_line(mem, &shown, &mut tr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

        // Panel + list
        if has_panel {
            let pr = RECT { left: px(panel.left), top: px(panel.top), right: px(panel.right), bottom: px(panel.bottom) };
            let prad = px(m.panel_radius.min(16.0));
            let _ = SelectObject(mem, bg_br.into());
            let _ = RoundRect(mem, pr.left, pr.top, pr.right, pr.bottom, prad, prad);

            let bottom_dip = if st.status.is_empty() { panel.bottom } else { panel.bottom - m.footer_h };
            let clip_rgn = CreateRectRgn(px(panel.left + 6.0), px(panel.top + 4.0), px(panel.right - 6.0), px(bottom_dip - 2.0));
            let _ = SelectClipRgn(mem, Some(clip_rgn));

            let mut y = view::list_top(st.panel_h) - st.scroll;
            for l in st.lines {
                let lh = view::line_height(l, st.results);
                if y + lh >= panel.top && y <= bottom_dip {
                    match l {
                        Line::Header(c) => {
                            let _ = SelectObject(mem, f_hdr.into());
                            let _ = SetTextColor(mem, sub_c);
                            let mut r = RECT { left: px(panel.left + 16.0), top: px(y + 4.0), right: px(panel.right - 16.0), bottom: px(y + lh) };
                            draw_line(mem, c.header(), &mut r, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
                        }
                        Line::Row(i) => {
                            if let Some(res) = st.results.get(*i) {
                                let is_sel = *i == st.selected;
                                let row_dip = D2D_RECT_F { left: panel.left + 8.0, top: y + 1.0, right: panel.right - 8.0, bottom: y + lh - 1.0 };
                                hit.rows.push((row_dip, *i));
                                let rr = RECT { left: px(row_dip.left), top: px(row_dip.top), right: px(row_dip.right), bottom: px(row_dip.bottom) };
                                if is_sel {
                                    FillRect(mem, &rr, sel_br);
                                }
                                let _ = SelectObject(mem, f_title.into());
                                let _ = SetTextColor(mem, if is_sel { sel_fg } else { text_c });
                                let split = px(row_dip.left + (row_dip.right - row_dip.left) * 0.65);
                                let mut t_r = RECT { left: px(row_dip.left + 12.0), top: rr.top, right: split, bottom: rr.bottom };
                                draw_line(mem, &res.title, &mut t_r, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
                                if !res.subtitle.is_empty() {
                                    let _ = SelectObject(mem, f_sub.into());
                                    let _ = SetTextColor(mem, if is_sel { sel_fg } else { sub_c });
                                    let mut s_r = RECT { left: split + px(8.0), top: rr.top, right: px(row_dip.right - 12.0), bottom: rr.bottom };
                                    draw_line(mem, &res.subtitle, &mut s_r, DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
                                }
                            }
                        }
                    }
                }
                y += lh;
            }
            let _ = SelectClipRgn(mem, None);
            let _ = DeleteObject(clip_rgn.into());

            if !st.status.is_empty() {
                let _ = SelectObject(mem, f_sub.into());
                let _ = SetTextColor(mem, sub_c);
                let mut fr = RECT { left: px(panel.left + 16.0), top: px(panel.bottom - m.footer_h), right: px(panel.right - 16.0), bottom: px(panel.bottom - 2.0) };
                draw_line(mem, st.status, &mut fr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
            }
        }

        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);

        let _ = SelectObject(mem, old_f);
        let _ = SelectObject(mem, old_br);
        let _ = SelectObject(mem, old_pen);
        let _ = SelectObject(mem, old_bmp);
        let _ = DeleteObject(f_bar.into());
        let _ = DeleteObject(f_title.into());
        let _ = DeleteObject(f_sub.into());
        let _ = DeleteObject(f_hdr.into());
        let _ = DeleteObject(bg_br.into());
        let _ = DeleteObject(sel_br.into());
        let _ = DeleteObject(bd_pen.into());
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(Some(hwnd), hdc);
    }
    hit
}

unsafe fn make_font(height: i32, weight: i32) -> HFONT {
    CreateFontW(
        -height.max(10),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        FONT_CHARSET(1),          // DEFAULT_CHARSET
        FONT_OUTPUT_PRECISION(0), // OUT_DEFAULT_PRECIS
        FONT_CLIP_PRECISION(0),   // CLIP_DEFAULT_PRECIS
        FONT_QUALITY(5),          // CLEARTYPE_QUALITY
        0,                        // DEFAULT_PITCH | FF_DONTCARE
        w!("Segoe UI"),
    )
}

unsafe fn draw_line(hdc: HDC, text: &str, r: &mut RECT, flags: DRAW_TEXT_FORMAT) {
    let mut w: Vec<u16> = text.encode_utf16().collect();
    let _ = DrawTextW(hdc, &mut w, r, flags);
}

/// Self-test: verify the plain-GDI emergency fallback window can be created, painted, and destroyed
/// with zero GPU/DComp/D2D involvement.
pub fn self_test() -> bool {
    unsafe extern "system" fn dummy(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        DefWindowProcW(h, m, w, l)
    }
    let Some(hwnd) = create_fallback_window(Some(dummy)) else { return false };
    let ed = Editor::default();
    let results = vec![SearchResult::new("app:notepad", "Notepad", Category::TopHit).sub("Application")];
    let lines = view::lines(&results);
    let st = FallbackState {
        dark: true,
        accent_rgb: (0, 120, 215),
        scale: 1.0,
        editor: &ed,
        placeholder: "Search or Ask",
        results: &results,
        lines: &lines,
        selected: 0,
        scroll: 0.0,
        panel_h: 120.0,
        status: "",
        caret_on: true,
    };
    let hit = paint(hwnd, &st);
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    hit.rows.len() == 1
}
