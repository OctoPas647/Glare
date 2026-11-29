//! Settings in %APPDATA%\Glare\settings.json (created with defaults, extended on update).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub hotkey: String,
    /// Used only while another app (Flow Launcher, PowerToys Run…) holds `hotkey`
    pub fallback_hotkey: String,
    /// System | Light | Dark
    pub theme: String,
    /// Liquid Glass slider: 0 = ultra-clear, 1 = fully tinted (like macOS 27's Appearance slider)
    pub glass_tint: f32,
    /// How strongly the edges bend what's behind (pixels at 100% scale)
    pub refraction: f32,
    /// Background blur radius (pixels)
    pub blur: f32,
    /// Draw a thin border so the glass edge is always visible (macOS 27 "Show Borders")
    pub show_borders: bool,
    /// Keep refracting a live capture while open (false = snapshot on open). Full tier only.
    pub live_backdrop: bool,
    /// "auto" (Glare measures the PC once), "full" (live glass) or "lite" (frozen glass, cheaper blur)
    pub performance: String,

    pub web_search_url: String,
    pub default_city: String,
    pub default_currency: String,
    /// Path fragments to hide from file results
    pub excluded_paths: Vec<String>,
    pub max_file_results: usize,

    /// Apps to prewarm at startup (most used)
    pub prewarm_top_apps: usize,
    /// Enter on an app that's already open brings its last used window to the front
    /// (Shift+Enter always opens a new one). false = Enter always opens a new one.
    pub switch_to_open: bool,

    /// AI (build 3). Off by default: only `ai:` or the "Look with LLM" row use it.
    pub ai_endpoint: String,
    pub ai_server_exe: String,
    pub ai_model_path: String,
    pub ai_idle_minutes: u32,
    pub ai_tab_completion: bool,
    /// "local" (llama.cpp) or "openrouter" (key in Windows Credential Manager)
    pub ai_provider: String,
    /// any OpenRouter model id, e.g. "openrouter/auto", "anthropic/claude-sonnet-4.5", "google/gemini-2.5-flash"
    pub openrouter_model: String,

    /// Your own shortcuts: type the key (optionally + text). {q} = the text.
    pub quick_keys: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        let mut quick_keys = BTreeMap::new();
        quick_keys.insert("yt".into(), "https://www.youtube.com/results?search_query={q}".into());
        quick_keys.insert("gh".into(), "https://github.com/OctoPas647".into());
        quick_keys.insert("maps".into(), "https://www.google.com/maps/search/{q}".into());
        quick_keys.insert("tr".into(), "https://translate.google.com/?sl=auto&tl=bg&text={q}".into());
        Config {
            hotkey: "Alt+Space".into(),
            fallback_hotkey: "Ctrl+Alt+Space".into(),
            theme: "System".into(),
            glass_tint: 0.25,
            refraction: 26.0,
            blur: 18.0,
            show_borders: false,
            live_backdrop: true,
            performance: "auto".into(),
            web_search_url: "https://www.google.com/search?q={q}".into(),
            default_city: "Sofia".into(),
            default_currency: "EUR".into(),
            excluded_paths: vec![
                "\\AppData\\".into(),
                "\\node_modules\\".into(),
                "\\.git\\".into(),
                "\\$Recycle.Bin\\".into(),
                "\\target\\debug\\".into(),
                "\\target\\release\\".into(),
            ],
            max_file_results: 12,
            prewarm_top_apps: 8,
            switch_to_open: true,
            ai_endpoint: "http://127.0.0.1:9931/v1".into(),
            ai_server_exe: String::new(),
            ai_model_path: String::new(),
            ai_idle_minutes: 10,
            ai_tab_completion: false,
            ai_provider: "local".into(),
            openrouter_model: "openrouter/auto".into(),
            quick_keys,
        }
    }
}

pub fn config_dir() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_else(|_| ".".into())).join("Glare")
}

pub fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into())).join("Glare")
}

impl Config {
    pub fn path() -> PathBuf {
        config_dir().join("settings.json")
    }

    pub fn load() -> Config {
        let p = Self::path();
        let cfg = std::fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str::<Config>(&s).ok());
        match cfg {
            Some(c) => {
                c.save(); // writes any options added by updates
                c
            }
            None => {
                let c = Config::default();
                if !p.exists() {
                    c.save();
                }
                c
            }
        }
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(config_dir());
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::path(), s);
        }
    }
}
