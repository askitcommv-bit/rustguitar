//! A background task that ends in an installed SoundFont: a download, or picking up a file the
//! user downloaded in their browser. The UI polls it each frame; it never blocks.

use super::checksum::Checksum;
use crate::Waker;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Connecting,
    Downloading,
    /// Waiting for the user's browser download to appear in the Downloads folder.
    WaitingForBrowser,
    Verifying,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Connecting => "Connecting…",
            Phase::Downloading => "Downloading…",
            Phase::WaitingForBrowser => "Waiting for your browser's download…",
            Phase::Verifying => "Checking the checksum…",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub phase: Phase,
    pub done: u64,
    /// 0 while unknown.
    pub total: u64,
}

impl Progress {
    /// 0..=1, or `None` while the total is unknown.
    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.done as f64 / self.total as f64).clamp(0.0, 1.0) as f32)
    }
}

/// A SoundFont that passed every check and is in place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub path: PathBuf,
    pub checksum: Checksum,
    pub version: String,
}

/// Why a job ended without installing anything. Nothing is left behind in any of these cases.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Cancelled,
    Network(String),
    Http(u16),
    /// The server sent something that isn't a SoundFont (an error page, a bot check).
    NotSoundFont,
    SizeMismatch {
        expected: u64,
        actual: u64,
    },
    ChecksumMismatch {
        expected: Checksum,
        actual: Checksum,
    },
    Io(String),
    TimedOut,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Cancelled => write!(f, "The download was cancelled."),
            Failure::Network(e) => write!(f, "The download stopped: {e}. Check your internet connection and try again."),
            Failure::Http(status) => write!(f, "The server refused the download (HTTP {status}). It may have moved; try again later."),
            Failure::NotSoundFont => {
                write!(f, "The server sent a web page instead of a SoundFont, so nothing was installed.")
            }
            Failure::SizeMismatch { expected, actual } => write!(
                f,
                "The file is {} instead of the expected {}, so nothing was installed. The source may have changed it.",
                super::format_size(*actual),
                super::format_size(*expected)
            ),
            Failure::ChecksumMismatch { expected, actual } => write!(
                f,
                "The file doesn't match its published {} checksum (expected {}…, got {}…), so nothing was installed. \
                 It may be damaged or not the file that was listed.",
                expected.kind(),
                expected.short(),
                actual.short()
            ),
            Failure::Io(e) => write!(f, "Couldn't save the SoundFont: {e}"),
            Failure::TimedOut => write!(f, "No matching download showed up in your Downloads folder in time."),
        }
    }
}

/// State shared between a job's thread and its handle.
pub(crate) struct Shared {
    phase: Mutex<Phase>,
    done: AtomicU64,
    total: AtomicU64,
    cancel: AtomicBool,
    waker: Waker,
}

impl Shared {
    pub(crate) fn set_phase(&self, phase: Phase) {
        if let Ok(mut p) = self.phase.lock() {
            *p = phase;
        }
        (self.waker)();
    }

    pub(crate) fn set_progress(&self, done: u64, total: u64) {
        self.done.store(done, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
        (self.waker)();
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// Handle to a running job. Dropping it cancels the job.
pub struct Job {
    shared: Arc<Shared>,
    rx: mpsc::Receiver<Result<Installed, Failure>>,
}

impl Job {
    /// Runs `work` on a named thread.
    pub(crate) fn spawn(
        name: &str,
        first: Phase,
        waker: Waker,
        work: impl FnOnce(&Shared) -> Result<Installed, Failure> + Send + 'static,
    ) -> Job {
        let shared = Arc::new(Shared {
            phase: Mutex::new(first),
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
            cancel: AtomicBool::new(false),
            waker,
        });
        let (tx, rx) = mpsc::channel();
        let s = Arc::clone(&shared);
        let spawned = std::thread::Builder::new().name(name.into()).spawn(move || {
            let result = work(&s);
            let _ = tx.send(result);
            (s.waker)();
        });
        if let Err(e) = spawned {
            log::warn!("{name} thread: {e}");
        }
        Job { shared, rx }
    }

    pub fn progress(&self) -> Progress {
        Progress {
            phase: self.shared.phase.lock().map(|p| *p).unwrap_or(Phase::Downloading),
            done: self.shared.done.load(Ordering::Relaxed),
            total: self.shared.total.load(Ordering::Relaxed),
        }
    }

    /// Asks the job to stop. It cleans up after itself; poll for the `Cancelled` result or just
    /// drop the handle.
    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }

    /// The result, once (afterwards `None` again). A job whose thread died reports an I/O failure.
    pub fn poll(&self) -> Option<Result<Installed, Failure>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(Failure::Io("the background task stopped unexpectedly".into()))),
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}

// ------------------------------------------------------------------ installing atomically

static NONCE: AtomicU64 = AtomicU64::new(0);

/// A unique temporary name beside `final_path`, so an abandoned job still finishing can't clash
/// with a new one for the same file.
pub(crate) fn part_path(dir: &Path, file_name: &str) -> PathBuf {
    let n = NONCE.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("{file_name}.{}-{n}.part", std::process::id()))
}

/// Removes `.part` files older than an hour (left by a crash or a killed process).
pub fn remove_stale_parts(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let stale = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 3600);
        if stale && p.extension().is_some_and(|x| x == "part") {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Moves a verified temporary file into place (replacing an older copy) and records where it
/// came from in `<file>.source`, so the window can tell when an update is available.
pub(crate) fn commit(part: &Path, final_path: &Path, checksum: Checksum, version: &str, origin: &str) -> Result<(), Failure> {
    std::fs::rename(part, final_path).map_err(|e| Failure::Io(format!("{}: {e}", final_path.display())))?;
    let record = SourceRecord { checksum, version: version.to_string(), origin: origin.to_string() };
    if let Err(e) = std::fs::write(SourceRecord::path_for(final_path), record.to_text()) {
        log::warn!("couldn't write the source record for {}: {e}", final_path.display());
    }
    Ok(())
}

/// What `<file>.source` remembers about an installed SoundFont.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceRecord {
    pub checksum: Checksum,
    pub version: String,
    pub origin: String,
}

impl SourceRecord {
    pub fn path_for(sf2: &Path) -> PathBuf {
        let mut name = sf2.file_name().map(|n| n.to_os_string()).unwrap_or_default();
        name.push(".source");
        sf2.with_file_name(name)
    }

    pub fn read(sf2: &Path) -> Option<SourceRecord> {
        Self::parse(&std::fs::read_to_string(Self::path_for(sf2)).ok()?)
    }

    fn to_text(&self) -> String {
        format!("checksum={}\nversion={}\norigin={}\n", self.checksum, self.version, self.origin)
    }

    fn parse(text: &str) -> Option<SourceRecord> {
        let field = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).map(str::trim);
        Some(SourceRecord {
            checksum: Checksum::parse(field("checksum")?)?,
            version: field("version").unwrap_or_default().to_string(),
            origin: field("origin").unwrap_or_default().to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_records_round_trip() {
        let r = SourceRecord {
            checksum: Checksum::parse_sha256(&"ab".repeat(32)).unwrap(),
            version: "2.0.3".into(),
            origin: "https://example.org/x.sf2".into(),
        };
        assert_eq!(SourceRecord::parse(&r.to_text()), Some(r));
        assert_eq!(SourceRecord::parse("version=1\n"), None);
        assert_eq!(SourceRecord::path_for(Path::new("C:/sf/A.sf2")), Path::new("C:/sf/A.sf2.source"));
    }

    #[test]
    fn progress_fraction() {
        let p = Progress { phase: Phase::Downloading, done: 50, total: 200 };
        assert_eq!(p.fraction(), Some(0.25));
        assert_eq!(Progress { total: 0, ..p }.fraction(), None);
    }
}
