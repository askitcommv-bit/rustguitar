//! Turns noisy per-frame pitches into a calm, trustworthy display.
//!
//! Real input is messy: attack transients, a pitch that glides sharp right
//! after the pluck, distortion, delay repeats, reverb tails, a 2nd harmonic
//! that briefly wins. The tracker's rules, in order of importance:
//!
//! * **Confirm before switching.** A new note needs 2 agreeing, clearly
//!   periodic frames (clarity >= 0.88, which room hum and speech do not
//!   reach) right after an onset or while the shown note is young, 4
//!   otherwise. A single wild frame never reaches the screen.
//! * **Stay inside the note.** Once a note is showing, frames within half a
//!   semitone refine it; anything else must win a confirmation first. Weakly
//!   periodic frames (reverb tails, decay into noise) only count within 20
//!   cents of the current pitch, so a tail can fade but never wander off.
//! * **Smooth adaptively.** Median of 5 frames, then an EMA: 150 ms when the
//!   frames scatter around a steady pitch (a calm needle), 50 ms while the
//!   pitch really moves (young note, a trend such as a peg being turned, the
//!   switch to phase-refined values), an instant snap on jumps over 30 cents.
//! * **Hysteresis on the name.** The note changes only 12 cents past the
//!   midpoint, or after the pitch has sat past the midpoint for 100 ms.
//! * **Hold, then silence.** When the gate closes or the frames stop
//!   qualifying, the last values freeze (`Held`) for the hold time.
//! * **Octave guard.** With an ambiguous frame (strong support for an octave
//!   alternative), prefer the octave that continues the current note, then
//!   the octave of one of the instrument's open strings.

use crate::reading::PitchState;

const MEDIAN_LEN: usize = 5;
/// Clarity needed for a frame to refine the shown note from anywhere within
/// half a semitone.
const STRONG_CLARITY: f64 = 0.8;
/// Clarity needed to start (or confirm a switch to) a new note.
const START_CLARITY: f64 = 0.88;
/// Clarity enough to keep refining the current note, if the frame is also
/// within `WEAK_NEAR` semitones of it.
const WEAK_CLARITY: f64 = 0.6;
const WEAK_NEAR: f64 = 0.2;
/// Semitones a frame may differ from the display and still count as "the
/// same note".
const SAME_NOTE: f64 = 0.5;
/// Frames must agree within this (semitones) to confirm a new note.
const AGREE: f64 = 0.35;
const CONFIRM_AFTER_ONSET: u32 = 2;
const CONFIRM_FROM_HOLD: u32 = 3;
const CONFIRM_JUMP: u32 = 4;
/// Frames an onset keeps the fast confirmation available.
const ONSET_FRAMES: u32 = 4;
/// A note this many frames old or younger can be corrected quickly.
const YOUNG_NOTE_FRAMES: u32 = 10;
/// Smoothing speeds up after this many consecutive frames on the same side
/// of the display by more than `TREND_CENTS`.
const TREND_FRAMES: u32 = 3;
const TREND_CENTS: f64 = 1.0;
/// Frames of fast following after the first phase-refined frame.
const REBASE_FRAMES: u32 = 8;
/// Consecutive unqualified frames before an active note turns `Held`.
const REJECTS_TO_HOLD: u32 = 6;
/// Note-name hysteresis past the midpoint (semitones).
const NAME_HYSTERESIS: f64 = 0.12;
/// Frames past the midpoint after which the name changes anyway.
const PAST_MID_FRAMES: u32 = 5;
/// Distance (semitones) within which a pitch "is" an open-string target.
const TARGET_RADIUS: f64 = 0.7;
/// A spectral fold-down with an evidence ratio below this (-8 dB) may be
/// undone by the targets: strong enough to act on alone, weak enough to be
/// an attack thump or body resonance rather than a real lower note.
const WEAK_FOLD_RATIO: f64 = 0.15;

/// One frame's detected pitch, after octave resolution.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub midi: f64,
    pub clarity: f64,
    /// The first frame measured by a better method (phase refinement):
    /// restart the smoothing from it instead of easing over from the older,
    /// slightly biased values.
    pub rebase: bool,
}

/// What the detector offered, before octave resolution.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Candidate {
    pub midi: f64,
    pub sub_support: f64,
    pub sup_support: f64,
    /// The detector's pitch before its spectral fold-down, and the fold's
    /// evidence ratio.
    pub unfolded: Option<(f64, f64)>,
}

/// Result of one [`Tracker::update`].
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Update {
    /// The display switched to a different note (or started one).
    pub new_note: bool,
    /// The frame was accepted and refined the shown note.
    pub accepted: bool,
}

pub(crate) struct Tracker {
    frame_seconds: f64,
    hold_frames: u32,
    targets: Vec<f64>,
    state: PitchState,
    y: f64,
    note: i32,
    clarity: f64,
    median: [f64; MEDIAN_LEN],
    med_len: usize,
    med_pos: usize,
    pending: Option<(f64, u32)>,
    pending_misses: u32,
    rejects: u32,
    held_frames: u32,
    past_mid: u32,
    onset_frames: u32,
    note_frames: u32,
    trend_side: i8,
    trend_run: u32,
    rebase_frames: u32,
}

impl Tracker {
    pub fn new(frame_seconds: f64, hold_ms: u32) -> Self {
        let mut t = Tracker {
            frame_seconds,
            hold_frames: 0,
            targets: Vec::new(),
            state: PitchState::Silent,
            y: 0.0,
            note: 0,
            clarity: 0.0,
            median: [0.0; MEDIAN_LEN],
            med_len: 0,
            med_pos: 0,
            pending: None,
            pending_misses: 0,
            rejects: 0,
            held_frames: 0,
            past_mid: 0,
            onset_frames: 0,
            note_frames: 0,
            trend_side: 0,
            trend_run: 0,
            rebase_frames: 0,
        };
        t.set_hold(hold_ms);
        t
    }

    pub fn set_hold(&mut self, hold_ms: u32) {
        self.hold_frames = ((hold_ms as f64 / 1000.0) / self.frame_seconds).round() as u32;
    }

    /// Open-string notes for the octave guard (empty = chromatic only).
    pub fn set_targets(&mut self, open_strings: &[u8]) {
        self.targets = open_strings.iter().filter(|&&m| m >= 12).map(|&m| m as f64).collect();
    }

    /// The reference pitch changed: the same frequencies are now `delta`
    /// semitones away on the MIDI scale.
    pub fn shift(&mut self, delta: f64) {
        if self.state == PitchState::Silent {
            return;
        }
        self.y += delta;
        for v in &mut self.median[..self.med_len] {
            *v += delta;
        }
        if let Some((p, _)) = &mut self.pending {
            *p += delta;
        }
        self.note = self.y.round() as i32;
    }

    pub fn state(&self) -> PitchState {
        self.state
    }
    pub fn midi(&self) -> f64 {
        self.y
    }
    pub fn note(&self) -> i32 {
        self.note
    }
    pub fn clarity(&self) -> f64 {
        self.clarity
    }

    /// Choose between the detector's pitch and its octave alternatives.
    pub fn resolve_octave(&self, c: &Candidate, onset: bool) -> f64 {
        let m = c.midi;
        let down_ok = c.sub_support >= 0.8;
        let up_ok = c.sup_support >= 0.6;
        // Continuity: an octave jump without a new pluck is almost always a
        // harmonic briefly winning, not the player changing octave.
        if self.state != PitchState::Silent && !onset && (m - self.y).abs() > SAME_NOTE {
            if down_ok && (m - 12.0 - self.y).abs() <= SAME_NOTE {
                return m - 12.0;
            }
            if up_ok && (m + 12.0 - self.y).abs() <= SAME_NOTE {
                return m + 12.0;
            }
        }
        // Targets: when tuning open strings, an octave that lands on a string
        // beats one that lands nowhere.
        if !self.targets.is_empty() && self.target_distance(m) > TARGET_RADIUS {
            if let Some((original, ratio)) = c.unfolded
                && ratio < WEAK_FOLD_RATIO
                && self.target_distance(original) <= TARGET_RADIUS
            {
                return original;
            }
            if down_ok && self.target_distance(m - 12.0) <= TARGET_RADIUS {
                return m - 12.0;
            }
            if up_ok && self.target_distance(m + 12.0) <= TARGET_RADIUS {
                return m + 12.0;
            }
        }
        m
    }

    fn target_distance(&self, m: f64) -> f64 {
        self.targets.iter().map(|t| (m - t).abs()).fold(f64::INFINITY, f64::min)
    }

    /// Advance by one frame.
    pub fn update(&mut self, gate_open: bool, onset: bool, frame: Option<Frame>) -> Update {
        if onset {
            self.onset_frames = ONSET_FRAMES;
        }
        // Right after a pluck, and while a note is young (its first frames
        // can still be an attack-transient octave error), a correction
        // needs fewer confirming frames.
        let fast = self.onset_frames > 0 || (self.state == PitchState::Active && self.note_frames < YOUNG_NOTE_FRAMES);
        self.onset_frames = self.onset_frames.saturating_sub(1);
        self.note_frames = self.note_frames.saturating_add(1);
        let mut out = Update::default();
        let Some(f) = frame.filter(|_| gate_open) else {
            self.no_pitch(gate_open);
            return out;
        };
        let near = self.state != PitchState::Silent && (f.midi - self.y).abs() <= SAME_NOTE;
        let qualifies = f.clarity >= STRONG_CLARITY
            || (f.clarity >= WEAK_CLARITY && self.state == PitchState::Active && (f.midi - self.y).abs() <= WEAK_NEAR);
        if !qualifies {
            self.no_pitch(gate_open);
            return out;
        }
        match self.state {
            PitchState::Active if near => {
                self.pending = None;
                self.rejects = 0;
                if onset {
                    // Re-plucked the same string: forget the old decay.
                    self.med_len = 0;
                }
                self.accept(f);
                out.accepted = true;
            }
            PitchState::Held if near && !onset => {
                self.state = PitchState::Active;
                self.pending = None;
                self.rejects = 0;
                self.accept(f);
                out.accepted = true;
            }
            state => {
                let need = match state {
                    _ if fast => CONFIRM_AFTER_ONSET,
                    PitchState::Silent => CONFIRM_AFTER_ONSET,
                    PitchState::Held => CONFIRM_FROM_HOLD,
                    PitchState::Active => CONFIRM_JUMP,
                };
                // A new note needs clearly periodic frames: room hum, fans and
                // speech hover around 0.8, real strings are above 0.9.
                let candidate = if f.clarity >= START_CLARITY { self.confirm(f.midi, need) } else { self.no_candidate() };
                if let Some(start) = candidate {
                    self.start(start, f.clarity);
                    out.new_note = true;
                    out.accepted = true;
                } else {
                    self.count_miss();
                }
            }
        }
        out
    }

    fn accept(&mut self, f: Frame) {
        self.clarity = f.clarity;
        if f.rebase {
            // Drop the older values from the median and glide over quickly
            // (a few frames) rather than jumping, so the needle stays smooth.
            self.med_len = 0;
            self.rebase_frames = REBASE_FRAMES;
        }
        self.rebase_frames = self.rebase_frames.saturating_sub(1);
        self.median[self.med_pos] = f.midi;
        self.med_pos = (self.med_pos + 1) % MEDIAN_LEN;
        self.med_len = (self.med_len + 1).min(MEDIAN_LEN);
        let mut buf = [0.0; MEDIAN_LEN];
        // The ring's order does not matter for a median.
        buf[..self.med_len].copy_from_slice(&self.median[..self.med_len]);
        let s = &mut buf[..self.med_len];
        s.sort_by(f64::total_cmp);
        let med = if s.len() % 2 == 1 { s[s.len() / 2] } else { 0.5 * (s[s.len() / 2 - 1] + s[s.len() / 2]) };
        let diff = med - self.y;
        if diff.abs() > 0.3 {
            self.y = med;
        } else {
            // Follow fast when the pitch really moves: a young note (the
            // attack's sharp glide), a big step, or a trend (several frames
            // in a row on the same side by more than a cent, e.g. a peg
            // being turned). Smooth slowly when frames scatter around the
            // value (noise), which keeps the needle calm.
            let side = if diff.abs() > TREND_CENTS / 100.0 { diff.signum() as i8 } else { 0 };
            if side != 0 && side == self.trend_side {
                self.trend_run = self.trend_run.saturating_add(1);
            } else {
                self.trend_side = side;
                self.trend_run = u32::from(side != 0);
            }
            let moving =
                self.note_frames < YOUNG_NOTE_FRAMES || diff.abs() >= 0.1 || self.trend_run >= TREND_FRAMES || self.rebase_frames > 0;
            let tau = if moving { 0.05 } else { 0.15 };
            self.y += (1.0 - (-self.frame_seconds / tau).exp()) * diff;
        }
        self.update_name();
    }

    fn start(&mut self, midi: f64, clarity: f64) {
        self.state = PitchState::Active;
        self.y = midi;
        self.note = midi.round() as i32;
        self.clarity = clarity;
        self.median[0] = midi;
        self.med_len = 1;
        self.med_pos = 1;
        self.pending = None;
        self.rejects = 0;
        self.held_frames = 0;
        self.past_mid = 0;
        self.note_frames = 0;
    }

    fn update_name(&mut self) {
        let off = (self.y - self.note as f64).abs();
        if off > SAME_NOTE + NAME_HYSTERESIS {
            self.note = self.y.round() as i32;
            self.past_mid = 0;
        } else if off > SAME_NOTE {
            self.past_mid += 1;
            if self.past_mid >= PAST_MID_FRAMES {
                self.note = self.y.round() as i32;
                self.past_mid = 0;
            }
        } else {
            self.past_mid = 0;
        }
    }

    /// Feed a candidate for a new note; returns its average pitch once
    /// `need` consecutive frames agreed.
    /// A frame that cannot start a note breaks any confirmation in progress.
    fn no_candidate(&mut self) -> Option<f64> {
        self.pending = None;
        None
    }

    fn confirm(&mut self, m: f64, need: u32) -> Option<f64> {
        self.pending_misses = 0;
        let (avg, n) = match self.pending {
            Some((p, n)) if (m - p).abs() <= AGREE => ((p * n as f64 + m) / (n + 1) as f64, n + 1),
            _ => (m, 1),
        };
        self.pending = Some((avg, n));
        (n >= need).then_some(avg)
    }

    fn no_pitch(&mut self, gate_open: bool) {
        self.pending_misses += 1;
        if self.pending_misses >= 2 {
            self.pending = None;
        }
        if !gate_open && self.state == PitchState::Active {
            self.state = PitchState::Held;
            self.held_frames = 0;
            return;
        }
        self.count_miss();
    }

    /// A frame that did not refine the shown note.
    fn count_miss(&mut self) {
        match self.state {
            PitchState::Active => {
                self.rejects += 1;
                if self.rejects >= REJECTS_TO_HOLD {
                    self.state = PitchState::Held;
                    self.held_frames = 0;
                }
            }
            PitchState::Held => {
                self.held_frames += 1;
                if self.held_frames >= self.hold_frames {
                    self.state = PitchState::Silent;
                    self.med_len = 0;
                }
            }
            PitchState::Silent => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 0.02;

    fn frame(midi: f64) -> Option<Frame> {
        Some(Frame { midi, clarity: 0.95, rebase: false })
    }

    #[test]
    fn single_outlier_never_reaches_the_display() {
        let mut t = Tracker::new(DT, 1000);
        for _ in 0..10 {
            t.update(true, false, frame(40.02));
        }
        assert_eq!((t.state(), t.note()), (PitchState::Active, 40));
        t.update(true, false, frame(52.0)); // octave-up glitch
        assert_eq!(t.note(), 40);
        assert!((t.midi() - 40.02).abs() < 0.01);
    }

    #[test]
    fn note_name_does_not_flicker_at_the_midpoint() {
        let mut t = Tracker::new(DT, 1000);
        t.update(true, true, frame(45.0));
        t.update(true, false, frame(45.0));
        // Hover around the A/A# midpoint with ±3 cents of jitter.
        let mut names = std::collections::BTreeSet::new();
        for i in 0..40 {
            let jitter = if i % 2 == 0 { 0.03 } else { -0.03 };
            t.update(true, false, frame(45.49 + jitter));
            names.insert(t.note());
        }
        assert_eq!(names.len(), 1, "{names:?}");
    }

    #[test]
    fn holds_then_goes_silent() {
        let mut t = Tracker::new(DT, 400);
        t.update(true, true, frame(50.0));
        t.update(true, false, frame(50.0));
        assert_eq!(t.state(), PitchState::Active);
        t.update(false, false, None);
        assert_eq!(t.state(), PitchState::Held);
        for _ in 0..19 {
            t.update(false, false, None);
        }
        assert_eq!(t.state(), PitchState::Held);
        t.update(false, false, None);
        assert_eq!(t.state(), PitchState::Silent);
    }

    #[test]
    fn octave_guard_prefers_continuity_then_targets() {
        let mut t = Tracker::new(DT, 1000);
        let c = Candidate { midi: 35.0, sub_support: 0.95, sup_support: -0.5, unfolded: None };
        assert_eq!(t.resolve_octave(&c, true), 35.0, "chromatic without targets");
        t.set_targets(&[43, 38, 33, 28, 23]);
        assert_eq!(t.resolve_octave(&c, true), 23.0, "B1 folds to the low B string");
        let fretted = Candidate { midi: 36.0, sub_support: 0.95, sup_support: -0.5, unfolded: None };
        assert_eq!(t.resolve_octave(&fretted, true), 36.0, "no target nearby: stays");
        let mut t = Tracker::new(DT, 1000);
        t.update(true, true, frame(40.0));
        t.update(true, false, frame(40.0));
        let up = Candidate { midi: 52.0, sub_support: 0.9, sup_support: -0.5, unfolded: None };
        assert_eq!(t.resolve_octave(&up, false), 40.0, "harmonic glitch folds back");
        // A weak spectral fold-down (attack thump) is undone by the targets,
        // a strong one is not.
        let mut t = Tracker::new(DT, 1000);
        t.set_targets(&[43, 38, 33, 28]);
        let weak = Candidate { midi: 31.0, sub_support: 0.0, sup_support: 0.0, unfolded: Some((43.0, 0.06)) };
        assert_eq!(t.resolve_octave(&weak, true), 43.0);
        let strong = Candidate { unfolded: Some((43.0, 0.4)), ..weak };
        assert_eq!(t.resolve_octave(&strong, true), 31.0);
    }
}
