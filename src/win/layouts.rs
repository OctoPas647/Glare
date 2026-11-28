//! Build the wrong-layout map from the keyboard layouts actually installed (any Bulgarian/Cyrillic one).

use crate::search::layout::LayoutMap;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub fn install_from_system() {
    unsafe {
        let n = GetKeyboardLayoutList(None);
        if n <= 0 {
            return;
        }
        let mut list = vec![HKL::default(); n as usize];
        GetKeyboardLayoutList(Some(&mut list));
        let latin = list.iter().copied().find(|h| is_latin(*h));
        let other = list.iter().copied().find(|h| !is_latin(*h));
        let (Some(latin), Some(other)) = (latin, other) else { return };

        // letter keys + the punctuation keys Cyrillic layouts put letters on
        let mut vks: Vec<u32> = (0x41..=0x5A).collect();
        vks.extend([0xBA, 0xBB, 0xBC, 0xBE, 0xBF, 0xC0, 0xDB, 0xDC, 0xDD, 0xDE, 0xE2]);
        let mut pairs = Vec::new();
        for vk in vks {
            if let (Some(a), Some(b)) = (char_for(vk, latin), char_for(vk, other)) {
                pairs.push((a, b));
            }
        }
        if pairs.len() >= 20 {
            LayoutMap::install(LayoutMap::from_pairs(&pairs));
        }
    }
}

fn is_latin(h: HKL) -> bool {
    matches!(char_for(0x41, h), Some(c) if c.is_ascii_alphabetic())
}

fn char_for(vk: u32, hkl: HKL) -> Option<char> {
    let state = [0u8; 256];
    let mut buf = [0u16; 8];
    unsafe {
        let sc = MapVirtualKeyExW(vk, MAPVK_VK_TO_VSC, Some(hkl));
        let n = ToUnicodeEx(vk, sc, &state, &mut buf, 0x4 /* don't change kbd state */, Some(hkl));
        if n == 1 {
            char::from_u32(buf[0] as u32).map(|c| c.to_lowercase().next().unwrap_or(c))
        } else {
            if n < 0 {
                // dead key: clear it
                let _ = ToUnicodeEx(vk, sc, &state, &mut buf, 0x4, Some(hkl));
            }
            None
        }
    }
}
