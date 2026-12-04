//! Download FFmpeg the way the app does, into `<data_dir>/ffmpeg`, printing progress:
//! `cargo run --release -p rg-services --example ffmpeg_download -- <data_dir>`

use std::sync::Arc;

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("data dir"));
    let job = rg_services::ffmpeg::download(&dir, "RustGuitar-dev-test", Arc::new(|| {}));
    let t0 = std::time::Instant::now();
    let mut last = String::new();
    loop {
        if let Some(r) = job.poll() {
            match r {
                Ok(exe) => println!("installed {} in {:.1} s", exe.display(), t0.elapsed().as_secs_f64()),
                Err(e) => println!("FAILED: {e}"),
            }
            break;
        }
        let p = job.progress();
        let line = format!("{} {:.0}%", p.phase.label(), p.fraction().unwrap_or(0.0) * 100.0);
        if line != last {
            println!("{line}");
            last = line;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}
