//! Every app in Start's "All apps" (Win32 + Store), enumerated from shell:AppsFolder.
//! Persisted as a Boot Snapshot (`apps-cache`) so apps are searchable immediately at startup,
//! then refreshed silently in the background on EcoQoS.

use super::index::{load_cache, save_cache};
use super::util::*;
use crate::search::engine::{app_from_key, Provider};
use crate::search::matcher::normalize;
use crate::search::result::*;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::UI::Shell::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppEntry {
    pub name: String,
    /// AUMID or (known-folder) path, exactly as shell:AppsFolder knows it
    pub parsing: String,
    pub exe: Option<String>,
    pub key: String,
    #[serde(skip)]
    pub norm: String,
    #[serde(skip)]
    pub stem: Option<(String, String)>,
}

fn prepare(mut list: Vec<AppEntry>) -> Vec<AppEntry> {
    for a in &mut list {
        a.norm = normalize(&a.name);
        a.stem = a
            .exe
            .as_deref()
            .and_then(|e| std::path::Path::new(e).file_stem())
            .and_then(|s| s.to_str())
            .map(|s| (s.to_string(), normalize(s)));
    }
    list
}

pub struct AppsProvider {
    apps: RwLock<Arc<Vec<AppEntry>>>,
    loaded: RwLock<Option<Instant>>,
    ready: AtomicBool,
    loading: AtomicBool,
    snap: AtomicBool,
}

impl AppsProvider {
    pub fn new() -> Arc<AppsProvider> {
        let p = Self::deferred();
        p.load_snapshot();
        p
    }

    /// Quiet Start: nothing read from disk until `load_snapshot` (first open or warm-up).
    pub fn deferred() -> Arc<AppsProvider> {
        Arc::new(AppsProvider {
            apps: RwLock::new(Arc::new(Vec::new())),
            loaded: RwLock::new(None),
            ready: AtomicBool::new(false),
            loading: AtomicBool::new(false),
            snap: AtomicBool::new(false),
        })
    }

    /// Load the Boot Snapshot once (skipped when a live enumeration already finished).
    pub fn load_snapshot(&self) {
        if self.snap.swap(true, Ordering::SeqCst) || self.loaded.read().is_some() {
            return;
        }
        let cached = load_cache::<Vec<AppEntry>>("apps-cache").map(prepare).unwrap_or_default();
        if !cached.is_empty() && self.loaded.read().is_none() {
            *self.apps.write() = Arc::new(cached);
            self.ready.store(true, Ordering::Release);
        }
    }

    /// Enumerate now on the calling thread (the warm-up thread). False if one is already running.
    pub fn refresh_blocking(&self) -> bool {
        if self.loading.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.refresh_body();
        true
    }

    fn refresh_body(&self) {
        if let Some(list) = enumerate() {
            save_cache("apps-cache", &list);
            let list = prepare(list);
            *self.apps.write() = Arc::new(list);
            *self.loaded.write() = Some(Instant::now());
        }
        self.snap.store(true, Ordering::SeqCst);
        self.ready.store(true, Ordering::Release);
        self.loading.store(false, Ordering::SeqCst);
    }

    pub fn apps(&self) -> Arc<Vec<AppEntry>> {
        self.apps.read().clone()
    }

    /// True once either a Boot Snapshot was loaded or the first live enumeration completed.
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    /// Re-enumerate in the background if older than `max_age`.
    pub fn refresh_if_stale(self: &Arc<Self>, max_age: Duration, on_done: impl FnOnce() + Send + 'static) {
        if let Some(t) = *self.loaded.read() {
            if t.elapsed() < max_age {
                return;
            }
        }
        if self.loading.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("glare-apps".into()).spawn(move || {
            com_init_sta();
            super::qos::background();
            me.refresh_body();
            on_done();
        });
        if spawned.is_err() {
            self.loading.store(false, Ordering::SeqCst);
            self.ready.store(true, Ordering::Release);
        }
    }

    pub fn find(&self, key: &str) -> Option<AppEntry> {
        self.apps.read().iter().find(|a| a.key == key).cloned()
    }
}

fn enumerate() -> Option<Vec<AppEntry>> {
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None).ok()?;
        let en: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems).ok()?;
        let mut out = Vec::with_capacity(256);
        let mut seen = std::collections::HashSet::new();
        loop {
            let mut items: [Option<IShellItem>; 32] = Default::default();
            let mut fetched = 0u32;
            if en.Next(&mut items, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            for item in items.iter().take(fetched as usize).flatten() {
                let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).map(|p| {
                    let s = from_wide(p);
                    windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
                    s
                });
                let parsing = item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).map(|p| {
                    let s = from_wide(p);
                    windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
                    s
                });
                let (Ok(name), Ok(parsing)) = (name, parsing) else { continue };
                if name.is_empty() || parsing.is_empty() || skip(&name, &parsing) {
                    continue;
                }
                if !seen.insert(format!("{name}|{parsing}")) {
                    continue;
                }
                let exe = resolve_known_path(&parsing).filter(|p| p.to_lowercase().ends_with(".exe") && std::path::Path::new(p).exists());
                out.push(AppEntry { key: format!("app:{}", parsing.to_lowercase()), name, parsing, exe, norm: String::new(), stem: None });
            }
        }
        out.sort_by_key(|a| a.name.to_lowercase());
        Some(out)
    }
}

fn skip(name: &str, parsing: &str) -> bool {
    let n = name.to_lowercase();
    let p = parsing.to_lowercase();
    n.contains("uninstall")
        || n.starts_with("readme")
        || n.ends_with(" help")
        || n.ends_with(" website")
        || p.ends_with(".url")
        || p.ends_with(".chm")
        || p.ends_with(".txt")
        || p.ends_with(".pdf")
        || p.ends_with(".html")
}

impl Provider for AppsProvider {
    fn name(&self) -> &'static str {
        "apps"
    }
    fn accepts(&self, q: &Query) -> bool {
        matches!(q.filter, Filter::None | Filter::Apps) && matches!(q.prefix.as_deref(), None | Some("apps"))
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let apps = self.apps();
        let mut out = Vec::new();
        if q.is_empty() {
            if q.prefix.is_some() || q.filter == Filter::Apps {
                for a in apps.iter() {
                    out.push(make(a, 0.5));
                }
            }
            return out;
        }
        for a in apps.iter() {
            let mut s = q.score_pre(&a.name, &a.norm);
            if s <= 0.0 {
                // "wt" -> Windows Terminal (wt.exe), "code" -> code.exe
                if let Some((stem, stem_norm)) = &a.stem {
                    s = q.score_pre(stem, stem_norm) * 0.85;
                }
            }
            if s > 0.0 {
                out.push(make(a, s));
            }
        }
        out
    }
}

fn make(a: &AppEntry, score: f64) -> SearchResult {
    let mut r = app_from_key(&a.key, &a.name, a.exe.as_deref()).expect("app key");
    // keep original case for launching
    r.action = Action::LaunchApp { parsing: a.parsing.clone(), exe: a.exe.clone() };
    r.icon = Icon::Shell(format!("shell:AppsFolder\\{}", a.parsing));
    r.score = score;
    r.subtitle = a.exe.as_deref().map(short_home).unwrap_or_else(|| "App".into());
    r
}
