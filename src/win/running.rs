//! Open windows of running apps, so Enter on an app that's already open brings its most recently
//! used window to the front instead of starting it again (decision 62). Shift+Enter still opens a
//! new one. Terminals always open a new one: an open terminal keeps the PATH it was started with
//! (decision 165).
//!
//! Fast path (decision 69): when the bar opens, a background thread takes a snapshot of every
//! window Alt+Tab would show (which app it belongs to); while you type, the exe behind each app
//! row that only has an AUMID is resolved. Enter then only compares strings.
//!
//! A window belongs to an app when any of these match the app's Start-menu entry:
//! - the window's own AppUserModelID (set by Chrome, Discord, Store app frames, …),
//! - the AppUserModelID of a packaged process (Windows Terminal, Store apps' CoreWindow),
//! - the process exe (the shortcut's target, resolved through shell:AppsFolder),
//! - File Explorer: an Explorer window (CabinetWClass).

use super::util::*;
use crossbeam_channel::{unbounded, Sender};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::core::{BOOL, HSTRING, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// System.AppUserModel.ID
const PKEY_APPID: PROPERTYKEY = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };
/// System.Link.TargetParsingPath (the exe a Start-menu shortcut points to)
const PKEY_LINK_TARGET: PROPERTYKEY = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25), pid: 2 };

/// A snapshot older than this is taken again on Enter (something may have opened meanwhile).
const FRESH: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub struct Win {
    pub hwnd: isize,
    /// lower-case full path of the process exe
    pub exe: String,
    /// lower-case AUMIDs that identify this window (window property, packaged process)
    pub ids: Vec<String>,
    pub class: String,
    pub iconic: bool,
}

enum Req {
    Snapshot,
    Resolve(String),
}

static OWN: AtomicIsize = AtomicIsize::new(0);
static SNAP: Mutex<Option<(Instant, Vec<Win>)>> = Mutex::new(None);
/// lower-case AppsFolder parsing name -> lower-case exe (None = nothing to resolve)
static EXES: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);
static TX: OnceLock<Sender<Req>> = OnceLock::new();

/// Start the background thread. `own` = Glare's window, never a candidate.
pub fn start(own: HWND) {
    OWN.store(own.0 as isize, Ordering::Relaxed);
    let (tx, rx) = unbounded::<Req>();
    if TX.set(tx).is_err() {
        return;
    }
    std::thread::Builder::new()
        .name("glare-windows".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            com_init_sta();
            super::qos::interactive();
            // what Windows gives now, so a variable deleted later is noticed (decision 164)
            super::environ::refresh();
            while let Ok(req) = rx.recv() {
                crate::catch::guarded("windows", || match req {
                    Req::Snapshot => {
                        let v = scan();
                        *SNAP.lock() = Some((Instant::now(), v));
                        // `env path` shows today's variables
                        super::environ::refresh();
                    }
                    Req::Resolve(p) => {
                        if !cached(&p) {
                            let e = resolve_exe(&p);
                            EXES.lock().get_or_insert_with(HashMap::new).insert(p, e);
                        }
                    }
                });
            }
        })
        .ok();
}

/// The bar opened: take a fresh snapshot in the background.
pub fn refresh() {
    if let Some(tx) = TX.get() {
        let _ = tx.send(Req::Snapshot);
    }
}

/// An app row without a known exe is on screen: resolve it before Enter.
pub fn prefetch(parsing: &str) {
    let p = parsing.to_lowercase();
    if cached(&p) {
        return;
    }
    if let Some(tx) = TX.get() {
        let _ = tx.send(Req::Resolve(p));
    }
}

fn cached(p: &str) -> bool {
    EXES.lock().as_ref().map(|m| m.contains_key(p)).unwrap_or(false)
}

/// The window to switch to for this app, if it has one open. Never one for a terminal.
pub fn find(parsing: &str, exe: Option<&str>) -> Option<HWND> {
    let p = parsing.to_lowercase();
    let exe = match exe {
        Some(e) => Some(e.to_lowercase()),
        None => {
            let known = EXES.lock().as_ref().and_then(|m| m.get(&p).cloned());
            match known {
                Some(e) => e,
                None => {
                    let e = resolve_exe(&p);
                    EXES.lock().get_or_insert_with(HashMap::new).insert(p.clone(), e.clone());
                    e
                }
            }
        }
    };
    if is_terminal(&p, exe.as_deref()) {
        return None;
    }
    let snap = {
        let g = SNAP.lock();
        g.as_ref().filter(|(t, _)| t.elapsed() < FRESH).map(|(_, v)| v.clone())
    };
    let wins = match snap {
        Some(v) => v,
        None => {
            let v = scan();
            *SNAP.lock() = Some((Instant::now(), v.clone()));
            v
        }
    };
    pick(&wins, &p, exe.as_deref()).map(|h| HWND(h as _)).filter(|h| unsafe { IsWindow(Some(*h)).as_bool() })
}

/// Matching, kept free of Win32 calls so it can be reasoned about (and tested) on its own:
/// the first match in Z-order that isn't minimised (= the most recently used), else a minimised one.
pub fn pick(wins: &[Win], parsing_lower: &str, exe_lower: Option<&str>) -> Option<isize> {
    let explorer = parsing_lower == "microsoft.windows.explorer";
    let matches = |w: &Win| {
        w.ids.iter().any(|id| id == parsing_lower) || exe_lower.map(|e| !e.is_empty() && w.exe == e).unwrap_or(false) || (explorer && w.class == "cabinetwclass")
    };
    wins.iter().filter(|w| matches(w) && !w.iconic).map(|w| w.hwnd).next().or_else(|| wins.iter().filter(|w| matches(w)).map(|w| w.hwnd).next())
}

/// PowerShell, Command Prompt, Windows Terminal, WSL distros, Git Bash and other terminals: by the
/// Start entry's path or AUMID, or by the exe its shortcut points to.
pub fn is_terminal(parsing_lower: &str, exe_lower: Option<&str>) -> bool {
    const EXES: [&str; 12] = [
        "powershell.exe", "pwsh.exe", "cmd.exe", "wt.exe", "windowsterminal.exe", "wsl.exe", "bash.exe", "git-bash.exe", "git-cmd.exe", "mintty.exe", "alacritty.exe",
        "wezterm-gui.exe",
    ];
    /// Store apps: the start of the AUMID
    const IDS: [&str; 8] = [
        "microsoft.windowsterminal", "microsoft.powershell_", "microsoft.powershellpreview_", "microsoftcorporationii.windowssubsystemforlinux_", "canonicalgrouplimited.ubuntu",
        "thedebianproject.debian", "kalilinux.", "gitforwindows.",
    ];
    let name = |p: &str| p.rsplit('\\').next().unwrap_or(p).to_string();
    EXES.contains(&name(parsing_lower).as_str()) || exe_lower.map(|e| EXES.contains(&name(e).as_str())).unwrap_or(false) || IDS.iter().any(|i| parsing_lower.starts_with(i))
}

/// Bring the window forward (restoring it if minimised). Never blocks on a hung app.
pub fn activate(h: HWND) -> bool {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        }
        if SetForegroundWindow(h).as_bool() {
            return true;
        }
        SwitchToThisWindow(h, true);
        GetForegroundWindow() == h
    }
}

// ---------------------------------------------------------------- snapshot

/// The self-test: what a scan sees on this machine.
pub fn scan_now() -> Vec<Win> {
    scan()
}

fn scan() -> Vec<Win> {
    let mut hwnds: Vec<HWND> = Vec::with_capacity(128);
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let v = unsafe { &mut *(lp.0 as *mut Vec<HWND>) };
        v.push(h);
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut hwnds as *mut _ as isize));
    }
    let own = OWN.load(Ordering::Relaxed);
    let mut procs: HashMap<u32, (String, Option<String>)> = HashMap::new();
    let mut out = Vec::new();
    for h in hwnds {
        if h.0 as isize == own || !alt_tab_window(h) {
            continue;
        }
        let class = class_of(h);
        if matches!(class.as_str(), "progman" | "workerw" | "shell_traywnd" | "shell_secondarytraywnd" | "windows.ui.core.corewindow") {
            continue;
        }
        let mut ids = Vec::new();
        if let Some(id) = window_aumid(h) {
            ids.push(id);
        }
        let pid = pid_of(h);
        let (exe, pkg) = procs.entry(pid).or_insert_with(|| process_info(pid)).clone();
        if let Some(id) = pkg {
            ids.push(id);
        }
        // Store apps: the frame belongs to ApplicationFrameHost, the app is its CoreWindow child
        if class == "applicationframewindow" {
            if let Some(cpid) = core_window_pid(h) {
                if let (_, Some(id)) = procs.entry(cpid).or_insert_with(|| process_info(cpid)).clone() {
                    ids.push(id);
                }
            }
        }
        out.push(Win { hwnd: h.0 as isize, exe, ids, class, iconic: unsafe { IsIconic(h).as_bool() } });
    }
    out
}

/// The windows Alt+Tab shows: visible, not cloaked (other desktop / suspended), not a tool
/// window, not owned (unless it asks to be on the taskbar), has a title.
fn alt_tab_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return false;
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let app_window = ex & WS_EX_APPWINDOW.0 != 0;
        if !app_window && (ex & WS_EX_TOOLWINDOW.0 != 0 || ex & WS_EX_NOACTIVATE.0 != 0) {
            return false;
        }
        if !app_window && GetWindow(h, GW_OWNER).map(|o| !o.is_invalid()).unwrap_or(false) {
            return false;
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4).is_ok() && cloaked != 0 {
            return false;
        }
        GetWindowTextLengthW(h) > 0
    }
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize]).to_lowercase()
}

fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
    }
    pid
}

/// Lower-case exe path of the process that owns a window ("" when it can't be read).
pub fn exe_of_window(h: HWND) -> String {
    let pid = pid_of(h);
    if pid == 0 {
        return String::new();
    }
    process_info(pid).0
}

/// (lower-case exe path, lower-case AUMID if the process is packaged)
fn process_info(pid: u32) -> (String, Option<String>) {
    unsafe {
        let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return (String::new(), None) };
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let exe = if QueryFullProcessImageNameW(hp, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok() {
            String::from_utf16_lossy(&buf[..n as usize]).to_lowercase()
        } else {
            String::new()
        };
        let mut idbuf = [0u16; 512];
        let mut len = idbuf.len() as u32;
        let pkg = if GetApplicationUserModelId(hp, &mut len, Some(PWSTR(idbuf.as_mut_ptr()))) == ERROR_SUCCESS {
            Some(from_wide_buf(&idbuf).to_lowercase()).filter(|s| !s.is_empty())
        } else {
            None
        };
        let _ = CloseHandle(hp);
        (exe, pkg)
    }
}

fn window_aumid(h: HWND) -> Option<String> {
    unsafe {
        let ps: IPropertyStore = SHGetPropertyStoreForWindow(h).ok()?;
        let v = ps.GetValue(&PKEY_APPID).ok()?;
        let p = PropVariantToStringAlloc(&v).ok()?;
        let s = from_wide(p);
        CoTaskMemFree(Some(p.0 as _));
        Some(s.to_lowercase()).filter(|s| !s.is_empty())
    }
}

fn core_window_pid(frame: HWND) -> Option<u32> {
    struct Ctx {
        frame_pid: u32,
        found: Option<u32>,
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let c = unsafe { &mut *(lp.0 as *mut Ctx) };
        if class_of(h) == "windows.ui.core.corewindow" {
            let p = pid_of(h);
            if p != c.frame_pid {
                c.found = Some(p);
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut c = Ctx { frame_pid: pid_of(frame), found: None };
    unsafe {
        let _ = EnumChildWindows(Some(frame), Some(each), LPARAM(&mut c as *mut _ as isize));
    }
    c.found
}

/// shell:AppsFolder\<parsing> → the exe its shortcut points to (Chrome, Steam, … whose Start
/// entry is an AUMID rather than a path).
fn resolve_exe(parsing_lower: &str) -> Option<String> {
    if parsing_lower.contains('!') {
        return None; // packaged app: matched by its AUMID
    }
    unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(format!("shell:AppsFolder\\{parsing_lower}")), None).ok()?;
        let p = item.GetString(&PKEY_LINK_TARGET).ok()?;
        let s = from_wide(p);
        CoTaskMemFree(Some(p.0 as _));
        let s = s.to_lowercase();
        (s.ends_with(".exe")).then_some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::is_terminal;

    #[test]
    fn terminals_always_open_new() {
        for p in [
            r"{1ac14e77-02e7-4e5d-b744-2eb1ae5198b7}\windowspowershell\v1.0\powershell.exe",
            r"{6d809377-6af0-444b-8957-a3773f02200e}\powershell\7\pwsh.exe",
            r"{1ac14e77-02e7-4e5d-b744-2eb1ae5198b7}\cmd.exe",
            "microsoft.windowsterminal_8wekyb3d8bbwe!app",
            "microsoft.windowsterminalpreview_8wekyb3d8bbwe!app",
            "microsoft.powershell_8wekyb3d8bbwe!app",
            "canonicalgrouplimited.ubuntu24.04lts_79rhkp1fndgsc!ubuntu",
            r"{6d809377-6af0-444b-8957-a3773f02200e}\git\git-bash.exe",
        ] {
            assert!(is_terminal(p, None), "{p}");
        }
        // a shortcut with an AUMID of its own: known by the exe behind it
        assert!(is_terminal("microsoft.autogenerated.{923dd477}", Some(r"c:\windows\system32\cmd.exe")));
    }

    #[test]
    fn other_apps_still_switch() {
        for (p, e) in [
            ("chrome", Some(r"c:\program files\google\chrome\application\chrome.exe")),
            ("microsoft.windows.explorer", None),
            ("microsoft.windowsnotepad_8wekyb3d8bbwe!app", None),
            ("microsoft.visualstudiocode", Some(r"c:\users\me\appdata\local\programs\microsoft vs code\code.exe")),
            (r"{1ac14e77-02e7-4e5d-b744-2eb1ae5198b7}\windowspowershell\v1.0\powershell_ise.exe", None),
        ] {
            assert!(!is_terminal(p, e), "{p}");
        }
    }
}
