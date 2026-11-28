//! Release build step (CI): `glare-symtab target/release/glare.pdb target/release/glare.exe <repo root>`
//!
//! Reads every function (name, address, size) and the source lines of Glare's own code from the
//! PDB, and appends them as a compact table to the end of glare.exe (format: `src/symtab.rs`).
//! Crash reports then show "glare::ui::app::App::render (src\ui\app.rs:1712)" instead of a raw
//! address. Running it twice replaces the table instead of adding a second one.

#[path = "../../../src/symtab.rs"]
mod symtab;

use pdb::{FallibleIterator, SymbolData, PDB};
use symtab::{Func, Line};

fn clean_name(raw: &str) -> String {
    let n = if raw.starts_with("_ZN") || raw.starts_with("_R") || raw.starts_with("__ZN") {
        format!("{:#}", rustc_demangle::demangle(raw))
    } else {
        raw.to_string()
    };
    // generic-heavy names can be huge; the start says enough
    if n.len() > 240 {
        let mut cut = 240;
        while !n.is_char_boundary(cut) {
            cut -= 1;
        }
        format!("{}…", &n[..cut])
    } else {
        n
    }
}

/// "D:\a\glare\glare\src\ui\app.rs" -> "src\ui\app.rs" when it's Glare's own source.
fn own_file(path: &str, root: &str) -> Option<String> {
    let p = path.replace('/', "\\");
    let r = root.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let lower = p.to_lowercase();
    if !r.is_empty() && lower.starts_with(&r) {
        return Some(p[r.len()..].trim_start_matches('\\').to_string());
    }
    // fallback: anything under a "glare\src\" folder
    lower.find("\\src\\").filter(|_| lower.contains("glare")).map(|i| p[i + 1..].to_string())
}

fn run(pdb_path: &str, exe_path: &str, root: &str) -> pdb::Result<(usize, usize, usize)> {
    let mut pdb = PDB::open(std::fs::File::open(pdb_path)?)?;
    let address_map = pdb.address_map()?;
    let strings = pdb.string_table().ok();

    let mut funcs: Vec<Func> = Vec::new();
    let mut lines: Vec<Line> = Vec::new();

    let dbi = pdb.debug_information()?;
    let mut modules = dbi.modules()?;
    while let Some(module) = modules.next()? {
        let Some(info) = pdb.module_info(&module)? else { continue };
        let program = info.line_program().ok();
        let mut symbols = info.symbols()?;
        while let Some(sym) = symbols.next()? {
            let Ok(SymbolData::Procedure(proc)) = sym.parse() else { continue };
            let Some(rva) = proc.offset.to_rva(&address_map) else { continue };
            funcs.push(Func { rva: rva.0, len: proc.len, name: clean_name(&proc.name.to_string()) });
            let (Some(program), Some(strings)) = (&program, &strings) else { continue };
            let mut it = program.lines_for_symbol(proc.offset);
            while let Ok(Some(l)) = it.next() {
                let Some(lrva) = l.offset.to_rva(&address_map) else { continue };
                let Ok(fi) = program.get_file_info(l.file_index) else { continue };
                let Ok(name) = fi.name.to_string_lossy(strings) else { continue };
                if let Some(file) = own_file(&name, root) {
                    lines.push(Line { rva: lrva.0, line: l.line_start, file });
                }
            }
        }
    }

    // public symbols fill in functions without a procedure record (no size: reach to the next)
    let globals = pdb.global_symbols()?;
    let mut it = globals.iter();
    while let Some(sym) = it.next()? {
        if let Ok(SymbolData::Public(p)) = sym.parse() {
            if p.function || p.code {
                if let Some(rva) = p.offset.to_rva(&address_map) {
                    funcs.push(Func { rva: rva.0, len: 0, name: clean_name(&p.name.to_string()) });
                }
            }
        }
    }

    let (nf, nl) = (funcs.len(), lines.len());
    let table = symtab::encode(funcs, lines);
    let mut exe = std::fs::read(exe_path)?;
    if let Some(old) = symtab::existing_len(&exe) {
        exe.truncate(exe.len() - old);
    }
    exe.extend_from_slice(&table);
    std::fs::write(exe_path, &exe)?;
    Ok((nf, nl, table.len()))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: glare-symtab <glare.pdb> <glare.exe> [repo root]");
        std::process::exit(2);
    }
    let root = args.get(3).cloned().unwrap_or_default();
    match run(&args[1], &args[2], &root) {
        Ok((nf, nl, bytes)) => {
            println!("symbol table: {nf} function records, {nl} source lines of Glare's code, {:.2} MB appended to {}", bytes as f64 / 1_048_576.0, args[2]);
            if nf == 0 {
                eprintln!("no functions found in the PDB");
                std::process::exit(1);
            }
        }
        Err(e) => {
            eprintln!("symtab failed: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_files() {
        assert_eq!(own_file(r"D:\a\glare\glare\src\ui\app.rs", r"D:\a\glare\glare"), Some(r"src\ui\app.rs".into()));
        assert_eq!(own_file(r"d:\A\glare\glare\src\ui\app.rs", r"D:\a\glare\glare\"), Some(r"src\ui\app.rs".into()));
        assert_eq!(own_file(r"C:\Users\x\.cargo\registry\src\windows-0.62\src\lib.rs", r"D:\a\glare\glare"), None);
        assert_eq!(own_file(r"/rustc/abc/library/std/src/panicking.rs", r"D:\a\glare\glare"), None);
        assert_eq!(clean_name("_ZN5glare2ui5guard10crash_test17h0123456789abcdefE"), "glare::ui::guard::crash_test");
        assert_eq!(clean_name("glare::ui::app::App::render"), "glare::ui::app::App::render");
        assert!(clean_name(&"a".repeat(500)).chars().count() < 250);
    }
}
