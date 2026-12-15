//! Small Win32 helpers: wide strings, known folders, shell execute, reveal, clipboard.

use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { p.to_string().unwrap_or_default() }
}

pub fn from_wide_buf(b: &[u16]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf16_lossy(&b[..n])
}

/// Resolve a Known Folder GUID string like "{6D809377-...}" to its path.
pub fn known_folder(guid: &str) -> Option<String> {
    let g = windows::core::GUID::try_from(guid.trim_matches(|c| c == '{' || c == '}')).ok()?;
    unsafe {
        let p = SHGetKnownFolderPath(&g, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = from_wide(p);
        CoTaskMemFree(Some(p.0 as _));
        Some(s)
    }
}

/// "{GUID}\sub\path.exe" (as the Start menu stores app paths) -> "C:\...\sub\path.exe"
pub fn resolve_known_path(p: &str) -> Option<String> {
    if p.starts_with('{') {
        let end = p.find('}')?;
        let root = known_folder(&p[..=end])?;
        let rest = p[end + 1..].trim_start_matches('\\');
        return Some(format!("{root}\\{rest}"));
    }
    if p.len() > 2 && p.as_bytes()[1] == b':' {
        return Some(p.to_string());
    }
    None
}

/// ShellExecute. `verb` = Some("runas") for admin. The program gets today's PATH and variables
/// (decision 164).
pub fn shell_open(target: &str, args: Option<&str>, verb: Option<&str>) -> bool {
    super::environ::refresh();
    let t = HSTRING::from(target);
    let a = args.map(HSTRING::from);
    let v = verb.map(HSTRING::from);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(t.as_ptr()),
        lpParameters: a.as_ref().map(|a| PCWSTR(a.as_ptr())).unwrap_or(PCWSTR::null()),
        lpVerb: v.as_ref().map(|v| PCWSTR(v.as_ptr())).unwrap_or(PCWSTR::null()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info).is_ok() }
}

/// Open a shell namespace item (e.g. a Control Panel task) by its absolute parsing name.
pub fn open_shell_item(parsing: &str) -> bool {
    super::environ::refresh();
    unsafe {
        let mut pidl: *mut windows::Win32::UI::Shell::Common::ITEMIDLIST = std::ptr::null_mut();
        if SHParseDisplayName(&HSTRING::from(parsing), None, &mut pidl, 0, None).is_err() || pidl.is_null() {
            return shell_open(&format!("shell:{parsing}"), None, None) || shell_open(parsing, None, None);
        }
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_IDLIST | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            lpIDList: pidl as _,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let ok = ShellExecuteExW(&mut info).is_ok();
        CoTaskMemFree(Some(pidl as _));
        ok
    }
}

/// Show a file or folder selected in Explorer.
pub fn reveal(path: &str) {
    if std::path::Path::new(path).is_dir() {
        shell_open("explorer.exe", Some(&format!("\"{path}\"")), None);
    } else {
        shell_open("explorer.exe", Some(&format!("/select,\"{path}\"")), None);
    }
}

pub fn set_clipboard_text(text: &str) -> bool {
    let w = wide(text);
    unsafe {
        for _ in 0..10 {
            if OpenClipboard(None).is_ok() {
                let _ = EmptyClipboard();
                let bytes = w.len() * 2;
                let ok = (|| -> Option<()> {
                    let h = GlobalAlloc(GMEM_MOVEABLE, bytes).ok()?;
                    let p = GlobalLock(h) as *mut u16;
                    if p.is_null() {
                        return None;
                    }
                    std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                    let _ = GlobalUnlock(h);
                    SetClipboardData(13 /* CF_UNICODETEXT */, Some(HANDLE(h.0))).ok()?;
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

pub fn get_clipboard_text() -> Option<String> {
    unsafe {
        OpenClipboard(None).ok()?;
        let r = (|| {
            let h = GetClipboardData(13).ok()?;
            let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
            if p.is_null() {
                return None;
            }
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(HGLOBAL(h.0));
            Some(s)
        })();
        let _ = CloseClipboard();
        r
    }
}

/// Expand %VARS% in a string.
pub fn expand_env(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let w = HSTRING::from(s);
    let mut buf = vec![0u16; 4096];
    let n = unsafe { windows::Win32::System::Environment::ExpandEnvironmentStringsW(&w, Some(&mut buf)) };
    if n == 0 {
        s.to_string()
    } else {
        from_wide_buf(&buf)
    }
}

pub fn home_dir() -> String {
    std::env::var("USERPROFILE").unwrap_or_default()
}

/// "C:\Users\me\Documents" -> "~\Documents"
pub fn short_home(p: &str) -> String {
    let h = home_dir();
    if !h.is_empty() && p.len() >= h.len() && p[..h.len()].eq_ignore_ascii_case(&h) {
        format!("~{}", &p[h.len()..])
    } else {
        p.to_string()
    }
}

pub fn com_init_mta() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

pub fn com_init_sta() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
}

/// Background thread: low disk + CPU priority and EcoQoS (decision 65).
pub fn lower_thread_io_priority() {
    use windows::Win32::System::Threading::*;
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
    super::qos::background();
}

pub fn message_box(text: &str, caption: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(caption), MB_OK | MB_ICONINFORMATION | MB_TOPMOST);
    }
}

pub fn is_ok(r: windows::core::BOOL) -> bool {
    r.as_bool()
}
