//! Local app link: lets another program on this PC (e.g. IELTS Studio) ask Glare to start its
//! local AI. Window messages only (WM_COPYDATA to the "GlareWindow" class) — no port, no network.
//!
//! Protocol: `COPYDATASTRUCT { dwData: LINK_MAGIC, lpData: UTF-8 command }`. Commands:
//! - `ai.ensure`   start llama-server in the background if nothing answers at `ai_endpoint`
//!                  (same model choice and idle stop as `ai:`); reply 1 = accepted, 3 = AI is off
//!                  because Glare uses OpenRouter, 0 = unknown command.
//! - `ai.status`   reply 2 = a server Glare knows about is up, 1 = not up (cheap: no HTTP).
//! The caller then reads `ai_endpoint` from %APPDATA%\Glare\settings.json and polls `/models`.

use super::ai;
use crate::config::Config;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{ChangeWindowMessageFilterEx, MSGFLT_ALLOW, WM_COPYDATA};

/// 'GLAI'
pub const LINK_MAGIC: usize = 0x474C_4149;

static STARTING: AtomicBool = AtomicBool::new(false);
static UP: AtomicBool = AtomicBool::new(false);

/// Let WM_COPYDATA through even if Glare runs elevated and the caller doesn't (UIPI).
pub fn allow(hwnd: HWND) {
    unsafe {
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, None);
    }
}

/// Handle a WM_COPYDATA. Returns None when the message isn't for the link (caller falls through).
pub fn on_copydata(cfg: &Config, lp: LPARAM) -> Option<LRESULT> {
    if lp.0 == 0 {
        return None;
    }
    let cds = unsafe { &*(lp.0 as *const COPYDATASTRUCT) };
    if cds.dwData != LINK_MAGIC || cds.lpData.is_null() || cds.cbData > 256 {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) };
    let cmd = String::from_utf8_lossy(bytes).trim_end_matches('\0').trim().to_string();
    Some(LRESULT(match cmd.as_str() {
        "ai.ensure" => {
            if cfg.ai_provider.eq_ignore_ascii_case("openrouter") {
                3
            } else {
                if !STARTING.swap(true, Ordering::SeqCst) {
                    let cfg = cfg.clone();
                    std::thread::spawn(move || {
                        let ok = ai::ensure_up_with(&cfg, &|_| {}).is_ok();
                        UP.store(ok, Ordering::SeqCst);
                        STARTING.store(false, Ordering::SeqCst);
                    });
                }
                1
            }
        }
        "ai.status" => {
            if UP.load(Ordering::SeqCst) {
                2
            } else {
                1
            }
        }
        _ => 0,
    }))
}
