//! Windows Terminal profiles and WSL distros (`terminal`, `ubuntu`, `wsl`), startup apps
//! (`startup` — turn them on/off like Task Manager does), environment variables (`env path`),
//! emoji (`emoji fire`, `:fire`).

use super::util::*;
use crate::search::engine::Provider;
use crate::search::result::*;
use parking_lot::RwLock;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use windows::core::HSTRING;
use windows::Win32::System::Registry::*;

// ---------------------------------------------------------------- Windows Terminal / WSL

/// JSON with // and /* */ comments (Windows Terminal allows them) -> plain JSON.
pub fn strip_json_comments(s: &str) -> String {
    let b: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let (mut i, mut in_str) = (0, false);
    while i < b.len() {
        let c = b[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_str = true;
            out.push(c);
            i += 1;
        } else if c == '/' && i + 1 < b.len() && b[i + 1] == '/' {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && i + 1 < b.len() && b[i + 1] == '*' {
            i += 2;
            while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else {
            out.push(c);
            i += 1;
        }
    }
    // trailing commas are allowed too
    out.replace(",\n}", "\n}").replace(",\n]", "\n]").replace(",}", "}").replace(",]", "]")
}

pub fn terminal_profiles() -> Vec<String> {
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let paths = [
        format!("{local}\\Packages\\Microsoft.WindowsTerminal_8wekyb3d8bbwe\\LocalState\\settings.json"),
        format!("{local}\\Packages\\Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe\\LocalState\\settings.json"),
        format!("{local}\\Microsoft\\Windows Terminal\\settings.json"),
    ];
    for p in paths {
        let Ok(s) = std::fs::read_to_string(&p) else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&strip_json_comments(&s)) else { continue };
        let list = v["profiles"]["list"].as_array().or_else(|| v["profiles"].as_array());
        if let Some(list) = list {
            return list.iter().filter(|p| !p["hidden"].as_bool().unwrap_or(false)).filter_map(|p| p["name"].as_str().map(str::to_string)).collect();
        }
    }
    Vec::new()
}

pub fn wsl_distros() -> Vec<String> {
    let mut v = Vec::new();
    unsafe {
        let mut hk = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(r"Software\Microsoft\Windows\CurrentVersion\Lxss"), None, KEY_READ, &mut hk).is_err() {
            return v;
        }
        let mut i = 0;
        loop {
            let mut name = [0u16; 128];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(hk, i, Some(windows::core::PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            i += 1;
            let sub = String::from_utf16_lossy(&name[..len as usize]);
            let mut buf = vec![0u16; 256];
            let mut size = (buf.len() * 2) as u32;
            if RegGetValueW(hk, &HSTRING::from(sub), &HSTRING::from("DistributionName"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut size)).is_ok() {
                v.push(from_wide_buf(&buf));
            }
        }
        let _ = RegCloseKey(hk);
    }
    v
}

fn wt_available() -> bool {
    static WT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WT.get_or_init(|| {
        std::env::var("LOCALAPPDATA")
            .map(|l| std::path::Path::new(&format!("{l}\\Microsoft\\WindowsApps\\wt.exe")).exists())
            .unwrap_or(false)
    })
}

// ---------------------------------------------------------------- startup apps

#[derive(Clone, Debug)]
pub struct StartupItem {
    pub name: String,
    pub command: String,
    /// "HKCU\Run", "HKLM\Run", "HKLM\Run32", "Folder" or "CommonFolder"
    pub place: &'static str,
    pub enabled: bool,
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

fn values_of(root: HKEY, path: &str) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    unsafe {
        let mut hk = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut hk).is_err() {
            return out;
        }
        let mut i = 0;
        loop {
            let mut name = [0u16; 512];
            let mut nlen = name.len() as u32;
            let mut data = vec![0u8; 4096];
            let mut dlen = data.len() as u32;
            if RegEnumValueW(hk, i, Some(windows::core::PWSTR(name.as_mut_ptr())), &mut nlen, None, None, Some(data.as_mut_ptr()), Some(&mut dlen)).is_err() {
                break;
            }
            i += 1;
            data.truncate(dlen as usize);
            out.push((String::from_utf16_lossy(&name[..nlen as usize]), data));
        }
        let _ = RegCloseKey(hk);
    }
    out
}

fn utf16_bytes(b: &[u8]) -> String {
    let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    from_wide_buf(&u)
}

/// Task Manager's on/off state: first byte even = on, odd = off.
fn approved(root: HKEY, kind: &str) -> std::collections::HashMap<String, bool> {
    values_of(root, &format!("{APPROVED}\\{kind}")).into_iter().map(|(n, d)| (n.to_lowercase(), d.first().map(|b| b % 2 == 0).unwrap_or(true))).collect()
}

pub fn startup_items() -> Vec<StartupItem> {
    let mut v = Vec::new();
    let cu = approved(HKEY_CURRENT_USER, "Run");
    let lm = approved(HKEY_LOCAL_MACHINE, "Run");
    let lm32 = approved(HKEY_LOCAL_MACHINE, "Run32");
    let folder_cu = approved(HKEY_CURRENT_USER, "StartupFolder");
    let folder_lm = approved(HKEY_LOCAL_MACHINE, "StartupFolder");
    for (n, d) in values_of(HKEY_CURRENT_USER, RUN) {
        v.push(StartupItem { enabled: *cu.get(&n.to_lowercase()).unwrap_or(&true), name: n, command: utf16_bytes(&d), place: "HKCU\\Run" });
    }
    for (n, d) in values_of(HKEY_LOCAL_MACHINE, RUN) {
        v.push(StartupItem { enabled: *lm.get(&n.to_lowercase()).unwrap_or(&true), name: n, command: utf16_bytes(&d), place: "HKLM\\Run" });
    }
    for (n, d) in values_of(HKEY_LOCAL_MACHINE, RUN32) {
        v.push(StartupItem { enabled: *lm32.get(&n.to_lowercase()).unwrap_or(&true), name: n, command: utf16_bytes(&d), place: "HKLM\\Run32" });
    }
    for (place, folder, map) in [("Folder", known_folder("{B97D20BB-F46A-4C97-BA10-5E3608430854}"), &folder_cu), ("CommonFolder", known_folder("{82A5EA35-D9CD-47C5-9629-E15D2F714E6E}"), &folder_lm)] {
        let Some(dir) = folder else { continue };
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let file = e.file_name().to_string_lossy().to_string();
                if file.eq_ignore_ascii_case("desktop.ini") {
                    continue;
                }
                let name = std::path::Path::new(&file).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or(file.clone());
                v.push(StartupItem { enabled: *map.get(&file.to_lowercase()).unwrap_or(&true), name, command: e.path().to_string_lossy().to_string(), place: if place == "Folder" { "Folder" } else { "CommonFolder" } });
            }
        }
    }
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    v
}

/// Turn a startup item on or off exactly like Task Manager (StartupApproved). Machine-wide items
/// need admin, so those go through reg.exe with UAC.
pub fn set_startup(arg: &str) -> Result<String, String> {
    // "<place>|<value name or file name>|on/off"
    let mut it = arg.splitn(3, '|');
    let (place, name, on) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next() == Some("on"));
    let (root, kind, machine) = match place {
        "HKCU\\Run" => (HKEY_CURRENT_USER, "Run", false),
        "HKLM\\Run" => (HKEY_LOCAL_MACHINE, "Run", true),
        "HKLM\\Run32" => (HKEY_LOCAL_MACHINE, "Run32", true),
        "Folder" => (HKEY_CURRENT_USER, "StartupFolder", false),
        _ => (HKEY_LOCAL_MACHINE, "StartupFolder", true),
    };
    let ft = {
        let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
        ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
    };
    let mut data = [0u8; 12];
    data[0] = if on { 2 } else { 3 };
    if !on {
        data[4..12].copy_from_slice(&ft.to_le_bytes());
    }
    if machine {
        let hex: String = data.iter().map(|b| format!("{b:02x}")).collect();
        let args = format!("add \"HKLM\\{APPROVED}\\{kind}\" /v \"{}\" /t REG_BINARY /d {hex} /f", name.replace('"', ""));
        return if shell_open("reg.exe", Some(&args), Some("runas")) { Ok(format!("{name} will {}start with Windows", if on { "" } else { "no longer " })) } else { Err("Cancelled".into()) };
    }
    unsafe {
        let mut hk = HKEY::default();
        if RegCreateKeyExW(root, &HSTRING::from(format!("{APPROVED}\\{kind}")), None, None, REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut hk, None).is_err() {
            return Err("Couldn't change it".into());
        }
        let r = RegSetValueExW(hk, &HSTRING::from(name), None, REG_BINARY, Some(&data));
        let _ = RegCloseKey(hk);
        if r.is_err() {
            return Err("Couldn't change it".into());
        }
    }
    Ok(format!("{name} will {}start with Windows", if on { "" } else { "no longer " }))
}

// ---------------------------------------------------------------- provider

pub struct TerminalProvider {
    cache: RwLock<Option<(Instant, Vec<String>, Vec<String>)>>,
    boot: RwLock<(Vec<String>, Vec<String>)>,
    loading: AtomicBool,
    snap: AtomicBool,
}

impl TerminalProvider {
    pub fn new() -> std::sync::Arc<TerminalProvider> {
        let p = Self::deferred();
        p.load_snapshot();
        p.refresh_async();
        p
    }

    /// Quiet Start: nothing read from disk until `load_snapshot` / the warm-up.
    pub fn deferred() -> std::sync::Arc<TerminalProvider> {
        std::sync::Arc::new(TerminalProvider { cache: RwLock::new(None), boot: RwLock::new((Vec::new(), Vec::new())), loading: AtomicBool::new(false), snap: AtomicBool::new(false) })
    }

    /// Load the Boot Snapshot once.
    pub fn load_snapshot(&self) {
        use std::sync::atomic::Ordering;
        if self.snap.swap(true, Ordering::SeqCst) || self.cache.read().is_some() {
            return;
        }
        let cached = super::index::load_cache::<(Vec<String>, Vec<String>)>("terminal-cache").unwrap_or_default();
        if self.cache.read().is_none() {
            *self.boot.write() = cached;
        }
    }

    /// Rescan now on the calling thread (the warm-up thread).
    pub fn refresh_blocking(&self) {
        if self.loading.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        self.refresh_body();
    }

    fn refresh_body(&self) {
        let (a, b) = (terminal_profiles(), wsl_distros());
        super::index::save_cache("terminal-cache", &(a.clone(), b.clone()));
        *self.boot.write() = (a.clone(), b.clone());
        *self.cache.write() = Some((Instant::now(), a, b));
        self.snap.store(true, std::sync::atomic::Ordering::SeqCst);
        self.loading.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn refresh_async(self: &std::sync::Arc<Self>) {
        if self.loading.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("glare-terminal".into()).spawn(move || {
            lower_thread_io_priority();
            me.refresh_body();
        });
        if spawned.is_err() {
            self.loading.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn lists(&self) -> (Vec<String>, Vec<String>) {
        if let Some((t, a, b)) = self.cache.read().as_ref() {
            if t.elapsed() < Duration::from_secs(300) {
                return (a.clone(), b.clone());
            }
        }
        let boot = self.boot.read().clone();
        if !boot.0.is_empty() || !boot.1.is_empty() {
            return boot;
        }
        let (a, b) = (terminal_profiles(), wsl_distros());
        super::index::save_cache("terminal-cache", &(a.clone(), b.clone()));
        *self.boot.write() = (a.clone(), b.clone());
        *self.cache.write() = Some((Instant::now(), a.clone(), b.clone()));
        (a, b)
    }
}

impl Provider for TerminalProvider {
    fn name(&self) -> &'static str {
        "terminal"
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None && q.prefix.is_none() && !q.is_empty()
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        let text = q.text.trim();
        let l = text.to_lowercase();

        // emoji
        if let Some(e) = crate::search::emoji::query(text) {
            for (i, (emoji, name)) in crate::search::emoji::search(e, 12).into_iter().enumerate() {
                out.push(
                    SearchResult::new(format!("emoji:{emoji}"), format!("{emoji}  {name}"), Category::Actions)
                        .sub("Enter pastes it · Ctrl+C copies")
                        .score(0.99 - i as f64 * 0.005)
                        .icon(Icon::None)
                        .action(Action::Paste(emoji.to_string()))
                        .copy(emoji)
                        .not_learnable(),
                );
            }
            if e.is_empty() {
                out.push(SearchResult::new("emoji:panel", "Windows emoji panel", Category::Actions).sub("Win + .").score(0.5).icon(Icon::Glyph('\u{E76E}')).action(Action::System("emoji_panel".into())));
            }
            return out;
        }

        // environment variables: "env", "env path", "%appdata%"
        let env_q = l.strip_prefix("env ").or_else(|| l.strip_prefix("echo ")).map(|s| s.trim().trim_matches('%').to_string()).or_else(|| {
            (l == "env" || l == "environment variables" || l == "environment").then(String::new)
        });
        if let Some(name) = env_q {
            if name == "path" {
                let path = std::env::var("PATH").unwrap_or_default();
                for (i, p) in path.split(';').filter(|p| !p.is_empty()).enumerate().take(60) {
                    out.push(SearchResult::new(format!("envp:{i}"), p.to_string(), Category::System).sub(format!("PATH entry {}", i + 1)).score(0.95 - i as f64 * 0.001).icon(Icon::Shell(p.to_string())).action(Action::Open(p.to_string())).copy(p).reveal(p).not_learnable());
                }
            } else {
                let mut vars: Vec<(String, String)> = std::env::vars().filter(|(k, _)| name.is_empty() || k.to_lowercase().contains(&name)).collect();
                vars.sort();
                for (i, (k, v)) in vars.into_iter().take(40).enumerate() {
                    out.push(SearchResult::new(format!("env:{k}"), format!("%{k}%"), Category::System).sub(v.clone()).score(0.95 - i as f64 * 0.002).icon(Icon::Glyph('\u{E943}')).action(Action::Copy(v.clone())).copy(v).not_learnable());
                }
            }
            out.push(
                SearchResult::new("env:edit", "Edit environment variables", Category::Settings)
                    .sub("System Properties")
                    .score(0.4)
                    .icon(Icon::Glyph('\u{E943}'))
                    .action(Action::Run { target: "rundll32.exe".into(), args: Some("sysdm.cpl,EditEnvironmentVariables".into()) }),
            );
            return out;
        }

        // startup apps
        if ["startup", "startup apps", "startup programs", "autostart", "start with windows", "автостарт"].contains(&l.as_str()) || l.starts_with("startup ") {
            let filter = l.strip_prefix("startup ").map(|s| Query::parse(s, Filter::None));
            for (i, s) in startup_items().into_iter().enumerate() {
                if let Some(f) = &filter {
                    if f.score(&s.name) < 0.5 {
                        continue;
                    }
                }
                let arg = format!("{}|{}|{}", s.place, if s.place.contains("Folder") { std::path::Path::new(&s.command).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default() } else { s.name.clone() }, if s.enabled { "off" } else { "on" });
                let (exe, _) = super::programs::split_command(&s.command);
                let icon = if std::path::Path::new(&exe).exists() { Icon::Shell(exe.clone()) } else { Icon::Glyph('\u{E7E8}') };
                out.push(
                    SearchResult::new(format!("startup:{}", s.name.to_lowercase()), format!("{} — {}", s.name, if s.enabled { "starts with Windows" } else { "off" }), Category::System)
                        .sub(format!("Enter turns it {}{} · {}", if s.enabled { "off" } else { "on" }, if s.place.starts_with("HKLM") || s.place == "CommonFolder" { " (asks for admin)" } else { "" }, short_home(&s.command)))
                        .score(0.95 - i as f64 * 0.002)
                        .icon(icon)
                        .action(Action::Do { op: "startup".into(), arg })
                        .reveal(exe)
                        .not_learnable(),
                );
            }
            out.push(SearchResult::new("startup:settings", "Startup apps in Settings", Category::Settings).score(0.3).icon(Icon::Glyph('\u{E7E8}')).action(Action::Run { target: "ms-settings:startupapps".into(), args: None }));
            return out;
        }

        // Windows Terminal profiles + WSL
        let explicit = l.starts_with("terminal") || l.starts_with("wt ") || l == "wt" || l.starts_with("wsl") || l.starts_with("linux");
        let term_q = l.strip_prefix("terminal ").or_else(|| l.strip_prefix("wt ")).or_else(|| l.strip_prefix("wsl ")).unwrap_or(&l);
        if q.text.chars().count() < 3 && !explicit {
            return out;
        }
        let (profiles, distros) = self.lists();
        let wt = wt_available();
        let tq = Query::parse(term_q, Filter::None);
        if wt {
            for p in &profiles {
                let s = if term_q.is_empty() || term_q == "terminal" { 0.6 } else { tq.score(p) };
                if s >= 0.75 || (explicit && s >= 0.5) {
                    out.push(
                        SearchResult::new(format!("wt:{}", p.to_lowercase()), format!("{p} in Terminal"), Category::Actions)
                            .sub("Windows Terminal profile · Ctrl+Shift+Enter as admin")
                            .score(if explicit { 0.95 * s } else { 0.6 * s })
                            .icon(Icon::Glyph('\u{E756}'))
                            .action(Action::Run { target: "wt.exe".into(), args: Some(format!("-p \"{}\"", p.replace('"', ""))) })
                            .not_learnable(),
                    );
                }
            }
        }
        for d in &distros {
            let s = if l.starts_with("wsl") && (term_q.is_empty() || term_q == "wsl") { 0.8 } else { tq.score(d) };
            let already = out.iter().any(|r| r.title.to_lowercase().starts_with(&d.to_lowercase()));
            if (s >= 0.75 || (explicit && s >= 0.5)) && !already {
                let (target, args) = if wt { ("wt.exe".to_string(), format!("wsl.exe -d {d}")) } else { ("wsl.exe".to_string(), format!("-d {d}")) };
                out.push(
                    SearchResult::new(format!("wsl:{}", d.to_lowercase()), format!("{d} (WSL)"), Category::Actions)
                        .sub("Open a Linux shell")
                        .score(if explicit { 0.95 * s } else { 0.62 * s })
                        .icon(Icon::Glyph('\u{E756}'))
                        .action(Action::Run { target, args: Some(args) })
                        .not_learnable(),
                );
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn json_comments() {
        let s = "{ // c\n \"a\": \"x//y\", /* b */ \"b\": [1,2,],\n}";
        let v: serde_json::Value = serde_json::from_str(&strip_json_comments(s)).unwrap();
        assert_eq!(v["a"], "x//y");
        assert_eq!(v["b"][1], 2);
    }
}
