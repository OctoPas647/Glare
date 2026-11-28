//! Other programs Glare works with — Everything, WizTree, Geek Uninstaller — found wherever they
//! are installed (Start menu, Program Files, or portable next to Downloads), plus drive space.

use super::util::*;
use crate::search::engine::Provider;
use crate::search::result::*;
use parking_lot::RwLock;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use windows::core::HSTRING;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Everything,
    WizTree,
    Geek,
}

impl Tool {
    fn exes(self) -> &'static [&'static str] {
        match self {
            Tool::Everything => &["Everything.exe", "Everything64.exe"],
            Tool::WizTree => &["WizTree64.exe", "WizTree.exe"],
            Tool::Geek => &["geek.exe", "GeekUninstaller.exe"],
        }
    }
    fn dirs(self) -> &'static [&'static str] {
        match self {
            Tool::Everything => &["Everything", "Everything 1.5a"],
            Tool::WizTree => &["WizTree"],
            Tool::Geek => &["GeekUninstaller", "Geek Uninstaller", "geek"],
        }
    }
}

/// Start-menu apps Glare already knows (exe paths), set by the app list refresh.
static KNOWN_EXES: RwLock<Vec<String>> = RwLock::new(Vec::new());

pub fn set_known_exes(v: Vec<String>) {
    *KNOWN_EXES.write() = v;
}

/// Where a tool lives, if installed anywhere sensible.
pub fn find(t: Tool) -> Option<String> {
    let exes = t.exes();
    for e in KNOWN_EXES.read().iter() {
        let name = std::path::Path::new(e).file_name().and_then(|n| n.to_str()).unwrap_or("");
        if exes.iter().any(|x| x.eq_ignore_ascii_case(name)) && std::path::Path::new(e).exists() {
            return Some(e.clone());
        }
    }
    let mut roots: Vec<String> = Vec::new();
    for v in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
        if let Ok(p) = std::env::var(v) {
            roots.push(p);
        }
    }
    if let Ok(l) = std::env::var("LOCALAPPDATA") {
        roots.push(format!("{l}\\Programs"));
    }
    let home = home_dir();
    let mut candidates = Vec::new();
    for r in &roots {
        for d in t.dirs() {
            for e in exes {
                candidates.push(format!("{r}\\{d}\\{e}"));
            }
        }
    }
    // portable copies people keep around
    for d in ["Downloads", "Desktop", "Documents", "Tools", "Apps"] {
        for e in exes {
            candidates.push(format!("{home}\\{d}\\{e}"));
            for sub in t.dirs() {
                candidates.push(format!("{home}\\{d}\\{sub}\\{e}"));
            }
        }
    }
    for drive in ["C:", "D:"] {
        for e in exes {
            candidates.push(format!("{drive}\\Tools\\{e}"));
        }
    }
    candidates.into_iter().find(|p| std::path::Path::new(p).exists())
}

pub struct Drive {
    pub root: String,
    pub label: String,
    pub free: u64,
    pub total: u64,
}

pub fn drives() -> Vec<Drive> {
    use windows::Win32::Storage::FileSystem::*;
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        let kind = unsafe { GetDriveTypeW(&HSTRING::from(root.as_str())) };
        if kind != 3 && kind != 2 {
            continue; // fixed + removable only
        }
        let (mut free, mut total, mut tfree) = (0u64, 0u64, 0u64);
        if unsafe { GetDiskFreeSpaceExW(&HSTRING::from(root.as_str()), Some(&mut free), Some(&mut total), Some(&mut tfree)) }.is_err() || total == 0 {
            continue;
        }
        let mut name = [0u16; 128];
        let _ = unsafe { GetVolumeInformationW(&HSTRING::from(root.as_str()), Some(&mut name), None, None, None, None) };
        let label = from_wide_buf(&name);
        out.push(Drive { root, label, free, total });
    }
    out
}

pub fn gb(b: u64) -> String {
    let g = b as f64 / 1_073_741_824.0;
    if g >= 1000.0 {
        format!("{:.2} TB", g / 1024.0)
    } else if g >= 10.0 {
        format!("{g:.0} GB")
    } else {
        format!("{g:.1} GB")
    }
}

/// `space`, `disk space`, `storage`, `wiztree`, `wiztree D:`, `analyze D:\Games`, `what's using space`
pub struct ToolsProvider;

fn space_query(t: &str) -> Option<String> {
    let l = t.trim().to_lowercase();
    for p in ["wiztree ", "analyze ", "analyse ", "disk space ", "space on ", "space ", "storage "] {
        if l.starts_with(p) {
            return Some(t.trim()[p.len()..].trim().to_string());
        }
    }
    if ["space", "disk space", "disk", "disks", "drives", "storage", "wiztree", "what's using space", "whats using space", "free space", "disk usage", "място", "диск"].contains(&l.as_str()) {
        return Some(String::new());
    }
    None
}

impl Provider for ToolsProvider {
    fn name(&self) -> &'static str {
        "tools"
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None && q.prefix.is_none() && q.text.chars().count() >= 4
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        let Some(target) = space_query(&q.text) else {
            // "everything <words>": open Everything on that search
            if let Some(rest) = q.text.strip_prefix("everything ").or_else(|| q.text.strip_prefix("Everything ")) {
                if !rest.trim().is_empty() {
                    out.push(
                        SearchResult::new(format!("ev:{}", rest.trim()), format!("Search “{}” in Everything", rest.trim()), Category::Actions)
                            .sub(if super::everything::available() { "Everything" } else { "Everything isn't running — opens it" })
                            .score(0.95)
                            .icon(Icon::Glyph('\u{E721}'))
                            .action(Action::Do { op: "everything".into(), arg: rest.trim().to_string() })
                            .not_learnable(),
                    );
                }
            }
            return out;
        };
        let wiz = find(Tool::WizTree);
        let path = target.trim().trim_matches('"').to_string();
        if !path.is_empty() {
            let p = if path.len() == 1 { format!("{}:\\", path.to_uppercase()) } else if path.len() == 2 && path.ends_with(':') { format!("{}\\", path.to_uppercase()) } else { path.clone() };
            if std::path::Path::new(&p).exists() {
                out.push(wiztree_row(&p, wiz.is_some(), 1.0));
            }
            return out;
        }
        for (i, d) in drives().iter().enumerate() {
            let used = d.total - d.free;
            let pct = used as f64 / d.total as f64 * 100.0;
            let name = if d.label.is_empty() { d.root.trim_end_matches('\\').to_string() } else { format!("{} ({})", d.label, d.root.trim_end_matches('\\')) };
            let mut r = SearchResult::new(format!("drive:{}", d.root), format!("{name} — {} free", gb(d.free)), Category::System)
                .sub(format!("{} of {} used ({pct:.0}%) · Enter: {}", gb(used), gb(d.total), if wiz.is_some() { "analyze with WizTree" } else { "open" }))
                .score(0.97 - i as f64 * 0.01)
                .icon(Icon::Shell(d.root.clone()))
                .action(if wiz.is_some() { Action::Do { op: "wiztree".into(), arg: d.root.clone() } } else { Action::Open(d.root.clone()) })
                .reveal(d.root.clone())
                .copy(d.root.clone())
                .preview(Preview::Folder { path: d.root.clone() })
                .not_learnable();
            r.completion = None;
            out.push(r);
        }
        if wiz.is_none() {
            out.push(
                SearchResult::new("wiz:get", "Get WizTree (fastest disk space analyzer)", Category::Web)
                    .sub("diskanalyzer.com")
                    .score(0.2)
                    .icon(Icon::Glyph('\u{E896}'))
                    .action(Action::Run { target: "https://diskanalyzer.com/download".into(), args: None })
                    .not_learnable(),
            );
        }
        out
    }
}

pub fn wiztree_row(path: &str, installed: bool, score: f64) -> SearchResult {
    SearchResult::new(format!("wiz:{}", path.to_lowercase()), format!("Analyze {} with WizTree", short_home(path)), Category::Actions)
        .sub(if installed { "What's using the space" } else { "WizTree isn't installed — Enter opens its download page" })
        .score(score)
        .icon(Icon::Glyph('\u{EDA2}'))
        .action(if installed { Action::Do { op: "wiztree".into(), arg: path.to_string() } } else { Action::Run { target: "https://diskanalyzer.com/download".into(), args: None } })
        .not_learnable()
}

/// Open WizTree on a drive or folder (it elevates itself for the fast MFT scan when it can).
pub fn open_wiztree(path: &str) -> Result<String, String> {
    let exe = find(Tool::WizTree).ok_or("WizTree isn't installed")?;
    let p = path.trim_end_matches('\\');
    let p = if p.len() == 2 && p.ends_with(':') { p.to_string() } else { p.to_string() };
    if shell_open(&exe, Some(&format!("\"{p}\"")), None) {
        Ok(String::new())
    } else {
        Err("Couldn't start WizTree".into())
    }
}

pub fn open_geek(store_apps: bool) -> Result<String, String> {
    match find(Tool::Geek) {
        Some(exe) => {
            if shell_open(&exe, if store_apps { Some("/store_apps") } else { None }, None) {
                Ok("Geek Uninstaller: pick the program and choose Uninstall — it sweeps leftovers afterwards.".into())
            } else {
                Err("Couldn't start Geek Uninstaller".into())
            }
        }
        None => {
            let _ = shell_open("https://geekuninstaller.com/download", None, None);
            Err("Geek Uninstaller isn't installed — opened its download page".into())
        }
    }
}

pub fn shared() -> Arc<ToolsProvider> {
    Arc::new(ToolsProvider)
}
