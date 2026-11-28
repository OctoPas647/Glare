//! The search field's text model: caret, selection, word jumps. Indices are in chars.

#[derive(Default, Clone)]
pub struct Editor {
    chars: Vec<char>,
    pub caret: usize,
    pub anchor: usize,
}

impl Editor {
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }
    pub fn len(&self) -> usize {
        self.chars.len()
    }
    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }
    pub fn set(&mut self, s: &str) {
        self.chars = s.chars().collect();
        self.caret = self.chars.len();
        self.anchor = self.caret;
    }
    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.chars.len();
    }
    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }
    pub fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
    pub fn selected_text(&self) -> String {
        let (a, b) = self.selection();
        self.chars[a..b].iter().collect()
    }
    fn delete_selection(&mut self) -> bool {
        if !self.has_selection() {
            return false;
        }
        let (a, b) = self.selection();
        self.chars.drain(a..b);
        self.caret = a;
        self.anchor = a;
        true
    }
    pub fn insert(&mut self, s: &str) {
        self.delete_selection();
        for c in s.chars().filter(|c| *c != '\r' && *c != '\n') {
            self.chars.insert(self.caret, c);
            self.caret += 1;
        }
        self.anchor = self.caret;
    }
    pub fn backspace(&mut self, word: bool) {
        if self.delete_selection() || self.caret == 0 {
            return;
        }
        let to = if word { self.word_left(self.caret) } else { self.caret - 1 };
        self.chars.drain(to..self.caret);
        self.caret = to;
        self.anchor = to;
    }
    pub fn delete(&mut self, word: bool) {
        if self.delete_selection() || self.caret >= self.chars.len() {
            return;
        }
        let to = if word { self.word_right(self.caret) } else { self.caret + 1 };
        self.chars.drain(self.caret..to);
        self.anchor = self.caret;
    }
    pub fn left(&mut self, word: bool, select: bool) {
        if !select && self.has_selection() {
            let (a, _) = self.selection();
            self.caret = a;
        } else if self.caret > 0 {
            self.caret = if word { self.word_left(self.caret) } else { self.caret - 1 };
        }
        if !select {
            self.anchor = self.caret;
        }
    }
    pub fn right(&mut self, word: bool, select: bool) {
        if !select && self.has_selection() {
            let (_, b) = self.selection();
            self.caret = b;
        } else if self.caret < self.chars.len() {
            self.caret = if word { self.word_right(self.caret) } else { self.caret + 1 };
        }
        if !select {
            self.anchor = self.caret;
        }
    }
    pub fn home(&mut self, select: bool) {
        self.caret = 0;
        if !select {
            self.anchor = 0;
        }
    }
    pub fn end(&mut self, select: bool) {
        self.caret = self.chars.len();
        if !select {
            self.anchor = self.caret;
        }
    }
    pub fn at_end(&self) -> bool {
        self.caret == self.chars.len() && !self.has_selection()
    }
    fn word_left(&self, mut i: usize) -> usize {
        while i > 0 && self.chars[i - 1].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !self.chars[i - 1].is_whitespace() {
            i -= 1;
        }
        i
    }
    fn word_right(&self, mut i: usize) -> usize {
        let n = self.chars.len();
        while i < n && !self.chars[i].is_whitespace() {
            i += 1;
        }
        while i < n && self.chars[i].is_whitespace() {
            i += 1;
        }
        i
    }
    /// UTF-16 offset of a char index (DirectWrite works in UTF-16).
    pub fn utf16_index(&self, ci: usize) -> u32 {
        self.chars[..ci.min(self.chars.len())].iter().map(|c| c.len_utf16() as u32).sum()
    }
    pub fn char_index_from_utf16(&self, u: u32) -> usize {
        let mut acc = 0u32;
        for (i, c) in self.chars.iter().enumerate() {
            if acc >= u {
                return i;
            }
            acc += c.len_utf16() as u32;
        }
        self.chars.len()
    }
}
