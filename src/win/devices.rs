//! Devices: switch the audio output (`audio`, `switch to headphones`, `speakers`), set the volume
//! (`volume 30`), screen brightness (`brightness 60`, `brightness up`) for the laptop panel and
//! external monitors (DDC/CI), power plans (`power plan`, `high performance`), Bluetooth devices.

#![allow(non_snake_case)] // IPolicyConfig keeps the COM method names

use super::util::*;
use crate::search::engine::Provider;
use crate::search::result::*;
use std::sync::atomic::AtomicBool;
use windows::core::{GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

// ---------------------------------------------------------------- audio

/// Windows' own (undocumented, stable since Vista) interface for the default audio device —
/// what the Sound settings page uses.
#[windows_core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows_core::IUnknown {
    fn GetMixFormat(&self, id: PCWSTR, f: *mut *mut core::ffi::c_void) -> HRESULT;
    fn GetDeviceFormat(&self, id: PCWSTR, def: i32, f: *mut *mut core::ffi::c_void) -> HRESULT;
    fn ResetDeviceFormat(&self, id: PCWSTR) -> HRESULT;
    fn SetDeviceFormat(&self, id: PCWSTR, ep: *mut core::ffi::c_void, mix: *mut core::ffi::c_void) -> HRESULT;
    fn GetProcessingPeriod(&self, id: PCWSTR, def: i32, a: *mut i64, b: *mut i64) -> HRESULT;
    fn SetProcessingPeriod(&self, id: PCWSTR, a: *mut i64) -> HRESULT;
    fn GetShareMode(&self, id: PCWSTR, m: *mut core::ffi::c_void) -> HRESULT;
    fn SetShareMode(&self, id: PCWSTR, m: *mut core::ffi::c_void) -> HRESULT;
    fn GetPropertyValue(&self, id: PCWSTR, key: *const core::ffi::c_void, v: *mut core::ffi::c_void) -> HRESULT;
    fn SetPropertyValue(&self, id: PCWSTR, key: *const core::ffi::c_void, v: *const core::ffi::c_void) -> HRESULT;
    fn SetDefaultEndpoint(&self, id: PCWSTR, role: i32) -> HRESULT;
    fn SetEndpointVisibility(&self, id: PCWSTR, visible: i32) -> HRESULT;
}

const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const PKEY_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };

#[derive(Clone, Debug)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub default: bool,
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

pub fn outputs() -> Vec<AudioDevice> {
    let mut out = Vec::new();
    let Ok(en) = enumerator() else { return out };
    unsafe {
        let def = en.GetDefaultAudioEndpoint(eRender, eConsole).and_then(|d| d.GetId()).map(|p| {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            s
        });
        let Ok(col) = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return out };
        let n = col.GetCount().unwrap_or(0);
        for i in 0..n {
            let Ok(d) = col.Item(i) else { continue };
            let Ok(pid) = d.GetId() else { continue };
            let id = pid.to_string().unwrap_or_default();
            CoTaskMemFree(Some(pid.0 as _));
            let name = d
                .OpenPropertyStore(STGM_READ)
                .and_then(|ps: IPropertyStore| ps.GetValue(&PKEY_FRIENDLY_NAME))
                .ok()
                .and_then(|v| PropVariantToStringAlloc(&v).ok())
                .map(|p| {
                    let s = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as _));
                    s
                })
                .unwrap_or_else(|| "Audio device".into());
            out.push(AudioDevice { default: def.as_deref().ok() == Some(id.as_str()), id, name });
        }
    }
    out
}

pub fn set_output(id: &str) -> Result<String, String> {
    unsafe {
        let pc: IPolicyConfig = CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL).map_err(|e| format!("audio: {e}"))?;
        let w = wide(id);
        for role in [0, 1, 2] {
            // console, multimedia, communications
            pc.SetDefaultEndpoint(PCWSTR(w.as_ptr()), role).ok().map_err(|e| format!("audio: {e}"))?;
        }
    }
    let name = outputs().into_iter().find(|d| d.id == id).map(|d| d.name).unwrap_or_default();
    Ok(format!("Sound now plays on {name}"))
}

fn endpoint_volume() -> Option<IAudioEndpointVolume> {
    unsafe {
        let d = enumerator().ok()?.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}

pub fn volume() -> Option<u32> {
    unsafe { endpoint_volume()?.GetMasterVolumeLevelScalar().ok().map(|v| (v * 100.0).round() as u32) }
}

pub fn set_volume(arg: &str) -> Result<String, String> {
    let ev = endpoint_volume().ok_or("No audio output")?;
    let now = volume().unwrap_or(50) as i32;
    let target = match arg {
        a if a.starts_with('+') || a.starts_with('-') => now + a.parse::<i32>().unwrap_or(0),
        a => a.parse::<i32>().map_err(|_| "volume: give a number 0–100")?,
    }
    .clamp(0, 100);
    unsafe {
        ev.SetMasterVolumeLevelScalar(target as f32 / 100.0, std::ptr::null()).map_err(|e| e.to_string())?;
        if target > 0 {
            let _ = ev.SetMute(false, std::ptr::null());
        }
    }
    Ok(format!("Volume {target}%"))
}

// ---------------------------------------------------------------- brightness

/// External monitors over DDC/CI. Returns how many monitors took the change.
fn ddc_brightness(level: Option<u32>, delta: i32) -> (u32, Option<u32>) {
    use windows::Win32::Devices::Display::*;
    use windows::Win32::Graphics::Gdi::*;
    let mut mons: Vec<HMONITOR> = Vec::new();
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> windows::core::BOOL {
        unsafe { (*(lp.0 as *mut Vec<HMONITOR>)).push(m) };
        windows::core::BOOL(1)
    }
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut mons as *mut _ as isize));
    }
    let (mut changed, mut last) = (0, None);
    for m in mons {
        unsafe {
            let mut n = 0u32;
            if GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut n).is_err() || n == 0 {
                continue;
            }
            let mut phys = vec![PHYSICAL_MONITOR::default(); n as usize];
            if GetPhysicalMonitorsFromHMONITOR(m, &mut phys).is_err() {
                continue;
            }
            for p in &phys {
                let (mut lo, mut cur, mut hi) = (0u32, 0u32, 0u32);
                if GetMonitorBrightness(p.hPhysicalMonitor, &mut lo, &mut cur, &mut hi) == 0 || hi <= lo {
                    continue;
                }
                let pct_now = ((cur - lo) as f32 / (hi - lo) as f32 * 100.0).round() as i32;
                let pct = level.map(|l| l as i32).unwrap_or(pct_now + delta).clamp(0, 100) as u32;
                let raw = lo + ((hi - lo) as f32 * pct as f32 / 100.0).round() as u32;
                if SetMonitorBrightness(p.hPhysicalMonitor, raw) != 0 {
                    changed += 1;
                    last = Some(pct);
                }
            }
            let _ = DestroyPhysicalMonitors(&phys);
        }
    }
    (changed, last)
}

/// "60", "+10", "-10": laptop panel (WMI) and external monitors (DDC/CI).
pub fn set_brightness(arg: &str) -> Result<String, String> {
    let (level, delta) = match arg {
        a if a.starts_with('+') || a.starts_with('-') => (None, a.parse::<i32>().unwrap_or(0)),
        a => (Some(a.parse::<u32>().map_err(|_| "brightness: give a number 0–100")?.min(100)), 0),
    };
    let (n_ext, ext_level) = ddc_brightness(level, delta);
    // built-in panel through WMI (one short PowerShell)
    let script = match level {
        Some(l) => format!("$m=Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods -ErrorAction Stop; $m | Invoke-CimMethod -MethodName WmiSetBrightness -Arguments @{{Timeout=1;Brightness={l}}} | Out-Null; Write-Output {l}"),
        None => format!(
            "$c=(Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightness -ErrorAction Stop).CurrentBrightness; $t=[Math]::Max(0,[Math]::Min(100,$c+({delta}))); $m=Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods; $m | Invoke-CimMethod -MethodName WmiSetBrightness -Arguments @{{Timeout=1;Brightness=$t}} | Out-Null; Write-Output $t"
        ),
    };
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", &script]).creation_flags(0x0800_0000).output();
    let panel = out.ok().filter(|o| o.status.success()).and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u32>().ok());
    match (panel, n_ext) {
        (Some(p), 0) => Ok(format!("Brightness {p}%")),
        (Some(p), n) => Ok(format!("Brightness {p}% (and {n} external monitor{})", if n == 1 { "" } else { "s" })),
        (None, n) if n > 0 => Ok(format!("Brightness {}% on {n} monitor{}", ext_level.unwrap_or(0), if n == 1 { "" } else { "s" })),
        _ => Err("This screen doesn't let Windows change its brightness (use the monitor's buttons)".into()),
    }
}

// ---------------------------------------------------------------- power plans

#[derive(Clone, Debug)]
pub struct Plan {
    pub guid: String,
    pub name: String,
    pub active: bool,
}

pub fn plans() -> Vec<Plan> {
    use std::os::windows::process::CommandExt;
    let Ok(o) = std::process::Command::new("powercfg.exe").arg("/list").creation_flags(0x0800_0000).output() else { return Vec::new() };
    let text = String::from_utf8_lossy(&o.stdout).to_string();
    let mut v = Vec::new();
    for line in text.lines() {
        // "Power Scheme GUID: 381b4222-f694-41f0-9685-ff5bb260df2e  (Balanced) *" — any language
        let Some(start) = line.find(|c: char| c.is_ascii_hexdigit()).filter(|_| line.contains('(')) else { continue };
        let rest = &line[start..];
        let guid: String = rest.chars().take_while(|c| c.is_ascii_hexdigit() || *c == '-').collect();
        if guid.len() != 36 {
            continue;
        }
        let name = line.split_once('(').and_then(|(_, r)| r.rsplit_once(')')).map(|(n, _)| n.trim().to_string()).unwrap_or_default();
        v.push(Plan { guid, name, active: line.trim_end().ends_with('*') });
    }
    v
}

pub fn set_plan(guid: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let ok = std::process::Command::new("powercfg.exe").args(["/setactive", guid]).creation_flags(0x0800_0000).status().map(|s| s.success()).unwrap_or(false);
    let name = plans().into_iter().find(|p| p.guid == guid).map(|p| p.name).unwrap_or_default();
    if ok {
        Ok(format!("Power plan: {name}"))
    } else {
        Err("Windows refused to change the power plan".into())
    }
}

// ---------------------------------------------------------------- bluetooth

pub fn bluetooth_devices() -> Vec<(String, bool)> {
    use windows::Devices::Bluetooth::*;
    use windows::Devices::Enumeration::DeviceInformation;
    let mut v = Vec::new();
    let mut run = || -> windows::core::Result<()> {
        let sel = BluetoothDevice::GetDeviceSelectorFromPairingState(true)?;
        let list = DeviceInformation::FindAllAsyncAqsFilter(&sel)?.join()?;
        for d in list {
            let name = d.Name()?.to_string();
            let connected = BluetoothDevice::FromIdAsync(&d.Id()?).and_then(|op| op.join()).and_then(|b| b.ConnectionStatus()).map(|s| s == BluetoothConnectionStatus::Connected).unwrap_or(false);
            if !name.is_empty() {
                v.push((name, connected));
            }
        }
        Ok(())
    };
    let _ = run();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    v
}

// ---------------------------------------------------------------- provider

pub struct DevicesProvider;

fn number_after<'a>(l: &'a str, words: &[&str]) -> Option<&'a str> {
    for w in words {
        if let Some(r) = l.strip_prefix(w) {
            let r = r.trim().trim_end_matches('%').trim();
            if !r.is_empty() && (r.parse::<u32>().is_ok() || ["up", "down", "+", "-"].contains(&r)) {
                return Some(r);
            }
        }
    }
    None
}

impl Provider for DevicesProvider {
    fn name(&self) -> &'static str {
        "devices"
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None && q.prefix.is_none() && q.text.chars().count() >= 3
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        let l = q.text.trim().to_lowercase();

        // volume 30 / volume up
        if let Some(n) = number_after(&l, &["volume ", "vol ", "звук "]) {
            let arg = match n {
                "up" | "+" => "+10".to_string(),
                "down" | "-" => "-10".to_string(),
                n => n.to_string(),
            };
            out.push(
                SearchResult::new("dev:vol", if arg.starts_with(['+', '-']) { format!("Volume {}", if arg.starts_with('+') { "up" } else { "down" }) } else { format!("Set volume to {arg}%") }, Category::Actions)
                    .sub(format!("Now {}%", volume().unwrap_or(0)))
                    .score(1.0)
                    .icon(Icon::Glyph('\u{E767}'))
                    .action(Action::Do { op: "volume".into(), arg })
                    .not_learnable(),
            );
            return out;
        }
        // brightness 60 / brightness up
        if let Some(n) = number_after(&l, &["brightness ", "bright ", "яркост "]) {
            let arg = match n {
                "up" | "+" => "+10".to_string(),
                "down" | "-" => "-10".to_string(),
                n => n.to_string(),
            };
            out.push(
                SearchResult::new("dev:bright", if arg.starts_with(['+', '-']) { format!("Brightness {}", if arg.starts_with('+') { "up" } else { "down" }) } else { format!("Set brightness to {arg}%") }, Category::Actions)
                    .sub("Laptop screen and external monitors (DDC/CI)")
                    .score(1.0)
                    .icon(Icon::Glyph('\u{E706}'))
                    .action(Action::Do { op: "brightness".into(), arg })
                    .not_learnable(),
            );
            return out;
        }
        if ["brightness", "яркост", "dim screen", "dim"].contains(&l.as_str()) {
            for (t, a) in [("Brightness up", "+10"), ("Brightness down", "-10"), ("Brightness 100%", "100"), ("Brightness 50%", "50"), ("Brightness 20%", "20")] {
                out.push(SearchResult::new(format!("dev:bright{a}"), t, Category::Actions).sub("Type “brightness 60” for any level").score(0.9).icon(Icon::Glyph('\u{E706}')).action(Action::Do { op: "brightness".into(), arg: a.into() }).not_learnable());
            }
            return out;
        }

        // audio outputs
        let audio_words = ["audio", "sound", "sound output", "output", "audio output", "speakers", "headphones", "headset", "earbuds", "switch audio", "звук", "слушалки", "тонколони"];
        let switch_to = l.strip_prefix("switch to ").or_else(|| l.strip_prefix("play on ")).or_else(|| l.strip_prefix("use ")).or_else(|| l.strip_prefix("audio "));
        if audio_words.contains(&l.as_str()) || switch_to.is_some() {
            let devs = outputs();
            let target = switch_to.map(|t| Query::parse(t, Filter::None));
            for (i, d) in devs.iter().enumerate() {
                let s = match &target {
                    Some(t) if !audio_words.contains(&l.as_str()) => {
                        let s = t.score(&d.name);
                        if s < 0.5 {
                            continue;
                        }
                        s
                    }
                    _ => 0.9,
                };
                out.push(
                    SearchResult::new(format!("audio:{}", d.id), if d.default { format!("{} — playing now", d.name) } else { format!("Play sound on {}", d.name) }, Category::Actions)
                        .sub(if d.default { "Current output" } else { "Switch audio output" })
                        .score(s * 0.98 - i as f64 * 0.005 - if d.default { 0.05 } else { 0.0 })
                        .icon(Icon::Glyph(if d.name.to_lowercase().contains("head") || d.name.to_lowercase().contains("buds") || d.name.to_lowercase().contains("wf-") { '\u{E7F6}' } else { '\u{E7F5}' }))
                        .action(Action::Do { op: "audio".into(), arg: d.id.clone() })
                        .not_learnable(),
                );
            }
            if switch_to.is_none() || !out.is_empty() {
                out.push(SearchResult::new("audio:settings", "Sound settings", Category::Settings).score(0.3).icon(Icon::Glyph('\u{E767}')).action(Action::Run { target: "ms-settings:sound".into(), args: None }));
            }
            if !out.is_empty() {
                return out;
            }
        }

        out
    }
}

const POWER_WORDS: &[&str] = &["power plan", "power plans", "power", "power mode", "high performance", "balanced", "power saver", "ultimate performance", "захранване"];
const BT_WORDS: &[&str] = &["bluetooth devices", "bluetooth", "bt", "paired devices", "connect bluetooth", "блутут"];

/// Heavy device queries (`powercfg.exe` and WinRT Bluetooth enumeration) run on the slow pass
/// so normal typing never stalls behind subprocess or radio scans.
pub struct SlowDevicesProvider;

impl Provider for SlowDevicesProvider {
    fn name(&self) -> &'static str {
        "devices"
    }
    fn slow(&self) -> bool {
        true
    }
    fn accepts(&self, q: &Query) -> bool {
        if q.filter != Filter::None || q.prefix.is_some() {
            return false;
        }
        let l = q.text.trim().to_lowercase();
        POWER_WORDS.contains(&l.as_str()) || BT_WORDS.contains(&l.as_str())
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        let l = q.text.trim().to_lowercase();

        // power plans
        if POWER_WORDS.contains(&l.as_str()) {
            let ps = plans();
            for (i, p) in ps.iter().enumerate() {
                let s = if l.starts_with("power") || l == "захранване" { 0.98 } else { 0.97 + 0.02 * Query::parse(&l, Filter::None).score(&p.name) };
                out.push(
                    SearchResult::new(format!("plan:{}", p.guid), if p.active { format!("{} — active", p.name) } else { format!("Switch to {}", p.name) }, Category::Actions)
                        .sub("Power plan")
                        .score(s - i as f64 * 0.001)
                        .icon(Icon::Glyph('\u{E945}'))
                        .action(Action::Do { op: "plan".into(), arg: p.guid.clone() })
                        .not_learnable(),
                );
            }
            out.push(SearchResult::new("plan:settings", "Power & battery settings", Category::Settings).score(0.3).icon(Icon::Glyph('\u{E945}')).action(Action::Run { target: "ms-settings:powersleep".into(), args: None }));
            return out;
        }

        // bluetooth devices
        if BT_WORDS.contains(&l.as_str()) {
            for (i, (name, connected)) in bluetooth_devices().into_iter().enumerate() {
                out.push(
                    SearchResult::new(format!("bt:{name}"), if connected { format!("{name} — connected") } else { name.clone() }, Category::System)
                        .sub(if connected { "Bluetooth · Enter opens Bluetooth settings to disconnect" } else { "Bluetooth · paired · Enter opens Bluetooth settings to connect" })
                        .score(0.9 - i as f64 * 0.01)
                        .icon(Icon::Glyph('\u{E702}'))
                        .action(Action::Run { target: "ms-settings:bluetooth".into(), args: None })
                        .not_learnable(),
                );
            }
        }
        out
    }
}
