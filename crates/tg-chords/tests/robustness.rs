//! The public API must never panic and must stay fast on any input:
//! empty or all-muted patterns, 12 strings, frets far beyond 30, silly
//! options and random text.

use std::time::{Duration, Instant};
use tg_chords::*;
use tg_model::tuning::*;

/// Small deterministic generator, so failures reproduce without a seed file.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n.max(1)
    }
}

const TWELVE: [u8; 12] = [64, 59, 55, 50, 45, 40, 64, 59, 55, 50, 45, 40];

#[test]
fn naming_never_panics() {
    let opts = NamingOptions { max_candidates: 50, ..Default::default() };
    assert!(name_frets(&[], &[], &opts).is_empty());
    assert!(name_frets(&[], &GUITAR_STANDARD, &opts).is_empty());
    assert!(name_frets(&[Some(3); 6], &[], &opts).is_empty());
    assert!(name_frets(&[None; 6], &GUITAR_STANDARD, &opts).is_empty());
    assert!(name_frets(&[None; 12], &TWELVE, &opts).is_empty());
    let _ = name_frets(&[Some(255); 12], &TWELVE, &opts);
    // More frets than strings and the other way round.
    let _ = name_frets(&[Some(0); 20], &GUITAR_STANDARD, &opts);
    let _ = name_frets(&[Some(1)], &TWELVE, &opts);
    let _ = name_frets(&[Some(255), Some(255)], &[255, 255], &opts);
    let _ = name_pitches(&[0, 127, 255], &opts);
    let _ = name_pitches(&(0..=255).collect::<Vec<u8>>(), &opts);
    assert!(name_frets(&[Some(3); 6], &GUITAR_STANDARD, &NamingOptions { max_candidates: 0, ..Default::default() }).is_empty());

    let mut rng = Lcg(1);
    for _ in 0..20_000 {
        let n = rng.below(13) as usize;
        let tuning: Vec<u8> = (0..rng.below(13)).map(|_| rng.below(256) as u8).collect();
        let frets: Vec<Option<u8>> = (0..n).map(|_| (rng.below(3) > 0).then(|| rng.below(256) as u8)).collect();
        for c in name_frets(&frets, &tuning, &opts) {
            // Every name must read back as the same chord.
            assert!(ChordSpec::parse(&c.spec.to_string()).is_ok_and(|p| p.same_chord(&c.spec)), "{}", c.spec);
        }
    }
}

#[test]
fn fingering_and_diagram_never_panic() {
    let mut rng = Lcg(2);
    for _ in 0..20_000 {
        let n = rng.below(13) as usize;
        // Mostly realistic frets, sometimes anything up to 255.
        let high = if rng.below(2) == 0 { 6 } else { 256 };
        let frets: Vec<Option<u8>> = (0..n)
            .map(|_| {
                let fret = rng.below(high) as u8;
                (rng.below(3) > 0).then_some(fret)
            })
            .collect();
        let opts = FingeringOptions { max_fingers: rng.below(8) as u8, allow_thumb: rng.below(2) == 0 };
        if let Some(f) = fingering_with(&frets, &opts) {
            assert_eq!(f.fingers.len(), frets.len());
            assert!(f.fingers_used() <= opts.max_fingers.min(4));
            // Every fretted string has a finger, open and muted strings none.
            for (fr, fi) in frets.iter().zip(&f.fingers) {
                assert_eq!(fr.is_some_and(|x| x > 0), fi.is_some(), "{frets:?} {f:?}");
            }
            for b in &f.barres {
                assert!(b.strings.0 <= b.strings.1 && b.strings.1 < frets.len());
            }
        }
        let rows = rng.below(10) as u8;
        let base = base_fret(&frets, rows);
        assert!(base >= 1);
        let _ = to_chord("X", &frets);
    }
}

#[test]
fn parsing_never_panics() {
    let alphabet: Vec<char> = "ABCDEFGHabcdefgm#b♯♭Δ°øo+-/()0123456789 majdinsuMj,".chars().collect();
    let mut rng = Lcg(3);
    for _ in 0..50_000 {
        let len = rng.below(12) as usize;
        let s: String = (0..len).map(|_| alphabet[rng.below(alphabet.len() as u32) as usize]).collect();
        if let Ok(spec) = ChordSpec::parse(&s) {
            // Whatever parses must print and parse back to the same chord.
            assert_eq!(ChordSpec::parse(&spec.to_string()), Ok(spec), "{s:?}");
            assert_eq!(ChordSpec::parse(&spec.name(Style::Unicode)), Ok(spec), "{s:?}");
        }
    }
}

#[test]
fn voicings_never_panic_and_stay_bounded() {
    let spec: ChordSpec = "C7".parse().unwrap();
    let silly = [
        VoicingOptions { max_fret: 0, ..Default::default() },
        VoicingOptions { max_fret: 255, ..Default::default() },
        VoicingOptions { max_span: 0, ..Default::default() },
        VoicingOptions { max_span: 255, max_fret: 30, ..Default::default() },
        VoicingOptions { max_fingers: 0, ..Default::default() },
        VoicingOptions { max_fingers: 255, ..Default::default() },
        VoicingOptions { max_inner_mutes: 255, ..Default::default() },
        VoicingOptions { limit: 0, ..Default::default() },
        VoicingOptions { allow_thumb: true, ..Default::default() },
    ];
    for opts in &silly {
        let v = voicings(&spec, &GUITAR_STANDARD, opts);
        assert!(v.len() <= opts.limit);
        for x in &v {
            assert!(x.frets.iter().flatten().all(|&f| f <= opts.max_fret.max(1)));
        }
    }
    assert!(voicings(&spec, &GUITAR_STANDARD, &VoicingOptions { max_fret: 0, ..Default::default() }).iter().all(|v| v.position() == 0));
    // Odd tunings: empty, one string, all zeros, 12 strings, extreme values.
    assert!(voicings(&spec, &[], &VoicingOptions::default()).is_empty());
    assert!(voicings(&spec, &[60], &VoicingOptions::default()).is_empty(), "one string cannot hold a 7th chord");
    assert!(voicings(&spec, &DRUMS, &VoicingOptions::default()).is_empty());
    let _ = voicings(&spec, &[255, 255, 255, 255, 255, 255], &VoicingOptions::default());
    let start = Instant::now();
    let twelve = voicings(&spec, &TWELVE, &VoicingOptions { max_inner_mutes: 255, ..Default::default() });
    let took = start.elapsed();
    assert!(!twelve.is_empty());
    assert!(took < Duration::from_secs(if cfg!(debug_assertions) { 30 } else { 3 }), "12 strings took {took:?}");
    println!("12-string C7 with any inner mutes: {} voicings in {took:?}", twelve.len());
}

#[test]
fn performance_budget() {
    // Loose bounds that hold in debug builds too; the release numbers are
    // measured by `cargo run --release -p tg-chords --example bench`.
    let debug = cfg!(debug_assertions);
    let shape = [Some(0), Some(1), Some(0), Some(2), Some(3), None];
    let runs = 2000;
    let start = Instant::now();
    for _ in 0..runs {
        std::hint::black_box(name_frets(std::hint::black_box(&shape), &GUITAR_STANDARD, &NamingOptions::default()));
    }
    let per_name = start.elapsed() / runs;
    let mut worst = Duration::ZERO;
    for &kind in ChordKind::ALL {
        let spec = ChordSpec::new(NoteName::parse("F#").unwrap(), kind);
        let start = Instant::now();
        std::hint::black_box(voicings(&spec, &GUITAR_STANDARD, &VoicingOptions::default()));
        worst = worst.max(start.elapsed());
    }
    println!("name_frets {per_name:?} per call, worst voicings() {worst:?} (debug: {debug})");
    assert!(per_name < Duration::from_micros(if debug { 1000 } else { 100 }), "{per_name:?}");
    assert!(worst < Duration::from_millis(if debug { 400 } else { 20 }), "{worst:?}");
}
