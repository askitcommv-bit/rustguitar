//! Streaming pre-filters for the analysis thread.

/// Second-order Butterworth high-pass (RBJ cookbook), transposed direct
/// form II. Removes DC offset (cheap USB mics often have one) and rumble
/// below the lowest string, which would otherwise dominate the
/// autocorrelation at long lags.
pub(crate) struct HighPass {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl HighPass {
    pub fn new(fs: f64, cutoff: f64) -> Self {
        let w0 = 2.0 * std::f64::consts::PI * cutoff / fs;
        let alpha = w0.sin() / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let c = w0.cos();
        let a0 = 1.0 + alpha;
        HighPass {
            b0: (1.0 + c) / 2.0 / a0,
            b1: -(1.0 + c) / a0,
            b2: (1.0 + c) / 2.0 / a0,
            a1: -2.0 * c / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    pub fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Integer-factor decimator with a windowed-sinc low-pass.
///
/// Pitch detection gains nothing above ~48 kHz, but the cost of the analysis
/// window grows with the rate, so 88.2/96/176.4/192 kHz interfaces are brought
/// down by 2 or 4 first. At factor 1 it is a pass-through.
pub(crate) struct Decimator {
    factor: usize,
    taps: Vec<f64>,
    hist: Vec<f64>,
    pos: usize,
    phase: usize,
}

impl Decimator {
    /// Factor that brings `fs_in` to at most 50 kHz.
    pub fn factor_for(fs_in: f64) -> usize {
        let mut f = 1;
        while fs_in / f as f64 > 50_000.0 {
            f *= 2;
        }
        f
    }

    pub fn new(factor: usize) -> Self {
        let factor = factor.max(1);
        let taps = if factor == 1 {
            vec![1.0]
        } else {
            let n = 16 * factor + 1;
            let fc = 0.45 / factor as f64; // cycles/sample, a bit below the new Nyquist
            let mid = (n / 2) as f64;
            let mut t: Vec<f64> = (0..n)
                .map(|i| {
                    let x = i as f64 - mid;
                    let sinc = if x == 0.0 { 2.0 * fc } else { (2.0 * std::f64::consts::PI * fc * x).sin() / (std::f64::consts::PI * x) };
                    let w = 0.42 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos()
                        + 0.08 * (4.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos();
                    sinc * w
                })
                .collect();
            let sum: f64 = t.iter().sum();
            t.iter_mut().for_each(|v| *v /= sum);
            t
        };
        let len = taps.len();
        Decimator { factor, taps, hist: vec![0.0; len], pos: 0, phase: 0 }
    }

    /// Push one input sample; returns an output sample every `factor` inputs.
    #[inline]
    pub fn push(&mut self, x: f64) -> Option<f64> {
        if self.factor == 1 {
            return Some(x);
        }
        let n = self.hist.len();
        self.hist[self.pos] = x;
        self.pos = (self.pos + 1) % n;
        self.phase += 1;
        if self.phase < self.factor {
            return None;
        }
        self.phase = 0;
        // hist[pos] is now the oldest sample.
        let mut acc = 0.0;
        for (k, t) in self.taps.iter().enumerate() {
            acc += t * self.hist[(self.pos + k) % n];
        }
        Some(acc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_pass_removes_dc_and_keeps_low_b() {
        let fs = 48000.0;
        let mut hp = HighPass::new(fs, 18.0);
        let mut peak: f64 = 0.0;
        for i in 0..(fs as usize) {
            let x = 0.5 + 0.3 * (2.0 * std::f64::consts::PI * 30.87 * i as f64 / fs).sin();
            let y = hp.process(x);
            if i > fs as usize / 2 {
                peak = peak.max(y.abs());
            }
        }
        assert!(peak > 0.25 && peak < 0.31, "30.87 Hz kept, DC removed: {peak}");
    }

    #[test]
    fn decimator_passes_band_and_rejects_alias() {
        let fs = 192000.0;
        let f = Decimator::factor_for(fs);
        assert_eq!(f, 4);
        for (freq, expect_pass) in [(1000.0, true), (40000.0, false)] {
            let mut d = Decimator::new(f);
            let out: Vec<f64> =
                (0..19200).filter_map(|i| d.push((2.0 * std::f64::consts::PI * freq * i as f64 / fs).sin())).skip(100).collect();
            let peak = out.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            assert_eq!(peak > 0.9, expect_pass, "{freq} Hz peak {peak}");
            if !expect_pass {
                assert!(peak < 0.01);
            }
        }
        assert_eq!(Decimator::factor_for(48000.0), 1);
        assert_eq!(Decimator::factor_for(96000.0), 2);
    }
}
