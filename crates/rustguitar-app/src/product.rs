//! Who RustGuitar is online: the GitHub repository its releases come from, its askit.fun support
//! page, how release files are named, and the credits. Change the repository or the support
//! addresses here; the services themselves live in the `rg-services` crate.

use crate::build_info;
use rg_services::release::AssetKind;
use rg_services::support::SupportConfig;
use rg_services::updater::UpdaterConfig;
use rg_services::version::Version;
use std::path::PathBuf;

/// The desktop's name for the app on Linux: the Wayland app_id / X11 WM_CLASS, the
/// `.desktop` file name and the icon name (`assets/linux/`, `scripts/build-linux.sh`).
#[cfg_attr(any(windows, target_os = "android"), allow(dead_code))]
pub const APP_ID: &str = "fun.askit.RustGuitar";

/// GitHub `owner/repo` that publishes RustGuitar releases.
pub const GITHUB_REPO: &str = "askitcommv-bit/rustguitar";
/// Overrides [`GITHUB_REPO`] (e.g. to test the updater against a fork).
pub const REPO_ENV_VAR: &str = "RUSTGUITAR_UPDATE_REPO";
/// Release files are `RustGuitar-v<version>.exe` (Windows) or `RustGuitar-v<version>-macOS.zip` (macOS).
pub const EXE_PREFIX: &str = "RustGuitar-v";
/// Windows builds and packaged macOS `.app` bundles download and install updates themselves.
/// Source builds (Linux, or `cargo run` on macOS) only say that a new version is out.
pub fn can_self_update() -> bool {
    if cfg!(windows) {
        true
    } else if cfg!(target_os = "macos") {
        std::env::current_exe().ok().and_then(|p| rg_services::install::macos_app_bundle(&p)).is_some()
    } else {
        false
    }
}
/// How a source build on Linux (or another Unix system) updates, shown by the updater.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub const REBUILD_COMMAND: &str = "git pull && ./scripts/build-linux.sh --install";

/// The askit.fun support page (opened in the browser; the app never takes payment).
pub const SUPPORT_URL: &str = "https://askit.fun/rustguitar/support/";
/// The public supporters' shout-outs API (GET, JSON).
pub const SHOUTOUTS_API_URL: &str = "https://askit.fun/api/rustguitar-shoutouts.php";
/// Optional key for the shout-outs API, set at build time only if askit.fun ever requires one.
const SHOUTOUTS_API_KEY: Option<&str> = option_env!("RUSTGUITAR_SHOUTOUTS_API_KEY");

/// Upstream projects credited in the support window: (name, url, what it gives RustGuitar).
pub const CREDITS: &[(&str, &str, &str)] = &[
    ("TuxGuitar", "https://github.com/helge17/tuxguitar", "the editor RustGuitar rewrites in Rust, and its file formats"),
    ("egui / eframe", "https://github.com/emilk/egui", "the user interface"),
    ("RustySynth", "https://github.com/sinshu/rustysynth", "the SoundFont synthesizer"),
    ("cpal & midir", "https://github.com/RustAudio", "audio output and MIDI ports"),
];
pub const CREDITS_FOOTER: &str = "RustGuitar is free software under the LGPL-2.1-or-later, like TuxGuitar. Made by askit.fun.";
pub const LICENSE_SHORT: &str = "LGPL";

/// Per-user data folder, the same one eframe keeps the settings in
/// (`%APPDATA%\RustGuitar\data`, `~/.local/share/rustguitar`, or
/// `Android/data/fun.askit.rustguitar/files` on Android).
pub fn data_dir() -> PathBuf {
    #[cfg(target_os = "android")]
    if let Some(dir) = crate::android::dirs::data_dir() {
        return dir.to_path_buf();
    }
    eframe::storage_dir(build_info::NAME).unwrap_or_else(|| std::env::temp_dir().join(build_info::NAME))
}

/// How RustGuitar introduces itself to web servers.
pub fn user_agent() -> String {
    format!("{}/{} (+https://github.com/{GITHUB_REPO})", build_info::NAME, build_info::VERSION)
}

pub fn updater_config() -> UpdaterConfig {
    let self_update = can_self_update();
    UpdaterConfig {
        product_name: build_info::NAME.into(),
        current_version: Version::parse(build_info::VERSION).unwrap_or_default(),
        default_repo: GITHUB_REPO.into(),
        repo_env_var: REPO_ENV_VAR.into(),
        exe_prefix: EXE_PREFIX.into(),
        asset_kind: if self_update { AssetKind::current() } else { AssetKind::None },
        self_update,
        user_agent: user_agent(),
        cache_path: Some(data_dir().join("update_check.json")),
    }
}

pub fn support_config() -> SupportConfig {
    let dir = data_dir();
    SupportConfig {
        page_url: SUPPORT_URL.into(),
        api_url: SHOUTOUTS_API_URL.into(),
        api_key: SHOUTOUTS_API_KEY.map(str::to_string),
        user_agent: user_agent(),
        state_path: dir.join("support_state.json"),
        cache_path: dir.join("supporters.json"),
    }
}
