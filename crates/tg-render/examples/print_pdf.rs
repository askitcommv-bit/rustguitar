//! Write a song as a PDF the way File > Print > Export PDF does, and time it:
//! `cargo run --release -p tg-render --example print_pdf -- song.gp5 out.pdf [tracks e.g. 0,1] [tab|notation]`

use tg_render::page::{Pages, PrintOptions};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(input), Some(output)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: print_pdf <song> <out.pdf> [tracks] [tab|notation]");
        std::process::exit(2);
    };
    let song = tg_io::open(std::path::Path::new(input)).expect("open song");
    let tracks: Vec<usize> = args.get(3).map(|s| s.split(',').filter_map(|t| t.parse().ok()).collect()).unwrap_or_else(|| vec![0]);
    let mut opts = PrintOptions::new(tracks);
    opts.diagrams_in_score = true;
    match args.get(4).map(String::as_str) {
        Some("tab") => opts.notation = false,
        Some("notation") => opts.tab = false,
        _ => {}
    }
    let t0 = std::time::Instant::now();
    let pages = Pages::new(&song, &opts);
    let t1 = std::time::Instant::now();
    let info = tg_render::pdf::PdfInfo { title: song.info.name.clone(), author: song.info.artist.clone(), creator: "RustGuitar".into() };
    let bytes = tg_render::pdf::write_pdf(&pages, &song, true, &info).expect("pdf");
    let t2 = std::time::Instant::now();
    std::fs::write(output, &bytes).expect("write");
    println!(
        "{} pages, {} bytes; layout {:.1} ms, PDF {:.1} ms",
        pages.len(),
        bytes.len(),
        (t1 - t0).as_secs_f64() * 1e3,
        (t2 - t1).as_secs_f64() * 1e3
    );
}
