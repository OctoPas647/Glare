//! Import what Windows already knows about you, so Glare is smart from day one:
//! - UserAssist: how often / when you launched each app (seeds learning + time-of-day suggestions)
//! - File Explorer search box history (WordWheelQuery), Win+R history (RunMRU), Explorer address bar (TypedPaths)

use super::apps::AppEntry;
use super::util::*;
use crate::search::store::Store;
use windows::core::HSTRING;
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;

struct Val {
    name: String,
    data: Vec<u8>,
    kind: REG_VALUE_TYPE,
}

fn read_values(root: HKEY, path: &str) -> Vec<Val> {
    let mut out = Vec::new();
    unsafe {
        let mut hk = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut hk).is_err() {
            return out;
        }
        let mut i = 0u32;
        loop {
            let mut name = vec![0u16; 1024];
            let mut name_len = name.len() as u32;
            let mut kind = REG_VALUE_TYPE(0);
            let mut data = vec![0u8; 8192];
            let mut data_len = data.len() as u32;
            let r = RegEnumValueW(
                hk,
                i,
                Some(windows::core::PWSTR(name.as_mut_ptr())),
                &mut name_len,
                None,
                Some(&mut kind as *mut _ as *mut u32),
                Some(data.as_mut_ptr()),
                Some(&mut data_len),
            );
            if r == ERROR_NO_MORE_ITEMS {
                break;
            }
            i += 1;
            if r != ERROR_SUCCESS {
                continue;
            }
            data.truncate(data_len as usize);
            out.push(Val { name: String::from_utf16_lossy(&name[..name_len as usize]), data, kind });
        }
        let _ = RegCloseKey(hk);
    }
    out
}

fn utf16_bytes(b: &[u8]) -> String {
    let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    from_wide_buf(&u)
}

fn rot13(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'a'..='m' | 'A'..='M' => (c as u8 + 13) as char,
            'n'..='z' | 'N'..='Z' => (c as u8 - 13) as char,
            _ => c,
        })
        .collect()
}

fn filetime_to_unix(ft: u64) -> i64 {
    if ft == 0 {
        return 0;
    }
    (ft / 10_000_000) as i64 - 11_644_473_600
}

/// App launch counts. Must run after the app list is loaded (names are matched to Start-menu apps).
pub fn import_userassist(store: &Store, apps: &[AppEntry]) -> usize {
    let base = r"Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist";
    let mut n = 0;
    let by_exe: std::collections::HashMap<String, &AppEntry> =
        apps.iter().filter_map(|a| a.exe.as_ref().map(|e| (e.to_lowercase(), a))).collect();
    let by_parsing: std::collections::HashMap<String, &AppEntry> = apps.iter().map(|a| (a.parsing.to_lowercase(), a)).collect();
    let by_name: std::collections::HashMap<String, &AppEntry> = apps.iter().map(|a| (a.name.to_lowercase(), a)).collect();

    for guid in ["{CEBFF5CD-ACE2-4F4F-9178-9926F41749EA}", "{F4E57C4B-2036-45F0-A9AB-443BCFE33D9F}"] {
        for v in read_values(HKEY_CURRENT_USER, &format!("{base}\\{guid}\\Count")) {
            if v.data.len() < 68 {
                continue;
            }
            let name = rot13(&v.name);
            let count = u32::from_le_bytes(v.data[4..8].try_into().unwrap()) as f64;
            let last = filetime_to_unix(u64::from_le_bytes(v.data[60..68].try_into().unwrap()));
            if count <= 0.0 {
                continue;
            }
            let lower = name.to_lowercase();
            let app = by_parsing
                .get(&lower)
                .copied()
                .or_else(|| resolve_known_path(&name).and_then(|p| by_exe.get(&p.to_lowercase()).copied()))
                .or_else(|| {
                    lower
                        .rsplit('\\')
                        .next()
                        .and_then(|f| f.strip_suffix(".lnk"))
                        .and_then(|stem| by_name.get(stem).copied())
                });
            if let Some(a) = app {
                store.seed_launch(&a.key, &a.name, a.exe.as_deref(), count.min(500.0), last);
                n += 1;
            }
        }
    }
    n
}

/// Typed histories from Explorer search, Run box and the address bar. Only adds what's new.
pub fn import_typed_history(store: &Store) -> usize {
    let mut n = 0;
    let ex = r"Software\Microsoft\Windows\CurrentVersion\Explorer";

    // File Explorer search box: binary UTF-16, ordered by MRUListEx
    let vals = read_values(HKEY_CURRENT_USER, &format!("{ex}\\WordWheelQuery"));
    let order: Vec<u32> = vals
        .iter()
        .find(|v| v.name == "MRUListEx")
        .map(|v| v.data.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).take_while(|&x| x != u32::MAX).collect())
        .unwrap_or_default();
    for (rank, idx) in order.iter().enumerate() {
        if let Some(v) = vals.iter().find(|v| v.name == idx.to_string()) {
            let q = utf16_bytes(&v.data);
            if import_one(store, &q, "explorer", rank) {
                n += 1;
            }
        }
    }

    // Win+R: values a,b,c.. "notepad\1"
    for (rank, v) in read_values(HKEY_CURRENT_USER, &format!("{ex}\\RunMRU")).iter().filter(|v| v.name != "MRUList").enumerate() {
        if v.kind == REG_SZ {
            let s = utf16_bytes(&v.data);
            let s = s.trim_end_matches("\\1").to_string();
            if import_one(store, &s, "run", rank) {
                n += 1;
            }
        }
    }

    // Explorer address bar: url1..url25
    for v in read_values(HKEY_CURRENT_USER, &format!("{ex}\\TypedPaths")) {
        if v.kind == REG_SZ {
            let rank: usize = v.name.trim_start_matches("url").parse().unwrap_or(25);
            let s = utf16_bytes(&v.data);
            if import_one(store, &s, "address", rank) {
                n += 1;
            }
        }
    }
    n
}

fn import_one(store: &Store, q: &str, source: &str, rank: usize) -> bool {
    let q = q.trim();
    if q.chars().count() < 2 {
        return false;
    }
    if store.has_history(q) {
        return false;
    }
    // older MRU entries look older, so new Glare searches outrank them over time
    let when = crate::search::store::now() - (rank as i64 + 1) * 3600;
    store.add_history(q, source, Some(when), 1.0);
    true
}
