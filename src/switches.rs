//! Function settings (Version E1, decisions 118–123): feature switches, protective switches and
//! the Advanced numbers. Stored in settings.json as `switches`; the UI thread publishes the
//! current values with `set`, and every part of Glare reads them with `with` (cheap read lock) —
//! the search worker, providers, the store, the clipboard listener, the PowerShell runner.
//!
//! Defaults are exactly Glare's behaviour before these switches existed. Switching something off
//! only disables it; stored data is kept (each store has its own Forget button).

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Search sources that can be switched off: provider name → what the settings call it.
pub const SOURCES: &[(&str, &str, &str)] = &[
    ("apps", "Apps", "Everything in Start's All apps"),
    ("settings", "Windows settings", "Settings pages, Control Panel, system tools, registry keys"),
    ("files", "Files (Windows index)", "File names and contents from the Windows Search index"),
    ("everything", "Everything", "File names from voidtools Everything while it runs"),
    ("recent", "Recent files", "Windows' Recent items"),
    ("browser", "Browser bookmarks & history", "Read from the browsers on this PC"),
    ("clipboard", "Clipboard history", "Also stops recording new clipboard items"),
    ("history", "Search history", "Your earlier searches as rows"),
    ("quick", "Quick actions", "Timers, reminders, system controls, notes, Quick Keys"),
    ("math", "Calculator, units, dates", "Answers as you type"),
    ("command", "PowerShell (command:)", "Runs PowerShell from the bar"),
    ("ai", "Ask AI (ai: / Look with LLM)", "The AI rows (a typed API key still only reaches its save row)"),
    ("live", "Live answers", "Currency, world time, weather, definitions"),
    ("web", "Search the web row", "The 'Search the web for …' row"),
    ("programs", "Installed programs", "uninstall …, Geek Uninstaller"),
    ("services", "Services & processes", "service …, kill …, close …"),
    ("cpu", "Top CPU / RAM", "What's using the CPU or memory"),
    ("devices", "Sound, brightness, power, Bluetooth", "audio, volume, brightness, power plans"),
    ("sysinfo", "System info", "ip, battery, uptime, specs"),
    ("wifi", "Wi-Fi", "Networks and connecting"),
    ("terminal", "Terminal, WSL, startup apps, emoji", "Windows Terminal profiles, WSL, startup apps, environment variables, emoji"),
    ("tools", "WizTree & disk space", "space, wiztree …"),
    ("glare-settings", "Glare's own settings", "settings … rows in the bar"),
    ("websuggest", "Web search suggestions", "Only when 'Network only when asked' is off"),
];

pub const BROWSERS: &[&str] = &["Chrome", "Brave", "Vivaldi", "Opera", "Opera GX", "Firefox"];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Switches {
    // ---- search sources ----
    /// provider names switched off (see SOURCES)
    pub off_sources: BTreeSet<String>,
    /// browsers whose bookmarks/history are not read
    pub off_browsers: BTreeSet<String>,
    // ---- learning & prewarm ----
    pub learning: bool,
    pub prewarm: bool,
    /// Local File Index: index main user folders once at startup for instant file results
    pub local_index: bool,
    /// Hot Query Cache: preload local results, icons and window targets for top queries
    pub hot_cache: bool,
    pub import_userassist: bool,
    pub import_typed: bool,
    // ---- bar behaviours ----
    pub echo: bool,
    pub inline_answer: bool,
    pub tab_completion: bool,
    pub words_en: bool,
    pub words_bg: bool,
    pub layout_fix: bool,
    pub commands_first: bool,
    // ---- tools & keys ----
    /// "auto" (pwsh 7 when installed) | "pwsh" | "windows"
    pub powershell: String,
    /// Enter on a clipboard row pastes it into the app you came from (false = only copies)
    pub clip_enter_pastes: bool,
    /// Ctrl+Enter on a math answer: "calculator" | "desmos" | "copy" (the expression)
    pub math_ctrl_enter: String,
    // ---- protective (warn + confirm to switch off) ----
    pub double_enter: bool,
    pub skip_private_clips: bool,
    pub network_when_asked: bool,
    // ---- advanced numbers ----
    pub debounce_ms: u32,
    pub half_life_days: f32,
    pub prewarm_threshold: f32,
    pub section_results: u32,
    pub clip_days: u32,
    pub clip_max: u32,
    pub update_hours: u32,
    /// install a found update by itself once Glare is idle (decision 156)
    pub auto_update: bool,
    pub browser_refresh_min: u32,
    pub apps_refresh_min: u32,
}

impl Default for Switches {
    fn default() -> Self {
        Switches {
            off_sources: ["websuggest".to_string()].into_iter().collect(),
            off_browsers: BTreeSet::new(),
            learning: true,
            prewarm: true,
            local_index: true,
            hot_cache: true,
            import_userassist: true,
            import_typed: true,
            echo: true,
            inline_answer: true,
            tab_completion: true,
            words_en: true,
            words_bg: true,
            layout_fix: true,
            commands_first: true,
            powershell: "auto".into(),
            clip_enter_pastes: true,
            math_ctrl_enter: "calculator".into(),
            double_enter: true,
            skip_private_clips: true,
            network_when_asked: true,
            debounce_ms: 110,
            half_life_days: 30.0,
            prewarm_threshold: 0.85,
            section_results: 5,
            clip_days: 30,
            clip_max: 1000,
            update_hours: 24,
            auto_update: true,
            browser_refresh_min: 30,
            apps_refresh_min: 10,
        }
    }
}

impl Switches {
    pub fn source_on(&self, name: &str) -> bool {
        !self.off_sources.contains(name)
    }

    /// Web search suggestions need both their own switch and "network only when asked" off.
    pub fn web_suggestions(&self) -> bool {
        !self.network_when_asked && self.source_on("websuggest")
    }

    /// A section's result cap scaled by "Results per section" (5 = as designed).
    pub fn cap(&self, base: usize) -> usize {
        if base <= 1 {
            return base;
        }
        ((base as f32 * self.section_results.clamp(1, 30) as f32 / 5.0).round() as usize).max(1)
    }
}

static CURRENT: RwLock<Option<Switches>> = RwLock::new(None);

/// Publish the switches (UI thread, on start and after every change in the settings window).
pub fn set(s: Switches) {
    *CURRENT.write() = Some(s);
}

/// Read the current switches (defaults until `set` is called).
pub fn with<R>(f: impl FnOnce(&Switches) -> R) -> R {
    let g = CURRENT.read();
    match g.as_ref() {
        Some(s) => f(s),
        None => f(&Switches::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_caps() {
        let s = Switches::default();
        assert!(s.source_on("apps") && !s.source_on("websuggest") && !s.web_suggestions());
        assert_eq!((s.cap(1), s.cap(4), s.cap(6)), (1, 4, 6));
        let s2 = Switches { section_results: 10, network_when_asked: false, off_sources: BTreeSet::new(), ..Switches::default() };
        assert_eq!(s2.cap(4), 8);
        assert!(s2.web_suggestions());
        let names: std::collections::HashSet<_> = SOURCES.iter().map(|s| s.0).collect();
        assert_eq!(names.len(), SOURCES.len());
    }
}
