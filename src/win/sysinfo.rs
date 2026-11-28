//! System info, offline and instant: `ip`, `battery`, `uptime`, `specs` / `about this pc`,
//! `wifi` (current network, known networks, connect). Public IP only when you press Enter on it.

use super::util::*;
use crate::search::engine::Provider;
use crate::search::result::*;
use std::sync::atomic::AtomicBool;
use windows::core::HSTRING;
use windows::Win32::System::Registry::*;

/// The address other PCs on your network see, found without sending anything (UDP "connect").
pub fn local_ip() -> (Option<String>, Option<String>) {
    let v4 = std::net::UdpSocket::bind("0.0.0.0:0").ok().and_then(|s| s.connect("8.8.8.8:53").ok().and_then(|_| s.local_addr().ok())).map(|a| a.ip().to_string());
    let v6 = std::net::UdpSocket::bind("[::]:0")
        .ok()
        .and_then(|s| s.connect("[2001:4860:4860::8888]:53").ok().and_then(|_| s.local_addr().ok()))
        .map(|a| a.ip().to_string())
        .filter(|ip| !ip.starts_with("fe80"));
    (v4, v6)
}

pub fn public_ip() -> Result<String, String> {
    let r = super::http::get("https://api.ipify.org", 6000).map_err(|e| format!("No internet connection ({e})"))?;
    let ip = String::from_utf8_lossy(&r.body).trim().to_string();
    if ip.is_empty() {
        return Err("Couldn't look it up".into());
    }
    set_clipboard_text(&ip);
    Ok(format!("Public IP {ip} — copied"))
}

pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    pub plugged: bool,
    pub secs_left: Option<u32>,
}

pub fn battery() -> Option<Battery> {
    use windows::Win32::System::Power::*;
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    if s.BatteryFlag == 128 || s.BatteryLifePercent == 255 {
        return None; // no battery (desktop)
    }
    Some(Battery {
        percent: s.BatteryLifePercent,
        charging: s.BatteryFlag & 8 != 0,
        plugged: s.ACLineStatus == 1,
        secs_left: (s.BatteryLifeTime != u32::MAX).then_some(s.BatteryLifeTime),
    })
}

fn hm(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, (secs % 86_400) / 3600, (secs % 3600) / 60);
    match (d, h) {
        (0, 0) => format!("{m} min"),
        (0, h) => format!("{h} h {m} min"),
        (d, h) => format!("{d} day{} {h} h", if d == 1 { "" } else { "s" }),
    }
}

fn reg_str(root: HKEY, path: &str, name: &str) -> Option<String> {
    let mut buf = vec![0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    unsafe {
        RegGetValueW(root, &HSTRING::from(path), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut size)).ok().ok()?;
    }
    Some(from_wide_buf(&buf).trim().to_string()).filter(|s| !s.is_empty())
}

pub fn windows_version() -> String {
    let p = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build: u32 = reg_str(HKEY_LOCAL_MACHINE, p, "CurrentBuild").and_then(|b| b.parse().ok()).unwrap_or(0);
    let mut name = reg_str(HKEY_LOCAL_MACHINE, p, "ProductName").unwrap_or_else(|| "Windows".into());
    if build >= 22000 {
        name = name.replace("Windows 10", "Windows 11");
    }
    let disp = reg_str(HKEY_LOCAL_MACHINE, p, "DisplayVersion").unwrap_or_default();
    format!("{name} {disp} (build {build})").replace("  ", " ")
}

pub fn cpu_name() -> String {
    reg_str(HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").unwrap_or_else(|| "CPU".into())
}

pub fn gpus() -> Vec<String> {
    use windows::Win32::Graphics::Dxgi::*;
    let mut v = Vec::new();
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return v };
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            i += 1;
            if let Ok(d) = a.GetDesc1() {
                if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                let name = from_wide_buf(&d.Description);
                let vram = d.DedicatedVideoMemory as f64 / 1_073_741_824.0;
                let s = if vram >= 0.5 { format!("{name} ({vram:.0} GB)") } else { name };
                if !v.contains(&s) {
                    v.push(s);
                }
            }
        }
    }
    v
}

pub fn ram_gb() -> f64 {
    use windows::Win32::System::SystemInformation::*;
    let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe {
        if GlobalMemoryStatusEx(&mut m).is_ok() {
            return m.ullTotalPhys as f64 / 1_073_741_824.0;
        }
    }
    0.0
}

fn ram_used_pct() -> u32 {
    use windows::Win32::System::SystemInformation::*;
    let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe {
        let _ = GlobalMemoryStatusEx(&mut m);
    }
    m.dwMemoryLoad
}

/// `netsh` in UTF-8 (so names in any language survive).
fn netsh(args: &str) -> String {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("cmd.exe")
        .args(["/d", "/c", &format!("chcp 65001>nul & netsh {args}")])
        .creation_flags(0x0800_0000)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default()
}

/// Value after " : " on lines under a heading — works whatever language Windows speaks.
fn values(text: &str) -> Vec<String> {
    text.lines().filter_map(|l| l.split_once(" : ").map(|(_, v)| v.trim().to_string())).filter(|v| !v.is_empty()).collect()
}

pub struct Wifi {
    pub ssid: Option<String>,
    pub signal: Option<String>,
    pub known: Vec<String>,
}

pub fn wifi() -> Wifi {
    let iface = netsh("wlan show interfaces");
    let mut ssid = None;
    let mut signal = None;
    for l in iface.lines() {
        let t = l.trim_start();
        let Some((k, v)) = t.split_once(" : ") else { continue };
        let (k, v) = (k.trim(), v.trim());
        // "SSID" is the same word in every language; "BSSID"/"AP BSSID" are not the name
        if k == "SSID" && ssid.is_none() && !v.is_empty() {
            ssid = Some(v.to_string());
        }
        if v.ends_with('%') && signal.is_none() {
            signal = Some(v.to_string());
        }
    }
    let profiles = netsh("wlan show profiles");
    // profile lines come after the "User profiles" heading; every " : " value there is a name
    let after = profiles.split("-------------").last().unwrap_or("");
    let mut known = values(after);
    known.retain(|k| !k.contains('<'));
    known.dedup();
    Wifi { ssid, signal, known }
}

pub fn wifi_connect(name: &str) -> Result<String, String> {
    let out = netsh(&format!("wlan connect name=\"{}\"", name.replace('"', "")));
    if out.to_lowercase().contains("success") || out.contains("успешно") || out.trim().is_empty() {
        Ok(format!("Connecting to {name}…"))
    } else {
        Err(out.trim().lines().last().unwrap_or("Couldn't connect").to_string())
    }
}

pub struct SysInfoProvider;

fn info(key: &str, title: String, sub: String, glyph: char, score: f64, copy: String) -> SearchResult {
    SearchResult::new(format!("info:{key}"), title, Category::System).sub(sub).score(score).icon(Icon::Glyph(glyph)).action(Action::Copy(copy.clone())).copy(copy).not_learnable()
}

impl Provider for SysInfoProvider {
    fn name(&self) -> &'static str {
        "sysinfo"
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None && q.prefix.is_none() && (2..=24).contains(&q.text.chars().count())
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        let l = q.text.trim().to_lowercase();
        let l = l.as_str();
        if ["ip", "my ip", "ip address", "local ip", "ipv4", "ipv6", "what's my ip", "whats my ip", "public ip", "ip адрес"].contains(&l) {
            let (v4, v6) = local_ip();
            if let Some(ip) = &v4 {
                out.push(info("ip4", ip.clone(), "Local IPv4 address (on your network) · Enter copies".into(), '\u{E968}', 0.99, ip.clone()));
            }
            if let Some(ip) = &v6 {
                out.push(info("ip6", ip.clone(), "IPv6 address · Enter copies".into(), '\u{E968}', 0.97, ip.clone()));
            }
            if v4.is_none() && v6.is_none() {
                out.push(info("ip0", "Not connected".into(), "No network".into(), '\u{E968}', 0.9, String::new()));
            }
            out.push(
                SearchResult::new("info:pubip", "Look up public IP", Category::System)
                    .sub("Asks api.ipify.org (only when you press Enter) and copies it")
                    .score(0.96)
                    .icon(Icon::Glyph('\u{E774}'))
                    .action(Action::Do { op: "public_ip".into(), arg: String::new() })
                    .not_learnable(),
            );
            return out;
        }
        if ["battery", "batt", "power left", "charge", "батерия"].contains(&l) {
            match battery() {
                Some(b) => {
                    let state = if b.charging { "charging" } else if b.plugged { "plugged in" } else { "on battery" };
                    let left = b.secs_left.filter(|_| !b.plugged).map(|s| format!(" · about {} left", hm(s as u64))).unwrap_or_default();
                    let glyph = if b.charging { '\u{EBB5}' } else { '\u{EBA7}' };
                    out.push(
                        info("battery", format!("Battery {}% — {state}", b.percent), format!("{}{left} · Enter opens battery settings", state), glyph, 0.99, format!("{}%", b.percent))
                            .action(Action::Run { target: "ms-settings:batterysaver".into(), args: None }),
                    );
                }
                None => out.push(info("battery", "No battery".into(), "This PC runs on mains power".into(), '\u{E83F}', 0.9, String::new())),
            }
            return out;
        }
        if ["uptime", "up time", "how long has my pc been on", "last restart", "last boot"].contains(&l) {
            let secs = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000;
            out.push(info("uptime", format!("Up {}", hm(secs)), "Since Windows last started (Fast Startup keeps counting through shutdowns)".into(), '\u{E823}', 0.99, hm(secs)));
            return out;
        }
        if ["specs", "system info", "about this pc", "pc info", "about pc", "my pc", "hardware", "cpu", "gpu", "ram", "memory", "windows version", "winver", "about", "спецификации"].contains(&l) {
            let cpu = cpu_name();
            let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0);
            let base = if l == "cpu" || l == "gpu" || l == "ram" || l == "memory" { 0.9 } else { 0.99 };
            out.push(info("win", windows_version(), "Windows".into(), '\u{E770}', base, windows_version()));
            out.push(info("cpu", cpu.clone(), format!("Processor · {threads} threads"), '\u{E950}', base - 0.005, cpu));
            out.push(info("ram", format!("{:.0} GB RAM", ram_gb()), format!("{}% in use", ram_used_pct()), '\u{E964}', base - 0.01, format!("{:.0} GB", ram_gb())));
            for (i, g) in gpus().into_iter().enumerate() {
                out.push(info(&format!("gpu{i}"), g.clone(), "Graphics".into(), '\u{E7F4}', base - 0.015 - i as f64 * 0.001, g));
            }
            out.push(SearchResult::new("info:about", "About this PC", Category::Settings).sub("Settings › System › About").score(0.3).icon(Icon::Glyph('\u{E946}')).action(Action::Run { target: "ms-settings:about".into(), args: None }));
            return out;
        }
        out
    }
}

const WIFI_WORDS: &[&str] = &["wifi", "wi-fi", "wifi networks", "wi-fi networks", "networks", "wlan", "connect wifi", "мрежи", "уайфай"];

/// `wifi`: asks netsh (a few hundred ms), so it runs with the slow providers.
pub struct WifiProvider;

impl Provider for WifiProvider {
    fn name(&self) -> &'static str {
        "wifi"
    }
    fn slow(&self) -> bool {
        true
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None && q.prefix.is_none() && WIFI_WORDS.contains(&q.text.trim().to_lowercase().as_str())
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        let l = q.text.trim().to_lowercase();
        let l = l.as_str();
        if WIFI_WORDS.contains(&l) {
            let w = wifi();
            match &w.ssid {
                Some(s) => out.push(info("wifi", format!("Connected to {s}"), format!("Wi-Fi{}", w.signal.as_ref().map(|x| format!(" · signal {x}")).unwrap_or_default()), '\u{E701}', 0.99, s.clone())),
                None => out.push(
                    info("wifi", "Wi-Fi not connected".into(), "Or Windows hides the name: networks need Location to be listed · Enter opens Wi-Fi settings".into(), '\u{EB5E}', 0.98, String::new())
                        .action(Action::Run { target: "ms-settings:network-wifi".into(), args: None }),
                ),
            }
            for (i, k) in w.known.iter().filter(|k| Some(*k) != w.ssid.as_ref()).take(8).enumerate() {
                out.push(
                    SearchResult::new(format!("wifi:{k}"), format!("Connect to {k}"), Category::Actions)
                        .sub("Saved Wi-Fi network")
                        .score(0.95 - i as f64 * 0.01)
                        .icon(Icon::Glyph('\u{E701}'))
                        .action(Action::Do { op: "wifi_connect".into(), arg: k.clone() })
                        .not_learnable(),
                );
            }
            out.push(SearchResult::new("wifi:settings", "Wi-Fi settings", Category::Settings).score(0.3).icon(Icon::Glyph('\u{E701}')).action(Action::Run { target: "ms-settings:network-wifi".into(), args: None }));
            return out;
        }
        out
    }
}
