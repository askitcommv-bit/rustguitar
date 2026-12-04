//! A small real-input FFT (radix-2, `f32`), written for the stretcher.
//!
//! The phase vocoder spends most of its time here: six transforms of 4096
//! real samples per synthesis frame. Real input lets us run a complex FFT of
//! half the length and untangle the two interleaved halves afterwards, which
//! halves the work. Everything (twiddles, bit-reversal table, work buffers)
//! is allocated in [`RealFft::new`], so transforms never allocate and can run
//! inside the audio callback.
//!
//! Layout is structure-of-arrays (separate real and imaginary slices) so the
//! butterfly loops are plain slice arithmetic that the compiler vectorises.

use std::f64::consts::PI;

pub(crate) struct RealFft {
    /// Real transform length.
    n: usize,
    /// Complex transform length (`n / 2`).
    m: usize,
    /// Bit-reversed index of every complex position.
    rev: Box<[u32]>,
    /// Per-stage twiddles, stage with half-size `h` stored at `h - 1 .. 2h - 1`:
    /// `e^{-iπ j / h}`.
    tw_re: Box<[f32]>,
    tw_im: Box<[f32]>,
    /// Split twiddles `e^{-2πik / n}` for `k < m`.
    sp_re: Box<[f32]>,
    sp_im: Box<[f32]>,
    zr: Box<[f32]>,
    zi: Box<[f32]>,
}

impl RealFft {
    /// A transform of `n` real samples (`n` a power of two, at least 4).
    pub fn new(n: usize) -> RealFft {
        let n = n.max(4).next_power_of_two();
        let m = n / 2;
        let bits = m.trailing_zeros();
        let rev = (0..m as u32).map(|i| if bits == 0 { 0 } else { i.reverse_bits() >> (32 - bits) }).collect();
        let mut tw_re = vec![0.0f32; m.max(1)];
        let mut tw_im = vec![0.0f32; m.max(1)];
        let mut h = 1;
        while h < m {
            for j in 0..h {
                let a = -PI * j as f64 / h as f64;
                tw_re[h - 1 + j] = a.cos() as f32;
                tw_im[h - 1 + j] = a.sin() as f32;
            }
            h *= 2;
        }
        let (sp_re, sp_im): (Vec<f32>, Vec<f32>) = (0..m)
            .map(|k| {
                let a = -2.0 * PI * k as f64 / n as f64;
                (a.cos() as f32, a.sin() as f32)
            })
            .unzip();
        RealFft {
            n,
            m,
            rev,
            tw_re: tw_re.into(),
            tw_im: tw_im.into(),
            sp_re: sp_re.into(),
            sp_im: sp_im.into(),
            zr: vec![0.0; m].into(),
            zi: vec![0.0; m].into(),
        }
    }

    /// Number of spectrum bins (`n / 2 + 1`).
    pub fn bins(&self) -> usize {
        self.m + 1
    }

    /// Forward transform of `input` (length `n`) into `n / 2 + 1` bins,
    /// unnormalised (a full-scale sine of amplitude 1 peaks near `n / 4`).
    pub fn forward(&mut self, input: &[f32], re: &mut [f32], im: &mut [f32]) {
        let m = self.m;
        let (input, re, im) = (&input[..self.n], &mut re[..m + 1], &mut im[..m + 1]);
        // Pack even samples as real and odd samples as imaginary parts,
        // directly in bit-reversed order.
        for j in 0..m {
            let r = self.rev[j] as usize;
            self.zr[r] = input[2 * j];
            self.zi[r] = input[2 * j + 1];
        }
        complex_fft(&mut self.zr, &mut self.zi, &self.tw_re, &self.tw_im);
        let (zr, zi) = (&self.zr, &self.zi);
        re[0] = zr[0] + zi[0];
        im[0] = 0.0;
        re[m] = zr[0] - zi[0];
        im[m] = 0.0;
        for k in 1..m {
            let (ar, ai) = (zr[k], zi[k]);
            let (br, bi) = (zr[m - k], -zi[m - k]);
            // even part E = (a + b) / 2, odd part O = (a - b) / 2i
            let er = 0.5 * (ar + br);
            let ei = 0.5 * (ai + bi);
            let or = 0.5 * (ai - bi);
            let oi = -0.5 * (ar - br);
            let (wr, wi) = (self.sp_re[k], self.sp_im[k]);
            re[k] = er + wr * or - wi * oi;
            im[k] = ei + wr * oi + wi * or;
        }
    }

    /// Inverse transform of `n / 2 + 1` bins into `n` real samples, scaled by
    /// `n / 2` (callers fold the normalisation into their synthesis window).
    /// The imaginary parts of bin 0 and bin `n / 2` are ignored.
    pub fn inverse(&mut self, re: &[f32], im: &[f32], output: &mut [f32]) {
        let m = self.m;
        let (re, im, output) = (&re[..m + 1], &im[..m + 1], &mut output[..self.n]);
        // Rebuild the half-length complex spectrum Z = E + iO, written
        // swapped (re <-> im) so a forward FFT computes the inverse.
        for k in 0..m {
            let (ar, ai) = (re[k], if k == 0 { 0.0 } else { im[k] });
            let (br, bi) = (re[m - k], if k == 0 { 0.0 } else { -im[m - k] });
            let er = 0.5 * (ar + br);
            let ei = 0.5 * (ai + bi);
            let dr = 0.5 * (ar - br);
            let di = 0.5 * (ai - bi);
            // O = D * conj(W)
            let (wr, wi) = (self.sp_re[k], -self.sp_im[k]);
            let or = dr * wr - di * wi;
            let oi = dr * wi + di * wr;
            // Z = E + iO
            let zr = er - oi;
            let zi = ei + or;
            let r = self.rev[k] as usize;
            self.zr[r] = zi;
            self.zi[r] = zr;
        }
        complex_fft(&mut self.zr, &mut self.zi, &self.tw_re, &self.tw_im);
        for j in 0..m {
            output[2 * j] = self.zi[j];
            output[2 * j + 1] = self.zr[j];
        }
    }
}

/// In-place decimation-in-time FFT of bit-reverse-ordered input. On x86-64
/// CPUs with AVX2 and FMA (every desktop and laptop CPU since ~2013) the
/// same code is compiled a second time with those instructions enabled and
/// chosen at run time (`std` caches the CPUID check): about twice the
/// throughput, without raising the exe's minimum CPU.
fn complex_fft(zr: &mut [f32], zi: &mut [f32], tw_re: &[f32], tw_im: &[f32]) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
            // SAFETY: the CPU supports the features enabled on this function.
            unsafe { complex_fft_avx2(zr, zi, tw_re, tw_im) };
            return;
        }
    }
    complex_fft_body(zr, zi, tw_re, tw_im);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn complex_fft_avx2(zr: &mut [f32], zi: &mut [f32], tw_re: &[f32], tw_im: &[f32]) {
    complex_fft_body(zr, zi, tw_re, tw_im);
}

#[inline(always)]
fn complex_fft_body(zr: &mut [f32], zi: &mut [f32], tw_re: &[f32], tw_im: &[f32]) {
    let m = zr.len();
    if m < 2 {
        return;
    }
    // Stage 1 (twiddle 1) and stage 2 (twiddles 1, -i) fused: no multiplies.
    if m >= 4 {
        for (r, i) in zr.as_chunks_mut::<4>().0.iter_mut().zip(zi.as_chunks_mut::<4>().0.iter_mut()) {
            let (a0r, a0i, a1r, a1i) = (r[0] + r[1], i[0] + i[1], r[0] - r[1], i[0] - i[1]);
            let (a2r, a2i, a3r, a3i) = (r[2] + r[3], i[2] + i[3], r[2] - r[3], i[2] - i[3]);
            r[0] = a0r + a2r;
            i[0] = a0i + a2i;
            r[2] = a0r - a2r;
            i[2] = a0i - a2i;
            // a3 * (-i) = (a3i, -a3r)
            r[1] = a1r + a3i;
            i[1] = a1i - a3r;
            r[3] = a1r - a3i;
            i[3] = a1i + a3r;
        }
    } else {
        let (r0, r1, i0, i1) = (zr[0], zr[1], zi[0], zi[1]);
        zr[0] = r0 + r1;
        zr[1] = r0 - r1;
        zi[0] = i0 + i1;
        zi[1] = i0 - i1;
        return;
    }
    let mut h = 4;
    while h < m {
        let (wr, wi) = (&tw_re[h - 1..2 * h - 1], &tw_im[h - 1..2 * h - 1]);
        for (gr, gi) in zr.chunks_exact_mut(2 * h).zip(zi.chunks_exact_mut(2 * h)) {
            let (ar, br) = gr.split_at_mut(h);
            let (ai, bi) = gi.split_at_mut(h);
            for j in 0..h {
                let tr = br[j] * wr[j] - bi[j] * wi[j];
                let ti = br[j] * wi[j] + bi[j] * wr[j];
                br[j] = ar[j] - tr;
                bi[j] = ai[j] - ti;
                ar[j] += tr;
                ai[j] += ti;
            }
        }
        h *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naive(x: &[f32]) -> Vec<(f64, f64)> {
        let n = x.len();
        (0..=n / 2)
            .map(|k| {
                let mut s = (0.0, 0.0);
                for (t, &v) in x.iter().enumerate() {
                    let a = -2.0 * PI * (k * t) as f64 / n as f64;
                    s.0 += v as f64 * a.cos();
                    s.1 += v as f64 * a.sin();
                }
                s
            })
            .collect()
    }

    fn signal(n: usize) -> Vec<f32> {
        let mut seed = 12345u32;
        (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 8) as f32 / (1 << 24) as f32 - 0.5
            })
            .collect()
    }

    #[test]
    fn forward_matches_naive_dft() {
        for n in [4, 8, 16, 64, 512, 2048] {
            let x = signal(n);
            let mut f = RealFft::new(n);
            let (mut re, mut im) = (vec![0.0; n / 2 + 1], vec![0.0; n / 2 + 1]);
            f.forward(&x, &mut re, &mut im);
            let want = naive(&x);
            let scale = (n as f64).sqrt();
            for k in 0..=n / 2 {
                assert!((re[k] as f64 - want[k].0).abs() < 1e-4 * scale, "n {n} bin {k} re");
                assert!((im[k] as f64 - want[k].1).abs() < 1e-4 * scale, "n {n} bin {k} im");
            }
        }
    }

    #[test]
    fn inverse_round_trips() {
        for n in [4, 8, 32, 1024, 4096] {
            let x = signal(n);
            let mut f = RealFft::new(n);
            let (mut re, mut im) = (vec![0.0; n / 2 + 1], vec![0.0; n / 2 + 1]);
            let mut y = vec![0.0; n];
            f.forward(&x, &mut re, &mut im);
            f.inverse(&re, &im, &mut y);
            let s = 2.0 / n as f32;
            for t in 0..n {
                assert!((y[t] * s - x[t]).abs() < 1e-5, "n {n} sample {t}: {} vs {}", y[t] * s, x[t]);
            }
        }
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// `cargo test --release -p tg-stretch fft_speed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn fft_speed() {
        let n = 4096;
        let mut f = RealFft::new(n);
        let x: Vec<f32> = (0..n).map(|i| (i as f32 * 0.37).sin()).collect();
        let (mut re, mut im) = (vec![0.0; n / 2 + 1], vec![0.0; n / 2 + 1]);
        let mut y = vec![0.0; n];
        let iters = 20_000;
        let t = std::time::Instant::now();
        for _ in 0..iters {
            f.forward(&x, &mut re, &mut im);
            f.inverse(&re, &im, &mut y);
        }
        let us = t.elapsed().as_secs_f64() * 1e6 / (2 * iters) as f64;
        println!("real FFT {n}: {us:.2} us per transform ({})", y[5]);
    }
}
