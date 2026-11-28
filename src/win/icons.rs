//! Icons and thumbnails for any shell item (apps, files, folders, Control Panel tasks),
//! returned as premultiplied BGRA pixels for Direct2D at exactly the requested pixel size.

use windows::core::HSTRING;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::*;

pub struct Pixels {
    pub width: u32,
    pub height: u32,
    /// premultiplied BGRA, top-down
    pub data: Vec<u8>,
}

/// `thumbnail = false` -> the icon; `true` -> a real thumbnail when the file has one (photos, videos, PDFs).
pub fn load(parsing: &str, size: i32, thumbnail: bool) -> Option<Pixels> {
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(parsing), None).ok()?;
        // List icons: ask for the exact pixel size so the shell picks the best frame of the icon
        // (256/48/32 px) and scales it with its own high-quality filter -> drawn 1:1, pixel-sharp.
        let flags = if thumbnail { SIIGBF_RESIZETOFIT } else { SIIGBF_ICONONLY };
        let hbm = item.GetImage(SIZE { cx: size, cy: size }, flags).ok()?;
        let px = hbitmap_pixels(hbm);
        let _ = DeleteObject(hbm.into());
        px
    }
}

unsafe fn hbitmap_pixels(hbm: HBITMAP) -> Option<Pixels> {
    let mut bm = BITMAP::default();
    if GetObjectW(hbm.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) == 0 {
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    if w <= 0 || h <= 0 {
        return None;
    }
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut data = vec![0u8; (w * h * 4) as usize];
    let dc = GetDC(None);
    let lines = GetDIBits(dc, hbm, 0, h as u32, Some(data.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
    ReleaseDC(None, dc);
    if lines == 0 {
        return None;
    }
    // no alpha channel at all -> opaque
    if !data.chunks_exact(4).any(|p| p[3] != 0) {
        for p in data.chunks_exact_mut(4) {
            p[3] = 255;
        }
    }
    Some(Pixels { width: w as u32, height: h as u32, data })
}
