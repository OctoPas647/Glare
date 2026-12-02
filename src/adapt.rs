//! Adaptive graphics: how much of the liquid-glass pipeline this PC can run without crashing.
//!
//! Glare starts at `Full`. If it ever dies while a graphics stage is running (opening, drawing,
//! live capture), the next start steps one level down and remembers it. The tray menu shows the
//! level and can try the full look again. Platform-free so the rules are unit-tested anywhere;
//! `ui::guard` applies them on Windows.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Live refraction of what's behind (Windows.Graphics.Capture) + full-quality glass
    #[default]
    Full,
    /// Full-quality glass over a snapshot taken when Glare opens (no live capture)
    Snapshot,
    /// Lite tier: frozen backdrop, quarter-resolution blur
    Lite,
    /// Lite tier on the WARP software rasterizer: no GPU driver involved at all
    Software,
}

impl Level {
    pub fn lower(self) -> Level {
        match self {
            Level::Full => Level::Snapshot,
            Level::Snapshot => Level::Lite,
            Level::Lite | Level::Software => Level::Software,
        }
    }

    pub fn allows_live(self) -> bool {
        self == Level::Full
    }

    pub fn forces_lite(self) -> bool {
        self >= Level::Lite
    }

    pub fn software(self) -> bool {
        self == Level::Software
    }

    pub fn label(self) -> &'static str {
        match self {
            Level::Full => "Full (live glass)",
            Level::Snapshot => "Snapshot glass (live capture off)",
            Level::Lite => "Lite",
            Level::Software => "Software rendering",
        }
    }
}

/// Stages that touch the GPU, the driver or screen capture. A crash anywhere else (search,
/// a provider) never changes the graphics level.
pub fn is_graphics_stage(stage: &str) -> bool {
    ["gfx", "show", "draw", "live", "present"].iter().any(|p| stage.starts_with(p))
}

/// Bumped when levels stored by older versions can't be trusted. 1: 0.2–0.5.10 crashed on every
/// first open with a bug in Glare's own snapshot code (not the GPU), and 0.4–0.5.10 stepped the
/// graphics down for it, so those levels are reset once. 2: 0.11 killed a still-starting Glare
/// when a second copy launched (Run key + LeanStartup at login); the killed run's breadcrumb
/// looked like a driver crash and stepped the graphics down, so those levels are reset once too.
pub const GRAPHICS_EPOCH: u32 = 2;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct GraphicsState {
    pub level: Level,
    /// What made Glare step down (shown in the tray menu and the log)
    pub reason: String,
    /// Build that last changed the level
    pub build: u32,
    /// Crashes seen in total, and when the last one was (unix seconds)
    pub crashes: u32,
    pub last_crash: i64,
    /// When Glare last restarted itself after a crash (unix seconds)
    pub last_restart: i64,
    /// Newest crash report (full path), and whether the user has been told about it yet
    pub last_report: String,
    pub unseen_report: bool,
    /// `GRAPHICS_EPOCH` this state was last checked against
    pub epoch: u32,
}

/// Minimum time between two automatic restarts when a crash did not lower the level
/// (so a crash that keeps happening can never turn into a restart loop).
pub const RESTART_COOLDOWN_SECS: i64 = 300;

impl GraphicsState {
    /// Record a crash in `stage`. Returns true when the level went down.
    /// `outside_glare`: the crash happened in another module (GPU driver, Windows graphics,
    /// screen capture, an overlay) or is unknown. A crash in Glare's own code is a Glare bug,
    /// not a sign the PC can't run the graphics, so it never lowers the level.
    pub fn record_crash(&mut self, stage: &str, detail: &str, outside_glare: bool, build: u32, now: i64) -> bool {
        self.crashes += 1;
        self.last_crash = now;
        if !is_graphics_stage(stage) || !outside_glare {
            return false;
        }
        let next = self.level.lower();
        if next == self.level {
            return false;
        }
        self.level = next;
        self.build = build;
        self.reason = if detail.is_empty() { format!("crash in {stage}") } else { format!("crash in {stage}: {detail}") };
        true
    }

    /// Lower the level for a reason that isn't a crash (e.g. the GPU keeps resetting).
    pub fn step_down(&mut self, reason: &str, build: u32) -> bool {
        let next = self.level.lower();
        if next == self.level {
            return false;
        }
        self.level = next;
        self.build = build;
        self.reason = reason.to_string();
        true
    }

    /// Restart after a crash only when it made progress (level went down) or the last
    /// automatic restart is long ago.
    pub fn may_restart(&self, lowered: bool, now: i64) -> bool {
        lowered || now - self.last_restart > RESTART_COOLDOWN_SECS
    }

    /// Levels from before `GRAPHICS_EPOCH` are reset once. Returns true when it reset.
    pub fn migrate(&mut self, build: u32) -> bool {
        if self.epoch >= GRAPHICS_EPOCH {
            return false;
        }
        self.epoch = GRAPHICS_EPOCH;
        let changed = self.level != Level::Full;
        self.reset(build);
        changed
    }

    pub fn reset(&mut self, build: u32) {
        self.level = Level::Full;
        self.reason.clear();
        self.build = build;
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn from_json(s: &str) -> GraphicsState {
        serde_json::from_str(s).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_down_one_level_per_graphics_crash() {
        let mut s = GraphicsState::default();
        assert!(s.record_crash("draw:full", "0xC0000005 in nvwgf2umx.dll", true, 7, 100));
        assert_eq!(s.level, Level::Snapshot);
        assert!(s.record_crash("show", "", true, 7, 200));
        assert_eq!(s.level, Level::Lite);
        assert!(s.record_crash("live:frame", "", true, 7, 300));
        assert_eq!(s.level, Level::Software);
        // bottom: stays, reports no progress
        assert!(!s.record_crash("draw:lite", "", true, 7, 400));
        assert_eq!(s.level, Level::Software);
        assert_eq!(s.crashes, 4);
    }

    #[test]
    fn non_graphics_crash_keeps_level() {
        let mut s = GraphicsState::default();
        assert!(!s.record_crash("search", "panic", true, 1, 10));
        assert!(!s.record_crash("", "panic", true, 1, 10));
        assert_eq!(s.level, Level::Full);
        assert_eq!(s.crashes, 2);
    }

    #[test]
    fn restart_never_loops() {
        let mut s = GraphicsState::default();
        let lowered = s.record_crash("draw:full", "", true, 1, 1000);
        assert!(s.may_restart(lowered, 1000));
        s.last_restart = 1000;
        // at the bottom a repeating crash can't restart again within the cooldown
        s.level = Level::Software;
        let lowered = s.record_crash("draw:lite", "", true, 1, 1010);
        assert!(!lowered);
        assert!(!s.may_restart(lowered, 1010));
        assert!(s.may_restart(false, 1000 + RESTART_COOLDOWN_SECS + 1));
    }

    #[test]
    fn levels_gate_features() {
        assert!(Level::Full.allows_live() && !Level::Full.forces_lite());
        assert!(!Level::Snapshot.allows_live() && !Level::Snapshot.forces_lite());
        assert!(Level::Lite.forces_lite() && !Level::Lite.software());
        assert!(Level::Software.forces_lite() && Level::Software.software());
    }

    #[test]
    fn json_roundtrip_and_bad_input() {
        let mut s = GraphicsState::default();
        s.record_crash("live:start", "x", true, 3, 5);
        let back = GraphicsState::from_json(&s.to_json());
        assert_eq!(back, s);
        assert!(s.to_json().contains("\"snapshot\""));
        assert_eq!(GraphicsState::from_json("not json"), GraphicsState::default());
        assert_eq!(GraphicsState::from_json("{\"level\":\"lite\"}").level, Level::Lite);
    }

    #[test]
    fn glare_bugs_never_lower_the_level() {
        let mut s = GraphicsState::default();
        // stack overflow in Glare's own snapshot code while opening: a bug, not the GPU
        assert!(!s.record_crash("show", "exception 0xC00000FD (stack overflow)", false, 10, 1));
        assert!(!s.record_crash("draw:full", "panic: index out of bounds", false, 10, 2));
        assert_eq!(s.level, Level::Full);
        assert_eq!(s.crashes, 2);
    }

    #[test]
    fn old_levels_reset_once() {
        // 0.5.10 on the owner's PC: stepped down to Software by the snapshot bug
        let mut s = GraphicsState::from_json("{\"level\":\"software\",\"reason\":\"crash in show\"}");
        assert_eq!(s.epoch, 0);
        assert!(s.migrate(11));
        assert_eq!(s.level, Level::Full);
        assert_eq!(s.epoch, GRAPHICS_EPOCH);
        // a later real driver crash is kept
        s.record_crash("draw:full", "", true, 11, 5);
        assert!(!s.migrate(12));
        assert_eq!(s.level, Level::Snapshot);
    }

    #[test]
    fn levels_from_0_11_reset_once() {
        // 0.11 on the owner's PC: stepped down by its own instance takeover
        let mut s = GraphicsState::from_json("{\"level\":\"lite\",\"reason\":\"crash in gfx:init\",\"epoch\":1}");
        assert!(s.migrate(20));
        assert_eq!(s.level, Level::Full);
        assert_eq!(s.epoch, GRAPHICS_EPOCH);
        assert!(!s.migrate(21));
    }

    #[test]
    fn manual_step_down_and_reset() {
        let mut s = GraphicsState::default();
        assert!(s.step_down("GPU reset 3 times", 9));
        assert_eq!(s.level, Level::Snapshot);
        assert_eq!(s.reason, "GPU reset 3 times");
        s.reset(9);
        assert_eq!(s.level, Level::Full);
        assert!(s.reason.is_empty());
    }
}
