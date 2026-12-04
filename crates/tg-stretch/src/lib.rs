//! Real-time, pitch-preserving time-stretching of an in-memory stereo track
//! with random access, for audio tracks that play in sync with the score.
//!
//! The transport (the player engine) is the clock; the stretcher follows.
//! For every audio block the caller says where in the source the block must
//! start ([`Cue::position`], in source frames, fractional) and how fast it
//! moves ([`Cue::speed`], source frames per output frame). The output is
//! anchored to that absolute position on every block, so it cannot drift,
//! and any analysis lookahead is read from the in-memory source rather than
//! by delaying the output, so what you hear at an output sample is the source
//! around the requested position (no latency offset to compensate).
//!
//! * **Speed 1.0** is a bit-exact copy of the source (`sample / 32768`).
//!   Sub-sample position jitter never repeats or skips a sample.
//! * **Other speeds** run a phase vocoder with phase-gradient heap
//!   integration, one shared rotation for both channels (a stable stereo
//!   image) and an onset-aware time map that keeps attacks sharp and on the
//!   beat; see `dsp.rs` for the design and why.
//! * **Position lock:** every attack the onset analysis found lands on its
//!   exact output sample. Around an attack (and right after a jump) the
//!   audio plays at speed 1.0 for about 20 ms and makes up the difference
//!   just after, so it may sit up to `|1 - speed| x 21 ms` off the linear
//!   map (10.7 ms at 0.5x) for a moment; it always returns to the engine's
//!   position, so there is no drift.
//! * **Jumps** (seek, loop wrap, speed-trainer step) crossfade over 10 ms
//!   (constant power); starting fades in over 3 ms; stopping fades out over
//!   10 ms; switching between the copy and the vocoder without a jump
//!   crossfades over 35 ms (going back to 1.0 first eases the vocoder's
//!   phases back to the original's, so that handover is seamless).
//! * **Edges:** positions before the start or past the end are silence;
//!   the vocoder's output is exactly zero once its 85 ms analysis window
//!   cannot reach the source.
//! * **Real-time safe:** everything (under 1 MB) is allocated in
//!   [`Stretcher::new`]; [`Stretcher::process`] never allocates, locks,
//!   blocks or panics, for any input and any block length.
//! * **Cost** (Ryzen 9 5900X, 48 kHz stereo): about 1.1% of one core per
//!   stretched track, 0.03% at speed 1.0; a seek costs at most a few
//!   hundred microseconds in the callback where it happens.
//!
//! Gain and mixing are the caller's: `process` overwrites its outputs.

mod dsp;
mod fft;
mod source;
mod voice;

#[doc(hidden)]
pub use dsp::Tuning;
pub use source::{Onset, Source};

use dsp::{Dsp, Params};
use voice::{Curve, Envelope, Kind, Voice};

/// Where an audio block must start in the source, and how fast it moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cue {
    /// Source frame at the block's first output frame. May be negative or
    /// past the end (silence there); fractional values are fine.
    pub position: f64,
    /// Source frames per output frame (the engine's speed): clamped to
    /// 0.05..=4.0. 1.0 plays the source unchanged.
    pub speed: f64,
}

/// One per audio track.
pub struct Stretcher {
    dsp: Dsp,
    /// The active voice plus up to two fading ones (rapid seeks).
    voices: [Voice; 3],
    active: Option<usize>,
    /// Output frames rendered so far: the grid every voice is timed on.
    clock: i64,
    source_id: u64,
}

const VOICES: usize = 3;

impl Stretcher {
    /// A stretcher for output at `sample_rate`. Allocates everything it will
    /// ever need (about 0.8 MB at 48 kHz).
    pub fn new(sample_rate: u32) -> Stretcher {
        Stretcher::with_tuning(sample_rate, Tuning::default())
    }

    #[doc(hidden)]
    pub fn with_tuning(sample_rate: u32, tuning: Tuning) -> Stretcher {
        let p = Params::new(sample_rate.clamp(8_000, 384_000), &tuning);
        let (ring, bins) = (p.ring, p.bins);
        Stretcher { dsp: Dsp::new(p), voices: std::array::from_fn(|_| Voice::new(ring, bins)), active: None, clock: 0, source_id: 0 }
    }

    /// Render `left.len()` frames (any length; if `left` and `right` differ,
    /// the shorter length is rendered).
    ///
    /// `cue = None` means the transport is not playing (paused, stopped,
    /// counting in): the sound fades out, then zeros are written cheaply.
    /// The caller may pass a different `Source` at any time (another track
    /// loaded): the old sound fades out without reading the old source.
    /// To make a loop wrap land exactly, split the block at the wrap and call
    /// `process` once per part.
    pub fn process(&mut self, source: &Source, cue: Option<Cue>, left: &mut [f32], right: &mut [f32]) {
        let len = left.len().min(right.len());
        let (left, right) = (&mut left[..len], &mut right[..len]);
        if len == 0 {
            return;
        }
        let now = self.clock;
        if source.id != self.source_id {
            if self.source_id != 0 {
                // The old source may be gone: fade within what is already
                // computed (the lookahead covers the short start fade).
                for v in self.voices.iter_mut().filter(|v| v.live) {
                    v.env.fade_out(self.dsp.p.fade_start, Curve::Power);
                }
                self.active = None;
            }
            self.source_id = source.id;
        }
        let cue = cue.and_then(|c| {
            if !c.position.is_finite() || !c.speed.is_finite() {
                return None;
            }
            Some((c.position.clamp(-1e12, 1e12), c.speed.clamp(0.05, 4.0)))
        });
        self.apply_cue(cue, now);
        self.check_convergence(now);

        let mut off = 0;
        while off < len {
            let n = (len - off).min(self.dsp.p.chunk);
            let t = now + off as i64;
            for (i, v) in self.voices.iter_mut().enumerate() {
                if !v.live {
                    continue;
                }
                if Some(i) == self.active {
                    self.dsp.fill(v, source, t + n as i64 + self.dsp.p.lookahead, t);
                } else if v.source_id == source.id && !v.env.is_done() {
                    // a fade longer than the lookahead keeps computing
                    self.dsp.fill(v, source, t + n as i64, t);
                }
            }
            let (l, r) = (&mut left[off..off + n], &mut right[off..off + n]);
            l.fill(0.0);
            r.fill(0.0);
            let mask = self.dsp.p.mask;
            for v in self.voices.iter_mut().filter(|v| v.live) {
                let vocoder = v.kind == Kind::Vocoder;
                for i in 0..n {
                    let slot = (t as usize).wrapping_add(i) & mask;
                    let mut g = v.env.gain();
                    v.env.advance();
                    if vocoder {
                        // renormalise where the pre-echo gate removed input
                        let w = v.ring_w[slot];
                        if (w - 1.0).abs() > 1e-3 {
                            g /= w.max(0.25);
                        }
                        v.ring_w[slot] = 0.0;
                    }
                    l[i] += v.ring_l[slot] * g;
                    r[i] += v.ring_r[slot] * g;
                    v.ring_l[slot] = 0.0;
                    v.ring_r[slot] = 0.0;
                }
                if v.env.is_done() {
                    v.live = false;
                }
            }
            off += n;
        }
        if let Some(a) = self.active
            && !self.voices[a].live
        {
            self.active = None;
        }
        self.clock += len as i64;
    }

    /// Stop immediately, without a fade (e.g. a new document).
    pub fn reset(&mut self) {
        for v in &mut self.voices {
            v.live = false;
        }
        self.active = None;
    }

    /// Nothing is sounding: the caller may skip mixing this track.
    pub fn is_idle(&self) -> bool {
        !self.voices.iter().any(|v| v.live)
    }

    fn apply_cue(&mut self, cue: Option<(f64, f64)>, now: i64) {
        let source_id = self.source_id;
        let p = &self.dsp.p;
        let Some((pos, speed)) = cue else {
            if let Some(a) = self.active.take() {
                self.voices[a].env.fade_out(p.fade_stop, Curve::Amplitude);
            }
            return;
        };
        let unity = (speed - 1.0).abs() < 1e-9;
        let want = if unity { Kind::Direct } else { Kind::Vocoder };
        let Some(a) = self.active else {
            let fading = self.voices.iter().any(|v| v.live);
            let env = if fading { Envelope::fade_in(p.fade_jump, Curve::Power) } else { Envelope::fade_in(p.fade_start, Curve::Amplitude) };
            self.start(want, pos, speed, now, env, source_id);
            return;
        };
        let v = &self.voices[a];
        let threshold = if v.kind == Kind::Direct { 1.0 } else { p.jump_threshold };
        let jump = (pos - v.expected(now)).abs() > threshold;
        if jump {
            let (len, curve) = (p.fade_jump, Curve::Power);
            self.voices[a].env.fade_out(len, curve);
            self.start(want, pos, speed, now, Envelope::fade_in(len, curve), source_id);
            return;
        }
        match (v.kind, unity) {
            (Kind::Direct, true) => {}
            (Kind::Direct, false) => {
                // Into the vocoder: it starts as an exact copy (rotations 1,
                // pre-roll at speed 1.0), so a short constant-amplitude crossfade is clean.
                let len = p.fade_mode;
                self.voices[a].env.fade_out(len, Curve::Amplitude);
                self.start(Kind::Vocoder, pos, speed, now, Envelope::fade_in(len, Curve::Amplitude), source_id);
            }
            (Kind::Vocoder, _) => {
                let v = &mut self.voices[a];
                v.p0 = pos;
                v.v = speed;
                v.t0 = now;
                if unity && !v.converging {
                    v.converging = true;
                    v.converge_start = now;
                    v.converged_at = None;
                } else if !unity {
                    v.converging = false;
                }
            }
        }
    }

    /// Back at speed 1.0 without a jump: once the vocoder's phases match the
    /// original again (or after a timeout), hand over to the exact copy.
    fn check_convergence(&mut self, now: i64) {
        let Some(a) = self.active else { return };
        let p = &self.dsp.p;
        let v = &self.voices[a];
        if v.kind != Kind::Vocoder || !v.converging {
            return;
        }
        let curve = match v.converged_at {
            Some(t) if now >= t + p.half => Curve::Amplitude,
            _ if now - v.converge_start > p.converge_timeout => Curve::Power,
            _ => return,
        };
        let pos = v.expected(now);
        let len = p.fade_mode;
        self.voices[a].env.fade_out(len, curve);
        self.start(Kind::Direct, pos, 1.0, now, Envelope::fade_in(len, curve), self.source_id);
    }

    /// Start a new active voice at output frame `now`.
    fn start(&mut self, kind: Kind, pos: f64, speed: f64, now: i64, env: Envelope, source_id: u64) {
        let slot = match (0..VOICES).find(|&i| !self.voices[i].live) {
            Some(i) => i,
            None => {
                // All busy (very rapid seeking): drop the quietest fading voice.
                let mut best = 0;
                for i in 1..VOICES {
                    if self.voices[i].env.gain() < self.voices[best].env.gain() {
                        best = i;
                    }
                }
                best
            }
        };
        let p = &self.dsp.p;
        let v = &mut self.voices[slot];
        v.ring_l.fill(0.0);
        v.ring_r.fill(0.0);
        v.ring_w.fill(0.0);
        v.live = true;
        v.kind = kind;
        v.offset = (pos.round() as i64).saturating_sub(now);
        v.p0 = pos;
        v.v = speed;
        v.t0 = now;
        v.start = now;
        v.anchor = pos;
        v.source_id = source_id;
        v.filled = now;
        // First frame centre whose window reaches `now`.
        v.t_next = now - p.half + p.hop;
        v.have_prev = false;
        v.q_valid = false;
        if !v.r_identity {
            v.r_re.fill(1.0);
            v.r_im.fill(0.0);
            v.r_identity = true;
        }
        v.converging = false;
        v.converged_at = None;
        v.env = env;
        self.active = Some(slot);
    }
}
