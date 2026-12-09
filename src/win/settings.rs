//! "Every setting": the Settings app's own search index (each individual setting with its deep link),
//! every Control Panel task and applet (enumerated from the shell, so they open on the exact spot),
//! system tools (regedit, gpedit, services, ...) and jumping Registry Editor to a typed key.

use super::util::*;
use crate::search::engine::Provider;
use crate::search::matcher::normalize;
use crate::search::result::*;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use windows::core::HSTRING;
use windows::Win32::UI::Shell::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SettingEntry {
    pub title: String,
    pub keywords: String, // normalized, space separated
    pub kind: String,     // "Settings", "Control Panel", "System tool"
    pub target: String,   // ms-settings:... | shell parsing name | exe
    pub args: Option<String>,
    pub shell_item: bool,
    pub glyph: u32,
    #[serde(skip)]
    pub title_norm: String,
    #[serde(skip)]
    pub hay: String,
}

fn prepare_settings(mut list: Vec<SettingEntry>) -> Vec<SettingEntry> {
    for e in &mut list {
        e.title_norm = normalize(&e.title);
        e.hay = if e.keywords.is_empty() { e.title_norm.clone() } else { format!("{} {}", e.title_norm, e.keywords) };
    }
    list
}

pub struct SettingsProvider {
    entries: RwLock<Arc<Vec<SettingEntry>>>,
    loading: AtomicBool,
    snap: AtomicBool,
}

impl SettingsProvider {
    pub fn new() -> Arc<SettingsProvider> {
        let p = Self::deferred();
        p.load_snapshot();
        p.refresh_async();
        p
    }

    /// Quiet Start: the built-in list only (no disk) until `load_snapshot` / the warm-up.
    pub fn deferred() -> Arc<SettingsProvider> {
        Arc::new(SettingsProvider { entries: RwLock::new(Arc::new(prepare_settings(builtin()))), loading: AtomicBool::new(false), snap: AtomicBool::new(false) })
    }

    /// Load the Boot Snapshot once.
    pub fn load_snapshot(&self) {
        use std::sync::atomic::Ordering;
        if self.snap.swap(true, Ordering::SeqCst) {
            return;
        }
        let build = windows_build();
        if let Some(c) = super::index::load_cache::<IndexCache>("settings-all").filter(|c| c.build == build && !c.entries.is_empty()) {
            let list = prepare_settings(c.entries);
            if !self.loading.load(Ordering::SeqCst) {
                *self.entries.write() = Arc::new(list);
            }
        }
    }

    /// Rebuild now on the calling thread (the warm-up thread).
    pub fn refresh_blocking(&self) {
        if self.loading.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        self.refresh_body();
    }

    fn refresh_body(&self) {
        let mut all = builtin();
        all.extend(cached_or_scan_settings_index());
        all.extend(control_panel_items());
        // de-duplicate by title+target
        let mut seen = std::collections::HashSet::new();
        all.retain(|e| seen.insert(format!("{}|{}", e.title.to_lowercase(), e.target.to_lowercase())));
        super::index::save_cache("settings-all", &IndexCache { build: windows_build(), entries: all.clone() });
        let all = prepare_settings(all);
        *self.entries.write() = Arc::new(all);
        self.snap.store(true, std::sync::atomic::Ordering::SeqCst);
        self.loading.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn refresh_async(self: &Arc<Self>) {
        if self.loading.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("glare-settings".into()).spawn(move || {
            com_init_sta();
            lower_thread_io_priority();
            me.refresh_body();
        });
        if spawned.is_err() {
            self.loading.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }

    pub fn count(&self) -> usize {
        self.entries.read().len()
    }
}

impl Provider for SettingsProvider {
    fn name(&self) -> &'static str {
        "settings"
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None && matches!(q.prefix.as_deref(), None | Some("settings") | Some("reg")) && q.text.chars().count() >= 2
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        if let Some(r) = registry_jump(q) {
            out.push(r);
            if q.prefix.as_deref() == Some("reg") {
                return out;
            }
        }
        let entries = self.entries.read().clone();
        let words: Vec<&str> = q.norm.split(' ').filter(|w| !w.is_empty()).collect();
        let mut scored: Vec<(f64, &SettingEntry)> = Vec::new();
        for e in entries.iter() {
            let mut s = q.score_pre(&e.title, &e.title_norm);
            if s < 0.6 && !words.is_empty() {
                // every typed word must start some keyword/title word
                let hits = words.iter().filter(|w| e.hay.split(' ').any(|k| k.starts_with(**w))).count();
                if hits == words.len() {
                    s = s.max(0.5 + 0.05 * words.len().min(3) as f64);
                }
            }
            if s > 0.3 {
                scored.push((s, e));
            }
        }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (s, e) in scored.into_iter().take(if q.prefix.is_some() { 40 } else { 8 }) {
            let action = if e.shell_item {
                Action::ShellItem(e.target.clone())
            } else {
                Action::Run { target: e.target.clone(), args: e.args.clone() }
            };
            let icon = if e.shell_item { Icon::Shell(e.target.clone()) } else { Icon::Glyph(char::from_u32(e.glyph).unwrap_or('\u{E713}')) };
            out.push(
                SearchResult::new(format!("set:{}|{}", e.title.to_lowercase(), e.target.to_lowercase()), &e.title, Category::Settings)
                    .sub(&e.kind)
                    .score(s)
                    .icon(icon)
                    .action(action)
                    .completion(&e.title)
                    .preview(Preview::Text(format!("{}\n\n{}\n{}", e.title, e.kind, e.target))),
            );
        }
        out
    }
}

// ------------------------------------------------------------------ registry jump

fn registry_jump(q: &Query) -> Option<SearchResult> {
    let t = q.text.trim().trim_start_matches("Computer\\").trim_start_matches("Computer\\");
    let upper = t.to_uppercase();
    let (hive, rest) = match upper.split_once('\\') {
        Some((h, _)) => (h.to_string(), &t[h.len()..]),
        None => (upper.clone(), ""),
    };
    let full = match hive.as_str() {
        "HKLM" | "HKEY_LOCAL_MACHINE" => "HKEY_LOCAL_MACHINE",
        "HKCU" | "HKEY_CURRENT_USER" => "HKEY_CURRENT_USER",
        "HKCR" | "HKEY_CLASSES_ROOT" => "HKEY_CLASSES_ROOT",
        "HKU" | "HKEY_USERS" => "HKEY_USERS",
        "HKCC" | "HKEY_CURRENT_CONFIG" => "HKEY_CURRENT_CONFIG",
        _ => return None,
    };
    let key = format!("{full}{rest}");
    Some(
        SearchResult::new(format!("reg:{}", key.to_lowercase()), &key, Category::Settings)
            .sub("Open in Registry Editor")
            .score(1.0)
            .icon(Icon::Glyph('\u{E74C}'))
            .action(Action::RegJump(key.clone()))
            .copy(&key)
            .completion(&key),
    )
}

/// Point Registry Editor at `key` and open a new instance there.
pub fn open_regedit_at(key: &str) {
    use windows::Win32::System::Registry::*;
    let path = HSTRING::from(r"Software\Microsoft\Windows\CurrentVersion\Applets\Regedit");
    let value = wide(&format!("Computer\\{key}"));
    unsafe {
        let mut hk = HKEY::default();
        if RegCreateKeyExW(HKEY_CURRENT_USER, &path, None, None, REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut hk, None).is_ok() {
            let bytes = std::slice::from_raw_parts(value.as_ptr() as *const u8, value.len() * 2);
            let _ = RegSetValueExW(hk, &HSTRING::from("LastKey"), None, REG_SZ, Some(bytes));
            let _ = RegCloseKey(hk);
        }
    }
    // -m = allow a second instance, so it navigates even if regedit is already open
    shell_open("regedit.exe", Some("-m"), None);
}

// ------------------------------------------------------------------ Settings app index

fn index_cache_path() -> std::path::PathBuf {
    crate::config::data_dir().join("settings-index.json")
}

fn windows_build() -> String {
    use windows::Win32::System::Registry::*;
    let mut buf = [0u16; 64];
    let mut len = (buf.len() * 2) as u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            &HSTRING::from("CurrentBuild"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as _),
            Some(&mut len),
        );
    }
    from_wide_buf(&buf)
}

#[derive(Serialize, Deserialize)]
struct IndexCache {
    build: String,
    entries: Vec<SettingEntry>,
}

fn cached_or_scan_settings_index() -> Vec<SettingEntry> {
    let build = windows_build();
    if let Ok(s) = std::fs::read_to_string(index_cache_path()) {
        if let Ok(c) = serde_json::from_str::<IndexCache>(&s) {
            if c.build == build && !c.entries.is_empty() {
                return c.entries;
            }
        }
    }
    let entries = scan_settings_index();
    if !entries.is_empty() {
        let _ = std::fs::create_dir_all(crate::config::data_dir());
        let _ = std::fs::write(index_cache_path(), serde_json::to_string(&IndexCache { build, entries: entries.clone() }).unwrap_or_default());
    }
    entries
}

/// Parse %windir%\ImmersiveControlPanel\Settings\AllSystemSettings_*.xml — the file the Settings app
/// itself searches: one entry per individual setting with its deep link.
fn scan_settings_index() -> Vec<SettingEntry> {
    let dir = format!("{}\\ImmersiveControlPanel\\Settings", std::env::var("windir").unwrap_or_else(|_| "C:\\Windows".into()));
    let Ok(rd) = std::fs::read_dir(&dir) else { return vec![] };
    let mut out = Vec::new();
    for f in rd.flatten() {
        let name = f.file_name().to_string_lossy().to_string();
        if !name.starts_with("AllSystemSettings") || !name.ends_with(".xml") {
            continue;
        }
        let Ok(bytes) = std::fs::read(f.path()) else { continue };
        let xml = decode_xml(&bytes);
        for chunk in xml.split("<SearchableContent").skip(1) {
            let desc = tag(chunk, "Description").map(resolve_indirect).unwrap_or_default();
            let link = tag(chunk, "DeepLink").unwrap_or_default();
            if desc.is_empty() || link.is_empty() {
                continue;
            }
            let mut kw = String::new();
            for t in ["HighKeywords", "Keywords"] {
                if let Some(k) = tag(chunk, t) {
                    kw.push(' ');
                    kw.push_str(&resolve_indirect(k).replace(';', " "));
                }
            }
            let (target, args) = if link.starts_with("ms-settings:") || link.contains(':') && !link.contains('\\') {
                (link.to_string(), None)
            } else {
                // e.g. "%windir%\system32\control.exe /name Microsoft.Mouse"
                let expanded = expand_env(link);
                match expanded.find(".exe") {
                    Some(i) => (expanded[..i + 4].trim_matches('"').to_string(), Some(expanded[i + 4..].trim().to_string()).filter(|a| !a.is_empty())),
                    None => (expanded, None),
                }
            };
            out.push(SettingEntry {
                title: desc,
                keywords: normalize(kw.trim()),
                kind: "Settings".into(),
                target,
                args,
                shell_item: false,
                glyph: 0xE713,
                title_norm: String::new(),
                hay: String::new(),
            });
        }
    }
    out
}

fn decode_xml(b: &[u8]) -> String {
    if b.len() >= 2 && b[0] == 0xFF && b[1] == 0xFE {
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    } else {
        String::from_utf8_lossy(b).into_owned()
    }
}

fn tag<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let i = s.find(&open)? + open.len();
    let j = s[i..].find(&close)? + i;
    Some(s[i..j].trim())
}

/// "@shell32.dll,-1234" / "@{windows?ms-resource://...}" -> real localized text
fn resolve_indirect(s: &str) -> String {
    if !s.starts_with('@') {
        return s.to_string();
    }
    let mut buf = [0u16; 512];
    unsafe {
        if SHLoadIndirectString(&HSTRING::from(s), &mut buf, None).is_ok() {
            return from_wide_buf(&buf);
        }
    }
    String::new()
}

// ------------------------------------------------------------------ Control Panel tasks & items

fn control_panel_items() -> Vec<SettingEntry> {
    let mut out = Vec::new();
    // "All Tasks" (a.k.a. God Mode): ~200 tasks that each open on the exact page
    enum_shell_folder("shell:::{ED7BA470-8E54-465E-825C-99712043E01C}", "Control Panel", &mut out);
    // "All Control Panel Items"
    enum_shell_folder("shell:::{21EC2020-3AEA-1069-A2DD-08002B30309D}", "Control Panel", &mut out);
    out
}

fn enum_shell_folder(path: &str, kind: &str, out: &mut Vec<SettingEntry>) {
    unsafe {
        let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(path), None) else { return };
        let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return };
        loop {
            let mut items: [Option<IShellItem>; 32] = Default::default();
            let mut fetched = 0u32;
            if en.Next(&mut items, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            for it in items.iter().take(fetched as usize).flatten() {
                let name = it.GetDisplayName(SIGDN_NORMALDISPLAY).map(|p| {
                    let s = from_wide(p);
                    windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
                    s
                });
                let parsing = it.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).map(|p| {
                    let s = from_wide(p);
                    windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
                    s
                });
                if let (Ok(n), Ok(p)) = (name, parsing) {
                    if !n.is_empty() && !p.is_empty() {
                        out.push(SettingEntry { title: n, keywords: String::new(), kind: kind.into(), target: p, args: None, shell_item: true, glyph: 0xE713, title_norm: String::new(), hay: String::new() });
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ built-in list (always available)

fn builtin() -> Vec<SettingEntry> {
    const S: &[(&str, &str, &str, u32)] = &[
        ("Display", "ms-settings:display", "screen brightness resolution scale monitor hdr refresh rate дисплей яркост екран", 0xE7F4),
        ("Night light", "ms-settings:nightlight", "blue light warm eye", 0xE708),
        ("Graphics settings", "ms-settings:display-advancedgraphics", "gpu preference high performance per app hdr", 0xE7F4),
        ("Sound", "ms-settings:sound", "audio volume speakers microphone output input звук", 0xE767),
        ("Volume mixer", "ms-settings:apps-volume", "app volume per app sound mixer", 0xE767),
        ("Notifications", "ms-settings:notifications", "alerts do not disturb известия", 0xE7E7),
        ("Focus", "ms-settings:focus", "do not disturb focus assist", 0xE7E7),
        ("Power & battery", "ms-settings:powersleep", "power sleep battery saver energy screen timeout батерия", 0xE83F),
        ("Storage", "ms-settings:storagesense", "disk space storage sense cleanup drive", 0xEDA2),
        ("Multitasking", "ms-settings:multitasking", "snap windows alt tab virtual desktops", 0xE7C4),
        ("Clipboard settings", "ms-settings:clipboard", "clipboard history sync", 0xE77F),
        ("Remote Desktop", "ms-settings:remotedesktop", "rdp remote desktop", 0xE8AF),
        ("About this PC", "ms-settings:about", "about system info specs pc name rename computer windows version ram processor", 0xE946),
        ("Bluetooth & devices", "ms-settings:bluetooth", "bluetooth devices pair headphones earbuds блутут", 0xE702),
        ("Printers & scanners", "ms-settings:printers", "printer scanner print", 0xE749),
        ("Mouse", "ms-settings:mousetouchpad", "mouse pointer speed scroll", 0xE962),
        ("Touchpad", "ms-settings:devices-touchpad", "touchpad gestures trackpad", 0xEFA5),
        ("Phone Link", "ms-settings:mobile-devices", "phone link android mobile", 0xE8EA),
        ("Network & internet", "ms-settings:network-status", "network internet ethernet status мрежа интернет", 0xE774),
        ("Wi-Fi", "ms-settings:network-wifi", "wifi wireless wlan networks вайфай", 0xE701),
        ("VPN", "ms-settings:network-vpn", "vpn tunnel", 0xE705),
        ("Mobile hotspot", "ms-settings:network-mobilehotspot", "hotspot tethering share internet", 0xE704),
        ("Airplane mode", "ms-settings:network-airplanemode", "airplane flight mode", 0xE709),
        ("Proxy", "ms-settings:network-proxy", "proxy", 0xE774),
        ("Advanced network settings", "ms-settings:network-advancedsettings", "adapters reset network dns", 0xE774),
        ("Personalization", "ms-settings:personalization", "theme look персонализация", 0xE771),
        ("Background", "ms-settings:personalization-background", "wallpaper background desktop picture тапет", 0xE771),
        ("Colors", "ms-settings:colors", "accent color dark mode light mode transparency effects цветове", 0xE790),
        ("Themes", "ms-settings:themes", "themes icons desktop icons", 0xE771),
        ("Lock screen", "ms-settings:lockscreen", "lock screen picture", 0xE72E),
        ("Start menu settings", "ms-settings:personalization-start", "start menu recommended pins", 0xE8FC),
        ("Taskbar", "ms-settings:taskbar", "taskbar alignment widgets system tray icons", 0xE90E),
        ("Fonts", "ms-settings:fonts", "fonts typeface", 0xE8D2),
        ("Installed apps", "ms-settings:appsfeatures", "uninstall apps programs remove приложения деинсталиране", 0xE71D),
        ("Default apps", "ms-settings:defaultapps", "default browser file associations open with", 0xE71D),
        ("Startup apps", "ms-settings:startupapps", "startup boot autostart", 0xE7B5),
        ("Optional features", "ms-settings:optionalfeatures", "optional features wsl", 0xE71D),
        ("Accounts", "ms-settings:yourinfo", "account profile microsoft account picture", 0xE77B),
        ("Sign-in options", "ms-settings:signinoptions", "password pin windows hello fingerprint face парола", 0xE8D7),
        ("Windows backup", "ms-settings:backup", "backup onedrive sync", 0xE753),
        ("Date & time", "ms-settings:dateandtime", "date time clock timezone sync час дата", 0xE787),
        ("Language & region", "ms-settings:regionlanguage", "language region display language format език", 0xE775),
        ("Typing", "ms-settings:typing", "typing autocorrect spelling text suggestions", 0xE765),
        ("Keyboard layouts", "ms-settings:keyboard", "keyboard layout input switch bulgarian клавиатура", 0xE765),
        ("Gaming", "ms-settings:gaming-gamebar", "game bar xbox gaming", 0xE7FC),
        ("Game Mode", "ms-settings:gaming-gamemode", "game mode performance", 0xE7FC),
        ("Captures", "ms-settings:gaming-gamedvr", "captures recording screen recording clips", 0xE714),
        ("Accessibility", "ms-settings:easeofaccess", "accessibility ease of access", 0xE776),
        ("Text size", "ms-settings:easeofaccess-display", "text size bigger font", 0xE8D2),
        ("Privacy & security", "ms-settings:privacy", "privacy security permissions поверителност", 0xE72E),
        ("Location", "ms-settings:privacy-location", "location gps privacy местоположение", 0xE81D),
        ("Camera privacy", "ms-settings:privacy-webcam", "camera webcam permission", 0xE722),
        ("Microphone privacy", "ms-settings:privacy-microphone", "microphone mic permission", 0xE720),
        ("Windows Security", "windowsdefender:", "defender antivirus virus security firewall", 0xE83D),
        ("For developers", "ms-settings:developers", "developer mode sudo", 0xEC7A),
        ("Windows Update", "ms-settings:windowsupdate", "update updates patch актуализация", 0xE895),
        ("Recovery", "ms-settings:recovery", "reset this pc recovery advanced startup", 0xE777),
        ("Activation", "ms-settings:activation", "activation license product key", 0xE8D7),
        ("Troubleshoot", "ms-settings:troubleshoot", "troubleshoot fix problems", 0xE90F),
        ("Search permissions & indexing", "ms-settings:cortana-windowssearch", "search indexing indexer enhanced windows search", 0xE721),
    ];
    const TOOLS: &[(&str, &str, Option<&str>, &str, u32)] = &[
        ("Control Panel", "control.exe", None, "control panel контролен панел", 0xE713),
        ("Indexing Options", "control.exe", Some("/name Microsoft.IndexingOptions"), "indexing index locations rebuild", 0xE721),
        ("Credential Manager", "control.exe", Some("/name Microsoft.CredentialManager"), "credentials passwords saved", 0xE8D7),
        ("Environment Variables", "rundll32.exe", Some("sysdm.cpl,EditEnvironmentVariables"), "environment variables path env", 0xE713),
        ("Device Manager", "devmgmt.msc", None, "device manager drivers hardware", 0xE772),
        ("Disk Management", "diskmgmt.msc", None, "disk management partitions format drive", 0xEDA2),
        ("Task Manager", "taskmgr.exe", None, "task manager processes kill performance cpu memory", 0xE9D9),
        ("Services", "services.msc", None, "services", 0xE912),
        ("Event Viewer", "eventvwr.msc", None, "event viewer logs errors", 0xE7BA),
        ("Registry Editor", "regedit.exe", None, "registry regedit", 0xE74C),
        ("Local Group Policy Editor", "gpedit.msc", None, "group policy gpedit policies", 0xE713),
        ("System Configuration", "msconfig.exe", None, "msconfig boot", 0xE713),
        ("System Information", "msinfo32.exe", None, "system information msinfo", 0xE946),
        ("Resource Monitor", "resmon.exe", None, "resource monitor", 0xE9D9),
        ("Performance Monitor", "perfmon.msc", None, "performance monitor perfmon", 0xE9D9),
        ("Computer Management", "compmgmt.msc", None, "computer management", 0xE7F8),
        ("Task Scheduler", "taskschd.msc", None, "task scheduler scheduled tasks", 0xE823),
        ("Local Users and Groups", "lusrmgr.msc", None, "users groups", 0xE716),
        ("Certificates", "certmgr.msc", None, "certificates certmgr", 0xEB95),
        ("Network Connections", "ncpa.cpl", None, "network adapters connections ncpa", 0xE774),
        ("Sound Control Panel", "mmsys.cpl", None, "playback devices recording devices", 0xE767),
        ("Power Options", "powercfg.cpl", None, "power plan high performance", 0xE83F),
        ("Programs and Features", "appwiz.cpl", None, "uninstall programs appwiz", 0xE71D),
        ("System Properties", "sysdm.cpl", None, "system properties advanced performance virtual memory pagefile", 0xE7F8),
        ("Windows Firewall", "firewall.cpl", None, "firewall", 0xE83D),
        ("Internet Options", "inetcpl.cpl", None, "internet options", 0xE774),
        ("Disk Cleanup", "cleanmgr.exe", None, "disk cleanup temporary files", 0xE74D),
        ("Optimize Drives", "dfrgui.exe", None, "defragment optimize trim", 0xEDA2),
        ("Character Map", "charmap.exe", None, "characters symbols", 0xE8D2),
        ("Windows Features", "optionalfeatures.exe", None, "turn windows features on or off hyper-v wsl", 0xE71D),
    ];
    let mut v: Vec<SettingEntry> = S
        .iter()
        .map(|(t, u, k, g)| SettingEntry { title: t.to_string(), keywords: normalize(k), kind: "Settings".into(), target: u.to_string(), args: None, shell_item: false, glyph: *g, title_norm: String::new(), hay: String::new() })
        .collect();
    v.extend(TOOLS.iter().map(|(t, exe, a, k, g)| SettingEntry {
        title: t.to_string(),
        keywords: normalize(k),
        kind: "System tool".into(),
        target: exe.to_string(),
        args: a.map(str::to_string),
        shell_item: false,
        glyph: *g,
        title_norm: String::new(),
        hay: String::new(),
    }));
    v
}
