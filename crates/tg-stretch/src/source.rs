//! Decoded audio plus the onset map the stretcher uses to keep attacks sharp.
//!
//! A phase vocoder smears transients because every overlapping analysis
//! window contains the attack at a different offset. The stretcher avoids
//! that by playing the frames around a strong onset at local speed 1.0 (see
//! `dsp::transient_context`), and for that it has to know where the onsets are *before*
//! it reaches them. The whole track is in memory, so we find them once, when
//! the track is imported, on the loader thread: a spectral-flux detector with
//! an adaptive threshold and peak picking, followed by a time-domain
//! refinement to a few milliseconds. The audio thread only looks them up.

use crate::fft::RealFft;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// One detected attack.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Onset {
    /// Source frame where the attack starts.
    pub position: f64,
    /// How far the spectral flux rose above its local average (1.0 = just
    /// at the threshold's base level; drum hits are typically 3-20).
    pub strength: f32,
}

/// Immutable, analysed audio for one audio track: interleaved stereo `i16`
/// at the output sample rate. Build it off the audio thread (the onset
/// analysis takes about 0.1 s per minute of audio on a fast desktop) and
/// share it with an `Arc`.
pub struct Source {
    samples: Arc<[i16]>,
    frames: usize,
    onsets: Box<[Onset]>,
    pub(crate) id: u64,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl Source {
    /// Wrap interleaved stereo samples (an odd trailing sample is ignored)
    /// and run the onset analysis. `sample_rate` scales the analysis windows.
    pub fn new(samples: impl Into<Arc<[i16]>>, sample_rate: u32) -> Source {
        let samples = samples.into();
        let frames = samples.len() / 2;
        let onsets = detect_onsets(&samples[..frames * 2], sample_rate.clamp(8_000, 384_000)).into_boxed_slice();
        Source { samples, frames, onsets, id: NEXT_ID.fetch_add(1, Ordering::Relaxed) }
    }

    /// Like [`Source::new`] but with a caller-provided onset list (sorted by
    /// position), e.g. to disable transient handling with an empty list.
    pub fn with_onsets(samples: impl Into<Arc<[i16]>>, mut onsets: Vec<Onset>) -> Source {
        let samples = samples.into();
        let frames = samples.len() / 2;
        onsets.retain(|o| o.position.is_finite() && o.strength.is_finite());
        onsets.sort_by(|a, b| a.position.total_cmp(&b.position));
        Source { samples, frames, onsets: onsets.into_boxed_slice(), id: NEXT_ID.fetch_add(1, Ordering::Relaxed) }
    }

    /// Number of stereo frames.
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// The interleaved stereo samples.
    pub fn samples(&self) -> &[i16] {
        &self.samples[..self.frames * 2]
    }

    /// Detected onsets, sorted by position.
    pub fn onsets(&self) -> &[Onset] {
        &self.onsets
    }
}

/// Spectral-flux onset detection on the mid signal.
///
/// * ~21 ms Hann windows, hop of a quarter window (~5 ms resolution);
/// * log-compressed magnitudes, so quiet hi-hats count as well as loud kicks;
/// * half-wave rectified flux (only rising energy is an attack);
/// * threshold = local mean over ±100 ms × 1.5 + a floor from the track's
///   overall flux, so steady dense material does not trigger everywhere;
/// * peaks must be local maxima over ±25 ms, and onsets at least 40 ms apart.
fn detect_onsets(samples: &[i16], sample_rate: u32) -> Vec<Onset> {
    let frames = samples.len() / 2;
    let n = pow2_near(sample_rate as f64 * 0.0213).clamp(256, 4096);
    let hop = n / 4;
    if frames < n {
        return Vec::new();
    }
    let mut fft = RealFft::new(n);
    let bins = fft.bins();
    let window: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos()).collect();
    let mut buf = vec![0.0f32; n];
    let (mut re, mut im) = (vec![0.0f32; bins], vec![0.0f32; bins]);
    let mut prev = vec![0.0f32; bins];
    // Ignore the lowest bins (rumble, DC) and weight nothing else: drums
    // live everywhere from the kick's click to the hats.
    let lo = ((30.0 * n as f64 / sample_rate as f64) as usize).max(1);
    let count = frames / hop + 1;
    let mut flux = vec![0.0f32; count];
    let scale = 1.0 / 32768.0;
    for (j, f) in flux.iter_mut().enumerate() {
        let start = (j * hop) as isize - (n / 2) as isize;
        for (i, b) in buf.iter_mut().enumerate() {
            let t = start + i as isize;
            *b = if t >= 0 && (t as usize) < frames {
                let t = t as usize;
                (samples[2 * t] as f32 + samples[2 * t + 1] as f32) * 0.5 * scale * window[i]
            } else {
                0.0
            };
        }
        fft.forward(&buf, &mut re, &mut im);
        let mut sum = 0.0;
        for k in lo..bins {
            let mag = (re[k] * re[k] + im[k] * im[k]).sqrt();
            let lm = (1.0 + 100.0 * mag).ln();
            let d = lm - prev[k];
            if d > 0.0 {
                sum += d;
            }
            prev[k] = lm;
        }
        *f = sum / (bins - lo) as f32;
    }
    let global = flux.iter().sum::<f32>() / count as f32;
    let avg_half = ((0.1 * sample_rate as f64) / hop as f64).round().max(1.0) as usize;
    let peak_half = ((0.025 * sample_rate as f64) / hop as f64).round().max(1.0) as usize;
    // prefix sums for the moving average
    let mut prefix = vec![0.0f64; count + 1];
    for j in 0..count {
        prefix[j + 1] = prefix[j] + flux[j] as f64;
    }
    let mut out: Vec<Onset> = Vec::new();
    let min_gap = 0.04 * sample_rate as f64;
    for j in 0..count {
        let f = flux[j];
        let (a, b) = (j.saturating_sub(peak_half), (j + peak_half + 1).min(count));
        if flux[a..b].iter().any(|&g| g > f) {
            continue;
        }
        let (a, b) = (j.saturating_sub(avg_half), (j + avg_half + 1).min(count));
        let mean = ((prefix[b] - prefix[a]) / (b - a) as f64) as f32;
        let base = mean * 1.5 + global * 0.5;
        if f <= base || f <= 1e-6 {
            continue;
        }
        let strength = f / (mean + global * 0.25 + 1e-9);
        let position = refine(samples, (j * hop) as isize, n, sample_rate);
        if let Some(last) = out.last_mut()
            && position - last.position < min_gap
        {
            if strength > last.strength {
                *last = Onset { position, strength };
            }
            continue;
        }
        out.push(Onset { position, strength });
    }
    out
}

/// Move a frame-resolution onset to the sample block where the energy jumps:
/// the 2 ms block (within the analysis window) whose high-passed level rises most over
/// the preceding ~6 ms. With log-compressed flux the peak frame can come
/// up to half a window before the attack, so the whole window is searched.
fn refine(samples: &[i16], center: isize, n: usize, sample_rate: u32) -> f64 {
    let frames = (samples.len() / 2) as isize;
    let blk = ((sample_rate as f64 * 0.002) as isize).max(16);
    let from = (center - n as isize / 2).max(0);
    let to = (center + n as isize / 2).min(frames);
    let energy = |s: isize| -> f64 {
        let mut e = 0.0;
        // first difference: attacks are broadband, while the waveform of a
        // decaying bass note or kick would otherwise fake level jumps
        for t in s.max(1)..(s + blk).min(frames) {
            let (t, p) = (t as usize, t as usize - 1);
            let v = samples[2 * t] as f64 + samples[2 * t + 1] as f64 - samples[2 * p] as f64 - samples[2 * p + 1] as f64;
            e += v * v;
        }
        e
    };
    // Rises out of near-silence are only meaningful relative to the
    // attack itself: floor the level at -30 dB below the loudest block.
    let step = (blk / 4).max(1);
    let mut loudest = 0.0f64;
    let mut s = from;
    while s + blk <= to {
        loudest = loudest.max(energy(s));
        s += step;
    }
    let floor = loudest * 1e-3 + 1.0;
    let mut best = (f64::MIN, center);
    let mut s = from;
    while s + blk <= to {
        let before = (energy(s - 3 * blk) + energy(s - 2 * blk) + energy(s - blk)) / 3.0;
        let score = (energy(s) + floor).ln() - (before + floor).ln();
        if score > best.0 {
            best = (score, s);
        }
        s += step;
    }
    best.1 as f64
}

/// The power of two closest (in log terms) to `x`.
pub(crate) fn pow2_near(x: f64) -> usize {
    let e = x.max(1.0).log2().round() as u32;
    1usize << e.min(30)
}
