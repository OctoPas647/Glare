//! voidtools Everything: instant file-name search over the whole PC through Everything's own IPC
//! (WM_COPYDATA, the protocol of the Everything SDK — no DLL needed). Used only while Everything is
//! running; otherwise the Windows Search index answers alone. Contents still come from the index.

use super::files::file_result;
use super::util::*;
use crate::search::engine::Provider;
use crate::search::result::*;
use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const COPYDATA_QUERY2W: usize = 18;
const REQUEST_NAME: u32 = 0x1;
const REQUEST_PATH: u32 = 0x2;
const SORT_NAME_ASC: u32 = 1;
const ITEM_FOLDER: u32 = 0x1;
const ITEM_DRIVE: u32 = 0x2;
const REPLY_ID: u32 = 0x474C; // "GL"

#[repr(C, packed)]
struct Query2Header {
    reply_hwnd: u32,
    reply_copydata_message: u32,
    search_flags: u32,
    offset: u32,
    max_results: u32,
    request_flags: u32,
    sort_type: u32,
}

pub struct Hit {
    pub path: String,
    pub name: String,
    pub folder: bool,
}

struct Req {
    text: String,
    max: u32,
    reply: Sender<Vec<Hit>>,
}

fn everything_window() -> Option<HWND> {
    unsafe {
        if let Ok(h) = FindWindowW(w!("EVERYTHING_TASKBAR_NOTIFICATION"), PCWSTR::null()) {
            if !h.is_invalid() {
                return Some(h);
            }
        }
        // Everything 1.5 instances: EVERYTHING_TASKBAR_NOTIFICATION_(1.5a)
        let mut found = HWND::default();
        unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> windows::core::BOOL {
            let mut buf = [0u16; 96];
            let n = unsafe { GetClassNameW(h, &mut buf) };
            let cls = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
            if cls.starts_with("EVERYTHING_TASKBAR_NOTIFICATION") {
                unsafe { *(lp.0 as *mut HWND) = h };
                return windows::core::BOOL(0);
            }
            windows::core::BOOL(1)
        }
        let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut HWND as isize));
        (!found.is_invalid()).then_some(found)
    }
}

/// Is Everything running right now?
pub fn available() -> bool {
    everything_window().is_some()
}

thread_local! {
    static REPLY: std::cell::RefCell<Option<Vec<Hit>>> = const { std::cell::RefCell::new(None) };
}

fn read_u32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// A length-prefixed UTF-16 string at `at`; returns (string, bytes consumed).
fn read_str(b: &[u8], at: usize) -> Option<(String, usize)> {
    let len = read_u32(b, at)? as usize;
    if len > 32_768 {
        return None;
    }
    let start = at + 4;
    let bytes = b.get(start..start + len * 2)?;
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some((String::from_utf16_lossy(&units), 4 + (len + 1) * 2))
}

/// EVERYTHING_IPC_LIST2 -> hits. Everything is bounds-checked: a reply we don't understand gives
/// no results, never a crash.
fn parse_list(b: &[u8]) -> Vec<Hit> {
    let mut out = Vec::new();
    let (Some(numitems), Some(flags)) = (read_u32(b, 4), read_u32(b, 12)) else { return out };
    if flags & (REQUEST_NAME | REQUEST_PATH) != (REQUEST_NAME | REQUEST_PATH) {
        return out;
    }
    for i in 0..numitems.min(1000) as usize {
        let item = 20 + i * 8;
        let (Some(iflags), Some(off)) = (read_u32(b, item), read_u32(b, item + 4)) else { break };
        if iflags & ITEM_DRIVE != 0 {
            continue;
        }
        let Some((name, used)) = read_str(b, off as usize) else { break };
        let Some((path, _)) = read_str(b, off as usize + used) else { break };
        if name.is_empty() {
            continue;
        }
        let full = if path.is_empty() { name.clone() } else { format!("{}\\{}", path.trim_end_matches('\\'), name) };
        out.push(Hit { path: full, name, folder: iflags & ITEM_FOLDER != 0 });
    }
    out
}

unsafe extern "system" fn reply_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA && lp.0 != 0 {
        let cds = unsafe { &*(lp.0 as *const COPYDATASTRUCT) };
        if cds.dwData == REPLY_ID as usize && !cds.lpData.is_null() {
            let b = unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) };
            let hits = parse_list(b);
            REPLY.with(|r| *r.borrow_mut() = Some(hits));
            return LRESULT(1);
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// One background thread owns a message-only window that receives Everything's replies.
fn worker() -> &'static Sender<Req> {
    static TX: OnceLock<Sender<Req>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx): (Sender<Req>, Receiver<Req>) = unbounded();
        std::thread::Builder::new()
            .name("glare-everything".into())
            .spawn(move || unsafe {
                let hinst = GetModuleHandleW(None).unwrap_or_default();
                let wc = WNDCLASSW { lpfnWndProc: Some(reply_proc), hInstance: hinst.into(), lpszClassName: w!("GlareEverythingReply"), ..Default::default() };
                RegisterClassW(&wc);
                let Ok(me) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("GlareEverythingReply"), PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(hinst.into()), None) else {
                    return;
                };
                while let Ok(req) = rx.recv() {
                    let hits = query_once(me, &req.text, req.max).unwrap_or_default();
                    let _ = req.reply.send(hits);
                }
            })
            .ok();
        tx
    })
}

unsafe fn query_once(me: HWND, text: &str, max: u32) -> Option<Vec<Hit>> {
    let ev = everything_window()?;
    let head = Query2Header {
        reply_hwnd: me.0 as usize as u32,
        reply_copydata_message: REPLY_ID,
        search_flags: 0,
        offset: 0,
        max_results: max,
        request_flags: REQUEST_NAME | REQUEST_PATH,
        sort_type: SORT_NAME_ASC,
    };
    let mut buf: Vec<u8> = Vec::with_capacity(28 + text.len() * 2 + 2);
    let hb = unsafe { std::slice::from_raw_parts(&head as *const Query2Header as *const u8, std::mem::size_of::<Query2Header>()) };
    buf.extend_from_slice(hb);
    for u in text.encode_utf16().chain(std::iter::once(0)) {
        buf.extend_from_slice(&u.to_le_bytes());
    }
    let cds = COPYDATASTRUCT { dwData: COPYDATA_QUERY2W, cbData: buf.len() as u32, lpData: buf.as_mut_ptr() as _ };
    REPLY.with(|r| *r.borrow_mut() = None);
    let mut res = 0usize;
    let sent = unsafe { SendMessageTimeoutW(ev, WM_COPYDATA, WPARAM(me.0 as usize), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG, 400, Some(&mut res)) };
    if sent.0 == 0 || res == 0 {
        return None;
    }
    // the reply arrives as a sent WM_COPYDATA (often already during the call above, which keeps
    // handling incoming sent messages); otherwise pump until it's here
    let t = Instant::now();
    let mut msg = MSG::default();
    while t.elapsed() < Duration::from_millis(600) {
        while unsafe { PeekMessageW(&mut msg, Some(me), 0, 0, PM_REMOVE) }.as_bool() {
            let _ = unsafe { TranslateMessage(&msg) };
            unsafe { DispatchMessageW(&msg) };
        }
        if let Some(h) = REPLY.with(|r| r.borrow_mut().take()) {
            return Some(h);
        }
        let _ = unsafe { MsgWaitForMultipleObjects(None, false, 15, QS_SENDMESSAGE | QS_POSTMESSAGE) };
    }
    None
}

/// Search Everything (blocks up to ~0.6 s). Empty when Everything isn't running.
pub fn search(text: &str, max: u32) -> Vec<Hit> {
    if !available() {
        return Vec::new();
    }
    let (tx, rx) = bounded(1);
    if worker().send(Req { text: text.to_string(), max, reply: tx }).is_err() {
        return Vec::new();
    }
    rx.recv_timeout(Duration::from_millis(900)).unwrap_or_default()
}

pub struct EverythingProvider {
    excluded: Vec<String>,
    max: usize,
}

impl EverythingProvider {
    pub fn new(excluded: Vec<String>, max: usize) -> Arc<EverythingProvider> {
        Arc::new(EverythingProvider { excluded: excluded.into_iter().map(|s| s.to_lowercase()).collect(), max })
    }
}

impl Provider for EverythingProvider {
    fn name(&self) -> &'static str {
        "everything"
    }
    fn slow(&self) -> bool {
        true // debounced with the index; runs in parallel with it
    }
    fn accepts(&self, q: &Query) -> bool {
        q.text.chars().count() >= 2
            && !q.text.contains('\\')
            && matches!(q.filter, Filter::None | Filter::Files)
            && matches!(q.prefix.as_deref(), None | Some("files") | Some("folders") | Some("docs") | Some("pics") | Some("images") | Some("music") | Some("videos"))
            && available()
    }
    fn search(&self, q: &Query, cancel: &AtomicBool) -> Vec<SearchResult> {
        let focused = q.prefix.is_some() || q.filter == Filter::Files;
        let mut text = q.text.clone();
        match q.prefix.as_deref() {
            Some("folders") => text = format!("folder: {text}"),
            Some("docs") => text = format!("ext:pdf;doc;docx;xls;xlsx;ppt;pptx;txt;md;odt;rtf {text}"),
            Some("pics") | Some("images") => text = format!("ext:jpg;jpeg;png;gif;webp;heic;bmp;tif;tiff;raw {text}"),
            Some("music") => text = format!("ext:mp3;flac;wav;m4a;aac;ogg;opus {text}"),
            Some("videos") => text = format!("ext:mp4;mkv;mov;avi;webm;m4v {text}"),
            _ => {}
        }
        let hits = search(&text, if focused { 300 } else { 120 });
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Vec::new();
        }
        let mut out: Vec<SearchResult> = Vec::new();
        for h in hits {
            let pl = h.path.to_lowercase();
            if self.excluded.iter().any(|x| pl.contains(x.as_str())) {
                continue;
            }
            let s = q.score(&h.name);
            if s < 0.3 {
                continue;
            }
            // shallower paths are usually what you mean
            let depth = h.path.matches('\\').count() as f64;
            let score = (s * 0.9 - depth * 0.004).max(0.05);
            out.push(file_result(&h.path, &h.name, h.folder, score, "Everything"));
        }
        out.sort_by(|a, b| b.score.total_cmp(&a.score));
        out.truncate(if focused { 60 } else { self.max });
        out
    }
}

/// Everything's own window on a search (Enter on "Search with Everything").
pub fn open_search(text: &str) {
    if let Some(exe) = super::tools::find(super::tools::Tool::Everything) {
        let _ = shell_open(&exe, Some(&format!("-search \"{}\"", text.replace('"', ""))), None);
    } else {
        let _ = shell_open("https://www.voidtools.com/", None, None);
    }
}
