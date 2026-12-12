//! System controls (lock, sleep, power, volume/media, Wi-Fi/Bluetooth radios, dark mode, Recycle Bin),
//! notifications, and the notes file.

use super::clipboard::send_keys;
use super::util::*;
use windows::core::HSTRING;
use windows::Devices::Radios::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn run(id: &str) -> Result<String, String> {
    match id {
        "lock" => unsafe { windows::Win32::System::Shutdown::LockWorkStation().map(|_| String::new()).map_err(|e| e.to_string()) },
        "sleep" => unsafe {
            if windows::Win32::System::Power::SetSuspendState(false, false, false) {
                Ok(String::new())
            } else {
                Err("Windows refused to sleep".into())
            }
        },
        "restart" => spawn("shutdown.exe", &["/r", "/t", "0"]),
        "shutdown" => spawn("shutdown.exe", &["/s", "/t", "0"]),
        "signout" => spawn("shutdown.exe", &["/l"]),
        "vol_up" => {
            for _ in 0..5 {
                send_keys(&[VK_VOLUME_UP]);
            }
            Ok("Volume up".into())
        }
        "vol_down" => {
            for _ in 0..5 {
                send_keys(&[VK_VOLUME_DOWN]);
            }
            Ok("Volume down".into())
        }
        "mute" => {
            send_keys(&[VK_VOLUME_MUTE]);
            Ok(String::new())
        }
        "play" => {
            send_keys(&[VK_MEDIA_PLAY_PAUSE]);
            Ok(String::new())
        }
        "next" => {
            send_keys(&[VK_MEDIA_NEXT_TRACK]);
            Ok(String::new())
        }
        "prev" => {
            send_keys(&[VK_MEDIA_PREV_TRACK]);
            Ok(String::new())
        }
        "wifi_on" => radio(RadioKind::WiFi, true),
        "wifi_off" => radio(RadioKind::WiFi, false),
        "bt_on" => radio(RadioKind::Bluetooth, true),
        "bt_off" => radio(RadioKind::Bluetooth, false),
        "dark" => theme(false),
        "light" => theme(true),
        "empty_bin" => unsafe {
            let _ = SHEmptyRecycleBinW(None, None, SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND);
            Ok("Recycle Bin emptied".into())
        },
        "screenshot" => {
            shell_open("ms-screenclip:", None, None);
            Ok(String::new())
        }
        "airplane_on" => all_radios(false),
        "airplane_off" => all_radios(true),
        "hotspot_on" => hotspot(true),
        "hotspot_off" => hotspot(false),
        // Windows' own panels, opened with their shortcuts
        "project" => win_keys(&[VK_P]),
        "cast" => win_keys(&[VK_K]),
        "quick_settings" => win_keys(&[VK_A]),
        "notifications" => win_keys(&[VK_N]),
        "emoji_panel" => win_keys(&[VK_OEM_PERIOD]),
        "win_clipboard" => win_keys(&[VK_V]),
        "live_captions" => win_keys(&[VK_CONTROL, VK_L]),
        "voice_typing" => win_keys(&[VK_H]),
        "task_view" => win_keys(&[VK_TAB]),
        "show_desktop" => win_keys(&[VK_D]),
        "widgets" => win_keys(&[VK_W]),
        "magnifier" => win_keys(&[VK_OEM_PLUS]),
        "restart_explorer" => super::ops::run("restart_explorer", ""),
        _ => Err(format!("unknown action {id}")),
    }
}

fn win_keys(keys: &[VIRTUAL_KEY]) -> Result<String, String> {
    // wait for Glare's own window to be gone so the panel opens on top
    std::thread::sleep(std::time::Duration::from_millis(180));
    let mut all = vec![VK_LWIN];
    all.extend_from_slice(keys);
    send_keys(&all);
    Ok(String::new())
}

/// "Airplane mode": every radio (Wi-Fi, Bluetooth, mobile) off, or back on.
fn all_radios(on: bool) -> Result<String, String> {
    let run = || -> windows::core::Result<u32> {
        let _ = Radio::RequestAccessAsync()?.join();
        let mut n = 0;
        for r in Radio::GetRadiosAsync()?.join()? {
            let _ = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off })?.join();
            n += 1;
        }
        Ok(n)
    };
    match run() {
        Ok(0) => Err("No radios found".into()),
        Ok(_) => Ok(if on { "Radios back on".into() } else { "Airplane mode: all radios off".into() }),
        Err(e) => Err(format!("Airplane mode: {e}")),
    }
}

/// Share this PC's internet as a Wi-Fi hotspot.
fn hotspot(on: bool) -> Result<String, String> {
    use windows::Networking::Connectivity::NetworkInformation;
    use windows::Networking::NetworkOperators::*;
    let run = || -> windows::core::Result<TetheringOperationStatus> {
        let profile = NetworkInformation::GetInternetConnectionProfile()?;
        let m = NetworkOperatorTetheringManager::CreateFromConnectionProfile(&profile)?;
        let r = if on { m.StartTetheringAsync()?.join()? } else { m.StopTetheringAsync()?.join()? };
        r.Status()
    };
    match run() {
        Ok(TetheringOperationStatus::Success) => Ok(if on { "Mobile hotspot on".into() } else { "Mobile hotspot off".into() }),
        Ok(s) => Err(format!("Mobile hotspot: Windows said {s:?}")),
        Err(e) => Err(format!("Mobile hotspot needs an internet connection to share ({e})")),
    }
}

fn spawn(exe: &str, args: &[&str]) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new(exe).args(args).creation_flags(0x0800_0000).spawn().map(|_| String::new()).map_err(|e| e.to_string())
}

fn radio(kind: RadioKind, on: bool) -> Result<String, String> {
    let name = if kind == RadioKind::WiFi { "Wi-Fi" } else { "Bluetooth" };
    let run = || -> windows::core::Result<bool> {
        let _ = Radio::RequestAccessAsync()?.join();
        let radios = Radio::GetRadiosAsync()?.join()?;
        let mut found = false;
        for r in radios {
            if r.Kind()? == kind {
                found = true;
                let _ = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off })?.join();
            }
        }
        Ok(found)
    };
    match run() {
        Ok(true) => Ok(format!("{name} {}", if on { "on" } else { "off" })),
        Ok(false) => Err(format!("No {name} adapter found")),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

fn theme(light: bool) -> Result<String, String> {
    let path = HSTRING::from(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let v: u32 = light as u32;
    unsafe {
        let mut hk = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &path, None, KEY_SET_VALUE, &mut hk).is_err() {
            return Err("can't change theme".into());
        }
        let bytes = v.to_le_bytes();
        let _ = RegSetValueExW(hk, &HSTRING::from("AppsUseLightTheme"), None, REG_DWORD, Some(&bytes));
        let _ = RegSetValueExW(hk, &HSTRING::from("SystemUsesLightTheme"), None, REG_DWORD, Some(&bytes));
        let _ = RegCloseKey(hk);
        let w = wide("ImmersiveColorSet");
        let mut res = 0usize;
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            200,
            Some(&mut res),
        );
    }
    Ok(if light { "Light mode" } else { "Dark mode" }.into())
}

pub fn notes_path() -> String {
    let docs = known_folder("{FDD39AD0-238F-46AF-ADB4-6C85480369C7}").unwrap_or_else(home_dir);
    format!("{docs}\\Glare Notes.md")
}

pub fn add_note(text: &str) -> bool {
    use std::io::Write;
    let p = notes_path();
    let new = !std::path::Path::new(&p).exists();
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) else { return false };
    if new {
        let _ = writeln!(f, "# Glare Notes\n");
    }
    let t = crate::search::store::now() + local_offset();
    let (d, s) = (t.div_euclid(86400), t.rem_euclid(86400));
    // civil date from days since epoch
    let (y, m, day) = civil(d);
    writeln!(f, "- {y:04}-{m:02}-{day:02} {:02}:{:02} — {text}", s / 3600, (s % 3600) / 60).is_ok()
}

fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn local_offset() -> i64 {
    use windows::Win32::System::Time::*;
    unsafe {
        let mut tz = TIME_ZONE_INFORMATION::default();
        let r = GetTimeZoneInformation(&mut tz);
        let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { tz.StandardBias };
        -(bias as i64) * 60
    }
}

/// Windows notification from the tray icon (shows as a toast on Windows 10/11).
pub fn notify(hwnd: HWND, title: &str, text: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_INFO,
        // the Glare logo, big and at the taskbar's scale (decision 158), not the generic info icon
        dwInfoFlags: NIIF_USER | NIIF_LARGE_ICON,
        hBalloonIcon: super::appicon::big(super::appicon::taskbar_dpi()),
        ..Default::default()
    };
    let t: Vec<u16> = title.encode_utf16().take(63).collect();
    nid.szInfoTitle[..t.len()].copy_from_slice(&t);
    let b: Vec<u16> = text.encode_utf16().take(255).collect();
    nid.szInfo[..b.len()].copy_from_slice(&b);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}
