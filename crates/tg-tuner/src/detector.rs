//! Per-frame pitch detection: McLeod's normalised square difference function
//! (NSDF) with parabolic peak interpolation, plus a spectral octave check.
//!
//! Why MPM: its normalisation makes the peak height a direct "how periodic is
//! this" score (the clarity), it needs only ~2 periods of signal, and its
//! key-maximum rule ("first peak within 90 % of the best one") already avoids
//! the classic sub-octave error of plain autocorrelation.
//!
//! What MPM alone gets wrong on real strings is the *upper* octave: when the
//! 2nd harmonic is several times stronger than the fundamental (thin laptop
//! mics, bass strings, bridge pickups), the NSDF peak at half the period gets
//! within 90 % of the true one and wins. A periodic signal is also periodic at
//! twice its period, so the NSDF itself cannot settle this; the spectrum can.
//! If the period we picked were really half the true one, the signal would
//! contain energy at the *odd* multiples of `f0 / 2`. We measure exactly that
//! in a Hann-windowed spectrum computed in the same FFT pass.

use crate::fft::Fft;

/// MPM key-maximum threshold: the first peak reaching this fraction of the
/// highest one is the period.
const KEY_THRESHOLD: f64 = 0.9;
/// Frames whose best NSDF peak is below this are not pitched at all.
const MIN_PEAK: f64 = 0.4;
/// Highest frequency considered by the octave check (harmonics above this
/// are mostly fizz, noise and inharmonic partials).
const OCTAVE_CHECK_MAX_HZ: f64 = 5000.0;
/// Energy at the in-between partials, relative to the energy at the
/// partials of the picked pitch, that proves a lower pitch (-15 dB: real
/// strings never have odd harmonics that weak *and* clearly peaked).
const SUBHARMONIC_RATIO: f64 = 0.03;
/// Those in-between partials must also stand this far above the spectrum
/// between them (power ratio), so leakage and noise never count.
const SUBHARMONIC_CONTRAST: f64 = 3.0;

/// Spectral evidence for a lower octave (see [`Detector::subharmonics`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Evidence {
    /// Clearly peaked partials between the picked ones: the pitch is lower.
    Present,
    /// Nothing there: the picked pitch is right (or physically
    /// indistinguishable from the lower one).
    Absent,
    /// Something, but not enough to decide.
    Unclear,
    /// The analysed segment is too short to resolve the partials.
    Unresolved,
}

/// Result of one analysis frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FramePitch {
    /// Fundamental in Hz (after the octave check).
    pub freq: f64,
    /// NSDF peak height, 0..1: how periodic the frame is.
    pub clarity: f64,
    /// How well the frame also supports half this frequency: NSDF at twice
    /// the period relative to the chosen peak. 0 when out of range or when
    /// the spectrum settles the question (clearly no in-between partials),
    /// so the octave guard can only fold down when it is truly ambiguous.
    pub sub_support: f64,
    /// How well the frame supports double this frequency: NSDF at half the
    /// period relative to the chosen peak. 0 when the spectrum shows odd
    /// harmonics of this frequency (then it cannot be the octave above).
    pub sup_support: f64,
    /// When the spectral check moved the pitch down: the NSDF's original
    /// frequency and the evidence ratio. A moderate ratio can come from an
    /// attack thump or body resonance, so the octave guard may undo the fold
    /// when only the original lands on one of the instrument's strings.
    pub folded_from: Option<(f64, f64)>,
}

pub(crate) struct Detector {
    fs: f64,
    window: usize,
    min_lag: usize,
    max_lag: usize,
    /// Per frame: samples of the window that belong to the current note,
    /// and the longest lag they allow.
    valid: usize,
    lag_limit: usize,
    fft: Fft,
    re: Vec<f64>,
    im: Vec<f64>,
    /// Power spectrum of the rectangular window (for the autocorrelation).
    power_rect: Vec<f64>,
    /// Power spectrum of the Hann-windowed frame, bins `0..=n/2`.
    power_hann: Vec<f64>,
    hann: Vec<f64>,
    nsdf: Vec<f64>,
    x: Vec<f64>,
}

impl Detector {
    /// A detector for `min_hz..=max_hz` at sample rate `fs`.
    ///
    /// The window holds three periods of the lowest note, so even at the
    /// longest lag the NSDF still compares two full periods.
    pub fn new(fs: f64, min_hz: f64, max_hz: f64) -> Self {
        let max_lag = (fs / min_hz).ceil() as usize + 2;
        let min_lag = ((fs / max_hz).floor() as usize).max(2);
        let window = (3.0 * fs / min_hz).ceil() as usize;
        let n = (window + max_lag + 2).next_power_of_two();
        let hann = (0..window).map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * (i as f64 + 0.5) / window as f64).cos()).collect();
        Detector {
            fs,
            window,
            min_lag,
            max_lag,
            valid: window,
            lag_limit: max_lag,
            fft: Fft::new(n),
            re: vec![0.0; n],
            im: vec![0.0; n],
            power_rect: vec![0.0; n],
            power_hann: vec![0.0; n / 2 + 1],
            hann,
            nsdf: vec![0.0; max_lag + 2],
            x: vec![0.0; window],
        }
    }

    /// Number of samples [`Detector::detect`] expects.
    pub fn window_len(&self) -> usize {
        self.window
    }

    /// Detect the pitch of the newest `window_len()` samples, of which only
    /// the last `valid` belong to the current note.
    ///
    /// Right after a pluck the analyzer passes the samples since the onset
    /// as `valid`: everything older (room noise, the previous note) is
    /// zeroed, which leaves the NSDF exact over the remaining segment. A low
    /// string then locks as soon as ~1.5 periods have arrived instead of
    /// waiting for the old audio to scroll out of the 110 ms window.
    pub fn detect(&mut self, frame: &[f64], valid: usize) -> Option<FramePitch> {
        let w = self.window;
        debug_assert_eq!(frame.len(), w);
        let valid = valid.clamp(1, w);
        let start = w - valid;
        let mean = frame[start..].iter().sum::<f64>() / valid as f64;
        self.x[..start].fill(0.0);
        for (d, s) in self.x[start..].iter_mut().zip(&frame[start..]) {
            *d = s - mean;
        }
        let energy: f64 = self.x[start..].iter().map(|v| v * v).sum();
        if energy < 1e-12 * valid as f64 {
            return None;
        }
        // A shortened (post-onset) segment must still hold 1.5 periods of
        // the longest lag we search.
        self.lag_limit = self.max_lag.min(valid * 2 / 3);
        if self.lag_limit < self.min_lag + 2 {
            return None;
        }
        self.valid = valid;
        self.spectra();
        self.compute_nsdf(energy);
        let (lag, clarity) = self.pick_period()?;
        let mut period = lag;
        let top = (self.lag_limit - 1) as f64;
        // Octave check: is the true period 2x or 3x the one we picked?
        let mut folded_from = None;
        for d in [2usize, 3] {
            let candidate = period * d as f64;
            if candidate > top {
                continue;
            }
            let support = self.nsdf_peak_near(candidate, 0.03).unwrap_or(0.0);
            if support < 0.85 * clarity {
                continue;
            }
            if self.subharmonics(self.fs / period, d) == Evidence::Present {
                let (ratio, _) = self.subharmonic_evidence(self.fs / period, d);
                folded_from = Some((self.fs / period, ratio));
                period = candidate;
                break;
            }
        }
        // The reverse error: MPM picked twice the period (in a noisy attack
        // the peak at T can fall below 90 % of the one at 2T). If
        // the spectrum has nothing at the odd harmonics of the picked pitch,
        // the signal repeats every half period: the pitch is an octave up.
        if period == lag && 0.5 * period >= self.min_lag as f64 && self.subharmonics(2.0 * self.fs / period, 2) == Evidence::Absent {
            let half_peak = self.nsdf_peak_near(0.5 * period, 0.03).unwrap_or(0.0);
            if half_peak >= 0.7 * clarity {
                period *= 0.5;
            }
        }
        let freq = self.fs / period;
        let peak = self.nsdf_peak_near(period, 0.01).unwrap_or(clarity).max(1e-9);
        // Half the frequency is an alternative for the octave guard only when
        // the spectrum cannot rule it out (in-between partials neither
        // clearly present, which would have folded above, nor clearly absent).
        let sub_support = if 2.0 * period <= top && self.subharmonics(freq, 2) == Evidence::Unclear {
            self.nsdf_peak_near(2.0 * period, 0.03).unwrap_or(0.0) / peak
        } else {
            0.0
        };
        // Double the frequency is only an alternative if the spectrum shows
        // no odd harmonics of `freq` (the fundamental, 3rd, 5th, ...).
        let half = 0.5 * period;
        let sup_support = if half >= (self.min_lag as f64 - 1.0).max(2.0) && self.subharmonics(2.0 * freq, 2) != Evidence::Present {
            self.nsdf_value_near(half, 0.03) / peak
        } else {
            0.0
        };
        Some(FramePitch { freq, clarity: peak.min(1.0), sub_support, sup_support, folded_from })
    }

    /// What the spectrum says about the pitch being `f0 / d` rather than
    /// `f0`.
    fn subharmonics(&self, f0: f64, d: usize) -> Evidence {
        let sub = f0 / d as f64;
        // The in-between partials sit `sub` Hz from the partials of `f0`; the
        // window's main lobe must be clearly narrower than that, which a
        // short post-onset segment may not be yet.
        let lobe_hz = 2.0 * self.fs / self.valid as f64;
        if lobe_hz > 0.7 * sub {
            return Evidence::Unresolved;
        }
        let (ratio, contrast) = self.subharmonic_evidence(f0, d);
        if ratio >= SUBHARMONIC_RATIO && contrast >= SUBHARMONIC_CONTRAST {
            Evidence::Present
        } else if ratio < 0.1 * SUBHARMONIC_RATIO {
            Evidence::Absent
        } else {
            Evidence::Unclear
        }
    }

    /// One complex FFT gives both spectra: the plain frame goes in the real
    /// part, the Hann-windowed frame in the imaginary part, and the two are
    /// separated by conjugate symmetry.
    fn spectra(&mut self) {
        let n = self.fft.len();
        let w = self.window;
        let start = w - self.valid;
        self.re[..w].copy_from_slice(&self.x);
        self.re[w..].fill(0.0);
        self.im[..start].fill(0.0);
        if start == 0 {
            for i in 0..w {
                self.im[i] = self.x[i] * self.hann[i];
            }
        } else {
            // Short post-onset segment: window just the segment.
            let len = self.valid as f64;
            for i in start..w {
                let h = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * ((i - start) as f64 + 0.5) / len).cos();
                self.im[i] = self.x[i] * h;
            }
        }
        self.im[w..].fill(0.0);
        self.fft.forward(&mut self.re, &mut self.im);
        for k in 0..n {
            let j = (n - k) % n;
            let (zr, zi) = (self.re[k], self.im[k]);
            let (cr, ci) = (self.re[j], -self.im[j]);
            // A = (Z + conj Z[n-k]) / 2 ; B = (Z - conj Z[n-k]) / 2i
            let (ar, ai) = (0.5 * (zr + cr), 0.5 * (zi + ci));
            self.power_rect[k] = ar * ar + ai * ai;
            if k <= n / 2 {
                let (dr, di) = (zr - cr, zi - ci);
                let (br, bi) = (0.5 * di, -0.5 * dr);
                self.power_hann[k] = br * br + bi * bi;
            }
        }
    }

    /// NSDF n(τ) = 2 r(τ) / m(τ), with r from the inverse FFT of the power
    /// spectrum and m updated incrementally.
    fn compute_nsdf(&mut self, energy: f64) {
        let n = self.fft.len();
        self.re.copy_from_slice(&self.power_rect);
        self.im.fill(0.0);
        // The power spectrum is real and even, so the forward FFT equals the
        // inverse one up to the 1/n scale.
        self.fft.forward(&mut self.re, &mut self.im);
        let scale = 1.0 / n as f64;
        let w = self.window;
        let mut m = 2.0 * energy;
        self.nsdf[0] = 1.0;
        for tau in 1..self.nsdf.len().min(w) {
            m -= self.x[tau - 1] * self.x[tau - 1] + self.x[w - tau] * self.x[w - tau];
            self.nsdf[tau] = if m > 1e-12 { (2.0 * self.re[tau] * scale / m).clamp(-1.0, 1.0) } else { 0.0 };
        }
    }

    /// MPM peak picking. Returns the interpolated period (samples) and the
    /// peak height.
    fn pick_period(&self) -> Option<(f64, f64)> {
        let n = &self.nsdf;
        let last = self.lag_limit;
        // Skip the lobe around lag 0.
        let mut tau = 1;
        while tau < last && n[tau] > 0.0 {
            tau += 1;
        }
        let mut best = f64::MIN;
        let mut keys: [(usize, f64); 64] = [(0, 0.0); 64];
        let mut count = 0;
        let mut region_max: Option<(usize, f64)> = None;
        while tau < last {
            let v = n[tau];
            if v > 0.0 {
                if region_max.is_none_or(|(_, m)| v > m) {
                    region_max = Some((tau, v));
                }
            } else if let Some(k) = region_max.take() {
                push_key(&mut keys, &mut count, k, self.min_lag, &mut best);
            }
            tau += 1;
        }
        // A region still open at the end only counts if its maximum is a
        // real local peak, not the rising edge cut off by the lag limit.
        if let Some(k) = region_max
            && k.0 + 1 < last
        {
            push_key(&mut keys, &mut count, k, self.min_lag, &mut best);
        }
        if count == 0 || best < MIN_PEAK {
            return None;
        }
        let (t, _) = keys[..count].iter().copied().find(|&(_, v)| v >= KEY_THRESHOLD * best)?;
        let (p, v) = parabolic(n, t);
        Some((p, v))
    }

    /// Interpolated NSDF peak height within `±tol` (relative) of `lag`.
    fn nsdf_peak_near(&self, lag: f64, tol: f64) -> Option<f64> {
        let lo = ((lag * (1.0 - tol)).floor() as usize).max(1);
        let hi = ((lag * (1.0 + tol)).ceil() as usize).min(self.nsdf.len() - 2);
        if lo > hi {
            return None;
        }
        let t = (lo..=hi).max_by(|&a, &b| self.nsdf[a].total_cmp(&self.nsdf[b]))?;
        Some(parabolic(&self.nsdf, t).1)
    }

    /// Like [`Self::nsdf_peak_near`] but tolerates "no peak" (returns the
    /// plain maximum, possibly negative).
    fn nsdf_value_near(&self, lag: f64, tol: f64) -> f64 {
        self.nsdf_peak_near(lag, tol).unwrap_or(0.0)
    }

    /// Energy at the multiples of `f0 / d` that are *not* multiples of `f0`,
    /// relative to the energy at the multiples of `f0` (`ratio`), and how far
    /// those peaks stand above the spectrum between them (`contrast`).
    fn subharmonic_evidence(&self, f0: f64, d: usize) -> (f64, f64) {
        let n = self.fft.len() as f64;
        let bin_hz = self.fs / n;
        let sub = f0 / d as f64;
        let f_lim = OCTAVE_CHECK_MAX_HZ.min(0.45 * self.fs);
        let lobe = 2.0 * n / self.valid as f64; // Hann main-lobe half width, bins
        let (mut e_other, mut e_mult, mut e_bg) = (0.0, 0.0, 0.0);
        let (mut n_other, mut n_bg) = (0usize, 0usize);
        let max_k = 8 * d;
        for k in 1..=max_k {
            let f = k as f64 * sub;
            if f > f_lim {
                break;
            }
            let b = f / bin_hz;
            // Real strings are slightly inharmonic, so allow a little drift,
            // but never so much that we reach the neighbouring position.
            let half = (lobe.max(0.015 * b)).min(0.25 * sub / bin_hz).max(1.0);
            let p = self.peak_power(b, half);
            if k % d == 0 {
                e_mult += p;
            } else {
                e_other += p;
                n_other += 1;
            }
            let bg = self.power_at(b + 0.5 * sub / bin_hz);
            e_bg += bg;
            n_bg += 1;
        }
        if e_mult <= 0.0 || n_other == 0 {
            return (0.0, 0.0);
        }
        let ratio = e_other / e_mult;
        let avg_bg = e_bg / n_bg.max(1) as f64;
        let contrast = if avg_bg > 0.0 { (e_other / n_other as f64) / avg_bg } else { f64::INFINITY };
        (ratio, contrast)
    }

    fn peak_power(&self, bin: f64, half: f64) -> f64 {
        let last = self.power_hann.len() - 1;
        let lo = ((bin - half).floor().max(0.0) as usize).min(last);
        let hi = ((bin + half).ceil() as usize).min(last);
        self.power_hann[lo..=hi].iter().copied().fold(0.0, f64::max)
    }

    fn power_at(&self, bin: f64) -> f64 {
        let last = self.power_hann.len() - 1;
        let b = (bin.round() as usize).min(last);
        let lo = b.saturating_sub(1);
        let hi = (b + 1).min(last);
        self.power_hann[lo..=hi].iter().sum::<f64>() / (hi - lo + 1) as f64
    }
}

fn push_key(keys: &mut [(usize, f64); 64], count: &mut usize, k: (usize, f64), min_lag: usize, best: &mut f64) {
    if k.0 + 1 < min_lag || *count == keys.len() {
        return;
    }
    keys[*count] = k;
    *count += 1;
    *best = best.max(k.1);
}

/// Vertex of the parabola through `n[t-1], n[t], n[t+1]`.
fn parabolic(n: &[f64], t: usize) -> (f64, f64) {
    if t == 0 || t + 1 >= n.len() {
        return (t as f64, n[t]);
    }
    let (a, b, c) = (n[t - 1], n[t], n[t + 1]);
    let denom = a - 2.0 * b + c;
    if denom >= 0.0 {
        return (t as f64, b);
    }
    let delta = (0.5 * (a - c) / denom).clamp(-0.5, 0.5);
    (t as f64 + delta, b - 0.25 * (a - c) * delta)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(fs: f64, f: f64, len: usize) -> Vec<f64> {
        (0..len).map(|i| (2.0 * std::f64::consts::PI * f * i as f64 / fs).sin() * 0.5).collect()
    }

    fn cents(a: f64, b: f64) -> f64 {
        1200.0 * (a / b).log2()
    }

    #[test]
    fn sine_is_detected_within_a_fraction_of_a_cent() {
        let fs = 48000.0;
        let mut d = Detector::new(fs, 27.0, 1400.0);
        for f in [30.87, 41.2, 82.41, 110.0, 196.0, 329.63, 659.26, 1318.5] {
            let x = sine(fs, f, d.window_len());
            let p = d.detect(&x, x.len()).expect("pitched");
            assert!(cents(p.freq, f).abs() < 0.5, "{f} Hz -> {} Hz", p.freq);
            assert!(p.clarity > 0.99);
        }
    }

    #[test]
    fn strong_second_harmonic_does_not_jump_an_octave() {
        let fs = 48000.0;
        let mut d = Detector::new(fs, 27.0, 1400.0);
        for f in [30.87, 41.2, 82.41, 146.83] {
            let x: Vec<f64> = (0..d.window_len())
                .map(|i| {
                    let t = i as f64 / fs;
                    let w = 2.0 * std::f64::consts::PI * f * t;
                    0.1 * w.sin() + 0.6 * (2.0 * w + 0.3).sin() + 0.2 * (3.0 * w + 1.0).sin() + 0.3 * (4.0 * w).sin()
                })
                .collect();
            let p = d.detect(&x, x.len()).expect("pitched");
            assert!(cents(p.freq, f).abs() < 2.0, "{f} Hz -> {} Hz", p.freq);
        }
    }

    #[test]
    fn white_noise_is_unpitched_or_unclear() {
        let fs = 48000.0;
        let mut d = Detector::new(fs, 27.0, 1400.0);
        let mut seed = 12345u32;
        let x: Vec<f64> = (0..d.window_len())
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 8) as f64 / (1u32 << 24) as f64 - 0.5
            })
            .collect();
        if let Some(p) = d.detect(&x, x.len()) {
            assert!(p.clarity < 0.6, "noise clarity {}", p.clarity);
        }
    }
}
