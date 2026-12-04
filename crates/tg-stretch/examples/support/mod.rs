//! Shared helpers for the measurement example: WAV I/O, synthetic test
//! material, a real-time-style driver for the stretcher, external reference
//! stretchers (sox, ffmpeg) and objective metrics.
#![allow(dead_code)]

use std::f64::consts::PI;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use tg_stretch::{Cue, Source, Stretcher, Tuning};

pub const SR: u32 = 48_000;

/// Interleaved stereo float audio.
#[derive(Clone)]
pub struct Audio {
    pub data: Vec<f32>,
}

impl Audio {
    pub fn frames(&self) -> usize {
        self.data.len() / 2
    }
    pub fn from_fn(frames: usize, mut f: impl FnMut(usize) -> (f32, f32)) -> Audio {
        let mut data = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let (l, r) = f(i);
            data.push(l);
            data.push(r);
        }
        Audio { data }
    }
    pub fn slice(&self, from: usize, to: usize) -> Audio {
        let to = to.min(self.frames());
        Audio { data: self.data[from.min(to) * 2..to * 2].to_vec() }
    }
    pub fn normalize(mut self, peak_db: f32) -> Audio {
        let peak = self.data.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-9);
        let g = 10f32.powf(peak_db / 20.0) / peak;
        self.data.iter_mut().for_each(|v| *v *= g);
        self
    }
    pub fn to_i16(&self) -> Vec<i16> {
        self.data.iter().map(|v| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16).collect()
    }
    pub fn left(&self) -> Vec<f32> {
        self.data.iter().step_by(2).copied().collect()
    }
    pub fn right(&self) -> Vec<f32> {
        self.data.iter().skip(1).step_by(2).copied().collect()
    }
    pub fn mono(&self) -> Vec<f32> {
        self.data.as_chunks::<2>().0.iter().map(|c| 0.5 * (c[0] + c[1])).collect()
    }
}

// ---------------------------------------------------------------- WAV I/O

pub fn write_wav(path: &Path, a: &Audio) {
    let pcm = a.to_i16();
    let bytes = pcm.len() * 2;
    let mut f = std::io::BufWriter::new(std::fs::File::create(path).expect("create wav"));
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + bytes as u32).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&SR.to_le_bytes());
    h.extend_from_slice(&(SR * 4).to_le_bytes());
    h.extend_from_slice(&4u16.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&(bytes as u32).to_le_bytes());
    f.write_all(&h).unwrap();
    let mut body = Vec::with_capacity(bytes);
    for s in pcm {
        body.extend_from_slice(&s.to_le_bytes());
    }
    f.write_all(&body).unwrap();
}

/// Reads 16/24/32-bit PCM or 32-bit float WAV (mono or stereo) as stereo.
pub fn read_wav(path: &Path) -> Audio {
    let mut b = Vec::new();
    std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).read_to_end(&mut b).unwrap();
    let u16_at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    assert!(&b[0..4] == b"RIFF" && &b[8..12] == b"WAVE", "not a wav");
    let (mut fmt, mut ch, mut bits, mut data) = (0u16, 0u16, 0u16, (0usize, 0usize));
    let mut i = 12;
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let len = u32_at(i + 4) as usize;
        if id == b"fmt " {
            fmt = u16_at(i + 8);
            ch = u16_at(i + 10);
            bits = u16_at(i + 22);
            if fmt == 0xFFFE {
                fmt = u16_at(i + 8 + 24);
            }
        } else if id == b"data" {
            data = (i + 8, len.min(b.len() - i - 8));
            break;
        }
        i += 8 + len + (len & 1);
    }
    let bps = bits as usize / 8;
    let frames = data.1 / (bps * ch as usize);
    let sample = |k: usize| -> f32 {
        let o = data.0 + k * bps;
        match (fmt, bits) {
            (1, 16) => i16::from_le_bytes([b[o], b[o + 1]]) as f32 / 32768.0,
            (1, 24) => (i32::from_le_bytes([0, b[o], b[o + 1], b[o + 2]]) >> 8) as f32 / 8_388_608.0,
            (1, 32) => i32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as f32 / 2_147_483_648.0,
            (3, 32) => f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]),
            _ => panic!("unsupported wav format {fmt}/{bits}"),
        }
    };
    let c = ch as usize;
    Audio::from_fn(frames, |f| {
        let l = sample(f * c);
        let r = if c > 1 { sample(f * c + 1) } else { l };
        (l, r)
    })
}

// ------------------------------------------------------- synthetic material

pub struct Rng(u32);
impl Rng {
    pub fn new(seed: u32) -> Rng {
        Rng(seed.max(1))
    }
    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

fn secs(s: f64) -> usize {
    (s * SR as f64) as usize
}

/// A 100 bpm drum groove: kick (pitch-swept sine plus beater click), snare
/// (noise plus body tone), 16th-note hi-hats panned right.
pub fn drums(seconds: f64) -> Audio {
    let frames = secs(seconds);
    let mut l = vec![0.0f32; frames];
    let mut r = vec![0.0f32; frames];
    let sixteenth = 0.15;
    let mut rng = Rng::new(7);
    let steps = (seconds / sixteenth) as usize;
    for s in 0..steps {
        let t0 = secs(s as f64 * sixteenth);
        let pos = s % 16;
        if pos == 0 || pos == 7 || pos == 8 || pos == 10 {
            // kick
            let mut ph = 0.0f64;
            for i in 0..secs(0.5) {
                let t = i as f64 / SR as f64;
                let f = 45.0 + 85.0 * (-t / 0.035).exp();
                ph += 2.0 * PI * f / SR as f64;
                let v = (ph.sin() * (-t / 0.28).exp()) as f32 * 0.9 + rng.next() * (-t / 0.0015).exp() as f32 * 0.35;
                if t0 + i < frames {
                    l[t0 + i] += v;
                    r[t0 + i] += v;
                }
            }
        }
        if pos == 4 || pos == 12 {
            // snare
            let mut hp = 0.0f32;
            let mut prev = 0.0f32;
            for i in 0..secs(0.35) {
                let t = i as f64 / SR as f64;
                let n = rng.next();
                hp = 0.85 * (hp + n - prev);
                prev = n;
                let v = hp * (-t / 0.09).exp() as f32 * 0.55 + ((2.0 * PI * 185.0 * t).sin() * (-t / 0.05).exp()) as f32 * 0.45;
                if t0 + i < frames {
                    l[t0 + i] += v * 1.05;
                    r[t0 + i] += v * 0.95;
                }
            }
        }
        // hats (open on the last 16th of the bar)
        let decay = if pos == 14 { 0.15 } else { 0.022 };
        let accent = if pos % 2 == 0 { 0.3 } else { 0.18 };
        let (mut p1, mut p2, mut h1) = (0.0f32, 0.0f32, 0.0f32);
        for i in 0..secs(decay * 6.0) {
            let t = i as f64 / SR as f64;
            let n = rng.next();
            let d1 = n - p1; // two differentiators: bright noise
            p1 = n;
            let d2 = d1 - p2;
            p2 = d1;
            h1 = 0.5 * h1 + 0.5 * d2;
            let v = h1 * (-t / decay).exp() as f32 * accent;
            if t0 + i < frames {
                l[t0 + i] += v * 0.55;
                r[t0 + i] += v;
            }
        }
    }
    Audio::from_fn(frames, |i| (l[i], r[i]))
}

const CHORDS: [[f64; 5]; 4] = [
    [130.81, 164.81, 196.00, 246.94, 329.63], // Cmaj7
    [110.00, 164.81, 220.00, 261.63, 392.00], // Am7
    [87.31, 174.61, 220.00, 261.63, 329.63],  // Fmaj7
    [98.00, 146.83, 196.00, 246.94, 349.23],  // G7
];

/// Wide, sustained saw-like chord pad (L/R slightly detuned and phased):
/// the classic phasiness test.
pub fn pad(seconds: f64) -> Audio {
    let frames = secs(seconds);
    let chord_len = secs(2.0);
    let mut l = vec![0.0f32; frames];
    let mut r = vec![0.0f32; frames];
    for (ci, c0) in (0..frames).step_by(chord_len).enumerate() {
        let chord = CHORDS[ci % 4];
        for (ni, &f) in chord.iter().enumerate() {
            let hmax = (8000.0 / f) as usize;
            for h in 1..=hmax {
                let a = 0.12 / h as f64;
                let (fl, fr) = (f * h as f64 * 0.9985, f * h as f64 * 1.0015);
                let phl = (ni * 7 + h * 3) as f64 * 0.7;
                let phr = phl + 1.3;
                let len = (chord_len + secs(0.6)).min(frames - c0);
                for i in 0..len {
                    let t = i as f64 / SR as f64;
                    let env = (t / 0.3).min(1.0) * if i > chord_len { (-(t - 2.0) / 0.15).exp() } else { 1.0 };
                    l[c0 + i] += ((2.0 * PI * fl * t + phl).sin() * a * env) as f32;
                    r[c0 + i] += ((2.0 * PI * fr * t + phr).sin() * a * env) as f32;
                }
            }
        }
    }
    Audio::from_fn(frames, |i| (l[i], r[i]))
}

/// Karplus-Strong strummed acoustic-ish guitar (E minor / C / G / D),
/// alternating down/up strums, panned left.
pub fn pluck(seconds: f64) -> Audio {
    let frames = secs(seconds);
    let mut mono = vec![0.0f32; frames];
    let shapes: [[f64; 6]; 4] = [
        [82.41, 123.47, 164.81, 196.00, 246.94, 329.63],
        [130.81, 164.81, 196.00, 261.63, 329.63, 392.00],
        [98.00, 123.47, 146.83, 196.00, 246.94, 392.00],
        [146.83, 220.00, 293.66, 369.99, 440.00, 587.33],
    ];
    let mut rng = Rng::new(99);
    let strum = 0.5;
    for k in 0..(seconds / strum) as usize {
        let shape = shapes[(k / 2) % 4];
        let down = k % 2 == 0;
        for s in 0..6 {
            let si = if down { s } else { 5 - s };
            let f = shape[si];
            let start = secs(k as f64 * strum + s as f64 * 0.012);
            let len = (SR as f64 / f).round() as usize;
            let mut line: Vec<f32> = (0..len).map(|_| rng.next() * if down { 0.5 } else { 0.3 }).collect();
            // soften the excitation a little
            for i in 1..len {
                line[i] = 0.6 * line[i] + 0.4 * line[i - 1];
            }
            let mut idx = 0;
            let n = secs(strum * 2.0).min(frames.saturating_sub(start));
            for i in 0..n {
                let v = line[idx];
                let nxt = line[(idx + 1) % len];
                line[idx] = 0.4985 * (v + nxt);
                idx = (idx + 1) % len;
                // damp when the next strum hits the same string
                let damp = if i > secs(strum) { (-((i - secs(strum)) as f32) / (0.03 * SR as f32)).exp() } else { 1.0 };
                mono[start + i] += v * damp;
            }
        }
    }
    Audio::from_fn(frames, |i| (mono[i] * 0.95, mono[i] * 0.45))
}

/// Voice-like tone: harmonic series with vowel formants, legato melody,
/// delayed vibrato. Centred.
pub fn voice(seconds: f64) -> Audio {
    let frames = secs(seconds);
    let melody = [220.0, 246.94, 261.63, 293.66, 329.63, 293.66, 261.63, 246.94];
    let formant = |f: f64| -> f64 {
        let peak = |c: f64, bw: f64, g: f64| g / (1.0 + ((f - c) / bw).powi(2));
        peak(700.0, 110.0, 1.0) + peak(1220.0, 120.0, 0.5) + peak(2600.0, 160.0, 0.25) + 0.02
    };
    let mut phases = vec![0.0f64; 40];
    let mut out = vec![0.0f32; frames];
    let mut f0 = melody[0];
    for (i, o) in out.iter_mut().enumerate() {
        let t = i as f64 / SR as f64;
        let note = ((t / 1.0) as usize) % melody.len();
        let in_note = t % 1.0;
        let target = melody[note];
        f0 += (target - f0) * (1.0 - (-1.0 / (0.012 * SR as f64)).exp());
        let vib = if in_note > 0.3 { 2f64.powf(0.25 / 12.0 * (2.0 * PI * 5.5 * t).sin() * ((in_note - 0.3) / 0.2).min(1.0)) } else { 1.0 };
        let f = f0 * vib;
        let env = (in_note / 0.05).min(1.0) * if in_note > 0.92 { ((1.0 - in_note) / 0.08).max(0.2) } else { 1.0 };
        let mut s = 0.0;
        for (h, ph) in phases.iter_mut().enumerate() {
            let fh = f * (h + 1) as f64;
            if fh > 9000.0 {
                break;
            }
            *ph += 2.0 * PI * fh / SR as f64;
            s += ph.sin() * formant(fh) / ((h + 1) as f64).sqrt();
        }
        *o = (s * env * 0.2) as f32;
    }
    Audio::from_fn(frames, |i| (out[i], out[i]))
}

pub fn mix(parts: &[(&Audio, f32)]) -> Audio {
    let frames = parts.iter().map(|(a, _)| a.frames()).max().unwrap_or(0);
    let mut data = vec![0.0f32; frames * 2];
    for (a, g) in parts {
        for (d, s) in data.iter_mut().zip(&a.data) {
            *d += s * g;
        }
    }
    Audio { data }
}

pub fn sines(freqs: &[f64], amp: f64, seconds: f64) -> Audio {
    Audio::from_fn(secs(seconds), |i| {
        let t = i as f64 / SR as f64;
        let v = freqs.iter().enumerate().map(|(k, f)| (2.0 * PI * f * t + k as f64).sin()).sum::<f64>() * amp;
        (v as f32, v as f32)
    })
}

/// Sharp clicks (1.5 ms noise bursts) every `period` seconds over a quiet
/// sustained chord, so the stretcher never sees pure silence.
pub fn clicks(period: f64, seconds: f64) -> Audio {
    let bed = sines(&[220.0, 277.18, 329.63], 0.02, seconds);
    let mut rng = Rng::new(3);
    let mut a = bed;
    let p = secs(period);
    let mut t = secs(0.3);
    while t < a.frames() {
        for i in 0..secs(0.01) {
            if t + i < a.frames() {
                let v = rng.next() * (-(i as f32) / (0.0015 * SR as f32)).exp() * 0.8;
                a.data[2 * (t + i)] += v;
                a.data[2 * (t + i) + 1] += v;
            }
        }
        t += p;
    }
    a
}

/// Click positions (source frames) of [`clicks`].
pub fn click_times(period: f64, seconds: f64) -> Vec<usize> {
    let mut v = Vec::new();
    let mut t = secs(0.3);
    while t < secs(seconds) {
        v.push(t);
        t += secs(period);
    }
    v
}

// ------------------------------------------------------------- stretching

pub fn source_of(a: &Audio) -> Source {
    Source::new(a.to_i16(), SR)
}

/// Run the stretcher like the audio callback would: fixed-size blocks, the
/// position of every block computed by the "engine" from the speed.
pub fn stretch_tg(src: &Source, speed: f64, out_frames: usize, block: usize, tuning: Tuning) -> Audio {
    let mut s = Stretcher::with_tuning(SR, tuning);
    let mut l = vec![0.0f32; block];
    let mut r = vec![0.0f32; block];
    let mut data = Vec::with_capacity(out_frames * 2);
    let mut t = 0usize;
    while t < out_frames {
        let n = block.min(out_frames - t);
        s.process(src, Some(Cue { position: t as f64 * speed, speed }), &mut l[..n], &mut r[..n]);
        for i in 0..n {
            data.push(l[i]);
            data.push(r[i]);
        }
        t += n;
    }
    Audio { data }
}

pub const SOX: &str = r"C:\Program Files (x86)\sox-14-4-2\sox.exe";
pub const FFMPEG: &str = r"C:\ffmpeg\ffmpeg.exe";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Engine {
    Tg,
    TgNoLock,
    TgNoPhaseLock,
    Rubberband,
    Sox,
    Atempo,
}

impl Engine {
    pub fn name(self) -> &'static str {
        match self {
            Engine::Tg => "tg",
            Engine::TgNoLock => "tg-nolock",
            Engine::TgNoPhaseLock => "tg-nophaselock",
            Engine::Rubberband => "rubberband",
            Engine::Sox => "sox",
            Engine::Atempo => "atempo",
        }
    }
}

/// Stretch with any engine. External tools get `input` as a WAV file in
/// `tmp` and are read back.
pub fn stretch(engine: Engine, a: &Audio, src: &Source, speed: f64, tmp: &Path) -> Option<Audio> {
    let out_frames = (a.frames() as f64 / speed).round() as usize;
    let tuning = |f: fn(&mut Tuning)| {
        let mut t = Tuning::default();
        f(&mut t);
        t
    };
    match engine {
        Engine::Tg => Some(stretch_tg(src, speed, out_frames, 256, Tuning::default())),
        Engine::TgNoLock => Some(stretch_tg(src, speed, out_frames, 256, tuning(|t| t.transient_lock = false))),
        Engine::TgNoPhaseLock => Some(stretch_tg(src, speed, out_frames, 256, tuning(|t| t.phase_lock = false))),
        _ => {
            std::fs::create_dir_all(tmp).ok()?;
            let inp = tmp.join("ref-in.wav");
            let out = tmp.join(format!("ref-out-{}.wav", engine.name()));
            write_wav(&inp, a);
            let _ = std::fs::remove_file(&out);
            let status = match engine {
                Engine::Sox => Command::new(SOX).arg(&inp).arg(&out).args(["tempo", "-m", &format!("{speed}")]).output(),
                Engine::Atempo => Command::new(FFMPEG)
                    .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
                    .arg(&inp)
                    .args(["-af", &format!("atempo={speed}")])
                    .arg(&out)
                    .output(),
                _ => Command::new(FFMPEG)
                    .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
                    .arg(&inp)
                    .args(["-af", &format!("rubberband=tempo={speed}")])
                    .arg(&out)
                    .output(),
            };
            match status {
                Ok(o) if o.status.success() && out.exists() => Some(read_wav(&out)),
                Ok(o) => {
                    eprintln!("{} failed: {}", engine.name(), String::from_utf8_lossy(&o.stderr));
                    None
                }
                Err(e) => {
                    eprintln!("{} not available: {e}", engine.name());
                    None
                }
            }
        }
    }
}

pub fn scratch_dir() -> PathBuf {
    PathBuf::from(r"C:\Users\0BLIVI~1\AppData\Local\Temp\claude\stretch-scratch")
}

// ---------------------------------------------------------------- metrics

/// Frequency of the strongest peak within ±3% of `f` (65536-point Hann FFT
/// of the middle of `x`, parabolic interpolation on log magnitude).
pub fn peak_freq(x: &[f32], f: f64) -> f64 {
    let n = 65536usize.min(x.len().next_power_of_two() / 2);
    let start = (x.len() - n) / 2;
    let w: Vec<f64> = (0..n).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos()).collect();
    let lo = ((f * 0.97) * n as f64 / SR as f64) as usize;
    let hi = ((f * 1.03) * n as f64 / SR as f64) as usize + 1;
    // Goertzel-style direct DFT on the needed bins only (fast enough).
    let mag = |k: f64| -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        let step = 2.0 * PI * k / n as f64;
        let (c, s) = (step.cos(), step.sin());
        let (mut cr, mut ci) = (1.0f64, 0.0f64);
        for i in 0..n {
            let v = x[start + i] as f64 * w[i];
            re += v * cr;
            im -= v * ci;
            let t = cr * c - ci * s;
            ci = cr * s + ci * c;
            cr = t;
        }
        (re * re + im * im).sqrt().max(1e-30).ln()
    };
    let mut best = (f64::MIN, lo);
    let mags: Vec<f64> = (lo..=hi).map(|k| mag(k as f64)).collect();
    for (i, &m) in mags.iter().enumerate() {
        if m > best.0 {
            best = (m, i);
        }
    }
    let i = best.1.clamp(1, mags.len() - 2);
    let (a, b, c) = (mags[i - 1], mags[i], mags[i + 1]);
    let d = 0.5 * (a - c) / (a - 2.0 * b + c);
    (lo + i) as f64 * SR as f64 / n as f64 + d * SR as f64 / n as f64
}

pub fn cents(measured: f64, want: f64) -> f64 {
    1200.0 * (measured / want).log2()
}

/// Std-dev (dB) of 10 ms RMS over the middle 60% of `x`: amplitude warble
/// on a steady signal.
pub fn warble_db(x: &[f32]) -> f64 {
    let w = secs(0.01);
    let (a, b) = (x.len() / 5, x.len() * 4 / 5);
    let v: Vec<f64> =
        x[a..b].chunks_exact(w).map(|c| 10.0 * (c.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / w as f64 + 1e-20).log10()).collect();
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    (v.iter().map(|d| (d - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
}

pub struct ClickStats {
    pub align_mean_ms: f64,
    pub align_max_ms: f64,
    pub spread_db: f64,
    pub pre_db: f64,
    pub found: usize,
}

/// Transient smear on a click train. The signal is high-passed (removes the
/// bed), then for each click expected at output frame `te`:
/// * alignment = detected peak - te;
/// * spread = energy within ±period/2 but outside [-1 ms, +4 ms] of the
///   peak, relative to the energy inside (dB, lower is sharper);
/// * pre-echo = energy in [-40 ms, -1 ms] before the peak, relative (dB).
pub fn click_stats(x: &[f32], expected: &[f64], period_out: f64) -> ClickStats {
    let hp: Vec<f64> = (0..x.len()).map(|i| if i < 2 { 0.0 } else { (x[i] - 2.0 * x[i - 1] + x[i - 2]) as f64 }).collect();
    let e = |a: isize, b: isize| -> f64 { (a.max(0)..b.min(hp.len() as isize)).map(|i| hp[i as usize].powi(2)).sum() };
    let (mut al, mut almax, mut core, mut rest, mut pre, mut found) = (0.0, 0.0f64, 0.0, 0.0, 0.0, 0);
    let half = (period_out / 2.0) as isize;
    let (m1, p4, m40) = (secs(0.001) as isize, secs(0.004) as isize, secs(0.04) as isize);
    for &te in expected {
        let c = te.round() as isize;
        if c - half < 0 || c + half >= hp.len() as isize {
            continue;
        }
        let mut best = (0.0, c);
        for i in c - half..c + half {
            let v = hp[i as usize].abs();
            if v > best.0 {
                best = (v, i);
            }
        }
        // the onset: first sample within 6 dB of the peak, searching back 3 ms
        let mut pk = best.1;
        let thr = best.0 * 0.5;
        for i in (best.1 - secs(0.003) as isize..best.1).rev() {
            if i >= 0 && hp[i as usize].abs() >= thr {
                pk = i;
            }
        }
        let err = (pk - c) as f64 / SR as f64 * 1000.0;
        al += err;
        almax = almax.max(err.abs());
        let inside = e(pk - m1, pk + p4);
        core += inside;
        rest += e(c - half, c + half) - inside;
        pre += e(pk - m40, pk - m1);
        found += 1;
    }
    let f = found.max(1) as f64;
    ClickStats {
        align_mean_ms: al / f,
        align_max_ms: almax,
        spread_db: 10.0 * (rest / core.max(1e-30)).max(1e-30).log10(),
        pre_db: 10.0 * (pre / core.max(1e-30)).max(1e-30).log10(),
        found,
    }
}

/// Correlation coefficient and level balance (dB) between the channels,
/// over the middle 60%.
pub fn stereo_stats(a: &Audio) -> (f64, f64) {
    let (l, r) = (a.left(), a.right());
    let (s, e) = (l.len() / 5, l.len() * 4 / 5);
    let (mut lr, mut ll, mut rr) = (0.0, 0.0, 0.0);
    for i in s..e {
        lr += l[i] as f64 * r[i] as f64;
        ll += (l[i] as f64).powi(2);
        rr += (r[i] as f64).powi(2);
    }
    (lr / (ll * rr).sqrt().max(1e-30), 10.0 * (ll / rr.max(1e-30)).log10())
}

/// Long-term spectrum in 1/3-octave bands (dB), 63 Hz .. 12.5 kHz, level
/// normalised. Used to measure colouration between source and output.
pub fn third_octaves(x: &[f32]) -> Vec<f64> {
    let n = 4096;
    let w: Vec<f64> = (0..n).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos()).collect();
    let mut power = vec![0.0f64; n / 2 + 1];
    let mut pos = 0;
    while pos + n <= x.len() {
        let mut re: Vec<f64> = (0..n).map(|i| x[pos + i] as f64 * w[i]).collect();
        let mut im = vec![0.0f64; n];
        fft64(&mut re, &mut im);
        for k in 0..=n / 2 {
            power[k] += re[k] * re[k] + im[k] * im[k];
        }
        pos += n / 2;
    }
    let total: f64 = power.iter().sum::<f64>().max(1e-30);
    (0..24)
        .map(|i| {
            let c = 63.0 * 2f64.powf(i as f64 / 3.0);
            let lo = ((c * 2f64.powf(-1.0 / 6.0) * n as f64 / SR as f64).floor() as usize).max(1);
            let hi = ((c * 2f64.powf(1.0 / 6.0) * n as f64 / SR as f64).ceil() as usize).max(lo + 1);
            10.0 * (power[lo..hi].iter().sum::<f64>() / total + 1e-20).log10()
        })
        .collect()
}

/// Plain iterative complex FFT (f64) for the metrics.
pub fn fft64(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let a = -2.0 * PI / len as f64;
        for s in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (c, si) = ((a * k as f64).cos(), (a * k as f64).sin());
                let (u, v) = (s + k, s + k + len / 2);
                let tr = re[v] * c - im[v] * si;
                let ti = re[v] * si + im[v] * c;
                re[v] = re[u] - tr;
                im[v] = im[u] - ti;
                re[u] += tr;
                im[u] += ti;
            }
        }
        len <<= 1;
    }
}

/// Spectral modulation: mean over 1/3-octave bands (125 Hz .. 8 kHz) of
/// the std-dev (dB) of the band level in 21 ms frames, over the middle 60%.
/// A held chord should be steady; phasiness and warble make it fluctuate.
pub fn modulation_db(x: &[f32]) -> f64 {
    let n = 1024;
    let w: Vec<f64> = (0..n).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos()).collect();
    let bands: Vec<(usize, usize)> = (0..19)
        .map(|i| {
            let c = 125.0 * 2f64.powf(i as f64 / 3.0);
            let lo = ((c * 2f64.powf(-1.0 / 6.0) * n as f64 / SR as f64).floor() as usize).max(1);
            let hi = ((c * 2f64.powf(1.0 / 6.0) * n as f64 / SR as f64).ceil() as usize).max(lo + 1);
            (lo, hi)
        })
        .collect();
    let mut levels: Vec<Vec<f64>> = vec![Vec::new(); bands.len()];
    let (a, b) = (x.len() / 5, x.len() * 4 / 5);
    let mut pos = a;
    while pos + n <= b {
        let mut re: Vec<f64> = (0..n).map(|i| x[pos + i] as f64 * w[i]).collect();
        let mut im = vec![0.0f64; n];
        fft64(&mut re, &mut im);
        for (j, &(lo, hi)) in bands.iter().enumerate() {
            let e: f64 = (lo..hi).map(|k| re[k] * re[k] + im[k] * im[k]).sum();
            levels[j].push(10.0 * (e + 1e-20).log10());
        }
        pos += n / 2;
    }
    let sd = |v: &Vec<f64>| {
        let m = v.iter().sum::<f64>() / v.len() as f64;
        (v.iter().map(|d| (d - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
    };
    levels.iter().map(sd).sum::<f64>() / levels.len() as f64
}

/// A single held chord (Cmaj7 saw pad, wide stereo) for stationarity.
pub fn held_chord(seconds: f64) -> Audio {
    let frames = secs(seconds);
    let mut l = vec![0.0f32; frames];
    let mut r = vec![0.0f32; frames];
    for (ni, &f) in CHORDS[0].iter().enumerate() {
        for h in 1..=(8000.0 / f) as usize {
            let a = 0.12 / h as f64;
            let (fl, fr) = (f * h as f64 * 0.9985, f * h as f64 * 1.0015);
            let phl = (ni * 7 + h * 3) as f64 * 0.7;
            for i in 0..frames {
                let t = i as f64 / SR as f64;
                l[i] += ((2.0 * PI * fl * t + phl).sin() * a) as f32;
                r[i] += ((2.0 * PI * fr * t + phl + 1.3).sin() * a) as f32;
            }
        }
    }
    Audio::from_fn(frames, |i| (l[i], r[i])).normalize(-1.0)
}

/// Mean absolute 1/3-octave level difference (dB) between two spectra.
pub fn coloration(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f64>() / a.len() as f64
}
