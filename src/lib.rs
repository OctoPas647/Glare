//! Glare — a liquid-glass, Spotlight-style launcher for Windows.
//!
//! `search`, `config`, `looks`, `prefs`, `adapt`, `catch` and `symtab` are platform-free and unit-tested anywhere;
//! `win` (providers, shell integration) and `ui` (Direct3D/DirectComposition renderer) are Windows-only.

pub mod adapt;
pub mod catch;
pub mod config;
pub mod looks;
pub mod prefs;
pub mod search;
pub mod switches;
pub mod symtab;

#[cfg(windows)]
pub mod ui;
#[cfg(windows)]
pub mod win;
