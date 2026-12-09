//! Files and folders by name and contents from the Windows Search index (WinRT storage queries
//! with "only use indexer"), typed paths browsed directly, and Windows' Recent items.

use super::util::*;
use crate::search::engine::Provider;
use crate::search::result::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows::core::HSTRING;
use windows::Storage::Search::*;
use windows::Storage::StorageFolder;

pub struct FilesProvider {
    excluded: Vec<String>,
    max: usize,
    roots: Vec<String>,
}

impl FilesProvider {
    pub fn new(excluded: Vec<String>, max: usize) -> Arc<FilesProvider> {
        let mut roots = vec![home_dir()];
        roots.extend(fixed_drives_except_system());
        Arc::new(FilesProvider { excluded: excluded.into_iter().map(|s| s.to_lowercase()).collect(), max, roots })
    }
}

fn fixed_drives_except_system() -> Vec<String> {
    use windows::Win32::Storage::FileSystem::*;
    let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_uppercase();
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        if format!("{letter}:") == sys {
            continue;
        }
        if unsafe { GetDriveTypeW(&HSTRING::from(root.as_str())) } == 3 {
            // DRIVE_FIXED
            out.push(root);
        }
    }
    out
}

pub fn category_for(path: &str, is_dir: bool) -> Category {
    if is_dir {
        return Category::Folders;
    }
    let ext = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "heic" | "heif" | "tif" | "tiff" | "svg" | "ico" | "raw" | "cr2" | "nef" | "avif" => Category::Images,
        "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" | "flv" => Category::Videos,
        "mp3" | "flac" | "wav" | "m4a" | "aac" | "ogg" | "opus" | "wma" => Category::Music,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "rtf" | "odt" | "ods" | "odp" | "csv" | "epub" | "json" | "xml"
        | "html" | "htm" | "rs" | "cs" | "py" | "js" | "ts" | "kt" | "java" | "c" | "cpp" | "h" | "ps1" | "bat" | "cmd" | "toml" | "yaml" | "yml"
        | "ini" | "log" | "sql" => Category::Documents,
        _ => Category::OtherFiles,
    }
}

pub fn file_result(path: &str, name: &str, is_dir: bool, score: f64, note: &str) -> SearchResult {
    let dir = std::path::Path::new(path).parent().map(|p| short_home(&p.to_string_lossy())).unwrap_or_default();
    let sub = if note.is_empty() { dir } else { format!("{note} · {dir}") };
    let stem = std::path::Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or(name).to_string();
    let mut r = SearchResult::new(format!("file:{}", path.to_lowercase()), name, category_for(path, is_dir))
        .sub(sub)
        .score(score)
        .icon(Icon::Shell(path.to_string()))
        .action(Action::Open(path.to_string()))
        .copy(path)
        .reveal(path)
        .completion(stem)
        .preview(if is_dir { Preview::Folder { path: path.to_string() } } else { Preview::File { path: path.to_string() } });
    if path.to_lowercase().ends_with(".exe") {
        r.prewarm = Some(path.to_string());
    }
    r
}

impl Provider for FilesProvider {
    fn name(&self) -> &'static str {
        "files"
    }
    fn slow(&self) -> bool {
        true
    }
    fn accepts(&self, q: &Query) -> bool {
        q.text.chars().count() >= 2
            && matches!(q.filter, Filter::None | Filter::Files)
            && matches!(q.prefix.as_deref(), None | Some("files") | Some("docs") | Some("pics") | Some("images") | Some("music") | Some("videos") | Some("folders"))
    }

    fn search(&self, q: &Query, cancel: &AtomicBool) -> Vec<SearchResult> {
        if let Some(v) = browse_path(&q.text) {
            return v;
        }
        let focused = q.prefix.is_some() || q.filter == Filter::Files;
        let max = if focused { 60 } else { self.max };
        // AQS: the index matches names and contents; kind: narrows by prefix
        let kind = match q.prefix.as_deref() {
            Some("docs") => " kind:document",
            Some("pics") | Some("images") => " kind:picture",
            Some("music") => " kind:music",
            Some("videos") => " kind:video",
            _ => "",
        };
        let filter = format!("{}{}", q.text, kind);
        let mut out: Vec<SearchResult> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let folders_only = q.prefix.as_deref() == Some("folders");

        for root in &self.roots {
            if cancel.load(Ordering::Relaxed) {
                return out;
            }
            let Ok(folder) = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(root.as_str())).and_then(|op| op.join()) else { continue };
            let Ok(opts) = QueryOptions::new() else { continue };
            let _ = opts.SetFolderDepth(FolderDepth::Deep);
            let _ = opts.SetIndexerOption(IndexerOption::OnlyUseIndexer);
            if opts.SetUserSearchFilter(&HSTRING::from(filter.as_str())).is_err() {
                continue;
            }
            // folders
            if let Ok(fq) = folder.CreateFolderQueryWithOptions(&opts) {
                if let Ok(list) = fq.GetFoldersAsyncDefaultStartAndCount().and_then(|op| op.join()) {
                    for f in list.into_iter().take(max) {
                        let (Ok(p), Ok(n)) = (f.Path(), f.Name()) else { continue };
                        self.push(&mut out, &mut seen, q, &p.to_string(), &n.to_string(), true);
                    }
                }
            }
            if folders_only || cancel.load(Ordering::Relaxed) {
                continue;
            }
            if let Ok(fq) = folder.CreateFileQueryWithOptions(&opts) {
                if let Ok(list) = fq.GetFilesAsync(0, max as u32).and_then(|op| op.join()) {
                    for f in list {
                        let (Ok(p), Ok(n)) = (f.Path(), f.Name()) else { continue };
                        self.push(&mut out, &mut seen, q, &p.to_string(), &n.to_string(), false);
                    }
                }
            }
        }
        out
    }
}

impl FilesProvider {
    fn push(&self, out: &mut Vec<SearchResult>, seen: &mut std::collections::HashSet<String>, q: &Query, path: &str, name: &str, dir: bool) {
        let pl = path.to_lowercase();
        if !seen.insert(pl.clone()) {
            return;
        }
        if !q.text.contains('\\') && self.excluded.iter().any(|x| pl.contains(x.as_str())) {
            return;
        }
        if pl.ends_with(".lnk") || pl.ends_with(".url") {
            return; // apps/shortcuts are covered elsewhere
        }
        let s = q.score(name);
        let (score, note) = if s > 0.0 { (s, "") } else { (0.33, "contains match") };
        out.push(file_result(path, name, dir, score, note));
    }
}

/// Typed paths (C:\..., %appdata%, ~\...) list their contents directly, indexed or not.
fn browse_path(text: &str) -> Option<Vec<SearchResult>> {
    let mut t = text.trim().trim_matches('"').to_string();
    if let Some(rest) = t.strip_prefix('~') {
        t = format!("{}{}", home_dir(), rest);
    }
    t = expand_env(&t);
    let b = t.as_bytes();
    let looks = (b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic()) || t.starts_with("\\\\");
    if !looks {
        return None;
    }
    let p = std::path::Path::new(&t);
    let mut out = Vec::new();
    if p.is_file() {
        out.push(file_result(&t, &p.file_name()?.to_string_lossy(), false, 1.0, ""));
        return Some(out);
    }
    let (dir, part) = if p.is_dir() && (t.ends_with('\\') || t.ends_with('/')) {
        (t.clone(), String::new())
    } else {
        if p.is_dir() {
            let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or(t.clone());
            out.push(file_result(&t, &name, true, 1.0, ""));
        }
        (
            p.parent().map(|x| x.to_string_lossy().to_string()).unwrap_or(t.clone()),
            p.file_name().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default(),
        )
    };
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten().take(400) {
            let name = e.file_name().to_string_lossy().to_string();
            if !part.is_empty() && !name.to_lowercase().starts_with(&part) {
                continue;
            }
            let is_dir = e.file_type().map(|f| f.is_dir()).unwrap_or(false);
            let n = out.len() as f64;
            out.push(file_result(&e.path().to_string_lossy(), &name, is_dir, 0.9 - n * 0.001, ""));
            if out.len() >= 40 {
                break;
            }
        }
    }
    Some(out)
}

// ------------------------------------------------------------------ Windows "Recent" items

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct RecentEntry {
    stem: String,
    lnk: String,
    #[serde(skip)]
    norm: String,
}

fn prepare_recent(mut list: Vec<RecentEntry>) -> Vec<RecentEntry> {
    for r in &mut list {
        r.norm = crate::search::matcher::normalize(&r.stem);
    }
    list
}

fn scan_recent(dir: &str) -> Vec<RecentEntry> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut items: Vec<(std::time::SystemTime, String, String)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let stem = name.strip_suffix(".lnk")?.to_string();
            let t = e.metadata().ok()?.modified().ok()?;
            Some((t, stem, e.path().to_string_lossy().to_string()))
        })
        .collect();
    items.sort_by(|a, b| b.0.cmp(&a.0));
    items
        .into_iter()
        .take(400)
        .map(|(_, stem, lnk)| RecentEntry { stem, lnk, norm: String::new() })
        .collect()
}

/// Files you opened recently anywhere in Windows (the Recent folder), cached in memory and
/// refreshed in the background (never touching disk on the search hot path).
pub struct RecentProvider {
    dir: String,
    entries: parking_lot::RwLock<Arc<Vec<RecentEntry>>>,
    loaded: parking_lot::RwLock<Option<std::time::Instant>>,
    loading: AtomicBool,
    snap: AtomicBool,
}

impl RecentProvider {
    pub fn new() -> Arc<RecentProvider> {
        let p = Self::deferred();
        p.load_snapshot();
        p.refresh_if_stale(std::time::Duration::ZERO);
        p
    }

    /// Quiet Start: nothing read from disk until `load_snapshot` / the warm-up.
    pub fn deferred() -> Arc<RecentProvider> {
        let dir = format!("{}\\Microsoft\\Windows\\Recent", std::env::var("APPDATA").unwrap_or_default());
        Arc::new(RecentProvider {
            dir,
            entries: parking_lot::RwLock::new(Arc::new(Vec::new())),
            loaded: parking_lot::RwLock::new(None),
            loading: AtomicBool::new(false),
            snap: AtomicBool::new(false),
        })
    }

    /// Load the Boot Snapshot once.
    pub fn load_snapshot(&self) {
        if self.snap.swap(true, Ordering::SeqCst) || self.loaded.read().is_some() {
            return;
        }
        let cached = super::index::load_cache::<Vec<RecentEntry>>("recent-cache").map(prepare_recent).unwrap_or_default();
        if self.loaded.read().is_none() {
            *self.entries.write() = Arc::new(cached);
        }
    }

    /// Rescan now on the calling thread (the warm-up thread).
    pub fn refresh_blocking(&self) {
        if self.loading.swap(true, Ordering::SeqCst) {
            return;
        }
        self.refresh_body();
    }

    fn refresh_body(&self) {
        let list = scan_recent(&self.dir);
        super::index::save_cache("recent-cache", &list);
        let list = prepare_recent(list);
        *self.entries.write() = Arc::new(list);
        *self.loaded.write() = Some(std::time::Instant::now());
        self.snap.store(true, Ordering::SeqCst);
        self.loading.store(false, Ordering::SeqCst);
    }

    pub fn refresh_if_stale(self: &Arc<Self>, max_age: std::time::Duration) {
        if let Some(t) = *self.loaded.read() {
            if t.elapsed() < max_age {
                return;
            }
        }
        if self.loading.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("glare-recent".into()).spawn(move || {
            lower_thread_io_priority();
            me.refresh_body();
        });
        if spawned.is_err() {
            self.loading.store(false, Ordering::SeqCst);
        }
    }
}

impl Provider for RecentProvider {
    fn name(&self) -> &'static str {
        "recent"
    }
    fn accepts(&self, q: &Query) -> bool {
        q.text.chars().count() >= 2 && matches!(q.filter, Filter::None | Filter::Files) && q.prefix.is_none()
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let entries = self.entries.read().clone();
        let mut out = Vec::new();
        for (i, e) in entries.iter().enumerate() {
            let s = q.score_pre(&e.stem, &e.norm);
            if s < 0.6 {
                continue;
            }
            let recency = 0.08 * (1.0 - i as f64 / 400.0);
            let is_dir = !e.stem.contains('.');
            let mut r = file_result(&e.lnk, &e.stem, is_dir, s + recency, "Recent");
            r.key = format!("recent:{}", e.stem.to_lowercase());
            r.reveal = None; // resolved at run time
            out.push(r);
            if out.len() >= 6 {
                break;
            }
        }
        out
    }
}
