//! Prewarm: read an app's files into Windows' file cache (standby memory) so it launches faster.
//! Standby memory is handed back the moment anything else needs it, so this costs no "real" RAM.
//! Runs on one background thread at the lowest I/O priority.

use crossbeam_channel::{unbounded, Sender};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const MAX_BYTES_PER_APP: u64 = 96 * 1024 * 1024;
const COOLDOWN: Duration = Duration::from_secs(15 * 60);

static TX: OnceLock<Sender<String>> = OnceLock::new();
static DONE: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

pub fn start() {
    let (tx, rx) = unbounded::<String>();
    if TX.set(tx).is_err() {
        return;
    }
    std::thread::Builder::new()
        .name("glare-prewarm".into())
        .spawn(move || {
            super::util::lower_thread_io_priority();
            for exe in rx {
                warm(&exe);
            }
        })
        .ok();
}

/// Prewarm on the calling thread (the warm-up thread, decision 152); same switch + cooldown.
pub fn warm_now(exe: &str) {
    if claim(exe) {
        warm(exe);
    }
}

/// True when `exe` may be warmed now (switch on, not warmed in the last 15 minutes).
fn claim(exe: &str) -> bool {
    if !crate::switches::with(|s| s.prewarm) {
        return false;
    }
    let key = exe.to_lowercase();
    let done = DONE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut d = done.lock();
    if let Some(t) = d.get(&key) {
        if t.elapsed() < COOLDOWN {
            return false;
        }
    }
    d.insert(key, Instant::now());
    true
}

/// Queue an exe for prewarming (ignored if warmed in the last 15 minutes).
pub fn request(exe: &str) {
    if !claim(exe) {
        return;
    }
    if let Some(tx) = TX.get() {
        let _ = tx.send(exe.to_string());
    }
}

fn warm(exe: &str) {
    let p = Path::new(exe);
    let Some(dir) = p.parent() else { return };
    let mut budget = MAX_BYTES_PER_APP;
    // the exe first, then the DLLs/paks next to it (largest payoff for app start)
    read_file(p, &mut budget);
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    n.ends_with(".dll") || n.ends_with(".pak") || n.ends_with(".dat") || n.ends_with(".bin") || n.ends_with(".asar")
                })
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    files.sort_by_key(|f| std::fs::metadata(f).map(|m| m.len()).unwrap_or(0));
    for f in files {
        if budget == 0 {
            break;
        }
        read_file(&f, &mut budget);
    }
    // Electron-style apps keep their code in resources\
    let res = dir.join("resources");
    if res.is_dir() {
        if let Ok(rd) = std::fs::read_dir(&res) {
            for e in rd.flatten() {
                if budget == 0 {
                    break;
                }
                if e.file_name().to_string_lossy().ends_with(".asar") {
                    read_file(&e.path(), &mut budget);
                }
            }
        }
    }
}

fn read_file(p: &Path, budget: &mut u64) {
    let Ok(mut f) = std::fs::File::open(p) else { return };
    let mut buf = vec![0u8; 1 << 20];
    while *budget > 0 {
        match f.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => *budget = budget.saturating_sub(n as u64),
        }
    }
}
