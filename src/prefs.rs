//! Every setting the settings window shows (decision 85), as data: page, section, label, help,
//! search words, and how to read/write it on a `Config`. The window draws from this list, its
//! search box searches it, and the bar's `settings blur` rows come from it too
//! (`GlareSettingsProvider`). Platform-free and unit-tested.

use crate::config::Config;
use crate::looks::Looks;
use crate::search::engine::Provider;
use crate::search::result::*;
use std::sync::atomic::AtomicBool;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Looks,
    Behaviour,
    Integrations,
    About,
}

impl Page {
    pub const ALL: [Page; 4] = [Page::Looks, Page::Behaviour, Page::Integrations, Page::About];
    pub fn title(self) -> &'static str {
        match self {
            Page::Looks => "Looks",
            Page::Behaviour => "Behaviour",
            Page::Integrations => "Integrations",
            Page::About => "About",
        }
    }
    pub fn glyph(self) -> char {
        match self {
            Page::Looks => '\u{E790}',
            Page::Behaviour => '\u{E713}',
            Page::Integrations => '\u{E71B}',
            Page::About => '\u{E946}',
        }
    }
    /// Pages whose changes the top-left preview shows.
    pub fn previews(self) -> bool {
        self == Page::Looks
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorWhich {
    Accent,
    Glow,
}

pub type GetF = fn(&Config) -> f32;
pub type SetF = fn(&mut Config, f32);
pub type GetB = fn(&Config) -> bool;
pub type SetB = fn(&mut Config, bool);
pub type GetS = fn(&Config) -> String;
pub type SetS = fn(&mut Config, &str);

#[derive(Clone, Copy)]
pub enum Kind {
    Slider { min: f32, max: f32, step: f32, unit: &'static str, get: GetF, set: SetF },
    Toggle { get: GetB, set: SetB },
    Choice { options: &'static [(&'static str, &'static str)], get: GetS, set: SetS },
    Color(ColorWhich),
    Font,
    Text { get: GetS, set: SetS },
    /// 0 = hotkey, 1 = fallback hotkey
    Hotkey(u8),
    /// profile list + presets + rules (one big widget)
    Profiles,
    Button(&'static str),
    /// a status line the window fills in (detected tools, version, graphics level)
    Info(&'static str),
    /// a search source on/off (provider name, `switches::SOURCES`)
    Source(&'static str),
    /// a browser's bookmarks/history on/off
    Browser(&'static str),
    /// a protective switch: turning it off needs a second click after the warning (decision 120)
    Guard { get: GetB, set: SetB, warning: &'static str },
    /// a button that destroys stored data: needs a second click (decision 123)
    Danger(&'static str),
    /// a live OS-synced toggle (e.g. Task Manager Startup Registration), read directly from Windows
    SystemToggle(&'static str),
    /// the Quick Keys editor
    QuickKeys,
}

#[derive(Clone, Copy)]
pub struct Item {
    pub id: &'static str,
    pub page: Page,
    pub section: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub keywords: &'static str,
    pub kind: Kind,
}

impl Item {
    /// Put this setting back to its default (in the profile being edited, for Looks).
    pub fn reset(&self, c: &mut Config) {
        let d = Config::default();
        match self.kind {
            Kind::Slider { get, set, .. } => set(c, get(&d)),
            Kind::Toggle { get, set } => set(c, get(&d)),
            Kind::Choice { get, set, .. } | Kind::Text { get, set } => set(c, &get(&d)),
            Kind::Color(ColorWhich::Accent) => c.looks_mut().accent = None,
            Kind::Color(ColorWhich::Glow) => c.looks_mut().glow = None,
            Kind::Font => c.looks_mut().font = String::new(),
            Kind::Hotkey(0) => c.hotkey = d.hotkey,
            Kind::Hotkey(_) => c.fallback_hotkey = d.fallback_hotkey,
            Kind::Guard { get, set, .. } => set(c, get(&d)),
            Kind::Source(n) => {
                if d.switches.off_sources.contains(n) {
                    c.switches.off_sources.insert(n.to_string());
                } else {
                    c.switches.off_sources.remove(n);
                }
            }
            Kind::Browser(n) => {
                c.switches.off_browsers.remove(n);
            }
            Kind::QuickKeys => c.quick_keys = d.quick_keys,
            _ => {}
        }
    }

    pub fn is_default(&self, c: &Config) -> bool {
        let d = Config::default();
        match self.kind {
            Kind::Slider { get, .. } => (get(c) - get(&d)).abs() < 1e-4,
            Kind::Toggle { get, .. } => get(c) == get(&d),
            Kind::Choice { get, .. } | Kind::Text { get, .. } => get(c) == get(&d),
            Kind::Color(ColorWhich::Accent) => c.looks().accent.is_none(),
            Kind::Color(ColorWhich::Glow) => c.looks().glow.is_none(),
            Kind::Font => c.looks().font.is_empty(),
            Kind::Hotkey(0) => c.hotkey == d.hotkey,
            Kind::Hotkey(_) => c.fallback_hotkey == d.fallback_hotkey,
            Kind::Guard { get, .. } => get(c) == get(&d),
            Kind::Source(n) => c.switches.off_sources.contains(n) == d.switches.off_sources.contains(n),
            Kind::Browser(n) => !c.switches.off_browsers.contains(n),
            Kind::QuickKeys => c.quick_keys == d.quick_keys,
            _ => true,
        }
    }

    pub fn resettable(&self) -> bool {
        !matches!(self.kind, Kind::Profiles | Kind::Button(_) | Kind::Info(_) | Kind::Danger(_) | Kind::SystemToggle(_))
    }
}

// ---- tiny builders (fn pointers: non-capturing closures) ----

macro_rules! lslider {
    ($id:literal, $sec:literal, $label:literal, $help:literal, $kw:literal, $field:ident, $min:expr, $max:expr, $step:expr, $unit:literal) => {
        Item {
            id: $id,
            page: Page::Looks,
            section: $sec,
            label: $label,
            help: $help,
            keywords: $kw,
            kind: Kind::Slider { min: $min, max: $max, step: $step, unit: $unit, get: |c| c.looks().$field, set: |c, v| c.looks_mut().$field = v },
        }
    };
}
macro_rules! ltoggle {
    ($id:literal, $sec:literal, $label:literal, $help:literal, $kw:literal, $field:ident) => {
        Item { id: $id, page: Page::Looks, section: $sec, label: $label, help: $help, keywords: $kw, kind: Kind::Toggle { get: |c| c.looks().$field, set: |c, v| c.looks_mut().$field = v } }
    };
}
macro_rules! lchoice {
    ($id:literal, $sec:literal, $label:literal, $help:literal, $kw:literal, $field:ident, $opts:expr) => {
        Item {
            id: $id,
            page: Page::Looks,
            section: $sec,
            label: $label,
            help: $help,
            keywords: $kw,
            kind: Kind::Choice { options: $opts, get: |c| c.looks().$field.clone(), set: |c, v| c.looks_mut().$field = v.to_string() },
        }
    };
}
macro_rules! anim {
    ($id_on:literal, $id_speed:literal, $label:literal, $help:literal, $field:ident) => {
        [
            Item {
                id: $id_on,
                page: Page::Looks,
                section: "Animations",
                label: $label,
                help: $help,
                keywords: "animation motion",
                kind: Kind::Toggle { get: |c| c.looks().anim.$field.on, set: |c, v| c.looks_mut().anim.$field.on = v },
            },
            Item {
                id: $id_speed,
                page: Page::Looks,
                section: "Animations",
                label: concat!($label, " speed"),
                help: "× the global speed",
                keywords: "animation speed",
                kind: Kind::Slider { min: 0.25, max: 3.0, step: 0.05, unit: "×", get: |c| c.looks().anim.$field.speed, set: |c, v| c.looks_mut().anim.$field.speed = v },
            },
        ]
    };
}

macro_rules! stoggle {
    ($id:literal, $sec:literal, $label:literal, $help:literal, $kw:literal, $field:ident) => {
        Item { id: $id, page: Page::Behaviour, section: $sec, label: $label, help: $help, keywords: $kw, kind: Kind::Toggle { get: |c| c.switches.$field, set: |c, v| c.switches.$field = v } }
    };
}
macro_rules! sguard {
    ($id:literal, $label:literal, $help:literal, $kw:literal, $field:ident, $warn:literal) => {
        Item {
            id: $id,
            page: Page::Behaviour,
            section: "Safety & privacy",
            label: $label,
            help: $help,
            keywords: $kw,
            kind: Kind::Guard { get: |c| c.switches.$field, set: |c, v| c.switches.$field = v, warning: $warn },
        }
    };
}
/// Advanced number stored as u32
macro_rules! snum {
    ($id:literal, $label:literal, $help:literal, $kw:literal, $field:ident, $min:expr, $max:expr, $step:expr, $unit:literal) => {
        Item {
            id: $id,
            page: Page::Behaviour,
            section: "Advanced",
            label: $label,
            help: $help,
            keywords: $kw,
            kind: Kind::Slider { min: $min, max: $max, step: $step, unit: $unit, get: |c| c.switches.$field as f32, set: |c, v| c.switches.$field = v.round() as u32 },
        }
    };
}

const POWERSHELL: &[(&str, &str)] = &[("auto", "pwsh 7 when installed"), ("pwsh", "pwsh 7"), ("windows", "Windows PowerShell 5")];
const MATH_CTRL: &[(&str, &str)] = &[("calculator", "Windows Calculator"), ("desmos", "Desmos"), ("copy", "Copy the expression")];
const LAYOUT: &[(&str, &str)] = &[("list", "One column"), ("pane", "List + preview"), ("classic", "Classic dropdown")];
const ERA: &[(&str, &str)] = &[("", "None"), ("tahoe", "Tahoe 26"), ("bigsur", "Big Sur → Sequoia"), ("yosemite", "Yosemite → Mojave"), ("leopard", "Leopard → Mavericks"), ("tiger", "Tiger")];
const DENSITY: &[(&str, &str)] = &[("compact", "Compact"), ("normal", "Normal"), ("roomy", "Roomy"), ("custom", "Custom")];
const APPEARANCE: &[(&str, &str)] = &[("system", "Follow Windows"), ("light", "Light"), ("dark", "Dark")];
const SMOOTHNESS: &[(&str, &str)] = &[("auto", "Automatic"), ("full", "Full"), ("balanced", "Balanced"), ("lite", "Lite")];
const BUTTONS: &[(&str, &str)] = &[("hover", "On hover"), ("always", "Always"), ("never", "Never")];
const MONITOR: &[(&str, &str)] = &[("mouse", "Under the mouse"), ("active", "Of the active program"), ("main", "Main monitor")];
const AI_PROVIDER: &[(&str, &str)] = &[("local", "Local llama.cpp"), ("openrouter", "OpenRouter")];

fn build() -> Vec<Item> {
    let mut v = vec![
        // ------------------------------------------------------------ Looks
        Item {
            id: "profiles",
            page: Page::Looks,
            section: "Profiles",
            label: "Look profiles",
            help: "Your own looks next to the presets. Rules can switch them by themselves.",
            keywords: "profile preset theme look amoled clear frosted compact big rules battery dark light monitor",
            kind: Kind::Profiles,
        },
        lslider!("width", "Size", "Width", "How wide the bar and the List are", "size wide px", width, 360.0, 1600.0, 4.0, "px"),
        lslider!("bar_height", "Size", "Bar height", "How tall the bar is", "size tall px", bar_height, 24.0, 96.0, 1.0, "px"),
        lslider!("list_height", "Size", "List height", "The tallest the List grows before it scrolls", "size tall max results px", list_height, 120.0, 900.0, 4.0, "px"),
        lslider!("gap", "Size", "Space under the bar", "Between the bar and the List; 0 joins them into one window", "gap space join", gap, 0.0, 40.0, 1.0, "px"),
        lslider!("bar_radius", "Corners", "Bar corners", "Half the bar's height or more makes it a pill", "round radius corner pill", bar_radius, 0.0, 48.0, 1.0, "px"),
        lslider!("panel_radius", "Corners", "List corners", "Roundness of the List under the bar", "round radius corner", panel_radius, 0.0, 48.0, 1.0, "px"),
        Item { id: "font", page: Page::Looks, section: "Text & layout", label: "Font", help: "Any font installed on this PC", keywords: "font typeface family", kind: Kind::Font },
        lslider!("bar_text", "Text & layout", "Bar text size", "What you type", "font size text", bar_text, 12.0, 40.0, 0.5, "px"),
        lslider!("list_text", "Text & layout", "List text size", "Result names; the grey text scales with it", "font size text", list_text, 10.0, 24.0, 0.5, "px"),
        lslider!("icon_size", "Text & layout", "Icon size", "Always fetched pixel-exact", "icon size", icon_size, 16.0, 64.0, 1.0, "px"),
        lchoice!("density", "Text & layout", "Row height", "How much room each result gets", "density compact roomy row height", density, DENSITY),
        lslider!("row_height", "Text & layout", "Custom row height", "Used when Row height is Custom", "row height px", row_height, 16.0, 96.0, 1.0, "px"),
        lchoice!(
            "layout",
            "Text & layout",
            "Layout",
            "One column (today's Spotlight), a list with a preview pane on the right (Yosemite → Sequoia), or Classic: drops from the top-right corner with category names on the left",
            "layout preview pane classic column dropdown",
            layout,
            LAYOUT
        ),
        lslider!("pane_split", "Text & layout", "List width with the preview", "The List's share of the width in the List + preview layout", "pane split preview width", pane_split, 0.3, 0.7, 0.01, "%"),
        lchoice!("era", "Era", "macOS version", "Which Spotlight Era glass and Era motion copy (the presets set it)", "era macos version tiger leopard yosemite big sur tahoe", era, ERA),
        ltoggle!("era_glass", "Era", "Era glass", "That version's frosting or translucency instead of Liquid Glass refraction", "era glass vibrancy aqua refraction", era_glass),
        ltoggle!("era_motion", "Era", "Era motion", "That version's animations instead of Glare's springs (Classic drops down; Yosemite → Sequoia fades)", "era motion animation", era_motion),
        lslider!("blur", "Glass", "Blur", "How soft what's behind the glass looks", "glass blur frosty", blur, 0.0, 60.0, 1.0, "px"),
        lslider!("refraction", "Glass", "Refraction", "How strongly the edges bend what's behind", "glass bend lens refraction", refraction, 0.0, 60.0, 1.0, "px"),
        lslider!("frost", "Glass", "Frost / tint", "0 = ultra-clear, 100 % = fully tinted (how transparent it is)", "glass transparency transparent frost tint opacity", frost, 0.0, 1.0, 0.01, "%"),
        lslider!("rim_light", "Glass", "Rim light", "The bright edge where light catches the glass", "glass highlight rim specular", rim_light, 0.0, 1.0, 0.01, "%"),
        ltoggle!("show_borders", "Glass", "Show borders", "A thin line so the glass edge is always visible", "border outline edge", show_borders),
        lchoice!("appearance", "Glass", "Appearance", "Light or dark glass", "dark mode light theme", appearance, APPEARANCE),
        ltoggle!("pure_black", "Glass", "AMOLED black", "Pure black glass, always dark", "amoled black oled", pure_black),
        Item { id: "accent", page: Page::Looks, section: "Colours", label: "Accent", help: "Selection highlight and buttons. Follows Windows until you pick one.", keywords: "color colour accent highlight", kind: Kind::Color(ColorWhich::Accent) },
        Item { id: "glow", page: Page::Looks, section: "Colours", label: "Glow", help: "The colour the glass is tinted with", keywords: "color colour tint glow glass", kind: Kind::Color(ColorWhich::Glow) },
        lchoice!(
            "smoothness",
            "Smoothness",
            "Smoothness",
            "Automatic measures the PC once. Full: live glass. Balanced: live glass, cheaper blur. Lite: frozen glass, cheapest",
            "performance smooth tier lite balanced full fps",
            smoothness,
            SMOOTHNESS
        ),
        ltoggle!("live_backdrop", "Smoothness", "Live glass", "Keep bending what's behind while Glare is open (Full and Balanced)", "live capture backdrop video", live_backdrop),
        Item {
            id: "anim_on",
            page: Page::Looks,
            section: "Animations",
            label: "Animations",
            help: "All of them. Windows' Animation effects off turns them off too",
            keywords: "animation motion",
            kind: Kind::Toggle { get: |c| c.looks().anim.on, set: |c, v| c.looks_mut().anim.on = v },
        },
        Item {
            id: "anim_speed",
            page: Page::Looks,
            section: "Animations",
            label: "Speed",
            help: "Every animation at once",
            keywords: "animation speed fast slow",
            kind: Kind::Slider { min: 0.25, max: 3.0, step: 0.05, unit: "×", get: |c| c.looks().anim.speed, set: |c, v| c.looks_mut().anim.speed = v },
        },
        Item {
            id: "anim_bounce",
            page: Page::Looks,
            section: "Animations",
            label: "Bounciness",
            help: "0 = no overshoot, 50 % = as designed, 100 % = playful",
            keywords: "animation bounce spring",
            kind: Kind::Slider { min: 0.0, max: 1.0, step: 0.01, unit: "%", get: |c| c.looks().anim.bounce, set: |c, v| c.looks_mut().anim.bounce = v },
        },
    ];
    v.extend(anim!("anim_pop", "anim_pop_speed", "Pop-in", "The bar springing open", pop_in));
    v.extend(anim!("anim_close", "anim_close_speed", "Close", "The quick shrink and fade", close));
    v.extend(anim!("anim_grow", "anim_grow_speed", "List grow", "The List growing and shrinking", list_grow));
    v.extend(anim!("anim_rows", "anim_rows_speed", "Rows sliding in", "New results fading and sliding in", rows));
    v.extend(anim!("anim_sel", "anim_sel_speed", "Selection glide", "The highlight gliding between rows", selection));
    v.extend(anim!("anim_buttons", "anim_buttons_speed", "Buttons fade", "The category buttons fading in", buttons));
    v.extend(anim!("anim_text", "anim_text_speed", "Bar text fade", "The bar text cross-fading as you move through results", text_fade));
    v.extend([
        lchoice!("buttons", "Mouse", "Category buttons", "The four buttons in the bar (Ctrl+1–4 always work)", "buttons chips hover category", buttons, BUTTONS),
        ltoggle!("row_hover", "Mouse", "Row hover highlight", "A lighter fill under the mouse", "hover highlight mouse", row_hover),
        ltoggle!("light_follows", "Mouse", "Light follows the cursor", "The rim light shifts towards the mouse", "light specular mouse cursor", light_follows),
        ltoggle!("grab_cursor", "Mouse", "Grab cursor on the edges", "A move cursor on the bar's empty edges, where you can drag it", "cursor drag move", grab_cursor),
        lchoice!("monitor", "Position", "Opens on", "Which monitor the bar appears on", "monitor screen display multi position", monitor, MONITOR),
        ltoggle!("draggable", "Position", "Draggable", "Drag the bar by its empty edges; the spot is remembered per monitor. Double-click an edge to reset", "move drag position static", draggable),
        ltoggle!("snap", "Position", "Snap to the centre", "Snaps to the monitor's centre lines while dragging", "snap align centre center", snap),
        lslider!("top", "Position", "Height on screen", "Where the bar opens: share of the screen above it", "position top height", top, 0.0, 0.7, 0.01, "%"),
        ltoggle!("fit_to_screen", "Position", "Fit to screen", "Adapts to each display (prioritizing a wider bar), caps results to screen height, and flips upward near the bottom", "fit screen scale display size flip bottom offscreen monitor", fit_to_screen),
        // ------------------------------------------------------------ Behaviour
        Item {
            id: "autostart",
            page: Page::Behaviour,
            section: "Startup",
            label: "Start with Windows",
            help: "Launch Glare in the background when you sign in (synced with Task Manager › Startup apps)",
            keywords: "startup autostart boot windows task manager login launch",
            kind: Kind::SystemToggle("autostart"),
        },
        Item {
            id: "switch_to_open",
            page: Page::Behaviour,
            section: "Opening apps",
            label: "Switch to an app that's already open",
            help: "Enter brings its last used window forward; Shift+Enter opens a new one. Off: Enter always opens a new one",
            keywords: "alt tab switch window open new",
            kind: Kind::Toggle { get: |c| c.switch_to_open, set: |c, v| c.switch_to_open = v },
        },
        Item { id: "hotkey", page: Page::Behaviour, section: "Keyboard", label: "Hotkey", help: "Opens Glare from anywhere", keywords: "hotkey shortcut alt space key", kind: Kind::Hotkey(0) },
        Item { id: "fallback_hotkey", page: Page::Behaviour, section: "Keyboard", label: "Fallback hotkey", help: "Used while another launcher holds the hotkey", keywords: "hotkey shortcut fallback", kind: Kind::Hotkey(1) },
        Item {
            id: "web_search_url",
            page: Page::Behaviour,
            section: "Search",
            label: "Web search",
            help: "{q} is what you typed",
            keywords: "web google search engine url",
            kind: Kind::Text { get: |c| c.web_search_url.clone(), set: |c, v| c.web_search_url = v.to_string() },
        },
        Item {
            id: "max_file_results",
            page: Page::Behaviour,
            section: "Search",
            label: "File results",
            help: "How many files the List shows at most (after Glare restarts)",
            keywords: "files results count",
            kind: Kind::Slider { min: 3.0, max: 40.0, step: 1.0, unit: "", get: |c| c.max_file_results as f32, set: |c, v| c.max_file_results = v.round() as usize },
        },
        Item {
            id: "excluded_paths",
            page: Page::Behaviour,
            section: "Search",
            label: "Hidden folders",
            help: "Path parts hidden from file results, separated by ; (after Glare restarts)",
            keywords: "exclude hide folders paths",
            kind: Kind::Text { get: |c| c.excluded_paths.join("; "), set: |c, v| c.excluded_paths = v.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect() },
        },
        stoggle!(
            "local_index",
            "Search",
            "Local file index",
            "Indexes user folders once at startup for instant file results (skipped on ≤ 4 GB / Lite PCs)",
            "local index files folders startup cache fast",
            local_index
        ),
        Item {
            id: "index_paths",
            page: Page::Behaviour,
            section: "Search",
            label: "Extra indexed folders",
            help: "Extra folders included in the local file index, separated by ;",
            keywords: "index folders paths extra local",
            kind: Kind::Text { get: |c| c.index_paths.join("; "), set: |c, v| c.index_paths = v.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect() },
        },
        Item {
            id: "rebuild_index",
            page: Page::Behaviour,
            section: "Search",
            label: "Rebuild local index now",
            help: "Refreshes cached apps, settings, files and preloaded queries",
            keywords: "rebuild index refresh cache",
            kind: Kind::Button("rebuild_index"),
        },
        Item {
            id: "prewarm_top_apps",
            page: Page::Behaviour,
            section: "Learning",
            label: "Apps to prewarm",
            help: "Your most used apps are read into the file cache at start so they open faster (standby memory only)",
            keywords: "prewarm preload learning cache",
            kind: Kind::Slider { min: 0.0, max: 30.0, step: 1.0, unit: "", get: |c| c.prewarm_top_apps as f32, set: |c, v| c.prewarm_top_apps = v.round() as usize },
        },
        Item {
            id: "default_city",
            page: Page::Behaviour,
            section: "Live answers",
            label: "Weather city",
            help: "Used by `weather` without a city (after Glare restarts)",
            keywords: "weather city location",
            kind: Kind::Text { get: |c| c.default_city.clone(), set: |c, v| c.default_city = v.to_string() },
        },
        Item {
            id: "default_currency",
            page: Page::Behaviour,
            section: "Live answers",
            label: "Currency",
            help: "Your currency for conversions (after Glare restarts)",
            keywords: "currency money eur",
            kind: Kind::Text { get: |c| c.default_currency.clone(), set: |c, v| c.default_currency = v.trim().to_uppercase() },
        },
        Item {
            id: "ai_provider",
            page: Page::Behaviour,
            section: "AI",
            label: "Ask with",
            help: "Only used by `ai:` and the Look with LLM row",
            keywords: "ai llm openrouter llama local",
            kind: Kind::Choice { options: AI_PROVIDER, get: |c| c.ai_provider.clone(), set: |c, v| c.ai_provider = v.to_string() },
        },
        Item {
            id: "openrouter_model",
            page: Page::Behaviour,
            section: "AI",
            label: "OpenRouter model",
            help: "Any OpenRouter model id (the key lives in Windows Credential Manager)",
            keywords: "ai model openrouter",
            kind: Kind::Text { get: |c| c.openrouter_model.clone(), set: |c, v| c.openrouter_model = v.trim().to_string() },
        },
        Item {
            id: "ai_endpoint",
            page: Page::Behaviour,
            section: "AI",
            label: "Local endpoint",
            help: "llama.cpp's OpenAI-compatible address",
            keywords: "ai endpoint llama server",
            kind: Kind::Text { get: |c| c.ai_endpoint.clone(), set: |c, v| c.ai_endpoint = v.trim().to_string() },
        },
        Item {
            id: "ai_idle_minutes",
            page: Page::Behaviour,
            section: "AI",
            label: "Stop the local model after",
            help: "Minutes without a question",
            keywords: "ai idle stop minutes",
            kind: Kind::Slider { min: 1.0, max: 120.0, step: 1.0, unit: "min", get: |c| c.ai_idle_minutes as f32, set: |c, v| c.ai_idle_minutes = v.round() as u32 },
        },
        Item {
            id: "ai_tab_completion",
            page: Page::Behaviour,
            section: "AI",
            label: "AI Tab completion",
            help: "Let the AI suggest completions (off by default)",
            keywords: "ai tab completion",
            kind: Kind::Toggle { get: |c| c.ai_tab_completion, set: |c, v| c.ai_tab_completion = v },
        },
        // ------------------------------------------------------------ Behaviour: function settings (E1)
        stoggle!("echo", "Bar", "Selection echo", "Arrowing through the List shows the selected name + its kind in the bar", "echo selection bar", echo),
        stoggle!("inline_answer", "Bar", "Inline answer", "\"= 4\" right after a math question in the bar", "inline answer math", inline_answer),
        stoggle!("tab_completion", "Bar", "Tab completion", "Grey completion after the text; Tab takes it", "tab completion ghost autocomplete", tab_completion),
        stoggle!("words_en", "Bar", "English words", "Tab completes English words", "tab words english", words_en),
        stoggle!("words_bg", "Bar", "Bulgarian words", "Tab completes Bulgarian words", "tab words bulgarian", words_bg),
        stoggle!("layout_fix", "Bar", "Wrong keyboard layout fix", "ызщешан still finds Spotify", "layout keyboard bulgarian cyrillic", layout_fix),
        stoggle!("commands_first", "Bar", "What you typed beats learning", "An explicit command (volume 30, kill chrome) goes right under the answer", "explicit command learning", commands_first),
        stoggle!("learning", "Learning", "Learn from your picks", "Ranks what you pick for which letters higher (stored data is kept when off)", "learning ranking predict", learning),
        stoggle!("prewarm", "Learning", "Prewarm likely apps", "Reads likely apps into the file cache so they open faster (standby memory only)", "prewarm preload cache", prewarm),
        stoggle!("hot_cache", "Learning", "Preload common queries", "Keeps local results, icons and window targets for your most frequent queries ready in RAM", "hot cache preload common queries answers fast", hot_cache),
        stoggle!("import_userassist", "Learning", "Import Windows launch counts", "How often you opened apps before Glare (UserAssist)", "import userassist history", import_userassist),
        stoggle!("import_typed", "Learning", "Import Windows typed history", "File Explorer search, Win+R and address bar history", "import history explorer run", import_typed),
        Item {
            id: "powershell",
            page: Page::Behaviour,
            section: "Tools & keys",
            label: "PowerShell for command:",
            help: "Which PowerShell runs `command:`",
            keywords: "powershell pwsh command terminal",
            kind: Kind::Choice { options: POWERSHELL, get: |c| c.switches.powershell.clone(), set: |c, v| c.switches.powershell = v.to_string() },
        },
        stoggle!("clip_enter_pastes", "Tools & keys", "Enter pastes clipboard rows", "On: Enter pastes into the app you came from, Ctrl+Enter only copies. Off: the other way round", "clipboard paste copy enter", clip_enter_pastes),
        Item {
            id: "math_ctrl_enter",
            page: Page::Behaviour,
            section: "Tools & keys",
            label: "Ctrl+Enter on a math answer",
            help: "Ctrl+Shift+Enter (and equations) still go to Desmos",
            keywords: "math calculator desmos ctrl enter",
            kind: Kind::Choice { options: MATH_CTRL, get: |c| c.switches.math_ctrl_enter.clone(), set: |c, v| c.switches.math_ctrl_enter = v.to_string() },
        },
        Item { id: "quick_keys", page: Page::Behaviour, section: "Quick Keys", label: "Quick Keys", help: "Type the key (and text) in the bar: `yt cats`. {q} is the text", keywords: "quick keys shortcuts url", kind: Kind::QuickKeys },
        sguard!(
            "double_enter",
            "Double Enter for risky actions",
            "kill, restart / shut down, risky PowerShell and uninstall need Enter twice",
            "confirm double enter kill risky",
            double_enter,
            "Off: kill, restart, shut down, uninstall and commands like Remove-Item -Recurse run on the first Enter."
        ),
        sguard!(
            "skip_private_clips",
            "Skip password-manager content",
            "What password managers mark as private never enters the clipboard history",
            "password clipboard private",
            skip_private_clips,
            "Off: passwords you copy from a password manager are stored in Glare's clipboard history (on this PC)."
        ),
        sguard!(
            "network_when_asked",
            "Network only when asked",
            "Nothing you type leaves the PC unless you clearly ask (weather, 100 usd to eur, define …, Search the web)",
            "network privacy online internet",
            network_when_asked,
            "Off: words you type can be sent while you type — to dictionaryapi.dev (definitions), open-meteo.com (time and weather for place names), open.er-api.com (currency) and your search engine (suggestions)."
        ),
        Item { id: "forget_learning", page: Page::Behaviour, section: "Stored data", label: "Forget what Glare learned", help: "Your picks, launch counts and times (can't be undone)", keywords: "forget learning reset", kind: Kind::Danger("forget_learning") },
        Item { id: "forget_clips", page: Page::Behaviour, section: "Stored data", label: "Forget clipboard history", help: "Every stored clipboard item, pinned ones too (can't be undone)", keywords: "forget clipboard clear", kind: Kind::Danger("forget_clips") },
        Item { id: "forget_imported", page: Page::Behaviour, section: "Stored data", label: "Forget imported Windows history", help: "File Explorer, Win+R and address bar history (can't be undone)", keywords: "forget import history", kind: Kind::Danger("forget_imported") },
        Item { id: "forget_searches", page: Page::Behaviour, section: "Stored data", label: "Forget all search history", help: "Everything you searched, imported or typed in Glare (can't be undone). Browser history is read from the browsers and isn't stored", keywords: "forget search history clear", kind: Kind::Danger("forget_searches") },
        snum!("debounce_ms", "Typing pause before slow search", "How long typing must pause before the index, Everything and the network are asked", "debounce delay typing", debounce_ms, 0.0, 500.0, 10.0, "ms"),
        Item {
            id: "half_life_days",
            page: Page::Behaviour,
            section: "Advanced",
            label: "Learning half-life",
            help: "After this many days a pick counts half as much",
            keywords: "learning half life decay",
            kind: Kind::Slider { min: 1.0, max: 365.0, step: 1.0, unit: "days", get: |c| c.switches.half_life_days, set: |c, v| c.switches.half_life_days = v },
        },
        Item {
            id: "prewarm_threshold",
            page: Page::Behaviour,
            section: "Advanced",
            label: "Prewarm threshold",
            help: "How sure Glare must be about the Top Hit before prewarming it (0.85 = as designed)",
            keywords: "prewarm threshold score",
            kind: Kind::Slider { min: 0.4, max: 1.6, step: 0.01, unit: "×", get: |c| c.switches.prewarm_threshold, set: |c, v| c.switches.prewarm_threshold = v },
        },
        snum!("section_results", "Results per section", "Scales how many rows each section shows (5 = as designed)", "results section count rows", section_results, 1.0, 20.0, 1.0, ""),
        snum!("clip_days", "Clipboard history keeps", "Unpinned items older than this are dropped", "clipboard days age", clip_days, 1.0, 365.0, 1.0, "days"),
        snum!("clip_max", "Clipboard history size", "At most this many items", "clipboard size max items", clip_max, 50.0, 10000.0, 50.0, ""),
        stoggle!("auto_update", "Updates", "Install updates automatically", "When a new version is out, Glare installs it once the bar has been closed for a minute, then tells you", "update automatic install auto", auto_update),
        snum!("update_hours", "Update check every", "How often Glare looks for a new version", "update check interval", update_hours, 1.0, 168.0, 1.0, "h"),
        snum!("browser_refresh_min", "Re-read browsers every", "Bookmarks and history refresh", "browser refresh interval", browser_refresh_min, 5.0, 240.0, 5.0, "min"),
        snum!("apps_refresh_min", "Re-read the app list every", "Checked when the bar opens", "apps refresh interval", apps_refresh_min, 1.0, 120.0, 1.0, "min"),
        // ------------------------------------------------------------ Integrations
        Item { id: "tools", page: Page::Integrations, section: "Programs Glare works with", label: "Detected", help: "", keywords: "everything wiztree geek quicklook integrations", kind: Kind::Info("tools") },
        Item {
            id: "integrations_next",
            page: Page::Integrations,
            section: "Coming next",
            label: "More integrations",
            help: "Game launchers, dev tools, Spotify/Discord/Telegram, Tailscale, Immich, local AI, smart home and self-hosted apps arrive in Version E",
            keywords: "steam spotify discord tailscale home assistant",
            kind: Kind::Info("next"),
        },
        // ------------------------------------------------------------ About
        Item { id: "version", page: Page::About, section: "Glare", label: "Version", help: "", keywords: "version update about", kind: Kind::Info("version") },
        Item { id: "check_update", page: Page::About, section: "Glare", label: "Check for updates", help: "", keywords: "update", kind: Kind::Button("check_update") },
        Item { id: "graphics", page: Page::About, section: "Graphics", label: "Graphics level", help: "", keywords: "graphics gpu level crash", kind: Kind::Info("graphics") },
        Item { id: "try_full", page: Page::About, section: "Graphics", label: "Try full glass again", help: "", keywords: "graphics full glass", kind: Kind::Button("try_full") },
        Item { id: "open_log", page: Page::About, section: "Files", label: "Open log file", help: "", keywords: "log", kind: Kind::Button("open_log") },
        Item { id: "crash_folder", page: Page::About, section: "Files", label: "Crash reports folder", help: "", keywords: "crash reports", kind: Kind::Button("crash_folder") },
        Item { id: "open_file", page: Page::About, section: "Files", label: "Open settings.json", help: "Everything here is also in this file", keywords: "settings json file", kind: Kind::Button("open_file") },
        Item { id: "reset_all", page: Page::About, section: "Reset", label: "Reset all settings", help: "Every setting back to default (Ctrl+Z undoes it)", keywords: "reset default", kind: Kind::Button("reset_all") },
    ]);
    // one switch per search source and per browser (ids are made once and live for the run)
    let at = v.iter().position(|i| i.id == "learning").unwrap_or(v.len());
    let mut sources: Vec<Item> = crate::switches::SOURCES
        .iter()
        .map(|(name, label, help)| Item {
            id: Box::leak(format!("src_{name}").into_boxed_str()),
            page: Page::Behaviour,
            section: "Search sources",
            label,
            help,
            keywords: "source search provider off",
            kind: Kind::Source(name),
        })
        .collect();
    sources.extend(crate::switches::BROWSERS.iter().map(|b| Item {
        id: Box::leak(format!("browser_{}", b.to_lowercase().replace(' ', "_")).into_boxed_str()),
        page: Page::Behaviour,
        section: "Browsers",
        label: b,
        help: "Its bookmarks and history in the bar",
        keywords: "browser bookmarks history chrome firefox brave opera vivaldi",
        kind: Kind::Browser(b),
    }));
    v.splice(at..at, sources);
    v
}

pub fn items() -> &'static [Item] {
    static ITEMS: OnceLock<Vec<Item>> = OnceLock::new();
    ITEMS.get_or_init(build)
}

pub fn item(id: &str) -> Option<&'static Item> {
    items().iter().find(|i| i.id == id)
}

/// Settings matching `q`, best first (label > section > keywords > help).
pub fn search(q: &str) -> Vec<&'static Item> {
    let q = Query::parse(q, Filter::None);
    if q.norm.is_empty() {
        return Vec::new();
    }
    let mut v: Vec<(f64, &Item)> = items()
        .iter()
        .filter(|i| !matches!(i.kind, Kind::Info(_)) || i.id == "version")
        .map(|i| {
            let s = q.score(i.label).max(q.score(&format!("{} {}", i.section, i.label)) * 0.9).max(i.keywords.split(' ').map(|k| q.score(k)).fold(q.score(i.keywords), f64::max) * 0.8).max(q.score(i.help) * 0.5);
            (s, i)
        })
        .filter(|(s, _)| *s >= 0.35)
        .collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    v.into_iter().map(|(_, i)| i).collect()
}

/// A setting's value as text (search rows, the bar's subtitle).
pub fn value_text(i: &Item, c: &Config) -> String {
    match i.kind {
        Kind::Slider { get, unit, .. } => fmt_value(get(c), unit),
        Kind::Toggle { get, .. } => if get(c) { "On" } else { "Off" }.into(),
        Kind::Choice { options, get, .. } => {
            let v = get(c);
            options.iter().find(|o| o.0 == v).map(|o| o.1.to_string()).unwrap_or(v)
        }
        Kind::Text { get, .. } => get(c),
        Kind::Color(ColorWhich::Accent) => if c.looks().accent.is_some() { "Custom" } else { "Windows accent" }.into(),
        Kind::Color(ColorWhich::Glow) => if c.looks().glow.is_some() { "Custom" } else { "Default" }.into(),
        Kind::Font => if c.looks().font.is_empty() { "Segoe UI Variable".into() } else { c.looks().font.clone() },
        Kind::Hotkey(0) => c.hotkey.clone(),
        Kind::Hotkey(_) => c.fallback_hotkey.clone(),
        Kind::Profiles => c.active_profile.clone(),
        Kind::Guard { get, .. } => if get(c) { "On" } else { "Off" }.into(),
        Kind::Source(n) => if c.switches.source_on(n) { "On" } else { "Off" }.into(),
        Kind::Browser(n) => if c.switches.off_browsers.contains(n) { "Off" } else { "On" }.into(),
        Kind::QuickKeys => format!("{} keys", c.quick_keys.len()),
        _ => String::new(),
    }
}

pub fn fmt_value(v: f32, unit: &str) -> String {
    match unit {
        "%" => format!("{:.0} %", v * 100.0),
        "×" => format!("{v:.2}×"),
        "" => format!("{v:.0}"),
        u => {
            if (v - v.round()).abs() < 0.01 {
                format!("{v:.0} {u}")
            } else {
                format!("{v:.1} {u}")
            }
        }
    }
}

/// Snap a slider value to its step and range.
pub fn snap(v: f32, min: f32, max: f32, step: f32) -> f32 {
    let v = v.clamp(min, max);
    if step > 0.0 {
        (min + ((v - min) / step).round() * step).clamp(min, max)
    } else {
        v
    }
}

/// Load a preset's look into the profile being edited, keeping its position settings.
pub fn apply_preset(c: &mut Config, looks: &Looks) {
    let l = c.looks_mut();
    let keep = (l.monitor.clone(), l.draggable, l.snap, l.top, l.fit_to_screen);
    *l = looks.clone();
    (l.monitor, l.draggable, l.snap, l.top, l.fit_to_screen) = keep;
}

// ---------------------------------------------------------------- the bar: `settings blur`

/// Rows for Glare's own settings in the bar: `settings blur`, `glare settings`, `settings: width`.
pub struct GlareSettingsProvider;

fn wanted(q: &Query) -> Option<String> {
    if q.prefix.as_deref() == Some("settings") {
        return Some(q.text.clone());
    }
    let t = q.text.to_lowercase();
    for p in ["glare settings", "glare setting", "settings", "setting", "glare"] {
        if t == p {
            return Some(String::new());
        }
        if let Some(rest) = t.strip_prefix(&format!("{p} ")) {
            return Some(rest.trim().to_string());
        }
    }
    None
}

impl Provider for GlareSettingsProvider {
    fn name(&self) -> &'static str {
        "glare-settings"
    }
    fn accepts(&self, q: &Query) -> bool {
        wanted(q).is_some()
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let Some(rest) = wanted(q) else { return Vec::new() };
        let mut out = vec![SearchResult::new("glare-settings:", "Glare Settings", Category::Settings)
            .sub("Looks, behaviour, integrations")
            .icon(Icon::Glyph('\u{E713}'))
            .action(Action::Do { op: "glare_settings".into(), arg: String::new() })
            .not_learnable()
            .score(if rest.is_empty() { 0.62 } else { 0.5 })];
        if !rest.is_empty() {
            for (k, i) in search(&rest).into_iter().take(6).enumerate() {
                out.push(
                    SearchResult::new(format!("glare-settings:{}", i.id), format!("Glare: {}", i.label), Category::Settings)
                        .sub(format!("{} › {}", i.page.title(), i.section))
                        .icon(Icon::Glyph(i.page.glyph()))
                        .action(Action::Do { op: "glare_settings".into(), arg: i.id.into() })
                        .not_learnable()
                        .score(0.9 - k as f64 * 0.02),
                );
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_unique_and_resets_work() {
        let mut seen = std::collections::HashSet::new();
        for i in items() {
            assert!(seen.insert(i.id), "duplicate id {}", i.id);
        }
        let mut c = Config::default();
        for i in items() {
            if let Kind::Slider { min, max, set, .. } = i.kind {
                set(&mut c, (min + max) / 2.0);
            }
            if let Kind::Guard { get, set, .. } = i.kind {
                let v = get(&c);
                set(&mut c, !v);
            }
            if let Kind::Source(n) = i.kind {
                c.switches.off_sources.insert(n.to_string());
            }
            if let Kind::Browser(n) = i.kind {
                c.switches.off_browsers.insert(n.to_string());
            }
            if let Kind::Toggle { get, set } = i.kind {
                let v = get(&c);
                set(&mut c, !v);
            }
        }
        for i in items().iter().filter(|i| i.resettable()) {
            i.reset(&mut c);
            assert!(i.is_default(&c), "{} did not reset", i.id);
        }
        assert_eq!(c.looks(), &Looks::default());
        assert_eq!(c.switches, crate::switches::Switches::default());
    }

    #[test]
    fn finds_settings() {
        assert_eq!(search("blur").first().map(|i| i.id), Some("blur"));
        assert_eq!(search("transparency").first().map(|i| i.id), Some("frost"));
        assert!(search("corner").iter().any(|i| i.id == "bar_radius"));
        assert!(search("alt tab").iter().any(|i| i.id == "switch_to_open"));
        assert!(search("task manager").iter().any(|i| i.id == "autostart"));
        assert!(search("fit to screen").iter().any(|i| i.id == "fit_to_screen"));
        assert!(search("local index").iter().any(|i| i.id == "local_index"));
        assert!(search("preload").iter().any(|i| i.id == "hot_cache"));
        assert!(search("zzzzqqq").is_empty());
    }

    #[test]
    fn bar_rows() {
        let p = GlareSettingsProvider;
        let c = AtomicBool::new(false);
        let r = p.search(&Query::parse("settings blur", Filter::None), &c);
        assert_eq!(r[1].key, "glare-settings:blur");
        assert!(p.accepts(&Query::parse("glare settings", Filter::None)));
        assert!(!p.accepts(&Query::parse("spotify", Filter::None)));
        assert!(!p.search(&Query::parse("settings", Filter::None), &c).is_empty());
    }

    #[test]
    fn snapping() {
        assert!((snap(0.333, 0.0, 1.0, 0.01) - 0.33).abs() < 1e-5);
        assert_eq!(snap(731.0, 360.0, 1600.0, 4.0), 732.0);
        assert_eq!(snap(-5.0, 0.0, 48.0, 1.0), 0.0);
    }
}
