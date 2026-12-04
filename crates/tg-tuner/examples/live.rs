//! Live tuner in the terminal, for manual testing with a real instrument.
//!
//! ```text
//! cargo run -p tg-tuner --example live --release
//! cargo run -p tg-tuner --example live --release -- --list
//! cargo run -p tg-tuner --example live --release -- --device "Line (2- ToneX One)" --channel 1
//! cargo run -p tg-tuner --example live --release -- --tuning bass5 --a4 442 --seconds 30
//! ```
//!
//! Options: `--list`, `--device <id or name>`, `--channel <1-based | mix>`,
//! `--tuning guitar|guitar7|guitar8|bass4|bass5|bass6|ukulele|none`,
//! `--a4 <Hz>`, `--seconds <n>` (default: run until Ctrl+C), `--log` (one line
//! every 250 ms instead of a live line, with gate/state details), `--bench`
//! (no audio device: time the analysis pipeline on a synthetic note; use
//! `--release` for meaningful numbers).

use std::io::Write;
use std::time::{Duration, Instant};
use tg_tuner::{Channel, Input, PitchState, Settings, Status, Tuner, list_input_devices, match_string, note_name, note_octave};

fn tuning(name: &str) -> Vec<u8> {
    match name {
        "guitar" => vec![64, 59, 55, 50, 45, 40],
        "guitar7" => vec![64, 59, 55, 50, 45, 40, 35],
        "guitar8" => vec![64, 59, 55, 50, 45, 40, 35, 30],
        "bass4" => vec![43, 38, 33, 28],
        "bass5" => vec![43, 38, 33, 28, 23],
        "bass6" => vec![48, 43, 38, 33, 28, 23],
        "ukulele" => vec![69, 64, 60, 67],
        _ => Vec::new(),
    }
}

/// A 41-character needle: centre = in tune, each step = 2.5 cents.
fn needle(cents: f32) -> String {
    let pos = ((cents / 2.5).round() as i32 + 20).clamp(0, 40) as usize;
    (0..41)
        .map(|i| {
            if i == pos {
                '|'
            } else if i == 20 {
                '+'
            } else {
                '-'
            }
        })
        .collect()
}

fn meter(db: f32) -> String {
    let n = (((db + 80.0) / 80.0) * 20.0).clamp(0.0, 20.0) as usize;
    format!("{:<20}", "#".repeat(n))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opt = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();

    if args.iter().any(|a| a == "--bench") {
        bench();
        return;
    }
    if args.iter().any(|a| a == "--list") {
        match list_input_devices() {
            Ok(devs) => {
                for d in devs {
                    println!("{} {:<50} {} ch   id: {}", if d.is_default { "*" } else { " " }, d.name, d.channels, d.id);
                }
            }
            Err(e) => println!("error: {e}"),
        }
        return;
    }

    let input = opt("--device").map(Input::Device).unwrap_or_default();
    let channel = match opt("--channel").as_deref() {
        None | Some("mix") => Channel::Mix,
        Some(n) => Channel::Index(n.parse::<u16>().unwrap_or(1).saturating_sub(1)),
    };
    let a4 = opt("--a4").and_then(|v| v.parse().ok()).unwrap_or(440.0);
    let strings = tuning(opt("--tuning").as_deref().unwrap_or("guitar"));
    let seconds: Option<f64> = opt("--seconds").and_then(|v| v.parse().ok());
    let log = args.iter().any(|a| a == "--log");
    let mut next_log = Duration::ZERO;

    let started = Instant::now();
    let mut tuner = Tuner::start(input, Settings { reference_a4: a4, channel, ..Settings::default() });
    tuner.set_targets(&strings);
    let mut last_status = None;
    let mut previous_string = None;
    let mut frames = 0u32;
    let mut slowest_poll = Duration::ZERO;
    loop {
        // Like the UI: poll at ~60 fps and time the call.
        let t0 = Instant::now();
        let r = *tuner.poll();
        slowest_poll = slowest_poll.max(t0.elapsed());
        frames += 1;
        if last_status.as_ref() != Some(tuner.status()) {
            let s = tuner.status().clone();
            println!();
            match &s {
                Status::Opening => println!("[{:>5.0} ms] opening input...", started.elapsed().as_secs_f64() * 1000.0),
                Status::Listening => {
                    let d = tuner.device();
                    println!(
                        "[{:>5.0} ms] listening: {} ({} Hz, {} ch, {})",
                        started.elapsed().as_secs_f64() * 1000.0,
                        d.map(|d| d.name.as_str()).unwrap_or("?"),
                        d.map(|d| d.sample_rate).unwrap_or(0),
                        d.map(|d| d.channels).unwrap_or(0),
                        d.map(|d| d.sample_format.as_str()).unwrap_or("?")
                    );
                }
                Status::Reconnecting => println!("input lost, reconnecting..."),
                Status::Error(e) => {
                    println!("error: {e}");
                    if let Some(uri) = e.settings_uri() {
                        println!("       (fix it in: {uri})");
                    }
                }
            }
            last_status = Some(s);
        }
        let line = if r.has_note() {
            let m = match_string(&r, &strings, previous_string);
            previous_string = m.map(|m| m.string);
            let string = m
                .map(|m| format!("string {} ({}{}) {:+6.1}c", m.string, note_name(m.target_midi), note_octave(m.target_midi), m.cents))
                .unwrap_or_default();
            format!(
                "{:<3}{:<2} {:+6.1}c [{}] {:>8.3} Hz clar {:.2}{}{} | {}",
                r.note_name(),
                r.octave(),
                r.cents,
                needle(r.cents),
                r.frequency,
                r.clarity,
                if r.refined { " *" } else { "  " },
                if r.state == PitchState::Held { " held" } else { "     " },
                string
            )
        } else if r.digital_silence && !r.signal_seen {
            "no signal at all since opening: input muted, or blocked by Windows privacy settings?".to_string()
        } else if r.digital_silence {
            "digital silence (input gated or muted)".to_string()
        } else {
            format!("{:<90}", "-")
        };
        if log {
            if started.elapsed() >= next_log {
                next_log += Duration::from_millis(250);
                println!("{:>6.2}s {:?} {line:<110} {:>6.1} dBFS", started.elapsed().as_secs_f64(), r.state, r.level_db);
            }
        } else {
            print!("\r{line:<120} [{}] {:>6.1} dBFS", meter(r.level_db), r.level_db);
            let _ = std::io::stdout().flush();
        }
        if seconds.is_some_and(|s| started.elapsed().as_secs_f64() >= s) {
            break;
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    println!("\n{frames} polls, slowest poll() {:.1} us", slowest_poll.as_secs_f64() * 1e6);
    let t = Instant::now();
    drop(tuner);
    println!("drop(tuner) returned in {:.1} us (the worker releases the device in the background)", t.elapsed().as_secs_f64() * 1e6);
}

/// Time the analyzer (the worker thread's whole job) on 10 s of a decaying
/// harmonic-rich low E at several device rates.
fn bench() {
    for rate in [44_100u32, 48_000, 96_000, 192_000] {
        let secs = 10.0;
        let n = (secs * rate as f64) as usize;
        let x: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f64 / rate as f64;
                let env = (-(t % 2.0) / 1.5).exp();
                (1..=12).map(|k| (2.0 * std::f64::consts::PI * 82.41 * k as f64 * t).sin() / k as f64).sum::<f64>() as f32
                    * 0.2
                    * env as f32
            })
            .collect();
        let mut a = tg_tuner::Analyzer::new(rate, Settings::default());
        let mut frames = 0u32;
        let t0 = Instant::now();
        for block in x.chunks(rate as usize / 100) {
            a.push(block, |_| frames += 1);
        }
        let el = t0.elapsed().as_secs_f64();
        println!(
            "{rate:>6} Hz: {frames} frames in {:.1} ms = {:.0} us/frame, {:.2}% of one core in real time",
            el * 1000.0,
            el * 1e6 / frames as f64,
            el / secs * 100.0
        );
    }
}
