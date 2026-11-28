//! Per-user install: %LOCALAPPDATA%\Programs\Glare\glare.exe + a Start menu shortcut
//! (so Windows — and LeanStartup — can find it). Optional "start with Windows" Run entry.

use super::util::*;
use windows::core::{Interface, HSTRING};
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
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

/// Copy this exe into place, add the Start menu shortcut and start the installed copy.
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

pub fn autostart_enabled() -> bool {
    unsafe {
        let mut size = 0u32;
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), &HSTRING::from("Glare"), RRF_RT_REG_SZ, None, None, Some(&mut size)).is_ok()
    }
}

pub fn set_autostart(on: bool) {
    unsafe {
        let mut hk = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), None, KEY_SET_VALUE, &mut hk).is_err() {
            return;
        }
        if on {
            let v = wide(&format!("\"{}\" --background", installed_exe().to_string_lossy()));
            let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2);
            let _ = RegSetValueExW(hk, &HSTRING::from("Glare"), None, REG_SZ, Some(bytes));
        } else {
            let _ = RegDeleteValueW(hk, &HSTRING::from("Glare"));
        }
        let _ = RegCloseKey(hk);
    }
}
