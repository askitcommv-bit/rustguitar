//! Stamps the build with its git position so a running RustGuitar says exactly which code it is
//! (`RUSTGUITAR_BUILD` = commit count, `RUSTGUITAR_COMMIT` = short hash, plus "+" for uncommitted
//! changes; see `src/build_info.rs`). On Windows it also links in the app icon and the version
//! information Explorer shows (`assets/icon/icon.ico`, drawn by `tools/make-icon`).

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn main() {
    // New commits, staging, and source edits anywhere in the workspace change the stamp.
    for path in ["../../.git/HEAD", "../../.git/index", "../../.git/refs/heads", "../../crates", "../../Cargo.toml"] {
        println!("cargo:rerun-if-changed={path}");
    }
    let (build, commit) = match (git(&["rev-list", "--count", "HEAD"]), git(&["rev-parse", "--short", "HEAD"])) {
        (Some(n), Some(hash)) => {
            let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
            (n, format!("{hash}{}", if dirty { "+" } else { "" }))
        }
        _ => ("?".to_string(), "unknown".to_string()),
    };
    println!("cargo:rustc-env=RUSTGUITAR_BUILD={build}");
    println!("cargo:rustc-env=RUSTGUITAR_COMMIT={commit}");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let icon = "../../assets/icon/icon.ico";
        println!("cargo:rerun-if-changed={icon}");
        let version = std::env::var("CARGO_PKG_VERSION").expect("cargo sets the version");
        let mut res = winresource::WindowsResource::new();
        res.set_icon(icon)
            .set("ProductName", "RustGuitar")
            .set("FileDescription", "RustGuitar tablature editor and player")
            .set("InternalName", "rustguitar")
            .set("OriginalFilename", &format!("RustGuitar-v{version}.exe"))
            .set("Comments", &format!("build {build} · {commit}"))
            .set("LegalCopyright", "LGPL-2.1-or-later (a Rust rewrite of TuxGuitar)");
        res.compile().expect("linking the icon and version information");
    }
}
