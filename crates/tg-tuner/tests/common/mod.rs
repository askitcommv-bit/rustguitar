//! Synthetic test signals and helpers shared by the integration tests.
#![allow(dead_code)]

use std::f64::consts::PI;
use tg_tuner::{Analyzer, HOP_SECONDS, PitchState, Reading, Settings};

pub const FS: u32 = 48000;

pub fn midi_hz(midi: f64) -> f64 {
    440.0 * 2f64.powf((midi - 69.0) / 12.0)
}

pub fn detune(f: f64, cents: f64) -> f64 {
    f * 2f64.powf(cents / 1200.0)
}

pub fn cents(a: f64, b: f64) -> f64 {
    1200.0 * (a / b).log2()
}

/// Deterministic pseudo-random noise in -1..1.
pub struct Noise(u64);
impl Noise {
    pub fn new(seed: u64) -> Self {
        Noise(seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407))
    }
    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
    }
}

pub fn sine(f: f64, secs: f64, amp: f64) -> Vec<f32> {
    let n = (secs * FS as f64) as usize;
    (0..n).map(|i| (amp * (2.0 * PI * f * i as f64 / FS as f64).sin()) as f32).collect()
}

/// Band-limited sawtooth (all harmonics, 1/k).
pub fn sawtooth(f: f64, secs: f64, amp: f64) -> Vec<f32> {
    additive(f, secs, amp, |k| 1.0 / k as f64)
}

/// Band-limited square (odd harmonics only, 1/k).
pub fn square(f: f64, secs: f64, amp: f64) -> Vec<f32> {
    additive(f, secs, amp, |k| if k % 2 == 1 { 1.0 / k as f64 } else { 0.0 })
}

fn additive(f: f64, secs: f64, amp: f64, gain: impl Fn(usize) -> f64) -> Vec<f32> {
    let n = (secs * FS as f64) as usize;
    let kmax = ((0.45 * FS as f64) / f) as usize;
    let mut out = vec![0.0f64; n];
    for k in 1..=kmax.min(60) {
        let g = gain(k);
        if g == 0.0 {
            continue;
        }
        let w = 2.0 * PI * f * k as f64 / FS as f64;
        for (i, o) in out.iter_mut().enumerate() {
            *o += g * (w * i as f64 + 0.37 * k as f64).sin();
        }
    }
    normalize(&mut out, amp);
    out.into_iter().map(|v| v as f32).collect()
}

fn normalize(x: &mut [f64], amp: f64) {
    let peak = x.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    if peak > 0.0 {
        x.iter_mut().for_each(|v| *v *= amp / peak);
    }
}

/// A plucked-string model.
#[derive(Clone, Copy)]
pub struct Pluck {
    /// Fundamental (Hz) of the *first partial*.
    pub f1: f64,
    pub secs: f64,
    pub amp: f64,
    /// Amplitude of partial 2 relative to partial 1 (> 1 = louder than the
    /// fundamental, typical of bass strings and thin mics).
    pub h2_gain: f64,
    /// Inharmonicity coefficient B: partial k at k·f0·sqrt(1+B·k²), where
    /// f0 is chosen so that partial 1 lands exactly on `f1`.
    pub inharmonicity: f64,
    /// Fundamental decay time constant (s); higher partials decay faster.
    pub decay: f64,
    /// Pitch glide right after the pluck (cents, decays with 150 ms), from
    /// the higher string tension at large amplitude.
    pub glide_cents: f64,
    /// Seconds after which the string is damped (decays in ~30 ms).
    pub stop_at: Option<f64>,
    pub seed: u64,
}

impl Pluck {
    pub fn new(f1: f64) -> Self {
        Pluck { f1, secs: 2.0, amp: 0.5, h2_gain: 1.5, inharmonicity: 0.0, decay: 1.5, glide_cents: 0.0, stop_at: None, seed: 7 }
    }

    pub fn render(&self) -> Vec<f32> {
        let fs = FS as f64;
        let n = (self.secs * fs) as usize;
        let b = self.inharmonicity;
        let f0 = self.f1 / (1.0 + b).sqrt();
        let mut out = vec![0.0f64; n];
        let mut rng = Noise::new(self.seed);
        for k in 1..=40usize {
            let kf = k as f64;
            let fk = kf * f0 * (1.0 + b * kf * kf).sqrt();
            if fk > 0.45 * fs {
                break;
            }
            // Plucked-string spectrum: roughly 1/k with a bump at k = 2.
            let mut a = 1.0 / kf.powf(1.1);
            if k == 2 {
                a = self.h2_gain;
            }
            a *= 1.0 + 0.2 * rng.next();
            let tau = self.decay / (1.0 + 0.25 * (kf - 1.0));
            let phase0 = rng.next() * PI;
            let mut phase = phase0;
            for (i, o) in out.iter_mut().enumerate() {
                let t = i as f64 / fs;
                let f = if self.glide_cents != 0.0 { fk * 2f64.powf(self.glide_cents * (-t / 0.15).exp() / 1200.0) } else { fk };
                phase += 2.0 * PI * f / fs;
                let mut env = (-t / tau).exp();
                if let Some(s) = self.stop_at
                    && t > s
                {
                    env *= (-(t - s) / 0.03).exp();
                }
                *o += a * env * phase.sin();
            }
        }
        // Attack: 8 ms of decaying noise (pick noise).
        for (i, o) in out.iter_mut().take((0.008 * fs) as usize).enumerate() {
            *o += 0.6 * rng.next() * (1.0 - i as f64 / (0.008 * fs));
        }
        normalize(&mut out, self.amp);
        out.into_iter().map(|v| v as f32).collect()
    }
}

/// Add white noise at `snr_db` below the signal's RMS.
pub fn add_noise(x: &mut [f32], snr_db: f64, seed: u64) {
    let rms = (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt();
    let level = rms * 10f64.powf(-snr_db / 20.0) * 3f64.sqrt();
    let mut n = Noise::new(seed);
    for v in x.iter_mut() {
        *v += (level * n.next()) as f32;
    }
}

/// Steep high-pass, to imitate a laptop/phone mic that loses the lows.
pub fn thin_mic(x: &mut [f32], cutoff: f64) {
    // Two cascaded 2nd-order sections ≈ the steep roll-off of tiny capsules.
    for _ in 0..2 {
        let w0 = 2.0 * PI * cutoff / FS as f64;
        let alpha = w0.sin() / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let c = w0.cos();
        let a0 = 1.0 + alpha;
        let (b0, b1, b2, a1, a2) = ((1.0 + c) / 2.0 / a0, -(1.0 + c) / a0, (1.0 + c) / 2.0 / a0, -2.0 * c / a0, (1.0 - alpha) / a0);
        let (mut z1, mut z2) = (0.0, 0.0);
        for v in x.iter_mut() {
            let xin = *v as f64;
            let y = b0 * xin + z1;
            z1 = b1 * xin - a1 * y + z2;
            z2 = b2 * xin - a2 * y;
            *v = y as f32;
        }
    }
}

/// Amp-sim style chain: heavy tanh distortion, a feedback delay and a
/// Schroeder reverb, with `tail` seconds of silence appended so the effects
/// can ring out.
pub fn amp_sim(x: &[f32], drive: f64, tail: f64) -> Vec<f32> {
    let fs = FS as f64;
    let mut sig: Vec<f64> = x.iter().map(|&v| (drive * v as f64).tanh() / drive.tanh()).collect();
    sig.extend(std::iter::repeat_n(0.0, (tail * fs) as usize));
    // Feedback delay, 330 ms, 35 % feedback, 30 % mix.
    let d = (0.33 * fs) as usize;
    let mut delayed = vec![0.0f64; sig.len()];
    for i in 0..sig.len() {
        let back = if i >= d { delayed[i - d] } else { 0.0 };
        delayed[i] = sig[i] + 0.35 * back;
    }
    let mixed: Vec<f64> = sig.iter().zip(&delayed).map(|(s, d)| 0.7 * s + 0.3 * (d - s)).collect();
    // Schroeder reverb: 4 parallel combs + 2 series allpasses, ~1.8 s RT60.
    let combs = [0.0297, 0.0371, 0.0411, 0.0437];
    let mut wet = vec![0.0f64; mixed.len()];
    for c in combs {
        let len = (c * fs) as usize;
        let g = 10f64.powf(-3.0 * c / 1.8);
        let mut buf = vec![0.0f64; len];
        let mut p = 0;
        for (i, w) in wet.iter_mut().enumerate() {
            let y = buf[p];
            buf[p] = mixed[i] + g * y;
            p = (p + 1) % len;
            *w += 0.25 * y;
        }
    }
    for (len_s, g) in [(0.005, 0.7), (0.0017, 0.7)] {
        let len = (len_s * fs) as usize;
        let mut buf = vec![0.0f64; len];
        let mut p = 0;
        for w in wet.iter_mut() {
            let bufout = buf[p];
            let input = *w;
            let y = -g * input + bufout;
            buf[p] = input + g * y;
            p = (p + 1) % len;
            *w = y;
        }
    }
    let mut out: Vec<f64> = mixed.iter().zip(&wet).map(|(d, w)| 0.75 * d + 0.35 * w).collect();
    normalize(&mut out, 0.5);
    out.into_iter().map(|v| v as f32).collect()
}

/// Seconds of quiet room noise (-75 dBFS) fed before every test signal, as
/// in real use where the tuner is already listening when the string is
/// plucked. Reported times are relative to the start of the signal.
pub const LEAD_IN: f64 = 0.5;

/// Run the analyzer over `x` in 10 ms blocks (like a real audio callback)
/// and return `(time_s, reading)` per frame, time 0 = start of `x`.
pub fn analyze(x: &[f32], settings: Settings, targets: &[u8]) -> Vec<(f64, Reading)> {
    let mut a = Analyzer::new(FS, settings);
    a.set_targets(targets);
    let mut noise = Noise::new(4242);
    let lead: Vec<f32> = (0..(LEAD_IN * FS as f64) as usize).map(|_| (0.0003 * noise.next()) as f32).collect();
    let mut out = Vec::new();
    let mut t = -LEAD_IN;
    for block in lead.chunks(480).chain(x.chunks(480)) {
        a.push(block, |r| {
            t += HOP_SECONDS;
            out.push((t, *r));
        });
    }
    out
}

/// Statistics of the displayed pitch over a time range.
#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    /// Median displayed error vs the expected frequency (cents).
    pub median_err: f64,
    /// Worst displayed error (cents).
    pub max_err: f64,
    /// Max - min of the displayed value (cents): what the needle does.
    pub spread: f64,
    /// Worst per-frame (raw) error (cents).
    pub raw_max_err: f64,
    /// Fraction of frames in range showing the expected note name.
    pub right_note: f64,
    /// Fraction of frames in range that were refined.
    pub refined: f64,
    /// Time of the first Active reading with the expected note (s).
    pub lock_time: Option<f64>,
    pub frames: usize,
}

pub fn stats(readings: &[(f64, Reading)], expected_hz: f64, from: f64, to: f64) -> Stats {
    let expected_note = (69.0 + 12.0 * (expected_hz / 440.0).log2()).round() as u8;
    let lock_time = readings.iter().find(|(_, r)| r.state == PitchState::Active && r.note == expected_note).map(|(t, _)| *t);
    let range: Vec<&Reading> = readings.iter().filter(|(t, _)| *t >= from && *t <= to).map(|(_, r)| r).collect();
    let active: Vec<&&Reading> = range.iter().filter(|r| r.state == PitchState::Active).collect();
    if active.is_empty() {
        return Stats { lock_time, frames: range.len(), ..Default::default() };
    }
    let mut errs: Vec<f64> = active.iter().map(|r| cents(r.frequency as f64, expected_hz)).collect();
    let raw: Vec<f64> =
        active.iter().filter_map(|r| r.cents_raw.map(|c| cents(midi_hz(r.note as f64 + c as f64 / 100.0), expected_hz))).collect();
    let spread = errs.iter().cloned().fold(f64::MIN, f64::max) - errs.iter().cloned().fold(f64::MAX, f64::min);
    let max_err = errs.iter().fold(0.0f64, |m, e| m.max(e.abs()));
    errs.sort_by(f64::total_cmp);
    Stats {
        median_err: errs[errs.len() / 2],
        max_err,
        spread,
        raw_max_err: raw.iter().fold(0.0f64, |m, e| m.max(e.abs())),
        right_note: active.iter().filter(|r| r.note == expected_note).count() as f64 / range.len() as f64,
        refined: active.iter().filter(|r| r.refined).count() as f64 / active.len() as f64,
        lock_time,
        frames: range.len(),
    }
}

pub fn note_label(midi: u8) -> String {
    format!("{}{}", tg_tuner::note_name(midi), tg_tuner::note_octave(midi))
}
