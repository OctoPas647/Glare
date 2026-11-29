//! Tab ghost-completion. Simple and instant: the top result's name (mostly programs),
//! then your search history, then the last word from English/Bulgarian frequency lists.
//! The word lists stay inside the .exe and are scanned in place (no extra RAM).

use super::store::Store;

static WORDS_EN: &str = include_str!("../../resources/words_en.txt");
static WORDS_BG: &str = include_str!("../../resources/words_bg.txt");

/// Returns the text to append after what the user typed (the grey "ghost"), or None.
pub fn complete(typed: &str, top_completion: Option<&str>, store: &Store) -> Option<String> {
    if !crate::switches::with(|s| s.tab_completion) {
        return None;
    }
    if typed.is_empty() || typed.ends_with(' ') && typed.trim().is_empty() {
        return None;
    }
    let typed_lower = typed.to_lowercase();

    // 1) top result name: "spo" -> "tify"
    if let Some(name) = top_completion {
        if let Some(rest) = strip_prefix_ci(name, typed) {
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }

    // 2) history: "how to c" -> "ook rice"
    if typed.chars().count() >= 2 {
        for h in store.history_completions(&typed_lower, 3) {
            if let Some(rest) = strip_prefix_ci(&h, typed) {
                if !rest.is_empty() {
                    return Some(rest.to_string());
                }
            }
        }
    }

    // 3) last word from the frequency lists
    if typed.ends_with(' ') {
        return None;
    }
    let last = typed.rsplit(' ').next().unwrap_or(typed);
    let lc = last.to_lowercase();
    if lc.chars().count() < 2 || !lc.chars().all(|c| c.is_alphabetic() || c == '\'') {
        return None;
    }
    let cyrillic = lc.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c));
    let (en, bg) = crate::switches::with(|s| (s.words_en, s.words_bg));
    if (cyrillic && !bg) || (!cyrillic && !en) {
        return None;
    }
    let list = if cyrillic { WORDS_BG } else { WORDS_EN };
    // lists are ordered by frequency: first hit is the most common word
    for w in list.lines() {
        if w.len() > lc.len() && w.starts_with(&lc) {
            let rest = &w[lc.len()..];
            // keep the user's capitalization style
            return Some(if last.chars().all(|c| !c.is_alphabetic() || c.is_uppercase()) && last.chars().count() > 1 {
                rest.to_uppercase()
            } else {
                rest.to_string()
            });
        }
    }
    None
}

/// Case-insensitive prefix strip that returns the remainder from the original string.
fn strip_prefix_ci<'a>(full: &'a str, prefix: &str) -> Option<&'a str> {
    let mut fi = full.char_indices();
    for pc in prefix.chars() {
        let (_, fc) = fi.next()?;
        if !fc.to_lowercase().eq(pc.to_lowercase()) {
            return None;
        }
    }
    let idx = fi.next().map(|(i, _)| i).unwrap_or(full.len());
    Some(&full[idx..])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completes() {
        let s = Store::in_memory();
        assert_eq!(complete("spo", Some("Spotify"), &s).as_deref(), Some("tify"));
        assert!(complete("hel", None, &s).is_some());
        assert!(complete("здра", None, &s).is_some());
        s.add_history("how to cook rice", "glare", None, 1.0);
        assert_eq!(complete("how to c", None, &s).as_deref(), Some("ook rice"));
    }
}
