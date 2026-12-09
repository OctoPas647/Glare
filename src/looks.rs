//! Looks: everything about how Glare looks and feels (Version D, decisions 78–91), kept free of
//! Windows so it can be unit-tested anywhere. A `Looks` is one complete look; named **profiles**
//! hold one each, **presets** are built-in looks you can load into a profile, and **rules** can
//! switch profiles by themselves (light/dark, on battery, per monitor — all off by default).
//!
//! Sizes are scaled px (DIPs, decision 80). Defaults reproduce Glare 0.6 exactly.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A colour as hue (0–360), saturation and brightness (0–1), like LToTS' sliders.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Hsv {
    pub fn rgb(self) -> (f32, f32, f32) {
        let h = self.h.rem_euclid(360.0) / 60.0;
        let (s, v) = (self.s.clamp(0.0, 1.0), self.v.clamp(0.0, 1.0));
        let c = v * s;
        let x = c * (1.0 - (h % 2.0 - 1.0).abs());
        let (r, g, b) = match h as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = v - c;
        (r + m, g + m, b + m)
    }

    pub fn from_rgb(r: f32, g: f32, b: f32) -> Hsv {
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let d = max - min;
        let h = if d <= 1e-6 {
            0.0
        } else if max == r {
            60.0 * (((g - b) / d).rem_euclid(6.0))
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        Hsv { h, s: if max <= 1e-6 { 0.0 } else { d / max }, v: max }
    }
}

/// Swatches shown under the colour sliders (LToTS-style).
pub const SWATCHES: [(f32, f32, f32); 10] = [
    (0.00, 0.47, 0.84),
    (0.55, 0.42, 1.00),
    (0.92, 0.26, 0.45),
    (1.00, 0.55, 0.20),
    (0.98, 0.78, 0.18),
    (0.25, 0.80, 0.45),
    (0.15, 0.78, 0.82),
    (0.55, 0.55, 0.60),
    (0.10, 0.10, 0.12),
    (0.96, 0.96, 0.97),
];

/// One animation: on/off and its own speed (× the global speed).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(default)]
pub struct Anim {
    pub on: bool,
    pub speed: f32,
}

impl Default for Anim {
    fn default() -> Self {
        Anim { on: true, speed: 1.0 }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Animations {
    /// all animations (Windows' "Animation effects" off still turns them off too)
    pub on: bool,
    /// global speed: 2 = twice as fast
    pub speed: f32,
    /// 0 = no overshoot, 0.5 = Glare's springs as designed, 1 = playful
    pub bounce: f32,
    pub pop_in: Anim,
    pub close: Anim,
    pub list_grow: Anim,
    pub rows: Anim,
    pub selection: Anim,
    pub buttons: Anim,
    pub text_fade: Anim,
}

impl Default for Animations {
    fn default() -> Self {
        let a = Anim::default();
        Animations { on: true, speed: 1.0, bounce: 0.5, pop_in: a, close: a, list_grow: a, rows: a, selection: a, buttons: a, text_fade: a }
    }
}

impl Animations {
    /// A spring's (response seconds, damping) for this animation, from its design values.
    pub fn spring(&self, a: &Anim, base_response: f32, base_damping: f32) -> (f32, f32) {
        let speed = (self.speed * a.speed).clamp(0.1, 10.0);
        let b = self.bounce.clamp(0.0, 1.0);
        let damping = if b <= 0.5 { 1.0 + (base_damping - 1.0) * (b / 0.5) } else { base_damping + (base_damping * 0.6 - base_damping) * ((b - 0.5) / 0.5) };
        (base_response / speed, damping.clamp(0.3, 1.0))
    }

    /// A timed animation's length (seconds) from its design length.
    pub fn duration(&self, a: &Anim, base: f32) -> f32 {
        base / (self.speed * a.speed).clamp(0.1, 10.0)
    }

    /// Is this animation running at all (master switch + its own)?
    pub fn runs(&self, a: &Anim) -> bool {
        self.on && a.on
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Looks {
    // ---- size (scaled px) ----
    pub width: f32,
    pub bar_height: f32,
    /// tallest the List can grow
    pub list_height: f32,
    // ---- corners ----
    /// bar corner radius; half the bar height or more = pill
    pub bar_radius: f32,
    pub panel_radius: f32,
    // ---- text & layout ----
    /// font family; empty = Segoe UI Variable
    pub font: String,
    pub bar_text: f32,
    pub list_text: f32,
    pub icon_size: f32,
    /// "compact" | "normal" | "roomy" | "custom" (then `row_height`)
    pub density: String,
    pub row_height: f32,
    // ---- glass ----
    pub blur: f32,
    pub refraction: f32,
    /// Liquid Glass slider: 0 = ultra-clear, 1 = fully tinted ("frost")
    pub frost: f32,
    /// specular rim light, 0..1 (0.7 = as designed)
    pub rim_light: f32,
    pub show_borders: bool,
    /// "system" | "light" | "dark"
    pub appearance: String,
    /// AMOLED: pure black glass, always dark
    pub pure_black: bool,
    // ---- colours (None = follow Windows / the theme) ----
    pub accent: Option<Hsv>,
    pub glow: Option<Hsv>,
    // ---- smoothness ----
    /// "auto" | "full" | "balanced" | "lite"
    pub smoothness: String,
    /// refract a live capture while open (Full and Balanced)
    pub live_backdrop: bool,
    // ---- motion ----
    pub anim: Animations,
    // ---- mouse ----
    /// category buttons: "hover" | "always" | "never"
    pub buttons: String,
    /// the Hover Highlight; the mouse never moves the Selection (decision 147)
    pub row_hover: bool,
    pub light_follows: bool,
    pub grab_cursor: bool,
    // ---- position ----
    /// which monitor the bar opens on: "mouse" | "active" | "main"
    pub monitor: String,
    pub draggable: bool,
    /// snap to the monitor's centre lines while dragging
    pub snap: bool,
    /// default height on the monitor: share of the work area above the bar
    pub top: f32,
    /// Display Auto-Fit: adapt width (prioritizing a wide bar) and keep the Panel on screen
    pub fit_to_screen: bool,
    // ---- layout & era (Version D2) ----
    /// "list" (single column) | "pane" (list + preview pane on the right) | "classic" (dropdown
    /// from the top-right corner, category names in a left column)
    pub layout: String,
    /// space between the bar and the List
    pub gap: f32,
    /// pane layout: the List's share of the width (the preview takes the rest)
    pub pane_split: f32,
    /// which macOS Spotlight this look copies: "" | "tahoe" | "bigsur" | "yosemite" | "leopard" | "tiger"
    pub era: String,
    /// that version's frosting / translucency instead of Liquid Glass refraction
    pub era_glass: bool,
    /// that version's animations instead of Glare's springs
    pub era_motion: bool,
}

impl Default for Looks {
    fn default() -> Self {
        Looks {
            width: 720.0,
            bar_height: 56.0,
            list_height: 436.0,
            bar_radius: 28.0,
            panel_radius: 24.0,
            font: String::new(),
            bar_text: 22.0,
            list_text: 15.0,
            icon_size: 32.0,
            density: "normal".into(),
            row_height: 44.0,
            blur: 18.0,
            refraction: 26.0,
            frost: 0.25,
            rim_light: 0.7,
            show_borders: false,
            appearance: "system".into(),
            pure_black: false,
            accent: None,
            glow: None,
            smoothness: "auto".into(),
            live_backdrop: true,
            anim: Animations::default(),
            buttons: "hover".into(),
            row_hover: true,
            light_follows: true,
            grab_cursor: true,
            monitor: "mouse".into(),
            draggable: true,
            snap: true,
            top: 0.20,
            fit_to_screen: true,
            layout: "list".into(),
            gap: 8.0,
            pane_split: 0.42,
            era: String::new(),
            era_glass: true,
            era_motion: true,
        }
    }
}

/// Sizes the renderer uses, derived from a `Looks` and clamped to sane ranges (DIPs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub margin: f32,
    pub width: f32,
    pub bar_h: f32,
    pub gap: f32,
    pub list_h: f32,
    pub row_h: f32,
    pub answer_h: f32,
    pub header_h: f32,
    pub icon: f32,
    pub chip: f32,
    pub pad: f32,
    pub footer_h: f32,
    pub bar_radius: f32,
    pub panel_radius: f32,
    pub sel_radius: f32,
    pub bar_text: f32,
    pub list_text: f32,
    /// 0 list, 1 list + preview pane, 2 classic
    pub layout: u8,
    /// 0 none, 1 Tahoe, 2 Big Sur, 3 Yosemite, 4 Leopard, 5 Tiger
    pub era: u8,
    /// pane layout: the List's share of the width
    pub split: f32,
    /// true when the Bar is near the bottom of the monitor and the Panel grows upward above it
    pub flipped: bool,
}

impl Default for Metrics {
    fn default() -> Self {
        Looks::default().metrics()
    }
}

impl Looks {
    pub fn row_h(&self) -> f32 {
        match self.density.as_str() {
            "compact" => 36.0,
            "roomy" => 52.0,
            "custom" => self.row_height,
            _ => 44.0,
        }
    }

    pub fn metrics(&self) -> Metrics {
        let bar_h = self.bar_height.clamp(24.0, 96.0);
        let list_text = self.list_text.clamp(10.0, 24.0);
        let icon = self.icon_size.clamp(16.0, 64.0).round();
        let row_h = self.row_h().clamp(16.0, 96.0).max(icon + 4.0).max(list_text * 1.5).round();
        let panel_radius = self.panel_radius.clamp(0.0, 48.0);
        Metrics {
            margin: 36.0,
            width: self.width.clamp(360.0, 1600.0).round(),
            bar_h,
            gap: self.gap.clamp(0.0, 40.0),
            list_h: self.list_height.clamp(120.0, 900.0).round(),
            row_h,
            answer_h: row_h + 16.0,
            header_h: (26.0 * list_text / 15.0).round(),
            icon,
            chip: (bar_h * 0.57).clamp(18.0, 44.0).round(),
            pad: 6.0,
            footer_h: 26.0,
            bar_radius: self.bar_radius.clamp(0.0, bar_h / 2.0),
            panel_radius,
            sel_radius: (panel_radius * 0.42).clamp(2.0, 16.0),
            bar_text: self.bar_text.clamp(12.0, 40.0),
            list_text,
            layout: match self.layout.as_str() {
                "pane" => 1,
                "classic" => 2,
                _ => 0,
            },
            era: match self.era.as_str() {
                "tahoe" => 1,
                "bigsur" => 2,
                "yosemite" => 3,
                "leopard" => 4,
                "tiger" => 5,
                _ => 0,
            },
            split: self.pane_split.clamp(0.3, 0.7),
            flipped: false,
        }
    }

    /// Display Auto-Fit (GLOSSARY: Display Auto-Fit): adapt metrics to the target monitor's work
    /// area, prioritizing a wider Bar across display sizes, capping Panel height so results never
    /// extend off the bottom of the screen, and flipping the Panel upward above the Bar when near
    /// the bottom edge.
    pub fn fit_for_display(&self, work_w_dip: f32, work_h_dip: f32, avail_below_dip: f32, avail_above_dip: f32, allow_flip: bool) -> Metrics {
        let mut m = self.metrics();
        let work_w = work_w_dip.max(360.0);
        let work_h = work_h_dip.max(240.0);
        if work_h < 740.0 || work_w < 900.0 {
            m.margin = 24.0;
        }
        let max_w = (work_w - 24.0).max(320.0);
        if self.fit_to_screen {
            // Prioritize a wider search bar on larger displays while preserving compact choices
            // (width < 700) and maximizing comfortable width on smaller / high-DPI screens.
            let display_boost = if work_w >= 1200.0 {
                (1.0 + ((work_w - 1200.0) / 1400.0) * 0.35).clamp(1.0, 1.35)
            } else {
                1.0
            };
            let wide_floor = if self.width >= 700.0 {
                // Floor = 48% of the screen (capped at 980), but never below the user's own width.
                // NOT `.clamp(m.width, 980.0)`: that panics when the width is set above 980.
                (work_w * 0.48).min(980.0).max(m.width)
            } else {
                m.width
            };
            let preferred_w = (m.width * display_boost).max(wide_floor);
            m.width = preferred_w.min(max_w).clamp(320.0, 1600.0).round();
            // On taller screens let the default List breathe slightly; on shorter screens fit cleanly
            if work_h > 1050.0 && self.list_height >= 420.0 {
                let extra = ((work_h - 1050.0) * 0.25).min(140.0);
                m.list_h = (m.list_h + extra).min(900.0).round();
            }
        } else {
            // Even with Fit to screen off, never let the Bar run off the monitor horizontally
            m.width = m.width.min(max_w).clamp(320.0, 1600.0).round();
        }

        // Always prevent results from extending off the bottom (or top when flipped) of the monitor
        let edge_pad = 10.0;
        let below = (avail_below_dip - edge_pad - m.gap).max(0.0);
        let above = (avail_above_dip - edge_pad - m.gap).max(0.0);
        let min_comfortable = (m.row_h * 3.0 + m.header_h + 2.0 * m.pad).min(m.list_h);
        let min_list = (m.row_h + 2.0 * m.pad).min(m.list_h);

        if allow_flip && below < min_comfortable && above > below + m.row_h {
            m.flipped = true;
            m.list_h = m.list_h.min(above.max(min_list)).floor();
        } else {
            m.flipped = false;
            m.list_h = m.list_h.min(below.max(min_list)).floor();
        }
        m
    }

    /// The era whose glass applies ("" when Era glass is off or the look has no era).
    pub fn glass_era(&self) -> &str {
        if self.era_glass {
            self.era.as_str()
        } else {
            ""
        }
    }

    /// The animations actually used: the look's, adjusted to its era when Era motion is on
    /// (decision 109). Classic: the List just drops down, nothing springs. Yosemite → Sequoia:
    /// quick fades, no bounce, rows don't slide in.
    pub fn motion(&self) -> Animations {
        let mut a = self.anim.clone();
        if !self.era_motion {
            return a;
        }
        match self.era.as_str() {
            "leopard" | "tiger" => {
                for x in [&mut a.pop_in, &mut a.close, &mut a.list_grow, &mut a.rows, &mut a.selection] {
                    x.on = false;
                }
                a.bounce = 0.0;
            }
            "bigsur" | "yosemite" => {
                a.bounce = 0.0;
                a.rows.on = false;
                a.pop_in.speed *= 1.4;
                a.close.speed *= 1.3;
            }
            _ => {}
        }
        a
    }

    /// The tier this look asks for: None = Glare measures the PC (auto).
    pub fn forced_tier(&self) -> Option<&'static str> {
        match self.smoothness.to_lowercase().as_str() {
            "full" => Some("full"),
            "balanced" => Some("balanced"),
            "lite" => Some("lite"),
            _ => None,
        }
    }
}

/// A named look you keep (like LToTS' look profiles).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub looks: Looks,
}

impl Default for Profile {
    fn default() -> Self {
        Profile { name: "Default".into(), looks: Looks::default() }
    }
}

/// Switch profiles by themselves (decision 84). All empty = manual (decision 86).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Rules {
    pub light: Option<String>,
    pub dark: Option<String>,
    pub battery: Option<String>,
    /// monitor device name (\\.\DISPLAY2) → profile
    pub monitors: BTreeMap<String, String>,
}

impl Rules {
    pub fn manual(&self) -> bool {
        self.light.is_none() && self.dark.is_none() && self.battery.is_none() && self.monitors.is_empty()
    }
}

/// Which profile applies now: a monitor rule beats battery, battery beats light/dark, and
/// without a matching rule the active profile is used. Unknown names fall through.
pub fn choose<'a>(profiles: &'a [Profile], active: &str, rules: &Rules, dark: bool, on_battery: bool, monitor: &str) -> Option<&'a Profile> {
    let find = |n: &str| profiles.iter().find(|p| p.name == n);
    rules
        .monitors
        .get(monitor)
        .and_then(|n| find(n))
        .or_else(|| if on_battery { rules.battery.as_deref().and_then(find) } else { None })
        .or_else(|| if dark { rules.dark.as_deref() } else { rules.light.as_deref() }.and_then(find))
        .or_else(|| find(active))
        .or_else(|| profiles.first())
}

/// Built-in looks to load into a profile: Glare's own, the older macOS Spotlights (Version D2,
/// decisions 104–110) and a few styles. Fonts are the closest ones Windows has (decision 107).
pub fn presets() -> Vec<(&'static str, &'static str, Looks)> {
    let d = Looks::default();
    vec![
        ("macOS 27", "Glare's own look: today's Spotlight", d.clone()),
        (
            "Tahoe 26",
            "The first Liquid Glass Spotlight: clearer, buttons always shown",
            Looks { era: "tahoe".into(), buttons: "always".into(), frost: 0.08, blur: 12.0, refraction: 34.0, rim_light: 0.85, bar_height: 60.0, bar_radius: 30.0, ..d.clone() },
        ),
        (
            "Big Sur → Sequoia",
            "Rounded window, list with a preview on the right",
            Looks {
                era: "bigsur".into(),
                layout: "pane".into(),
                width: 760.0,
                bar_height: 52.0,
                bar_radius: 12.0,
                panel_radius: 12.0,
                gap: 2.0,
                list_height: 420.0,
                bar_text: 22.0,
                list_text: 14.0,
                icon_size: 24.0,
                density: "custom".into(),
                row_height: 32.0,
                frost: 0.45,
                blur: 30.0,
                rim_light: 0.6,
                buttons: "never".into(),
                ..d.clone()
            },
        ),
        (
            "Yosemite → Mojave",
            "Flat frosted vibrancy, list with a preview on the right",
            Looks {
                era: "yosemite".into(),
                layout: "pane".into(),
                width: 680.0,
                bar_height: 48.0,
                bar_radius: 6.0,
                panel_radius: 6.0,
                gap: 1.0,
                list_height: 400.0,
                bar_text: 21.0,
                list_text: 13.5,
                icon_size: 20.0,
                density: "custom".into(),
                row_height: 26.0,
                frost: 0.55,
                blur: 34.0,
                rim_light: 0.4,
                buttons: "never".into(),
                ..d.clone()
            },
        ),
        (
            "Classic Leopard → Mavericks",
            "Drops from the top-right corner, translucent white",
            Looks {
                era: "leopard".into(),
                layout: "classic".into(),
                width: 470.0,
                bar_height: 34.0,
                bar_radius: 5.0,
                panel_radius: 6.0,
                gap: 1.0,
                list_height: 560.0,
                font: "Lucida Sans Unicode".into(),
                bar_text: 13.5,
                list_text: 12.5,
                icon_size: 16.0,
                density: "custom".into(),
                row_height: 20.0,
                frost: 0.85,
                blur: 6.0,
                rim_light: 0.2,
                appearance: "light".into(),
                buttons: "never".into(),
                ..d.clone()
            },
        ),
        (
            "Classic Tiger",
            "10.4: glossy blue Aqua, drops from the top-right corner",
            Looks {
                era: "tiger".into(),
                layout: "classic".into(),
                width: 470.0,
                bar_height: 34.0,
                bar_radius: 4.0,
                panel_radius: 4.0,
                gap: 0.0,
                list_height: 560.0,
                font: "Lucida Sans Unicode".into(),
                bar_text: 13.5,
                list_text: 12.5,
                icon_size: 16.0,
                density: "custom".into(),
                row_height: 20.0,
                frost: 1.0,
                blur: 0.0,
                rim_light: 0.0,
                appearance: "light".into(),
                buttons: "never".into(),
                ..d.clone()
            },
        ),
        (
            "Clear",
            "Ultra-clear glass with a thin border",
            Looks { frost: 0.0, blur: 10.0, refraction: 32.0, show_borders: true, rim_light: 0.9, ..d.clone() },
        ),
        ("Frosted", "Heavily frosted, calm glass", Looks { frost: 0.75, blur: 32.0, refraction: 18.0, rim_light: 0.5, ..d.clone() }),
        ("AMOLED", "Pure black glass, always dark", Looks { pure_black: true, appearance: "dark".into(), frost: 1.0, rim_light: 0.55, ..d.clone() }),
        (
            "Compact",
            "Smaller bar, tighter List",
            Looks { width: 600.0, bar_height: 46.0, bar_radius: 23.0, list_height: 380.0, bar_text: 18.0, list_text: 13.5, icon_size: 24.0, density: "compact".into(), panel_radius: 18.0, ..d.clone() },
        ),
        (
            "Big",
            "For a TV or a big monitor across the room",
            Looks { width: 960.0, bar_height: 72.0, bar_radius: 36.0, list_height: 560.0, bar_text: 28.0, list_text: 19.0, icon_size: 40.0, density: "roomy".into(), panel_radius: 30.0, ..d },
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_glare_0_6() {
        let m = Looks::default().metrics();
        assert_eq!((m.width, m.bar_h, m.list_h, m.row_h, m.answer_h, m.header_h, m.icon, m.chip), (720.0, 56.0, 436.0, 44.0, 60.0, 26.0, 32.0, 32.0));
        assert_eq!((m.bar_radius, m.panel_radius), (28.0, 24.0));
        let a = Animations::default();
        assert_eq!(a.spring(&a.selection, 0.22, 0.88), (0.22, 0.88));
    }

    #[test]
    fn hsv_roundtrip() {
        for (r, g, b) in SWATCHES {
            let (r2, g2, b2) = Hsv::from_rgb(r, g, b).rgb();
            assert!((r - r2).abs() < 1e-3 && (g - g2).abs() < 1e-3 && (b - b2).abs() < 1e-3);
        }
    }

    #[test]
    fn clamps_and_density() {
        let l = Looks { width: 50.0, bar_height: 200.0, icon_size: 60.0, density: "compact".into(), bar_radius: 999.0, ..Looks::default() };
        let m = l.metrics();
        assert_eq!(m.width, 360.0);
        assert_eq!(m.bar_h, 96.0);
        assert_eq!(m.bar_radius, 48.0);
        assert!(m.row_h >= m.icon + 4.0);
    }

    #[test]
    fn bounce_and_speed() {
        let a = Animations { speed: 2.0, bounce: 0.0, ..Animations::default() };
        assert_eq!(a.spring(&a.pop_in, 0.36, 0.68), (0.18, 1.0));
        let b = Animations { bounce: 1.0, ..Animations::default() };
        let (_, d) = b.spring(&b.pop_in, 0.36, 0.68);
        assert!(d < 0.68);
    }

    #[test]
    fn eras() {
        let ps = presets();
        let classic = &ps.iter().find(|p| p.0 == "Classic Tiger").unwrap().2;
        assert_eq!((classic.metrics().layout, classic.metrics().era), (2, 5));
        let m = classic.motion();
        assert!(!m.pop_in.on && !m.selection.on && m.bounce == 0.0);
        let off = Looks { era_motion: false, ..classic.clone() };
        assert!(off.motion().pop_in.on);
        assert_eq!(Looks { era_glass: false, ..classic.clone() }.glass_era(), "");
        let bs = &ps.iter().find(|p| p.0 == "Big Sur → Sequoia").unwrap().2;
        assert_eq!(bs.metrics().layout, 1);
        assert!(bs.motion().pop_in.on && !bs.motion().rows.on);
        // every preset's sizes are within the clamps
        for (_, _, l) in &ps {
            let m = l.metrics();
            assert!(m.row_h >= m.icon + 4.0 && m.bar_radius <= m.bar_h / 2.0);
        }
    }

    #[test]
    fn rules_pick_profiles() {
        let ps = vec![Profile::default(), Profile { name: "Night".into(), ..Profile::default() }, Profile { name: "Battery".into(), ..Profile::default() }, Profile { name: "TV".into(), ..Profile::default() }];
        let mut r = Rules::default();
        assert!(r.manual());
        assert_eq!(choose(&ps, "Default", &r, true, true, "\\\\.\\DISPLAY2").unwrap().name, "Default");
        r.dark = Some("Night".into());
        r.battery = Some("Battery".into());
        r.monitors.insert("\\\\.\\DISPLAY2".into(), "TV".into());
        assert_eq!(choose(&ps, "Default", &r, true, false, "x").unwrap().name, "Night");
        assert_eq!(choose(&ps, "Default", &r, false, false, "x").unwrap().name, "Default");
        assert_eq!(choose(&ps, "Default", &r, true, true, "x").unwrap().name, "Battery");
        assert_eq!(choose(&ps, "Default", &r, true, true, "\\\\.\\DISPLAY2").unwrap().name, "TV");
        r.dark = Some("Gone".into());
        assert_eq!(choose(&ps, "Default", &r, true, false, "x").unwrap().name, "Default");
    }

    #[test]
    fn display_auto_fit_prioritizes_wide_bar_and_prevents_offscreen() {
        let l = Looks::default();
        // 1920x1080 display: widens bar from 720 while staying comfortably inside work area
        let fhd = l.fit_for_display(1920.0, 1040.0, 750.0, 200.0, true);
        assert!(fhd.width > 720.0 && fhd.width <= 1896.0);
        assert!(!fhd.flipped);
        assert!(fhd.list_h <= 750.0);

        // 2560x1440 display: wider bar than 1080p
        let qhd = l.fit_for_display(2560.0, 1400.0, 950.0, 280.0, true);
        assert!(qhd.width >= fhd.width);
        assert!(!qhd.flipped);

        // Compact 1366x768 @ 125% (~1092x582 DIP) with limited space below: never goes off screen
        let small = l.fit_for_display(1092.0, 582.0, 300.0, 120.0, true);
        assert!(small.width <= 1068.0);
        assert!(!small.flipped);
        assert!(small.list_h <= 300.0 - 10.0 - small.gap);

        // Near bottom of screen (< 3 rows below, plenty of room above): flips upward above the bar
        let bottom = l.fit_for_display(1920.0, 1040.0, 60.0, 820.0, true);
        assert!(bottom.flipped);
        assert!(bottom.list_h <= 820.0 - 10.0 - bottom.gap);
        assert!(bottom.list_h >= 400.0);

        // Narrow portrait screen: clamps bar width cleanly inside monitor
        let portrait = l.fit_for_display(600.0, 1200.0, 700.0, 200.0, true);
        assert!(portrait.width <= 576.0);
        assert!(!portrait.flipped);

        // Fit-to-screen off: keeps configured width when it fits, still prevents bottom overflow
        let fixed = Looks { fit_to_screen: false, ..Looks::default() };
        let m = fixed.fit_for_display(1920.0, 1040.0, 260.0, 600.0, true);
        assert_eq!(m.width, 720.0);
        assert!(!m.flipped);
        assert!(m.list_h <= 260.0 - 10.0 - m.gap);
    }

    #[test]
    fn display_auto_fit_never_panics_for_any_width() {
        // 0.11 crashed on every show with width 1048 (clamp min 1048 > max 980).
        let wide = Looks { width: 1048.0, ..Looks::default() };
        let m = wide.fit_for_display(1536.0, 816.0, 816.0, 0.0, false);
        assert!(m.width >= 1048.0 && m.width <= 1536.0 - 24.0);
        for w in [360.0, 699.0, 700.0, 979.0, 980.0, 981.0, 1048.0, 1400.0, 1600.0, 5000.0] {
            for (sw, sh) in [(600.0, 1200.0), (1092.0, 582.0), (1536.0, 816.0), (1920.0, 1040.0), (3840.0, 2100.0)] {
                for fit in [true, false] {
                    let l = Looks { width: w, fit_to_screen: fit, ..Looks::default() };
                    let m = l.fit_for_display(sw, sh, sh * 0.7, sh * 0.3, true);
                    assert!(m.width >= 320.0 && m.width <= 1600.0);
                }
            }
        }
    }
}
