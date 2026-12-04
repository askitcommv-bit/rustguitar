//! Objective measurements, CPU benchmark and listening files for tg-stretch.
//!
//! `cargo run --release -p tg-stretch --example measure -- <metrics|listen|cpu|transport|all> [mix.wav]`
//!
//! * `metrics`: pitch (cents), amplitude warble, transient smear/pre-echo
//!   and alignment on a click train, stereo correlation/balance and
//!   1/3-octave colouration, for tg-stretch and the references (ffmpeg
//!   rubberband, sox tempo, ffmpeg atempo) at 0.5x, 0.7x, 0.85x.
//! * `listen`: 16-bit WAVs of every material x speed x engine in the scratch
//!   folder.
//! * `cpu`: real-time cost per second of 48 kHz stereo audio.
//! * `transport`: loop wraps, speed-trainer steps and a slider return to
//!   1.0, rendered like the app would drive it.

mod support;

use std::path::{Path, PathBuf};
use std::time::Instant;
use support::*;
use tg_stretch::{Cue, Source, Stretcher, Tuning};

const SPEEDS: [f64; 3] = [0.5, 0.7, 0.85];

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let what = args.get(1).map(String::as_str).unwrap_or("all");
    let mix = args.get(2).map(PathBuf::from).unwrap_or_else(|| scratch_dir().join("demo-stems").join("mix.wav"));
    std::fs::create_dir_all(scratch_dir()).unwrap();
    match what {
        "metrics" => metrics(&mix),
        "listen" => listen(&mix),
        "cpu" => cpu(&mix),
        "transport" => transport(),
        "tuning" => tuning(),
        _ => {
            metrics(&mix);
            cpu(&mix);
            listen(&mix);
            transport();
        }
    }
}

fn demo_excerpt(mix: &Path, from: f64, len: f64) -> Option<Audio> {
    if !mix.exists() {
        eprintln!("(no {} - render it with tg-player's export_stems example)", mix.display());
        return None;
    }
    let a = read_wav(mix);
    let s = (from * SR as f64) as usize;
    Some(a.slice(s, s + (len * SR as f64) as usize))
}

fn engines() -> [Engine; 6] {
    [Engine::Tg, Engine::TgNoLock, Engine::TgNoPhaseLock, Engine::Rubberband, Engine::Sox, Engine::Atempo]
}

fn metrics(mix: &Path) {
    let tmp = scratch_dir().join("tmp");
    println!("\n=== Pitch (cents error per partial) and warble (std-dev of 10 ms RMS, dB) ===");
    let sine = sines(&[440.0], 0.5, 4.0);
    let chord_f = [220.0, 277.18, 329.63, 440.0];
    let chord = sines(&chord_f, 0.15, 4.0);
    println!("{:<15} {:>5} | {:>8} | {:>28} | {:>7} {:>7}", "engine", "speed", "sine", "chord partials", "w.sine", "w.chord");
    let (ss, cs) = (source_of(&sine), source_of(&chord));
    println!(
        "{:<15} {:>5} | {:>+8.3} | {:>28} | {:>7.3} {:>7.3}",
        "source",
        "1.00",
        cents(peak_freq(&sine.mono(), 440.0), 440.0),
        chord_f.iter().map(|&f| format!("{:+.2}", cents(peak_freq(&chord.mono(), f), f))).collect::<Vec<_>>().join(" "),
        warble_db(&sine.mono()),
        warble_db(&chord.mono())
    );
    for speed in SPEEDS {
        for e in engines() {
            let (Some(a), Some(b)) = (stretch(e, &sine, &ss, speed, &tmp), stretch(e, &chord, &cs, speed, &tmp)) else { continue };
            let (am, bm) = (a.mono(), b.mono());
            println!(
                "{:<15} {:>5.2} | {:>+8.3} | {:>28} | {:>7.3} {:>7.3}",
                e.name(),
                speed,
                cents(peak_freq(&am, 440.0), 440.0),
                chord_f.iter().map(|&f| format!("{:+.2}", cents(peak_freq(&bm, f), f))).collect::<Vec<_>>().join(" "),
                warble_db(&am),
                warble_db(&bm)
            );
        }
    }

    println!("\n=== Transients: click train every 250 ms over a quiet chord ===");
    println!("spread = energy outside [-1, +4] ms of each click vs inside (dB, lower = sharper)");
    println!("pre = pre-echo energy in the 40 ms before each click vs the click (dB, lower = better)");
    println!("align = click onset vs its exact score time (ms); duration = output length vs exact");
    let period = 0.25;
    let ck = clicks(period, 6.0);
    let csrc = source_of(&ck);
    println!("detected onsets in the click source: {} (expected {})", csrc.onsets().len(), click_times(period, 6.0).len());
    let st = click_stats(&ck.mono(), &click_times(period, 6.0).iter().map(|&t| t as f64).collect::<Vec<_>>(), period * SR as f64);
    println!("{:<15} {:>5} | {:>8} {:>8} | {:>9} {:>9} | {:>9}", "engine", "speed", "spread", "pre", "align avg", "align max", "duration");
    println!(
        "{:<15} {:>5} | {:>8.1} {:>8.1} | {:>9.2} {:>9.2} | {:>9}",
        "source", "1.00", st.spread_db, st.pre_db, st.align_mean_ms, st.align_max_ms, "-"
    );
    for speed in SPEEDS {
        for e in engines() {
            let Some(out) = stretch(e, &ck, &csrc, speed, &tmp) else { continue };
            let exp: Vec<f64> = click_times(period, 6.0).iter().map(|&t| t as f64 / speed).collect();
            let st = click_stats(&out.mono(), &exp, period / speed * SR as f64);
            let want = ck.frames() as f64 / speed;
            println!(
                "{:<15} {:>5.2} | {:>8.1} {:>8.1} | {:>9.2} {:>9.2} | {:>+8.1}ms",
                e.name(),
                speed,
                st.spread_db,
                st.pre_db,
                st.align_mean_ms,
                st.align_max_ms,
                (out.frames() as f64 - want) / SR as f64 * 1000.0
            );
        }
    }

    println!("\n=== Stereo image and colouration ===");
    println!("corr = L/R correlation, bal = L/R level (dB), colour = mean |1/3-octave level change| (dB)");
    let mut sets: Vec<(&str, Audio)> = Vec::new();
    let band = band(10.0);
    sets.push(("band", band));
    sets.push(("pad", pad(8.0).normalize(-1.0)));
    if let Some(d) = demo_excerpt(mix, 4.0, 20.0) {
        sets.push(("demo", d));
    }
    for (name, a) in &sets {
        let src = source_of(a);
        let (c0, b0) = stereo_stats(a);
        let spec0 = third_octaves(&a.mono());
        println!("{name}: source corr {c0:.3} bal {b0:+.2} dB");
        println!("  {:<15} {:>5} | {:>6} {:>7} | {:>6}", "engine", "speed", "corr", "bal", "colour");
        for speed in SPEEDS {
            for e in engines() {
                let Some(out) = stretch(e, a, &src, speed, &tmp) else { continue };
                let (c, b) = stereo_stats(&out);
                let col = coloration(&spec0, &third_octaves(&out.mono()));
                println!("  {:<15} {:>5.2} | {:>6.3} {:>+7.2} | {:>6.2}", e.name(), speed, c, b, col);
            }
        }
    }
}

/// Compare internal configurations on stationarity (held chord), the
/// click train and CPU: the evidence for the defaults.
fn tuning() {
    let variants: Vec<(&str, Tuning)> = vec![
        ("default 85ms/8", Tuning::default()),
        ("overlap 4", Tuning { overlap: 4, ..Tuning::default() }),
        ("overlap 16", Tuning { overlap: 16, ..Tuning::default() }),
        ("window 43ms", Tuning { window_ms: 43.0, ..Tuning::default() }),
        ("window 170ms", Tuning { window_ms: 170.0, ..Tuning::default() }),
        ("no phase lock", Tuning { phase_lock: false, ..Tuning::default() }),
        ("no transient lock", Tuning { transient_lock: false, ..Tuning::default() }),
    ];
    let chord = held_chord(6.0);
    let csrc = source_of(&chord);
    let ck = clicks(0.25, 6.0);
    let ksrc = source_of(&ck);
    let v = voice(6.0).normalize(-1.0);
    let vsrc = source_of(&v);
    println!(
        "
=== Tuning: modulation = band-level std-dev on a held chord (dB, lower = steadier) ==="
    );
    println!("source: chord {:.3} dB, voice {:.3} dB", modulation_db(&chord.mono()), modulation_db(&v.mono()));
    println!("{:<18} {:>5} | {:>7} {:>7} | {:>7} {:>7} | {:>8}", "variant", "speed", "chord", "voice", "spread", "pre", "ms/s cpu");
    for speed in SPEEDS {
        for (name, t) in &variants {
            let out = stretch_tg(&csrc, speed, (chord.frames() as f64 / speed) as usize, 256, *t);
            let vo = stretch_tg(&vsrc, speed, (v.frames() as f64 / speed) as usize, 256, *t);
            let t0 = Instant::now();
            let ko = stretch_tg(&ksrc, speed, (ck.frames() as f64 / speed) as usize, 256, *t);
            let cpu = t0.elapsed().as_secs_f64() * 1000.0 / (ck.frames() as f64 / speed / SR as f64);
            let exp: Vec<f64> = click_times(0.25, 6.0).iter().map(|&x| x as f64 / speed).collect();
            let st = click_stats(&ko.mono(), &exp, 0.25 / speed * SR as f64);
            println!(
                "{:<18} {:>5.2} | {:>7.3} {:>7.3} | {:>7.1} {:>7.1} | {:>8.2}",
                name,
                speed,
                modulation_db(&out.mono()),
                modulation_db(&vo.mono()),
                st.spread_db,
                st.pre_db,
                cpu
            );
        }
    }
    let tmp = scratch_dir().join("tmp");
    println!("references (held chord / voice modulation):");
    for speed in SPEEDS {
        for e in [Engine::Rubberband, Engine::Sox, Engine::Atempo] {
            if let (Some(a), Some(b)) = (stretch(e, &chord, &csrc, speed, &tmp), stretch(e, &v, &vsrc, speed, &tmp)) {
                println!("{:<18} {:>5.2} | {:>7.3} {:>7.3}", e.name(), speed, modulation_db(&a.mono()), modulation_db(&b.mono()));
            }
        }
    }
}

fn band(seconds: f64) -> Audio {
    let (d, p, k, v) = (drums(seconds), pad(seconds), pluck(seconds), voice(seconds));
    mix(&[(&d, 0.75), (&p, 0.3), (&k, 0.55), (&v, 0.5)]).normalize(-1.0)
}

fn listen(mix: &Path) {
    let dir = scratch_dir();
    let tmp = dir.join("tmp");
    let mut sets: Vec<(&str, Audio)> = Vec::new();
    if let Some(d) = demo_excerpt(mix, 4.0, 20.0) {
        sets.push(("demo", d));
    }
    sets.push(("band", band(10.0)));
    sets.push(("drums", drums(8.0).normalize(-1.0)));
    sets.push(("pad", pad(8.0).normalize(-1.0)));
    sets.push(("pluck", pluck(8.0).normalize(-1.0)));
    sets.push(("voice", voice(8.0).normalize(-1.0)));
    for (name, a) in &sets {
        write_wav(&dir.join(format!("{name}-orig.wav")), a);
        let src = source_of(a);
        for speed in SPEEDS {
            for e in [Engine::Tg, Engine::Rubberband, Engine::Sox, Engine::Atempo] {
                if let Some(out) = stretch(e, a, &src, speed, &tmp) {
                    write_wav(&dir.join(format!("{name}-{speed:.2}-{}.wav", e.name())), &out);
                }
            }
        }
        println!("wrote {name}");
    }
    let _ = std::fs::remove_dir_all(&tmp);
    println!("listening files in {}", dir.display());
}

/// A practice session as the app drives it: 256-frame blocks, a 2-bar loop
/// with the speed trainer raising the speed every 2 passes (0.6 → 1.0),
/// then the speed slider dragged from 0.7 back to 1.0 while playing, a seek,
/// a pause and a resume.
fn transport() {
    let a = band(10.0);
    let src = source_of(&a);
    let mut s = Stretcher::new(SR);
    let block = 256;
    let (mut l, mut r) = (vec![0.0f32; block], vec![0.0f32; block]);
    let mut out = Vec::new();
    let mut emit = |s: &mut Stretcher, cue: Option<Cue>, out: &mut Vec<f32>| {
        s.process(&src, cue, &mut l, &mut r);
        for i in 0..block {
            out.push(l[i]);
            out.push(r[i]);
        }
    };
    let (loop_a, loop_b) = (1.2 * SR as f64, 3.6 * SR as f64);
    let mut pos = loop_a;
    let mut speed = 0.6;
    let mut passes = 0;
    while speed <= 1.0 + 1e-9 {
        emit(&mut s, Some(Cue { position: pos, speed }), &mut out);
        pos += block as f64 * speed;
        if pos >= loop_b {
            pos = loop_a + (pos - loop_b);
            passes += 1;
            if passes % 2 == 0 {
                speed = ((speed + 0.1) * 10.0f64).round() / 10.0;
            }
        }
    }
    // free play at 0.7, then drag the slider up to 1.0 over 1 s
    speed = 0.7;
    for i in 0..(5.0 * SR as f64 / block as f64) as usize {
        let t = i as f64 * block as f64 / SR as f64;
        if t > 2.0 {
            speed = (0.7 + 0.3 * (t - 2.0)).min(1.0);
        }
        emit(&mut s, Some(Cue { position: pos, speed }), &mut out);
        pos += block as f64 * speed;
    }
    // seek back, play 1 s, pause 0.5 s, resume
    pos = 0.5 * SR as f64;
    for _ in 0..(SR as usize / block) {
        emit(&mut s, Some(Cue { position: pos, speed: 0.8 }), &mut out);
        pos += block as f64 * 0.8;
    }
    for _ in 0..(SR as usize / 2 / block) {
        emit(&mut s, None, &mut out);
    }
    for _ in 0..(2 * SR as usize / block) {
        emit(&mut s, Some(Cue { position: pos, speed: 0.8 }), &mut out);
        pos += block as f64 * 0.8;
    }
    let path = scratch_dir().join("band-transport-tg.wav");
    write_wav(&path, &Audio { data: out });
    println!("wrote {}", path.display());
}

fn cpu(mix: &Path) {
    println!("\n=== CPU (release, one thread, 256-frame blocks, 48 kHz stereo) ===");
    let a = demo_excerpt(mix, 0.0, 40.0).unwrap_or_else(|| band(40.0));
    let t0 = Instant::now();
    let src = source_of(&a);
    println!(
        "Source::new (onset analysis) on {:.1} s of audio: {:.1} ms ({} onsets)",
        a.frames() as f64 / SR as f64,
        t0.elapsed().as_secs_f64() * 1000.0,
        src.onsets().len()
    );
    let audio_secs = 30.0;
    let frames = (audio_secs * SR as f64) as usize;
    println!("{:<8} | {:>22} | {:>12}", "speed", "ms per audio second", "% of a core");
    for speed in [0.25, 0.5, 0.7, 0.85, 1.0, 1.25, 1.5] {
        let mut runs = Vec::new();
        for _ in 0..5 {
            runs.push(run_tracks(&src, speed, frames, 1));
        }
        report(&format!("{speed:.2}x"), &runs, audio_secs);
    }
    let mut runs = Vec::new();
    for _ in 0..3 {
        runs.push(run_tracks(&src, 0.7, frames, 4));
    }
    report("4 tracks @0.70x", &runs, audio_secs);

    // Worst single callback: 256-frame blocks (5.33 ms of audio) at 0.7x
    // with a seek every 40 blocks (each seek pre-rolls a new voice).
    let mut s = Stretcher::new(SR);
    let (mut l, mut r) = (vec![0.0f32; 256], vec![0.0f32; 256]);
    let mut times = Vec::new();
    let mut pos = 0.0;
    for b in 0..20_000 {
        if b % 40 == 39 {
            pos = (pos * 1.37 + 77_777.0) % (src.frames() as f64 - 1.0);
        }
        let t0 = Instant::now();
        s.process(&src, Some(Cue { position: pos, speed: 0.7 }), &mut l, &mut r);
        times.push(t0.elapsed().as_secs_f64() * 1e6);
        pos += 256.0 * 0.7;
    }
    times.sort_by(f64::total_cmp);
    let pct = |p: f64| times[((times.len() - 1) as f64 * p) as usize];
    println!(
        "per 256-frame callback (5333 us budget) with a seek every 40 blocks: median {:.0} us, p99 {:.0} us, p99.9 {:.0} us, max {:.0} us",
        pct(0.5),
        pct(0.99),
        pct(0.999),
        times[times.len() - 1]
    );
}

fn run_tracks(src: &Source, speed: f64, frames: usize, tracks: usize) -> f64 {
    let block = 256;
    let mut st: Vec<Stretcher> = (0..tracks).map(|_| Stretcher::with_tuning(SR, Tuning::default())).collect();
    let (mut l, mut r) = (vec![0.0f32; block], vec![0.0f32; block]);
    let mut sink = 0.0f32;
    let t0 = Instant::now();
    let mut t = 0;
    while t < frames {
        for (k, s) in st.iter_mut().enumerate() {
            let pos = (t as f64 * speed + k as f64 * 12345.0) % (src.frames() as f64 - 1.0);
            s.process(src, Some(Cue { position: pos, speed }), &mut l, &mut r);
            sink += l[7] + r[100];
        }
        t += block;
    }
    let dt = t0.elapsed().as_secs_f64();
    std::hint::black_box(sink);
    dt
}

fn report(label: &str, runs: &[f64], audio_secs: f64) {
    let ms: Vec<f64> = runs.iter().map(|d| d / audio_secs * 1000.0).collect();
    let (lo, hi) = (ms.iter().cloned().fold(f64::MAX, f64::min), ms.iter().cloned().fold(0.0, f64::max));
    println!("{label:<8} | {:>9.2} .. {:>9.2} | {:>5.2} .. {:>5.2}", lo, hi, lo / 10.0, hi / 10.0);
}
