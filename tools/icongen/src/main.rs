//! glare-icongen — renders the vector logo into `assets/glare.ico`.
//!
//! Windows can't show vector icons in the taskbar, tray, Alt+Tab or Explorer, so the .ico has one
//! frame per size Windows asks for at 100–300 % scaling. `glare.svg` is the master; sizes up to
//! `SMALL_MAX` use `glare-small.svg` (thicker ring and handle, no highlight) so the tray stays crisp.
//!
//! Run from the repo root after editing either SVG, then commit the new `assets/glare.ico`:
//!     cargo run --release --manifest-path tools/icongen/Cargo.toml
//! Optional: `-- --png <dir>` also writes every frame as a PNG to look at.

use resvg::{tiny_skia, usvg};
use std::path::{Path, PathBuf};

/// Small icon (SM_CXSMICON) and big icon (SM_CXICON) at 100–400 % scaling, plus the Explorer/Start
/// sizes (48, 64, 96, 128, 256). Every size Windows asks for exists, so nothing is ever stretched up.
const SIZES: [u32; 19] = [16, 20, 24, 28, 30, 32, 36, 40, 44, 48, 56, 60, 64, 72, 80, 96, 112, 128, 256];
const SMALL_MAX: u32 = 24;

fn load(path: &Path) -> usvg::Tree {
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    usvg::Tree::from_data(&data, &usvg::Options::default()).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn render(tree: &usvg::Tree, px: u32) -> Vec<u8> {
    let mut pix = tiny_skia::Pixmap::new(px, px).unwrap();
    let s = px as f32 / tree.size().width();
    resvg::render(tree, tiny_skia::Transform::from_scale(s, s), &mut pix.as_mut());
    pix.encode_png().unwrap()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let png_dir = args.iter().position(|a| a == "--png").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let assets = Path::new("assets");
    let big = load(&assets.join("glare.svg"));
    let small = load(&assets.join("glare-small.svg"));

    let frames: Vec<(u32, Vec<u8>)> =
        SIZES.iter().map(|&px| (px, render(if px <= SMALL_MAX { &small } else { &big }, px))).collect();

    // ICONDIR + one ICONDIRENTRY per frame, PNG data after (Vista+ reads PNG frames at any size).
    let mut ico = Vec::new();
    ico.extend_from_slice(&[0, 0, 1, 0]);
    ico.extend_from_slice(&(frames.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * frames.len() as u32;
    for (px, png) in &frames {
        let d = if *px >= 256 { 0 } else { *px as u8 };
        ico.extend_from_slice(&[d, d, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes()); // planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bpp
        ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in &frames {
        ico.extend_from_slice(png);
    }
    std::fs::write(assets.join("glare.ico"), &ico).expect("write assets/glare.ico");
    println!("assets/glare.ico: {} frames, {} bytes", frames.len(), ico.len());

    if let Some(dir) = png_dir {
        std::fs::create_dir_all(&dir).unwrap();
        for (px, png) in &frames {
            std::fs::write(dir.join(format!("{px}.png")), png).unwrap();
        }
    }
}
