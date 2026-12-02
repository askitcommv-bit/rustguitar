//! Picking up a SoundFont the user downloaded in their browser (for sites behind a browser
//! check, like Musical Artifacts): watch the Downloads folder, and once a matching `.sf2`
//! stops growing, copy it into the SoundFont folder while hashing it. It is only installed if
//! the hash matches the one the site published; the user's copy in Downloads is left alone.

use super::checksum::{Checksum, looks_like_sf2};
use super::job::{self, Failure, Installed, Job, Phase, Shared};
use crate::Waker;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const POLL: Duration = Duration::from_millis(750);

#[derive(Clone, Debug)]
pub struct ImportRequest {
    /// Usually the user's Downloads folder.
    pub watch_dir: PathBuf,
    /// The name the site gives the file (browsers may add " (1)").
    pub expected_name: String,
    pub expected: Checksum,
    pub dest_dir: PathBuf,
    pub version: String,
    /// Where it came from, for the source record.
    pub origin: String,
    pub timeout: Duration,
}

pub fn start(req: ImportRequest, waker: Waker) -> Job {
    Job::spawn("soundfont-import", Phase::WaitingForBrowser, waker, move |shared| run(&req, shared))
}

type Stamp = (u64, Option<SystemTime>);

fn run(req: &ImportRequest, shared: &Shared) -> Result<Installed, Failure> {
    let dest_name = sanitize(&req.expected_name);
    std::fs::create_dir_all(&req.dest_dir).map_err(|e| Failure::Io(format!("{}: {e}", req.dest_dir.display())))?;
    let started_at = Instant::now();
    // files saved from now on (with a little slack for clocks) count even under another name
    let since = SystemTime::now() - Duration::from_secs(2);
    let mut last: HashMap<PathBuf, Stamp> = HashMap::new();
    let mut checked: HashSet<(PathBuf, Stamp)> = HashSet::new();
    loop {
        if shared.cancelled() {
            return Err(Failure::Cancelled);
        }
        if started_at.elapsed() > req.timeout {
            return Err(Failure::TimedOut);
        }
        for (path, stamp) in candidates(&req.watch_dir, &req.expected_name, since) {
            let stable = last.get(&path) == Some(&stamp) && stamp.0 > 0;
            last.insert(path.clone(), stamp);
            if !stable || !checked.insert((path.clone(), stamp)) {
                continue;
            }
            shared.set_phase(Phase::Verifying);
            let fresh = stamp.1.is_some_and(|m| m >= since);
            match copy_verified(&path, req, &dest_name, shared) {
                Ok(installed) => return Ok(installed),
                // a file the user just downloaded that doesn't match is an answer, not noise
                Err(f @ (Failure::ChecksumMismatch { .. } | Failure::NotSoundFont)) if fresh => return Err(f),
                Err(Failure::Cancelled) => return Err(Failure::Cancelled),
                Err(f) => log::info!("skipped {}: {f}", path.display()),
            }
            shared.set_phase(Phase::WaitingForBrowser);
        }
        std::thread::sleep(POLL);
    }
}

/// `.sf2` files in `dir` named like `expected_name` (any age) or saved after `since`.
fn candidates(dir: &Path, expected_name: &str, since: SystemTime) -> Vec<(PathBuf, Stamp)> {
    let stem = Path::new(expected_name).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = path.file_name()?.to_string_lossy().to_lowercase();
            if !name.ends_with(".sf2") {
                return None;
            }
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            let modified = meta.modified().ok();
            let named = !stem.is_empty() && name.starts_with(&stem);
            (named || modified.is_some_and(|m| m >= since)).then_some((path, (meta.len(), modified)))
        })
        .collect()
}

fn copy_verified(src: &Path, req: &ImportRequest, dest_name: &str, shared: &Shared) -> Result<Installed, Failure> {
    let part = job::part_path(&req.dest_dir, dest_name);
    let result = (|| {
        let mut input = File::open(src).map_err(|e| Failure::Io(format!("{}: {e}", src.display())))?;
        let len = input.metadata().map(|m| m.len()).unwrap_or(0);
        let mut out = BufWriter::with_capacity(1 << 20, File::create(&part).map_err(|e| Failure::Io(e.to_string()))?);
        let mut verifier = req.expected.verifier(len);
        let mut buf = vec![0u8; 1 << 20];
        let mut done = 0u64;
        loop {
            if shared.cancelled() {
                return Err(Failure::Cancelled);
            }
            let n = input.read(&mut buf).map_err(|e| Failure::Io(e.to_string()))?;
            if n == 0 {
                break;
            }
            if done == 0 && !looks_like_sf2(&buf[..n]) {
                return Err(Failure::NotSoundFont);
            }
            verifier.update(&buf[..n]);
            out.write_all(&buf[..n]).map_err(|e| Failure::Io(e.to_string()))?;
            done += n as u64;
            shared.set_progress(done, len);
        }
        let actual = verifier.finish();
        if actual != req.expected {
            return Err(Failure::ChecksumMismatch { expected: req.expected, actual });
        }
        out.flush().map_err(|e| Failure::Io(e.to_string()))?;
        out.get_ref().sync_all().map_err(|e| Failure::Io(e.to_string()))?;
        drop(out);
        let final_path = req.dest_dir.join(dest_name);
        job::commit(&part, &final_path, actual, &req.version, &req.origin)?;
        Ok(Installed { path: final_path, checksum: actual, version: req.version.clone() })
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// A safe plain file name ending in `.sf2`.
fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').to_string();
    let base = if cleaned.is_empty() { "SoundFont".to_string() } else { cleaned };
    if base.to_ascii_lowercase().ends_with(".sf2") { base } else { format!("{base}.sf2") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rg-sf-import-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sf2(len: usize) -> Vec<u8> {
        let mut v = b"RIFF\0\0\0\0sfbk".to_vec();
        v.extend((0..len).map(|i| (i % 13) as u8));
        v
    }

    fn request(watch: &Path, dest: &Path, data: &[u8]) -> ImportRequest {
        ImportRequest {
            watch_dir: watch.to_path_buf(),
            expected_name: "My Font.sf2".into(),
            expected: Checksum::parse_sha256(&crate::sha256::hex_of(data)).unwrap(),
            dest_dir: dest.to_path_buf(),
            version: "1".into(),
            origin: "https://musical-artifacts.com/artifacts/1".into(),
            timeout: Duration::from_secs(20),
        }
    }

    fn wait(job: &Job) -> Result<Installed, Failure> {
        let t = Instant::now();
        loop {
            if let Some(r) = job.poll() {
                return r;
            }
            assert!(t.elapsed() < Duration::from_secs(25));
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn imports_a_browser_download_renamed_by_the_browser() {
        let (watch, dest) = (temp("w1"), temp("d1"));
        let data = sf2(10_000);
        std::fs::write(watch.join("unrelated.txt"), b"x").unwrap();
        let job = start(request(&watch, &dest, &data), Arc::new(|| {}));
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(watch.join("My Font (1).sf2"), &data).unwrap();
        let installed = wait(&job).unwrap();
        assert_eq!(installed.path, dest.join("My Font.sf2"));
        assert_eq!(std::fs::read(&installed.path).unwrap(), data);
        assert!(watch.join("My Font (1).sf2").exists(), "the user's copy stays");
        let _ = (std::fs::remove_dir_all(watch), std::fs::remove_dir_all(dest));
    }

    #[test]
    fn refuses_a_fresh_download_with_the_wrong_hash() {
        let (watch, dest) = (temp("w2"), temp("d2"));
        let data = sf2(5000);
        let job = start(request(&watch, &dest, &data), Arc::new(|| {}));
        let mut other = data.clone();
        other[100] ^= 1;
        std::fs::write(watch.join("My Font.sf2"), &other).unwrap();
        assert!(matches!(wait(&job), Err(Failure::ChecksumMismatch { .. })));
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0, "nothing installed or left behind");
        let _ = (std::fs::remove_dir_all(watch), std::fs::remove_dir_all(dest));
    }

    #[test]
    fn cancels_and_times_out() {
        let (watch, dest) = (temp("w3"), temp("d3"));
        let data = sf2(10);
        let job = start(request(&watch, &dest, &data), Arc::new(|| {}));
        job.cancel();
        assert_eq!(wait(&job), Err(Failure::Cancelled));
        let job = start(ImportRequest { timeout: Duration::from_millis(1), ..request(&watch, &dest, &data) }, Arc::new(|| {}));
        assert_eq!(wait(&job), Err(Failure::TimedOut));
        let _ = (std::fs::remove_dir_all(watch), std::fs::remove_dir_all(dest));
    }

    #[test]
    fn sanitizes_names() {
        assert_eq!(sanitize("a/b:c.sf2"), "a_b_c.sf2");
        assert_eq!(sanitize("..\\x"), "_x.sf2");
        assert_eq!(sanitize(""), "SoundFont.sf2");
        assert_eq!(sanitize("Font.SF2"), "Font.SF2");
    }
}
