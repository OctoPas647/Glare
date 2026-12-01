//! Everything Glare learns, in one local SQLite file: what you open, which result you pick for which
//! letters, your searches. In-memory mirrors make ranking lookups free on the hot path.

use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_PREFIX: usize = 12;

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn now_millis() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn decayed(count: f64, last: i64, now: i64) -> f64 {
    if last == 0 {
        count
    } else {
        let half = crate::switches::with(|s| s.half_life_days as f64).max(0.5);
        count * 0.5f64.powf((now - last) as f64 / (86400.0 * half))
    }
}

struct Mirrors {
    launches: HashMap<String, (f64, i64)>,
    choices: HashMap<String, HashMap<String, f64>>,
    hours: HashMap<String, [u32; 24]>,
}

pub struct Store {
    db: Mutex<Connection>,
    m: Mutex<Mirrors>,
    /// local UTC offset in seconds, for time-of-day suggestions
    utc_offset: i64,
}

#[derive(Clone, Debug)]
pub struct Clip {
    pub id: i64,
    pub kind: String, // text | files | image
    pub text: String,
    pub path: Option<String>,
    pub ts: i64,
    pub pinned: bool,
}

pub struct Launch {
    pub key: String,
    pub title: String,
    pub path: Option<String>,
    pub score: f64,
}

impl Store {
    pub fn open(path: &Path, utc_offset: i64) -> rusqlite::Result<Store> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let db = Connection::open(path)?;
        Self::init(db, utc_offset)
    }

    /// Local time zone offset in seconds (east of UTC).
    pub fn utc_offset(&self) -> i64 {
        self.utc_offset
    }

    pub fn in_memory() -> Store {
        Self::init(Connection::open_in_memory().expect("sqlite"), 0).expect("schema")
    }

    fn init(db: Connection, utc_offset: i64) -> rusqlite::Result<Store> {
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-512;
             CREATE TABLE IF NOT EXISTS launches(key TEXT PRIMARY KEY, title TEXT, path TEXT, count REAL, last INTEGER);
             CREATE TABLE IF NOT EXISTS launch_events(key TEXT, ts INTEGER);
             CREATE TABLE IF NOT EXISTS choices(prefix TEXT, key TEXT, count REAL, last INTEGER, PRIMARY KEY(prefix,key));
             CREATE TABLE IF NOT EXISTS history(query TEXT PRIMARY KEY, count REAL, last INTEGER, source TEXT);
             CREATE TABLE IF NOT EXISTS clips(id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT, text TEXT, path TEXT, ts INTEGER, pinned INTEGER DEFAULT 0);
             CREATE TABLE IF NOT EXISTS reminders(id INTEGER PRIMARY KEY AUTOINCREMENT, due INTEGER, text TEXT);
             CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY, v TEXT);
             CREATE INDEX IF NOT EXISTS ix_events_key ON launch_events(key);",
        )?;
        let mut m = Mirrors { launches: HashMap::new(), choices: HashMap::new(), hours: HashMap::new() };
        {
            let mut st = db.prepare("SELECT key,count,last FROM launches")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?, r.get::<_, i64>(2)?)))?;
            for (k, c, l) in rows.flatten() {
                m.launches.insert(k, (c, l));
            }
            let mut st = db.prepare("SELECT prefix,key,count FROM choices")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)?)))?;
            for (p, k, c) in rows.flatten() {
                m.choices.entry(p).or_default().insert(k, c);
            }
            let mut st = db.prepare("SELECT key,ts FROM launch_events")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            for (k, ts) in rows.flatten() {
                let h = Self::hour_of(ts, utc_offset);
                m.hours.entry(k).or_insert([0; 24])[h] += 1;
            }
        }
        Ok(Store { db: Mutex::new(db), m: Mutex::new(m), utc_offset })
    }

    fn hour_of(ts: i64, off: i64) -> usize {
        (((ts + off).rem_euclid(86400)) / 3600) as usize
    }

    // ---------- learning ----------

    /// Remember that for `query` (normalized) you picked this result.
    pub fn record_pick(&self, key: &str, title: &str, path: Option<&str>, query_norm: &str) {
        let now = now();
        let count = {
            let mut m = self.m.lock();
            let cur = m.launches.get(key).copied().unwrap_or((0.0, 0));
            let c = decayed(cur.0, cur.1, now) + 1.0;
            m.launches.insert(key.to_string(), (c, now));
            let h = Self::hour_of(now, self.utc_offset);
            m.hours.entry(key.to_string()).or_insert([0; 24])[h] += 1;
            c
        };
        let db = self.db.lock();
        let _ = db.execute_batch("BEGIN IMMEDIATE;");
        let _ = db.execute(
            "INSERT INTO launches(key,title,path,count,last) VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(key) DO UPDATE SET title=?2,path=?3,count=?4,last=?5",
            params![key, title, path, count, now],
        );
        let _ = db.execute("INSERT INTO launch_events(key,ts) VALUES(?1,?2)", params![key, now]);

        let q: Vec<char> = query_norm.trim().chars().collect();
        if !q.is_empty() {
            let mut m = self.m.lock();
            for len in 1..=q.len().min(MAX_PREFIX) {
                let p: String = q[..len].iter().collect();
                let e = m.choices.entry(p.clone()).or_default().entry(key.to_string()).or_insert(0.0);
                *e += 1.0;
                let c = *e;
                let _ = db.execute(
                    "INSERT INTO choices(prefix,key,count,last) VALUES(?1,?2,?3,?4)
                     ON CONFLICT(prefix,key) DO UPDATE SET count=?3,last=?4",
                    params![p, key, c, now],
                );
            }
        }
        let _ = db.execute_batch("COMMIT;");
    }

    /// Most frequently used queries and prefixes for the Hot Query Cache.
    pub fn top_queries(&self, n: usize) -> Vec<String> {
        let mut scored: HashMap<String, f64> = HashMap::new();
        {
            let m = self.m.lock();
            for (prefix, picks) in &m.choices {
                let total: f64 = picks.values().sum();
                if total >= 1.0 && !prefix.is_empty() {
                    *scored.entry(prefix.clone()).or_insert(0.0) += total * 2.0;
                }
            }
        }
        {
            let db = self.db.lock();
            if let Ok(mut st) = db.prepare("SELECT query, count FROM history WHERE source='glare' ORDER BY count DESC, last DESC LIMIT ?1") {
                if let Ok(rows) = st.query_map([(n * 2) as i64], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?))) {
                    for (q, c) in rows.flatten() {
                        let k = q.trim().to_lowercase();
                        if !k.is_empty() && !super::extra::is_secret_query(&k) {
                            *scored.entry(k).or_insert(0.0) += c;
                        }
                    }
                }
            };
        }
        let mut v: Vec<(String, f64)> = scored.into_iter().collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v.into_iter().take(n).map(|(q, _)| q).collect()
    }

    /// Ranking bonus from frequency/recency and from past picks for these exact letters.
    pub fn boost(&self, key: &str, query_norm: &str) -> f64 {
        let now = now();
        let m = self.m.lock();
        let mut b = 0.0;
        if let Some(&(c, l)) = m.launches.get(key) {
            b += 0.06 * (1.0 + decayed(c, l, now)).log2();
        }
        if !query_norm.is_empty() {
            let p: String = query_norm.chars().take(MAX_PREFIX).collect();
            if let Some(d) = m.choices.get(&p) {
                if let Some(&picks) = d.get(key) {
                    let total: f64 = d.values().sum();
                    b += 0.35 * (picks / total) * (picks / 2.0).min(1.0);
                }
            }
        }
        b
    }

    /// The result you clearly prefer for these letters (≥2 picks and ≥60% of picks), if any.
    pub fn learned_favorite(&self, query_norm: &str) -> Option<String> {
        let m = self.m.lock();
        let p: String = query_norm.chars().take(MAX_PREFIX).collect();
        let d = m.choices.get(&p)?;
        let total: f64 = d.values().sum();
        let (k, v) = d.iter().max_by(|a, b| a.1.total_cmp(b.1))?;
        (*v >= 2.0 && *v / total >= 0.6).then(|| k.clone())
    }

    pub fn launch_count(&self, key: &str) -> (f64, i64) {
        self.m.lock().launches.get(key).copied().unwrap_or((0.0, 0))
    }

    pub fn top_launched(&self, n: usize, key_prefix: &str) -> Vec<Launch> {
        let now = now();
        let mut v: Vec<(String, f64)> = {
            let m = self.m.lock();
            m.launches
                .iter()
                .filter(|(k, _)| k.starts_with(key_prefix))
                .map(|(k, &(c, l))| (k.clone(), decayed(c, l, now)))
                .collect()
        };
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v.truncate(n);
        let db = self.db.lock();
        v.into_iter()
            .map(|(key, score)| {
                let (title, path) = db
                    .query_row("SELECT title,path FROM launches WHERE key=?1", [&key], |r| {
                        Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?))
                    })
                    .unwrap_or((None, None));
                Launch { title: title.unwrap_or_else(|| key.clone()), key, path, score }
            })
            .collect()
    }

    /// Keys you usually open around this time of day (Siri-Suggestions style).
    pub fn suggested_now(&self, n: usize, key_prefix: &str) -> Vec<String> {
        let now = now();
        let h = Self::hour_of(now, self.utc_offset);
        let m = self.m.lock();
        let mut v: Vec<(String, f64)> = m
            .hours
            .iter()
            .filter(|(k, _)| k.starts_with(key_prefix))
            .map(|(k, hist)| {
                let at = hist[h] as f64 * 2.0 + hist[(h + 23) % 24] as f64 + hist[(h + 1) % 24] as f64;
                let recent = m.launches.get(k).map(|&(c, l)| decayed(c, l, now)).unwrap_or(0.0);
                (k.clone(), at + 0.3 * recent)
            })
            .filter(|x| x.1 > 0.0)
            .collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v.into_iter().take(n).map(|x| x.0).collect()
    }

    /// Imported counts (Windows UserAssist): never lowers what Glare already learned.
    pub fn seed_launch(&self, key: &str, title: &str, path: Option<&str>, count: f64, last: i64) {
        {
            let mut m = self.m.lock();
            if let Some(cur) = m.launches.get(key) {
                if cur.0 >= count {
                    return;
                }
            }
            m.launches.insert(key.to_string(), (count, last));
            if last > 0 {
                let h = Self::hour_of(last, self.utc_offset);
                m.hours.entry(key.to_string()).or_insert([0; 24])[h] += 1;
            }
        }
        let db = self.db.lock();
        let _ = db.execute(
            "INSERT INTO launches(key,title,path,count,last) VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(key) DO UPDATE SET count=max(count,?4), last=max(last,?5)",
            params![key, title, path, count, last],
        );
        if last > 0 {
            let _ = db.execute("INSERT INTO launch_events(key,ts) VALUES(?1,?2)", params![key, last]);
        }
    }

    // ---------- search history ----------

    pub fn add_history(&self, query: &str, source: &str, when: Option<i64>, weight: f64) {
        let q = query.trim();
        if q.chars().count() < 2 || q.len() > 300 {
            return;
        }
        let _ = self.db.lock().execute(
            "INSERT INTO history(query,count,last,source) VALUES(?1,?2,?3,?4)
             ON CONFLICT(query) DO UPDATE SET count=count+?2, last=max(last,?3)",
            params![q, weight, when.unwrap_or_else(now), source],
        );
    }

    pub fn recent_history(&self, n: usize) -> Vec<(String, String)> {
        let db = self.db.lock();
        let mut st = match db.prepare("SELECT query,source FROM history ORDER BY last DESC LIMIT ?1") {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        st.query_map([n as i64], |r| Ok((r.get(0)?, r.get(1)?))).map(|r| r.flatten().collect()).unwrap_or_default()
    }

    /// Past queries that extend `prefix`, best (frequent + recent) first. Case-insensitive.
    pub fn history_completions(&self, prefix: &str, n: usize) -> Vec<String> {
        let db = self.db.lock();
        let mut st = match db.prepare(
            "SELECT query FROM history WHERE query LIKE ?1 ESCAPE '\\' AND length(query) > ?2
             ORDER BY count*1.0/(1+(?3-last)/604800.0) DESC LIMIT ?4",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        st.query_map(params![escape_like(prefix) + "%", prefix.chars().count() as i64, now(), n as i64], |r| r.get(0))
            .map(|r| r.flatten().collect())
            .unwrap_or_default()
    }

    pub fn history_matching(&self, text: &str, n: usize) -> Vec<(String, String)> {
        let db = self.db.lock();
        let mut st = match db.prepare(
            "SELECT query,source FROM history WHERE query LIKE ?1 ESCAPE '\\' ORDER BY last DESC LIMIT ?2",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        st.query_map(params![format!("%{}%", escape_like(text)), n as i64], |r| Ok((r.get(0)?, r.get(1)?)))
            .map(|r| r.flatten().collect())
            .unwrap_or_default()
    }

    pub fn has_history(&self, q: &str) -> bool {
        self.db.lock().query_row("SELECT 1 FROM history WHERE query=?1", [q], |_| Ok(())).optional().ok().flatten().is_some()
    }

    pub fn delete_history(&self, q: &str) {
        let _ = self.db.lock().execute("DELETE FROM history WHERE query=?1", [q]);
    }

    pub fn clear_history(&self) {
        let _ = self.db.lock().execute("DELETE FROM history", []);
    }

    /// Forget the history imported from Windows (Explorer search, Win+R, address bar).
    pub fn forget_imported_history(&self) {
        let _ = self.db.lock().execute("DELETE FROM history WHERE source IN ('explorer','run','address')", []);
    }

    /// Forget everything learned: which result you pick for which letters, launch counts and times
    /// (including what was imported from Windows' UserAssist).
    pub fn forget_learning(&self) {
        {
            let db = self.db.lock();
            let _ = db.execute_batch("DELETE FROM launches; DELETE FROM launch_events; DELETE FROM choices; DELETE FROM meta WHERE k='imported_userassist';");
        }
        let mut m = self.m.lock();
        m.launches.clear();
        m.choices.clear();
        m.hours.clear();
    }

    // ---------- reminders & timers ----------

    pub fn add_reminder(&self, due: i64, text: &str) -> i64 {
        let db = self.db.lock();
        let _ = db.execute("INSERT INTO reminders(due,text) VALUES(?1,?2)", params![due, text]);
        db.last_insert_rowid()
    }

    pub fn reminders(&self) -> Vec<(i64, i64, String)> {
        let db = self.db.lock();
        let Ok(mut st) = db.prepare("SELECT id,due,text FROM reminders ORDER BY due") else { return vec![] };
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|r| r.flatten().collect()).unwrap_or_default()
    }

    pub fn delete_reminder(&self, id: i64) {
        let _ = self.db.lock().execute("DELETE FROM reminders WHERE id=?1", [id]);
    }

    // ---------- clipboard history ----------

    /// Adds a clip unless it equals the newest one; an older identical unpinned clip moves to the top.
    pub fn add_clip(&self, kind: &str, text: &str, path: Option<&str>) {
        let db = self.db.lock();
        let last: Option<String> = db.query_row("SELECT text FROM clips ORDER BY id DESC LIMIT 1", [], |r| r.get(0)).optional().ok().flatten();
        if last.as_deref() == Some(text) {
            return;
        }
        let _ = db.execute("DELETE FROM clips WHERE text=?1 AND pinned=0 AND kind=?2", params![text, kind]);
        let _ = db.execute("INSERT INTO clips(kind,text,path,ts) VALUES(?1,?2,?3,?4)", params![kind, text, path, now()]);
    }

    pub fn clips(&self, filter: Option<&str>, n: usize) -> Vec<Clip> {
        let db = self.db.lock();
        let map = |r: &rusqlite::Row| -> rusqlite::Result<Clip> {
            Ok(Clip { id: r.get(0)?, kind: r.get(1)?, text: r.get(2)?, path: r.get(3)?, ts: r.get(4)?, pinned: r.get::<_, i64>(5)? == 1 })
        };
        let cols = "SELECT id,kind,text,path,ts,pinned FROM clips";
        match filter.filter(|f| !f.trim().is_empty()) {
            None => {
                let Ok(mut st) = db.prepare(&format!("{cols} ORDER BY pinned DESC, id DESC LIMIT ?1")) else { return vec![] };
                st.query_map([n as i64], map).map(|r| r.flatten().collect()).unwrap_or_default()
            }
            Some(f) => {
                let Ok(mut st) = db.prepare(&format!("{cols} WHERE text LIKE ?1 ESCAPE '\\' ORDER BY pinned DESC, id DESC LIMIT ?2")) else { return vec![] };
                st.query_map(params![format!("%{}%", escape_like(f)), n as i64], map).map(|r| r.flatten().collect()).unwrap_or_default()
            }
        }
    }

    pub fn clip(&self, id: i64) -> Option<Clip> {
        self.db
            .lock()
            .query_row("SELECT id,kind,text,path,ts,pinned FROM clips WHERE id=?1", [id], |r| {
                Ok(Clip { id: r.get(0)?, kind: r.get(1)?, text: r.get(2)?, path: r.get(3)?, ts: r.get(4)?, pinned: r.get::<_, i64>(5)? == 1 })
            })
            .optional()
            .ok()
            .flatten()
    }

    pub fn pin_clip(&self, id: i64, pin: bool) {
        let _ = self.db.lock().execute("UPDATE clips SET pinned=?1 WHERE id=?2", params![pin as i64, id]);
    }

    pub fn delete_clip(&self, id: i64) -> Option<String> {
        let c = self.clip(id);
        let _ = self.db.lock().execute("DELETE FROM clips WHERE id=?1", [id]);
        c.and_then(|c| c.path.filter(|_| c.kind == "image"))
    }

    /// Drop unpinned clips older than `days` or beyond `max`; returns image files to delete.
    pub fn prune_clips(&self, days: i64, max: i64) -> Vec<String> {
        let db = self.db.lock();
        let cutoff = now() - days * 86400;
        let cond = "pinned=0 AND (ts<?1 OR id NOT IN (SELECT id FROM clips ORDER BY id DESC LIMIT ?2))";
        let files: Vec<String> = db
            .prepare(&format!("SELECT path FROM clips WHERE kind='image' AND {cond}"))
            .and_then(|mut st| st.query_map(params![cutoff, max], |r| r.get::<_, Option<String>>(0)).map(|r| r.flatten().flatten().collect()))
            .unwrap_or_default();
        let _ = db.execute(&format!("DELETE FROM clips WHERE {cond}"), params![cutoff, max]);
        files
    }

    // ---------- meta ----------

    pub fn meta(&self, k: &str) -> Option<String> {
        self.db.lock().query_row("SELECT v FROM meta WHERE k=?1", [k], |r| r.get(0)).optional().ok().flatten()
    }

    pub fn set_meta(&self, k: &str, v: &str) {
        let _ = self
            .db
            .lock()
            .execute("INSERT INTO meta(k,v) VALUES(?1,?2) ON CONFLICT(k) DO UPDATE SET v=?2", params![k, v]);
    }

    pub fn maintenance(&self) {
        let _ = self.db.lock().execute(
            "DELETE FROM launch_events WHERE rowid NOT IN (SELECT rowid FROM launch_events ORDER BY ts DESC LIMIT 5000)",
            [],
        );
    }
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn forgets() {
        let s = Store::in_memory();
        s.record_pick("app:x", "X", None, "x");
        s.add_history("from explorer", "explorer", None, 1.0);
        s.add_history("typed in glare", "glare", None, 1.0);
        assert!(s.boost("app:x", "x") > 0.0);
        s.forget_learning();
        assert_eq!(s.boost("app:x", "x"), 0.0);
        s.forget_imported_history();
        assert!(!s.has_history("from explorer") && s.has_history("typed in glare"));
    }

    #[test]
    fn learns_prefix_choice() {
        let s = Store::in_memory();
        s.record_pick("app:spotify", "Spotify", None, "sp");
        s.record_pick("app:spotify", "Spotify", None, "spo");
        assert!(s.boost("app:spotify", "s") > s.boost("app:steam", "s"));
        assert_eq!(s.learned_favorite("s").as_deref(), Some("app:spotify"));
        s.add_history("how to cook rice", "glare", None, 1.0);
        assert_eq!(s.history_completions("how to", 5), vec!["how to cook rice".to_string()]);
        s.add_clip("text", "hello world", None);
        s.add_clip("text", "second", None);
        s.add_clip("text", "hello world", None);
        let c = s.clips(None, 10);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].text, "hello world");
        assert_eq!(s.clips(Some("sec"), 10).len(), 1);
        let id = s.add_reminder(now() + 60, "tea");
        assert_eq!(s.reminders().len(), 1);
        s.delete_reminder(id);
        assert!(s.reminders().is_empty());
    }
}
