//! `command:` — every command runs in a fresh PowerShell (pwsh 7 if installed), output streamed back.
//! Glare remembers the working folder between commands, so `cd` works across runs.

use super::util::*;
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_APP_OUTPUT: u32 = WM_APP + 7;
const CWD_MARK: &str = "__GLARE_CWD__=";
const NO_WINDOW: u32 = 0x0800_0000;

pub enum Out {
    Text(u64, String),
    Status(u64, String),
    Done(u64, String),
}

/// Sends streamed output to the UI thread.
#[derive(Clone)]
pub struct Sink {
    pub tx: Sender<Out>,
    pub hwnd: isize,
    pub gen: u64,
}

impl Sink {
    fn post(&self) {
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd as _)), WM_APP_OUTPUT, WPARAM(0), LPARAM(0));
        }
    }
    pub fn text(&self, s: impl Into<String>) {
        let _ = self.tx.send(Out::Text(self.gen, s.into()));
        self.post();
    }
    pub fn status(&self, s: impl Into<String>) {
        let _ = self.tx.send(Out::Status(self.gen, s.into()));
        self.post();
    }
    pub fn done(&self, s: impl Into<String>) {
        let _ = self.tx.send(Out::Done(self.gen, s.into()));
        self.post();
    }
}

/// pwsh 7 when installed (or chosen), else Windows PowerShell — Behaviour → Tools & keys.
pub fn shell_exe() -> &'static str {
    static HAS_PWSH: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let has = *HAS_PWSH.get_or_init(|| {
        std::env::var("PATH").unwrap_or_default().split(';').any(|d| std::path::Path::new(d).join("pwsh.exe").exists())
            || std::path::Path::new(r"C:\Program Files\PowerShell\7\pwsh.exe").exists()
    });
    match crate::switches::with(|s| s.powershell.clone()).as_str() {
        "windows" => "powershell.exe",
        "pwsh" if has => "pwsh.exe",
        _ if has => "pwsh.exe",
        _ => "powershell.exe",
    }
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

fn encoded(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    base64(&bytes)
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub struct Runner {
    pub cwd: Mutex<String>,
    child: Mutex<Option<Child>>,
}

impl Runner {
    pub fn new() -> Arc<Runner> {
        Arc::new(Runner { cwd: Mutex::new(home_dir()), child: Mutex::new(None) })
    }

    pub fn running(&self) -> bool {
        self.child.lock().as_mut().map(|c| matches!(c.try_wait(), Ok(None))).unwrap_or(false)
    }

    pub fn stop(&self) {
        if let Some(mut c) = self.child.lock().take() {
            // kill the whole tree (the command may have started children)
            let _ = Command::new("taskkill.exe").args(["/T", "/F", "/PID", &c.id().to_string()]).creation_flags(NO_WINDOW).status();
            let _ = c.kill();
        }
    }

    /// Run inline, streaming output to `sink`.
    pub fn run(self: &Arc<Self>, cmd: &str, sink: Sink) {
        self.stop();
        let cwd = self.cwd.lock().clone();
        let script = format!(
            "[Console]::OutputEncoding=[Text.Encoding]::UTF8; $ProgressPreference='SilentlyContinue'; \
             Set-Location -LiteralPath {cwd}; \
             try {{ . {{ {cmd} }} 2>&1 | Out-String -Stream -Width 160 }} catch {{ $_ | Out-String -Stream }} \
             ''; '{mark}' + (Get-Location).ProviderPath",
            cwd = ps_quote(&cwd),
            mark = CWD_MARK,
        );
        // a tool installed a minute ago is found (decision 164)
        super::environ::refresh();
        let child = Command::new(shell_exe())
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encoded(&script)])
            .current_dir(&cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(NO_WINDOW)
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                sink.done(format!("Couldn't start {}: {e}", shell_exe()));
                return;
            }
        };
        sink.status(format!("Running in {} · {} · Esc stops", short_home(&cwd), shell_exe().trim_end_matches(".exe")));
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        *self.child.lock() = Some(child);
        let me = self.clone();
        let s2 = sink.clone();
        if let Some(err) = stderr {
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    s2.text(format!("{line}\n"));
                }
            });
        }
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            if let Some(out) = stdout {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if let Some(dir) = line.strip_prefix(CWD_MARK) {
                        *me.cwd.lock() = dir.trim().to_string();
                        continue;
                    }
                    sink.text(format!("{line}\n"));
                }
            }
            let code = me.child.lock().as_mut().and_then(|c| c.wait().ok()).and_then(|s| s.code());
            me.child.lock().take();
            let cwd = me.cwd.lock().clone();
            sink.done(match code {
                Some(0) => format!("Done in {:.1} s · {}", started.elapsed().as_secs_f32(), short_home(&cwd)),
                Some(c) => format!("Exited with code {c} · {}", short_home(&cwd)),
                None => "Stopped".to_string(),
            });
        });
    }

    /// Ctrl+Enter: open in a real terminal that stays open.
    pub fn run_in_terminal(&self, cmd: &str, admin: bool) {
        let cwd = self.cwd.lock().clone();
        let script = format!("Set-Location -LiteralPath {}; {}", ps_quote(&cwd), cmd);
        let args = format!("-NoLogo -NoExit -ExecutionPolicy Bypass -EncodedCommand {}", encoded(&script));
        if !admin {
            if let Some(wt) = which_wt() {
                shell_open(&wt, Some(&format!("-d \"{}\" {} {}", cwd, shell_exe(), args)), None);
                return;
            }
        }
        shell_open(shell_exe(), Some(&args), if admin { Some("runas") } else { None });
    }
}

fn which_wt() -> Option<String> {
    let p = format!("{}\\Microsoft\\WindowsApps\\wt.exe", std::env::var("LOCALAPPDATA").ok()?);
    std::path::Path::new(&p).exists().then_some(p)
}
