//! Getting free SoundFonts, without any GUI:
//!
//! - [`catalog`]: the curated, checksum-pinned list (GeneralUser GS, MuseScore General).
//! - [`github`]: asks an author's repository for a newer version than the pinned one.
//! - [`download`]: background download with progress and cancel; verified, then renamed into
//!   place, so a failed or cancelled download never leaves a broken file.
//! - [`artifacts`] + [`import`]: Musical Artifacts' listing; the user downloads in their browser
//!   (the site has a bot check) and the file is picked up from Downloads and verified.
//!
//! Network work runs on background threads; [`Lookup`] and [`job::Job`] are polled by the UI.

pub mod artifacts;
pub mod catalog;
pub mod checksum;
pub mod download;
pub mod github;
pub mod import;
pub mod job;

pub use catalog::{CATALOGUE, Entry, Resolved};
pub use checksum::Checksum;
pub use job::{Failure, Installed, Job, Phase, Progress, SourceRecord};

use crate::Waker;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// A one-shot background lookup (a version check, a search page).
pub struct Lookup<T> {
    rx: mpsc::Receiver<T>,
}

impl<T: Send + 'static> Lookup<T> {
    pub fn spawn(name: &str, waker: Waker, work: impl FnOnce() -> T + Send + 'static) -> Lookup<T> {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new().name(name.into()).spawn(move || {
            let _ = tx.send(work());
            waker();
        });
        if let Err(e) = spawned {
            log::warn!("{name} thread: {e}");
        }
        Lookup { rx }
    }

    /// The answer, once; `None` while it's still running (or after it was taken).
    pub fn poll(&self) -> Option<T> {
        self.rx.try_recv().ok()
    }
}

/// The newest available version of every catalogue entry with a live source, looked up in the
/// background. Entries whose lookup fails keep their pinned copy; the errors are only logged.
pub fn check_latest(user_agent: String, waker: Waker) -> Lookup<Vec<(&'static str, Resolved)>> {
    Lookup::spawn("soundfont-check", waker, move || {
        CATALOGUE
            .iter()
            .filter_map(|e| match github::resolve(e, &user_agent) {
                Ok(r) => r.map(|r| (e.id, r)),
                Err(err) => {
                    log::info!("{}: couldn't check for a newer version: {err}", e.name);
                    None
                }
            })
            .collect()
    })
}

/// `.sf2` files in `dir`, sorted by name.
pub fn installed_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<PathBuf> =
        rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("sf2"))).collect();
    v.sort();
    v
}

/// "32.3 MB"
pub fn format_size(bytes: u64) -> String {
    match bytes {
        b if b >= 1_000_000_000 => format!("{:.1} GB", b as f64 / 1e9),
        b if b >= 1_000_000 => format!("{:.1} MB", b as f64 / 1e6),
        b if b >= 1000 => format!("{} KB", b / 1000),
        b => format!("{b} bytes"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes() {
        assert_eq!(format_size(32_319_396), "32.3 MB");
        assert_eq!(format_size(215_614_036), "215.6 MB");
        assert_eq!(format_size(2_500_000_000), "2.5 GB");
        assert_eq!(format_size(5396), "5 KB");
        assert_eq!(format_size(12), "12 bytes");
    }

    #[test]
    fn lists_installed_soundfonts() {
        let dir = std::env::temp_dir().join(format!("rg-sf-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["b.sf2", "A.SF2", "c.sf3", "b.sf2.source", "x.sf2.1-0.part"] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let names: Vec<String> = installed_files(&dir).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["A.SF2", "b.sf2"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
