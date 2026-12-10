//! Which build this is: the Cargo version plus the git position stamped by `build.rs`.
//!
//! Every build handed out gets its own version (see `scripts/package.ps1`); the build number
//! (commit count) and short hash tell builds of the same version apart, and a trailing "+"
//! marks a build made with uncommitted changes.

pub const NAME: &str = "RustGuitar";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Number of commits in the history ("?" when built outside git).
pub const BUILD: &str = env!("RUSTGUITAR_BUILD");
/// Short commit hash, with "+" for uncommitted changes ("unknown" outside git).
pub const COMMIT: &str = env!("RUSTGUITAR_COMMIT");

/// Window title, the same shape as every askit.fun app: "RustGuitar v0.1.1 — by askit.fun".
/// With an open document it goes first, so it shows in the taskbar:
/// "song.gp5 * · RustGuitar v0.1.1 — by askit.fun".
pub fn window_title(document: Option<&str>) -> String {
    let brand = format!("{NAME} v{VERSION} — by askit.fun");
    match document {
        Some(doc) => format!("{doc} · {brand}"),
        None => brand,
    }
}

/// "RustGuitar 0.1.1 (build 12 · a1b2c3d)", for About and bug reports.
pub fn label() -> String {
    format!("{NAME} {VERSION} (build {BUILD} · {COMMIT})")
}

/// The window/taskbar icon as raw 128×128 RGBA (drawn by `tools/make-icon`), so startup needs
/// no image decoder. Explorer's icon is linked into the exe by `build.rs`.
#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn window_icon() -> egui::IconData {
    egui::IconData { rgba: include_bytes!("../../../assets/icon/icon-128.rgba").to_vec(), width: 128, height: 128 }
}

#[cfg(test)]
mod tests {
    #[test]
    fn title_carries_the_askit_fun_credit() {
        let v = super::VERSION;
        assert_eq!(super::window_title(None), format!("RustGuitar v{v} — by askit.fun"));
        assert_eq!(super::window_title(Some("song.gp5 *")), format!("song.gp5 * · RustGuitar v{v} — by askit.fun"));
    }
}
