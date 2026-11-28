//! Tiny HTTP(S) client on WinHTTP: uses Windows' own TLS and proxy settings, adds nothing to the exe.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

pub struct Response {
    pub status: u32,
    pub body: Vec<u8>,
}

struct H(*mut core::ffi::c_void);
impl Drop for H {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// Generic request. `on_chunk` receives body bytes as they arrive; return false to stop.
pub fn request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout_ms: i32,
    on_chunk: &mut dyn FnMut(&[u8]) -> bool,
) -> Result<u32, String> {
    unsafe {
        let wurl: Vec<u16> = url.encode_utf16().collect();
        let mut host = vec![0u16; 256];
        let mut path = vec![0u16; 4096];
        let mut uc = URL_COMPONENTS {
            dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
            lpszHostName: windows::core::PWSTR(host.as_mut_ptr()),
            dwHostNameLength: host.len() as u32,
            lpszUrlPath: windows::core::PWSTR(path.as_mut_ptr()),
            dwUrlPathLength: path.len() as u32,
            ..Default::default()
        };
        let mut extra = vec![0u16; 4096];
        uc.lpszExtraInfo = windows::core::PWSTR(extra.as_mut_ptr());
        uc.dwExtraInfoLength = extra.len() as u32;
        WinHttpCrackUrl(&wurl, 0, &mut uc).map_err(|e| format!("bad url: {e}"))?;
        let host_s = String::from_utf16_lossy(&host[..uc.dwHostNameLength as usize]);
        let path_s = format!(
            "{}{}",
            String::from_utf16_lossy(&path[..uc.dwUrlPathLength as usize]),
            String::from_utf16_lossy(&extra[..uc.dwExtraInfoLength as usize])
        );
        let secure = uc.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS;

        let session = H(WinHttpOpen(&HSTRING::from("Glare/0.1"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err("WinHttpOpen failed".into());
        }
        let _ = WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);
        let conn = H(WinHttpConnect(session.0, &HSTRING::from(host_s), uc.nPort, 0));
        if conn.0.is_null() {
            return Err(format!("can't reach {url}"));
        }
        let req = H(WinHttpOpenRequest(
            conn.0,
            &HSTRING::from(method),
            &HSTRING::from(path_s),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null_mut(),
            if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) },
        ));
        if req.0.is_null() {
            return Err("WinHttpOpenRequest failed".into());
        }
        let mut hdr = String::from("User-Agent: Glare/0.1 (+https://github.com/OctoPas647/glare)\r\n");
        for (k, v) in headers {
            hdr.push_str(&format!("{k}: {v}\r\n"));
        }
        let whdr: Vec<u16> = hdr.encode_utf16().collect();
        let (bptr, blen) = match body {
            Some(b) => (Some(b.as_ptr() as *const core::ffi::c_void), b.len() as u32),
            None => (None, 0),
        };
        WinHttpSendRequest(req.0, Some(&whdr), bptr, blen, blen, 0).map_err(|e| format!("send: {e}"))?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(|e| format!("no response: {e}"))?;

        let mut status = 0u32;
        let mut len = 4u32;
        let _ = WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut _ as _),
            &mut len,
            std::ptr::null_mut(),
        );
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(req.0, &mut avail).is_err() || avail == 0 {
                break;
            }
            let want = (avail as usize).min(buf.len());
            let mut read = 0u32;
            if WinHttpReadData(req.0, buf.as_mut_ptr() as _, want as u32, &mut read).is_err() || read == 0 {
                break;
            }
            if !on_chunk(&buf[..read as usize]) {
                break;
            }
        }
        Ok(status)
    }
}

pub fn get(url: &str, timeout_ms: i32) -> Result<Response, String> {
    let mut body = Vec::new();
    let status = request("GET", url, &[("Accept", "application/json")], None, timeout_ms, &mut |c| {
        body.extend_from_slice(c);
        body.len() < 64 * 1024 * 1024
    })?;
    Ok(Response { status, body })
}

pub fn get_json(url: &str, timeout_ms: i32) -> Option<serde_json::Value> {
    let r = get(url, timeout_ms).ok()?;
    if r.status != 200 {
        return None;
    }
    serde_json::from_slice(&r.body).ok()
}

pub fn download(url: &str, to: &std::path::Path) -> Result<(), String> {
    let r = get(url, 60_000)?;
    if r.status != 200 || r.body.len() < 100_000 {
        return Err(format!("download failed (HTTP {})", r.status));
    }
    std::fs::write(to, r.body).map_err(|e| e.to_string())
}
