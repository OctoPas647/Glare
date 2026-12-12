//! Settings in %APPDATA%\Glare\settings.json (created with defaults, extended on update).

use crate::looks::{Looks, Profile, Rules};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub hotkey: String,
    /// Used only while another app (Flow Launcher, PowerToys Run…) holds `hotkey`
    pub fallback_hotkey: String,
    /// Looks (Version D): named profiles, each one complete look (`crate::looks`). Edited in the
    /// settings window; the active one is used unless a rule picks another.
    pub profiles: Vec<Profile>,
    pub active_profile: String,
    /// automatic profile switching (all off = manual)
    pub profile_rules: Rules,
    /// where you dragged the bar, per monitor (device name → centre of the bar as a share of the
    /// monitor's work area)
    pub positions: BTreeMap<String, (f32, f32)>,

    // ≤ 0.6 look settings: read once into the Default profile, never written again
    #[serde(skip_serializing)]
    pub theme: Option<String>,
    #[serde(skip_serializing)]
    pub glass_tint: Option<f32>,
    #[serde(skip_serializing)]
    pub refraction: Option<f32>,
    #[serde(skip_serializing)]
    pub blur: Option<f32>,
    #[serde(skip_serializing)]
    pub show_borders: Option<bool>,
    #[serde(skip_serializing)]
    pub live_backdrop: Option<bool>,
    #[serde(skip_serializing)]
    pub performance: Option<String>,

    pub web_search_url: String,
    pub default_city: String,
    pub default_currency: String,
    /// Path fragments to hide from file results
    pub excluded_paths: Vec<String>,
    /// Extra folders included in the Local File Index (in addition to main user folders)
    pub index_paths: Vec<String>,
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

    /// Function settings: feature switches, protective switches, Advanced numbers (Version E1)
    pub switches: crate::switches::Switches,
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
            profiles: vec![Profile::default()],
            active_profile: "Default".into(),
            profile_rules: Rules::default(),
            positions: BTreeMap::new(),
            theme: None,
            glass_tint: None,
            refraction: None,
            blur: None,
            show_borders: None,
            live_backdrop: None,
            performance: None,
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
            index_paths: Vec::new(),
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
            switches: crate::switches::Switches::default(),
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
            Some(mut c) => {
                c.migrate();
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

    /// Older settings files: their look settings become the Default profile; a missing or
    /// renamed active profile falls back to the first one.
    pub fn migrate(&mut self) {
        if self.profiles.is_empty() {
            self.profiles.push(Profile::default());
        }
        // a file from 0.6 or older: no profiles of its own (serde filled in the default one)
        let legacy = self.glass_tint.is_some() || self.refraction.is_some() || self.blur.is_some() || self.show_borders.is_some() || self.live_backdrop.is_some() || self.performance.is_some() || self.theme.is_some();
        if legacy && self.profiles.len() == 1 && self.profiles[0].looks == Looks::default() {
            let l = &mut self.profiles[0].looks;
            if let Some(v) = self.glass_tint {
                l.frost = v;
            }
            if let Some(v) = self.refraction {
                l.refraction = v;
            }
            if let Some(v) = self.blur {
                l.blur = v;
            }
            if let Some(v) = self.show_borders {
                l.show_borders = v;
            }
            // live_backdrop: the bar has no live glass since 0.13 (decision 160), nothing to carry over
            if let Some(v) = &self.performance {
                l.smoothness = v.to_lowercase();
            }
            if let Some(v) = &self.theme {
                l.appearance = v.to_lowercase();
            }
        }
        if !self.profiles.iter().any(|p| p.name == self.active_profile) {
            self.active_profile = self.profiles[0].name.clone();
        }
        (self.theme, self.glass_tint, self.refraction, self.blur, self.show_borders, self.live_backdrop, self.performance) = (None, None, None, None, None, None, None);
    }

    /// The profile being used (and edited).
    pub fn looks(&self) -> &Looks {
        let i = self.profiles.iter().position(|p| p.name == self.active_profile).unwrap_or(0);
        &self.profiles[i].looks
    }

    pub fn looks_mut(&mut self) -> &mut Looks {
        if self.profiles.is_empty() {
            self.profiles.push(Profile::default());
        }
        let i = self.profiles.iter().position(|p| p.name == self.active_profile).unwrap_or(0);
        &mut self.profiles[i].looks
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(config_dir());
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::path(), s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_become_the_default_profile() {
        let old = r#"{"hotkey":"Alt+Space","glass_tint":0.6,"blur":30.0,"performance":"lite","theme":"Dark","show_borders":true}"#;
        let mut c: Config = serde_json::from_str(old).unwrap();
        c.migrate();
        let l = c.looks();
        assert_eq!((l.frost, l.blur, l.smoothness.as_str(), l.appearance.as_str(), l.show_borders), (0.6, 30.0, "lite", "dark", true));
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("glass_tint") && json.contains("\"profiles\""));
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(back.looks(), c.looks());
    }
}
