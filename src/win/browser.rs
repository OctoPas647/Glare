//! Bookmarks and history from Chrome, Brave, Vivaldi, Opera (+GX) and Firefox. Read from a temporary
//! copy (browsers keep the files locked), refreshed every 30 minutes in the background, never uploaded.

use super::index::{load_cache, save_cache};
use crate::search::engine::Provider;
use crate::search::matcher::normalize;
use crate::search::result::*;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    title: String,
    url: String,
    visits: u32,
    last: i64,
    bookmark: bool,
    browser: String,
    #[serde(skip)]
    title_norm: String,
    #[serde(skip)]
    host_str: String,
    #[serde(skip)]
    host_norm: String,
}

fn prepare(mut entries: Vec<Entry>) -> Vec<Entry> {
    for e in &mut entries {
        e.title_norm = if e.title.is_empty() { String::new() } else { normalize(&e.title) };
        let h = host(&e.url).to_string();
        e.host_norm = normalize(&h);
        e.host_str = h;
    }
    entries
}

pub struct BrowserProvider {
    entries: RwLock<Arc<Vec<Entry>>>,
    loaded: RwLock<Option<Instant>>,
    loading: AtomicBool,
    snap: AtomicBool,
}

impl BrowserProvider {
    pub fn new() -> Arc<BrowserProvider> {
        let p = Self::deferred();
        p.load_snapshot();
        p.refresh_if_stale();
        p
    }

    /// Quiet Start: nothing read from disk until `load_snapshot` / the warm-up.
    pub fn deferred() -> Arc<BrowserProvider> {
        Arc::new(BrowserProvider { entries: RwLock::new(Arc::new(Vec::new())), loaded: RwLock::new(None), loading: AtomicBool::new(false), snap: AtomicBool::new(false) })
    }

    /// Load the Boot Snapshot once.
    pub fn load_snapshot(&self) {
        if self.snap.swap(true, std::sync::atomic::Ordering::SeqCst) || self.loaded.read().is_some() {
            return;
        }
        let cached = load_cache::<Vec<Entry>>("browser-cache").map(prepare).unwrap_or_default();
        if self.loaded.read().is_none() {
            *self.entries.write() = Arc::new(cached);
        }
    }

    /// Reload now on the calling thread (the warm-up thread).
    pub fn refresh_blocking(&self) {
        if self.loading.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        self.refresh_body();
    }

    fn refresh_body(&self) {
        let v = load_all();
        save_cache("browser-cache", &v);
        let v = prepare(v);
        *self.entries.write() = Arc::new(v);
        *self.loaded.write() = Some(Instant::now());
        self.snap.store(true, std::sync::atomic::Ordering::SeqCst);
        self.loading.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn count(&self) -> usize {
        self.entries.read().len()
    }

    pub fn refresh_if_stale(self: &Arc<Self>) {
        let every = Duration::from_secs(crate::switches::with(|s| s.browser_refresh_min.max(1)) as u64 * 60);
        if self.loaded.read().map(|t| t.elapsed() < every).unwrap_or(false) {
            return;
        }
        self.refresh_now();
    }

    pub fn refresh_now(self: &Arc<Self>) {
        if self.loading.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("glare-browsers".into()).spawn(move || {
            super::util::lower_thread_io_priority();
            me.refresh_body();
        });
        if spawned.is_err() {
            self.loading.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Blocking load (self-test).
    pub fn load_now(&self) {
        *self.entries.write() = Arc::new(prepare(load_all()));
    }
}

fn chromium_roots() -> Vec<(&'static str, PathBuf)> {
    let local = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default());
    let roaming = PathBuf::from(std::env::var("APPDATA").unwrap_or_default());
    vec![
        ("Chrome", local.join("Google\\Chrome\\User Data")),
        ("Brave", local.join("BraveSoftware\\Brave-Browser\\User Data")),
        ("Vivaldi", local.join("Vivaldi\\User Data")),
        ("Opera", roaming.join("Opera Software\\Opera Stable")),
        ("Opera GX", roaming.join("Opera Software\\Opera GX Stable")),
    ]
}

/// Profile folders: "Default", "Profile 1", ... (Opera keeps files in the root).
fn profiles(root: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if root.join("History").exists() || root.join("Bookmarks").exists() {
        v.push(root.to_path_buf());
    }
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if (n == "Default" || n.starts_with("Profile ")) && e.path().is_dir() {
                v.push(e.path());
            }
        }
    }
    v
}

fn temp_copy(src: &Path, tag: &str) -> Option<PathBuf> {
    let dir = std::env::temp_dir().join("glare-browser");
    let _ = std::fs::create_dir_all(&dir);
    let dst = dir.join(format!("{tag}.sqlite"));
    std::fs::copy(src, &dst).ok()?;
    for ext in ["-wal", "-shm"] {
        let s = PathBuf::from(format!("{}{ext}", src.to_string_lossy()));
        let d = PathBuf::from(format!("{}{ext}", dst.to_string_lossy()));
        let _ = std::fs::remove_file(&d);
        if s.exists() {
            let _ = std::fs::copy(&s, &d);
        }
    }
    Some(dst)
}

fn load_all() -> Vec<Entry> {
    let mut all = Vec::new();
    for (name, root) in chromium_roots() {
        for (i, prof) in profiles(&root).into_iter().enumerate() {
            chromium_bookmarks(name, &prof.join("Bookmarks"), &mut all);
            if let Some(db) = temp_copy(&prof.join("History"), &format!("{}-{i}", name.replace(' ', ""))) {
                chromium_history(name, &db, &mut all);
                let _ = std::fs::remove_file(&db);
            }
        }
    }
    let ff = PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("Mozilla\\Firefox\\Profiles");
    if let Ok(rd) = std::fs::read_dir(&ff) {
        for (i, e) in rd.flatten().enumerate() {
            let places = e.path().join("places.sqlite");
            if let Some(db) = temp_copy(&places, &format!("firefox-{i}")) {
                firefox(&db, &mut all);
                let _ = std::fs::remove_file(&db);
            }
        }
    }
    // keep RAM small: bookmarks + the 4000 most visited/recent pages, one entry per URL
    all.sort_by(|a, b| b.bookmark.cmp(&a.bookmark).then(b.visits.cmp(&a.visits)).then(b.last.cmp(&a.last)));
    let mut seen = std::collections::HashSet::new();
    all.retain(|e| seen.insert(e.url.clone()));
    let bookmarks = all.iter().filter(|e| e.bookmark).count();
    all.truncate(bookmarks + 4000);
    all
}

fn chromium_bookmarks(browser: &'static str, file: &Path, out: &mut Vec<Entry>) {
    let Ok(s) = std::fs::read_to_string(file) else { return };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) else { return };
    fn walk(v: &serde_json::Value, browser: &'static str, out: &mut Vec<Entry>) {
        if v["type"] == "url" {
            if let (Some(t), Some(u)) = (v["name"].as_str(), v["url"].as_str()) {
                out.push(Entry { title: t.to_string(), url: u.to_string(), visits: 0, last: 0, bookmark: true, browser: browser.to_string(), title_norm: String::new(), host_str: String::new(), host_norm: String::new() });
            }
        }
        if let Some(children) = v["children"].as_array() {
            for c in children {
                walk(c, browser, out);
            }
        }
    }
    if let Some(roots) = v["roots"].as_object() {
        for r in roots.values() {
            walk(r, browser, out);
        }
    }
}

fn chromium_history(browser: &'static str, db: &Path, out: &mut Vec<Entry>) {
    let Ok(c) = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else { return };
    let Ok(mut st) = c.prepare("SELECT url, title, visit_count, last_visit_time FROM urls WHERE hidden=0 ORDER BY visit_count DESC, last_visit_time DESC LIMIT 5000") else { return };
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?)));
    if let Ok(rows) = rows {
        for (url, title, visits, t) in rows.flatten() {
            // Chrome time: microseconds since 1601
            let last = t / 1_000_000 - 11_644_473_600;
            out.push(Entry { title: title.unwrap_or_default(), url, visits: visits as u32, last, bookmark: false, browser: browser.to_string(), title_norm: String::new(), host_str: String::new(), host_norm: String::new() });
        }
    }
}

fn firefox(db: &Path, out: &mut Vec<Entry>) {
    let Ok(c) = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else { return };
    if let Ok(mut st) = c.prepare("SELECT p.url, b.title FROM moz_bookmarks b JOIN moz_places p ON p.id=b.fk WHERE b.type=1") {
        if let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))) {
            for (url, title) in rows.flatten() {
                out.push(Entry { title: title.unwrap_or_default(), url, visits: 0, last: 0, bookmark: true, browser: "Firefox".into(), title_norm: String::new(), host_str: String::new(), host_norm: String::new() });
            }
        }
    }
    if let Ok(mut st) = c.prepare("SELECT url, title, visit_count, last_visit_date FROM moz_places WHERE visit_count>0 AND hidden=0 ORDER BY frecency DESC LIMIT 5000") {
        if let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, i64>(2)?, r.get::<_, Option<i64>>(3)?))) {
            for (url, title, visits, t) in rows.flatten() {
                out.push(Entry { title: title.unwrap_or_default(), url, visits: visits as u32, last: t.unwrap_or(0) / 1_000_000, bookmark: false, browser: "Firefox".into(), title_norm: String::new(), host_str: String::new(), host_norm: String::new() });
            }
        }
    };
}

fn host(url: &str) -> &str {
    let s = url.split("://").nth(1).unwrap_or(url);
    let h = s.split('/').next().unwrap_or(s);
    h.strip_prefix("www.").unwrap_or(h)
}

impl Provider for BrowserProvider {
    fn name(&self) -> &'static str {
        "browser"
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None && matches!(q.prefix.as_deref(), None | Some("web")) && q.text.chars().count() >= 2
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let entries = self.entries.read().clone();
        let off = crate::switches::with(|s| s.off_browsers.clone());
        let mut hits: Vec<(f64, &Entry)> = Vec::new();
        for e in entries.iter().filter(|e| !off.contains(e.browser.as_str())) {
            let mut s = if e.title.is_empty() { 0.0 } else { q.score_pre(&e.title, &e.title_norm) };
            let hs = q.score_pre(&e.host_str, &e.host_norm) * 0.95;
            s = s.max(hs);
            if s < 0.6 {
                continue;
            }
            s += if e.bookmark { 0.05 } else { 0.0 } + 0.02 * (1.0 + e.visits as f64).log10();
            hits.push((s * 0.92, e)); // apps/settings with the same name stay above
        }
        hits.sort_by(|a, b| b.0.total_cmp(&a.0));
        hits.into_iter()
            .take(6)
            .map(|(s, e)| {
                let title = if e.title.is_empty() { e.host_str.clone() } else { e.title.clone() };
                SearchResult::new(format!("url:{}", e.url), title, Category::Browser)
                    .sub(format!("{} · {} · {}", if e.bookmark { "Bookmark" } else { "History" }, e.browser, e.host_str))
                    .score(s)
                    .icon(Icon::Glyph(if e.bookmark { '\u{E734}' } else { '\u{E774}' }))
                    .action(Action::Run { target: e.url.clone(), args: None })
                    .copy(e.url.clone())
                    .completion(e.host_str.clone())
            })
            .collect()
    }
}
