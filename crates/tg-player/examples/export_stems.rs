//! Export a song's stems, mix and click like File > Export > Audio, and time it:
//! `cargo run --release -p tg-player --example export_stems -- song.gp5 out_dir soundfont.sf2 [wav|flac] [speed]`

use std::path::PathBuf;
use std::sync::Arc;
use tg_audio::{Container, SampleFormat};
use tg_player::export::{ExportSpec, export_audio};

/// Optional 6th argument: a 48 kHz WAV to include as an audio track.
fn audio_clip(a: &[String]) -> Option<tg_player::AudioClip> {
    let d = tg_audio::read::read_wav(std::path::Path::new(a.get(6)?), 48_000).ok()?;
    let source = Arc::new(tg_stretch::Source::new(d.samples.clone(), 48_000));
    Some(tg_player::AudioClip { source, sample_rate: 48_000, offset: 0.0, gain: 1.0 })
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 4 {
        eprintln!("usage: export_stems <song> <out_dir> <soundfont.sf2> [wav|flac] [speed]");
        std::process::exit(2);
    }
    let song = tg_io::open(std::path::Path::new(&a[1])).expect("open");
    let dir = PathBuf::from(&a[2]);
    std::fs::create_dir_all(&dir).unwrap();
    let container = if a.get(4).map(String::as_str) == Some("flac") { Container::Flac } else { Container::Wav };
    let speed: f64 = a.get(5).and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let seq = Arc::new(tg_midi::build(&song, &tg_midi::BuildOptions::default()));
    let ext = container.extension();
    let tracks = (0..song.tracks.len()).map(|t| (t, Some(dir.join(format!("{}-{}.{ext}", t + 1, song.tracks[t].name))))).collect();
    let spec = ExportSpec {
        range: (0.0, seq.length_seconds),
        seq,
        soundfont: PathBuf::from(&a[3]),
        sample_rate: 48_000,
        track_count: song.tracks.len(),
        speed,
        tracks,
        track_amps: Vec::new(),
        click: Some(dir.join(format!("click.{ext}"))),
        audio: audio_clip(&a).map(|c| vec![(c, Some(dir.join(format!("audio.{ext}"))))]).unwrap_or_default(),
        audio_origin: 0.0,
        mix: Some(dir.join(format!("mix.{ext}"))),
        container,
        format: SampleFormat::Int24,
        normalize: true,
    };
    let t0 = std::time::Instant::now();
    let r = export_audio(&spec, |_| true).expect("export");
    let took = t0.elapsed().as_secs_f64();
    println!(
        "{} files, {:.1} s of audio in {:.2} s ({:.0}x real time), gain {:+.1} dB, peak {:.1} dBFS",
        r.files.len(),
        r.seconds,
        took,
        r.seconds / took,
        r.gain_db,
        r.peak_db
    );
}
