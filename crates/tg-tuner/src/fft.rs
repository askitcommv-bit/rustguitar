//! A small in-place radix-2 complex FFT.
//!
//! The tuner needs exactly two things from an FFT: a fast autocorrelation of
//! a long window (the low B of a 5-string bass needs ~110 ms of audio, and a
//! time-domain autocorrelation of that is ~10 M multiply-adds per frame) and
//! a magnitude spectrum for the octave check. Both are fixed-size and run on
//! the analysis thread, so a plain iterative Cooley-Tukey with precomputed
//! twiddles is all we need; pulling in an FFT crate would cost download size
//! for no measurable gain. `f64` keeps the autocorrelation exact enough for
//! sub-cent parabolic interpolation.

pub(crate) struct Fft {
    n: usize,
    /// `e^{-2πik/n}` for `k < n/2`.
    twiddle: Vec<(f64, f64)>,
    /// Bit-reversed index of every position.
    rev: Vec<u32>,
}

impl Fft {
    /// An FFT of size `n` (a power of two, at least 2).
    pub fn new(n: usize) -> Self {
        assert!(n.is_power_of_two() && n >= 2, "FFT size must be a power of two");
        let bits = n.trailing_zeros();
        let twiddle = (0..n / 2)
            .map(|k| {
                let a = -2.0 * std::f64::consts::PI * k as f64 / n as f64;
                (a.cos(), a.sin())
            })
            .collect();
        let rev = (0..n as u32).map(|i| i.reverse_bits() >> (32 - bits)).collect();
        Fft { n, twiddle, rev }
    }

    pub fn len(&self) -> usize {
        self.n
    }

    /// Forward transform in place (no scaling).
    pub fn forward(&self, re: &mut [f64], im: &mut [f64]) {
        let n = self.n;
        assert!(re.len() == n && im.len() == n);
        for (i, &rev) in self.rev.iter().enumerate().take(n) {
            let j = rev as usize;
            if j > i {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut size = 2;
        while size <= n {
            let half = size / 2;
            let step = n / size;
            for start in (0..n).step_by(size) {
                for k in 0..half {
                    let (wr, wi) = self.twiddle[k * step];
                    let a = start + k;
                    let b = a + half;
                    let tr = re[b] * wr - im[b] * wi;
                    let ti = re[b] * wi + im[b] * wr;
                    re[b] = re[a] - tr;
                    im[b] = im[a] - ti;
                    re[a] += tr;
                    im[a] += ti;
                }
            }
            size *= 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_naive_dft() {
        let n = 64;
        let fft = Fft::new(n);
        let x: Vec<f64> = (0..n).map(|i| ((i * 7 % 13) as f64 - 6.0) * 0.1 + (i as f64 * 0.3).sin()).collect();
        let mut re = x.clone();
        let mut im = vec![0.0; n];
        fft.forward(&mut re, &mut im);
        for k in 0..n {
            let (mut sr, mut si) = (0.0, 0.0);
            for (t, v) in x.iter().enumerate() {
                let a = -2.0 * std::f64::consts::PI * (k * t) as f64 / n as f64;
                sr += v * a.cos();
                si += v * a.sin();
            }
            assert!((sr - re[k]).abs() < 1e-9 && (si - im[k]).abs() < 1e-9, "bin {k}");
        }
    }
}
