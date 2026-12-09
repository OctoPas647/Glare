//! Per-user install: %LOCALAPPDATA%\Programs\Glare\glare.exe + a Start menu shortcut
//! (so Windows — and LeanStartup — can find it), plus Task Manager–synced Startup Registration
//! (`HKCU\...\Run\Glare` + `HKCU\...\Explorer\StartupApproved\Run\Glare`).

use super::util::*;
use windows::core::{Interface, HSTRING};
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::UI::Shell::*;

pub fn install_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("Programs").join("Glare")
}

pub fn installed_exe() -> std::path::PathBuf {
    install_dir().join("glare.exe")
}

/// True when this exe runs from somewhere else (e.g. Downloads) and should install itself.
/// When it already is the installed copy, makes sure the Start menu shortcut exists.
pub fn needs_install() -> bool {
    let Ok(me) = std::env::current_exe() else { return false };
    let target = installed_exe();
    let same = me.canonicalize().ok().zip(target.canonicalize().ok()).map(|(a, b)| a == b).unwrap_or(false);
    if same {
        let _ = create_start_menu_shortcut(&target);
    }
    !same
}

/// Copy this exe into place, add the Start menu shortcut, ensure Startup Registration exists
/// (respecting any prior Task Manager disable), and start the installed copy.
/// Returns true when the installed copy was started (the caller exits). The caller has already
/// asked any running Glare to quit; its exe can stay locked for a moment, so the copy is retried.
pub fn install_and_launch(args: &str) -> bool {
    let Ok(me) = std::env::current_exe() else { return false };
    let target = installed_exe();
    if std::fs::create_dir_all(install_dir()).is_err() {
        return false;
    }
    let mut copied = false;
    for _ in 0..20 {
        if std::fs::copy(&me, &target).is_ok() {
            copied = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    if !copied {
        return false; // couldn't install: just run from here
    }
    let _ = create_start_menu_shortcut(&target);
    ensure_startup_registered();
    shell_open(&target.to_string_lossy(), Some(args), None)
}

fn start_menu_lnk() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default())
        .join("Microsoft\\Windows\\Start Menu\\Programs\\Glare.lnk")
}

fn create_start_menu_shortcut(exe: &std::path::Path) -> windows::core::Result<()> {
    let lnk = start_menu_lnk();
    if lnk.exists() {
        return Ok(());
    }
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe.to_string_lossy().as_ref()))?;
        link.SetArguments(&HSTRING::from("--background"))?;
        link.SetDescription(&HSTRING::from("Glare — search or ask"))?;
        link.SetIconLocation(&HSTRING::from(exe.to_string_lossy().as_ref()), 0)?;
        let pf: IPersistFile = link.cast()?;
        pf.Save(&HSTRING::from(lnk.to_string_lossy().as_ref()), true)?;
    }
    Ok(())
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const ENTRY_NAME: &str = "Glare";
/// The sign-in launch (Run key): `--startup` = Quiet Start (decision 144). Older entries said
/// `--background`; `ensure_startup_registered` rewrites them (Task Manager's on/off is kept).
pub const STARTUP_ARG: &str = "--startup";

fn startup_exe() -> std::path::PathBuf {
    let installed = installed_exe();
    if installed.exists() {
        installed
    } else {
        std::env::current_exe().unwrap_or(installed)
    }
}

fn read_run_entry() -> Option<String> {
    unsafe {
        let mut size = 0u32;
        if RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN_KEY),
            &HSTRING::from(ENTRY_NAME),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            None,
            Some(&mut size),
        )
        .is_err()
            || size < 2
        {
            return None;
        }
        let mut buf = vec![0u16; size as usize / 2 + 1];
        let mut sz = (buf.len() * 2) as u32;
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN_KEY),
            &HSTRING::from(ENTRY_NAME),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            Some(buf.as_mut_ptr() as _),
            Some(&mut sz),
        )
        .ok()
        .ok()?;
        let s = from_wide_buf(&buf);
        (!s.trim().is_empty()).then_some(s)
    }
}

/// Windows Task Manager's StartupApproved\Run state for Glare:
/// `Some(true)` = enabled (even first byte, e.g. 0x02 / 0x06),
/// `Some(false)` = disabled in Task Manager (odd first byte, e.g. 0x03 / 0x07),
/// `None` = no StartupApproved value yet (Windows treats a Run entry as enabled).
pub fn startup_approved_state() -> Option<bool> {
    unsafe {
        let mut data = [0u8; 32];
        let mut size = data.len() as u32;
        if RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(APPROVED_RUN_KEY),
            &HSTRING::from(ENTRY_NAME),
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr() as _),
            Some(&mut size),
        )
        .is_err()
            || size == 0
        {
            return None;
        }
        Some(data[0] % 2 == 0)
    }
}

fn write_run_entry(exe: &std::path::Path) {
    unsafe {
        let mut hk = HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN_KEY),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hk,
            None,
        )
        .is_err()
        {
            return;
        }
        let v = wide(&format!("\"{}\" {STARTUP_ARG}", exe.to_string_lossy()));
        let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2);
        let _ = RegSetValueExW(hk, &HSTRING::from(ENTRY_NAME), None, REG_SZ, Some(bytes));
        let _ = RegCloseKey(hk);
    }
}

fn write_startup_approved(enabled: bool) {
    let mut data = [0u8; 12];
    data[0] = if enabled { 2 } else { 3 };
    if !enabled {
        let ft = unsafe {
            let t = GetSystemTimeAsFileTime();
            ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
        };
        data[4..12].copy_from_slice(&ft.to_le_bytes());
    }
    unsafe {
        let mut hk = HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(APPROVED_RUN_KEY),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hk,
            None,
        )
        .is_err()
        {
            return;
        }
        let _ = RegSetValueExW(hk, &HSTRING::from(ENTRY_NAME), None, REG_BINARY, Some(&data));
        let _ = RegCloseKey(hk);
    }
}

/// Live check of whether Glare will actually start with Windows:
/// requires the Run entry AND not disabled in Task Manager (`StartupApproved\Run`).
pub fn autostart_enabled() -> bool {
    read_run_entry().is_some() && startup_approved_state().unwrap_or(true)
}

/// Toggle Startup Registration in sync with Windows Task Manager.
/// Keeps the `Run` entry present when turned off and writes `StartupApproved\Run` (0x02 / 0x03)
/// so Glare always stays visible and controllable from Task Manager › Startup apps.
pub fn set_autostart(on: bool) {
    write_run_entry(&startup_exe());
    write_startup_approved(on);
}

/// Ensure Glare is registered in `HKCU\...\Run` so it starts with Windows by default on fresh
/// installs and appears in Task Manager › Startup apps. Never overrides an existing Task Manager
/// disable (`StartupApproved\Run`).
pub fn ensure_startup_registered() {
    let target = startup_exe();
    let expected = format!("\"{}\" {STARTUP_ARG}", target.to_string_lossy());
    match read_run_entry() {
        None => {
            write_run_entry(&target);
            // Only write enabled if Task Manager hasn't already recorded a disabled state
            if startup_approved_state().is_none() {
                write_startup_approved(true);
            }
        }
        Some(existing) => {
            if !existing.eq_ignore_ascii_case(&expected) {
                write_run_entry(&target);
            }
        }
    }
}
