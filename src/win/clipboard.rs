//! Clipboard history capture (text, files, images) and putting items back / pasting them.
//! Content that password managers mark as private is never recorded.

use super::util::*;
use crate::search::store::Store;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use windows::core::HSTRING;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const CF_DIB: u32 = 8;

/// Set while Glare itself writes, so its own writes aren't recorded again.
pub static SELF_WRITE: AtomicBool = AtomicBool::new(false);

static CLIP_PENDING: AtomicBool = AtomicBool::new(false);
static CLIP_THREAD: OnceLock<Option<std::thread::Thread>> = OnceLock::new();

pub fn image_dir() -> std::path::PathBuf {
    crate::config::data_dir().join("clips")
}

pub fn start_listening(hwnd: HWND) {
    unsafe {
        let _ = AddClipboardFormatListener(hwnd);
    }
}

/// Off-UI-thread clipboard worker: `WM_CLIPBOARDUPDATE` only sets a flag and unparks this thread
/// so clipboard open retries, BMP image saves and SQLite writes never stall the UI thread.
pub fn capture_async(store: &Arc<Store>) {
    let t = CLIP_THREAD.get_or_init(|| {
        let st = store.clone();
        std::thread::Builder::new()
            .name("glare-clip".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                super::util::lower_thread_io_priority();
                loop {
                    while !CLIP_PENDING.swap(false, Ordering::AcqRel) {
                        std::thread::park();
                    }
                    let _ = crate::catch::guarded("clipboard", || capture(&st));
                }
            })
            .ok()
            .map(|h| h.thread().clone())
    });
    if let Some(t) = t {
        CLIP_PENDING.store(true, Ordering::Release);
        t.unpark();
    }
}

fn fmt(name: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) }
}

/// Called on WM_CLIPBOARDUPDATE.
pub fn capture(store: &Store) {
    if SELF_WRITE.swap(false, Ordering::AcqRel) {
        return;
    }
    // Clipboard history switched off: record nothing new (decision 123)
    let (on, skip_private) = crate::switches::with(|s| (s.source_on("clipboard"), s.skip_private_clips));
    if !on {
        return;
    }
    unsafe {
        let private = [fmt("ExcludeClipboardContentFromMonitorProcessing"), fmt("Clipboard Viewer Ignore")];
        if skip_private && private.iter().any(|f| IsClipboardFormatAvailable(*f).is_ok()) {
            return;
        }
        let can_include = fmt("CanIncludeInClipboardHistory");
        let mut opened = false;
        for _ in 0..8 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if !opened {
            return;
        }
        let result = (|| {
            if skip_private && IsClipboardFormatAvailable(can_include).is_ok() {
                if let Ok(h) = GetClipboardData(can_include) {
                    let p = GlobalLock(HGLOBAL(h.0)) as *const u32;
                    let v = if p.is_null() { 1 } else { *p };
                    let _ = GlobalUnlock(HGLOBAL(h.0));
                    if v == 0 {
                        return None;
                    }
                }
            }
            if IsClipboardFormatAvailable(CF_HDROP).is_ok() {
                let h = GetClipboardData(CF_HDROP).ok()?;
                let hdrop = HDROP(h.0);
                let n = DragQueryFileW(hdrop, u32::MAX, None);
                let mut files = Vec::new();
                for i in 0..n {
                    let mut buf = vec![0u16; 1024];
                    let len = DragQueryFileW(hdrop, i, Some(&mut buf));
                    files.push(String::from_utf16_lossy(&buf[..len as usize]));
                }
                if !files.is_empty() {
                    return Some(("files", files.join("\n"), Some(files[0].clone())));
                }
            }
            if IsClipboardFormatAvailable(CF_UNICODETEXT).is_ok() {
                let h = GetClipboardData(CF_UNICODETEXT).ok()?;
                let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
                if p.is_null() {
                    return None;
                }
                let mut n = 0;
                while *p.add(n) != 0 && n < 400_000 {
                    n += 1;
                }
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                let _ = GlobalUnlock(HGLOBAL(h.0));
                if s.trim().is_empty() {
                    return None;
                }
                return Some(("text", s, None));
            }
            if IsClipboardFormatAvailable(CF_DIB).is_ok() {
                let h = GetClipboardData(CF_DIB).ok()?;
                let size = GlobalSize(HGLOBAL(h.0));
                let p = GlobalLock(HGLOBAL(h.0)) as *const u8;
                if p.is_null() || size < 40 {
                    return None;
                }
                let dib = std::slice::from_raw_parts(p, size).to_vec();
                let _ = GlobalUnlock(HGLOBAL(h.0));
                let (w, h) = (i32::from_le_bytes(dib[4..8].try_into().ok()?), i32::from_le_bytes(dib[8..12].try_into().ok()?).abs());
                let path = save_bmp(&dib)?;
                return Some(("image", format!("Image {w}×{h}"), Some(path)));
            }
            None
        })();
        let _ = CloseClipboard();
        if let Some((kind, text, path)) = result {
            store.add_clip(kind, &text, path.as_deref());
        }
    }
}

/// CF_DIB -> .bmp file (adds the 14-byte file header).
fn save_bmp(dib: &[u8]) -> Option<String> {
    let header_size = u32::from_le_bytes(dib[0..4].try_into().ok()?);
    let bits = u16::from_le_bytes(dib[14..16].try_into().ok()?);
    let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);
    let clr_used = u32::from_le_bytes(dib[32..36].try_into().ok()?);
    let palette = if bits <= 8 { 4 * if clr_used == 0 { 1u32 << bits } else { clr_used } } else { 0 };
    let masks = if compression == 3 && header_size == 40 { 12 } else { 0 };
    let offset = 14 + header_size + palette + masks;
    let mut out = Vec::with_capacity(dib.len() + 14);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((dib.len() + 14) as u32).to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(dib);
    let _ = std::fs::create_dir_all(image_dir());
    let p = image_dir().join(format!("{}.bmp", crate::search::store::now_millis()));
    std::fs::write(&p, out).ok()?;
    Some(p.to_string_lossy().to_string())
}

fn set_data(format: u32, bytes: &[u8]) -> bool {
    unsafe {
        for _ in 0..10 {
            if OpenClipboard(None).is_ok() {
                let _ = EmptyClipboard();
                let ok = (|| {
                    let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).ok()?;
                    let p = GlobalLock(h) as *mut u8;
                    if p.is_null() {
                        return None;
                    }
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
                    let _ = GlobalUnlock(h);
                    SetClipboardData(format, Some(HANDLE(h.0))).ok()?;
                    Some(())
                })()
                .is_some();
                let _ = CloseClipboard();
                return ok;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }
    false
}

/// Put a history item back on the clipboard.
pub fn restore(c: &crate::search::store::Clip) -> bool {
    SELF_WRITE.store(true, Ordering::Release);
    let ok = match c.kind.as_str() {
        "files" => {
            // DROPFILES { pFiles=20, pt, fNC, fWide=1 } + double-null-terminated UTF-16 list
            let mut b: Vec<u8> = Vec::new();
            b.extend_from_slice(&20u32.to_le_bytes());
            b.extend_from_slice(&[0u8; 8]);
            b.extend_from_slice(&0u32.to_le_bytes());
            b.extend_from_slice(&1u32.to_le_bytes());
            for f in c.text.split('\n').filter(|s| !s.is_empty()) {
                for u in f.encode_utf16().chain(std::iter::once(0)) {
                    b.extend_from_slice(&u.to_le_bytes());
                }
            }
            b.extend_from_slice(&[0, 0]);
            set_data(CF_HDROP, &b)
        }
        "image" => match c.path.as_deref().and_then(|p| std::fs::read(p).ok()) {
            Some(bmp) if bmp.len() > 14 => set_data(CF_DIB, &bmp[14..]),
            _ => false,
        },
        _ => {
            let w = wide(&c.text);
            let bytes: Vec<u8> = w.iter().flat_map(|u| u.to_le_bytes()).collect();
            set_data(CF_UNICODETEXT, &bytes)
        }
    };
    if !ok {
        SELF_WRITE.store(false, Ordering::Release);
    }
    ok
}

/// Give focus back to `target` and press Ctrl+V there.
pub fn paste_into(target: HWND) {
    let hv = target.0 as isize;
    std::thread::spawn(move || unsafe {
        std::thread::sleep(std::time::Duration::from_millis(60));
        let t = HWND(hv as _);
        if !t.is_invalid() {
            let _ = SetForegroundWindow(t);
        }
        std::thread::sleep(std::time::Duration::from_millis(90));
        send_keys(&[VK_CONTROL, VK_V]);
    });
}

pub fn send_keys(keys: &[VIRTUAL_KEY]) {
    let mut inputs = Vec::new();
    for k in keys {
        inputs.push(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: *k, ..Default::default() } } });
    }
    for k in keys.iter().rev() {
        inputs.push(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: *k, dwFlags: KEYEVENTF_KEYUP, ..Default::default() } } });
    }
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

pub fn prune(store: &Store) {
    let (days, max) = crate::switches::with(|s| (s.clip_days as i64, s.clip_max as i64));
    for f in store.prune_clips(days, max) {
        let _ = std::fs::remove_file(f);
    }
}
