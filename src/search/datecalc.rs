//! Date & time math, offline: `days until 25 dec`, `days until christmas`, `how long until 18:00`,
//! `days since 1 jan`, `now + 90 min`, `18:30 - 9:15`, `18:30 + 2h`, `3 weeks from friday`,
//! `in 45 minutes`, `2 days ago`, `25 dec - 1 dec`, `what day is 25.12.2027`, `week number`.
//! Pure functions: the caller passes the current unix time and the local UTC offset.

#[derive(Clone, Debug, PartialEq)]
pub struct DateAnswer {
    pub title: String,
    pub detail: String,
    pub copy: String,
}

// ---------------------------------------------------------------- civil calendar (Howard Hinnant)

pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 0 = Monday
fn weekday(days: i64) -> u32 {
    (days + 3).rem_euclid(7) as u32
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
    }
}

const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

fn month_from(word: &str) -> Option<u32> {
    let w = word.trim_end_matches('.');
    if w.len() < 3 {
        return None;
    }
    let bg = ["януари", "февруари", "март", "април", "май", "юни", "юли", "август", "септември", "октомври", "ноември", "декември"];
    for (i, m) in MONTHS.iter().enumerate() {
        let ml = m.to_lowercase();
        if ml == w || (w.len() >= 3 && ml.starts_with(w) && (w.len() == 3 || w == "sept")) {
            return Some(i as u32 + 1);
        }
    }
    bg.iter().position(|m| *m == w || (w.chars().count() >= 3 && m.starts_with(w))).map(|i| i as u32 + 1)
}

fn weekday_from(word: &str) -> Option<u32> {
    let w = word.trim_end_matches('.');
    let bg = ["понеделник", "вторник", "сряда", "четвъртък", "петък", "събота", "неделя"];
    for (i, d) in WEEKDAYS.iter().enumerate() {
        let dl = d.to_lowercase();
        if dl == w || (w.len() == 3 && dl.starts_with(w)) || (w.len() >= 3 && dl.starts_with(w) && w.len() < dl.len() && w.len() >= 4) {
            return Some(i as u32);
        }
    }
    bg.iter().position(|d| *d == w).map(|i| i as u32)
}

// ---------------------------------------------------------------- moments & durations

#[derive(Clone, Copy, Debug, PartialEq)]
enum Moment {
    /// a calendar day (local)
    Date(i64),
    /// local seconds since the epoch
    DateTime(i64),
    /// clock time, seconds since local midnight
    Time(i64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Dur {
    secs: i64,
    months: i64,
}

#[derive(Clone, Copy, PartialEq)]
enum Lean {
    Future,
    Past,
    ThisYear,
}

struct Ctx {
    now: i64, // local seconds
}

impl Ctx {
    fn today(&self) -> i64 {
        self.now.div_euclid(86_400)
    }
}

fn parse_clock(s: &str) -> Option<i64> {
    let s = s.trim().replace('.', ":");
    let (body, pm, am) = if let Some(b) = s.strip_suffix("pm") {
        (b.trim().to_string(), true, false)
    } else if let Some(b) = s.strip_suffix("am") {
        (b.trim().to_string(), false, true)
    } else {
        (s.clone(), false, false)
    };
    if !pm && !am && !body.contains(':') {
        return None; // a bare "9" is a number, not a time
    }
    let (h, m) = match body.split_once(':') {
        Some((h, m)) => (h.trim().parse::<i64>().ok()?, m.trim().parse::<i64>().ok()?),
        None => (body.trim().parse::<i64>().ok()?, 0),
    };
    if body.split_once(':').map(|(_, m)| m.trim().len() != 2).unwrap_or(false) {
        return None;
    }
    let h = if pm && h < 12 { h + 12 } else if am && h == 12 { 0 } else { h };
    (h < 24 && m < 60 && h >= 0).then_some(h * 3600 + m * 60)
}

fn year_word(w: &str) -> Option<i64> {
    let y: i64 = w.trim_end_matches(',').parse().ok()?;
    (1000..=9999).contains(&y).then_some(y)
}

/// Resolve a month/day without a year to the next (or last) occurrence.
fn md(ctx: &Ctx, m: u32, d: u32, y: Option<i64>, lean: Lean) -> Option<i64> {
    if !(1..=12).contains(&m) || d == 0 {
        return None;
    }
    if let Some(y) = y {
        return (d <= days_in_month(y, m)).then(|| days_from_civil(y, m, d));
    }
    let (cy, _, _) = civil_from_days(ctx.today());
    let this = days_from_civil(cy, m, d.min(days_in_month(cy, m)));
    if d > 31 {
        return None;
    }
    Some(match lean {
        Lean::Future if this < ctx.today() => days_from_civil(cy + 1, m, d.min(days_in_month(cy + 1, m))),
        Lean::Past if this > ctx.today() => days_from_civil(cy - 1, m, d.min(days_in_month(cy - 1, m))),
        _ => this,
    })
}

fn parse_moment(ctx: &Ctx, s: &str, lean: Lean) -> Option<Moment> {
    let s = s.trim().trim_end_matches('?').trim();
    let s = s.strip_prefix("the ").unwrap_or(s);
    match s {
        "now" | "сега" => return Some(Moment::DateTime(ctx.now)),
        "today" | "днес" => return Some(Moment::Date(ctx.today())),
        "tomorrow" | "утре" => return Some(Moment::Date(ctx.today() + 1)),
        "yesterday" | "вчера" => return Some(Moment::Date(ctx.today() - 1)),
        "noon" | "midday" => return Some(Moment::Time(12 * 3600)),
        "midnight" => return Some(Moment::Time(0)),
        "christmas" | "xmas" | "коледа" => return md(ctx, 12, 25, None, lean).map(Moment::Date),
        "christmas eve" | "бъдни вечер" => return md(ctx, 12, 24, None, lean).map(Moment::Date),
        "new year" | "new years" | "new year's" | "new year's day" | "нова година" => {
            let (cy, _, _) = civil_from_days(ctx.today());
            return Some(Moment::Date(if lean == Lean::Past { days_from_civil(cy, 1, 1) } else { days_from_civil(cy + 1, 1, 1) }));
        }
        "new year's eve" | "new years eve" | "nye" => return md(ctx, 12, 31, None, lean).map(Moment::Date),
        "halloween" => return md(ctx, 10, 31, None, lean).map(Moment::Date),
        "valentine's day" | "valentines day" | "valentines" => return md(ctx, 2, 14, None, lean).map(Moment::Date),
        "end of the year" | "end of year" => {
            let (cy, _, _) = civil_from_days(ctx.today());
            return Some(Moment::Date(days_from_civil(cy, 12, 31)));
        }
        "end of the month" | "end of month" => {
            let (cy, cm, _) = civil_from_days(ctx.today());
            return Some(Moment::Date(days_from_civil(cy, cm, days_in_month(cy, cm))));
        }
        _ => {}
    }
    if let Some(t) = parse_clock(s) {
        return Some(Moment::Time(t));
    }
    let words: Vec<&str> = s.split_whitespace().collect();
    // weekdays: "friday", "next friday", "last friday", "this friday"
    match words.as_slice() {
        [w] | ["this", w] if weekday_from(w).is_some() => {
            let wd = weekday_from(w)? as i64;
            let today = ctx.today();
            let delta = (wd - weekday(today) as i64).rem_euclid(7);
            let delta = if lean == Lean::Past && delta != 0 { delta - 7 } else { delta };
            return Some(Moment::Date(today + delta));
        }
        ["next", w] if weekday_from(w).is_some() => {
            let wd = weekday_from(w)? as i64;
            let today = ctx.today();
            let mut delta = (wd - weekday(today) as i64).rem_euclid(7);
            if delta == 0 {
                delta = 7;
            }
            return Some(Moment::Date(today + delta));
        }
        ["last", w] if weekday_from(w).is_some() => {
            let wd = weekday_from(w)? as i64;
            let today = ctx.today();
            let mut delta = (weekday(today) as i64 - wd).rem_euclid(7);
            if delta == 0 {
                delta = 7;
            }
            return Some(Moment::Date(today - delta));
        }
        ["next", "week"] => return Some(Moment::Date(ctx.today() + 7)),
        ["last", "week"] => return Some(Moment::Date(ctx.today() - 7)),
        _ => {}
    }
    // "25 dec", "25 december 2026", "dec 25", "december 25, 2026", "25th of december"
    let cleaned: Vec<String> = words
        .iter()
        .filter(|w| **w != "of")
        .map(|w| w.trim_end_matches(',').trim_end_matches("st").trim_end_matches("nd").trim_end_matches("rd").trim_end_matches("th").to_string())
        .collect();
    let c: Vec<&str> = cleaned.iter().map(|s| s.as_str()).collect();
    let num = |w: &str| w.parse::<u32>().ok().filter(|d| (1..=31).contains(d));
    match c.as_slice() {
        [d, m] if num(d).is_some() && month_from(m).is_some() => return md(ctx, month_from(m)?, num(d)?, None, lean).map(Moment::Date),
        [m, d] if num(d).is_some() && month_from(m).is_some() => return md(ctx, month_from(m)?, num(d)?, None, lean).map(Moment::Date),
        [d, m, y] if num(d).is_some() && month_from(m).is_some() && year_word(y).is_some() => {
            return md(ctx, month_from(m)?, num(d)?, year_word(y), lean).map(Moment::Date)
        }
        [m, d, y] if num(d).is_some() && month_from(m).is_some() && year_word(y).is_some() => {
            return md(ctx, month_from(m)?, num(d)?, year_word(y), lean).map(Moment::Date)
        }
        [m] if month_from(m).is_some() && m.len() > 3 => return md(ctx, month_from(m)?, 1, None, lean).map(Moment::Date),
        _ => {}
    }
    // "2026-12-25", "25.12.2026", "25/12/2026", "25.12", "25/12"
    if words.len() == 1 {
        let w = words[0];
        if let [y, m, d] = w.split('-').collect::<Vec<_>>().as_slice() {
            if y.len() == 4 {
                return md(ctx, m.parse().ok()?, d.parse().ok()?, Some(y.parse().ok()?), lean).map(Moment::Date);
            }
        }
        for sep in ['.', '/'] {
            let parts: Vec<&str> = w.trim_end_matches('.').split(sep).collect();
            if parts.len() == 2 || parts.len() == 3 {
                let d: u32 = parts[0].parse().ok()?;
                let m: u32 = parts[1].parse().ok()?;
                let y = if parts.len() == 3 {
                    let y: i64 = parts[2].parse().ok()?;
                    Some(if y < 100 { 2000 + y } else { y })
                } else {
                    None
                };
                if parts[1].len() <= 2 && parts[0].len() <= 2 {
                    return md(ctx, m, d, y, lean).map(Moment::Date);
                }
            }
        }
    }
    None
}

fn unit_secs(u: &str) -> Option<(i64, i64)> {
    // (seconds, months)
    Some(match u.trim_end_matches('.') {
        "s" | "sec" | "secs" | "second" | "seconds" | "сек" | "секунда" | "секунди" => (1, 0),
        "m" | "min" | "mins" | "minute" | "minutes" | "мин" | "минута" | "минути" => (60, 0),
        "h" | "hr" | "hrs" | "hour" | "hours" | "ч" | "час" | "часа" => (3600, 0),
        "d" | "day" | "days" | "ден" | "дни" | "дена" => (86_400, 0),
        "w" | "wk" | "wks" | "week" | "weeks" | "седмица" | "седмици" => (604_800, 0),
        "mo" | "month" | "months" | "месец" | "месеца" => (0, 1),
        "y" | "yr" | "yrs" | "year" | "years" | "година" | "години" => (0, 12),
        _ => return None,
    })
}

/// "90 min", "1h30m", "2 hours and 15 minutes", "a week", "1.5 days"
fn parse_dur(s: &str) -> Option<Dur> {
    let s = s.trim().replace(" and ", " ").replace(',', " ");
    let mut d = Dur::default();
    let mut any = false;
    // split into number/unit pieces: "1h30m" -> 1 h 30 m
    let mut pieces: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_digit: Option<bool> = None;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !cur.is_empty() {
                pieces.push(std::mem::take(&mut cur));
            }
            cur_digit = None;
            continue;
        }
        let is_digit = ch.is_ascii_digit() || ch == '.';
        if cur_digit.is_some() && cur_digit != Some(is_digit) {
            pieces.push(std::mem::take(&mut cur));
        }
        cur.push(ch);
        cur_digit = Some(is_digit);
    }
    if !cur.is_empty() {
        pieces.push(cur);
    }
    let mut i = 0;
    while i < pieces.len() {
        let n: f64 = match pieces[i].as_str() {
            "a" | "an" | "one" => 1.0,
            "half" => 0.5,
            "two" => 2.0,
            "three" => 3.0,
            p => p.parse().ok()?,
        };
        let (secs, months) = unit_secs(pieces.get(i + 1)?)?;
        if months > 0 {
            if n.fract() != 0.0 {
                return None;
            }
            d.months += n as i64 * months;
        } else {
            d.secs += (n * secs as f64).round() as i64;
        }
        any = true;
        i += 2;
    }
    any.then_some(d)
}

fn add_months(day: i64, months: i64) -> i64 {
    let (y, m, d) = civil_from_days(day);
    let total = y * 12 + (m as i64 - 1) + months;
    let (ny, nm) = (total.div_euclid(12), (total.rem_euclid(12) + 1) as u32);
    days_from_civil(ny, nm, d.min(days_in_month(ny, nm)))
}

fn shift(ctx: &Ctx, m: Moment, d: Dur, sign: i64) -> Moment {
    let months = d.months * sign;
    let secs = d.secs * sign;
    match m {
        Moment::Date(day) => {
            let day = add_months(day, months);
            if secs % 86_400 == 0 {
                Moment::Date(day + secs / 86_400)
            } else {
                Moment::DateTime(day * 86_400 + secs)
            }
        }
        Moment::DateTime(t) => {
            let day = add_months(t.div_euclid(86_400), months);
            Moment::DateTime(day * 86_400 + t.rem_euclid(86_400) + secs)
        }
        Moment::Time(t) => {
            if months == 0 {
                let total = ctx.today() * 86_400 + t + secs;
                if total.div_euclid(86_400) == ctx.today() {
                    Moment::Time(t + secs)
                } else {
                    Moment::DateTime(total)
                }
            } else {
                Moment::DateTime(add_months(ctx.today(), months) * 86_400 + t + secs)
            }
        }
    }
}

// ---------------------------------------------------------------- formatting

fn fmt_date(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{}, {} {} {}", WEEKDAYS[weekday(day) as usize], d, MONTHS[m as usize - 1], y)
}

fn fmt_clock(secs: i64) -> String {
    let s = secs.rem_euclid(86_400);
    format!("{:02}:{:02}", s / 3600, (s % 3600) / 60)
}

fn fmt_moment(ctx: &Ctx, m: Moment) -> (String, String) {
    match m {
        Moment::Date(day) => (fmt_date(day), iso(day)),
        Moment::Time(t) => (fmt_clock(t), fmt_clock(t)),
        Moment::DateTime(t) => {
            let day = t.div_euclid(86_400);
            let clock = fmt_clock(t);
            let rel = match day - ctx.today() {
                0 => format!("{clock} today"),
                1 => format!("{clock} tomorrow"),
                -1 => format!("{clock} yesterday"),
                _ => format!("{} at {clock}", fmt_date(day)),
            };
            (rel, format!("{} {clock}", iso(day)))
        }
    }
}

fn iso(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}

fn plural(n: i64, one: &str) -> String {
    format!("{n} {one}{}", if n.abs() == 1 { "" } else { "s" })
}

fn fmt_span(secs: i64) -> String {
    let neg = secs < 0;
    let s = secs.abs();
    let (d, h, m) = (s / 86_400, (s % 86_400) / 3600, (s % 3600) / 60);
    let body = match (d, h, m) {
        (0, 0, 0) => format!("{} s", s),
        (0, 0, m) => format!("{m} min"),
        (0, h, 0) => format!("{h} h"),
        (0, h, m) => format!("{h} h {m} min"),
        (d, 0, 0) => plural(d, "day"),
        (d, h, _) => format!("{} {h} h", plural(d, "day")),
    };
    if neg {
        format!("−{body}")
    } else {
        body
    }
}

fn weeks_days(days: i64) -> String {
    let (w, d) = (days.abs() / 7, days.abs() % 7);
    match (w, d) {
        (0, _) => String::new(),
        (w, 0) => plural(w, "week"),
        (w, d) => format!("{} {}", plural(w, "week"), plural(d, "day")),
    }
}

fn to_secs(ctx: &Ctx, m: Moment, lean: Lean) -> i64 {
    match m {
        Moment::Date(d) => d * 86_400,
        Moment::DateTime(t) => t,
        Moment::Time(t) => {
            let today = ctx.today() * 86_400 + t;
            match lean {
                Lean::Future if today < ctx.now => today + 86_400,
                Lean::Past if today > ctx.now => today - 86_400,
                _ => today,
            }
        }
    }
}

/// Span from now to a moment, expressed the way it was asked ("days until", "hours until", "time until").
fn span_answer(ctx: &Ctx, target: Moment, unit: &str, lean: Lean) -> DateAnswer {
    let detail_when = fmt_moment(ctx, target).0;
    if let Moment::Date(day) = target {
        let days = if lean == Lean::Future { day - ctx.today() } else { ctx.today() - day };
        let (title, copy) = match unit {
            "weeks" => {
                let w = days as f64 / 7.0;
                (format!("{} weeks", crate::search::math::format((w * 10.0).round() / 10.0)), format!("{w:.1}"))
            }
            "months" => {
                let mo = days as f64 / 30.436875;
                (format!("{} months", crate::search::math::format((mo * 10.0).round() / 10.0)), format!("{mo:.1}"))
            }
            "hours" => (format!("{} hours", days * 24), (days * 24).to_string()),
            _ => (plural(days, "day"), days.to_string()),
        };
        let wd = weeks_days(days);
        let detail = if wd.is_empty() || unit != "days" { detail_when } else { format!("{wd} · {detail_when}") };
        return DateAnswer { title, detail, copy };
    }
    let t = to_secs(ctx, target, lean);
    let secs = if lean == Lean::Future { t - ctx.now } else { ctx.now - t };
    let title = match unit {
        "minutes" => format!("{} min", secs / 60),
        "hours" => format!("{} h", crate::search::math::format(((secs as f64 / 3600.0) * 10.0).round() / 10.0)),
        _ => fmt_span(secs),
    };
    let when = fmt_moment(ctx, Moment::DateTime(t)).0;
    DateAnswer { title: title.clone(), detail: when, copy: title }
}

// ---------------------------------------------------------------- entry

pub fn calculate(query: &str, now_unix: i64, utc_offset: i64) -> Option<DateAnswer> {
    let ctx = Ctx { now: now_unix + utc_offset };
    let mut q = query.trim().to_lowercase().replace('?', "");
    for p in ["how many ", "how much ", "how ", "what's ", "what is ", "колко "] {
        if let Some(r) = q.strip_prefix(p) {
            q = r.to_string();
        }
    }
    let q = q.trim();
    if q.len() < 3 {
        return None;
    }

    // week number
    if matches!(q, "week number" | "week" | "what week is it" | "which week is it" | "current week" | "седмица номер") {
        let today = ctx.today();
        let wd = weekday(today) as i64;
        let thursday = today - wd + 3;
        let (y, _, _) = civil_from_days(thursday);
        let week = (thursday - days_from_civil(y, 1, 1)) / 7 + 1;
        return Some(DateAnswer { title: format!("Week {week}"), detail: format!("{} · ISO week of {y}", fmt_date(today)), copy: week.to_string() });
    }

    // "days until X", "time until X", "hours till 18:00", "until friday", "how long until christmas"
    for (prefix, unit) in [
        ("days until ", "days"),
        ("days till ", "days"),
        ("days to ", "days"),
        ("days left until ", "days"),
        ("weeks until ", "weeks"),
        ("months until ", "months"),
        ("hours until ", "hours"),
        ("hours till ", "hours"),
        ("minutes until ", "minutes"),
        ("minutes till ", "minutes"),
        ("time until ", "time"),
        ("time till ", "time"),
        ("long until ", "time"),
        ("long till ", "time"),
        ("until ", "days"),
        ("дни до ", "days"),
    ] {
        if let Some(rest) = q.strip_prefix(prefix) {
            let m = parse_moment(&ctx, rest, Lean::Future)?;
            let unit = if prefix == "until " && matches!(m, Moment::Time(_)) { "time" } else { unit };
            return Some(span_answer(&ctx, m, unit, Lean::Future));
        }
    }
    for (prefix, unit) in [("days since ", "days"), ("weeks since ", "weeks"), ("months since ", "months"), ("hours since ", "hours"), ("time since ", "time"), ("long since ", "time"), ("дни от ", "days")] {
        if let Some(rest) = q.strip_prefix(prefix) {
            let m = parse_moment(&ctx, rest, Lean::Past)?;
            return Some(span_answer(&ctx, m, unit, Lean::Past));
        }
    }
    if let Some(rest) = q.strip_prefix("long ago was ") {
        let m = parse_moment(&ctx, rest, Lean::Past)?;
        return Some(span_answer(&ctx, m, "days", Lean::Past));
    }

    // "what day is X"
    for prefix in ["what day is ", "what day was ", "which day is ", "what day of the week is ", "day of "] {
        if let Some(rest) = q.strip_prefix(prefix) {
            let m = parse_moment(&ctx, rest, Lean::ThisYear)?;
            let day = match m {
                Moment::Date(d) => d,
                Moment::DateTime(t) => t.div_euclid(86_400),
                Moment::Time(_) => return None,
            };
            return Some(DateAnswer { title: WEEKDAYS[weekday(day) as usize].to_string(), detail: fmt_date(day), copy: WEEKDAYS[weekday(day) as usize].to_string() });
        }
    }

    // "in 45 minutes", "45 minutes from now", "2 days ago", "3 weeks from friday", "2 days before christmas"
    if let Some(rest) = q.strip_prefix("in ") {
        if let Some(d) = parse_dur(rest) {
            let m = shift(&ctx, Moment::DateTime(ctx.now), d, 1);
            let (title, copy) = fmt_moment(&ctx, m);
            return Some(DateAnswer { title, detail: format!("now + {}", rest.trim()), copy });
        }
    }
    if let Some(rest) = q.strip_suffix(" ago") {
        let d = parse_dur(rest)?;
        let base = if d.secs % 86_400 == 0 { Moment::Date(ctx.today()) } else { Moment::DateTime(ctx.now) };
        let m = shift(&ctx, base, d, -1);
        let (title, copy) = fmt_moment(&ctx, m);
        return Some(DateAnswer { title, detail: format!("{} ago", rest.trim()), copy });
    }
    for (sep, sign) in [(" from ", 1i64), (" after ", 1), (" before ", -1), (" след ", 1), (" преди ", -1)] {
        if let Some(i) = q.find(sep) {
            let (a, b) = (&q[..i], &q[i + sep.len()..]);
            if let Some(d) = parse_dur(a) {
                let base = if b.trim() == "now" {
                    Moment::DateTime(ctx.now)
                } else {
                    parse_moment(&ctx, b, if sign > 0 { Lean::Future } else { Lean::ThisYear })?
                };
                let m = shift(&ctx, base, d, sign);
                let (title, copy) = fmt_moment(&ctx, m);
                return Some(DateAnswer { title, detail: format!("{}{sep}{}", a.trim(), fmt_moment(&ctx, base).0), copy });
            }
        }
    }

    // "X + D", "X - D", "X - Y"
    for (i, ch) in q.char_indices().rev() {
        if (ch == '+' || ch == '-') && i > 0 {
            let (a, b) = (q[..i].trim(), q[i + 1..].trim());
            if a.is_empty() || b.is_empty() {
                continue;
            }
            let sign = if ch == '+' { 1 } else { -1 };
            let Some(base) = parse_moment(&ctx, a, Lean::ThisYear) else { continue };
            if let Some(d) = parse_dur(b) {
                let m = shift(&ctx, base, d, sign);
                let (title, copy) = fmt_moment(&ctx, m);
                return Some(DateAnswer { title, detail: format!("{} {ch} {b}", fmt_moment(&ctx, base).0), copy });
            }
            if sign < 0 {
                let other = parse_moment(&ctx, b, Lean::ThisYear)?;
                return match (base, other) {
                    (Moment::Time(x), Moment::Time(y)) => {
                        let span = fmt_span(x - y);
                        Some(DateAnswer { title: span.clone(), detail: format!("{} − {}", fmt_clock(x), fmt_clock(y)), copy: span })
                    }
                    (Moment::Date(x), Moment::Date(y)) => {
                        let days = x - y;
                        let wd = weeks_days(days);
                        Some(DateAnswer {
                            title: plural(days, "day"),
                            detail: format!("{} − {}{}", fmt_date(x), fmt_date(y), if wd.is_empty() { String::new() } else { format!(" · {wd}") }),
                            copy: days.to_string(),
                        })
                    }
                    (x, y) => {
                        let span = fmt_span(to_secs(&ctx, x, Lean::ThisYear) - to_secs(&ctx, y, Lean::ThisYear));
                        Some(DateAnswer { title: span.clone(), detail: format!("{} − {}", fmt_moment(&ctx, x).0, fmt_moment(&ctx, y).0), copy: span })
                    }
                };
            }
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // Saturday 2026-11-28 12:02 local (UTC+2)
    fn now() -> (i64, i64) {
        let off = 7200;
        let local = days_from_civil(2026, 11, 28) * 86_400 + 12 * 3600 + 2 * 60;
        (local - off, off)
    }
    fn t(q: &str) -> String {
        let (n, o) = now();
        calculate(q, n, o).map(|a| a.title).unwrap_or_else(|| "-".into())
    }
    fn d(q: &str) -> String {
        let (n, o) = now();
        calculate(q, n, o).map(|a| a.detail).unwrap_or_else(|| "-".into())
    }

    #[test]
    fn calendar() {
        assert_eq!(civil_from_days(days_from_civil(2026, 11, 28)), (2026, 11, 28));
        assert_eq!(weekday(days_from_civil(2026, 11, 28)), 5); // Saturday
        assert_eq!(days_from_civil(1970, 1, 1), 0);
    }

    #[test]
    fn spans() {
        assert_eq!(t("days until 25 dec"), "27 days");
        assert_eq!(t("days until christmas"), "27 days");
        assert_eq!(t("how many days until christmas?"), "27 days");
        assert_eq!(d("days until christmas"), "3 weeks 6 days · Friday, 25 December 2026");
        assert_eq!(t("days until 1 jan"), "34 days");
        assert_eq!(t("days until new year"), "34 days");
        assert_eq!(t("days since 1 nov"), "27 days");
        assert_eq!(t("how long until 18:00"), "5 h 58 min");
        assert_eq!(t("until 13:00"), "58 min");
        assert_eq!(t("time until 9:00"), "20 h 58 min");
        assert_eq!(t("days until 25.12.2027"), "392 days");
        assert_eq!(t("days until friday"), "6 days");
    }

    #[test]
    fn arithmetic() {
        assert_eq!(t("now + 90 min"), "13:32 today");
        assert_eq!(t("now + 12 hours"), "00:02 tomorrow");
        assert_eq!(t("18:30 - 9:15"), "9 h 15 min");
        assert_eq!(t("18:30 + 2h"), "20:30");
        assert_eq!(t("9:15am + 45 min"), "10:00");
        assert_eq!(t("3 weeks from friday"), "Friday, 25 December 2026");
        assert_eq!(t("2 days before christmas"), "Wednesday, 23 December 2026");
        assert_eq!(t("in 45 minutes"), "12:47 today");
        assert_eq!(t("2 days ago"), "Thursday, 26 November 2026");
        assert_eq!(t("today + 1 month"), "Monday, 28 December 2026");
        assert_eq!(t("31 jan + 1 month"), "Saturday, 28 February 2026");
        assert_eq!(t("25 dec - 1 dec"), "24 days");
        assert_eq!(t("what day is 25.12.2027"), "Saturday");
        assert_eq!(t("week number"), "Week 48");
        assert_eq!(t("1h30m from now"), "13:32 today");
    }

    #[test]
    fn not_dates() {
        for q in ["friday", "25 dec", "18:30", "spotify", "2+2", "5 - 3", "chrome - beta", "in", "dec"] {
            assert_eq!(t(q), "-", "{q}");
        }
    }
}
