//! Speed trainer: play a loop slowly, then speed it up every few passes,
//! to learn a passage faster.
//!
//! [`SpeedRamp`] is the pure schedule (pass number → speed). [`Trainer`] is
//! the small state machine the app feeds with the engine's raw loop-pass
//! counter ([`crate::Player::loop_passes`]); it answers with the new speed
//! when one is due. Speeds are playback factors (1.0 = the written tempo),
//! applied instantly by the engine without rebuilding the sequence.

/// A tempo or tempo change, in BPM or as a percentage of the written tempo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Amount {
    /// Beats per minute (quarter notes), relative to the written tempo at
    /// the loop start.
    Bpm(f64),
    /// Percent of the written tempo. As a step, percentage points
    /// (70 % → 72 % → 74 % for a step of 2).
    Percent(f64),
}

impl Amount {
    /// As a speed factor, given the written tempo. `None` for BPM without
    /// a usable tempo.
    pub fn factor(self, base_bpm: f64) -> Option<f64> {
        match self {
            Amount::Bpm(b) if base_bpm > 0.0 => Some(b / base_bpm),
            Amount::Bpm(_) => None,
            Amount::Percent(p) => Some(p / 100.0),
        }
    }
}

/// Speed schedule over loop passes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpeedRamp {
    /// Speed of the first pass.
    pub start: Amount,
    /// Speed the ramp stops at (may be below `start` to slow down).
    pub target: Amount,
    /// Change per step; its sign is ignored (the direction follows the target).
    pub step: Amount,
    /// Passes played at each speed before the next step (0 acts as 1).
    pub every: u32,
}

/// Speeds are kept within what the engine sensibly plays.
const MIN_SPEED: f64 = 0.1;
const MAX_SPEED: f64 = 4.0;

impl SpeedRamp {
    fn bounds(&self, base_bpm: f64) -> (f64, f64) {
        let clamp = |a: Amount| a.factor(base_bpm).unwrap_or(1.0).clamp(MIN_SPEED, MAX_SPEED);
        (clamp(self.start), clamp(self.target))
    }

    /// Speed factor for pass `pass` (0 = the first time through), given the
    /// written tempo `base_bpm` at the loop start.
    pub fn speed_at(&self, pass: u32, base_bpm: f64) -> f64 {
        let (start, target) = self.bounds(base_bpm);
        let inc = self.step.factor(base_bpm).unwrap_or(0.0).abs();
        let steps = (pass / self.every.max(1)) as f64;
        if target >= start { (start + steps * inc).min(target) } else { (start - steps * inc).max(target) }
    }

    /// Target speed factor.
    pub fn target_speed(&self, base_bpm: f64) -> f64 {
        self.bounds(base_bpm).1
    }

    /// First pass played at the target speed (`None` if never reached).
    pub fn passes_to_target(&self, base_bpm: f64) -> Option<u32> {
        let target = self.target_speed(base_bpm);
        (0..100_000u32).step_by(self.every.max(1) as usize).find(|&p| (self.speed_at(p, base_bpm) - target).abs() < 1e-9)
    }
}

/// Follows a running loop and tells when to change speed.
#[derive(Clone, Debug, PartialEq)]
pub struct Trainer {
    ramp: SpeedRamp,
    base_bpm: f64,
    /// Engine counter value at the last observation (`None` before the first).
    last_raw: Option<u32>,
    passes: u32,
    speed: f64,
}

impl Trainer {
    pub fn new(ramp: SpeedRamp, base_bpm: f64) -> Trainer {
        Trainer { ramp, base_bpm, last_raw: None, passes: 0, speed: ramp.speed_at(0, base_bpm) }
    }

    /// Feed the engine's raw loop-pass counter. Returns the new speed when
    /// it changes. The first observation only sets the baseline; a counter
    /// that goes backwards (the output was reopened) restarts the baseline
    /// without counting passes.
    pub fn observe(&mut self, raw: u32) -> Option<f64> {
        if let Some(last) = self.last_raw
            && raw > last
        {
            self.passes = self.passes.saturating_add(raw - last);
        }
        self.last_raw = Some(raw);
        let next = self.ramp.speed_at(self.passes, self.base_bpm);
        if (next - self.speed).abs() > 1e-12 {
            self.speed = next;
            Some(next)
        } else {
            None
        }
    }

    /// Start over at pass 0 (the next observation sets a new baseline).
    pub fn restart(&mut self) {
        *self = Trainer::new(self.ramp, self.base_bpm);
    }

    /// Completed passes since the trainer started.
    pub fn passes(&self) -> u32 {
        self.passes
    }

    /// Current speed factor.
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Current tempo in BPM (written tempo × speed).
    pub fn bpm(&self) -> f64 {
        self.base_bpm * self.speed
    }

    pub fn ramp(&self) -> &SpeedRamp {
        &self.ramp
    }

    /// True once the target speed is reached.
    pub fn done(&self) -> bool {
        (self.speed - self.ramp.target_speed(self.base_bpm)).abs() < 1e-9
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Amount::{Bpm, Percent};

    fn ramp(start: Amount, target: Amount, step: Amount, every: u32) -> SpeedRamp {
        SpeedRamp { start, target, step, every }
    }

    fn round(x: f64) -> f64 {
        (x * 1000.0).round() / 1000.0
    }

    #[test]
    fn percent_steps_every_pass_stop_at_target() {
        let r = ramp(Percent(70.0), Percent(80.0), Percent(2.0), 1);
        let speeds: Vec<f64> = (0..8).map(|p| round(r.speed_at(p, 120.0))).collect();
        assert_eq!(speeds, vec![0.70, 0.72, 0.74, 0.76, 0.78, 0.80, 0.80, 0.80]);
        assert_eq!(r.passes_to_target(120.0), Some(5));
    }

    #[test]
    fn bpm_steps_every_n_passes() {
        // written tempo 100 BPM: start at 80 BPM, +5 BPM every 3 passes, up to 100 BPM
        let r = ramp(Bpm(80.0), Bpm(100.0), Bpm(5.0), 3);
        let bpm = |p| round(r.speed_at(p, 100.0) * 100.0);
        assert_eq!([bpm(0), bpm(2), bpm(3), bpm(5), bpm(6), bpm(12), bpm(40)], [80.0, 80.0, 85.0, 85.0, 90.0, 100.0, 100.0]);
        assert_eq!(r.passes_to_target(100.0), Some(12));
    }

    #[test]
    fn units_can_be_mixed() {
        // start at 60 % of 140 BPM (84 BPM), +7 BPM per pass, up to the written tempo
        let r = ramp(Percent(60.0), Percent(100.0), Bpm(7.0), 1);
        assert_eq!(round(r.speed_at(1, 140.0) * 140.0), 91.0);
        assert_eq!(r.passes_to_target(140.0), Some(8));
    }

    #[test]
    fn ramp_can_slow_down_and_ignores_bad_input() {
        let r = ramp(Percent(120.0), Percent(100.0), Percent(-10.0), 0);
        assert_eq!(round(r.speed_at(0, 90.0)), 1.2);
        assert_eq!(round(r.speed_at(1, 90.0)), 1.1, "the step's sign follows the target; every=0 acts as 1");
        assert_eq!(round(r.speed_at(9, 90.0)), 1.0);
        let no_tempo = ramp(Percent(50.0), Percent(100.0), Bpm(4.0), 1);
        assert_eq!(no_tempo.speed_at(10, 0.0), 0.5, "no tempo, no BPM steps");
        assert_eq!(no_tempo.passes_to_target(0.0), None);
        let wild = ramp(Percent(1.0), Percent(10_000.0), Percent(500.0), 1);
        assert_eq!((wild.speed_at(0, 120.0), wild.speed_at(99, 120.0)), (0.1, 4.0), "kept within the engine's range");
    }

    #[test]
    fn trainer_counts_passes_from_the_engine_counter() {
        let mut t = Trainer::new(ramp(Percent(50.0), Percent(60.0), Percent(5.0), 2), 120.0);
        assert_eq!(t.speed(), 0.5);
        assert_eq!(t.observe(7), None, "first observation is the baseline");
        assert_eq!(t.passes(), 0);
        assert_eq!(t.observe(8), None, "one pass: not yet a step");
        assert_eq!(t.observe(9).map(round), Some(0.55));
        assert_eq!(t.passes(), 2);
        assert_eq!(round(t.bpm()), 66.0);
        assert_eq!(t.observe(9), None, "no new pass");
        assert_eq!(t.observe(13).map(round), Some(0.6), "several passes at once");
        assert!(t.done());
    }

    #[test]
    fn trainer_survives_a_counter_reset_and_restarts() {
        let mut t = Trainer::new(ramp(Percent(50.0), Percent(100.0), Percent(10.0), 1), 100.0);
        t.observe(40);
        t.observe(42);
        assert_eq!(t.passes(), 2);
        assert_eq!(t.observe(0), None, "output reopened: counter back to 0, no passes counted");
        assert_eq!(t.passes(), 2);
        assert!(t.observe(1).is_some());
        assert_eq!(t.passes(), 3);
        t.restart();
        assert_eq!((t.passes(), t.speed()), (0, 0.5));
        assert_eq!(t.observe(5), None);
    }
}
