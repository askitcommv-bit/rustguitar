//! Accuracy and behaviour of the full analysis pipeline on synthetic signals.
//! Run with `cargo test -p tg-tuner --test accuracy -- --nocapture` to see
//! the tables.

mod common;
use common::*;
use tg_tuner::{PitchState, Settings};

const GUITAR6: [u8; 6] = [64, 59, 55, 50, 45, 40];
const GUITAR8: [u8; 8] = [64, 59, 55, 50, 45, 40, 35, 30];
const BASS5: [u8; 5] = [43, 38, 33, 28, 23];
const BASS6: [u8; 6] = [48, 43, 38, 33, 28, 23];

fn header(title: &str) {
    println!("\n== {title}");
    println!(
        "{:>9} {:>5} {:>8} {:>9} {:>8} {:>8} {:>8} {:>7} {:>6}",
        "Hz", "note", "lock ms", "median¢", "max¢", "spread¢", "raw max¢", "refined", "note%"
    );
}

fn row(hz: f64, s: &Stats) {
    let note = (69.0 + 12.0 * (hz / 440.0).log2()).round() as u8;
    println!(
        "{:>9.2} {:>5} {:>8} {:>+9.3} {:>8.3} {:>8.3} {:>8.3} {:>6.0}% {:>5.0}%",
        hz,
        note_label(note),
        s.lock_time.map(|t| format!("{:.0}", t * 1000.0)).unwrap_or("-".into()),
        s.median_err,
        s.max_err,
        s.spread,
        s.raw_max_err,
        s.refined * 100.0,
        s.right_note * 100.0
    );
}

#[test]
fn pure_sines_27_to_1400_hz() {
    header("pure sines, -12 dBFS, settled window 0.7-1.5 s");
    let mut worst: f64 = 0.0;
    let mut worst_raw: f64 = 0.0;
    let mut hz = 27.5;
    while hz <= 1400.0 {
        let x = sine(hz, 1.5, 0.25);
        let r = analyze(&x, Settings::default(), &[]);
        let s = stats(&r, hz, 0.7, 1.5);
        row(hz, &s);
        assert!(s.right_note > 0.99, "{hz} Hz: wrong note");
        worst = worst.max(s.max_err);
        worst_raw = worst_raw.max(s.raw_max_err);
        hz *= 2f64.powf(5.0 / 12.0) * 1.003; // fourths, slightly detuned so we never sit on a note centre
    }
    println!("worst displayed error {worst:.3} cents, worst raw frame {worst_raw:.3} cents");
    assert!(worst < 0.5, "displayed error {worst} cents");
    assert!(worst_raw < 1.0, "raw frame error {worst_raw} cents");
}

#[test]
fn rich_harmonics_sawtooth_and_square() {
    header("sawtooth (all harmonics) and square (odd harmonics)");
    for (name, make) in [("saw", sawtooth as fn(f64, f64, f64) -> Vec<f32>), ("square", square)] {
        for hz in [30.87, 46.25, 82.41, 196.0, 440.0, 1046.5] {
            let x = make(hz, 1.5, 0.3);
            let s = stats(&analyze(&x, Settings::default(), &[]), hz, 0.7, 1.5);
            print!("{name:>6} ");
            row(hz, &s);
            assert!(s.right_note > 0.99, "{name} {hz} Hz wrong note");
            assert!(s.max_err < 1.0, "{name} {hz} Hz error {}", s.max_err);
        }
    }
}

#[test]
fn plucked_strings_detuned_plus_minus_3_cents() {
    header("plucked strings (2nd harmonic 1.5-4x the fundamental, decay, pick noise), ±3 cents");
    // Open strings of 6/7/8-string guitar and 4/5/6-string bass, ukulele.
    let notes = [23u8, 28, 30, 33, 35, 38, 40, 43, 45, 48, 50, 55, 59, 60, 64, 67, 69];
    let mut worst: f64 = 0.0;
    for (i, &n) in notes.iter().enumerate() {
        for detune_c in [-3.0, 3.0] {
            let hz = detune(midi_hz(n as f64), detune_c);
            let mut p = Pluck::new(hz);
            p.h2_gain = [1.5, 2.5, 4.0][i % 3];
            p.seed = i as u64 * 31 + 1;
            let x = p.render();
            let r = analyze(&x, Settings::default(), &[]);
            let s = stats(&r, hz, 0.7, 1.8);
            print!("h2x{:<3} ", p.h2_gain);
            row(hz, &s);
            assert!(s.right_note > 0.95, "{} {detune_c:+} c: wrong note ({:.0}%)", note_label(n), s.right_note * 100.0);
            // The displayed offset from the note must read the detuning.
            let shown: Vec<f32> =
                r.iter().filter(|(t, r)| *t > 0.7 && *t < 1.8 && r.state == PitchState::Active).map(|(_, r)| r.cents).collect();
            let mean = shown.iter().sum::<f32>() as f64 / shown.len() as f64;
            assert!((mean - detune_c).abs() < 0.5, "{} shows {mean:+.2} for {detune_c:+}", note_label(n));
            worst = worst.max(s.max_err);
        }
    }
    println!("worst displayed error {worst:.3} cents");
    assert!(worst < 1.0);
}

#[test]
fn inharmonic_bass_strings_refine_to_the_fundamental() {
    header("inharmonic strings (B = 1e-4 .. 4e-4): displayed vs. true fundamental");
    for (n, b) in [(23u8, 4e-4), (28, 3e-4), (33, 2e-4), (40, 1e-4)] {
        let hz = midi_hz(n as f64);
        let mut p = Pluck::new(hz);
        p.inharmonicity = b;
        p.h2_gain = 2.0;
        p.secs = 2.5;
        p.decay = 2.5;
        let r = analyze(&p.render(), Settings::default(), &[]);
        // Before the phase refinement takes over, the display shows the NSDF
        // period, which the stretched partials pull sharp.
        let early = stats(&r, hz, 0.15, 0.45);
        let late = stats(&r, hz, 1.0, 2.4);
        print!("B={b:.0e} 0.15-0.45s ");
        row(hz, &early);
        print!("B={b:.0e} 1.0-2.4s   ");
        row(hz, &late);
        assert!(late.refined > 0.9, "{} not refined", note_label(n));
        assert!(late.max_err < 0.5, "{} refined error {}", note_label(n), late.max_err);
    }
}

#[test]
fn thin_mic_low_strings_need_the_octave_guard() {
    header("thin mic (lows cut below 150 Hz, 24 dB/oct): chromatic vs. with targets");
    let mut chromatic_ok = 0;
    let cases: [(u8, &[u8]); 6] = [(23, &BASS5), (28, &BASS5), (33, &BASS6), (30, &GUITAR8), (35, &GUITAR8), (40, &GUITAR6)];
    for (n, tuning) in cases {
        let hz = midi_hz(n as f64);
        let mut p = Pluck::new(hz);
        p.h2_gain = 2.0;
        let mut x = p.render();
        thin_mic(&mut x, 150.0);
        let chroma = stats(&analyze(&x, Settings::default(), &[]), hz, 0.5, 1.8);
        let guarded = stats(&analyze(&x, Settings::default(), tuning), hz, 0.5, 1.8);
        print!("chromatic ");
        row(hz, &chroma);
        print!("targets   ");
        row(hz, &guarded);
        if chroma.right_note > 0.95 {
            chromatic_ok += 1;
        }
        assert!(guarded.right_note > 0.95, "{} with targets: {:.0}% right note", note_label(n), guarded.right_note * 100.0);
        assert!(guarded.max_err < 2.0, "{} with targets: error {}", note_label(n), guarded.max_err);
    }
    println!("chromatic mode got the octave right on {chromatic_ok}/{} thin-mic low strings", cases.len());
}

#[test]
fn sustained_note_in_noise_is_stable_within_2_cents() {
    header("sustained plucked note + white noise: needle stability (spread) over 0.7-1.8 s");
    for snr in [40.0, 30.0, 20.0] {
        for n in [28u8, 40, 52, 64] {
            let hz = detune(midi_hz(n as f64), 1.7);
            let mut p = Pluck::new(hz);
            p.decay = 3.0;
            let mut x = p.render();
            add_noise(&mut x, snr, n as u64);
            let s = stats(&analyze(&x, Settings::default(), &[]), hz, 0.7, 1.8);
            print!("SNR {snr:>2} dB ");
            row(hz, &s);
            assert!(s.right_note > 0.95, "{} at {snr} dB", note_label(n));
            assert!(s.spread < 2.0, "{} at {snr} dB: spread {}", note_label(n), s.spread);
            assert!(s.max_err < 1.5, "{} at {snr} dB: error {}", note_label(n), s.max_err);
        }
    }
}

#[test]
fn amp_sim_distortion_delay_reverb() {
    header("distortion (tanh x20) + 330 ms delay + reverb; string damped at 1.2 s");
    for n in [28u8, 33, 40, 45, 52, 59, 64] {
        let hz = detune(midi_hz(n as f64), -2.0);
        let mut p = Pluck::new(hz);
        p.secs = 1.4;
        p.stop_at = Some(1.2);
        p.glide_cents = 6.0;
        let x = amp_sim(&p.render(), 20.0, 4.5);
        let r = analyze(&x, Settings::default(), &[]);
        let s = stats(&r, hz, 0.5, 1.15);
        let silent_at = r.iter().rev().take_while(|(_, r)| r.state == PitchState::Silent).last().map(|(t, _)| *t).unwrap_or(f64::NAN);
        print!("silent at {silent_at:.2}s ");
        row(hz, &s);
        assert!(s.right_note > 0.95, "{}: wrong note during sustain", note_label(n));
        // Not a detector limit: the comb-filter reverb and the delay mix in
        // copies of the earlier (gliding) note, so the signal's own pitch
        // wobbles by about ±3 cents (visible in the raw per-frame values).
        assert!(s.max_err < 6.0, "{}: error {}", note_label(n), s.max_err);
        // The tail (delay repeats, reverb) may hold the note or go silent,
        // but must never show a different note.
        let wrong: Vec<_> = r.iter().filter(|(t, r)| *t > 0.3 && r.has_note() && r.note != n).map(|(t, r)| (*t, r.note)).collect();
        assert!(wrong.is_empty(), "{}: tail wandered to {wrong:?}", note_label(n));
        let last = r.last().unwrap().1;
        assert_eq!(last.state, PitchState::Silent, "{}: silent after the tail", note_label(n));
    }
}

#[test]
fn noise_and_silence_never_show_a_note() {
    let mut noise = Noise::new(99);
    let x: Vec<f32> = (0..FS as usize * 2).map(|_| (0.1 * noise.next()) as f32).collect();
    let r = analyze(&x, Settings::default(), &[]);
    let pitched = r.iter().filter(|(_, r)| r.has_note()).count();
    println!("\n== white noise at -25 dBFS: {pitched}/{} frames showed a note", r.len());
    assert_eq!(pitched, 0);
    let level = r.last().unwrap().1.level_db;
    assert!((level + 24.8).abs() < 1.0, "noise level {level}");

    let x = vec![0.0f32; FS as usize * 3];
    let r = analyze(&x, Settings::default(), &[]);
    assert!(r.iter().all(|(_, r)| !r.has_note()));
    assert_eq!(r.last().unwrap().1.level_db, -120.0);
    assert!(!r.iter().find(|(t, _)| *t > 1.0 && *t < 1.9).unwrap().1.digital_silence, "not before 2 s");
    assert!(r.last().unwrap().1.digital_silence, "digital zeros flagged after 2 s");
    assert!(r.last().unwrap().1.signal_seen, "the lead-in room noise was a signal");
    let mut a = tg_tuner::Analyzer::new(FS, Settings::default());
    a.push(&x, |_| {});
    assert!(a.reading().digital_silence && !a.reading().signal_seen, "never any signal: the privacy-hint case");
    println!("== digital silence: flagged after 2 s, level -120 dBFS");
}

#[test]
fn hold_then_silence_and_note_changes() {
    // E2 for 1 s, gap, A2 at 1.6 s.
    let mut a = Pluck::new(midi_hz(40.0));
    a.secs = 1.6;
    a.stop_at = Some(1.0);
    let mut x = a.render();
    let b = Pluck::new(midi_hz(45.0));
    x.extend(b.render());
    let settings = Settings { hold_ms: 300, ..Settings::default() };
    let r = analyze(&x, settings, &[]);
    let lock_e = r.iter().find(|(_, r)| r.state == PitchState::Active && r.note == 40).unwrap().0;
    let held = r.iter().find(|(t, r)| *t > 1.0 && r.state == PitchState::Held).unwrap().0;
    let silent = r.iter().find(|(t, r)| *t > held && r.state == PitchState::Silent).unwrap().0;
    let lock_a = r.iter().find(|(t, r)| *t > 1.6 && r.state == PitchState::Active && r.note == 45).unwrap().0;
    println!(
        "\n== timing: E2 locked after {:.0} ms; held at {:.0} ms after damping; silent {:.0} ms later (hold 300 ms); A2 locked {:.0} ms after its pluck",
        lock_e * 1000.0,
        (held - 1.0) * 1000.0,
        (silent - held) * 1000.0,
        (lock_a - 1.6) * 1000.0
    );
    assert!(lock_e < 0.2, "first lock {lock_e}");
    assert!(held - 1.0 < 0.25);
    assert!((silent - held - 0.3).abs() < 0.06);
    assert!(lock_a - 1.6 < 0.2);
    // Nothing but E2 and A2 ever shown.
    assert!(r.iter().all(|(_, r)| !r.has_note() || r.note == 40 || r.note == 45));
}

#[test]
fn reference_pitch_and_sample_rates() {
    for a4 in [415.0f32, 432.0, 466.0] {
        let x = sine(a4 as f64, 1.2, 0.3);
        let r = analyze(&x, Settings { reference_a4: a4, ..Settings::default() }, &[]);
        let last = r.last().unwrap().1;
        assert_eq!(last.note, 69, "A4 = {a4}");
        assert!(last.cents.abs() < 0.3, "A4 = {a4}: {} cents", last.cents);
    }
    println!("\n== other sample rates (sine, displayed error at 1.2 s)");
    for fs in [16000u32, 44100, 96000, 192000] {
        for hz in [30.87f64, 110.0, 1000.0] {
            let n = (1.3 * fs as f64) as usize;
            let x: Vec<f32> = (0..n).map(|i| (0.3 * (2.0 * std::f64::consts::PI * hz * i as f64 / fs as f64).sin()) as f32).collect();
            let mut a = tg_tuner::Analyzer::new(fs, Settings::default());
            a.push(&x, |_| {});
            let r = *a.reading();
            let err = cents(r.frequency as f64, hz);
            println!("{fs:>7} Hz  {hz:>8.2} Hz  {err:+.3} cents  refined={}", r.refined);
            assert!(err.abs() < 0.5, "{fs} Hz / {hz} Hz: {err}");
        }
    }
}
