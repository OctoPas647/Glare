//! Update check against GitHub Releases (OctoPas647/glare). Notifies; installing is one click.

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
    let v = http::get_json("https://api.github.com/repos/OctoPas647/glare/releases/latest", 8000)?;
    if v["prerelease"].as_bool().unwrap_or(false) {
        return None;
    }
    let tag = v["tag_name"].as_str()?;
    let build = tag.rsplit('.').next()?.parse::<u32>().ok()?;
    let url = v["assets"].as_array()?.iter().find(|a| a["name"].as_str().map(|n| n.eq_ignore_ascii_case("Glare.exe")).unwrap_or(false))?["browser_download_url"]
        .as_str()?
        .to_string();
    (BUILD != 0 && build > BUILD).then(|| Update { build, name: v["name"].as_str().unwrap_or(tag).to_string(), url })
}

/// Download, then swap the exe after this process exits and start the new one.
pub fn install(u: &Update) -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("Glare-{}.exe", u.build));
    http::download(&u.url, &tmp)?;
    let target = installed_exe();
    let pid = std::process::id();
    let script = format!(
        "Wait-Process -Id {pid} -Timeout 20 -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 300; \
         Copy-Item -LiteralPath '{src}' -Destination '{dst}' -Force; Remove-Item -LiteralPath '{src}' -ErrorAction SilentlyContinue; \
         Start-Process -FilePath '{dst}'",
        src = tmp.to_string_lossy().replace('\'', "''"),
        dst = target.to_string_lossy().replace('\'', "''"),
    );
    use std::os::windows::process::CommandExt;
    std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-ExecutionPolicy", "Bypass", "-Command", &script])
        .creation_flags(0x0800_0000 | 0x0000_0008) // no window, detached
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
