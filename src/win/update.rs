//! Update check against GitHub Releases (OctoPas647/glare). Installs by itself when Glare is idle
//! (switch "Install updates automatically") or with one click; the swap is a rename, no script.

use super::http;
use super::install::installed_exe;

pub const BUILD: u32 = match option_env!("GLARE_BUILD") {
    Some(s) => parse_u32(s),
    None => 0,
};

const fn parse_u32(s: &str) -> u32 {
    let b = s.as_bytes();
    let mut i = 0;
    let mut n = 0u32;
    while i < b.len() {
        if b[i] >= b'0' && b[i] <= b'9' {
            n = n * 10 + (b[i] - b'0') as u32;
        }
        i += 1;
    }
    n
}

#[derive(Clone, Debug)]
pub struct Update {
    pub build: u32,
    pub name: String,
    pub url: String,
    /// the asset's exact size in bytes, as GitHub reports it (0 = unknown)
    pub size: u64,
}

/// "0.2" from Cargo.toml's version
fn major_minor() -> &'static str {
    let v = env!("CARGO_PKG_VERSION");
    match v.match_indices('.').nth(1) {
        Some((i, _)) => &v[..i],
        None => v,
    }
}

pub fn version() -> String {
    if BUILD == 0 {
        format!("{} (dev)", major_minor())
    } else {
        format!("{}.{BUILD}", major_minor())
    }
}

/// Newest non-prerelease build, if newer than this one.
pub fn check() -> Option<Update> {
    latest().filter(|u| BUILD != 0 && u.build > BUILD)
}

/// Newest non-prerelease build, whatever this one is.
pub fn latest() -> Option<Update> {
    let v = http::get_json("https://api.github.com/repos/OctoPas647/glare/releases/latest", 8000)?;
    if v["prerelease"].as_bool().unwrap_or(false) {
        return None;
    }
    let tag = v["tag_name"].as_str()?;
    let build = tag.rsplit('.').next()?.parse::<u32>().ok()?;
    let asset = v["assets"].as_array()?.iter().find(|a| a["name"].as_str().map(|n| n.eq_ignore_ascii_case("Glare.exe")).unwrap_or(false))?;
    let url = asset["browser_download_url"].as_str()?.to_string();
    let size = asset["size"].as_u64().unwrap_or(0);
    Some(Update { build, name: v["name"].as_str().unwrap_or(tag).to_string(), url, size })
}

fn sibling(name: &str) -> std::path::PathBuf {
    installed_exe().with_file_name(name)
}

/// `Glare.old.exe`: the previous version, renamed aside during an update.
pub fn old_exe() -> std::path::PathBuf {
    sibling("Glare.old.exe")
}

/// Download the update next to the installed exe, check it, and swap it in by renaming
/// (decision 155): `Glare.exe` → `Glare.old.exe`, `Glare.new.exe` → `Glare.exe`. Windows lets a
/// running exe be renamed, so nothing has to wait for Glare to exit and there is no script.
/// Any failure puts the names back. Returns the path to start (the new `Glare.exe`).
pub fn install(u: &Update, log: &dyn Fn(&str)) -> Result<std::path::PathBuf, String> {
    let target = installed_exe();
    let dir = target.parent().ok_or("no install folder")?.to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    let new = sibling("Glare.new.exe");
    let old = old_exe();
    log(&format!("update: downloading {} ({} bytes) to {}", u.name, u.size, new.display()));
    download_checked(&u.url, &new, u.size)?;
    log("update: download checked (size + exe header)");

    // a leftover from the last update; if it's still locked the rename below says so
    let _ = std::fs::remove_file(&old);
    let had_target = target.exists();
    if had_target {
        if let Err(e) = std::fs::rename(&target, &old) {
            let _ = std::fs::remove_file(&new);
            return Err(format!("couldn't move the current Glare.exe aside: {e}"));
        }
    }
    if let Err(e) = std::fs::rename(&new, &target) {
        if had_target {
            let _ = std::fs::rename(&old, &target);
        }
        let _ = std::fs::remove_file(&new);
        return Err(format!("couldn't put the new Glare.exe in place: {e}"));
    }
    log(&format!("update: swapped in {} (previous kept as {})", target.display(), old.display()));
    Ok(target)
}

/// Self-test: download the newest release the way an update does (to a temp file, deleted after).
pub fn test_download() -> Result<String, String> {
    let u = latest().ok_or("no release found")?;
    let tmp = std::env::temp_dir().join(format!("glare-update-test-{}.exe", std::process::id()));
    let t = std::time::Instant::now();
    let r = download_checked(&u.url, &tmp, u.size);
    let _ = std::fs::remove_file(&tmp);
    r.map(|()| format!("{}: {} bytes in {:?}, size + exe header checked", u.name, u.size, t.elapsed()))
}

/// Undo `install` (the new exe wouldn't start): the previous version goes back in place.
pub fn rollback() -> bool {
    let (target, old) = (installed_exe(), old_exe());
    if !old.exists() {
        return false;
    }
    let bad = sibling("Glare.failed.exe");
    let _ = std::fs::remove_file(&bad);
    let _ = std::fs::rename(&target, &bad);
    std::fs::rename(&old, &target).is_ok()
}

/// Delete `Glare.old.exe` after a successful update (the old process may need a moment to exit).
pub fn remove_old() {
    let old = old_exe();
    for _ in 0..20 {
        if !old.exists() || std::fs::remove_file(&old).is_ok() {
            let _ = std::fs::remove_file(sibling("Glare.failed.exe"));
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// Stream the exe to disk; it counts only if it arrived whole (GitHub's exact size when known)
/// and is a Windows program (MZ … PE header).
fn download_checked(url: &str, to: &std::path::Path, size: u64) -> Result<(), String> {
    use std::io::Write;
    let mut f = std::fs::File::create(to).map_err(|e| format!("can't write {}: {e}", to.display()))?;
    let mut got = 0u64;
    let mut werr = None;
    let status = http::request("GET", url, &[("Accept", "application/octet-stream")], None, 60_000, &mut |c| {
        got += c.len() as u64;
        match f.write_all(c) {
            Ok(()) => got < 256 * 1024 * 1024,
            Err(e) => {
                werr = Some(e.to_string());
                false
            }
        }
    });
    let flushed = f.flush().and_then(|_| f.sync_all());
    drop(f);
    let fail = |msg: String| {
        let _ = std::fs::remove_file(to);
        Err(msg)
    };
    let status = match status {
        Ok(s) => s,
        Err(e) => return fail(format!("download failed: {e}")),
    };
    if let Some(e) = werr {
        return fail(format!("couldn't save the download: {e}"));
    }
    if let Err(e) = flushed {
        return fail(format!("couldn't save the download: {e}"));
    }
    if status != 200 {
        return fail(format!("download failed (HTTP {status})"));
    }
    if (size > 0 && got != size) || got < 100_000 {
        return fail(format!("download incomplete ({got} of {size} bytes)"));
    }
    if !is_exe(to) {
        return fail("the download isn't a Windows program".into());
    }
    Ok(())
}

fn is_exe(p: &std::path::Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(p) else { return false };
    let mut head = [0u8; 64];
    if f.read_exact(&mut head).is_err() || &head[..2] != b"MZ" {
        return false;
    }
    let pe = u32::from_le_bytes([head[60], head[61], head[62], head[63]]) as u64;
    let mut sig = [0u8; 4];
    f.seek(SeekFrom::Start(pe)).is_ok() && f.read_exact(&mut sig).is_ok() && &sig == b"PE\0\0"
}
