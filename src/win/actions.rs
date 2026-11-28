//! Executes a result's Action.

use super::util::*;
use crate::config::Config;
use crate::search::result::Action;

pub struct Mods {
    pub ctrl: bool,
    pub admin: bool,
}

/// Returns false if nothing happened (e.g. UAC cancelled).
pub fn execute(action: &Action, mods: &Mods, cfg: &Config) -> bool {
    match action {
        Action::LaunchApp { parsing, exe } => {
            if mods.admin {
                if let Some(e) = exe {
                    return shell_open(e, None, Some("runas"));
                }
            }
            shell_open(&format!("shell:AppsFolder\\{parsing}"), None, None)
        }
        Action::Open(p) => shell_open(p, None, if mods.admin { Some("runas") } else { None }),
        Action::Run { target, args } => shell_open(target, args.as_deref(), if mods.admin && !target.contains(':') { Some("runas") } else { None }),
        Action::ShellItem(p) => open_shell_item(p),
        Action::Copy(t) => set_clipboard_text(t),
        Action::WebSearch(t) => shell_open(&cfg.web_search_url.replace("{q}", &url_encode(t)), None, None),
        Action::RegJump(k) => {
            super::settings::open_regedit_at(k);
            true
        }
        // handled by the UI (they stream output or need its state)
        _ => false,
    }
}

/// Ctrl+Enter: show in Explorer. Shortcuts (.lnk) reveal their target.
pub fn reveal_path(p: &str) {
    if p.to_lowercase().ends_with(".lnk") {
        if let Some(t) = resolve_lnk(p) {
            reveal(&t);
            return;
        }
    }
    reveal(p);
}

pub fn resolve_lnk(p: &str) -> Option<String> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = link.cast().ok()?;
        pf.Load(&HSTRING::from(p), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let s = from_wide_buf(&buf);
        (!s.is_empty()).then_some(s)
    }
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
