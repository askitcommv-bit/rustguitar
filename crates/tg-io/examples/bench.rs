//! Timing of the hot paths on a real file (run with --release):
//!   cargo run --release -p tg-io --example bench -- <song file>
//! Reports min/median/max over several runs for: read+parse, sequence build,
//! layout of the first track, and a song clone (undo snapshot cost).

use std::time::Instant;

// Same allocator as the app, so numbers match what users get.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn time<T>(runs: usize, mut f: impl FnMut() -> T) -> (f64, f64, f64) {
    let mut v: Vec<f64> = (0..runs)
        .map(|_| {
            let t = Instant::now();
            std::hint::black_box(f());
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    v.sort_by(f64::total_cmp);
    (v[0], v[v.len() / 2], v[v.len() - 1])
}

fn main() {
    let path = std::env::args().nth(1).expect("usage: bench <song file>");
    let bytes = std::fs::read(&path).expect("read file");
    let p = std::path::Path::new(&path);
    let song = tg_io::read_bytes(&bytes, Some(p)).expect("parse");
    let notes: usize = song.tracks.iter().flat_map(|t| t.measures.iter()).flat_map(|m| m.beats.iter()).map(|b| b.notes().count()).sum();
    println!("{path}: {} tracks, {} measures, {notes} notes, {} KB", song.tracks.len(), song.headers.len(), bytes.len() / 1024);
    let runs = 7;
    let report = |name: &str, (a, b, c): (f64, f64, f64)| println!("{name:<22} min {a:8.2} ms   median {b:8.2} ms   max {c:8.2} ms");
    report("parse", time(runs, || tg_io::read_bytes(&bytes, Some(p)).unwrap()));
    let seq = tg_midi::build(&song, &Default::default());
    println!("  sequence: {} events, {:.1} s", seq.events.len(), seq.length_seconds);
    report("build sequence", time(runs, || tg_midi::build(&song, &Default::default())));
    let opts = tg_layout::LayoutOptions { width: 1400.0, ..Default::default() };
    report("layout track 0", time(runs, || tg_layout::layout_track(&song, 0, opts)));
    let all: Vec<usize> = (0..song.tracks.len()).collect();
    report("layout all tracks", time(runs, || tg_layout::layout_tracks(&song, &all, opts)));
    report("clone song", time(runs, || song.clone()));
    report("clone track 0", time(runs, || song.tracks[0].clone()));
    report("write .tg", time(runs, || tg_io::write_bytes(&song, tg_io::SaveFormat::TuxGuitar).unwrap()));
    report("write .gp5", time(runs, || tg_io::write_bytes(&song, tg_io::SaveFormat::Gp5).unwrap()));
}
