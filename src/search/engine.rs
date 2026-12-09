//! Runs providers, applies learning, picks the Top Hit and orders sections like Spotlight.

use super::datecalc;
use super::math;
use super::result::*;
use super::store::Store;
use super::units;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// A provider that panics this many times is switched off until Glare restarts.
pub const MAX_PROVIDER_FAILURES: u32 = 3;

pub trait Provider: Send + Sync {
    fn name(&self) -> &'static str;
    /// Slow providers (Windows index, network) run on a separate worker after a short debounce.
    fn slow(&self) -> bool {
        false
    }
    fn accepts(&self, q: &Query) -> bool;
    fn search(&self, q: &Query, cancel: &AtomicBool) -> Vec<SearchResult>;
}

pub struct Engine {
    pub store: Arc<Store>,
    providers: Vec<Arc<dyn Provider>>,
    /// panics per provider in this run (see `crate::catch`)
    failures: Arc<Mutex<HashMap<&'static str, u32>>>,
    /// helpers for the fast pass (decision 65); created on the first search, not at start
    /// (decision 154); None inside = one thread
    pool: std::sync::OnceLock<Option<super::pool::Pool>>,
    helpers: usize,
    /// runs first on every thread that searches (COM + QoS, set by the Windows layer)
    thread_init: Option<fn()>,
}

/// One provider's results. A panic inside it (a bug, odd data on this PC) costs only its results
/// for this search; after `MAX_PROVIDER_FAILURES` it is switched off for this run.
fn run_guarded(failures: &Mutex<HashMap<&'static str, u32>>, p: &Arc<dyn Provider>, q: &Query, cancel: &AtomicBool) -> Vec<SearchResult> {
    let name = p.name();
    if failures.lock().map(|f| f.get(name).copied().unwrap_or(0) >= MAX_PROVIDER_FAILURES).unwrap_or(false) {
        return Vec::new();
    }
    match crate::catch::guarded(name, || p.search(q, cancel)) {
        Some(v) => v,
        None => {
            if let Ok(mut f) = failures.lock() {
                *f.entry(name).or_insert(0) += 1;
            }
            Vec::new()
        }
    }
}

impl Engine {
    pub fn new(store: Arc<Store>) -> Engine {
        let mut e = Engine { store: store.clone(), providers: Vec::new(), failures: Arc::new(Mutex::new(HashMap::new())), pool: std::sync::OnceLock::new(), helpers: 0, thread_init: None };
        e.add(Arc::new(MathProvider { utc_offset: store.utc_offset() }));
        e.add(Arc::new(HistoryProvider { store }));
        e.add(Arc::new(WebProvider));
        e
    }

    pub fn add(&mut self, p: Arc<dyn Provider>) {
        self.providers.push(p);
    }

    /// Let the fast pass use `helpers` extra threads (0 = keep it on one thread). `init` runs first
    /// on each helper and on every slow-pass thread.
    /// The threads themselves start on the first `search_fast` (decision 154).
    pub fn use_threads(&mut self, helpers: usize, init: Option<fn()>) {
        self.thread_init = init;
        self.helpers = helpers;
        self.pool = std::sync::OnceLock::new();
    }

    fn pool(&self) -> Option<&super::pool::Pool> {
        self.pool.get_or_init(|| super::pool::Pool::new(self.helpers, self.thread_init)).as_ref()
    }

    /// How many helpers the fast pass uses (starts them if they haven't started yet).
    pub fn helper_threads(&self) -> usize {
        self.pool().map(|p| p.threads()).unwrap_or(0)
    }

    fn run(&self, p: &Arc<dyn Provider>, q: &Query, cancel: &AtomicBool) -> Vec<SearchResult> {
        run_guarded(&self.failures, p, q, cancel)
    }

    /// Providers that failed in this run and how often.
    pub fn failures(&self) -> Vec<(&'static str, u32)> {
        let mut v: Vec<_> = self.failures.lock().map(|f| f.iter().map(|(k, v)| (*k, *v)).collect()).unwrap_or_default();
        v.sort();
        v
    }

    pub fn has_slow(&self, q: &Query) -> bool {
        self.providers.iter().any(|p| p.slow() && p.accepts(q))
    }

    pub fn search(&self, q: &Query, slow: bool, cancel: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        // a typed API key goes nowhere but the "save key" row (no web search, no LLM, no network)
        if super::extra::is_secret_query(&q.text) {
            if !slow {
                for p in self.providers.iter().filter(|p| p.name() == "ai") {
                    out.extend(self.run(p, q, cancel));
                }
            }
            return out;
        }
        // sources switched off in the settings (decision 119)
        let off = crate::switches::with(|s| s.off_sources.clone());
        let on = |p: &Arc<dyn Provider>| !off.contains(p.name());
        // slow providers (index, Everything, network) wait on I/O: ask them all at once on PCs
        // with enough threads; on a dual-core they run one after another
        if slow && std::thread::available_parallelism().map(|n| n.get() >= 4).unwrap_or(false) {
            let ps: Vec<&Arc<dyn Provider>> = self.providers.iter().filter(|p| p.slow() && on(p) && p.accepts(q)).collect();
            if ps.len() > 1 {
                std::thread::scope(|s| {
                    let init = self.thread_init;
                    let hs: Vec<_> = ps
                        .iter()
                        .map(|p| {
                            s.spawn(move || {
                                if let Some(f) = init {
                                    f();
                                }
                                self.run(p, q, cancel)
                            })
                        })
                        .collect();
                    for h in hs {
                        if let Ok(v) = h.join() {
                            out.extend(v);
                        }
                    }
                });
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return Vec::new();
                }
                return out;
            }
        }
        for p in &self.providers {
            if p.slow() == slow && on(p) && p.accepts(q) {
                out.extend(self.run(p, q, cancel));
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return Vec::new();
                }
            }
        }
        out
    }

    /// The fast pass, spread over the helper threads when there are any: providers are dealt out
    /// round-robin and their results put back in provider order, so ranking is identical to the
    /// one-thread pass.
    pub fn search_fast(&self, q: &Query, cancel: &Arc<AtomicBool>) -> Vec<SearchResult> {
        let Some(pool) = self.pool() else { return self.search(q, false, cancel) };
        if super::extra::is_secret_query(&q.text) {
            return self.search(q, false, cancel);
        }
        let off = crate::switches::with(|s| s.off_sources.clone());
        let ps: Vec<(usize, Arc<dyn Provider>)> = self.providers.iter().enumerate().filter(|(_, p)| !p.slow() && !off.contains(p.name()) && p.accepts(q)).map(|(i, p)| (i, p.clone())).collect();
        let buckets = (pool.threads() + 1).min(ps.len());
        if buckets <= 1 {
            return self.search(q, false, cancel);
        }
        let mut groups: Vec<Vec<(usize, Arc<dyn Provider>)>> = (0..buckets).map(|_| Vec::new()).collect();
        for (k, p) in ps.into_iter().enumerate() {
            groups[k % buckets].push(p);
        }
        type Part = Vec<(usize, Vec<SearchResult>)>;
        let jobs: Vec<Box<dyn FnOnce() -> Part + Send>> = groups
            .into_iter()
            .map(|g| {
                let (q, cancel, failures) = (q.clone(), cancel.clone(), self.failures.clone());
                Box::new(move || {
                    let mut part = Vec::with_capacity(g.len());
                    for (i, p) in g {
                        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                            break;
                        }
                        part.push((i, run_guarded(&failures, &p, &q, &cancel)));
                    }
                    part
                }) as Box<dyn FnOnce() -> Part + Send>
            })
            .collect();
        let mut parts: Part = pool.map(jobs).into_iter().flatten().collect();
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Vec::new();
        }
        parts.sort_by_key(|(i, _)| *i);
        parts.into_iter().flat_map(|(_, v)| v).collect()
    }

    /// Merge fast + slow results, apply learning, choose Top Hit, cap and order sections.
    pub fn rank(&self, q: &Query, mut results: Vec<SearchResult>) -> Vec<SearchResult> {
        // de-duplicate by key, keep the best scoring copy
        results.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut seen = std::collections::HashSet::new();
        results.retain(|r| seen.insert(r.key.clone()));

        let (learning, commands_first) = crate::switches::with(|s| (s.learning, s.commands_first));
        let favorite = if q.is_empty() || !learning { None } else { self.store.learned_favorite(&q.norm) };
        for r in &mut results {
            let mut s = r.score;
            if r.learnable && learning {
                s += self.store.boost(&r.key, &q.norm);
            }
            if favorite.as_deref() == Some(r.key.as_str()) {
                s += 0.5;
            }
            // apps are what people launch most: slight preference on ties
            if r.category == Category::Applications {
                s += 0.02;
            }
            r.final_score = s;
        }

        // an explicit command you typed ("brightness 50", "kill chrome", "timer 5m") beats a
        // learned guess: it goes right under the answer, and only a very strong pick becomes Top Hit
        let is_command = |r: &SearchResult| !r.learnable && r.score >= 0.97 && matches!(r.category, Category::Actions | Category::System);
        let strong_command = commands_first && results.iter().any(is_command);
        let top_hit_bar = if strong_command { 1.25 } else { 0.75 };
        // Top Hit: best learnable non-answer result if it is convincing
        if !q.is_empty() && q.prefix.is_none() {
            if let Some((i, best)) = results
                .iter()
                .enumerate()
                .filter(|(_, r)| r.learnable && !matches!(r.category, Category::Answer | Category::Web | Category::History | Category::Command | Category::Ai | Category::Clipboard))
                .max_by(|a, b| a.1.final_score.total_cmp(&b.1.final_score))
            {
                if best.final_score >= top_hit_bar {
                    results[i].category = Category::TopHit;
                }
            }
        }

        let order = |r: &SearchResult| if commands_first && is_command(r) { Category::Answer.order() } else { r.category.order() };
        results.sort_by(|a, b| order(a).cmp(&order(b)).then(b.final_score.total_cmp(&a.final_score)));

        // per-section caps (more when a filter/prefix narrows the search)
        let focused = q.filter != Filter::None || q.prefix.is_some();
        let mut counts = std::collections::HashMap::new();
        results.retain(|r| {
            let cap = if focused {
                60
            } else {
                crate::switches::with(|s| s.cap(match r.category {
                    Category::TopHit => 1,
                    Category::Answer => 4,
                    Category::Applications => 6,
                    Category::Settings => 5,
                    Category::Suggested => 8,
                    Category::Recent | Category::History => 4,
                    Category::Web => 4,
                    Category::Clipboard => 3,
                    Category::Browser => 4,
                    Category::Actions => 5,
                    Category::System => 8,
                    Category::Ai | Category::Command => 2,
                    _ => 5,
                }))
            };
            let c = counts.entry(r.category).or_insert(0);
            *c += 1;
            *c <= cap
        });
        results
    }
}

/// Build a launchable app result from a learning key ("app:<parsing name>").
pub fn app_from_key(key: &str, title: &str, exe: Option<&str>) -> Option<SearchResult> {
    let parsing = key.strip_prefix("app:")?;
    let mut r = SearchResult::new(key, title, Category::Applications)
        .sub(exe.unwrap_or("App"))
        .icon(Icon::Shell(format!("shell:AppsFolder\\{parsing}")))
        .action(Action::LaunchApp { parsing: parsing.to_string(), exe: exe.map(str::to_string) })
        .preview(Preview::App { exe: exe.map(str::to_string) })
        .completion(title);
    r.prewarm = exe.map(str::to_string);
    if let Some(e) = exe {
        r.reveal = Some(e.to_string());
        r.copy = Some(e.to_string());
    }
    Some(r)
}

#[cfg(test)]
mod failure_tests {
    use super::*;

    struct Boom;
    impl Provider for Boom {
        fn name(&self) -> &'static str {
            "boom"
        }
        fn accepts(&self, _q: &Query) -> bool {
            true
        }
        fn search(&self, _q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
            panic!("provider bug")
        }
    }

    #[test]
    fn a_panicking_provider_costs_only_its_results() {
        let mut e = Engine::new(Arc::new(Store::in_memory()));
        e.add(Arc::new(Boom));
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let q = Query::parse("2+2", Filter::None);
        let cancel = AtomicBool::new(false);
        for _ in 0..5 {
            let r = e.search(&q, false, &cancel);
            assert!(r.iter().any(|x| x.title == "4"), "other providers still answer");
        }
        std::panic::set_hook(prev);
        // switched off after MAX_PROVIDER_FAILURES, not called again
        assert_eq!(e.failures(), vec![("boom", MAX_PROVIDER_FAILURES)]);
    }

    #[test]
    fn parallel_fast_pass_matches_one_thread() {
        let store = Arc::new(Store::in_memory());
        let one = Engine::new(store.clone());
        let mut many = Engine::new(store);
        many.use_threads(3, None);
        assert_eq!(many.helper_threads(), 3);
        let cancel = Arc::new(AtomicBool::new(false));
        for text in ["2+2", "5 km to mi", "days until 25 dec", "spotify", "x"] {
            let q = Query::parse(text, Filter::None);
            let a: Vec<String> = one.rank(&q, one.search(&q, false, &cancel)).into_iter().map(|r| r.key).collect();
            let b: Vec<String> = many.rank(&q, many.search_fast(&q, &cancel)).into_iter().map(|r| r.key).collect();
            assert_eq!(a, b, "{text}");
        }
    }
}

// ---------------------------------------------------------------- built-in providers

/// Calculator, date & time math, unit conversions, number bases.
pub struct MathProvider {
    pub utc_offset: i64,
}

impl Provider for MathProvider {
    fn name(&self) -> &'static str {
        "math"
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None && matches!(q.prefix.as_deref(), None | Some("calc")) && !q.is_empty()
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let text = q.text.as_str();
        let mut out = Vec::new();

        // number bases: "255 to hex", "0xff to dec"
        let lower = text.to_lowercase();
        for (word, radix) in [("hex", 16u32), ("bin", 2), ("oct", 8), ("dec", 10)] {
            for sep in [" to ", " in ", " as "] {
                if let Some(i) = lower.find(sep) {
                    if lower[i + sep.len()..].trim().starts_with(word) {
                        if let Some(v) = math::eval(&text[..i]) {
                            let n = v as i64;
                            let s = match radix {
                                16 => format!("0x{n:X}"),
                                2 => format!("0b{n:b}"),
                                8 => format!("0o{n:o}"),
                                _ => n.to_string(),
                            };
                            out.push(answer(&s, text[..i].trim(), &s, 0.99));
                            return out;
                        }
                    }
                }
            }
        }

        let conv = units::try_convert(text);
        if !conv.is_empty() {
            for (i, c) in conv.iter().enumerate() {
                let shown = format!("{} {}", math::format(c.result), c.to);
                let small = format!("{} {}", math::format(c.value), c.from);
                out.push(answer(&shown, &small, &math::plain(c.result), 0.97 - i as f64 * 0.01));
            }
            return out;
        }

        if let Some(c) = math::calculate(text) {
            let mut sub = c.expr.clone();
            if let Some(d) = &c.detail {
                sub.push_str(if c.equation { "  →  " } else { "  ·  " });
                sub.push_str(d);
            }
            let mut r = answer(&c.title, &sub, &c.copy, 0.99);
            r.key = format!("calc:{}", c.input);
            r.action = Action::Calc { copy: c.copy.clone(), input: c.input.clone(), equation: c.equation };
            out.push(r);
            return out;
        }
        if let Some(d) = datecalc::calculate(text, super::store::now(), self.utc_offset) {
            let mut r = answer(&d.title, &d.detail, &d.copy, 0.98);
            r.key = format!("date:{}", q.norm);
            r.icon = Icon::Glyph('\u{E787}');
            out.push(r);
        }
        out
    }
}

fn answer(big: &str, small: &str, copy: &str, score: f64) -> SearchResult {
    SearchResult::new(format!("calc:{small}{big}"), big, Category::Answer)
        .sub(small)
        .score(score)
        .icon(Icon::Glyph('\u{E8EF}'))
        .action(Action::Copy(copy.to_string()))
        .copy(copy)
        .preview(Preview::Answer { big: big.to_string(), small: small.to_string() })
        .not_learnable()
}

/// Matching past searches while typing (nothing on an empty bar).
pub struct HistoryProvider {
    pub store: Arc<Store>,
}

impl Provider for HistoryProvider {
    fn name(&self) -> &'static str {
        "history"
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None && matches!(q.prefix.as_deref(), None | Some("history"))
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        if q.is_empty() {
            return out; // an empty bar shows nothing (decision 33)
        }
        if q.text.chars().count() >= 2 {
            for (i, (h, src)) in self.store.history_matching(&q.text, 4).into_iter().enumerate() {
                if h.eq_ignore_ascii_case(&q.text) {
                    continue;
                }
                out.push(history_row(&h, &src, Category::History, 0.2 - i as f64 * 0.01));
            }
        }
        out
    }
}

fn history_row(h: &str, source: &str, cat: Category, score: f64) -> SearchResult {
    let label = match source {
        "explorer" => "File Explorer search",
        "run" => "Run box",
        "address" => "Explorer address bar",
        _ => "Searched in Glare",
    };
    // typed paths re-open directly, everything else is re-searched
    let action = if source == "run" || source == "address" {
        Action::Run { target: h.to_string(), args: None }
    } else {
        Action::SetQuery(h.to_string())
    };
    SearchResult::new(format!("hist:{h}"), h, cat)
        .sub(label)
        .score(score)
        .icon(Icon::Glyph('\u{E81C}'))
        .action(action)
        .completion(h)
        .not_learnable()
}

/// "Search the web for …" (only when you pick it — nothing is sent while typing) and typed URLs.
pub struct WebProvider;

impl Provider for WebProvider {
    fn name(&self) -> &'static str {
        "web"
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None && matches!(q.prefix.as_deref(), None | Some("web")) && !q.is_empty()
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        let t = q.text.trim();
        let looks_url = !t.contains(' ')
            && t.contains('.')
            && t.rsplit('.').next().map(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic() || c == '/')).unwrap_or(false)
            && !t.contains('\\');
        if looks_url {
            let url = if t.starts_with("http://") || t.starts_with("https://") { t.to_string() } else { format!("https://{t}") };
            out.push(
                SearchResult::new(format!("url:{}", url.to_lowercase()), t, Category::Web)
                    .sub("Open website")
                    .score(0.7)
                    .icon(Icon::Glyph('\u{E774}'))
                    .action(Action::Run { target: url.clone(), args: None })
                    .copy(url),
            );
        }
        out.push(
            SearchResult::new(format!("web:{}", q.norm), t, Category::Web)
                .sub("Search the web")
                .score(0.05)
                .icon(Icon::Glyph('\u{E721}'))
                .action(Action::WebSearch(t.to_string()))
                .copy(t)
                .not_learnable(),
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn math_and_ranking() {
        let store = Arc::new(Store::in_memory());
        let e = Engine::new(store.clone());
        let cancel = AtomicBool::new(false);
        let q = Query::parse("2+2", Filter::None);
        let r = e.rank(&q, e.search(&q, false, &cancel));
        assert_eq!(r[0].title, "4");
        let q = Query::parse("5 km to mi", Filter::None);
        let r = e.rank(&q, e.search(&q, false, &cancel));
        assert!(r[0].title.starts_with("3.10"));
        let q = Query::parse("255 to hex", Filter::None);
        let r = e.rank(&q, e.search(&q, false, &cancel));
        assert_eq!(r[0].title, "0xFF");
    }
}
