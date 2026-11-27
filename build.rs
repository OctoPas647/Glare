fn main() {
    println!("cargo:rerun-if-changed=assets/glare.rc");
    println!("cargo:rerun-if-changed=assets/glare.manifest");
    println!("cargo:rerun-if-changed=assets/glare.ico");
    // Icon + manifest (per-monitor DPI v2, asInvoker). Only when building on Windows, so the
    // pure-Rust search core can still be checked/tested on other machines.
    let target_windows = std::env::var("CARGO_CFG_TARGET_OS").map(|t| t == "windows").unwrap_or(false);
    let host_windows = cfg!(windows);
    if target_windows && host_windows {
        embed_resource::compile("assets/glare.rc", embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
}
