//! Live check of the SoundFont sources: asks GitHub for GeneralUser GS's newest version, lists a
//! page of Musical Artifacts, and (with `--download <id>`) downloads a catalogue entry into a
//! temporary folder and verifies it.
//!
//! `cargo run -p rg-services --example soundfont_smoke -- --download generaluser-gs`

use rg_services::soundfonts::{self, artifacts, catalog, download, github};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() {
    let ua = "RustGuitar-smoke/0 (+https://github.com/askitcommv-bit/rustguitar)";
    for e in soundfonts::CATALOGUE {
        match github::resolve(e, ua) {
            Ok(Some(r)) => println!("{}: live {} ({}, {})", e.name, r.version, soundfonts::format_size(r.size), r.checksum),
            Ok(None) => println!("{}: pinned only ({})", e.name, e.pinned.version),
            Err(err) => println!("{}: live check failed: {err}", e.name),
        }
    }
    match artifacts::search("piano", 1, ua) {
        Ok(page) => {
            println!("Musical Artifacts 'piano': {} usable entries", page.artifacts.len());
            for a in page.artifacts.iter().take(5) {
                println!("  {} | {} | {}", a.name, a.licence, a.file_name);
            }
        }
        Err(e) => println!("Musical Artifacts failed: {e}"),
    }
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--download") {
        let id = args.get(i + 1).map(String::as_str).unwrap_or("generaluser-gs");
        let entry = catalog::find(id).expect("unknown id");
        let dir = std::env::temp_dir().join("rg-soundfont-smoke");
        let t = Instant::now();
        let job = download::start(
            download::DownloadRequest {
                resolved: entry.pinned(),
                dest_dir: dir.clone(),
                file_name: entry.file_name.into(),
                user_agent: ua.into(),
            },
            Arc::new(|| {}),
        );
        loop {
            if let Some(r) = job.poll() {
                println!("\n{:?} in {:.1} s", r, t.elapsed().as_secs_f64());
                break;
            }
            let p = job.progress();
            print!("\r{} {} / {}   ", p.phase.label(), soundfonts::format_size(p.done), soundfonts::format_size(p.total));
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}
