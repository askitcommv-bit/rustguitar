//! The phase vocoder: one synthesis frame at a time.
//!
//! # Why a phase vocoder, and which one
//!
//! On full mixes, waveform-similarity methods (WSOLA, as in sox `tempo` and
//! ffmpeg `atempo`) have to pick one splice lag that suits every instrument
//! at once; with several pitched sources that is impossible, and the result
//! at 0.5x is doubling and beating. A phase vocoder treats every frequency
//! bin separately, so it has no such conflict. Its classic failures are
//! "phasiness" (partials whose phases drift apart, a metallic, reverberant
//! colour) and smeared attacks. This implementation addresses both:
//!
//! * **Phase increments from a pair of analysis frames.** For a synthesis
//!   frame read at source position `a`, we transform the source at `a` *and*
//!   at `a - hop`. The phase advance over exactly one synthesis hop is then
//!   measured directly, with no unwrapping and no frequency estimate that
//!   can be wrong. It is purely local, so variable speed, small position
//!   corrections and the transient time-warp below need no special state.
//!   At local speed 1.0 the two frames coincide and the original is
//!   reproduced.
//! * **One rotation per bin for both channels.** Instead of a synthesis
//!   phase per channel we keep a per-bin rotation `R` (synthesis phase minus
//!   analysis phase) and apply it to left and right alike. The inter-channel
//!   phase and level differences of every bin are therefore preserved
//!   exactly in every frame: the stereo image cannot wander. The rotation
//!   increment is measured from both channels at once (energy-weighted), so
//!   side-only (anti-phase) content is handled as well as centre content.
//! * **Phase-gradient heap integration** ("Phase Vocoder Done Right",
//!   Průša & Holighaus 2017), in rotation form. Bins are visited from the
//!   loudest down. Each bin either continues its own rotation in time, or,
//!   when a louder neighbour in the same frame was reached first, copies that
//!   neighbour's rotation (Laroche-Dolson identity phase locking, generalised
//!   from fixed peak regions to whatever the magnitudes say). Partials keep
//!   their side lobes coherent (no phasiness), and at an attack, where the
//!   current frame is louder than the previous one, coherence is propagated
//!   across frequency, which keeps the attack compact.
//! * **Transient lock.** See [`transient_context`]: frames whose window holds a strong
//!   onset are read at local speed 1.0, so every overlapping frame places the
//!   attack on the same output sample (no flam, no smear) and the attack
//!   lands exactly on its score time.

use crate::fft::RealFft;
use crate::source::{Onset, Source};
use crate::voice::Voice;

/// i16 to float.
const SCALE: f32 = 1.0 / 32768.0;
/// Bins quieter than this (power, relative to the frame's loudest) are not
/// worth a phase decision: they keep their time-propagated rotation.
const TOLERANCE: f32 = 1e-7;
const BUCKETS: usize = 256;
const NIL: u32 = u32::MAX;

/// Sizes and timings, all derived from the sample rate.
pub(crate) struct Params {
    pub sample_rate: f64,
    pub n: usize,
    pub half: i64,
    pub hop: i64,
    pub bins: usize,
    /// Half-width (output frames) of the speed-1.0 region around an onset.
    pub lock: f64,
    pub ring: usize,
    pub mask: usize,
    /// How far ahead of the output clock every voice keeps its ring complete.
    pub lookahead: i64,
    pub chunk: usize,
    pub fade_jump: u32,
    pub fade_start: u32,
    pub fade_stop: u32,
    pub fade_mode: u32,
    /// A cue further than this (source frames) from the predicted position
    /// is a jump.
    pub jump_threshold: f64,
    pub converge_timeout: i64,
    pub transient_lock: bool,
    pub phase_lock: bool,
    /// Pre-echo gate: starts this many source frames before an onset...
    pub gate_lead: f64,
    /// ...and fades to zero over this many.
    pub gate_fade: f64,
}

/// Knobs for experiments and measurements; the defaults are the tuned
/// configuration and the only one the app should use.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct Tuning {
    /// Analysis window length in milliseconds (rounded to a power of two).
    pub window_ms: f64,
    /// Windows overlapping each output sample (hop = window / overlap).
    pub overlap: usize,
    pub transient_lock: bool,
    pub phase_lock: bool,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning { window_ms: 85.0, overlap: 8, transient_lock: true, phase_lock: true }
    }
}

impl Params {
    pub fn new(sample_rate: u32, tuning: &Tuning) -> Params {
        let sr = sample_rate as f64;
        let n = crate::source::pow2_near(sr * tuning.window_ms.clamp(5.0, 400.0) / 1000.0).clamp(256, 32768);
        let overlap = tuning.overlap.clamp(4, 32).next_power_of_two();
        let hop = (n / overlap) as i64;
        let ms = |x: f64| (sr * x / 1000.0).round() as u32;
        let fade_mode = ms(35.0);
        let fade_jump = ms(10.0);
        let fade_start = ms(3.0);
        // Fading voices keep computing while they play, so the lookahead is
        // only needed when the caller swaps the `Source` (the old one may be
        // gone): that fade uses the 3 ms start length. Every frame of
        // lookahead is a frame more to compute in the callback that starts
        // a voice, so keep it short.
        let lookahead = fade_start as i64 + 16;
        let chunk = 512;
        let ring = (n + hop as usize + lookahead as usize + chunk + 16).next_power_of_two();
        Params {
            sample_rate: sr,
            n,
            half: (n / 2) as i64,
            hop,
            bins: n / 2 + 1,
            lock: (n / 4) as f64,
            ring,
            mask: ring - 1,
            lookahead,
            chunk,
            fade_jump,
            fade_start,
            fade_stop: ms(10.0),
            fade_mode,
            jump_threshold: sr * 0.002,
            converge_timeout: (sr * 2.5) as i64,
            transient_lock: tuning.transient_lock,
            phase_lock: tuning.phase_lock,
            gate_lead: sr * 0.0015,
            gate_fade: sr * 0.001,
        }
    }
}

/// Scratch shared by all voices (only one frame is computed at a time).
pub(crate) struct Dsp {
    pub p: Params,
    fft: RealFft,
    /// Analysis window, with the i16 scale folded in.
    wa: Box<[f32]>,
    /// Synthesis window, with the overlap-add and FFT normalisation folded in.
    ws: Box<[f32]>,
    /// Copy-frame window: a frame with all rotations at 1 reproduces its
    /// input, so its output is the analysis-windowed input times this.
    wc: Box<[f32]>,
    /// Overlap-add weight of one frame (analysis x synthesis window,
    /// normalised so a full overlap sums to 1).
    ww: Box<[f32]>,
    /// Per-sample pre-echo gate of the current frame (1 = keep).
    gate: Box<[f32]>,
    ones: Box<[f32]>,
    fl: Box<[f32]>,
    fr: Box<[f32]>,
    xl_re: Box<[f32]>,
    xl_im: Box<[f32]>,
    xr_re: Box<[f32]>,
    xr_im: Box<[f32]>,
    bl_re: Box<[f32]>,
    bl_im: Box<[f32]>,
    br_re: Box<[f32]>,
    br_im: Box<[f32]>,
    y_re: Box<[f32]>,
    y_im: Box<[f32]>,
    mag: Box<[f32]>,
    done: Box<[bool]>,
    heads: Box<[u32]>,
    next: Box<[u32]>,
    ease_cos: Box<[f32]>,
    ease_sin: Box<[f32]>,
}

impl Dsp {
    pub fn new(p: Params) -> Dsp {
        let n = p.n;
        let bins = p.bins;
        let hann: Vec<f32> = (0..n).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()) as f32).collect();
        // Overlap-add gain of analysis x synthesis windows at this hop.
        let hop = p.hop as usize;
        let cola: f64 = (0..n / hop).map(|k| (hann[k * hop] as f64).powi(2)).sum::<f64>().max(1e-9);
        let norm = 1.0 / (cola * (n / 2) as f64);
        let wa = hann.iter().map(|&w| w * SCALE).collect();
        let ws = hann.iter().map(|&w| (w as f64 * norm) as f32).collect();
        let ww = hann.iter().map(|&w| ((w as f64).powi(2) / cola) as f32).collect();
        let wc = hann.iter().map(|&w| (w as f64 / cola) as f32).collect();
        // Easing back to the original phases (speed returns to 1.0): at most
        // ~10 cents of momentary pitch offset per bin, and at least fast
        // enough to finish within ~2 s for the lowest bins.
        let cents = 2f64.powf(10.0 / 1200.0) - 1.0;
        let frames_2s = 2.0 * p.sample_rate / hop as f64;
        let min_step = std::f64::consts::PI / frames_2s.max(1.0);
        let (ease_cos, ease_sin): (Vec<f32>, Vec<f32>) = (0..bins)
            .map(|k| {
                let d = (2.0 * std::f64::consts::PI * cents * k as f64 * hop as f64 / n as f64).max(min_step);
                (d.cos() as f32, d.sin() as f32)
            })
            .unzip();
        let z = || vec![0.0f32; bins].into_boxed_slice();
        Dsp {
            fft: RealFft::new(n),
            wa,
            ws,
            wc,
            ww,
            gate: vec![1.0; n].into(),
            ones: vec![1.0; n].into(),
            fl: vec![0.0; n].into(),
            fr: vec![0.0; n].into(),
            xl_re: z(),
            xl_im: z(),
            xr_re: z(),
            xr_im: z(),
            bl_re: z(),
            bl_im: z(),
            br_re: z(),
            br_im: z(),
            y_re: z(),
            y_im: z(),
            mag: z(),
            done: vec![false; bins].into(),
            heads: vec![NIL; BUCKETS].into(),
            next: vec![NIL; 2 * bins].into(),
            ease_cos: ease_cos.into(),
            ease_sin: ease_sin.into(),
            p,
        }
    }

    /// Bring a voice's ring up to date until output frame `target`
    /// (exclusive). `now` is the output clock: nothing is written before it.
    pub fn fill(&mut self, v: &mut Voice, src: &Source, target: i64, now: i64) {
        match v.kind {
            crate::voice::Kind::Direct => {
                let s = src.samples();
                let frames = src.frames() as i64;
                let mask = self.p.mask;
                let mut t = v.filled.max(now);
                while t < target {
                    let i = t.saturating_add(v.offset);
                    let slot = t as usize & mask;
                    if i >= 0 && i < frames {
                        let i = i as usize;
                        v.ring_l[slot] = s[2 * i] as f32 * SCALE;
                        v.ring_r[slot] = s[2 * i + 1] as f32 * SCALE;
                    }
                    t += 1;
                }
                v.filled = v.filled.max(target);
            }
            crate::voice::Kind::Vocoder => {
                while v.t_next - self.p.half < target {
                    let t = v.t_next;
                    self.frame(v, src, t, now);
                    v.t_next += self.p.hop;
                }
                v.filled = v.t_next - self.p.half;
            }
        }
    }

    /// Analysis position for the synthesis frame centred on output frame
    /// `t`, and the source position from which its input must be gated out
    /// (see [`transient_context`]).
    ///
    /// A voice's start is treated like an onset: before it (the pre-roll
    /// frames that complete the first output samples) and for the first
    /// lock width after it, the voice plays at local speed 1.0. With all
    /// rotations still at 1 those frames are exact copies of the source and
    /// cost no FFT, which keeps a seek or loop wrap cheap (no burst of
    /// frames in one callback) and makes the jump target start crisply and
    /// exactly on time.
    fn position(&self, v: &Voice, src: &Source, t: i64) -> (f64, Option<f64>) {
        if t < v.start {
            return (v.anchor + (t - v.start) as f64, None);
        }
        let nominal = v.p0 + v.v * (t - v.t0) as f64;
        if v.converging {
            return (nominal, None);
        }
        let onsets = if self.p.transient_lock { src.onsets() } else { &[] };
        let (offset, gate) =
            transient_context(onsets, Some(v.anchor), Map { p0: v.p0, v: v.v, t0: v.t0 }, t, self.p.lock, self.p.half as f64);
        (nominal + offset, gate.map(|g| g - self.p.gate_lead))
    }

    /// Add one frame's overlap-add weight (times the gate) to the voice's
    /// weight ring, from `first` on.
    fn add_weight(&self, v: &mut Voice, t: i64, first: usize, gated: bool) {
        let base = (t - self.p.half) as usize;
        let gain = if gated { &self.gate } else { &self.ones };
        overlap_add(&mut v.ring_w, base, first, gain, &self.ww);
    }

    /// Fill `self.gate` for a frame starting at source frame `start` gated
    /// from source frame `g`; returns false if the gate keeps nothing.
    fn make_gate(&mut self, start: i64, g: f64) -> bool {
        let fade = self.p.gate_fade;
        let mut any = false;
        for (i, w) in self.gate.iter_mut().enumerate() {
            let x = ((start + i as i64) as f64 - g) / fade;
            *w = if x <= 0.0 {
                any = true;
                1.0
            } else if x >= 1.0 {
                0.0
            } else {
                any = true;
                (0.5 + 0.5 * (x * std::f64::consts::PI).cos()) as f32
            };
        }
        any
    }

    fn frame(&mut self, v: &mut Voice, src: &Source, t: i64, now: i64) {
        let n = self.p.n;
        let half = self.p.half;
        let hop = self.p.hop;
        let m = n / 2;
        let (a, gate) = self.position(v, src, t);
        let ai = a.clamp(-1e12, 1e12).round() as i64;
        let start = ai - half;
        let s = src.samples();
        let frames = src.frames() as i64;
        let first = (now - (t - half)).clamp(0, n as i64) as usize;
        let gated = gate.is_some_and(|g| (g as i64) < start + n as i64);
        let mut sound = load(s, frames, start, &self.wa, &mut self.fl, &mut self.fr);
        if gated {
            let keep = self.make_gate(start, gate.unwrap_or(0.0));
            if sound && keep {
                for i in 0..n {
                    self.fl[i] *= self.gate[i];
                    self.fr[i] *= self.gate[i];
                }
            }
            sound &= keep;
        }
        self.add_weight(v, t, first, gated);
        if !sound {
            // Silence: nothing to add, and the next sound starts from the
            // original phases.
            v.have_prev = false;
            if !v.r_identity {
                v.r_re.fill(1.0);
                v.r_im.fill(0.0);
                v.r_identity = true;
            }
            return;
        }
        let base = (t - half) as usize;
        if v.r_identity && (!v.have_prev || ai - hop == v.prev_ai) {
            // Copy frame (see `position`): no transform needed.
            overlap_add(&mut v.ring_l, base, first, &self.fl, &self.wc);
            overlap_add(&mut v.ring_r, base, first, &self.fr, &self.wc);
            v.have_prev = true;
            v.q_valid = false;
            v.prev_ai = ai;
            return;
        }
        self.fft.forward(&self.fl, &mut self.xl_re, &mut self.xl_im);
        self.fft.forward(&self.fr, &mut self.xr_re, &mut self.xr_im);
        let mut max = 0.0f32;
        for k in 0..=m {
            let p = self.xl_re[k] * self.xl_re[k]
                + self.xl_im[k] * self.xl_im[k]
                + self.xr_re[k] * self.xr_re[k]
                + self.xr_im[k] * self.xr_im[k];
            self.mag[k] = p;
            max = max.max(p);
        }

        if v.have_prev && !v.q_valid {
            // The previous frame was a copy: transform it now.
            load(s, frames, v.prev_ai - half, &self.wa, &mut self.fl, &mut self.fr);
            self.fft.forward(&self.fl, &mut v.q_lr, &mut v.q_li);
            self.fft.forward(&self.fr, &mut v.q_rr, &mut v.q_ri);
            for k in 0..=m {
                v.mp[k] = v.q_lr[k] * v.q_lr[k] + v.q_li[k] * v.q_li[k] + v.q_rr[k] * v.q_rr[k] + v.q_ri[k] * v.q_ri[k];
            }
        }
        if !v.have_prev {
            v.r_re.fill(1.0);
            v.r_im.fill(0.0);
        } else {
            if ai - hop != v.prev_ai {
                // Rotation increment: phase of the previous analysis frame
                // against the frame one synthesis hop before this one.
                let back = load(s, frames, start - hop, &self.wa, &mut self.fl, &mut self.fr);
                if back {
                    self.fft.forward(&self.fl, &mut self.bl_re, &mut self.bl_im);
                    self.fft.forward(&self.fr, &mut self.br_re, &mut self.br_im);
                    for k in 1..m {
                        let zr =
                            v.q_lr[k] * self.bl_re[k] + v.q_li[k] * self.bl_im[k] + v.q_rr[k] * self.br_re[k] + v.q_ri[k] * self.br_im[k];
                        let zi =
                            v.q_li[k] * self.bl_re[k] - v.q_lr[k] * self.bl_im[k] + v.q_ri[k] * self.br_re[k] - v.q_rr[k] * self.br_im[k];
                        let (rr, ri) = (v.r_re[k], v.r_im[k]);
                        let nr = rr * zr - ri * zi;
                        let ni = rr * zi + ri * zr;
                        let d = nr * nr + ni * ni;
                        if d > 1e-30 {
                            let inv = 1.0 / d.sqrt();
                            v.r_re[k] = nr * inv;
                            v.r_im[k] = ni * inv;
                        }
                    }
                }
            }
            // (At local speed 1.0 the rotations carry over unchanged, but
            // attacks still get their vertical coherence.)
            if self.p.phase_lock && !v.converging {
                self.integrate(v, max);
            }
        }
        v.r_identity = false;
        if v.converging {
            self.ease(v, t);
        }

        // Synthesis: both channels rotated by the same per-bin rotation.
        for ch in 0..2 {
            let (xr, xi) = if ch == 0 { (&self.xl_re, &self.xl_im) } else { (&self.xr_re, &self.xr_im) };
            for k in 1..m {
                self.y_re[k] = xr[k] * v.r_re[k] - xi[k] * v.r_im[k];
                self.y_im[k] = xr[k] * v.r_im[k] + xi[k] * v.r_re[k];
            }
            self.y_re[0] = xr[0];
            self.y_im[0] = 0.0;
            self.y_re[m] = xr[m];
            self.y_im[m] = 0.0;
            self.fft.inverse(&self.y_re, &self.y_im, &mut self.fl);
            let out = if ch == 0 { &mut v.ring_l } else { &mut v.ring_r };
            overlap_add(out, base, first, &self.fl, &self.ws);
        }

        std::mem::swap(&mut v.q_lr, &mut self.xl_re);
        std::mem::swap(&mut v.q_li, &mut self.xl_im);
        std::mem::swap(&mut v.q_rr, &mut self.xr_re);
        std::mem::swap(&mut v.q_ri, &mut self.xr_im);
        std::mem::swap(&mut v.mp, &mut self.mag);
        v.prev_ai = ai;
        v.have_prev = true;
        v.q_valid = true;
    }

    /// Phase-gradient heap integration over one frame (see the module docs).
    /// On entry `v.r_*` holds every bin's time-propagated rotation; bins that
    /// a louder neighbour reaches first take that neighbour's rotation.
    fn integrate(&mut self, v: &mut Voice, max: f32) {
        let m = self.p.n / 2;
        if max < 1e-20 {
            return;
        }
        let tol = max * TOLERANCE;
        let base = (tol.to_bits() >> 20) as i32;
        let bucket = |p: f32| ((p.to_bits() >> 20) as i32 - base).clamp(0, BUCKETS as i32 - 1) as usize;
        let bins = m + 1;
        let (mag, mp, done, heads, next) = (&self.mag, &v.mp, &mut self.done, &mut self.heads, &mut self.next);
        heads.fill(NIL);
        let mut top: isize = -1;
        macro_rules! push {
            ($id:expr, $p:expr) => {{
                let b = bucket($p);
                next[$id] = heads[b];
                heads[b] = $id as u32;
                if b as isize > top {
                    top = b as isize;
                }
            }};
        }
        for k in 0..bins {
            let skip = k == 0 || k == m || mag[k] < tol;
            done[k] = skip;
            if !skip && mp[k] >= tol {
                push!(k, mp[k]);
            }
        }
        let mut cursor = 1;
        loop {
            // pop the loudest entry
            while top >= 0 && heads[top as usize] == NIL {
                top -= 1;
            }
            if top < 0 {
                // Nothing reachable: seed the next untouched region at its
                // peak with its own time-propagated rotation.
                while cursor < m && done[cursor] {
                    cursor += 1;
                }
                if cursor >= m {
                    break;
                }
                let mut j = cursor;
                while j + 1 < m && !done[j + 1] && mag[j + 1] > mag[j] {
                    j += 1;
                }
                done[j] = true;
                push!(bins + j, mag[j]);
                continue;
            }
            let id = heads[top as usize] as usize;
            heads[top as usize] = next[id];
            if id < bins {
                // time direction: keep the propagated rotation
                if !done[id] {
                    done[id] = true;
                    push!(bins + id, mag[id]);
                }
            } else {
                // frequency direction: lock the neighbours to this bin
                let k = id - bins;
                let (rr, ri) = (v.r_re[k], v.r_im[k]);
                for j in [k - 1, k + 1] {
                    if !done[j] {
                        done[j] = true;
                        v.r_re[j] = rr;
                        v.r_im[j] = ri;
                        push!(bins + j, mag[j]);
                    }
                }
            }
        }
    }

    /// Rotate every bin's rotation a small step towards 1 (the original
    /// phase); records when all of them got there.
    fn ease(&mut self, v: &mut Voice, t: i64) {
        let m = self.p.n / 2;
        let mut remaining = 0;
        for k in 1..m {
            let (re, im) = (v.r_re[k], v.r_im[k]);
            let (c, s) = (self.ease_cos[k], self.ease_sin[k]);
            if re >= c && im.abs() <= s {
                v.r_re[k] = 1.0;
                v.r_im[k] = 0.0;
            } else {
                remaining += 1;
                let s = if im >= 0.0 { -s } else { s };
                let nr = re * c - im * s;
                let ni = im * c + re * s;
                let inv = 1.0 / (nr * nr + ni * ni).sqrt().max(1e-12);
                v.r_re[k] = nr * inv;
                v.r_im[k] = ni * inv;
            }
        }
        if remaining == 0 && v.converged_at.is_none() {
            v.converged_at = Some(t);
        }
    }
}

/// `ring[(base + i) & mask] += x[i] * w[i]` for `i >= first`, as at most two
/// contiguous runs so the loops vectorise.
#[inline]
fn overlap_add(ring: &mut [f32], base: usize, first: usize, x: &[f32], w: &[f32]) {
    let mask = ring.len() - 1;
    let mut i = first;
    while i < x.len() {
        let slot = base.wrapping_add(i) & mask;
        let run = (x.len() - i).min(ring.len() - slot);
        for ((o, a), b) in ring[slot..slot + run].iter_mut().zip(&x[i..i + run]).zip(&w[i..i + run]) {
            *o += a * b;
        }
        i += run;
    }
}

/// Load the windowed stereo frame starting at source frame `start`.
/// Returns false (leaving the buffers untouched) when the frame is silent.
fn load(s: &[i16], frames: i64, start: i64, w: &[f32], l: &mut [f32], r: &mut [f32]) -> bool {
    let n = w.len() as i64;
    if start >= frames || start.saturating_add(n) <= 0 {
        return false;
    }
    let mut any = 0i16;
    if start >= 0 && start + n <= frames {
        let s = &s[2 * start as usize..2 * (start + n) as usize];
        for i in 0..n as usize {
            let (a, b) = (s[2 * i], s[2 * i + 1]);
            any |= a | b;
            l[i] = a as f32 * w[i];
            r[i] = b as f32 * w[i];
        }
    } else {
        for i in 0..n as usize {
            let t = start + i as i64;
            if t >= 0 && t < frames {
                let (a, b) = (s[2 * t as usize], s[2 * t as usize + 1]);
                any |= a | b;
                l[i] = a as f32 * w[i];
                r[i] = b as f32 * w[i];
            } else {
                l[i] = 0.0;
                r[i] = 0.0;
            }
        }
    }
    any != 0
}

/// A voice's trajectory: source position `p0` at output frame `t0`,
/// advancing `v` source frames per output frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Map {
    pub p0: f64,
    pub v: f64,
    pub t0: i64,
}

/// How the onsets shape the frame centred on output frame `t`: an offset
/// (source frames) added to its nominal analysis position, and the onset
/// from which its input is gated out, if any.
///
/// **Lock.** Around an onset at source position `τ`, whose nominal output
/// time is `t* = t0 + (τ - p0) / v`, frames with `|t - t*| <= W` read at
/// `τ + (t - t*)`: consecutive frames advance exactly one hop, so they all
/// place the attack on output sample `t*` (no smearing, and exactly on the
/// beat), and the rotations do not change across the attack. Outside that
/// region the offset ramps linearly back to zero; the stretch borrowed in
/// the lock region is paid back there, with the local speed never dropping
/// below half the target speed (or exceeding 1.5x it when speeding up). The
/// offset is a pure function of the cue and the onset list, so it never
/// accumulates: at most `|1 - v| * W` (10.7 ms at 0.5x, 48 kHz) and zero
/// between onsets. Neighbouring onsets share the space between them, so
/// their regions never overlap.
///
/// **Pre-echo gate.** Frames *before* the lock region whose window already
/// reaches the onset would place a copy of the attack too early (a pre-echo,
/// the most audible vocoder transient artefact). Their input is cut just
/// before the onset; the voice's weight ring renormalises the overlap-add
/// where those frames are missing, so the level stays right.
pub(crate) fn transient_context(real: &[Onset], anchor: Option<f64>, map: Map, t: i64, lock: f64, half: f64) -> (f64, Option<f64>) {
    let Map { p0, v, t0 } = map;
    let dv = 1.0 - v;
    if dv.abs() < 1e-6 || v > 2.0 {
        return (0.0, None);
    }
    let onsets = Merged::new(real, anchor, lock * v);
    if onsets.len() == 0 {
        return (0.0, None);
    }
    let reach = 4.0 * lock;
    let nominal = p0 + v * (t - t0) as f64;
    let idx = onsets.partition_point(|p| p < nominal);
    let mut offset = 0.0;
    let mut locked_next = false;
    for c in [idx.wrapping_sub(1), idx] {
        let Some(pos) = onsets.get(c) else { continue };
        let ts = t0 as f64 + (pos - p0) / v;
        let d = t as f64 - ts;
        let mut h = reach;
        if let Some(p) = c.checked_sub(1).and_then(|i| onsets.get(i)) {
            h = h.min((pos - p) / v * 0.5);
        }
        if let Some(q) = onsets.get(c + 1) {
            h = h.min((q - pos) / v * 0.5);
        }
        if d.abs() >= h {
            continue;
        }
        let w = lock.min(h * v / (v + 2.0 * dv.abs()));
        if d.abs() <= w {
            offset = dv * d;
            locked_next = c == idx;
        } else {
            offset = d.signum() * dv * w * (h - d.abs()) / (h - w);
        }
        break;
    }
    // Gate against the next real onset ahead of this frame's window centre,
    // unless the frame is locked to it.
    let a = nominal + offset;
    let gate = match real.get(real.partition_point(|o| o.position <= a)) {
        Some(o) if !locked_next && o.position < a + half => Some(o.position),
        _ => None,
    };
    (offset, gate)
}

/// The onset list with the voice's start (anchor) merged in, by position.
struct Merged<'a> {
    real: &'a [Onset],
    /// Index of the anchor in the merged order, and its position.
    anchor: Option<(usize, f64)>,
}

impl<'a> Merged<'a> {
    /// `near`: an anchor this close (source frames) to a real onset is
    /// dropped; the onset's own lock then covers the start (a loop usually
    /// starts right on a downbeat), and two tiny neighbouring regions would
    /// lock neither.
    fn new(real: &'a [Onset], anchor: Option<f64>, near: f64) -> Merged<'a> {
        let anchor = anchor.filter(|a| a.is_finite()).and_then(|a| {
            let k = real.partition_point(|o| o.position < a);
            let close = |i: usize| real.get(i).is_some_and(|o| (o.position - a).abs() < near);
            if close(k) || k.checked_sub(1).is_some_and(close) { None } else { Some((k, a)) }
        });
        Merged { real, anchor }
    }

    fn len(&self) -> usize {
        self.real.len() + self.anchor.is_some() as usize
    }

    fn get(&self, i: usize) -> Option<f64> {
        match self.anchor {
            Some((k, a)) if i == k => Some(a),
            Some((k, _)) if i > k => self.real.get(i - 1).map(|o| o.position),
            _ => self.real.get(i).map(|o| o.position),
        }
    }

    fn partition_point(&self, pred: impl Fn(f64) -> bool) -> usize {
        let k = self.real.partition_point(|o| pred(o.position));
        k + self.anchor.is_some_and(|(_, a)| pred(a)) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warp_is_continuous_and_bounded() {
        let onsets: Vec<Onset> = [10_000.0, 13_000.0, 40_000.0, 40_500.0].iter().map(|&p| Onset { position: p, strength: 5.0 }).collect();
        for v in [0.25, 0.5, 0.7, 0.85, 1.2, 1.5] {
            let mut prev = transient_context(&onsets, None, Map { p0: 0.0, v, t0: 0 }, 0, 1024.0, 2048.0).0;
            for t in 1..(60_000.0 / v) as i64 {
                let o = transient_context(&onsets, None, Map { p0: 0.0, v, t0: 0 }, t, 1024.0, 2048.0).0;
                assert!(o.abs() <= (1.0 - v).abs() * 1024.0 + 1e-9, "v {v} t {t}: {o}");
                // local analysis speed stays within [v/2, 1.5v] (or 1.0 in the lock)
                let local = v + (o - prev);
                assert!(local >= v * 0.5 - 1e-9 && local <= (v * 1.5).max(1.0) + 1e-9, "v {v} t {t}: local speed {local}");
                prev = o;
            }
            // locked exactly through the onset
            let ts = 10_000.0 / v;
            let o = transient_context(&onsets, None, Map { p0: 0.0, v, t0: 0 }, ts.round() as i64, 1024.0, 2048.0).0;
            let a = v * ts.round() + o;
            assert!((a - 10_000.0 - (ts.round() - ts)).abs() < 1e-6, "v {v}");
        }
    }
}
