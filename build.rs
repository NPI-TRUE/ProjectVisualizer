//! Builds the frontend (frontend/dist) so that it can be embedded in the binary.
//!
//! Set `PVIZ_SKIP_FRONTEND=1` to skip the npm build (e.g. while iterating on Rust
//! code with the Vite dev server running).

use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=PVIZ_SKIP_FRONTEND");
    for p in [
        "frontend/src",
        "frontend/index.html",
        "frontend/package.json",
        "frontend/vite.config.ts",
    ] {
        println!("cargo:rerun-if-changed={p}");
    }

    let frontend = Path::new("frontend");
    let dist = frontend.join("dist");
    let skip = std::env::var_os("PVIZ_SKIP_FRONTEND").is_some();

    if !skip {
        let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
        let run = |args: &[&str]| {
            Command::new(npm)
                .args(args)
                .current_dir(frontend)
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        };
        let ok = (frontend.join("node_modules").is_dir() || run(&["ci"])) && run(&["run", "build"]);
        if !ok {
            println!(
                "cargo:warning=build del frontend fallita o npm non disponibile: la UI potrebbe mancare"
            );
        }
    }

    // rust-embed needs the folder to exist at compile time.
    if !dist.is_dir() {
        std::fs::create_dir_all(&dist).expect("create frontend/dist");
    }
}
