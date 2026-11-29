//! Quick Actions: timers & reminders, system controls, quick create, your own Quick Keys.
//! Pure parsing + result building; the Windows layer executes the actions.

use super::engine::Provider;
use super::result::*;
use super::store::now;
use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

/// "5m", "5 min", "1h30m", "90s", "1.5 hours", "2 мин" -> seconds
pub fn parse_duration(s: &str) -> Option<u64> {
    let s = s.trim().to_lowercase();
    if s.is_empty() {
        return None;
    }
    let mut total = 0f64;
    let mut num = String::new();
    let mut unit = String::new();
    let mut any = false;
    let flush = |num: &mut String, unit: &mut String, total: &mut f64, any: &mut bool| -> bool {
        if num.is_empty() {
            return unit.trim().is_empty();
        }
        let n: f64 = match num.replace(',', ".").parse() {
            Ok(n) => n,
            Err(_) => return false,
        };
        let mult = match unit.trim() {
            "" | "m" | "min" | "mins" | "minute" | "minutes" | "мин" | "минути" | "минута" => 60.0,
            "s" | "sec" | "secs" | "second" | "seconds" | "сек" | "секунди" => 1.0,
            "h" | "hr" | "hrs" | "hour" | "hours" | "ч" | "час" | "часа" => 3600.0,
            _ => return false,
        };
        *total += n * mult;
        *any = true;
        num.clear();
        unit.clear();
        true
    };
    for c in s.chars() {
        if c.is_ascii_digit() || c == '.' || c == ',' {
            if !unit.trim().is_empty() && !flush(&mut num, &mut unit, &mut total, &mut any) {
                return None;
            }
            unit.clear();
            num.push(c);
        } else if c.is_alphabetic() {
            unit.push(c);
        } else if c == ' ' {
            if !unit.is_empty() {
                unit.push(' ');
            }
        } else {
            return None;
        }
    }
    if !flush(&mut num, &mut unit, &mut total, &mut any) || !any || total <= 0.0 {
        return None;
    }
    Some(total.round() as u64)
}

pub fn fmt_duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    match (h, m, s) {
        (0, 0, s) => format!("{s} s"),
        (0, m, 0) => format!("{m} min"),
        (0, m, s) => format!("{m} min {s} s"),
        (h, 0, _) => format!("{h} h"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

/// "18:30", "6pm", "9", "9:15am" -> (hour, minute)
fn parse_clock(s: &str) -> Option<(u32, u32)> {
    let s = s.trim().to_lowercase().replace('.', ":");
    let (body, pm, am) = if let Some(b) = s.strip_suffix("pm") {
        (b.trim().to_string(), true, false)
    } else if let Some(b) = s.strip_suffix("am") {
        (b.trim().to_string(), false, true)
    } else {
        (s.clone(), false, false)
    };
    let (h, m) = match body.split_once(':') {
        Some((h, m)) => (h.trim().parse::<u32>().ok()?, m.trim().parse::<u32>().ok()?),
        None => (body.trim().parse::<u32>().ok()?, 0),
    };
    let h = if pm && h < 12 { h + 12 } else if am && h == 12 { 0 } else { h };
    (h < 24 && m < 60).then_some((h, m))
}

/// Parse "remind me in 10 min to call mom", "remind me at 18:30 to train",
/// "remind me tomorrow at 9 to pay rent". `utc_offset` in seconds. Returns (due unix, text).
pub fn parse_reminder(q: &str, utc_offset: i64) -> Option<(i64, String)> {
    let l = q.trim().to_lowercase();
    let rest = l.strip_prefix("remind me").or_else(|| l.strip_prefix("reminder")).or_else(|| l.strip_prefix("напомни ми"))?.trim();
    let orig_rest = &q.trim()[q.trim().len() - rest.len()..];
    // split "<when> to <what>"
    let (when, what) = match rest.find(" to ").or_else(|| rest.find(" да ")) {
        Some(i) => (&rest[..i], orig_rest[i + 4..].trim()),
        None => (rest, ""),
    };
    let text = if what.is_empty() { "Reminder".to_string() } else { what.to_string() };
    let when = when.trim();
    if let Some(d) = when.strip_prefix("in ").or_else(|| when.strip_prefix("след ")) {
        return Some((now() + parse_duration(d)? as i64, text));
    }
    let (tomorrow, clock) = if let Some(c) = when.strip_prefix("tomorrow at ").or_else(|| when.strip_prefix("утре в ")) {
        (true, c)
    } else if let Some(c) = when.strip_prefix("at ").or_else(|| when.strip_prefix("в ")) {
        (false, c)
    } else {
        return None;
    };
    let (h, m) = parse_clock(clock)?;
    let local_now = now() + utc_offset;
    let day_start = local_now - local_now.rem_euclid(86400);
    let mut due_local = day_start + (h * 3600 + m * 60) as i64;
    if tomorrow {
        due_local += 86400;
    } else if due_local <= local_now {
        due_local += 86400; // that time already passed today
    }
    Some((due_local - utc_offset, text))
}

pub fn fmt_clock(unix: i64, utc_offset: i64) -> String {
    let l = (unix + utc_offset).rem_euclid(86400);
    format!("{:02}:{:02}", l / 3600, (l % 3600) / 60)
}

struct Sys {
    id: &'static str,
    title: &'static str,
    keywords: &'static str,
    glyph: char,
    confirm: bool,
}

const SYSTEM: &[Sys] = &[
    Sys { id: "lock", title: "Lock PC", keywords: "lock screen заключи", glyph: '\u{E72E}', confirm: false },
    Sys { id: "sleep", title: "Sleep", keywords: "sleep suspend заспиване", glyph: '\u{E708}', confirm: false },
    Sys { id: "restart", title: "Restart", keywords: "restart reboot рестарт", glyph: '\u{E777}', confirm: true },
    Sys { id: "shutdown", title: "Shut down", keywords: "shutdown shut down power off turn off изключи", glyph: '\u{E7E8}', confirm: true },
    Sys { id: "signout", title: "Sign out", keywords: "sign out log off logout", glyph: '\u{F3B1}', confirm: true },
    Sys { id: "vol_up", title: "Volume up", keywords: "volume up louder sound звук", glyph: '\u{E995}', confirm: false },
    Sys { id: "vol_down", title: "Volume down", keywords: "volume down quieter sound", glyph: '\u{E993}', confirm: false },
    Sys { id: "mute", title: "Mute / unmute", keywords: "mute unmute silence sound", glyph: '\u{E74F}', confirm: false },
    Sys { id: "play", title: "Play / pause", keywords: "play pause music media", glyph: '\u{E768}', confirm: false },
    Sys { id: "next", title: "Next track", keywords: "next track skip song media", glyph: '\u{E893}', confirm: false },
    Sys { id: "prev", title: "Previous track", keywords: "previous track back song media", glyph: '\u{E892}', confirm: false },
    Sys { id: "wifi_on", title: "Turn Wi-Fi on", keywords: "wifi wi-fi wireless on enable вайфай", glyph: '\u{E701}', confirm: false },
    Sys { id: "wifi_off", title: "Turn Wi-Fi off", keywords: "wifi wi-fi wireless off disable вайфай", glyph: '\u{EB5E}', confirm: false },
    Sys { id: "bt_on", title: "Turn Bluetooth on", keywords: "bluetooth bt on enable блутут", glyph: '\u{E702}', confirm: false },
    Sys { id: "bt_off", title: "Turn Bluetooth off", keywords: "bluetooth bt off disable блутут", glyph: '\u{E702}', confirm: false },
    Sys { id: "dark", title: "Dark mode", keywords: "dark mode theme night тъмен", glyph: '\u{E708}', confirm: false },
    Sys { id: "light", title: "Light mode", keywords: "light mode theme day светъл", glyph: '\u{E706}', confirm: false },
    Sys { id: "empty_bin", title: "Empty Recycle Bin", keywords: "empty recycle bin trash кошче", glyph: '\u{E74D}', confirm: true },
    Sys { id: "screenshot", title: "Take a screenshot", keywords: "screenshot snip screen capture снимка", glyph: '\u{E722}', confirm: false },
    Sys { id: "airplane_on", title: "Airplane mode on", keywords: "airplane flight mode radios off самолет", glyph: '\u{E709}', confirm: false },
    Sys { id: "airplane_off", title: "Airplane mode off", keywords: "airplane flight mode radios on самолет", glyph: '\u{E709}', confirm: false },
    Sys { id: "hotspot_on", title: "Mobile hotspot on", keywords: "hotspot tethering share internet wifi точка", glyph: '\u{E704}', confirm: false },
    Sys { id: "hotspot_off", title: "Mobile hotspot off", keywords: "hotspot tethering share internet", glyph: '\u{E704}', confirm: false },
    Sys { id: "quick_settings", title: "Quick Settings", keywords: "quick settings action center toggles", glyph: '\u{E8B8}', confirm: false },
    Sys { id: "notifications", title: "Notification center", keywords: "notifications calendar известия", glyph: '\u{E7E7}', confirm: false },
    Sys { id: "project", title: "Project / second screen", keywords: "project display duplicate extend second screen monitor проектиране", glyph: '\u{E7F4}', confirm: false },
    Sys { id: "cast", title: "Cast to a wireless display", keywords: "cast miracast wireless display tv", glyph: '\u{EC15}', confirm: false },
    Sys { id: "emoji_panel", title: "Emoji panel", keywords: "emoji panel kaomoji symbols gif", glyph: '\u{E76E}', confirm: false },
    Sys { id: "win_clipboard", title: "Windows clipboard history", keywords: "windows clipboard history win v", glyph: '\u{E77F}', confirm: false },
    Sys { id: "live_captions", title: "Live captions", keywords: "live captions subtitles", glyph: '\u{ED1E}', confirm: false },
    Sys { id: "voice_typing", title: "Voice typing", keywords: "voice typing dictation speech", glyph: '\u{E720}', confirm: false },
    Sys { id: "task_view", title: "Task view", keywords: "task view virtual desktops windows", glyph: '\u{E7C4}', confirm: false },
    Sys { id: "show_desktop", title: "Show desktop", keywords: "show desktop minimize all", glyph: '\u{E7F8}', confirm: false },
    Sys { id: "widgets", title: "Widgets", keywords: "widgets news weather board", glyph: '\u{F246}', confirm: false },
    Sys { id: "magnifier", title: "Magnifier", keywords: "magnifier zoom screen лупа", glyph: '\u{E71E}', confirm: false },
    Sys { id: "restart_explorer", title: "Restart Windows Explorer", keywords: "restart explorer taskbar frozen fix", glyph: '\u{E777}', confirm: false },
];

const FOLDERS: &[(&str, &str, &str)] = &[
    ("Downloads", "shell:Downloads", "downloads изтегляния"),
    ("Documents", "shell:Personal", "documents документи"),
    ("Desktop", "shell:Desktop", "desktop работен плот"),
    ("Pictures", "shell:My Pictures", "pictures photos снимки"),
    ("Music", "shell:My Music", "music музика"),
    ("Videos", "shell:My Video", "videos видео"),
    ("AppData", "shell:AppData", "appdata roaming"),
    ("Local AppData", "shell:Local AppData", "localappdata local"),
    ("Temp folder", "%TEMP%", "temp temporary"),
    ("Startup folder", "shell:Startup", "startup autostart"),
    ("Recycle Bin", "shell:RecycleBinFolder", "recycle bin trash кошче"),
    ("This PC", "shell:MyComputerFolder", "this pc my computer drives"),
];

pub struct QuickProvider {
    /// shared with the settings window's Quick Keys editor (changes apply at once)
    pub quick_keys: std::sync::Arc<parking_lot::RwLock<BTreeMap<String, String>>>,
    pub utc_offset: i64,
    pub notes_path: String,
    pub store: std::sync::Arc<super::store::Store>,
}

impl QuickProvider {
    fn sys(&self, s: &Sys, score: f64) -> SearchResult {
        let mut r = SearchResult::new(format!("sys:{}", s.id), s.title, Category::Actions)
            .sub(if s.confirm { "Action · press Enter twice" } else { "Action" })
            .score(score)
            .icon(Icon::Glyph(s.glyph))
            .action(Action::System(s.id.to_string()))
            .completion(s.title);
        if s.confirm {
            r = r.confirm();
        }
        r
    }
}

impl Provider for QuickProvider {
    fn name(&self) -> &'static str {
        "quick"
    }
    fn accepts(&self, q: &Query) -> bool {
        matches!(q.filter, Filter::None | Filter::Actions) && q.prefix.is_none()
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        let text = q.text.trim();
        let lower = text.to_lowercase();
        let listing = q.filter == Filter::Actions;

        // ---- timers ----
        let timer_body = lower
            .strip_prefix("timer ")
            .or_else(|| lower.strip_prefix("set timer "))
            .or_else(|| lower.strip_prefix("set a timer for "))
            .or_else(|| lower.strip_prefix("таймер "))
            .or_else(|| lower.strip_suffix(" timer"));
        if let Some(secs) = timer_body.and_then(parse_duration) {
            out.push(
                SearchResult::new(format!("timer:{secs}"), format!("Start a {} timer", fmt_duration(secs)), Category::Actions)
                    .sub("Notifies you when it's done")
                    .score(1.0)
                    .icon(Icon::Glyph('\u{E916}'))
                    .action(Action::Timer { secs, label: format!("{} timer", fmt_duration(secs)) })
                    .not_learnable(),
            );
        }
        if let Some((due, what)) = parse_reminder(text, self.utc_offset) {
            let left = due - now();
            let when = if left <= 6 * 3600 {
                format!("in {} (at {})", fmt_duration(left.max(0) as u64), fmt_clock(due, self.utc_offset))
            } else if left < 86400 {
                format!("at {}", fmt_clock(due, self.utc_offset))
            } else {
                format!("tomorrow at {}", fmt_clock(due, self.utc_offset))
            };
            out.push(
                SearchResult::new(format!("remind:{due}"), format!("Remind me {when}: {what}"), Category::Actions)
                    .sub("Reminder · survives restarts")
                    .score(1.0)
                    .icon(Icon::Glyph('\u{E823}'))
                    .action(Action::Remind { due, text: what })
                    .not_learnable(),
            );
        }
        // running timers / reminders: "timers", "reminders", or the Actions list
        if listing || ["timer", "timers", "reminder", "reminders", "таймер"].contains(&lower.as_str()) {
            for (id, due, label) in self.store.reminders() {
                let left = (due - now()).max(0) as u64;
                out.push(
                    SearchResult::new(format!("rem:{id}"), label, Category::Actions)
                        .sub(format!("in {} · at {} · Enter cancels", fmt_duration(left), fmt_clock(due, self.utc_offset)))
                        .score(0.95)
                        .icon(Icon::Glyph('\u{E916}'))
                        .action(Action::CancelReminder(id))
                        .not_learnable(),
                );
            }
        }

        // ---- notes ----
        if let Some(note) = text.strip_prefix("note ").or_else(|| text.strip_prefix("бележка ")) {
            if !note.trim().is_empty() {
                out.push(
                    SearchResult::new("note:add", format!("Add note: {}", note.trim()), Category::Actions)
                        .sub(format!("Appends to {}", self.notes_path))
                        .score(1.0)
                        .icon(Icon::Glyph('\u{E70B}'))
                        .action(Action::Note(note.trim().to_string()))
                        .not_learnable(),
                );
            }
        }
        if listing || q.score("Notes") >= 0.8 {
            out.push(
                SearchResult::new("note:open", "Open notes", Category::Actions)
                    .sub(self.notes_path.clone())
                    .score(q.score("Notes").max(0.5))
                    .icon(Icon::Glyph('\u{E70B}'))
                    .action(Action::Open(self.notes_path.clone()))
                    .completion("Notes"),
            );
        }

        // ---- email ----
        if let Some(rest) = text.strip_prefix("email ").or_else(|| text.strip_prefix("mail ")) {
            let (to, subject) = rest.split_once(' ').unwrap_or((rest, ""));
            if to.contains('@') {
                let url = format!("mailto:{}?subject={}", to, subject.replace(' ', "%20"));
                out.push(
                    SearchResult::new(format!("mail:{to}"), format!("Email {to}"), Category::Actions)
                        .sub(if subject.is_empty() { "New email".to_string() } else { format!("Subject: {subject}") })
                        .score(1.0)
                        .icon(Icon::Glyph('\u{E715}'))
                        .action(Action::Run { target: url, args: None }),
                );
            }
        }

        // ---- Quick Keys: "yt cats", "gh" ----
        let (first, rest) = text.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((text, ""));
        let keys = self.quick_keys.read().clone();
        if let Some(t) = keys.get(&first.to_lowercase()) {
            let target = if t.contains("{q}") { t.replace("{q}", &url_encode(rest)) } else { t.clone() };
            if !(t.contains("{q}") && rest.is_empty()) {
                out.push(
                    SearchResult::new(format!("qk:{first}"), if rest.is_empty() { format!("{first} → {t}") } else { format!("{first}: {rest}") }, Category::Actions)
                        .sub(format!("Quick Key · {}", target))
                        .score(0.99)
                        .icon(Icon::Glyph('\u{E8A7}'))
                        .action(Action::Run { target, args: None })
                        .not_learnable(),
                );
            }
        }
        if listing {
            for (k, v) in &keys {
                out.push(
                    SearchResult::new(format!("qk:{k}"), format!("{k} → {v}"), Category::Actions)
                        .sub("Quick Key (edit in settings)")
                        .score(0.3)
                        .icon(Icon::Glyph('\u{E8A7}'))
                        .action(Action::SetQuery(format!("{k} "))),
                );
            }
        }

        // ---- system controls & folders ----
        for s in SYSTEM {
            let mut sc = q.score(s.title);
            if sc < 0.6 && !q.norm.is_empty() {
                let words: Vec<&str> = q.norm.split(' ').filter(|w| !w.is_empty()).collect();
                if words.iter().all(|w| s.keywords.split(' ').any(|k| k.starts_with(w))) {
                    sc = sc.max(0.62);
                }
            }
            if listing && q.is_empty() {
                sc = 0.56;
            }
            if sc > 0.5 {
                out.push(self.sys(s, sc));
            }
        }
        for (name, target, kw) in FOLDERS {
            let mut sc = q.score(name);
            if sc < 0.6 && !q.norm.is_empty() && kw.split(' ').any(|k| k.starts_with(q.norm.as_str())) {
                sc = 0.6;
            }
            if listing && q.is_empty() {
                sc = 0.56;
            }
            if sc > 0.55 {
                out.push(
                    SearchResult::new(format!("folder:{name}"), *name, Category::Actions)
                        .sub("Open folder")
                        .score(sc)
                        .icon(Icon::Glyph('\u{E8B7}'))
                        .action(Action::Run { target: target.to_string(), args: None })
                        .completion(*name),
                );
            }
        }
        if listing && q.is_empty() {
            out.push(
                SearchResult::new("hint:timer", "Type “timer 10m” or “remind me at 18:30 to train”", Category::Actions)
                    .score(0.2)
                    .icon(Icon::Glyph('\u{E916}'))
                    .action(Action::SetQuery("timer ".into()))
                    .not_learnable(),
            );
        }
        out
    }
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn durations() {
        assert_eq!(parse_duration("5m"), Some(300));
        assert_eq!(parse_duration("5 min"), Some(300));
        assert_eq!(parse_duration("1h30m"), Some(5400));
        assert_eq!(parse_duration("90s"), Some(90));
        assert_eq!(parse_duration("1.5 hours"), Some(5400));
        assert_eq!(parse_duration("10"), Some(600));
        assert_eq!(parse_duration("abc"), None);
        assert_eq!(parse_duration("5 apples"), None);
    }
    #[test]
    fn actions_list() {
        let p = QuickProvider { quick_keys: Default::default(), utc_offset: 0, notes_path: "n.md".into(), store: std::sync::Arc::new(crate::search::store::Store::in_memory()) };
        let q = Query::parse("", Filter::Actions);
        let n = p.search(&q, &AtomicBool::new(false)).len();
        assert!(n > 20, "{n}");
    }
    #[test]
    fn reminders() {
        let (due, t) = parse_reminder("remind me in 10 min to Call Mom", 7200).unwrap();
        assert!((due - now() - 600).abs() <= 1);
        assert_eq!(t, "Call Mom");
        let (due, t) = parse_reminder("remind me at 18:30 to train", 7200).unwrap();
        assert_eq!(fmt_clock(due, 7200), "18:30");
        assert_eq!(t, "train");
        assert!(parse_reminder("remind me tomorrow at 9am to pay rent", 0).is_some());
        assert!(parse_reminder("hello", 0).is_none());
    }
}
