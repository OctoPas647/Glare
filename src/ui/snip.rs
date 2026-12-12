//! Screenshot tools and Glare (decisions 160–162).
//!
//! - The bar is always in screen captures; it stays open while a screenshot tool has focus, so it
//!   is still there in rectangle, window and video snips (`tool_in_front`).
//! - The settings window has live glass, so it is hidden from captures, except while snipping:
//!   a screenshot key pressed while it has focus (`is_snip_key`) freezes its glass and shows it
//!   to captures until the snip is over.

use crate::win::running;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

/// Processes whose windows are screenshot tools: the Windows Snipping Tool (Win+Shift+S, PrtSc,
/// Win+Shift+R; Snip & Sketch on Windows 10), ShareX, Greenshot, Lightshot.
const TOOLS: [&str; 6] = ["screenclippinghost.exe", "snippingtool.exe", "screensketch.exe", "sharex.exe", "greenshot.exe", "lightshot.exe"];

/// Is this lower-case exe path one of the screenshot tools?
pub fn is_tool_exe(exe: &str) -> bool {
    let name = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    TOOLS.contains(&name)
}

/// Does a screenshot tool have focus right now?
pub fn tool_in_front() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    !fg.is_invalid() && is_tool_exe(&running::exe_of_window(fg))
}

fn down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

/// A key that starts a screenshot: PrtSc (any modifiers), or the Shift + Win pair of
/// Win+Shift+S / Win+Shift+R, caught when the second of the two goes down, before S or R
/// reaches the shell.
pub fn is_snip_key(vk: u16) -> bool {
    let win = down(VK_LWIN) || down(VK_RWIN);
    let shift = down(VK_SHIFT);
    match VIRTUAL_KEY(vk) {
        VK_SNAPSHOT => true,
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => win,
        VK_LWIN | VK_RWIN => shift,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::is_tool_exe;

    #[test]
    fn knows_the_tools() {
        assert!(is_tool_exe(r"c:\program files\windowsapps\microsoft.screensketch_11.2409.25.0_x64__8wekyb3d8bbwe\snippingtool\screenclippinghost.exe"));
        assert!(is_tool_exe(r"c:\program files\sharex\sharex.exe"));
        assert!(is_tool_exe("greenshot.exe"));
        assert!(!is_tool_exe(r"c:\windows\explorer.exe"));
        assert!(!is_tool_exe(r"c:\tools\notsharex.exe"));
    }
}
