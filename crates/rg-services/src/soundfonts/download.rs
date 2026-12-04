//! Downloading a SoundFont: stream it to a temporary file beside its final place while hashing
//! it, refuse anything that isn't a SoundFont, the wrong size or the wrong checksum, and only
//! then rename it into place.

use super::catalog::Resolved;
use super::checksum::{Checksum, Verifier, looks_like_sf2};
use super::job::{self, Failure, Installed, Job, Phase, Shared};
use crate::{Waker, http};
use std::cell::RefCell;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Nothing we list comes close; stops a misbehaving server from filling the disk.
const MAX_BYTES: u64 = 2 << 30;

#[derive(Clone, Debug)]
pub struct DownloadRequest {
    pub resolved: Resolved,
    /// The SoundFont folder.
    pub dest_dir: PathBuf,
    /// Plain file name inside it.
    pub file_name: String,
    pub user_agent: String,
}

/// Starts downloading on a background thread.
pub fn start(req: DownloadRequest, waker: Waker) -> Job {
    Job::spawn("soundfont-download", Phase::Connecting, waker, move |shared| run(&req, shared))
}

fn run(req: &DownloadRequest, shared: &Shared) -> Result<Installed, Failure> {
    if req.file_name.is_empty() || req.file_name.contains(['/', '\\', ':']) {
        return Err(Failure::Io(format!("invalid file name {:?}", req.file_name)));
    }
    std::fs::create_dir_all(&req.dest_dir).map_err(|e| Failure::Io(format!("{}: {e}", req.dest_dir.display())))?;
    job::remove_stale_parts(&req.dest_dir);
    let part = job::part_path(&req.dest_dir, &req.file_name);
    let result = fetch_into(req, &part, shared).and_then(|checksum| {
        let final_path = req.dest_dir.join(&req.file_name);
        job::commit(&part, &final_path, checksum, &req.resolved.version, &req.resolved.url)?;
        Ok(Installed { path: final_path, checksum, version: req.resolved.version.clone() })
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

fn fetch_into(req: &DownloadRequest, part: &Path, shared: &Shared) -> Result<Checksum, Failure> {
    let file = File::create(part).map_err(|e| Failure::Io(format!("{}: {e}", part.display())))?;
    // both callbacks need the sink, one after the other
    let sink = RefCell::new(Sink::new(file, &req.resolved));
    let failure: RefCell<Option<Failure>> = RefCell::new(None);
    let fail = |f: Failure| {
        let msg = f.to_string();
        *failure.borrow_mut() = Some(f);
        msg
    };
    let mut last_report = Instant::now() - Duration::from_secs(1);
    let request = http::Request { url: &req.resolved.url, user_agent: &req.user_agent, headers: &[], timeout_ms: 60_000 };
    let streamed = http::stream(
        &request,
        &mut |status, len| {
            let mut s = sink.borrow_mut();
            s.head(status, len).map_err(fail)?;
            shared.set_phase(Phase::Downloading);
            shared.set_progress(0, s.total());
            Ok(())
        },
        &mut |chunk| {
            if shared.cancelled() {
                return Err(fail(Failure::Cancelled));
            }
            let mut s = sink.borrow_mut();
            s.chunk(chunk).map_err(fail)?;
            // at most every 50 ms: smooth, without waking the UI for every 32 KB
            if last_report.elapsed() >= Duration::from_millis(50) {
                last_report = Instant::now();
                shared.set_progress(s.written, s.total());
            }
            Ok(())
        },
    );
    if let Err(e) = streamed {
        return Err(failure.into_inner().unwrap_or(Failure::Network(e)));
    }
    let sink = sink.into_inner();
    shared.set_progress(sink.written, sink.total());
    shared.set_phase(Phase::Verifying);
    sink.finish()
}

/// Receives the body: writes it, hashes it and checks it as it arrives.
pub(crate) struct Sink {
    out: BufWriter<File>,
    verifier: Option<Verifier>,
    expected: Checksum,
    expected_size: u64,
    content_length: u64,
    head: Vec<u8>,
    pub(crate) written: u64,
}

impl Sink {
    pub(crate) fn new(file: File, resolved: &Resolved) -> Sink {
        Sink {
            out: BufWriter::with_capacity(1 << 20, file),
            verifier: Some(resolved.checksum.verifier(resolved.size)),
            expected: resolved.checksum,
            expected_size: resolved.size,
            content_length: 0,
            head: Vec::with_capacity(12),
            written: 0,
        }
    }

    fn total(&self) -> u64 {
        if self.expected_size > 0 { self.expected_size } else { self.content_length }
    }

    pub(crate) fn head(&mut self, status: u16, content_length: u64) -> Result<(), Failure> {
        if !(200..300).contains(&status) {
            return Err(Failure::Http(status));
        }
        if self.expected_size > 0 && content_length > 0 && content_length != self.expected_size {
            return Err(Failure::SizeMismatch { expected: self.expected_size, actual: content_length });
        }
        if content_length > MAX_BYTES {
            return Err(Failure::SizeMismatch { expected: MAX_BYTES, actual: content_length });
        }
        self.content_length = content_length;
        Ok(())
    }

    pub(crate) fn chunk(&mut self, chunk: &[u8]) -> Result<(), Failure> {
        if self.head.len() < 12 {
            let take = (12 - self.head.len()).min(chunk.len());
            self.head.extend_from_slice(&chunk[..take]);
            if self.head.len() == 12 && !looks_like_sf2(&self.head) {
                return Err(Failure::NotSoundFont);
            }
        }
        self.written += chunk.len() as u64;
        let limit = if self.expected_size > 0 { self.expected_size } else { MAX_BYTES };
        if self.written > limit {
            return Err(Failure::SizeMismatch { expected: limit, actual: self.written });
        }
        if let Some(v) = &mut self.verifier {
            v.update(chunk);
        }
        self.out.write_all(chunk).map_err(|e| Failure::Io(e.to_string()))
    }

    /// Flushes to disk and checks the whole file. Returns the verified checksum.
    pub(crate) fn finish(mut self) -> Result<Checksum, Failure> {
        if self.head.len() < 12 {
            return Err(Failure::NotSoundFont);
        }
        if self.expected_size > 0 && self.written != self.expected_size {
            return Err(Failure::SizeMismatch { expected: self.expected_size, actual: self.written });
        }
        self.out.flush().map_err(|e| Failure::Io(e.to_string()))?;
        self.out.get_ref().sync_all().map_err(|e| Failure::Io(e.to_string()))?;
        // (a git blob hash includes the length, which GitHub always reports with it)
        let actual = self.verifier.take().expect("finish runs once").finish();
        if actual != self.expected {
            return Err(Failure::ChecksumMismatch { expected: self.expected, actual });
        }
        Ok(actual)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sf2_bytes(len: usize) -> Vec<u8> {
        let mut v = b"RIFF\0\0\0\0sfbk".to_vec();
        v.extend((0..len.saturating_sub(12)).map(|i| (i * 7 % 251) as u8));
        v
    }

    fn sha256(data: &[u8]) -> Checksum {
        Checksum::parse_sha256(&crate::sha256::hex_of(data)).unwrap()
    }

    fn resolved(data: &[u8], size: u64) -> Resolved {
        Resolved { url: "https://example.org/a.sf2".into(), size, checksum: sha256(data), version: "1".into() }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rg-sf-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn feed(sink: &mut Sink, data: &[u8], step: usize) -> Result<(), Failure> {
        sink.head(200, data.len() as u64)?;
        for c in data.chunks(step) {
            sink.chunk(c)?;
        }
        Ok(())
    }

    #[test]
    fn accepts_a_matching_file() {
        let dir = temp("ok");
        let data = sf2_bytes(100_000);
        let mut sink = Sink::new(File::create(dir.join("a.part")).unwrap(), &resolved(&data, data.len() as u64));
        feed(&mut sink, &data, 5).unwrap();
        assert_eq!(sink.finish().unwrap(), sha256(&data));
        assert_eq!(std::fs::read(dir.join("a.part")).unwrap(), data);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn refuses_a_checksum_mismatch() {
        let dir = temp("mismatch");
        let data = sf2_bytes(5000);
        let mut tampered = data.clone();
        tampered[4000] ^= 1;
        let mut sink = Sink::new(File::create(dir.join("a.part")).unwrap(), &resolved(&data, data.len() as u64));
        feed(&mut sink, &tampered, 999).unwrap();
        match sink.finish() {
            Err(Failure::ChecksumMismatch { expected, actual }) => {
                assert_eq!(expected, sha256(&data));
                assert_eq!(actual, sha256(&tampered));
            }
            other => panic!("expected a checksum mismatch, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn refuses_web_pages_wrong_sizes_and_errors() {
        let dir = temp("refuse");
        let data = sf2_bytes(1000);
        let r = resolved(&data, data.len() as u64);
        let new = || Sink::new(File::create(dir.join("a.part")).unwrap(), &r);

        let mut s = new();
        assert_eq!(s.head(404, 0), Err(Failure::Http(404)));
        let mut s2 = new();
        assert_eq!(s2.head(200, 999), Err(Failure::SizeMismatch { expected: 1000, actual: 999 }));
        let mut s3 = new();
        s3.head(200, 0).unwrap();
        assert_eq!(s3.chunk(b"<!DOCTYPE html><html><head>"), Err(Failure::NotSoundFont));
        // too long without a Content-Length
        let mut s4 = new();
        s4.head(200, 0).unwrap();
        s4.chunk(&data).unwrap();
        assert!(matches!(s4.chunk(b"x"), Err(Failure::SizeMismatch { .. })));
        // too short
        let mut s5 = new();
        s5.head(200, 0).unwrap();
        s5.chunk(&data[..500]).unwrap();
        assert_eq!(s5.finish(), Err(Failure::SizeMismatch { expected: 1000, actual: 500 }));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn verifies_git_blob_hashes() {
        let dir = temp("blob");
        let data = sf2_bytes(3000);
        let mut h = crate::sha1::Sha1::git_blob(data.len() as u64);
        h.update(&data);
        let blob = Checksum::GitBlobSha1(h.finish());
        let r = Resolved { checksum: blob, ..resolved(&data, data.len() as u64) };
        let mut sink = Sink::new(File::create(dir.join("a.part")).unwrap(), &r);
        feed(&mut sink, &data, 64).unwrap();
        assert_eq!(sink.finish().unwrap(), blob);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// End to end through the platform's HTTP backend (WinHTTP, or curl elsewhere) against a
    /// one-shot local server.
    mod http_end_to_end {
        use super::*;
        use std::io::Read;
        use std::net::TcpListener;
        use std::sync::Arc;

        fn serve(body: Vec<u8>, status: &'static str) -> String {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            std::thread::spawn(move || {
                if let Ok((mut s, _)) = listener.accept() {
                    let mut buf = [0u8; 4096];
                    let _ = s.read(&mut buf);
                    let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = s.write_all(head.as_bytes());
                    let _ = s.write_all(&body);
                }
            });
            format!("http://{addr}/font.sf2")
        }

        fn wait(job: &Job) -> Result<Installed, Failure> {
            let t = Instant::now();
            loop {
                if let Some(r) = job.poll() {
                    return r;
                }
                assert!(t.elapsed() < Duration::from_secs(20), "download timed out");
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        fn request(dir: &Path, url: String, expected: &[u8]) -> DownloadRequest {
            DownloadRequest {
                resolved: Resolved { url, ..resolved(expected, expected.len() as u64) },
                dest_dir: dir.to_path_buf(),
                file_name: "Font.sf2".into(),
                user_agent: "rg-services-test".into(),
            }
        }

        fn leftovers(dir: &Path) -> Vec<String> {
            std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
        }

        #[test]
        fn installs_atomically_and_records_the_source() {
            let dir = temp("e2e-ok");
            let data = sf2_bytes(300_000);
            let job = start(request(&dir, serve(data.clone(), "200 OK"), &data), Arc::new(|| {}));
            let installed = wait(&job).unwrap();
            assert_eq!(installed.path, dir.join("Font.sf2"));
            assert_eq!(std::fs::read(&installed.path).unwrap(), data);
            let rec = job::SourceRecord::read(&installed.path).unwrap();
            assert_eq!(rec.checksum, sha256(&data));
            let mut names = leftovers(&dir);
            names.sort();
            assert_eq!(names, ["Font.sf2", "Font.sf2.source"]);
            let _ = std::fs::remove_dir_all(dir);
        }

        #[test]
        fn a_mismatch_leaves_the_old_file_alone() {
            let dir = temp("e2e-bad");
            std::fs::write(dir.join("Font.sf2"), b"old").unwrap();
            let data = sf2_bytes(50_000);
            let mut served = data.clone();
            served[40_000] ^= 0xff;
            let job = start(request(&dir, serve(served, "200 OK"), &data), Arc::new(|| {}));
            assert!(matches!(wait(&job), Err(Failure::ChecksumMismatch { .. })));
            assert_eq!(std::fs::read(dir.join("Font.sf2")).unwrap(), b"old");
            assert_eq!(leftovers(&dir), ["Font.sf2"]);
            let _ = std::fs::remove_dir_all(dir);
        }

        #[test]
        fn reports_http_and_network_failures() {
            let dir = temp("e2e-fail");
            let data = sf2_bytes(100);
            let job = start(request(&dir, serve(b"gone".to_vec(), "404 Not Found"), &data), Arc::new(|| {}));
            assert_eq!(wait(&job), Err(Failure::Http(404)));
            // nothing listens on this port any more
            let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            let job = start(request(&dir, format!("http://127.0.0.1:{port}/x.sf2"), &data), Arc::new(|| {}));
            assert!(matches!(wait(&job), Err(Failure::Network(_))));
            assert!(leftovers(&dir).is_empty());
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
