//! Glare — a liquid-glass, Spotlight-style launcher for Windows.
//!
//! `search`, `config` and `adapt` are platform-free and unit-tested anywhere;
//! `win` (providers, shell integration) and `ui` (Direct3D/DirectComposition renderer) are Windows-only.

pub mod adapt;
pub mod config;
pub mod search;

#[cfg(windows)]
pub mod ui;
#[cfg(windows)]
pub mod win;
