//! FFmpeg on demand. RustGuitar ships no audio codecs; the first time the
//! user imports an MP3/FLAC/AAC/OGG file or exports one, the app needs FFmpeg.
//! This module finds an FFmpeg that is already there, and:
//!
//! - on Windows downloads the LGPL "shared" build from the FFmpeg-Builds
//!   project on GitHub (the Windows builds ffmpeg.org links to), checks it
//!   against the release's `checksums.sha256`, and keeps only `ffmpeg.exe`
//!   and its DLLs. Everything runs on a background thread and reports
//!   through a [`Job`].
//! - elsewhere uses the system's FFmpeg, and [`system_install_command`] says
//!   how to install it with the system's package manager.

use crate::system::Distro;
use std::sync::OnceLock;

use crate::{Waker, http, release, sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

/// The project that publishes the builds (GitHub redirects the old BtbN name here).
pub const REPO: &str = "FFmpeg-Builds/FFmpeg-Builds";
/// Shown to the user before downloading.
pub const SOURCE_URL: &str = "https://github.com/FFmpeg-Builds/FFmpeg-Builds";
/// Rough download size for the prompt (the LGPL shared build).
pub const APPROX_MB: u32 = 80;

/// Whether FFmpeg is downloaded by the app ([`download`]). Only on Windows: elsewhere it comes
/// from the system's package manager ([`system_install_command`]).
pub const CAN_DOWNLOAD: bool = cfg!(windows);

/// The command that installs FFmpeg with this system's package manager
/// (`sudo apt install ffmpeg`, …). `None` on Windows and on systems it doesn't know.
pub fn system_install_command() -> Option<&'static str> {
    static COMMAND: OnceLock<Option<String>> = OnceLock::new();
    COMMAND.get_or_init(|| Distro::detect().map(install_command)).as_deref()
}

/// FFmpeg's package in `distro`'s repositories.
pub fn install_command(distro: Distro) -> String {
    distro.install(match distro {
        // Fedora's own build (RPM Fusion's "ffmpeg" has more encoders)
        Distro::Fedora => "ffmpeg-free",
        Distro::Gentoo => "media-video/ffmpeg",
        _ => "ffmpeg",
    })
}

/// Where a downloaded FFmpeg lives under the app's data folder.
pub fn install_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("ffmpeg")
}

/// An FFmpeg the app can use: the downloaded one, a file the user chose,
/// or one on PATH, in that order. `None` when there is none.
pub fn find(data_dir: &Path, user_choice: Option<&Path>) -> Option<PathBuf> {
    let downloaded = install_dir(data_dir).join("bin").join(exe_name());
    let candidates = std::iter::once(downloaded).chain(user_choice.map(Path::to_path_buf)).chain(on_path());
    candidates.into_iter().find(|p| p.is_file())
}

fn exe_name() -> &'static str {
    if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" }
}

fn on_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(exe_name())).find(|p| p.is_file())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Connecting,
    Downloading,
    Verifying,
    Unpacking,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Connecting => "Looking up the latest FFmpeg…",
            Phase::Downloading => "Downloading FFmpeg…",
            Phase::Verifying => "Checking the checksum…",
            Phase::Unpacking => "Unpacking…",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub phase: Phase,
    pub done: u64,
    pub total: u64,
}

impl Progress {
    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.done as f64 / self.total as f64).clamp(0.0, 1.0) as f32)
    }
}

struct Shared {
    phase: Mutex<Phase>,
    done: AtomicU64,
    total: AtomicU64,
    cancel: AtomicBool,
}

/// A download in progress. Dropping it cancels it.
pub struct Job {
    shared: Arc<Shared>,
    rx: mpsc::Receiver<Result<PathBuf, String>>,
}

impl Job {
    pub fn progress(&self) -> Progress {
        Progress {
            phase: self.shared.phase.lock().map(|p| *p).unwrap_or(Phase::Downloading),
            done: self.shared.done.load(Ordering::Relaxed),
            total: self.shared.total.load(Ordering::Relaxed),
        }
    }

    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }

    /// The installed `ffmpeg.exe`, once.
    pub fn poll(&self) -> Option<Result<PathBuf, String>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("the download stopped unexpectedly".into())),
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Download and install FFmpeg into [`install_dir`]`(data_dir)`.
pub fn download(data_dir: &Path, user_agent: &str, waker: Waker) -> Job {
    let shared = Arc::new(Shared {
        phase: Mutex::new(Phase::Connecting),
        done: AtomicU64::new(0),
        total: AtomicU64::new(0),
        cancel: AtomicBool::new(false),
    });
    let (tx, rx) = mpsc::channel();
    let (s, dir, ua) = (Arc::clone(&shared), install_dir(data_dir), user_agent.to_string());
    let spawned = std::thread::Builder::new().name("ffmpeg download".into()).spawn(move || {
        let r = install(&dir, &ua, &s);
        if r.is_err() {
            let _ = std::fs::remove_dir_all(dir.join("download"));
        }
        let _ = tx.send(r);
        waker();
    });
    if let Err(e) = spawned {
        log::warn!("ffmpeg download thread: {e}");
    }
    Job { shared, rx }
}

/// The asset to download from a release's file names: the newest stable
/// (`ffmpeg-nX.Y-…`) 64-bit Windows LGPL shared build.
pub fn pick_asset(names: &[&str]) -> Option<usize> {
    let version = |n: &str| -> Option<(u32, u32)> {
        let rest = n.strip_prefix("ffmpeg-n")?;
        let (ver, tail) = rest.split_once('-')?;
        if !tail.contains("win64-lgpl-shared") || !n.ends_with(".zip") {
            return None;
        }
        let (a, b) = ver.split_once('.').unwrap_or((ver, "0"));
        Some((a.parse().ok()?, b.parse().ok()?))
    };
    names.iter().enumerate().filter_map(|(i, n)| version(n).map(|v| (v, i))).max().map(|(_, i)| i)
}

fn install(dir: &Path, user_agent: &str, s: &Shared) -> Result<PathBuf, String> {
    let set_phase = |p| {
        if let Ok(mut ph) = s.phase.lock() {
            *ph = p;
        }
    };
    let cancelled = || s.cancel.load(Ordering::Relaxed);
    // the release and its files
    let api = format!("https://api.github.com/repos/{REPO}/releases/tags/latest");
    let req = http::Request { url: &api, user_agent, headers: &[("Accept", "application/vnd.github+json")], timeout_ms: 20_000 };
    let resp = http::get(&req, 4 << 20)?;
    if !resp.is_success() {
        return Err(format!("GitHub answered {}", resp.status));
    }
    let json: serde_json::Value = serde_json::from_slice(&resp.body).map_err(|e| format!("unreadable release list: {e}"))?;
    let assets: Vec<(String, String)> = json["assets"]
        .as_array()
        .map(|a| {
            a.iter().filter_map(|x| Some((x["name"].as_str()?.to_string(), x["browser_download_url"].as_str()?.to_string()))).collect()
        })
        .unwrap_or_default();
    let names: Vec<&str> = assets.iter().map(|a| a.0.as_str()).collect();
    let i = pick_asset(&names).ok_or("no Windows LGPL build in the latest FFmpeg release")?;
    let (name, url) = &assets[i];
    let sums_url = &assets.iter().find(|a| a.0 == "checksums.sha256").ok_or("the release has no checksums.sha256")?.1;
    let sums = http::get(&http::Request { url: sums_url, user_agent, headers: &[], timeout_ms: 20_000 }, 1 << 20)?;
    let expected = release::parse_sha256_text(&String::from_utf8_lossy(&sums.body), name)
        .filter(|_| String::from_utf8_lossy(&sums.body).to_ascii_lowercase().contains(&name.to_ascii_lowercase()))
        .ok_or("the checksum file does not list the download")?;
    if cancelled() {
        return Err("Cancelled".into());
    }

    // download, hashing as it arrives
    set_phase(Phase::Downloading);
    let tmp = dir.join("download");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let zip_path = tmp.join(name);
    let mut file = std::fs::File::create(&zip_path).map_err(|e| e.to_string())?;
    let mut hasher = sha256::Sha256::new();
    let status = http::stream(
        &http::Request { url, user_agent, headers: &[], timeout_ms: 60_000 },
        &mut |status, len| {
            s.total.store(len, Ordering::Relaxed);
            if (200..300).contains(&status) { Ok(()) } else { Err(format!("the download answered {status}")) }
        },
        &mut |chunk| {
            if cancelled() {
                return Err("Cancelled".into());
            }
            hasher.update(chunk);
            s.done.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            file.write_all(chunk).map_err(|e| e.to_string())
        },
    )?;
    drop(file);
    if !(200..300).contains(&status) {
        return Err(format!("the download answered {status}"));
    }
    set_phase(Phase::Verifying);
    let got = sha256::hex(&hasher.finish());
    if got != expected {
        return Err("the download does not match its published checksum, so it was not used".into());
    }

    // keep only bin/ffmpeg.exe and the DLLs next to it
    set_phase(Phase::Unpacking);
    let bin = dir.join("bin");
    let _ = std::fs::remove_dir_all(&bin);
    std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    for k in 0..archive.len() {
        let mut entry = archive.by_index(k).map_err(|e| e.to_string())?;
        let Some(path) = entry.enclosed_name() else { continue };
        let in_bin = path.parent().and_then(|p| p.file_name()).is_some_and(|d| d == "bin");
        let file_name = path.file_name().and_then(|f| f.to_str()).unwrap_or("").to_ascii_lowercase();
        if !in_bin || !(file_name == "ffmpeg.exe" || file_name.ends_with(".dll")) {
            continue;
        }
        let mut out = std::fs::File::create(bin.join(&file_name)).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = entry.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    let exe = bin.join(exe_name());
    if !exe.is_file() {
        return Err("the download did not contain ffmpeg.exe".into());
    }
    let record = format!("{name}\nsha256 {expected}\n{SOURCE_URL}\n");
    let _ = std::fs::write(dir.join("SOURCE.txt"), record);
    Ok(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_newest_stable_lgpl_shared_build() {
        let names = [
            "checksums.sha256",
            "ffmpeg-master-latest-win64-lgpl-shared.zip",
            "ffmpeg-n8.1-latest-win64-lgpl-shared-8.1.zip",
            "ffmpeg-n9.1-latest-win64-gpl-shared-9.1.zip",
            "ffmpeg-n9.1-latest-win64-lgpl-9.1.zip",
            "ffmpeg-n9.1-latest-win64-lgpl-shared-9.1.zip",
            "ffmpeg-n10.0-latest-linux64-lgpl-shared-10.0.tar.xz",
        ];
        assert_eq!(pick_asset(&names), Some(5));
        assert_eq!(pick_asset(&["ffmpeg-master-latest-win64-gpl.zip"]), None);
    }

    #[test]
    fn install_command_follows_the_distribution() {
        assert_eq!(install_command(Distro::Debian), "sudo apt install ffmpeg");
        assert_eq!(install_command(Distro::Fedora), "sudo dnf install ffmpeg-free");
        assert_eq!(install_command(Distro::Arch), "sudo pacman -S ffmpeg");
    }

}
