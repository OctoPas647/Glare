//! Compact symbol table appended to the end of Glare.exe by the release build
//! (`tools/symtab` reads glare.pdb and writes it). Windows ignores bytes after the last PE
//! section, so the exe runs unchanged and nothing is loaded into memory until a crash report
//! needs to turn addresses into "function (file:line)".
//!
//! Layout (little-endian), followed by a 16-byte trailer `[u64 table_len][MAGIC]`:
//! ```text
//! u32 n_funcs,   n_funcs  × (u32 rva, u32 len, u32 name)    sorted by rva
//! u32 n_lines,   n_lines  × (u32 rva, u32 line, u32 file)   sorted by rva
//! u32 n_strings, n_strings × (u32 offset, u32 len), u32 blob_len, blob (UTF-8)
//! ```
//! Platform-free: also compiled into the build tool via `#[path]`, and unit-tested anywhere.

use std::collections::HashMap;

pub const MAGIC: &[u8; 8] = b"GLSYMT01";
const TRAILER: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct Func {
    pub rva: u32,
    /// 0 = unknown (public symbol): extends to the next function
    pub len: u32,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub rva: u32,
    pub line: u32,
    pub file: String,
}

#[derive(Debug, PartialEq)]
pub struct Hit<'a> {
    pub function: &'a str,
    /// offset of the address inside the function
    pub offset: u32,
    pub file: Option<&'a str>,
    pub line: u32,
}

/// Table bytes including the trailer, ready to append to the exe.
pub fn encode(mut funcs: Vec<Func>, mut lines: Vec<Line>) -> Vec<u8> {
    funcs.sort_by_key(|f| (f.rva, std::cmp::Reverse(f.len)));
    funcs.dedup_by_key(|f| f.rva);
    lines.sort_by_key(|l| l.rva);
    lines.dedup_by_key(|l| l.rva);

    // each distinct name / file path is stored once
    let id = |s: &str, strings: &mut Vec<String>, index: &mut HashMap<String, u32>| -> u32 {
        if let Some(&i) = index.get(s) {
            return i;
        }
        let i = strings.len() as u32;
        strings.push(s.to_string());
        index.insert(s.to_string(), i);
        i
    };
    let mut owned: Vec<String> = Vec::new();
    let mut owned_index: HashMap<String, u32> = HashMap::new();

    let mut out = Vec::new();
    let put = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    put(&mut out, funcs.len() as u32);
    for f in &funcs {
        let n = id(&f.name, &mut owned, &mut owned_index);
        put(&mut out, f.rva);
        put(&mut out, f.len);
        put(&mut out, n);
    }
    put(&mut out, lines.len() as u32);
    for l in &lines {
        let n = id(&l.file, &mut owned, &mut owned_index);
        put(&mut out, l.rva);
        put(&mut out, l.line);
        put(&mut out, n);
    }
    put(&mut out, owned.len() as u32);
    let mut blob = Vec::new();
    for s in &owned {
        put(&mut out, blob.len() as u32);
        put(&mut out, s.len() as u32);
        blob.extend_from_slice(s.as_bytes());
    }
    put(&mut out, blob.len() as u32);
    out.extend_from_slice(&blob);
    let len = out.len() as u64;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(MAGIC);
    out
}

/// Length of a table already at the end of `file` (trailer included), if there is one.
pub fn existing_len(file: &[u8]) -> Option<usize> {
    if file.len() < TRAILER || &file[file.len() - 8..] != MAGIC {
        return None;
    }
    let len = u64::from_le_bytes(file[file.len() - TRAILER..file.len() - 8].try_into().ok()?) as usize;
    (len + TRAILER <= file.len()).then_some(len + TRAILER)
}

pub struct SymTab {
    data: Vec<u8>,
    funcs: (usize, usize),
    lines: (usize, usize),
    strings: (usize, usize),
    blob: usize,
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

impl SymTab {
    /// `data`: the table without the trailer.
    pub fn parse(data: Vec<u8>) -> Option<SymTab> {
        let mut p = 0;
        let nf = u32_at(&data, p)? as usize;
        let funcs = (p + 4, nf);
        p += 4 + nf * 12;
        let nl = u32_at(&data, p)? as usize;
        let lines = (p + 4, nl);
        p += 4 + nl * 12;
        let ns = u32_at(&data, p)? as usize;
        let strings = (p + 4, ns);
        p += 4 + ns * 8;
        let blob_len = u32_at(&data, p)? as usize;
        let blob = p + 4;
        if blob + blob_len > data.len() {
            return None;
        }
        Some(SymTab { data, funcs, lines, strings, blob })
    }

    /// Reads the table from the end of an exe (only the table bytes are read).
    pub fn read_from(path: &std::path::Path) -> Option<SymTab> {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::fs::File::open(path).ok()?;
        let size = f.seek(SeekFrom::End(0)).ok()?;
        if size < TRAILER as u64 {
            return None;
        }
        f.seek(SeekFrom::End(-(TRAILER as i64))).ok()?;
        let mut t = [0u8; TRAILER];
        f.read_exact(&mut t).ok()?;
        if &t[8..] != MAGIC {
            return None;
        }
        let len = u64::from_le_bytes(t[..8].try_into().ok()?);
        if len + TRAILER as u64 > size {
            return None;
        }
        f.seek(SeekFrom::Start(size - TRAILER as u64 - len)).ok()?;
        let mut data = vec![0u8; len as usize];
        f.read_exact(&mut data).ok()?;
        SymTab::parse(data)
    }

    pub fn function_count(&self) -> usize {
        self.funcs.1
    }

    fn string(&self, i: u32) -> Option<&str> {
        let at = self.strings.0 + i as usize * 8;
        let off = u32_at(&self.data, at)? as usize;
        let len = u32_at(&self.data, at + 4)? as usize;
        std::str::from_utf8(self.data.get(self.blob + off..self.blob + off + len)?).ok()
    }

    fn rec(&self, table: (usize, usize), i: usize) -> Option<(u32, u32, u32)> {
        let at = table.0 + i * 12;
        Some((u32_at(&self.data, at)?, u32_at(&self.data, at + 4)?, u32_at(&self.data, at + 8)?))
    }

    /// Last record with rva <= `rva`.
    fn floor(&self, table: (usize, usize), rva: u32) -> Option<usize> {
        let (mut lo, mut hi) = (0usize, table.1);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.rec(table, mid)?.0 <= rva {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo.checked_sub(1)
    }

    pub fn lookup(&self, rva: u32) -> Option<Hit<'_>> {
        let i = self.floor(self.funcs, rva)?;
        let (start, len, name) = self.rec(self.funcs, i)?;
        let end = if len > 0 {
            start.saturating_add(len)
        } else {
            self.rec(self.funcs, i + 1).map(|r| r.0).unwrap_or(u32::MAX)
        };
        if rva >= end {
            return None;
        }
        let mut hit = Hit { function: self.string(name)?, offset: rva - start, file: None, line: 0 };
        if let Some(j) = self.floor(self.lines, rva) {
            let (lrva, line, file) = self.rec(self.lines, j)?;
            if lrva >= start {
                hit.file = self.string(file);
                hit.line = line;
            }
        }
        Some(hit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        encode(
            vec![
                Func { rva: 0x2000, len: 0x100, name: "glare::ui::app::App::render".into() },
                Func { rva: 0x1000, len: 0x80, name: "glare::ui::guard::crash_test".into() },
                Func { rva: 0x3000, len: 0, name: "std::panicking::begin_panic".into() },
                Func { rva: 0x4000, len: 0x10, name: "core::fmt::write".into() },
            ],
            vec![
                Line { rva: 0x1000, line: 300, file: "src\\ui\\guard.rs".into() },
                Line { rva: 0x1010, line: 302, file: "src\\ui\\guard.rs".into() },
                Line { rva: 0x2000, line: 1700, file: "src\\ui\\app.rs".into() },
                Line { rva: 0x2040, line: 1712, file: "src\\ui\\app.rs".into() },
            ],
        )
    }

    fn table(bytes: &[u8]) -> SymTab {
        let n = existing_len(bytes).unwrap();
        SymTab::parse(bytes[bytes.len() - n..bytes.len() - TRAILER].to_vec()).unwrap()
    }

    #[test]
    fn lookups() {
        let t = table(&sample());
        assert_eq!(t.function_count(), 4);
        let h = t.lookup(0x2050).unwrap();
        assert_eq!((h.function, h.offset, h.file, h.line), ("glare::ui::app::App::render", 0x50, Some("src\\ui\\app.rs"), 1712));
        let h = t.lookup(0x1012).unwrap();
        assert_eq!((h.function, h.line), ("glare::ui::guard::crash_test", 302));
        // public symbol without length reaches to the next function, no line info
        let h = t.lookup(0x3500).unwrap();
        assert_eq!((h.function, h.file), ("std::panicking::begin_panic", None));
        assert!(t.lookup(0x0fff).is_none()); // before the first function
        assert!(t.lookup(0x1090).is_none()); // gap after a sized function
        assert!(t.lookup(0x4010).is_none()); // past the last one
    }

    #[test]
    fn appended_to_a_file() {
        let dir = std::env::temp_dir().join(format!("glare-symtab-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("fake.exe");
        let mut exe = b"MZ\x90\x00 pretend this is a PE file".to_vec();
        let pe_len = exe.len();
        assert!(existing_len(&exe).is_none());
        exe.extend(sample());
        std::fs::write(&p, &exe).unwrap();
        let t = SymTab::read_from(&p).unwrap();
        assert_eq!(t.lookup(0x2000).unwrap().line, 1700);
        // re-running the tool replaces the old table instead of stacking a second one
        let n = existing_len(&exe).unwrap();
        assert_eq!(exe.len() - n, pe_len);
        std::fs::remove_dir_all(&dir).ok();
        assert!(SymTab::read_from(&dir.join("missing.exe")).is_none());
    }

    #[test]
    fn duplicates_and_garbage() {
        let b = encode(
            vec![Func { rva: 0x10, len: 0, name: "pub".into() }, Func { rva: 0x10, len: 8, name: "proc".into() }],
            vec![],
        );
        let t = table(&b);
        assert_eq!(t.function_count(), 1);
        assert_eq!(t.lookup(0x12).unwrap().function, "proc"); // the sized (procedure) record wins
        assert!(SymTab::parse(vec![1, 2, 3]).is_none());
        assert!(SymTab::parse(vec![255, 255, 255, 255]).is_none());
    }
}
