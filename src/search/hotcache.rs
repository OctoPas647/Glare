//! Hot Query Cache: preloads local ranked results (plus ghost completion & inline answers) for the
//! user's most frequent queries and prefixes so typing them hits RAM in < 1 ms.
//! Never preloads network answers (preserves Decision #24) and skips time-sensitive/dynamic queries.

use super::complete;
use super::engine::Engine;
use super::extra::is_secret_query;
use super::result::*;
use super::store::Store;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub const MAX_HOT_QUERIES: usize = 96;

#[derive(Clone)]
pub struct HotEntry {
    pub results: Vec<SearchResult>,
    pub ghost: Option<String>,
    pub inline: Option<String>,
    pub norm: String,
    pub has_slow: bool,
}

pub struct HotCache {
    map: RwLock<HashMap<(Filter, String), HotEntry>>,
}

impl HotCache {
    pub fn new() -> Arc<HotCache> {
        Arc::new(HotCache { map: RwLock::new(HashMap::new()) })
    }

    /// Look up a cached fast-pass result. Returns None when Hot Query Cache is switched off,
    /// the query isn't cacheable, or it isn't warmed yet.
    pub fn get(&self, raw: &str, filter: Filter) -> Option<HotEntry> {
        if !crate::switches::with(|s| s.hot_cache) {
            return None;
        }
        let key = cache_key(raw)?;
        self.map.read().get(&(filter, key)).cloned()
    }

    pub fn invalidate(&self) {
        self.map.write().clear();
    }

    pub fn len(&self) -> usize {
        self.map.read().len()
    }

    /// Precompute ranked fast-pass results for `queries` and store them atomically.
    /// Returns the top results across warmed queries so the UI can preload their icons and
    /// open-window targets.
    pub fn warm(&self, engine: &Engine, store: &Store, queries: &[String]) -> Vec<SearchResult> {
        if !crate::switches::with(|s| s.hot_cache) {
            self.map.write().clear();
            return Vec::new();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let mut next: HashMap<(Filter, String), HotEntry> = HashMap::with_capacity(queries.len());
        let mut preload = Vec::new();
        let mut seen_keys = std::collections::HashSet::new();

        for raw in queries.iter().take(MAX_HOT_QUERIES) {
            let Some(key) = cache_key(raw) else { continue };
            if next.contains_key(&(Filter::None, key.clone())) {
                continue;
            }
            let q = Query::parse(raw, Filter::None);
            if q.is_empty() || !is_cacheable(&q) {
                continue;
            }
            // one thread, the caller's (background) one: warming never wakes the high-priority
            // search helpers (decision 154); results are identical to the parallel pass
            let fast = engine.search(&q, false, &cancel);
            let results = engine.rank(&q, fast);
            let entry = build_entry(&q, raw, results, engine.has_slow(&q), store);
            for r in entry.results.iter().take(3) {
                if seen_keys.insert(r.key.clone()) {
                    preload.push(r.clone());
                }
            }
            next.insert((Filter::None, key), entry);
        }

        *self.map.write() = next;
        preload
    }

    /// Insert or refresh a single query entry (e.g. right after a search completes if it's hot).
    pub fn put(&self, raw: &str, filter: Filter, entry: HotEntry) {
        if !crate::switches::with(|s| s.hot_cache) {
            return;
        }
        let Some(key) = cache_key(raw) else { return };
        let mut g = self.map.write();
        if g.len() >= MAX_HOT_QUERIES * 2 && !g.contains_key(&(filter, key.clone())) {
            return;
        }
        g.insert((filter, key), entry);
    }
}

pub fn build_entry(q: &Query, raw: &str, results: Vec<SearchResult>, has_slow: bool, store: &Store) -> HotEntry {
    let top = results.first().and_then(|r| r.completion.clone());
    let ghost = if q.prefix.is_some() {
        if q.text.is_empty() {
            None
        } else {
            complete::complete(raw.trim_start(), None, store)
        }
    } else if q.text.is_empty() || !raw.trim_end().ends_with(q.text.as_str()) || raw.ends_with(' ') {
        None
    } else {
        complete::complete(&q.text, top.as_deref(), store)
    };
    let inline = results.first().filter(|r| r.category == Category::Answer).map(|r| {
        if r.title.starts_with(|c: char| c.is_alphabetic()) {
            format!("→ {}", r.title)
        } else {
            format!("= {}", r.title)
        }
    });
    let ghost = if inline.is_some() { None } else { ghost };
    HotEntry { results, ghost, inline, norm: q.norm.clone(), has_slow }
}

fn cache_key(raw: &str) -> Option<String> {
    if raw.ends_with(' ') {
        return None; // trailing space changes ghost completion & verb parsing
    }
    let t = raw.trim();
    if t.is_empty() || t.len() > 80 || is_secret_query(t) {
        return None;
    }
    Some(t.to_lowercase())
}

/// Dynamic, time-sensitive, clipboard, or live-system queries should always run fresh.
pub fn is_cacheable(q: &Query) -> bool {
    if q.is_empty() || is_secret_query(&q.text) {
        return false;
    }
    if matches!(q.filter, Filter::Clipboard) {
        return false;
    }
    if matches!(q.prefix.as_deref(), Some("clip" | "command" | "ai" | "weather" | "define")) {
        return false;
    }
    let l = q.text.trim().to_lowercase();
    if l.contains('\\') || l.starts_with("http://") || l.starts_with("https://") {
        return false;
    }
    let dynamic_exact = [
        "uptime", "battery", "batt", "ip", "my ip", "top cpu", "top ram", "top memory", "wifi", "wi-fi",
        "startup", "bluetooth", "audio", "sound", "volume", "brightness", "power plan", "space", "disk space",
        "specs", "processes", "running apps", "reminders", "timers", "now", "week number",
    ];
    if dynamic_exact.contains(&l.as_str()) {
        return false;
    }
    for prefix in [
        "kill ", "close ", "quit ", "start ", "stop ", "restart ", "service ", "timer ", "remind ",
        "note ", "volume ", "brightness ", "uninstall ", "startup ", "now ", "days ", "how long ",
        "weather", "time in ", "define ",
    ] {
        if l.starts_with(prefix) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warms_caches_and_skips_dynamic_or_secret() {
        let store = Arc::new(Store::in_memory());
        let engine = Engine::new(store.clone());
        let hc = HotCache::new();
        let queries = vec![
            "2+2".into(),
            "uptime".into(),
            "openrouter key sk-or-v1-1234567890".into(),
        ];
        hc.warm(&engine, &store, &queries);
        assert_eq!(hc.len(), 1);
        let hit = hc.get("2+2", Filter::None).expect("cached math");
        assert_eq!(hit.results[0].title, "4");
        assert!(hc.get("uptime", Filter::None).is_none());
        assert!(hc.get("openrouter key sk-or-v1-1234567890", Filter::None).is_none());
        hc.invalidate();
        assert_eq!(hc.len(), 0);
    }
}
