//! Timing of naming and voicing generation. Run in release:
//! `cargo run --release -p tg-chords --example bench`.
//! Each figure is reported as min / median / max over repeated runs.

use std::time::{Duration, Instant};
use tg_chords::*;
use tg_model::tuning::*;

fn stats(mut v: Vec<Duration>) -> String {
    v.sort();
    let pct = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
    format!("min {:>9.2?}  median {:>9.2?}  p99 {:>9.2?}  max {:>9.2?}", v[0], pct(0.5), pct(0.99), v[v.len() - 1])
}

/// Diagrams written low string first, as in chord books.
fn shape(s: &str) -> Vec<Option<u8>> {
    let mut v: Vec<Option<u8>> = s.chars().map(|c| c.to_digit(10).map(|d| d as u8)).collect();
    v.reverse();
    v
}

fn main() {
    // Cold: the first call of each kind (includes the shape-table setup).
    let t = Instant::now();
    let _ = name_frets(&shape("x32010"), &GUITAR_STANDARD, &NamingOptions::default());
    let cold_name = t.elapsed();
    let t = Instant::now();
    let _ = voicings(&"C".parse().unwrap(), &GUITAR_STANDARD, &VoicingOptions::default());
    let cold_voicing = t.elapsed();
    println!("cold first call: name_frets {cold_name:.2?}, voicings {cold_voicing:.2?}\n");

    // Recognition: average per call over many real shapes, 7 runs.
    let shapes: Vec<Vec<Option<u8>>> = [
        "x32010", "320003", "xx0232", "x02210", "020100", "133211", "x2323x", "2x0232", "3x2010", "x32030", "xx0233", "x355xx", "x76780",
        "x3424x", "x32233", "8x8988", "xx3210", "x24432", "000000", "x3333x",
    ]
    .iter()
    .map(|s| shape(s))
    .collect();
    let mut per_call = Vec::new();
    for _ in 0..7 {
        let reps = 5000;
        let t = Instant::now();
        for _ in 0..reps {
            for s in &shapes {
                std::hint::black_box(name_frets(std::hint::black_box(s), &GUITAR_STANDARD, &NamingOptions::default()));
            }
        }
        per_call.push(t.elapsed() / (reps * shapes.len() as u32));
    }
    println!("name_frets, 6 strings (mean per call, 7 runs of 100k calls):\n  {}\n", stats(per_call));

    // Voicing generation: every root x every chord type, each call timed.
    let eight: [u8; 8] = [64, 59, 55, 50, 45, 40, 35, 30];
    let tunings: [(&str, &[u8]); 6] = [
        ("standard 6", &GUITAR_STANDARD),
        ("drop D", &GUITAR_DROP_D),
        ("7-string", &GUITAR_7_STRING),
        ("8-string", &eight),
        ("bass 4", &BASS_4_STANDARD),
        ("ukulele", &UKULELE),
    ];
    for (name, tuning) in tunings {
        let mut calls = Vec::new();
        let mut count = 0;
        for _ in 0..3 {
            for pc in 0..12 {
                for &kind in ChordKind::ALL {
                    let spec = ChordSpec::new(NoteName::spell(pc, Accidentals::Auto), kind);
                    let t = Instant::now();
                    let v = voicings(&spec, tuning, &VoicingOptions::default());
                    calls.push(t.elapsed());
                    count += v.len();
                    std::hint::black_box(v);
                }
            }
        }
        println!(
            "voicings, {name:<10} up to fret 15 ({} calls, {} voicings each on average):\n  {}",
            calls.len(),
            count / calls.len(),
            stats(calls)
        );
    }
    let slash: ChordSpec = "D/F#".parse().unwrap();
    let mut calls = Vec::new();
    for _ in 0..200 {
        let t = Instant::now();
        std::hint::black_box(voicings(&slash, &GUITAR_STANDARD, &VoicingOptions::default()));
        calls.push(t.elapsed());
    }
    println!("voicings, D/F# standard (200 calls):\n  {}", stats(calls));
}
