//! Runs providers, applies learning, picks the Top Hit and orders sections like Spotlight.

use super::math;
use super::result::*;
use super::store::Store;
use super::units;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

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
}

impl Engine {
    pub fn new(store: Arc<Store>) -> Engine {
        let mut e = Engine { store: store.clone(), providers: Vec::new() };
        e.add(Arc::new(MathProvider));
        e.add(Arc::new(HistoryProvider { store }));
        e.add(Arc::new(WebProvider));
        e
    }

    pub fn add(&mut self, p: Arc<dyn Provider>) {
        self.providers.push(p);
    }

    pub fn has_slow(&self, q: &Query) -> bool {
        self.providers.iter().any(|p| p.slow() && p.accepts(q))
    }

    pub fn search(&self, q: &Query, slow: bool, cancel: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        for p in &self.providers {
            if p.slow() == slow && p.accepts(q) {
                out.extend(p.search(q, cancel));
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return Vec::new();
                }
            }
        }
        out
    }

    /// Merge fast + slow results, apply learning, choose Top Hit, cap and order sections.
    pub fn rank(&self, q: &Query, mut results: Vec<SearchResult>) -> Vec<SearchResult> {
        // de-duplicate by key, keep the best scoring copy
        results.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut seen = std::collections::HashSet::new();
        results.retain(|r| seen.insert(r.key.clone()));

        let favorite = if q.is_empty() { None } else { self.store.learned_favorite(&q.norm) };
        for r in &mut results {
            let mut s = r.score;
            if r.learnable {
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

        // Top Hit: best learnable non-answer result if it is convincing
        if !q.is_empty() && q.prefix.is_none() {
            if let Some((i, best)) = results
                .iter()
                .enumerate()
                .filter(|(_, r)| r.learnable && !matches!(r.category, Category::Answer | Category::Web | Category::History | Category::Command | Category::Ai | Category::Clipboard))
                .max_by(|a, b| a.1.final_score.total_cmp(&b.1.final_score))
            {
                if best.final_score >= 0.75 {
                    results[i].category = Category::TopHit;
                }
            }
        }

        results.sort_by(|a, b| {
            a.category.order().cmp(&b.category.order()).then(b.final_score.total_cmp(&a.final_score))
        });

        // per-section caps (more when a filter/prefix narrows the search)
        let focused = q.filter != Filter::None || q.prefix.is_some();
        let mut counts = std::collections::HashMap::new();
        results.retain(|r| {
            let cap = if focused {
                60
            } else {
                match r.category {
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
                    Category::Ai | Category::Command => 2,
                    _ => 5,
                }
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

// ---------------------------------------------------------------- built-in providers

/// Calculator, unit conversions, number bases.
pub struct MathProvider;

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
                            out.push(answer(&s, &format!("{} =", &text[..i].trim()), &s, 0.99));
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
                let small = format!("{} {} =", math::format(c.value), c.from);
                out.push(answer(&shown, &small, &math::plain(c.result), 0.97 - i as f64 * 0.01));
            }
            return out;
        }

        if math::looks_like_math(text) {
            if let Some(v) = math::eval(text) {
                let small = format!("{} =", text.trim_end_matches('=').trim());
                out.push(answer(&math::format(v), &small, &math::plain(v), 0.99));
            }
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

/// Empty query: suggestions by time of day + recent searches. Typing: matching past searches.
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
            // Siri-Suggestions style: apps you open around this time, then your most used
            let mut keys = self.store.suggested_now(8, "app:");
            for l in self.store.top_launched(12, "app:") {
                if keys.len() >= 8 {
                    break;
                }
                if !keys.contains(&l.key) {
                    keys.push(l.key);
                }
            }
            let top = self.store.top_launched(200, "app:");
            for (i, k) in keys.iter().enumerate() {
                let info = top.iter().find(|l| &l.key == k);
                let title = info.map(|l| l.title.as_str()).unwrap_or(k.as_str());
                if let Some(mut r) = app_from_key(k, title, info.and_then(|l| l.path.as_deref())) {
                    r.category = Category::Suggested;
                    r.score = 1.0 - i as f64 * 0.01;
                    out.push(r);
                }
            }
            for (i, (h, src)) in self.store.recent_history(5).into_iter().enumerate() {
                out.push(history_row(&h, &src, Category::Recent, 0.9 - i as f64 * 0.01));
            }
            return out;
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
