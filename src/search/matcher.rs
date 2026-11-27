//! Spotlight-style matching: exact > prefix > word start > initials > substring > fuzzy.
//! Pure Rust, no allocation-heavy work on the hot path beyond lowercasing.

/// Lowercase and strip common Latin diacritics (é -> e). Cyrillic is kept as is.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        for l in c.to_lowercase() {
            out.push(fold(l));
        }
    }
    out
}

fn fold(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => 'a',
        'ç' | 'č' | 'ć' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' => 'i',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' => 'u',
        'ý' | 'ÿ' => 'y',
        'š' | 'ś' => 's',
        'ž' | 'ź' | 'ż' => 'z',
        'ř' => 'r',
        'ł' => 'l',
        'ß' => 's',
        'ѝ' => 'и',
        _ => c,
    }
}

fn is_sep(c: char) -> bool {
    matches!(c, ' ' | '-' | '_' | '.' | '\\' | '/' | '(' | ')' | '&' | ',' | ':' | '+')
}

fn words(t: &str) -> Vec<&str> {
    t.split(is_sep).filter(|w| !w.is_empty()).collect()
}

/// Initials of words and CamelCase humps: "Visual Studio Code" -> "vsc", "PowerShell" -> "ps".
pub fn initials(original: &str) -> String {
    let mut out = String::new();
    let mut prev = ' ';
    for c in original.chars() {
        if c.is_alphanumeric() && (is_sep(prev) || (c.is_uppercase() && prev.is_lowercase())) {
            out.extend(c.to_lowercase());
        }
        prev = c;
    }
    normalize(&out)
}

/// Score a candidate against a query. 0 = no match, 1 = perfect.
/// `t` and `q` must already be normalized; `original` is the raw candidate (for initials).
pub fn score_norm(original: &str, t: &str, q: &str) -> f64 {
    let q = q.trim();
    if q.is_empty() || t.is_empty() {
        return 0.0;
    }
    let (ql, tl) = (q.chars().count() as f64, t.chars().count() as f64);
    if t == q {
        return 1.0;
    }
    if t.starts_with(q) {
        return 0.9 + 0.08 * ql / tl;
    }
    let tw = words(t);
    let qw: Vec<&str> = q.split(' ').filter(|w| !w.is_empty()).collect();
    if qw.len() > 1 && qw.iter().all(|w| tw.iter().any(|x| x.starts_with(w))) {
        return 0.78 + 0.05 * ql / tl;
    }
    if tw.iter().any(|w| w.starts_with(q)) {
        return 0.8 + 0.05 * ql / tl;
    }
    if ql >= 2.0 && initials(original).starts_with(q) {
        return 0.76;
    }
    if t.contains(q) {
        return 0.6 + 0.1 * ql / tl;
    }
    // fuzzy subsequence for 3+ chars ("chrme" -> chrome)
    if ql >= 3.0 {
        let tc: Vec<char> = t.chars().collect();
        let mut ti = 0usize;
        let mut first: Option<usize> = None;
        let mut gaps = 0usize;
        for qc in q.chars().filter(|c| *c != ' ') {
            match tc[ti..].iter().position(|c| *c == qc) {
                Some(off) => {
                    let found = ti + off;
                    first.get_or_insert(found);
                    gaps += off;
                    ti = found + 1;
                }
                None => return 0.0,
            }
        }
        let span = (ti - first.unwrap_or(0)).max(1) as f64;
        let compact = ql / span;
        return (0.25 + 0.25 * compact - 0.01 * gaps as f64).clamp(0.05, 0.45);
    }
    0.0
}

pub fn score(candidate: &str, query: &str) -> f64 {
    score_norm(candidate, &normalize(candidate), &normalize(query))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranks() {
        assert_eq!(score("Spotify", "spotify"), 1.0);
        assert!(score("Spotify", "spo") > 0.9);
        assert!(score("Visual Studio Code", "code") >= 0.8);
        assert!(score("Visual Studio Code", "vsc") >= 0.75);
        assert!(score("PowerShell", "ps") >= 0.75);
        assert!(score("Google Chrome", "chrme") > 0.0);
        assert_eq!(score("Notepad", "xyz"), 0.0);
        assert!(score("Windows Terminal", "win term") > 0.75);
        assert!(score("Café", "cafe") == 1.0);
    }
}
