//! One playback "voice": a continuous reading of the source along one
//! position trajectory, rendered into its own overlap-add ring.
//!
//! A jump (seek, loop wrap) or a switch between the bit-exact copy and the
//! vocoder never edits a running voice: the old voice fades out while a new
//! one fades in. Every voice keeps its ring computed a little *ahead* of the
//! output clock (at least the longest fade), so a fading voice never has to
//! compute anything or touch the source again; it just plays out what is
//! already in its ring. That also makes swapping the `Source` safe.

use std::f32::consts::FRAC_PI_2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    /// Speed 1.0: a sample-exact copy of the source.
    Direct,
    /// Any other speed: the phase vocoder.
    Vocoder,
}

/// Fade shapes. Both have zero slope at their ends: a plain sine or linear
/// ramp starts with a kink, and a kink in the gain of a low, loud note is an
/// audible tick.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Curve {
    /// Constant power (`in² + out² = 1`) for unrelated material (jumps):
    /// `sin(π/2 · s(x))` with `s` a raised cosine.
    Power,
    /// Constant amplitude (`in + out = 1`) for identical or near-identical
    /// material, and fades from/to silence: a raised cosine.
    Amplitude,
}

/// Gain ramp of a voice, advanced per output sample.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Envelope {
    rising: bool,
    /// Gain when the current fade-out started (fade-outs may interrupt a
    /// fade-in), or the steady gain.
    level: f32,
    pos: u32,
    len: u32,
    curve: Curve,
}

impl Envelope {
    pub fn steady() -> Envelope {
        Envelope { rising: true, level: 1.0, pos: 0, len: 0, curve: Curve::Amplitude }
    }

    pub fn fade_in(len: u32, curve: Curve) -> Envelope {
        if len == 0 {
            return Envelope::steady();
        }
        Envelope { rising: true, level: 1.0, pos: 0, len, curve }
    }

    /// Start fading out from whatever the gain is now.
    pub fn fade_out(&mut self, len: u32, curve: Curve) {
        if !self.rising && self.pos < self.len {
            // Already fading out: keep the earlier (shorter remaining) fade
            // unless the new one ends sooner.
            if self.len - self.pos <= len {
                return;
            }
        }
        let level = self.gain();
        *self = Envelope { rising: false, level, pos: 0, len: len.max(1), curve };
    }

    fn shape(curve: Curve, x: f32) -> f32 {
        let raised = 0.5 - 0.5 * (x * std::f32::consts::PI).cos();
        match curve {
            Curve::Power => (raised * FRAC_PI_2).sin(),
            Curve::Amplitude => raised,
        }
    }

    /// Gain at the current sample.
    #[inline]
    pub fn gain(&self) -> f32 {
        if self.pos >= self.len {
            return if self.rising { self.level } else { 0.0 };
        }
        let x = self.pos as f32 / self.len as f32;
        if self.rising { Self::shape(self.curve, x) } else { self.level * Self::shape(self.curve, 1.0 - x) }
    }

    #[inline]
    pub fn advance(&mut self) {
        if self.pos < self.len {
            self.pos += 1;
        }
    }

    /// A finished fade-out: the voice is silent from now on.
    pub fn is_done(&self) -> bool {
        !self.rising && self.pos >= self.len
    }
}

pub(crate) struct Voice {
    pub live: bool,
    pub kind: Kind,
    /// Direct: source frame = output frame + `offset`.
    pub offset: i64,
    /// Vocoder trajectory from the latest cue: position `p0` at output frame
    /// `t0`, advancing `v` source frames per output frame.
    pub p0: f64,
    pub v: f64,
    pub t0: i64,
    /// Output frame where the voice started (pre-roll frames lie before it)
    /// and the source position it started at.
    pub start: i64,
    pub anchor: f64,
    /// The `Source` this voice reads (a fading voice only keeps computing
    /// while the caller still passes the same one).
    pub source_id: u64,
    pub ring_l: Box<[f32]>,
    pub ring_r: Box<[f32]>,
    /// Vocoder: overlap-add weight per output frame (1 except where the
    /// pre-echo gate removed input); the output is divided by it.
    pub ring_w: Box<[f32]>,
    /// Output frames before this one are complete in the ring.
    pub filled: i64,
    /// Next synthesis frame centre (output frames).
    pub t_next: i64,
    /// The previous frame's spectra are valid (false at the start and after
    /// silence, which resets the phases to the original's).
    pub have_prev: bool,
    pub prev_ai: i64,
    /// `q_*` and `mp` hold the previous frame's spectra (false after copy
    /// frames, which skip the transform; computed when first needed).
    pub q_valid: bool,
    /// All rotations are exactly 1 (start, or after silence): frames at
    /// local speed 1.0 are then plain copies.
    pub r_identity: bool,
    /// Previous analysis spectra (left re/im, right re/im) and power.
    pub q_lr: Box<[f32]>,
    pub q_li: Box<[f32]>,
    pub q_rr: Box<[f32]>,
    pub q_ri: Box<[f32]>,
    pub mp: Box<[f32]>,
    /// Per-bin synthesis rotation (synthesis phase minus analysis phase),
    /// shared by both channels.
    pub r_re: Box<[f32]>,
    pub r_im: Box<[f32]>,
    /// Back at speed 1.0 without a jump: rotations are eased back to 1 (the
    /// original phases) so the switch to the direct copy is seamless.
    pub converging: bool,
    pub converge_start: i64,
    /// Frame centre at which all rotations reached 1.
    pub converged_at: Option<i64>,
    pub env: Envelope,
}

impl Voice {
    pub fn new(ring: usize, bins: usize) -> Voice {
        let z = || vec![0.0f32; bins].into_boxed_slice();
        Voice {
            live: false,
            kind: Kind::Direct,
            offset: 0,
            p0: 0.0,
            v: 1.0,
            t0: 0,
            start: 0,
            anchor: 0.0,
            source_id: 0,
            ring_l: vec![0.0; ring].into(),
            ring_r: vec![0.0; ring].into(),
            ring_w: vec![0.0; ring].into(),
            filled: 0,
            t_next: 0,
            have_prev: false,
            prev_ai: 0,
            q_valid: false,
            r_identity: true,
            q_lr: z(),
            q_li: z(),
            q_rr: z(),
            q_ri: z(),
            mp: z(),
            r_re: vec![1.0; bins].into(),
            r_im: z(),
            converging: false,
            converge_start: 0,
            converged_at: None,
            env: Envelope::steady(),
        }
    }

    /// Source position the voice's trajectory predicts for output frame `t`.
    pub fn expected(&self, t: i64) -> f64 {
        match self.kind {
            Kind::Direct => (t + self.offset) as f64,
            Kind::Vocoder => self.p0 + self.v * (t - self.t0) as f64,
        }
    }
}
