#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    glare::ui::app::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Glare is a Windows app. The search core can be tested here with `cargo test`.");
}
