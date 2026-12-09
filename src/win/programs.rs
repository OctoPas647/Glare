//! Installed programs (the same list as Settings › Apps): Win32 from the registry's Uninstall keys,
//! Store apps from the app list. `uninstall spotify` runs the program's own uninstaller; a second
//! row opens Geek Uninstaller to sweep leftovers.

use super::apps::AppsProvider;
use super::index::{load_cache, save_cache};
use super::util::*;
use crate::search::engine::Provider;
use crate::search::matcher::normalize;
use crate::search::result::*;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::HSTRING;
use windows::Win32::System::Registry::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Program {
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub size_kb: u32,
    pub icon: Option<String>,
    /// "w32|<command line>" or "store|<package family name>"
    pub how: String,
    #[serde(skip)]
    pub name_norm: String,
    #[serde(skip)]
    pub pub_norm: String,
}

fn prepare_programs(mut list: Vec<Program>) -> Vec<Program> {
    for p in &mut list {
        p.name_norm = normalize(&p.name);
        p.pub_norm = normalize(&p.publisher);
    }
    list
}

fn reg_string(key: HKEY, name: &str) -> Option<String> {
    let mut size = 0u32;
    let n = HSTRING::from(name);
    unsafe {
        if RegGetValueW(key, None, &n, RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, None, Some(&mut size)).is_err() || size < 2 {
            return None;
        }
        let mut buf = vec![0u16; size as usize / 2 + 1];
        let mut sz = (buf.len() * 2) as u32;
        RegGetValueW(key, None, &n, RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut sz)).ok().ok()?;
        let s = from_wide_buf(&buf);
        (!s.trim().is_empty()).then(|| s.trim().to_string())
    }
}

fn reg_dword(key: HKEY, name: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut size = 4u32;
    unsafe { RegGetValueW(key, None, &HSTRING::from(name), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut size)).ok().ok().map(|_| v) }
}

fn read_uninstall(root: HKEY, path: &str, out: &mut Vec<Program>) {
    unsafe {
        let mut hk = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut hk).is_err() {
            return;
        }
        let mut i = 0u32;
        loop {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(hk, i, Some(windows::core::PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            i += 1;
            let sub = String::from_utf16_lossy(&name[..len as usize]);
            let mut sk = HKEY::default();
            if RegOpenKeyExW(hk, &HSTRING::from(sub.as_str()), None, KEY_READ, &mut sk).is_err() {
                continue;
            }
            let display = reg_string(sk, "DisplayName");
            let hidden = reg_dword(sk, "SystemComponent") == Some(1) || reg_string(sk, "ParentKeyName").is_some() || matches!(reg_string(sk, "ReleaseType").as_deref(), Some("Update") | Some("Hotfix") | Some("Security Update"));
            let cmd = reg_string(sk, "UninstallString");
            if let (Some(name), Some(mut cmd), false) = (display, cmd, hidden) {
                // MsiExec /I opens "modify"; /X removes
                if cmd.to_lowercase().starts_with("msiexec") {
                    cmd = cmd.replacen("/I{", "/X{", 1).replacen("/i{", "/X{", 1);
                }
                let icon = reg_string(sk, "DisplayIcon").map(|s| s.split(',').next().unwrap_or("").trim_matches('"').to_string()).filter(|s| s.to_lowercase().ends_with(".exe") || s.to_lowercase().ends_with(".ico"));
                out.push(Program {
                    name,
                    publisher: reg_string(sk, "Publisher").unwrap_or_default(),
                    version: reg_string(sk, "DisplayVersion").unwrap_or_default(),
                    size_kb: reg_dword(sk, "EstimatedSize").unwrap_or(0),
                    icon,
                    how: format!("w32|{cmd}"),
                    name_norm: String::new(),
                    pub_norm: String::new(),
                });
            }
            let _ = RegCloseKey(sk);
        }
        let _ = RegCloseKey(hk);
    }
}

pub fn installed(apps: &AppsProvider) -> Vec<Program> {
    let mut v = Vec::new();
    let p = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    read_uninstall(HKEY_LOCAL_MACHINE, p, &mut v);
    read_uninstall(HKEY_LOCAL_MACHINE, r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall", &mut v);
    read_uninstall(HKEY_CURRENT_USER, p, &mut v);
    // Store apps: AUMID = <package family name>!<app id>
    for a in apps.apps().iter() {
        if let Some((pfn, _)) = a.parsing.split_once('!') {
            if pfn.contains('_') && !pfn.starts_with("Microsoft.Windows.") && !v.iter().any(|p: &Program| p.name.eq_ignore_ascii_case(&a.name)) {
                v.push(Program { name: a.name.clone(), publisher: "Microsoft Store".into(), version: String::new(), size_kb: 0, icon: None, how: format!("store|{pfn}"), name_norm: String::new(), pub_norm: String::new() });
            }
        }
    }
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    v.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    v
}

pub struct ProgramsProvider {
    apps: Arc<AppsProvider>,
    cache: RwLock<Option<(Instant, Arc<Vec<Program>>)>>,
    boot: RwLock<Arc<Vec<Program>>>,
    loading: AtomicBool,
    snap: AtomicBool,
}

impl ProgramsProvider {
    pub fn new(apps: Arc<AppsProvider>) -> Arc<ProgramsProvider> {
        let p = Self::deferred(apps);
        p.load_snapshot();
        p.refresh_async();
        p
    }

    /// Quiet Start: nothing read from disk until `load_snapshot` / the warm-up.
    pub fn deferred(apps: Arc<AppsProvider>) -> Arc<ProgramsProvider> {
        Arc::new(ProgramsProvider { apps, cache: RwLock::new(None), boot: RwLock::new(Arc::new(Vec::new())), loading: AtomicBool::new(false), snap: AtomicBool::new(false) })
    }

    /// Load the Boot Snapshot once.
    pub fn load_snapshot(&self) {
        if self.snap.swap(true, Ordering::SeqCst) || self.cache.read().is_some() {
            return;
        }
        let cached = load_cache::<Vec<Program>>("programs-cache").map(prepare_programs).unwrap_or_default();
        if self.cache.read().is_none() {
            *self.boot.write() = Arc::new(cached);
        }
    }

    /// Rescan now on the calling thread (the warm-up thread).
    pub fn refresh_blocking(&self) {
        if self.loading.swap(true, Ordering::SeqCst) {
            return;
        }
        self.refresh_body();
    }

    fn refresh_body(&self) {
        let raw = installed(&self.apps);
        save_cache("programs-cache", &raw);
        let l = Arc::new(prepare_programs(raw));
        *self.boot.write() = l.clone();
        *self.cache.write() = Some((Instant::now(), l));
        self.snap.store(true, Ordering::SeqCst);
        self.loading.store(false, Ordering::SeqCst);
    }

    pub fn refresh_async(self: &Arc<Self>) {
        if self.loading.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("glare-programs".into()).spawn(move || {
            lower_thread_io_priority();
            me.refresh_body();
        });
        if spawned.is_err() {
            self.loading.store(false, Ordering::SeqCst);
        }
    }

    fn list(&self) -> Arc<Vec<Program>> {
        if let Some((t, l)) = self.cache.read().as_ref() {
            if t.elapsed() < Duration::from_secs(120) {
                return l.clone();
            }
        }
        let boot = self.boot.read().clone();
        if !boot.is_empty() {
            return boot;
        }
        let raw = installed(&self.apps);
        save_cache("programs-cache", &raw);
        let l = Arc::new(prepare_programs(raw));
        *self.boot.write() = l.clone();
        *self.cache.write() = Some((Instant::now(), l.clone()));
        l
    }
}

fn target_of(text: &str) -> Option<&str> {
    let t = text.trim();
    for p in ["uninstall ", "remove ", "delete app ", "деинсталирай ", "премахни "] {
        if t.len() >= p.len() && t[..p.len()].eq_ignore_ascii_case(p) {
            return Some(t[p.len()..].trim());
        }
    }
    if ["uninstall", "programs", "installed programs", "installed apps", "apps & features", "деинсталирай"].iter().any(|w| t.eq_ignore_ascii_case(w)) {
        return Some("");
    }
    None
}

pub fn size_text(kb: u32) -> String {
    match kb {
        0 => String::new(),
        k if k < 1024 => format!("{k} KB"),
        k if k < 1024 * 1024 => format!("{:.0} MB", k as f64 / 1024.0),
        k => format!("{:.1} GB", k as f64 / 1_048_576.0),
    }
}

impl Provider for ProgramsProvider {
    fn name(&self) -> &'static str {
        "programs"
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None && q.prefix.is_none() && target_of(&q.text).is_some()
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let Some(target) = target_of(&q.text) else { return Vec::new() };
        let list = self.list();
        let sub_q = Query::parse(target, Filter::None);
        let mut hits: Vec<(f64, &Program)> = list
            .iter()
            .filter_map(|p| {
                if target.is_empty() {
                    return Some((0.5, p));
                }
                let s = sub_q.score_pre(&p.name, &p.name_norm).max(sub_q.score_pre(&p.publisher, &p.pub_norm) * 0.6);
                (s >= 0.5).then_some((s, p))
            })
            .collect();
        hits.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out = Vec::new();
        let geek = super::tools::find(super::tools::Tool::Geek).is_some();
        for (i, (s, p)) in hits.iter().take(if target.is_empty() { 60 } else { 6 }).enumerate() {
            let store = p.how.starts_with("store|");
            let mut sub = vec![];
            if !p.publisher.is_empty() {
                sub.push(p.publisher.clone());
            }
            if !p.version.is_empty() {
                sub.push(p.version.clone());
            }
            let size = size_text(p.size_kb);
            if !size.is_empty() {
                sub.push(size);
            }
            sub.push("Enter twice".into());
            let icon = p.icon.clone().filter(|i| std::path::Path::new(i).exists()).map(Icon::Shell).unwrap_or(Icon::Glyph('\u{E74D}'));
            out.push(
                SearchResult::new(format!("uninst:{}", p.name.to_lowercase()), format!("Uninstall {}", p.name), Category::Actions)
                    .sub(sub.join(" · "))
                    .score(if target.is_empty() { 0.5 - i as f64 * 0.001 } else { 0.97 + 0.02 * s - i as f64 * 0.001 })
                    .icon(icon)
                    .action(Action::Do { op: "uninstall".into(), arg: p.how.clone() })
                    .confirm()
                    .not_learnable()
                    .with("Clean up leftovers with Geek Uninstaller", Action::Do { op: "geek".into(), arg: if store { "store".into() } else { String::new() } }),
            );
        }
        if !target.is_empty() && !out.is_empty() {
            out.push(
                SearchResult::new("geek:open", if geek { "Open Geek Uninstaller (removes leftovers too)" } else { "Get Geek Uninstaller (removes leftovers too)" }, Category::Actions)
                    .sub(if geek { "Pick the program there and choose Uninstall" } else { "geekuninstaller.com" })
                    .score(0.4)
                    .icon(Icon::Glyph('\u{E74D}'))
                    .action(Action::Do { op: "geek".into(), arg: String::new() })
                    .not_learnable(),
            );
        }
        out.push(
            SearchResult::new("uninst:settings", "Installed apps in Settings", Category::Settings)
                .sub("Settings › Apps")
                .score(0.3)
                .icon(Icon::Glyph('\u{E71D}'))
                .action(Action::Run { target: "ms-settings:appsfeatures".into(), args: None })
                .not_learnable(),
        );
        out
    }
}

/// Split a registry UninstallString into (exe, args).
pub fn split_command(cmd: &str) -> (String, String) {
    let c = cmd.trim();
    if let Some(rest) = c.strip_prefix('"') {
        if let Some(i) = rest.find('"') {
            return (rest[..i].to_string(), rest[i + 1..].trim().to_string());
        }
    }
    let lower = c.to_lowercase();
    if let Some(i) = lower.find(".exe") {
        let end = i + 4;
        return (c[..end].to_string(), c[end..].trim().to_string());
    }
    match c.split_once(' ') {
        Some((a, b)) => (a.to_string(), b.trim().to_string()),
        None => (c.to_string(), String::new()),
    }
}

pub fn uninstall(how: &str) -> Result<String, String> {
    if let Some(pfn) = how.strip_prefix("store|") {
        let script = format!("Get-AppxPackage | Where-Object {{ $_.PackageFamilyName -eq '{}' }} | Remove-AppxPackage", pfn.replace('\'', "''"));
        use std::os::windows::process::CommandExt;
        let st = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .creation_flags(0x0800_0000)
            .status()
            .map_err(|e| e.to_string())?;
        return if st.success() { Ok("Removed. Geek Uninstaller (Ctrl+K) can sweep what's left.".into()) } else { Err("Windows refused to remove it (it may be part of Windows)".into()) };
    }
    let cmd = how.strip_prefix("w32|").unwrap_or(how);
    let (exe, args) = split_command(cmd);
    // ShellExecute shows UAC when the uninstaller needs it
    if shell_open(&exe, if args.is_empty() { None } else { Some(&args) }, None) {
        Ok(String::new())
    } else {
        Err(format!("Couldn't start the uninstaller ({exe})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands() {
        assert_eq!(split_command("\"C:\\Program Files\\X\\unins000.exe\" /SILENT"), ("C:\\Program Files\\X\\unins000.exe".into(), "/SILENT".into()));
        assert_eq!(split_command("MsiExec.exe /X{1234}"), ("MsiExec.exe".into(), "/X{1234}".into()));
        assert_eq!(split_command("C:\\Program Files\\App\\uninstall.exe --force"), ("C:\\Program Files\\App\\uninstall.exe".into(), "--force".into()));
        assert_eq!(target_of("uninstall spotify"), Some("spotify"));
        assert_eq!(target_of("Uninstall"), Some(""));
        assert_eq!(target_of("spotify"), None);
    }
}
