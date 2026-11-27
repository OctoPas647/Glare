//! "Typed in the wrong keyboard layout" fixer: ызщешан -> spotify.
//! The Windows layer builds the real map from the user's installed layouts (ToUnicodeEx);
//! a Bulgarian phonetic map is the built-in fallback.

use std::collections::HashMap;
use std::sync::OnceLock;

pub struct LayoutMap {
    /// latin key char -> other-script char, and the reverse
    to_other: HashMap<char, char>,
    to_latin: HashMap<char, char>,
}

static MAP: OnceLock<LayoutMap> = OnceLock::new();

impl LayoutMap {
    pub fn from_pairs(pairs: &[(char, char)]) -> Self {
        let mut to_other = HashMap::new();
        let mut to_latin = HashMap::new();
        for &(l, o) in pairs {
            let (l, o) = (l.to_ascii_lowercase(), o.to_lowercase().next().unwrap_or(o));
            if l == o || o.is_ascii() {
                continue;
            }
            to_other.entry(l).or_insert(o);
            to_latin.entry(o).or_insert(l);
        }
        LayoutMap { to_other, to_latin }
    }

    /// Bulgarian Phonetic (traditional) as default.
    pub fn bulgarian_phonetic() -> Self {
        let en = "qwertyuiop[]asdfghjklzxcvbnm`\\";
        let bg = "явертъуиопшщасдфгхйклзьцжбнмчю";
        let pairs: Vec<(char, char)> = en.chars().zip(bg.chars()).collect();
        Self::from_pairs(&pairs)
    }

    pub fn install(map: LayoutMap) {
        let _ = MAP.set(map);
    }

    pub fn get() -> &'static LayoutMap {
        MAP.get_or_init(LayoutMap::bulgarian_phonetic)
    }

    /// The same keystrokes in the other layout, or None if nothing would change.
    pub fn convert(&self, s: &str) -> Option<String> {
        let latin = s.chars().any(|c| c.is_ascii_alphabetic());
        let other = s.chars().any(|c| self.to_latin.contains_key(&c.to_lowercase().next().unwrap_or(c)));
        if latin == other {
            return None; // mixed or neither
        }
        let out: String = s
            .chars()
            .map(|c| {
                let lc = c.to_lowercase().next().unwrap_or(c);
                if latin {
                    *self.to_other.get(&lc).unwrap_or(&lc)
                } else {
                    *self.to_latin.get(&lc).unwrap_or(&lc)
                }
            })
            .collect();
        if out == s.to_lowercase() {
            None
        } else {
            Some(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn phonetic() {
        let m = LayoutMap::bulgarian_phonetic();
        assert_eq!(m.convert("спотифъ").as_deref(), Some("spotify"));
        assert_eq!(m.convert("spotify").as_deref(), Some("спотифъ"));
        assert_eq!(m.convert("123"), None);
    }
}
