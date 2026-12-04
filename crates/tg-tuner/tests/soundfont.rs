//! Real sampled instruments: guitar and bass notes rendered from the bundled
//! General MIDI SoundFont (recorded strings with their real attack, harmonic
//! balance and decay). These samples carry their own tuning errors (sample
//! root-pitch corrections of a few cents), so this suite checks what does
//! not depend on that: the right note and octave, lock time, and how steady
//! the needle is. The offset is printed for information.
//!
//! Skipped (with a message) when `soundfont/MagicSFver2.sf2` is missing.

mod common;
use common::*;
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};
use std::path::PathBuf;
use std::sync::Arc;
use tg_tuner::{PitchState, Settings};

fn soundfont() -> Option<Arc<SoundFont>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../soundfont/MagicSFver2.sf2");
    let file = std::fs::File::open(&path).ok()?;
    let mut reader = std::io::BufReader::new(file);
    Some(Arc::new(SoundFont::new(&mut reader).ok()?))
}

/// Render one note: `program` (GM, 0-based), held for `hold` seconds, then
/// `tail` seconds of release.
fn render(sf: &Arc<SoundFont>, program: i32, key: i32, hold: f64, tail: f64, effects: bool) -> Vec<f32> {
    let mut settings = SynthesizerSettings::new(FS as i32);
    settings.enable_reverb_and_chorus = effects;
    let mut synth = Synthesizer::new(sf, &settings).expect("synth");
    synth.process_midi_message(0, 0xC0, program, 0);
    synth.note_on(0, key, 100);
    let mut out = Vec::new();
    let block = 480;
    let (mut l, mut r) = (vec![0.0f32; block], vec![0.0f32; block]);
    let total = ((hold + tail) * FS as f64) as usize;
    let mut done = 0;
    let mut released = false;
    while done < total {
        if !released && done as f64 >= hold * FS as f64 {
            synth.note_off(0, key);
            released = true;
        }
        synth.render(&mut l, &mut r);
        out.extend(l.iter().zip(&r).map(|(a, b)| 0.5 * (a + b)));
        done += block;
    }
    out
}

/// Spread of the raw per-frame pitch and the largest step of the displayed
/// value between consecutive active readings, and the needle's jitter: how
/// many times it reverses direction by more than 0.5 cent (a needle that
/// follows a slow drift or one glide has 0-2; a nervous one has many).
fn motion(r: &[(f64, tg_tuner::Reading)], from: f64, to: f64) -> (f64, f64, usize) {
    let active: Vec<&tg_tuner::Reading> =
        r.iter().filter(|(t, x)| *t >= from && *t <= to && x.state == PitchState::Active).map(|(_, x)| x).collect();
    let raw: Vec<f64> = active.iter().filter_map(|x| x.cents_raw.map(|c| c as f64)).collect();
    let spread = raw.iter().cloned().fold(f64::MIN, f64::max) - raw.iter().cloned().fold(f64::MAX, f64::min);
    let needle: Vec<f64> = active.iter().map(|x| x.midi as f64 * 100.0).collect();
    let step = needle.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
    // Count reversals with hysteresis: track the last extreme, flip when the
    // needle has moved back from it by more than 0.5 cent.
    let mut reversals = 0;
    if let Some(&first) = needle.first() {
        let (mut ext, mut dir) = (first, 0i8);
        for &v in &needle[1..] {
            match dir {
                1 if v > ext => ext = v,
                -1 if v < ext => ext = v,
                1 | -1 if (v - ext).abs() > 0.5 => {
                    reversals += 1;
                    dir = -dir;
                    ext = v;
                }
                0 if (v - ext).abs() > 0.5 => {
                    dir = if v > ext { 1 } else { -1 };
                    ext = v;
                }
                _ => {}
            }
        }
    }
    (spread.max(0.0), step, reversals)
}

fn check(failures: &mut Vec<String>, ok: bool, msg: String) {
    if !ok {
        failures.push(msg);
    }
}

struct Case {
    name: &'static str,
    program: i32,
    keys: &'static [u8],
    tuning: &'static [u8],
}

const CASES: &[Case] = &[
    Case { name: "Nylon guitar", program: 24, keys: &[64, 59, 55, 50, 45, 40], tuning: &[64, 59, 55, 50, 45, 40] },
    Case { name: "Steel guitar", program: 25, keys: &[64, 59, 55, 50, 45, 40, 35, 30], tuning: &[64, 59, 55, 50, 45, 40, 35, 30] },
    Case { name: "Clean electric", program: 27, keys: &[64, 59, 55, 50, 45, 40], tuning: &[64, 59, 55, 50, 45, 40] },
    Case { name: "Overdriven gtr", program: 29, keys: &[64, 59, 55, 50, 45, 40], tuning: &[64, 59, 55, 50, 45, 40] },
    Case { name: "Distortion gtr", program: 30, keys: &[64, 59, 55, 50, 45, 40, 35], tuning: &[64, 59, 55, 50, 45, 40, 35] },
    Case { name: "Finger bass", program: 33, keys: &[48, 43, 38, 33, 28, 23], tuning: &[48, 43, 38, 33, 28, 23] },
    // This SoundFont maps no sample to B0 for the picked bass (silent), so it stops at E1.
    Case { name: "Picked bass", program: 34, keys: &[43, 38, 33, 28], tuning: &[43, 38, 33, 28, 23] },
    Case { name: "Acoustic bass", program: 32, keys: &[43, 38, 33, 28], tuning: &[43, 38, 33, 28] },
];

#[test]
fn sampled_guitars_and_basses() {
    let Some(sf) = soundfont() else {
        println!("soundfont/MagicSFver2.sf2 not found; skipping");
        return;
    };
    println!("\n== SoundFont instruments (no effects): chromatic / with the track's tuning as targets");
    println!("(raw = spread of the per-frame pitch, i.e. the sample's own wobble; needle = spread of the displayed value;");
    println!(" step = largest needle move between two readings; rev = needle reversals > 0.5 cent, i.e. jitter)");
    println!(
        "{:<15} {:>5} {:>8} {:>9} {:>9} {:>8} {:>8} {:>4} {:>7} {:>9} {:>9}",
        "instrument", "note", "lock ms", "offset¢", "raw sprd", "needle", "step¢", "rev", "refined", "note% chr", "note% tgt"
    );
    let mut total = 0;
    let mut chroma_ok = 0;
    let mut target_ok = 0;
    let mut failures = Vec::new();
    for case in CASES {
        for &key in case.keys {
            let x = render(&sf, case.program, key as i32, 1.6, 0.4, false);
            let hz = midi_hz(key as f64);
            let chroma = analyze(&x, Settings::default(), &[]);
            let target = analyze(&x, Settings::default(), case.tuning);
            let sc = stats(&chroma, hz, 0.4, 1.5);
            let st = stats(&target, hz, 0.4, 1.5);
            let (raw_spread, max_step, reversals) = motion(&target, 0.4, 1.5);
            println!(
                "{:<15} {:>5} {:>8} {:>+9.2} {:>9.2} {:>8.2} {:>8.2} {:>4} {:>6.0}% {:>8.0}% {:>8.0}%",
                case.name,
                note_label(key),
                st.lock_time.map(|t| format!("{:.0}", t * 1000.0)).unwrap_or("-".into()),
                st.median_err,
                raw_spread,
                st.spread,
                max_step,
                reversals,
                st.refined * 100.0,
                sc.right_note * 100.0,
                st.right_note * 100.0
            );
            total += 1;
            chroma_ok += (sc.right_note > 0.95) as usize;
            target_ok += (st.right_note > 0.95) as usize;
            check(
                &mut failures,
                st.right_note > 0.95,
                format!("{} {}: right note only {:.0}% with targets", case.name, note_label(key), st.right_note * 100.0),
            );
            // The samples' own pitch moves (stereo layers, loop points, layer
            // crossfades), so the needle may follow it, but calmly: no
            // back-and-forth jitter and no jumps.
            check(&mut failures, reversals <= 4, format!("{} {}: needle reversed {reversals} times", case.name, note_label(key)));
            check(
                &mut failures,
                max_step < 6.0,
                format!("{} {}: needle jumps {:.2} cents per frame", case.name, note_label(key), max_step),
            );
            check(
                &mut failures,
                st.lock_time.is_some_and(|t| t < 0.4),
                format!("{} {}: lock {:?}", case.name, note_label(key), st.lock_time),
            );
            // After the release the reading must go Held/Silent, never jump.
            let wrong = target.iter().filter(|(t, r)| *t > 0.3 && r.has_note() && r.note != key).count();
            check(&mut failures, wrong == 0, format!("{} {}: showed another note", case.name, note_label(key)));
        }
    }
    println!("right note: chromatic {chroma_ok}/{total}, with targets {target_ok}/{total}");
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn sampled_guitar_with_synth_reverb_and_chorus() {
    let Some(sf) = soundfont() else {
        println!("soundfont/MagicSFver2.sf2 not found; skipping");
        return;
    };
    println!("\n== SoundFont with reverb + chorus on, 1.5 s release tail");
    for (program, key) in [(27, 40u8), (29, 45), (33, 28), (25, 64)] {
        let x = render(&sf, program, key as i32, 1.2, 1.5, true);
        let hz = midi_hz(key as f64);
        let r = analyze(&x, Settings::default(), &[]);
        let s = stats(&r, hz, 0.4, 1.1);
        let end = r.iter().filter(|(t, r)| *t > 1.2 && r.state == PitchState::Active).map(|(t, _)| *t).fold(1.2, f64::max);
        println!(
            "program {program:>2} {:>4}: offset {:+.2}¢ spread {:.2}¢ note {:.0}%  last live reading {:.2} s after release",
            note_label(key),
            s.median_err,
            s.spread,
            s.right_note * 100.0,
            end - 1.2
        );
        assert!(s.right_note > 0.95);
        let wrong = r.iter().filter(|(t, r)| *t > 0.3 && r.has_note() && r.note != key).count();
        assert_eq!(wrong, 0, "program {program} {}: tail wandered", note_label(key));
    }
}
