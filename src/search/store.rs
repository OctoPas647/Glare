//! Everything Glare learns, in one local SQLite file: what you open, which result you pick for which
//! letters, your searches. In-memory mirrors make ranking lookups free on the hot path.

use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const HALF_LIFE_DAYS: f64 = 30.0;
const MAX_PREFIX: usize = 12;

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn decayed(count: f64, last: i64, now: i64) -> f64 {
    if last == 0 {
        count
    } else {
        count * 0.5f64.powf((now - last) as f64 / (86400.0 * HALF_LIFE_DAYS))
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
        let _ = db.execute(
            "INSERT INTO launches(key,title,path,count,last) VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(key) DO UPDATE SET title=?2,path=?3,count=?4,last=?5",
            params![key, title, path, count, now],
        );
        let _ = db.execute("INSERT INTO launch_events(key,ts) VALUES(?1,?2)", params![key, now]);

        let q: Vec<char> = query_norm.trim().chars().collect();
        if q.is_empty() {
            return;
        }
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
    fn learns_prefix_choice() {
        let s = Store::in_memory();
        s.record_pick("app:spotify", "Spotify", None, "sp");
        s.record_pick("app:spotify", "Spotify", None, "spo");
        assert!(s.boost("app:spotify", "s") > s.boost("app:steam", "s"));
        assert_eq!(s.learned_favorite("s").as_deref(), Some("app:spotify"));
        s.add_history("how to cook rice", "glare", None, 1.0);
        assert_eq!(s.history_completions("how to", 5), vec!["how to cook rice".to_string()]);
    }
}
