//! Live answers — only for clear requests, so nothing you type leaves the PC otherwise:
//! currency ("100 usd to eur"), world time ("time in tokyo"), weather ("weather", "weather london"),
//! dictionary ("define serendipity"). Sources: open.er-api.com, Open-Meteo, dictionaryapi.dev.

use super::http;
use crate::search::engine::Provider;
use crate::search::result::*;
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

pub struct LiveProvider {
    pub city: String,
    pub currency: String,
    cache: Mutex<HashMap<String, (Instant, Value)>>,
}

impl LiveProvider {
    pub fn new(city: String, currency: String) -> LiveProvider {
        LiveProvider { city, currency, cache: Mutex::new(HashMap::new()) }
    }

    fn json(&self, url: &str, ttl: Duration) -> Option<Value> {
        if let Some((t, v)) = self.cache.lock().get(url) {
            if t.elapsed() < ttl {
                return Some(v.clone());
            }
        }
        let v = http::get_json(url, 4000)?;
        let mut c = self.cache.lock();
        if c.len() > 200 {
            c.clear();
        }
        c.insert(url.to_string(), (Instant::now(), v.clone()));
        Some(v)
    }
}

fn cur(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('.').to_lowercase();
    let m = match s.as_str() {
        "$" | "usd" | "dollar" | "dollars" => "USD",
        "€" | "eur" | "euro" | "euros" | "евро" => "EUR",
        "£" | "gbp" | "pound" | "pounds" => "GBP",
        "лв" | "лева" | "лев" | "bgn" | "leva" => "BGN",
        "¥" | "jpy" | "yen" => "JPY",
        _ => {
            const ISO: &[&str] = &[
                "usd", "eur", "gbp", "bgn", "ron", "try", "rsd", "mkd", "huf", "pln", "czk", "chf", "sek", "nok", "dkk", "isk", "uah", "rub", "jpy",
                "cny", "krw", "inr", "aud", "nzd", "cad", "mxn", "brl", "ars", "zar", "aed", "sar", "ils", "egp", "thb", "sgd", "hkd", "idr", "myr",
                "php", "vnd", "gel", "amd", "azn", "kzt", "mdl", "all", "bam",
            ];
            return ISO.contains(&s.as_str()).then(|| s.to_uppercase());
        }
    };
    Some(m.to_string())
}

/// "100 usd to eur", "50€ in bgn", "100 usd"
fn parse_currency(q: &str) -> Option<(f64, String, Option<String>)> {
    let q = q.trim();
    let end = q.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(q.len());
    if end == 0 {
        return None;
    }
    let amount: f64 = q[..end].replace(',', ".").parse().ok()?;
    let rest = q[end..].trim();
    let lower = rest.to_lowercase();
    for sep in [" to ", " in ", " = ", " в ", " -> "] {
        if let Some(i) = lower.find(sep) {
            return Some((amount, cur(&rest[..i])?, Some(cur(&rest[i + sep.len()..])?)));
        }
    }
    Some((amount, cur(rest)?, None))
}

fn strip_any<'a>(s: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let l = s.to_lowercase();
    for p in prefixes {
        if l.starts_with(p) {
            return Some(s[p.len()..].trim());
        }
    }
    None
}

impl Provider for LiveProvider {
    fn name(&self) -> &'static str {
        "live"
    }
    fn slow(&self) -> bool {
        true
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None && matches!(q.prefix.as_deref(), None | Some("define") | Some("weather")) && q.text.chars().count() >= 3
    }
    fn search(&self, q: &Query, c: &AtomicBool) -> Vec<SearchResult> {
        let out = self.strict(q);
        if !out.is_empty() || crate::switches::with(|s| s.network_when_asked) {
            return out;
        }
        self.loose(q, c)
    }
}

impl LiveProvider {
    /// "Network only when asked" switched off (decision 122): also answer what isn't a clear
    /// request — `$100`, a single word (definition), a place name (time + weather). These rows go
    /// under Web so they never push your apps and files down.
    fn loose(&self, q: &Query, c: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        if q.prefix.is_some() {
            return out;
        }
        let t = q.text.trim();
        // "$100", "€50", "£20"
        let sym = [("$", "usd"), ("€", "eur"), ("£", "gbp"), ("¥", "jpy")];
        for (p, code) in sym {
            if let Some(rest) = t.strip_prefix(p) {
                if let Ok(amount) = rest.trim().replace(',', ".").parse::<f64>() {
                    let from = code.to_uppercase();
                    let to = if from == self.currency.to_uppercase() { "USD".to_string() } else { self.currency.to_uppercase() };
                    if let Some(r) = self.currency(amount, &from, &to) {
                        out.push(r);
                    }
                    return out;
                }
            }
        }
        let word = t.trim_end_matches('?');
        if word.contains(' ') || word.chars().count() < 3 || !word.chars().all(|ch| ch.is_alphabetic() || ch == '-') {
            return out;
        }
        let as_web = |mut r: SearchResult, score: f64| {
            r.category = Category::Web;
            r.score = score;
            r
        };
        if let Some((name, ..)) = self.geocode(word) {
            if name.eq_ignore_ascii_case(word) && !c.load(std::sync::atomic::Ordering::Relaxed) {
                if let Some(r) = self.time(word) {
                    out.push(as_web(r, 0.46));
                }
                if let Some(r) = self.weather(word) {
                    out.push(as_web(r, 0.45));
                }
            }
        }
        if !c.load(std::sync::atomic::Ordering::Relaxed) {
            if let Some(r) = self.define(word) {
                out.push(as_web(r, 0.44));
            }
        }
        out
    }

    fn strict(&self, q: &Query) -> Vec<SearchResult> {
        let t = q.text.trim();
        let l = t.to_lowercase();
        let mut out = Vec::new();

        if q.prefix.is_none() {
            if let Some((amount, from, to)) = parse_currency(t) {
                let to = to.unwrap_or_else(|| if from == self.currency.to_uppercase() { "USD".into() } else { self.currency.to_uppercase() });
                if let Some(r) = self.currency(amount, &from, &to) {
                    out.push(r);
                }
                return out;
            }
            let city = strip_any(t, &["time in ", "time at ", "what time is it in ", "часът в ", "час в "]).or_else(|| l.strip_suffix(" time").map(|_| t[..t.len() - 5].trim()));
            if let Some(c) = city.filter(|c| !c.is_empty()) {
                if let Some(r) = self.time(c) {
                    out.push(r);
                }
                return out;
            }
        }

        let weather_city = if q.prefix.as_deref() == Some("weather") {
            Some(t)
        } else if l == "weather" || l == "времето" || l == "forecast" {
            Some("")
        } else {
            strip_any(t, &["weather in ", "weather for ", "weather ", "forecast ", "времето в ", "времето "]).or_else(|| {
                l.strip_suffix(" weather").or_else(|| l.strip_suffix(" времето")).map(|x| t[..x.len()].trim())
            })
        };
        if let Some(c) = weather_city {
            let city = if c.is_empty() { self.city.as_str() } else { c };
            if let Some(r) = self.weather(city) {
                out.push(r);
            }
            return out;
        }

        let word = if q.prefix.as_deref() == Some("define") {
            Some(t)
        } else {
            strip_any(t, &["define ", "definition of ", "meaning of ", "what does "])
                .map(|w| w.trim_end_matches('?').trim_end_matches(" mean"))
                .or_else(|| l.strip_suffix(" meaning").or_else(|| l.strip_suffix(" definition")).map(|x| t[..x.len()].trim()))
        };
        if let Some(w) = word.filter(|w| !w.is_empty() && !w.contains(' ')) {
            if let Some(r) = self.define(w) {
                out.push(r);
            }
        }
        out
    }

    fn currency(&self, amount: f64, from: &str, to: &str) -> Option<SearchResult> {
        let v = self.json(&format!("https://open.er-api.com/v6/latest/{from}"), Duration::from_secs(6 * 3600))?;
        let rate = v["rates"][to].as_f64()?;
        let res = amount * rate;
        let shown = format!("{} {to}", crate::search::math::format((res * 100.0).round() / 100.0));
        let small = format!("{} {from}", crate::search::math::format(amount));
        let updated = v["time_last_update_utc"].as_str().unwrap_or("");
        Some(
            SearchResult::new(format!("fx:{from}{to}"), &shown, Category::Answer)
                .sub(format!("{small} · 1 {from} = {rate:.5} {to}"))
                .score(0.99)
                .icon(Icon::Glyph('\u{E8C7}'))
                .action(Action::Copy(format!("{:.2}", res)))
                .preview(Preview::Answer { big: shown.clone(), small: format!("{small}   (rates: open.er-api.com, {updated})") })
                .not_learnable(),
        )
    }

    fn geocode(&self, city: &str) -> Option<(String, String, f64, f64, String)> {
        let v = self.json(
            &format!("https://geocoding-api.open-meteo.com/v1/search?count=1&language=en&name={}", crate::search::quick::url_encode(city)),
            Duration::from_secs(7 * 86400),
        )?;
        let p = &v["results"][0];
        Some((
            p["name"].as_str()?.to_string(),
            p["country"].as_str().unwrap_or("").to_string(),
            p["latitude"].as_f64()?,
            p["longitude"].as_f64()?,
            p["timezone"].as_str().unwrap_or("UTC").to_string(),
        ))
    }

    fn time(&self, city: &str) -> Option<SearchResult> {
        let (name, country, lat, lon, tz) = self.geocode(city)?;
        // Open-Meteo returns the current local time + UTC offset for the place
        let v = self.json(&format!("https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m&timezone=auto"), Duration::from_secs(30))?;
        let offset = v["utc_offset_seconds"].as_i64()?;
        let t = crate::search::store::now() + offset;
        let (h, m) = (t.rem_euclid(86400) / 3600, (t.rem_euclid(86400) % 3600) / 60);
        let shown = format!("{h:02}:{m:02}");
        let here = super::system::local_offset();
        let diff = (offset - here) as f64 / 3600.0;
        let rel = if diff == 0.0 { "same time as here".to_string() } else { format!("{:+} h from here", diff) };
        Some(
            SearchResult::new(format!("time:{name}"), &shown, Category::Answer)
                .sub(format!("{name}, {country} · {rel}"))
                .score(0.99)
                .icon(Icon::Glyph('\u{E917}'))
                .action(Action::Copy(shown.clone()))
                .preview(Preview::Answer { big: shown.clone(), small: format!("{name}, {country} · {tz} · {rel}") })
                .not_learnable(),
        )
    }

    fn weather(&self, city: &str) -> Option<SearchResult> {
        let (name, country, lat, lon, _) = self.geocode(city)?;
        let v = self.json(
            &format!(
                "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,apparent_temperature,weather_code,wind_speed_10m,relative_humidity_2m&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&timezone=auto&forecast_days=5"
            ),
            Duration::from_secs(15 * 60),
        )?;
        let c = &v["current"];
        let temp = c["temperature_2m"].as_f64()?;
        let code = c["weather_code"].as_i64().unwrap_or(0);
        let mut text = format!(
            "{name}, {country}\n{temp:.0}° {}\nFeels like {:.0}° · wind {:.0} km/h · humidity {:.0}%\n\n",
            sky(code),
            c["apparent_temperature"].as_f64().unwrap_or(temp),
            c["wind_speed_10m"].as_f64().unwrap_or(0.0),
            c["relative_humidity_2m"].as_f64().unwrap_or(0.0)
        );
        let d = &v["daily"];
        for i in 0..d["time"].as_array().map(|a| a.len()).unwrap_or(0) {
            let day = if i == 0 { "Today".to_string() } else { d["time"][i].as_str().unwrap_or("").get(5..).unwrap_or("").to_string() };
            let rain = d["precipitation_probability_max"][i].as_i64().map(|p| format!(" · {p}% rain")).unwrap_or_default();
            text.push_str(&format!(
                "{day:<6}  {:>3.0}° / {:>3.0}°  {}{rain}\n",
                d["temperature_2m_max"][i].as_f64().unwrap_or(0.0),
                d["temperature_2m_min"][i].as_f64().unwrap_or(0.0),
                sky(d["weather_code"][i].as_i64().unwrap_or(0))
            ));
        }
        text.push_str("\nData: Open-Meteo");
        let title = format!("{temp:.0}° {} in {name}", sky(code));
        Some(
            SearchResult::new(format!("weather:{name}"), &title, Category::Answer)
                .sub(format!(
                    "H {:.0}° · L {:.0}° · Enter opens the forecast",
                    d["temperature_2m_max"][0].as_f64().unwrap_or(temp),
                    d["temperature_2m_min"][0].as_f64().unwrap_or(temp)
                ))
                .score(0.98)
                .icon(Icon::Glyph(sky_glyph(code)))
                .action(Action::Run { target: format!("https://www.google.com/search?q=weather+{}", crate::search::quick::url_encode(&name)), args: None })
                .preview(Preview::Text(text))
                .not_learnable(),
        )
    }

    fn define(&self, word: &str) -> Option<SearchResult> {
        let v = self.json(
            &format!("https://api.dictionaryapi.dev/api/v2/entries/en/{}", crate::search::quick::url_encode(&word.to_lowercase())),
            Duration::from_secs(30 * 86400),
        )?;
        let e = &v[0];
        let w = e["word"].as_str().unwrap_or(word);
        let mut text = format!("{w}  {}\n\n", e["phonetic"].as_str().unwrap_or(""));
        let mut first = None;
        for m in e["meanings"].as_array()?.iter().take(4) {
            text.push_str(&format!("{}\n", m["partOfSpeech"].as_str().unwrap_or("")));
            for (i, d) in m["definitions"].as_array().into_iter().flatten().take(3).enumerate() {
                let def = d["definition"].as_str().unwrap_or("");
                first.get_or_insert_with(|| def.to_string());
                text.push_str(&format!("  {}. {def}\n", i + 1));
                if let Some(ex) = d["example"].as_str() {
                    text.push_str(&format!("     “{ex}”\n"));
                }
            }
            text.push('\n');
        }
        text.push_str("Source: Wiktionary via dictionaryapi.dev");
        let first = first?;
        Some(
            SearchResult::new(format!("def:{w}"), w, Category::Answer)
                .sub(first.clone())
                .score(0.99)
                .icon(Icon::Glyph('\u{E82D}'))
                .action(Action::Copy(first))
                .preview(Preview::Text(text))
                .not_learnable(),
        )
    }
}

fn sky(code: i64) -> &'static str {
    match code {
        0 => "Clear",
        1 => "Mostly clear",
        2 => "Partly cloudy",
        3 => "Overcast",
        45 | 48 => "Fog",
        51 | 53 | 55 => "Drizzle",
        56 | 57 => "Freezing drizzle",
        61 => "Light rain",
        63 => "Rain",
        65 => "Heavy rain",
        66 | 67 => "Freezing rain",
        71 => "Light snow",
        73 => "Snow",
        75 => "Heavy snow",
        77 => "Snow grains",
        80..=82 => "Showers",
        85 | 86 => "Snow showers",
        95 => "Thunderstorm",
        96 | 99 => "Thunderstorm, hail",
        _ => "—",
    }
}

fn sky_glyph(code: i64) -> char {
    match code {
        0 | 1 => '\u{E706}',
        2 => '\u{E9C0}',
        3 | 45 | 48 => '\u{E753}',
        71..=77 | 85 | 86 => '\u{E9C8}',
        95.. => '\u{E9C6}',
        _ => '\u{E9C4}',
    }
}

// ---------------------------------------------------------------- web search suggestions

/// The web search URL from the settings (`{q}` = the text), for picking the suggestion service.
pub static SEARCH_URL: parking_lot::RwLock<String> = parking_lot::RwLock::new(String::new());

/// Search suggestions from your web search engine as you type (decision 122). Only when
/// "Network only when asked" is off — it sees everything you type.
pub struct WebSuggestProvider;

impl Provider for WebSuggestProvider {
    fn name(&self) -> &'static str {
        "websuggest"
    }
    fn slow(&self) -> bool {
        true
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None && q.prefix.is_none() && q.text.chars().count() >= 2 && crate::switches::with(|s| s.web_suggestions())
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let url = SEARCH_URL.read().to_lowercase();
        let enc = crate::search::quick::url_encode(&q.text);
        let api = if url.contains("bing.") {
            format!("https://api.bing.com/osjson.aspx?query={enc}")
        } else if url.contains("duckduckgo.") {
            format!("https://duckduckgo.com/ac/?type=list&q={enc}")
        } else {
            format!("https://suggestqueries.google.com/complete/search?client=firefox&q={enc}")
        };
        let Some(v) = http::get_json(&api, 2500) else { return Vec::new() };
        let Some(list) = v.get(1).and_then(|x| x.as_array()) else { return Vec::new() };
        list.iter()
            .filter_map(|x| x.as_str())
            .filter(|s| !s.eq_ignore_ascii_case(q.text.trim()))
            .take(4)
            .enumerate()
            .map(|(i, s)| {
                SearchResult::new(format!("suggest:{s}"), s, Category::Web)
                    .sub("Search the web")
                    .score(0.35 - i as f64 * 0.01)
                    .icon(Icon::Glyph('\u{E721}'))
                    .action(Action::WebSearch(s.to_string()))
                    .not_learnable()
            })
            .collect()
    }
}
