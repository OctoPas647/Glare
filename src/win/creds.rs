//! Secrets (the OpenRouter API key) in Windows Credential Manager — encrypted for your Windows
//! account, never written to settings.json, history or logs.

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Security::Credentials::*;

pub const OPENROUTER: &str = "Glare/OpenRouter";

pub fn save(target: &str, secret: &str) -> Result<(), String> {
    let mut t: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let mut user: Vec<u16> = "Glare".encode_utf16().chain(std::iter::once(0)).collect();
    let mut blob = secret.as_bytes().to_vec();
    let c = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(t.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(user.as_mut_ptr()),
        ..Default::default()
    };
    let r = unsafe { CredWriteW(&c, 0) }.map_err(|e| e.to_string());
    blob.iter_mut().for_each(|b| *b = 0);
    r
}

pub fn load(target: &str) -> Option<String> {
    unsafe {
        let mut p: *mut CREDENTIALW = std::ptr::null_mut();
        CredReadW(&HSTRING::from(target), CRED_TYPE_GENERIC, None, &mut p).ok()?;
        if p.is_null() {
            return None;
        }
        let c = &*p;
        let s = String::from_utf8_lossy(std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize)).to_string();
        CredFree(p as _);
        Some(s).filter(|s| !s.is_empty())
    }
}

pub fn delete(target: &str) -> bool {
    unsafe { CredDeleteW(&HSTRING::from(target), CRED_TYPE_GENERIC, None).is_ok() }
}
