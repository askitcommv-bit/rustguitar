//! The GitHub Releases updater: check, download, verify, stage, and swap in on exit.
//!
//! - **Check** asks `api.github.com/repos/<repo>/releases/latest` on a background thread. The
//!   answer is cached (`update_check.json`), so the quiet check after startup goes online at most
//!   once every [`BACKGROUND_CHECK_EVERY_MS`] and stays silent when offline.
//! - **Download** streams the release `.exe` to a staging file, then checks its size, PE header
//!   and, when the release has one, its `.sha256`. Nothing is replaced unless all of that passes.
//! - **Install** happens when the app exits ([`Updater::apply_on_exit`]): a hidden script waits
//!   for the process to end, moves the new exe into place and restarts it if asked.
//!
//! Builds that can't replace themselves (Linux and other systems, built from source:
//! [`UpdaterConfig::self_update`] is false) only check: they show the new version and its notes
//! and leave downloading the source and rebuilding to the user.

use crate::install::{self, Staged};
use crate::release::{self, AssetKind, ReleaseInfo};
use crate::store;
use crate::version::Version;
use crate::{Waker, http};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The quiet check after startup reuses a cached answer younger than this (12 hours).
pub const BACKGROUND_CHECK_EVERY_MS: u64 = 12 * 3_600 * 1000;

/// Who the updater works for.
#[derive(Clone, Debug)]
pub struct UpdaterConfig {
    /// `"RustGuitar"`: used in file names and messages.
    pub product_name: String,
    /// The running version (`CARGO_PKG_VERSION`).
    pub current_version: Version,
    /// GitHub `owner/repo` that publishes the releases.
    pub default_repo: String,
    /// Environment variable that overrides `default_repo` (for testing against a fork).
    pub repo_env_var: String,
    /// How release executables are named: `"RustGuitar-v"` for `RustGuitar-v0.1.2.exe`
    /// or `RustGuitar-v0.1.2-macOS.zip`.
    pub exe_prefix: String,
    /// Which downloadable release asset this build expects.
    pub asset_kind: AssetKind,
    /// Whether this build downloads and installs updates itself (Windows `.exe` or macOS `.app`).
    /// When false the updater only checks: releases need no download asset and nothing is downloaded.
    pub self_update: bool,
    pub user_agent: String,
    /// Where the last check's answer is cached; `None` disables the cache.
    pub cache_path: Option<PathBuf>,
}

impl UpdaterConfig {
    /// The repository releases come from: the environment override, else the default.
    pub fn repo(&self) -> String {
        std::env::var(&self.repo_env_var)
            .ok()
            .map(|s| s.trim().trim_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.default_repo.clone())
    }

    pub fn releases_page_url(&self) -> String {
        format!("https://github.com/{}/releases", self.repo())
    }
}

/// What a download is doing right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Downloading,
    Verifying,
    VerifyingChecksum,
    Preparing,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Downloading => "Downloading the update…",
            Phase::Verifying => "Checking the program file…",
            Phase::VerifyingChecksum => "Checking the SHA-256 checksum…",
            Phase::Preparing => "Getting ready to restart…",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateStatus {
    /// Nothing checked yet in this session.
    Idle,
    Checking,
    UpToDate {
        /// When GitHub was last asked (ms since the epoch; may come from the cache).
        checked_at_ms: u64,
        note: Option<String>,
    },
    Available(ReleaseInfo),
    Downloading {
        info: ReleaseInfo,
        downloaded: u64,
        total: u64,
        phase: Phase,
    },
    /// Verified and staged; it is installed when the app exits.
    ReadyToRestart {
        tag: String,
    },
    Error(String),
}

/// How a check was started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckMode {
    /// The user asked: always go online and report failures.
    Manual,
    /// The quiet check after startup: reuse a fresh cached answer, never report failures.
    Background,
}

/// The last answer from GitHub, kept between runs.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct CheckCache {
    checked_at_ms: u64,
    /// Version that did the check; a different running version ignores the cache.
    current_version: Version,
    repo: String,
    latest: Option<ReleaseInfo>,
}

/// Owns the update state; clone-free and cheap to poll every frame.
pub struct Updater {
    config: UpdaterConfig,
    status: Arc<Mutex<UpdateStatus>>,
    staged: Arc<Mutex<Option<Staged>>>,
    busy: Arc<AtomicBool>,
    /// Set once a download is staged: the app should close (and restart).
    want_restart: Arc<AtomicBool>,
    /// The user asked for a restart, so the new version is started after the swap.
    relaunch: bool,
    waker: Waker,
}

impl Updater {
    pub fn new(config: UpdaterConfig, waker: Waker) -> Self {
        Updater {
            config,
            status: Arc::new(Mutex::new(UpdateStatus::Idle)),
            staged: Arc::new(Mutex::new(None)),
            busy: Arc::new(AtomicBool::new(false)),
            want_restart: Arc::new(AtomicBool::new(false)),
            relaunch: false,
            waker,
        }
    }

    pub fn config(&self) -> &UpdaterConfig {
        &self.config
    }

    pub fn status(&self) -> UpdateStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or(UpdateStatus::Idle)
    }

    /// True while a check or download runs.
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    /// True once (per staged download) when the app should close to install the update.
    pub fn take_restart_request(&self) -> bool {
        self.want_restart.swap(false, Ordering::SeqCst)
    }

    /// Asks for the app to close and the new version to start (after a cancelled close).
    pub fn request_restart(&mut self) {
        if self.staged.lock().is_ok_and(|s| s.is_some()) {
            self.relaunch = true;
            self.want_restart.store(true, Ordering::SeqCst);
        }
    }

    /// Checks GitHub for a newer release on a background thread (no-op while busy).
    pub fn check(&self, mode: CheckMode) {
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        if mode == CheckMode::Manual {
            self.set(UpdateStatus::Checking);
        }
        let ctx = self.thread_context();
        std::thread::Builder::new()
            .name("update-check".into())
            .spawn(move || {
                let next = run_check(&ctx.config, mode);
                if let Some(next) = next {
                    ctx.set(next);
                }
                ctx.done();
            })
            .map_err(|e| log::warn!("update check thread: {e}"))
            .ok();
    }

    /// Downloads and verifies the available release, then asks the app to restart.
    pub fn download_and_stage(&mut self) {
        if !self.config.self_update {
            return;
        }
        let UpdateStatus::Available(info) = self.status() else { return };
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        self.relaunch = true;
        self.set(UpdateStatus::Downloading { info: info.clone(), downloaded: 0, total: info.asset_size, phase: Phase::Downloading });
        let ctx = self.thread_context();
        let staged = Arc::clone(&self.staged);
        let want_restart = Arc::clone(&self.want_restart);
        std::thread::Builder::new()
            .name("update-download".into())
            .spawn(move || {
                match download_and_verify(&ctx, &info) {
                    Ok(s) => {
                        if let Ok(mut slot) = staged.lock() {
                            *slot = Some(s);
                        }
                        ctx.set(UpdateStatus::ReadyToRestart { tag: info.tag.clone() });
                        want_restart.store(true, Ordering::SeqCst);
                    }
                    Err(e) => ctx.set(UpdateStatus::Error(e)),
                }
                ctx.done();
            })
            .map_err(|e| log::warn!("update download thread: {e}"))
            .ok();
    }

    /// Installs a staged update; call from the app's exit path. Restarts the app when the
    /// user chose "Download & restart" or "Restart now".
    pub fn apply_on_exit(&self) {
        let Some(staged) = self.staged.lock().ok().and_then(|mut s| s.take()) else { return };
        let ext = if cfg!(windows) { "cmd" } else { "sh" };
        let script = format!("{}-apply-update.{ext}", self.config.product_name.to_ascii_lowercase());
        if let Err(e) = install::spawn_apply(&staged, &script, self.relaunch) {
            log::error!("installing the update: {e}");
        }
    }

    fn set(&self, status: UpdateStatus) {
        if let Ok(mut s) = self.status.lock() {
            *s = status;
        }
        (self.waker)();
    }

    fn thread_context(&self) -> ThreadContext {
        ThreadContext {
            config: self.config.clone(),
            status: Arc::clone(&self.status),
            busy: Arc::clone(&self.busy),
            waker: Arc::clone(&self.waker),
        }
    }
}

/// What a worker thread needs to report back.
struct ThreadContext {
    config: UpdaterConfig,
    status: Arc<Mutex<UpdateStatus>>,
    busy: Arc<AtomicBool>,
    waker: Waker,
}

impl ThreadContext {
    fn set(&self, status: UpdateStatus) {
        if let Ok(mut s) = self.status.lock() {
            *s = status;
        }
        (self.waker)();
    }

    fn done(&self) {
        self.busy.store(false, Ordering::SeqCst);
        (self.waker)();
    }
}

/// The status a check ends in; `None` leaves it unchanged (quiet failures).
fn run_check(config: &UpdaterConfig, mode: CheckMode) -> Option<UpdateStatus> {
    let repo = config.repo();
    let now = store::now_ms();
    if mode == CheckMode::Background {
        remove_stale_staging(config);
        if let Some(cache) = config.cache_path.as_deref().and_then(store::read_json::<CheckCache>)
            && cache.current_version == config.current_version
            && cache.repo == repo
            && now.saturating_sub(cache.checked_at_ms) < BACKGROUND_CHECK_EVERY_MS
            && !(config.self_update && matches!(&cache.latest, Some(r) if r.asset_url.is_empty()))
        {
            return Some(status_for(config, cache.latest, cache.checked_at_ms));
        }
    }
    match fetch_latest(&repo, config) {
        Ok(latest) => {
            if let Some(path) = &config.cache_path {
                let cache = CheckCache { checked_at_ms: now, current_version: config.current_version, repo, latest: latest.clone() };
                if let Err(e) = store::write_json_atomic(path, &cache) {
                    log::warn!("saving the update check: {e}");
                }
            }
            Some(status_for(config, latest, now))
        }
        Err(e) if mode == CheckMode::Manual => Some(UpdateStatus::Error(e)),
        Err(e) => {
            log::info!("background update check: {e}");
            None
        }
    }
}

fn status_for(config: &UpdaterConfig, latest: Option<ReleaseInfo>, checked_at_ms: u64) -> UpdateStatus {
    match latest {
        Some(info) if info.version > config.current_version => UpdateStatus::Available(info),
        Some(_) => UpdateStatus::UpToDate { checked_at_ms, note: None },
        None => UpdateStatus::UpToDate { checked_at_ms, note: Some("No releases have been published on GitHub yet.".into()) },
    }
}

/// The latest release, or `None` when the repository has none yet.
fn fetch_latest(repo: &str, config: &UpdaterConfig) -> Result<Option<ReleaseInfo>, String> {
    if !is_repo_slug(repo) {
        return Err(format!("“{repo}” isn't a GitHub repository (owner/name)."));
    }
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let req = http::Request {
        url: &url,
        user_agent: &config.user_agent,
        headers: &[("Accept", "application/vnd.github+json"), ("X-GitHub-Api-Version", "2022-11-28")],
        timeout_ms: 15_000,
    };
    let resp = http::get(&req, 4 * 1024 * 1024).map_err(|e| format!("Couldn't reach GitHub: {e}."))?;
    match resp.status {
        404 => Ok(None),
        403 | 429 if String::from_utf8_lossy(&resp.body).to_ascii_lowercase().contains("rate limit") => {
            Err("GitHub's limit on update checks was reached; please try again in an hour.".into())
        }
        s if !resp.is_success() => Err(format!("GitHub answered with HTTP {s}.")),
        _ => {
            let kind = if config.self_update { config.asset_kind } else { AssetKind::None };
            release::parse_release(&resp.body, repo, kind, &config.exe_prefix).map(Some)
        }
    }
}

/// `owner/name` made of the characters GitHub allows.
pub fn is_repo_slug(s: &str) -> bool {
    let ok = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    matches!(s.split_once('/'), Some((owner, name)) if ok(owner) && ok(name) && name != "." && name != "..")
}

#[cfg_attr(not(windows), allow(dead_code))]
fn staging_name(config: &UpdaterConfig) -> String {
    format!("{}-update-staging.exe", config.product_name)
}

fn macos_staging_dir_name(config: &UpdaterConfig) -> String {
    format!(".{}-update-staging", config.product_name)
}

/// Removes staging files/directories left by an update that never got installed (the app crashed).
fn remove_stale_staging(config: &UpdaterConfig) {
    let exe_name = staging_name(config);
    let mac_dir = macos_staging_dir_name(config);
    let mut files = vec![std::env::temp_dir().join(&exe_name)];
    let mut dirs = vec![std::env::temp_dir().join(&mac_dir)];
    if let Ok(current) = std::env::current_exe() {
        if let Some(dir) = current.parent() {
            files.push(dir.join(&exe_name));
            dirs.push(dir.join(&mac_dir));
        }
        if let Some(parent) = install::macos_app_bundle(&current).and_then(|b| b.parent().map(Path::to_path_buf)) {
            dirs.push(parent.join(&mac_dir));
        }
    }
    for path in files {
        let _ = std::fs::remove_file(path);
    }
    for dir in dirs {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(windows)]
fn download_and_verify(ctx: &ThreadContext, info: &ReleaseInfo) -> Result<Staged, String> {
    let current = std::env::current_exe().map_err(|e| format!("Couldn't find RustGuitar's own program file: {e}"))?;
    let dir = current.parent().ok_or("Couldn't find RustGuitar's folder.")?;
    let name = staging_name(&ctx.config);
    // Stage beside the exe when that folder is writable (the final move is then a rename),
    // else in the temp folder and replace the exe in place.
    let (staging, file, dir_writable) = match File::create(dir.join(&name)) {
        Ok(f) => (dir.join(&name), f, true),
        Err(_) => {
            let p = std::env::temp_dir().join(&name);
            let f = File::create(&p).map_err(|e| format!("Couldn't create the download file: {e}"))?;
            (p, f, false)
        }
    };
    let result = stream_download(ctx, info, file).and_then(|downloaded| {
        ctx.set(progress(info, downloaded, downloaded, Phase::Verifying));
        install::verify_exe(&staging)?;
        verify_sha256(ctx, info, downloaded, &staging)?;
        let (target, delete_old) = install::resolve_target(&current, dir_writable, &ctx.config.exe_prefix, &info.asset_name);
        ctx.set(progress(info, info.asset_size, info.asset_size, Phase::Preparing));
        Ok(Staged { staging: staging.clone(), target, old: delete_old.then(|| current.clone()), cleanup_dir: None })
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&staging);
    }
    result
}

#[cfg(target_os = "macos")]
fn download_and_verify(ctx: &ThreadContext, info: &ReleaseInfo) -> Result<Staged, String> {
    let current = std::env::current_exe().map_err(|e| format!("Couldn't find RustGuitar's own program file: {e}"))?;
    let bundle = install::validate_macos_bundle_location(&current)?;
    let parent = bundle.parent().ok_or("Couldn't find the folder containing RustGuitar.app.")?;
    let stage_dir = parent.join(macos_staging_dir_name(&ctx.config));
    let _ = std::fs::remove_dir_all(&stage_dir);
    std::fs::create_dir(&stage_dir).map_err(|_| {
        format!(
            "Can't write to {} to install the update. Move RustGuitar.app to a writable Applications folder or download the update from GitHub.",
            parent.display()
        )
    })?;
    let zip_path = stage_dir.join("update.zip");
    let result = (|| {
        let file = File::create(&zip_path).map_err(|e| format!("Couldn't create the download file: {e}"))?;
        let downloaded = stream_download(ctx, info, file)?;
        // Verify checksum before unpacking the archive.
        verify_sha256(ctx, info, downloaded, &zip_path)?;
        ctx.set(progress(info, downloaded, downloaded, Phase::Verifying));
        let app_bundle = install::unpack_and_verify_macos_app(&zip_path, &stage_dir, "rustguitar")?;
        let _ = std::fs::remove_file(&zip_path);
        ctx.set(progress(info, info.asset_size, info.asset_size, Phase::Preparing));
        Ok(Staged { staging: app_bundle, target: bundle, old: None, cleanup_dir: Some(stage_dir.clone()) })
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&stage_dir);
    }
    result
}

#[cfg(not(any(windows, target_os = "macos")))]
fn download_and_verify(_ctx: &ThreadContext, _info: &ReleaseInfo) -> Result<Staged, String> {
    Err("Self-updating is only supported on Windows and macOS.".into())
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn progress(info: &ReleaseInfo, downloaded: u64, total: u64, phase: Phase) -> UpdateStatus {
    UpdateStatus::Downloading { info: info.clone(), downloaded, total, phase }
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn stream_download(ctx: &ThreadContext, info: &ReleaseInfo, file: File) -> Result<u64, String> {
    let mut out = BufWriter::new(file);
    let total = std::cell::Cell::new(info.asset_size);
    let mut downloaded = 0u64;
    let mut last_report = Instant::now() - Duration::from_secs(1);
    let req = http::Request { url: &info.asset_url, user_agent: &ctx.config.user_agent, headers: &[], timeout_ms: 60_000 };
    http::stream(
        &req,
        &mut |status, len| {
            if !(200..300).contains(&status) {
                return Err(format!("The download failed (HTTP {status})."));
            }
            if len > 0 {
                total.set(len);
            }
            Ok(())
        },
        &mut |chunk| {
            out.write_all(chunk).map_err(|e| format!("Couldn't save the download: {e}"))?;
            downloaded += chunk.len() as u64;
            // a progress update at most every 40 ms keeps the UI smooth without flooding it
            if last_report.elapsed() >= Duration::from_millis(40) {
                last_report = Instant::now();
                ctx.set(progress(info, downloaded, total.get().max(downloaded), Phase::Downloading));
            }
            Ok(())
        },
    )
    .map_err(|e| if e.starts_with("The download") { e } else { format!("The download stopped: {e}.") })?;
    out.flush().map_err(|e| format!("Couldn't save the download: {e}"))?;
    drop(out);

    if info.asset_size > 0 && downloaded != info.asset_size {
        return Err(format!("The download is incomplete ({downloaded} of {} bytes); nothing was changed.", info.asset_size));
    }
    Ok(downloaded)
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn verify_sha256(ctx: &ThreadContext, info: &ReleaseInfo, downloaded: u64, path: &Path) -> Result<(), String> {
    if let Some(sha_url) = &info.sha256_url {
        ctx.set(progress(info, downloaded, downloaded, Phase::VerifyingChecksum));
        let req = http::Request { url: sha_url, user_agent: &ctx.config.user_agent, headers: &[], timeout_ms: 15_000 };
        let resp = http::get(&req, 64 * 1024).map_err(|e| format!("Couldn't download the checksum: {e}."))?;
        if !resp.is_success() {
            return Err(format!("Couldn't download the checksum (HTTP {}).", resp.status));
        }
        let expected = release::parse_sha256_text(&String::from_utf8_lossy(&resp.body), &info.asset_name)
            .ok_or("The release's checksum file has no SHA-256 for this download.")?;
        let actual = crate::sha256::file_hex(path).map_err(|e| format!("Couldn't read the download: {e}"))?;
        if actual != expected {
            return Err(format!(
                "The download doesn't match the release's SHA-256 (expected {}…, got {}…); nothing was changed.",
                &expected[..12],
                &actual[..12]
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(cache: Option<PathBuf>) -> UpdaterConfig {
        UpdaterConfig {
            product_name: "RustGuitarTest".into(),
            current_version: Version::new(0, 1, 1),
            default_repo: "owner/rustguitar".into(),
            repo_env_var: "RG_SERVICES_TEST_UNSET_REPO_VAR".into(),
            exe_prefix: "RustGuitar-v".into(),
            asset_kind: AssetKind::WindowsExe,
            self_update: true,
            user_agent: "RustGuitar/test".into(),
            cache_path: cache,
        }
    }

    fn release(v: Version) -> ReleaseInfo {
        ReleaseInfo {
            tag: v.tag(),
            version: v,
            notes: String::new(),
            html_url: String::new(),
            asset_name: format!("RustGuitar-v{v}.exe"),
            asset_url: format!("https://example.com/RustGuitar-v{v}.exe"),
            asset_size: 0,
            sha256_url: None,
        }
    }

    #[test]
    fn only_newer_releases_are_offered() {
        let c = config(None);
        assert!(matches!(status_for(&c, Some(release(Version::new(0, 1, 2))), 5), UpdateStatus::Available(_)));
        assert_eq!(status_for(&c, Some(release(Version::new(0, 1, 1))), 5), UpdateStatus::UpToDate { checked_at_ms: 5, note: None });
        assert!(matches!(status_for(&c, Some(release(Version::new(0, 1, 0))), 5), UpdateStatus::UpToDate { .. }));
        assert!(matches!(status_for(&c, None, 5), UpdateStatus::UpToDate { note: Some(_), .. }));
    }

    #[test]
    fn repo_slugs() {
        assert!(is_repo_slug("askitcommv-bit/rust_guitar.pro"));
        for bad in ["", "owner", "owner/", "/name", "a/b/c", "a b/c", "a/..", "a/b?x=1"] {
            assert!(!is_repo_slug(bad), "{bad}");
        }
    }

    #[test]
    fn repo_falls_back_to_the_default() {
        assert_eq!(config(None).repo(), "owner/rustguitar");
        assert_eq!(config(None).releases_page_url(), "https://github.com/owner/rustguitar/releases");
    }

    #[test]
    fn background_check_uses_a_fresh_cache_without_going_online() {
        let dir = std::env::temp_dir().join(format!("rg-services-updater-{}-{}", std::process::id(), store::now_ms()));
        let path = dir.join("update_check.json");
        let c = config(Some(path.clone()));
        let fresh = CheckCache {
            checked_at_ms: store::now_ms() - 1000,
            current_version: c.current_version,
            repo: c.repo(),
            latest: Some(release(Version::new(0, 2, 0))),
        };
        store::write_json_atomic(&path, &fresh).unwrap();
        assert!(matches!(run_check(&c, CheckMode::Background), Some(UpdateStatus::Available(r)) if r.version == Version::new(0, 2, 0)));

        // a cache written by another version is not trusted: the check goes online, and when
        // that fails (no network in tests on other platforms, or a fake repo) it stays quiet
        let other = CheckCache { current_version: Version::new(0, 1, 0), ..fresh };
        store::write_json_atomic(&path, &other).unwrap();
        let mut offline = config(Some(path.clone()));
        offline.default_repo = "invalid repo name with spaces".into();
        assert_eq!(run_check(&offline, CheckMode::Background), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn updater_starts_idle_and_ignores_restart_without_a_download() {
        let mut u = Updater::new(config(None), Arc::new(|| {}));
        assert_eq!(u.status(), UpdateStatus::Idle);
        u.request_restart();
        assert!(!u.take_restart_request());
        u.download_and_stage(); // nothing available: no-op
        assert_eq!(u.status(), UpdateStatus::Idle);
        assert!(!u.is_busy());
    }
}
