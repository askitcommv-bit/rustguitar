//! Phase-based refinement of the fundamental ("phase vocoder" style).
//!
//! The NSDF period is where *all* partials line up best. On wound bass and
//! low guitar strings the partials are slightly stretched (inharmonicity:
//! partial k sits at `k·f1·sqrt(1 + B·k²)`), so that compromise period reads
//! sharp: we measured ~5 cents on a low B with B = 4e-4 in the tests. A
//! strobe tuner locks to the fundamental itself, and so do we once a note
//! has rung for a moment (0.1-0.25 s; the span then grows to 0.5 s for more
//! precision):
//!
//! 1. evaluate the windowed DFT at exactly the coarse frequency `f0` over
//!    three windows: the newest one, one `D/2` earlier and one `D` earlier;
//! 2. between two windows the phase advanced by `2π·f·Δ/fs`; the deviation
//!    from the expected `2π·f0·Δ/fs` gives `f - f0` with a resolution set by
//!    the distance (hundreds of milliseconds), not by a window length;
//! 3. the two halves must agree with each other and add up to the whole,
//!    which rejects glides, vibrato, beating layers and unwrap ambiguity.
//!
//! A 4-term Blackman-Harris window (sidelobes below -92 dB) at least six
//! periods long keeps the 2nd harmonic, often louder than the fundamental,
//! from leaking into the measurement. The DFT at one frequency is a running
//! phasor, so this costs three dot products per frame.

/// Longest analysis span the refiner may ask for (seconds). The analyzer
/// keeps at least this much history.
pub(crate) const MAX_SPAN_SECONDS: f64 = 0.5;
const MIN_WINDOW_SECONDS: f64 = 0.04;
const MAX_WINDOW_SECONDS: f64 = 0.2;
const MAX_DISTANCE_SECONDS: f64 = 0.3;
/// Shortest window distance used right after a pluck; the distance grows
/// with the note's age up to `MAX_DISTANCE_SECONDS`, so refinement starts
/// ~0.1-0.25 s into a note and gets more precise as the note rings.
const MIN_DISTANCE_SECONDS: f64 = 0.05;
/// The phase difference is unwrapped around the coarse estimate; `D` is kept
/// short enough that a coarse error of this many cents stays unambiguous.
const UNWRAP_CENTS: f64 = 20.0;
/// The fundamental is measured over both halves of the span; they must
/// agree within this many cents, otherwise the pitch is moving (attack
/// glide, peg turning, vibrato, beating layers) and the NSDF is the better
/// source for now.
const STEADY_CENTS: f64 = 3.0;

pub(crate) struct Refiner {
    fs: f64,
    win: Vec<f64>,
    win_sum: f64,
}

impl Refiner {
    pub fn new(fs: f64) -> Self {
        Refiner { fs, win: Vec::new(), win_sum: 0.0 }
    }

    /// Samples of history the refinement around `f0` uses when the note has
    /// been steady for `steady` samples, or `None` if it is too young.
    pub fn span(&self, f0: f64, steady: usize) -> Option<usize> {
        let (l, d) = self.lengths(f0, steady)?;
        Some(l + d)
    }

    fn lengths(&self, f0: f64, steady: usize) -> Option<(usize, usize)> {
        if !f0.is_finite() || f0 <= 0.0 {
            return None;
        }
        let l = ((6.0 / f0).clamp(MIN_WINDOW_SECONDS, MAX_WINDOW_SECONDS) * self.fs).round() as usize;
        let max_dev = 2f64.powf(UNWRAP_CENTS / 1200.0) - 1.0;
        let d_max = MAX_DISTANCE_SECONDS.min(0.5 / (f0 * max_dev)).min(MAX_SPAN_SECONDS - l as f64 / self.fs);
        let d_min = MIN_DISTANCE_SECONDS.min(d_max);
        let d_sec = (steady.saturating_sub(l) as f64 / self.fs).min(d_max);
        if d_sec < d_min {
            return None;
        }
        Some((l, (d_sec * self.fs).round().max(1.0) as usize))
    }

    /// Refine `f0` from the newest `span(f0, steady)` samples of `history`
    /// (oldest first, newest last). Returns the fundamental in Hz, or `None`
    /// when the fundamental is too weak (thin mic, missing fundamental) or
    /// the note was not steady over the span.
    pub fn refine(&mut self, history: &[f64], f0: f64, steady: usize) -> Option<f64> {
        let (l, d) = self.lengths(f0, steady)?;
        if history.len() < l + d {
            return None;
        }
        self.ensure_window(l);
        let end = history.len();
        let w2 = &history[end - l..];
        let half = d / 2;
        let w1 = &history[end - l - d..end - d];
        let wm = &history[end - l - (d - half)..end - (d - half)];
        let omega = 2.0 * std::f64::consts::PI * f0 / self.fs;
        let p1 = self.dft(w1, omega);
        let pm = self.dft(wm, omega);
        let p2 = self.dft(w2, omega);
        let amp = |(r, i): (f64, f64)| 2.0 * (r * r + i * i).sqrt() / self.win_sum;
        let (a1, am, a2) = (amp(p1), amp(pm), amp(p2));
        // The fundamental must carry a real share of the signal...
        let rms2 = (w2.iter().map(|v| v * v).sum::<f64>() / l as f64).sqrt();
        if a2 < 0.1 * rms2 || a2 <= 0.0 {
            return None;
        }
        // ...and must not have changed character (a new pluck, a big swell,
        // or two layers beating against each other).
        if !(0.5..=2.0).contains(&(a1 / am)) || !(0.5..=2.0).contains(&(am / a2)) {
            return None;
        }
        let phase = |(r, i): (f64, f64)| i.atan2(r);
        let (f1, fm, f2) = (phase(p1), phase(pm), phase(p2));
        let dev_a = princarg(fm - f1 - omega * half as f64);
        let dev_b = princarg(f2 - fm - omega * (d - half) as f64);
        let dev = princarg(f2 - f1 - omega * d as f64);
        // The two halves must add up to the whole (no unwrap ambiguity)...
        if princarg(dev_a + dev_b - dev).abs() > 0.1 {
            return None;
        }
        // ...and agree on the frequency: a steady fundamental, not a glide,
        // vibrato or beating that would make the average meaningless.
        let to_hz = |dev: f64, span: usize| f0 + dev * self.fs / (2.0 * std::f64::consts::PI * span as f64);
        let (fa, fb) = (to_hz(dev_a, half), to_hz(dev_b, d - half));
        if (1200.0 * (fa / fb).log2()).abs() > STEADY_CENTS {
            return None;
        }
        Some(to_hz(dev, d))
    }

    fn ensure_window(&mut self, l: usize) {
        if self.win.len() == l {
            return;
        }
        let (a0, a1, a2, a3) = (0.35875, 0.48829, 0.14128, 0.01168);
        self.win.clear();
        self.win.extend((0..l).map(|i| {
            let x = 2.0 * std::f64::consts::PI * (i as f64 + 0.5) / l as f64;
            a0 - a1 * x.cos() + a2 * (2.0 * x).cos() - a3 * (3.0 * x).cos()
        }));
        self.win_sum = self.win.iter().sum();
    }

    /// Windowed DFT at angular frequency `omega` (rad/sample), referenced to
    /// the window start. A rotating phasor replaces per-sample sin/cos; it is
    /// renormalised every 1024 samples so rounding cannot accumulate.
    fn dft(&self, x: &[f64], omega: f64) -> (f64, f64) {
        let (cs, sn) = (omega.cos(), -omega.sin());
        let (mut pr, mut pi) = (1.0f64, 0.0f64);
        let (mut sr, mut si) = (0.0, 0.0);
        for (i, (v, w)) in x.iter().zip(&self.win).enumerate() {
            let s = v * w;
            sr += s * pr;
            si += s * pi;
            let nr = pr * cs - pi * sn;
            pi = pr * sn + pi * cs;
            pr = nr;
            if i & 1023 == 1023 {
                let m = (pr * pr + pi * pi).sqrt();
                pr /= m;
                pi /= m;
            }
        }
        (sr, si)
    }
}

fn princarg(a: f64) -> f64 {
    let two_pi = 2.0 * std::f64::consts::PI;
    a - two_pi * (a / two_pi).round()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_fundamental_despite_a_louder_stretched_second_partial() {
        let fs = 48000.0;
        let f1 = 30.87 * (1.0f64 + 3e-4).sqrt();
        let x: Vec<f64> = (0..(0.5 * fs) as usize)
            .map(|i| {
                let t = i as f64 / fs;
                (1..=8)
                    .map(|k| {
                        let k = k as f64;
                        let fk = k * 30.87 * (1.0 + 3e-4 * k * k).sqrt();
                        let a = if k == 2.0 { 0.5 } else { 0.25 / k };
                        a * (2.0 * std::f64::consts::PI * fk * t + k).sin()
                    })
                    .sum()
            })
            .collect();
        let mut r = Refiner::new(fs);
        // Start from a coarse estimate 3 cents sharp, as the NSDF would give.
        let coarse = f1 * 2f64.powf(3.0 / 1200.0);
        assert!(r.span(coarse, 4800).is_none(), "too young to refine");
        let f = r.refine(&x, coarse, x.len()).expect("refined");
        let err = 1200.0 * (f / f1).log2();
        assert!(err.abs() < 0.1, "error {err} cents");
        // Early, shorter span: less precise but already far better than NSDF.
        let steady = r.span(coarse, (0.26 * fs) as usize).expect("short span available");
        let f = r.refine(&x[x.len() - steady..], coarse, steady).expect("refined early");
        let err = 1200.0 * (f / f1).log2();
        assert!(err.abs() < 0.3, "early error {err} cents");
    }
}
