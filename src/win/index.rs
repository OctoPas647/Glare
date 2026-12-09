//! Local Index (ADR 0007):
//! 1. Boot Snapshot disk helpers (`load_cache` / `save_cache` under `%LOCALAPPDATA%\Glare\cache`)
//!    so fast providers (apps, settings, recent, browsers, programs, terminal) are usable at t = 0.
//! 2. Lightweight Local File Index (`LocalIndexProvider`): indexes file & folder names across the
//!    user's main folders (+ configured extra folders) ONCE at program startup on EcoQoS, persisted
//!    to disk and bounded in memory (auto-skipped on Lite / ≤ 4 GB RAM PCs to preserve ADR 0003).

use super::files::{category_for, file_result};
use super::util::*;
use crate::config;
use crate::search::engine::Provider;
use crate::search::matcher::normalize;
use crate::search::result::*;
use parking_lot::RwLock;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Hard cap so the Local File Index stays flat & modest in RAM (~3-5 MB).
pub const MAX_INDEXED_FILES: usize = 25_000;
const MAX_DEPTH: usize = 5;
const CACHE_VERSION: u32 = 1;

pub fn cache_dir() -> PathBuf {
    config::data_dir().join("cache")
}

#[derive(Serialize, Deserialize)]
struct Envelope<T> {
    v: u32,
    data: T,
}

/// Load a Boot Snapshot JSON file from `%LOCALAPPDATA%\Glare\cache\<name>.json`.
pub fn load_cache<T: DeserializeOwned>(name: &str) -> Option<T> {
    let path = cache_dir().join(format!("{name}.json"));
    let s = std::fs::read_to_string(path).ok()?;
    let env: Envelope<T> = serde_json::from_str(&s).ok()?;
    (env.v == CACHE_VERSION).then_some(env.data)
}

/// Save a Boot Snapshot JSON file atomically (temp file + rename) so a crash mid-write never
/// corrupts the snapshot.
pub fn save_cache<T: Serialize>(name: &str, data: &T) {
    let dir = cache_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let env = Envelope { v: CACHE_VERSION, data };
    let Ok(bytes) = serde_json::to_vec(&env) else { return };
    let tmp = dir.join(format!("{name}.tmp"));
    let dst = dir.join(format!("{name}.json"));
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::remove_file(&dst);
        if std::fs::rename(&tmp, &dst).is_err() {
            let _ = std::fs::write(&dst, serde_json::to_vec(&env).unwrap_or_default());
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

/// Physical RAM check used to respect ADR 0003: skip the Local File Index on ≤ 4 GB machines.
pub fn low_ram_pc() -> bool {
    use windows::Win32::System::SystemInformation::*;
    let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe {
        if GlobalMemoryStatusEx(&mut m).is_ok() {
            return (m.ullTotalPhys as f64 / 1_073_741_824.0) <= 4.1;
        }
    }
    false
}

#[derive(Clone, Serialize, Deserialize)]
pub struct IndexedFile {
    pub name: String,
    pub norm: String,
    pub path: String,
    pub folder: bool,
    pub depth: u8,
}

pub struct LocalIndexProvider {
    entries: RwLock<Arc<Vec<IndexedFile>>>,
    max: usize,
    low_ram: bool,
    building: AtomicBool,
    snap: AtomicBool,
}

impl LocalIndexProvider {
    pub fn new(max: usize) -> Arc<LocalIndexProvider> {
        let p = Self::deferred(max);
        p.load_snapshot();
        p
    }

    /// Quiet Start: nothing read from disk until `load_snapshot` / the warm-up.
    pub fn deferred(max: usize) -> Arc<LocalIndexProvider> {
        Arc::new(LocalIndexProvider { entries: RwLock::new(Arc::new(Vec::new())), max, low_ram: low_ram_pc(), building: AtomicBool::new(false), snap: AtomicBool::new(false) })
    }

    /// Load the Boot Snapshot once.
    pub fn load_snapshot(&self) {
        if self.snap.swap(true, Ordering::SeqCst) || self.low_ram || !crate::switches::with(|s| s.local_index) {
            return;
        }
        let list = load_cache::<Vec<IndexedFile>>("files-index").unwrap_or_default();
        if !self.building.load(Ordering::SeqCst) && self.entries.read().is_empty() {
            *self.entries.write() = Arc::new(list);
        }
    }

    /// Crawl now on the calling thread (the warm-up thread). Returns the item count, or None
    /// when the index is off, the PC is low on RAM or a build is already running.
    pub fn build_blocking(&self, excluded: Vec<String>, extra_paths: Vec<String>) -> Option<usize> {
        if self.low_ram || !crate::switches::with(|s| s.local_index) {
            self.clear();
            return None;
        }
        if self.building.swap(true, Ordering::SeqCst) {
            return None;
        }
        let roots = default_roots(&extra_paths);
        let ex: Vec<String> = excluded.into_iter().map(|s| s.to_lowercase()).collect();
        let list = crawl_roots(&roots, &ex);
        let n = list.len();
        save_cache("files-index", &list);
        *self.entries.write() = Arc::new(list);
        self.snap.store(true, Ordering::SeqCst);
        self.building.store(false, Ordering::SeqCst);
        Some(n)
    }

    pub fn count(&self) -> usize {
        self.entries.read().len()
    }

    pub fn clear(&self) {
        *self.entries.write() = Arc::new(Vec::new());
    }

    /// Build/refresh the Local File Index once in the background on EcoQoS.
    /// Called once at program startup and on manual "Rebuild local index now".
    pub fn build_once(
        self: &Arc<Self>,
        excluded: Vec<String>,
        extra_paths: Vec<String>,
        on_done: impl FnOnce(usize) + Send + 'static,
    ) {
        if self.low_ram || !crate::switches::with(|s| s.local_index) {
            self.clear();
            return;
        }
        if self.building.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let res = std::thread::Builder::new().name("glare-index".into()).spawn(move || {
            lower_thread_io_priority();
            let roots = default_roots(&extra_paths);
            let ex: Vec<String> = excluded.into_iter().map(|s| s.to_lowercase()).collect();
            let list = crawl_roots(&roots, &ex);
            let n = list.len();
            save_cache("files-index", &list);
            *me.entries.write() = Arc::new(list);
            me.building.store(false, Ordering::SeqCst);
            on_done(n);
        });
        if res.is_err() {
            self.building.store(false, Ordering::SeqCst);
        }
    }
}

/// Main user folders (Desktop, Documents, Downloads, Pictures, Music, Videos) + user-configured extra roots.
fn default_roots(extra: &[String]) -> Vec<PathBuf> {
    const GUIDS: &[&str] = &[
        "{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}", // Desktop
        "{FDD39AD0-238F-46AF-ADB4-6C85480369C7}", // Documents
        "{374DE290-123F-4565-9164-39C4925E467B}", // Downloads
        "{33E28130-4E1E-4676-835A-98395C3BC3BB}", // Pictures
        "{4BD8D571-6D19-48D3-BE97-422220080E43}", // Music
        "{18989B1D-99B5-455B-841C-AB7C74E4DDFC}", // Videos
    ];
    let mut roots = Vec::new();
    let mut seen = HashSet::new();
    let push_root = |roots: &mut Vec<PathBuf>, seen: &mut HashSet<String>, p: PathBuf| {
        if p.is_dir() {
            let k = p.to_string_lossy().to_lowercase();
            if seen.insert(k) {
                roots.push(p);
            }
        }
    };
    for g in GUIDS {
        if let Some(p) = known_folder(g) {
            push_root(&mut roots, &mut seen, PathBuf::from(p));
        }
    }
    if roots.is_empty() {
        let home = PathBuf::from(home_dir());
        for sub in ["Desktop", "Documents", "Downloads", "Pictures", "Music", "Videos"] {
            push_root(&mut roots, &mut seen, home.join(sub));
        }
    }
    for raw in extra {
        let expanded = expand_env(raw.trim().trim_matches('"'));
        let expanded = if let Some(rest) = expanded.strip_prefix('~') {
            format!("{}{}", home_dir(), rest)
        } else {
            expanded
        };
        if !expanded.is_empty() {
            push_root(&mut roots, &mut seen, PathBuf::from(expanded));
        }
    }
    roots
}

fn crawl_roots(roots: &[PathBuf], excluded: &[String]) -> Vec<IndexedFile> {
    let mut out = Vec::with_capacity(4096);
    let mut seen = HashSet::with_capacity(4096);
    let mut queue = std::collections::VecDeque::new();
    for r in roots {
        queue.push_back((r.clone(), 0usize));
    }
    while let Some((dir, depth)) = queue.pop_front() {
        if out.len() >= MAX_INDEXED_FILES {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            if out.len() >= MAX_INDEXED_FILES {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.is_empty() || name.starts_with('.') || name.eq_ignore_ascii_case("desktop.ini") || name.eq_ignore_ascii_case("thumbs.db") {
                continue;
            }
            let Ok(ft) = entry.file_type() else { continue };
            // Skip symlinks/junctions to prevent cycles or duplicating huge subtrees
            if ft.is_symlink() {
                continue;
            }
            let is_dir = ft.is_dir();
            if is_dir && matches!(name.to_lowercase().as_str(), "node_modules" | ".git" | "target" | "__pycache__" | ".venv" | "venv" | "$recycle.bin" | "obj" | "bin") {
                continue;
            }
            let path_buf = entry.path();
            let path = path_buf.to_string_lossy().to_string();
            let pl = path.to_lowercase();
            if pl.ends_with(".lnk") || pl.ends_with(".url") || pl.ends_with(".tmp") {
                continue;
            }
            if excluded.iter().any(|x| pl.contains(x.as_str())) {
                continue;
            }
            if !seen.insert(pl) {
                continue;
            }
            let norm = normalize(&name);
            let d = path.matches('\\').count().min(255) as u8;
            out.push(IndexedFile { name, norm, path, folder: is_dir, depth: d });
            if is_dir && depth + 1 < MAX_DEPTH {
                queue.push_back((path_buf, depth + 1));
            }
        }
    }
    out
}

fn matches_prefix(prefix: Option<&str>, path: &str, folder: bool) -> bool {
    match prefix {
        Some("folders") => folder,
        Some("docs") => !folder && category_for(path, false) == Category::Documents,
        Some("pics") | Some("images") => !folder && category_for(path, false) == Category::Images,
        Some("music") => !folder && category_for(path, false) == Category::Music,
        Some("videos") => !folder && category_for(path, false) == Category::Videos,
        _ => true,
    }
}

impl Provider for LocalIndexProvider {
    fn name(&self) -> &'static str {
        "local-index"
    }
    fn accepts(&self, q: &Query) -> bool {
        !self.low_ram
            && crate::switches::with(|s| s.local_index)
            && q.text.chars().count() >= 2
            && !q.text.contains('\\')
            && matches!(q.filter, Filter::None | Filter::Files)
            && matches!(
                q.prefix.as_deref(),
                None | Some("files") | Some("folders") | Some("docs") | Some("pics") | Some("images") | Some("music") | Some("videos")
            )
    }
    fn search(&self, q: &Query, cancel: &AtomicBool) -> Vec<SearchResult> {
        let entries = self.entries.read().clone();
        if entries.is_empty() {
            return Vec::new();
        }
        let focused = q.prefix.is_some() || q.filter == Filter::Files;
        let limit = if focused { 60 } else { self.max };
        let mut hits: Vec<(f64, &IndexedFile)> = Vec::new();
        for (i, f) in entries.iter().enumerate() {
            if (i & 511) == 0 && cancel.load(Ordering::Relaxed) {
                return Vec::new();
            }
            if !matches_prefix(q.prefix.as_deref(), &f.path, f.folder) {
                continue;
            }
            let s = q.score_pre(&f.name, &f.norm);
            if s < 0.35 {
                continue;
            }
            let score = (s * 0.9 - f.depth as f64 * 0.004).max(0.05);
            hits.push((score, f));
        }
        hits.sort_by(|a, b| b.0.total_cmp(&a.0));
        hits.into_iter()
            .take(limit)
            .map(|(score, f)| file_result(&f.path, &f.name, f.folder, score, ""))
            .collect()
    }
}

/// Remove any path from the on-disk cache (used if desired) — keeping helper for clean module API.
pub fn cache_file_exists(name: &str) -> bool {
    Path::new(&cache_dir().join(format!("{name}.json"))).exists()
}
