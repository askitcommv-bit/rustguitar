//! Cross-module tests: every generated voicing must be named as the chord
//! it was generated for. These use the unfiltered generator, so they test
//! that recognition and generation agree, not the safety net in between.

use crate::kind::ChordKind;
use crate::pitch::{Accidentals, NoteName};
use crate::recognize::{NamingOptions, name_frets};
use crate::spec::ChordSpec;
use crate::voicing::{VoicingOptions, generate, recognized_as};
use tg_model::tuning::*;

fn tunings() -> Vec<(&'static str, &'static [u8])> {
    vec![
        ("standard", &GUITAR_STANDARD),
        ("drop D", &GUITAR_DROP_D),
        ("half step down", &GUITAR_HALF_STEP_DOWN),
        ("open G", &GUITAR_OPEN_G),
        ("DADGAD", &GUITAR_DADGAD),
        ("7-string", &GUITAR_7_STRING),
        ("8-string", &[64, 59, 55, 50, 45, 40, 35, 30]),
        ("bass 4", &BASS_4_STANDARD),
        ("bass 5", &BASS_5_STANDARD),
        ("ukulele", &UKULELE),
        ("banjo", &BANJO_5),
    ]
}

/// Debug builds check the slash chords on a few tunings only (the full
/// sweep is 2.4 million voicings); release builds, or `TG_CHORDS_EXHAUSTIVE=1`,
/// check everything.
fn exhaustive() -> bool {
    !cfg!(debug_assertions) || std::env::var_os("TG_CHORDS_EXHAUSTIVE").is_some()
}

fn show(frets: &[Option<u8>]) -> String {
    frets.iter().rev().map(|f| f.map_or("x".to_string(), |f| f.to_string())).collect::<Vec<_>>().join(" ")
}

/// On tunings with a real bass (everything but ukulele and banjo) every
/// root-position voicing the search finds must be named as its spec first.
#[test]
fn every_root_position_voicing_is_named_as_its_spec() {
    let opts = VoicingOptions::default();
    let mut checked = 0usize;
    let mut failures = Vec::new();
    let mut patterns = std::collections::BTreeMap::new();
    for (tname, tuning) in tunings().into_iter().filter(|(_, t)| !crate::is_reentrant(t)) {
        for pc in 0..12 {
            for &kind in ChordKind::ALL {
                let spec = ChordSpec::new(NoteName::spell(pc, Accidentals::Auto), kind);
                for v in generate(&spec, tuning, &opts, false) {
                    checked += 1;
                    if !recognized_as(&spec, &v.frets, tuning) {
                        let got = name_frets(&v.frets, tuning, &NamingOptions::default());
                        failures.push(format!("{tname}: {spec} {} named {:?}", show(&v.frets), got.first().map(|c| c.spec.to_string())));
                        let pattern = format!("{kind:?} -> {:?}", got.first().map(|c| (c.spec.kind, c.spec.bass.is_some())));
                        *patterns.entry(pattern).or_insert(0usize) += 1;
                    }
                }
            }
        }
    }
    println!("checked {checked} root-position voicings");
    for (p, n) in &patterns {
        println!("  {n:>6}  {p}");
    }
    assert!(checked > 100_000, "the search should find many voicings, found {checked}");
    assert!(patterns.is_empty() == failures.is_empty());
    assert!(
        failures.is_empty(),
        "{} of {checked} misnamed, first ones:\n{}",
        failures.len(),
        failures[..failures.len().min(30)].join("\n")
    );
}

/// Re-entrant tunings have no real bass, so inversions of symmetric or
/// related chords share their notes (Caug = Eaug, C6 = Am7 on a ukulele).
/// The search may find such shapes; the spec must still be among the
/// readings, and [`crate::voicings`] keeps only the ones named as the spec.
#[test]
fn reentrant_voicings_list_their_spec_and_public_ones_are_exact() {
    let opts = VoicingOptions::default();
    let (mut checked, mut ambiguous, mut kept) = (0usize, 0usize, 0usize);
    for (tname, tuning) in tunings().into_iter().filter(|(_, t)| crate::is_reentrant(t)) {
        for pc in 0..12 {
            for &kind in ChordKind::ALL {
                let spec = ChordSpec::new(NoteName::spell(pc, Accidentals::Auto), kind);
                for v in generate(&spec, tuning, &opts, false) {
                    checked += 1;
                    let all = name_frets(&v.frets, tuning, &NamingOptions { max_candidates: 99, ..Default::default() });
                    assert!(all.iter().any(|c| c.spec.same_chord(&spec)), "{tname}: {spec} {} not listed", show(&v.frets));
                    if !all[0].spec.same_chord(&spec) {
                        ambiguous += 1;
                    }
                }
                for v in crate::voicings(&spec, tuning, &opts) {
                    kept += 1;
                    let top = &name_frets(&v.frets, tuning, &NamingOptions::default())[0];
                    assert!(top.spec.same_chord(&spec), "{tname}: {spec} {} named {}", show(&v.frets), top.spec);
                }
            }
        }
    }
    println!("re-entrant: {checked} voicings found, {ambiguous} ambiguous (dropped by voicings()), {kept} returned, all exact");
}

#[test]
fn every_slash_voicing_lists_its_spec() {
    let opts = VoicingOptions::default();
    let mut checked = 0usize;
    let mut top1 = 0usize;
    let mut failures = Vec::new();
    let quick = ["standard", "drop D", "bass 4", "ukulele"];
    for (tname, tuning) in tunings().into_iter().filter(|(n, _)| exhaustive() || quick.contains(n)) {
        for pc in 0..12 {
            for &kind in ChordKind::ALL {
                let root = NoteName::spell(pc, Accidentals::Auto);
                // Every inversion plus one foreign bass a whole step up (C/D).
                let mut basses: Vec<u8> = kind.tones().iter().skip(1).map(|t| (pc + t.interval.semitones) % 12).collect();
                basses.push((pc + 2) % 12);
                basses.sort_unstable();
                basses.dedup();
                for b in basses {
                    let spec = ChordSpec::new(root, kind).with_bass(NoteName::spell(b, Accidentals::Auto));
                    for v in generate(&spec, tuning, &opts, false) {
                        checked += 1;
                        if !recognized_as(&spec, &v.frets, tuning) {
                            failures.push(format!("{tname}: {spec} {}", show(&v.frets)));
                        }
                        let named = name_frets(&v.frets, tuning, &NamingOptions { max_candidates: 1, ..Default::default() });
                        if named.first().is_some_and(|c| c.spec.same_chord(&spec)) {
                            top1 += 1;
                        }
                    }
                }
            }
        }
    }
    println!("checked {checked} slash voicings, {top1} named exactly as their spec first");
    assert!(failures.is_empty(), "{} of {checked} not listed:\n{}", failures.len(), failures[..failures.len().min(30)].join("\n"));
}

#[test]
fn every_chord_type_has_voicings_on_guitar() {
    let mut missing = Vec::new();
    for pc in 0..12 {
        for &kind in ChordKind::ALL {
            let spec = ChordSpec::new(NoteName::spell(pc, Accidentals::Auto), kind);
            if crate::voicings(&spec, &GUITAR_STANDARD, &VoicingOptions::default()).is_empty() {
                missing.push(spec.to_string());
            }
        }
    }
    assert!(missing.is_empty(), "no voicings for {missing:?}");
}

#[test]
fn candidate_names_parse_back() {
    // Whatever recognition names, the parser must read back as the same chord.
    let shapes: &[&[Option<u8>]] = &[
        &[Some(0), Some(1), Some(0), Some(2), Some(3), None],
        &[Some(2), Some(3), Some(2), Some(0), None, Some(2)],
        &[None, Some(3), Some(2), Some(3), Some(2), None],
    ];
    for frets in shapes {
        for key in -7..=7 {
            for c in name_frets(frets, &GUITAR_STANDARD, &NamingOptions { max_candidates: 20, ..NamingOptions::for_key(key) }) {
                for style in [crate::Style::Ascii, crate::Style::Unicode] {
                    let text = c.spec.name(style);
                    assert_eq!(ChordSpec::parse(&text), Ok(c.spec), "{text}");
                }
            }
        }
    }
}
