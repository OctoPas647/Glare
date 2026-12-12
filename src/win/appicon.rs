//! The Glare logo as a Windows icon at the exact pixel size each place asks for (decision 158).
//!
//! `assets/glare.ico` holds a frame for every small/big icon size from 100 % to 300 % scaling
//! (made from `assets/glare.svg` by `tools/icongen`). `LoadIconW` always returns the 32 px frame,
//! which Windows then stretches — blurry on a 4K screen. Here every caller names a DPI, gets
//! `SM_CXSMICON` / `SM_CXICON` for it, and `LoadImageW` picks that exact frame. Handles are cached
//! for the life of the process (a handful of icons, never destroyed).

use parking_lot::Mutex;
use std::collections::HashMap;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// px → HICON (as isize: HICON isn't Send).
static CACHE: Mutex<Option<HashMap<i32, isize>>> = Mutex::new(None);

/// The logo at exactly `px` × `px` (16–256).
pub fn icon(px: i32) -> HICON {
    let px = px.clamp(16, 256);
    let mut g = CACHE.lock();
    let map = g.get_or_insert_with(HashMap::new);
    if let Some(&h) = map.get(&px) {
        return HICON(h as _);
    }
    let h = unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        LoadImageW(Some(hinst.into()), PCWSTR(1 as _), IMAGE_ICON, px, px, LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0))
            .unwrap_or_default()
    };
    if !h.is_invalid() {
        map.insert(px, h.0 as isize);
    }
    h
}

fn metric(m: SYSTEM_METRICS_INDEX, base: i32, dpi: u32) -> i32 {
    let v = unsafe { GetSystemMetricsForDpi(m, dpi) };
    if v > 0 {
        v
    } else {
        (base as u32 * dpi.max(96) / 96) as i32
    }
}

/// Small icon (title bar, tray, Alt+Tab list) for a DPI.
pub fn small(dpi: u32) -> HICON {
    icon(metric(SM_CXSMICON, 16, dpi))
}

/// Big icon (taskbar button, Alt+Tab, notifications) for a DPI.
pub fn big(dpi: u32) -> HICON {
    icon(metric(SM_CXICON, 32, dpi))
}

/// Pixel size of the small icon at the taskbar's DPI — what the tray icon should be.
pub fn tray_px() -> i32 {
    metric(SM_CXSMICON, 16, taskbar_dpi())
}

/// DPI of the monitor the taskbar is on (the tray draws at that scale), else the system DPI.
pub fn taskbar_dpi() -> u32 {
    unsafe {
        if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
            let d = GetDpiForWindow(tray);
            if d >= 48 {
                return d;
            }
        }
        GetDpiForSystem().max(96)
    }
}

/// Window-class icons at the system DPI (used until `set_window_icons` gives a window its own).
pub fn class_icons() -> (HICON, HICON) {
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    (big(dpi), small(dpi))
}

/// Give a window the small and big icon for the DPI of the monitor it is on. Call after creating
/// it and on `WM_DPICHANGED`.
pub fn set_window_icons(hwnd: HWND) {
    unsafe {
        let dpi = GetDpiForWindow(hwnd).max(96);
        let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(small(dpi).0 as isize)));
        let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(big(dpi).0 as isize)));
    }
}
