//! Fresh Environment: what Glare starts gets today's PATH and variables, like from the Start menu
//! (decision 164).
//!
//! A program inherits the environment of whatever started it, and Windows never updates a running
//! program's copy. Explorer rebuilds its own when a variable changes; Glare kept the one from
//! sign-in, so a PATH entry added later was missing in every app it opened. `refresh` asks Windows
//! for the environment a new sign-in would get (machine + user + session variables, PATH merged)
//! and puts it into Glare's own process, which the started program then inherits.

use parking_lot::Mutex;
use std::collections::HashMap;
use std::ffi::{c_void, OsStr, OsString};
use std::os::windows::ffi::OsStringExt;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{TOKEN_DUPLICATE, TOKEN_QUERY};
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock, SetEnvironmentVariableW};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// lower-case name (Windows ignores case) -> (name, value)
type Vars = HashMap<String, (OsString, OsString)>;

/// What Windows gave last time: only a variable that came from there is removed when it's gone.
static LAST: Mutex<Option<Vars>> = Mutex::new(None);

/// Bring this process's environment up to date. About a millisecond; any thread. False = Windows
/// didn't answer and the old environment stays.
pub fn refresh() -> bool {
    // held for the whole update, so an older answer never overwrites a newer one
    let mut last = LAST.lock();
    let Some(fresh) = from_windows() else { return false };
    // never swap a working environment for a broken one
    if !fresh.contains_key("path") || !fresh.contains_key("systemroot") {
        return false;
    }
    let now = collect(std::env::vars_os());
    for (name, value) in changes(&now, &fresh, last.as_ref()) {
        let n = HSTRING::from(name.as_os_str());
        unsafe {
            let _ = match value {
                Some(v) => SetEnvironmentVariableW(&n, &HSTRING::from(v.as_os_str())),
                None => SetEnvironmentVariableW(&n, PCWSTR::null()),
            };
        }
    }
    *last = Some(fresh);
    true
}

fn collect(vars: impl Iterator<Item = (OsString, OsString)>) -> Vars {
    vars.filter_map(|(n, v)| {
        let key = n.to_string_lossy().to_lowercase();
        // "=C:=C:\dir": cmd's hidden current-directory entries
        (!key.is_empty() && !key.starts_with('=')).then_some((key, (n, v)))
    })
    .collect()
}

/// Some(value) = set, None = remove. Variables Windows never gave (set by whatever started Glare)
/// stay as they are.
fn changes(now: &Vars, fresh: &Vars, last: Option<&Vars>) -> Vec<(OsString, Option<OsString>)> {
    let set = fresh.iter().filter(|(k, (_, v))| now.get(*k).map(|(_, old)| old != v).unwrap_or(true)).map(|(_, (n, v))| (n.clone(), Some(v.clone())));
    let gone = last.into_iter().flatten().filter(|(k, _)| !fresh.contains_key(*k) && now.contains_key(*k)).map(|(_, (n, _))| (n.clone(), None));
    set.chain(gone).collect()
}

fn from_windows() -> Option<Vars> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &mut token).ok()?;
        let mut block: *mut c_void = std::ptr::null_mut();
        // false = don't mix in this process's own (old) variables
        let made = CreateEnvironmentBlock(&mut block, Some(token), false);
        let _ = CloseHandle(token);
        made.ok()?;
        if block.is_null() {
            return None;
        }
        // NAME=value\0NAME=value\0\0
        let mut p = block as *const u16;
        let mut vars = Vec::with_capacity(64);
        while *p != 0 {
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            if let Some(pair) = split(std::slice::from_raw_parts(p, n)) {
                vars.push(pair);
            }
            p = p.add(n + 1);
        }
        let _ = DestroyEnvironmentBlock(block);
        Some(collect(vars.into_iter()))
    }
}

fn split(entry: &[u16]) -> Option<(OsString, OsString)> {
    // from 1: a leading '=' belongs to the name
    let eq = entry.iter().skip(1).position(|&c| c == '=' as u16)? + 1;
    Some((OsString::from_wide(&entry[..eq]), OsString::from_wide(&entry[eq + 1..])))
}

/// Is `dir` in this process's PATH? (self-test)
pub fn path_has(dir: &str) -> bool {
    std::env::var_os("PATH").map(|p| std::env::split_paths(&p).any(|d| d.as_os_str().eq_ignore_ascii_case(OsStr::new(dir)))).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(v: &[(&str, &str)]) -> Vars {
        collect(v.iter().map(|(a, b)| (OsString::from(a), OsString::from(b))))
    }

    fn sorted(mut v: Vec<(OsString, Option<OsString>)>) -> Vec<(String, Option<String>)> {
        v.sort();
        v.into_iter().map(|(n, v)| (n.into_string().unwrap(), v.map(|v| v.into_string().unwrap()))).collect()
    }

    #[test]
    fn new_and_changed_variables_are_set() {
        let now = vars(&[("Path", r"C:\Windows"), ("TEMP", r"C:\T")]);
        let fresh = vars(&[("PATH", r"C:\Windows;C:\new"), ("TEMP", r"C:\T"), ("JAVA_HOME", r"C:\jdk")]);
        assert_eq!(sorted(changes(&now, &fresh, None)), [("JAVA_HOME".into(), Some(r"C:\jdk".into())), ("PATH".into(), Some(r"C:\Windows;C:\new".into()))]);
    }

    #[test]
    fn only_variables_windows_gave_before_are_removed() {
        let now = vars(&[("OLD", "1"), ("MINE", "2"), ("TEMP", "t")]);
        let last = vars(&[("OLD", "1"), ("TEMP", "t")]);
        let fresh = vars(&[("TEMP", "t")]);
        assert_eq!(sorted(changes(&now, &fresh, Some(&last))), [("OLD".into(), None)]);
        assert!(changes(&now, &fresh, None).is_empty());
    }

    #[test]
    fn entries_split_at_the_first_equals_sign_after_the_name() {
        let w = |s: &str| split(&s.encode_utf16().collect::<Vec<_>>());
        assert_eq!(w("A=b=c"), Some(("A".into(), "b=c".into())));
        assert_eq!(w(r"=C:=C:\x"), Some(("=C:".into(), r"C:\x".into())));
        assert_eq!(w("nothing"), None);
        assert!(vars(&[("=C:", r"C:\x")]).is_empty());
    }

    #[test]
    fn windows_answers_with_a_usable_environment() {
        assert!(refresh());
        assert!(std::env::var("PATH").unwrap().to_lowercase().contains("system32"));
    }
}
