//! Exact musical time.
//!
//! TuxGuitar historically used 960 ticks per quarter note, which cannot
//! represent most tuplets exactly (7-tuplets, 11-tuplets, ...) and caused
//! accumulating rounding errors when beats were laid end to end. Later
//! versions bolted a second "precise" time base next to the legacy one, and
//! the two could drift apart.
//!
//! Here there is only one time base: [`Tick`] counts fractions of a whole note
//! such that every supported duration (all dots and all supported tuplets) is
//! an exact integer. It is the same unit as TuxGuitar's `preciseStart`, so
//! `.tg` files round-trip without conversion loss.

/// Position or length in precise ticks.
pub type Tick = i64;

/// Precise ticks per whole note: lcm(64, 3, 5, 7, 9, 11, 13) * 4.
pub const WHOLE: Tick = 11_531_520;
/// Precise ticks per quarter note.
pub const QUARTER: Tick = WHOLE / 4;
/// Classic MIDI resolution used when exporting standard MIDI files.
pub const MIDI_PPQ: i64 = 960;

/// Convert precise ticks to MIDI ticks at [`MIDI_PPQ`], rounding to nearest.
/// Always convert *absolute* positions (never sum converted lengths) so the
/// rounding error never accumulates.
pub fn to_midi_ticks(t: Tick) -> i64 {
    let num = t * MIDI_PPQ;
    if num >= 0 { (num + QUARTER / 2) / QUARTER } else { (num - QUARTER / 2) / QUARTER }
}

/// Convert MIDI ticks at the given resolution to precise ticks (nearest).
pub fn from_midi_ticks(t: i64, ppq: i64) -> Tick {
    let num = t * QUARTER;
    (num + ppq / 2) / ppq
}

/// A tuplet ratio: `enters` notes played in the time of `times`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Division {
    pub enters: u8,
    pub times: u8,
}

impl Division {
    pub const NORMAL: Division = Division { enters: 1, times: 1 };
    pub const TRIPLET: Division = Division { enters: 3, times: 2 };

    /// All tuplets the model supports (same set as TuxGuitar).
    pub const ALL: [Division; 10] = [
        Division { enters: 1, times: 1 },
        Division { enters: 3, times: 2 },
        Division { enters: 5, times: 4 },
        Division { enters: 6, times: 4 },
        Division { enters: 7, times: 4 },
        Division { enters: 9, times: 8 },
        Division { enters: 10, times: 8 },
        Division { enters: 11, times: 8 },
        Division { enters: 12, times: 8 },
        Division { enters: 13, times: 8 },
    ];

    pub fn is_normal(&self) -> bool {
        self.enters == self.times
    }

    /// Return the closest supported division for an arbitrary `enters`
    /// (file formats sometimes store only the numerator).
    pub fn from_enters(enters: u8) -> Division {
        Self::ALL.iter().copied().find(|d| d.enters == enters).unwrap_or(Division::NORMAL)
    }

    /// Sanitise a ratio read from a file: unsupported ratios fall back to the
    /// standard ratio for that numerator so tick arithmetic stays exact.
    pub fn sanitized(enters: u8, times: u8) -> Division {
        let d = Division { enters, times };
        if Self::ALL.contains(&d) { d } else { Self::from_enters(enters) }
    }
}

impl Default for Division {
    fn default() -> Self {
        Division::NORMAL
    }
}

/// Base note value. Stored as the denominator of the fraction of a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum NoteValue {
    Whole = 1,
    Half = 2,
    Quarter = 4,
    Eighth = 8,
    Sixteenth = 16,
    ThirtySecond = 32,
    SixtyFourth = 64,
}

impl NoteValue {
    pub const ALL: [NoteValue; 7] = [
        NoteValue::Whole,
        NoteValue::Half,
        NoteValue::Quarter,
        NoteValue::Eighth,
        NoteValue::Sixteenth,
        NoteValue::ThirtySecond,
        NoteValue::SixtyFourth,
    ];

    pub fn denominator(self) -> u8 {
        self as u8
    }

    pub fn from_denominator(d: u32) -> Option<NoteValue> {
        Some(match d {
            1 => NoteValue::Whole,
            2 => NoteValue::Half,
            4 => NoteValue::Quarter,
            8 => NoteValue::Eighth,
            16 => NoteValue::Sixteenth,
            32 => NoteValue::ThirtySecond,
            64 => NoteValue::SixtyFourth,
            _ => return None,
        })
    }

    /// Nearest valid value for an arbitrary denominator (robust file loading).
    pub fn nearest(d: u32) -> NoteValue {
        let mut best = NoteValue::Quarter;
        let mut best_diff = u32::MAX;
        for v in Self::ALL {
            let diff = (v as u32).abs_diff(d);
            if diff < best_diff {
                best = v;
                best_diff = diff;
            }
        }
        best
    }

    /// Next longer value (half of the denominator), saturating at a whole.
    pub fn longer(self) -> NoteValue {
        Self::from_denominator((self as u32 / 2).max(1)).unwrap_or(NoteValue::Whole)
    }

    /// Next shorter value, saturating at a sixty-fourth.
    pub fn shorter(self) -> NoteValue {
        Self::from_denominator((self as u32 * 2).min(64)).unwrap_or(NoteValue::SixtyFourth)
    }

    pub fn ticks(self) -> Tick {
        WHOLE / self as Tick
    }
}

/// A rhythmic duration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Duration {
    pub value: NoteValue,
    pub dotted: bool,
    pub double_dotted: bool,
    pub division: Division,
}

impl Default for Duration {
    fn default() -> Self {
        Duration::new(NoteValue::Quarter)
    }
}

impl Duration {
    pub const fn new(value: NoteValue) -> Self {
        Duration { value, dotted: false, double_dotted: false, division: Division::NORMAL }
    }

    pub fn with_dots(mut self, dotted: bool, double_dotted: bool) -> Self {
        self.dotted = dotted && !double_dotted;
        self.double_dotted = double_dotted;
        self
    }

    pub fn with_division(mut self, division: Division) -> Self {
        self.division = division;
        self
    }

    /// Exact length in precise ticks.
    pub fn ticks(&self) -> Tick {
        let base = self.value.ticks();
        let mut t = base;
        if self.double_dotted {
            t += base / 2 + base / 4;
        } else if self.dotted {
            t += base / 2;
        }
        t * self.division.times as Tick / self.division.enters as Tick
    }

    /// Find a single duration exactly equal to `ticks`, if one exists.
    pub fn from_ticks(ticks: Tick) -> Option<Duration> {
        for division in Division::ALL {
            for value in NoteValue::ALL {
                for (dotted, double_dotted) in [(false, false), (true, false), (false, true)] {
                    let d = Duration { value, dotted, double_dotted, division };
                    if d.ticks() == ticks {
                        return Some(d);
                    }
                }
            }
        }
        None
    }

    /// Split a length into a sequence of plain (non-tuplet where possible)
    /// durations whose sum is exactly `ticks`. Used to fill measures with rests.
    pub fn split(ticks: Tick) -> Vec<Duration> {
        let mut out = Vec::new();
        let mut rest = ticks;
        if rest <= 0 {
            return out;
        }
        if let Some(d) = Duration::from_ticks(rest) {
            out.push(d);
            return out;
        }
        // Greedy on powers of two first, then dotted, then any tuplet unit.
        while rest > 0 {
            let mut picked = None;
            'outer: for division in Division::ALL {
                for value in NoteValue::ALL {
                    let d = Duration::new(value).with_division(division);
                    if d.ticks() <= rest {
                        picked = Some(d);
                        break 'outer;
                    }
                }
            }
            match picked {
                Some(d) => {
                    rest -= d.ticks();
                    out.push(d);
                }
                None => break, // not representable; caller keeps the remainder empty
            }
        }
        out
    }
}

/// Time signature: `numerator` beats of `denominator` value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TimeSignature {
    pub numerator: u8,
    pub denominator: NoteValue,
}

impl Default for TimeSignature {
    fn default() -> Self {
        TimeSignature { numerator: 4, denominator: NoteValue::Quarter }
    }
}

impl TimeSignature {
    pub fn new(numerator: u8, denominator: NoteValue) -> Self {
        TimeSignature { numerator: numerator.max(1), denominator }
    }

    /// Length of one full measure in precise ticks.
    pub fn measure_length(&self) -> Tick {
        self.numerator.max(1) as Tick * self.denominator.ticks()
    }

    /// Length of one metronome click.
    pub fn beat_length(&self) -> Tick {
        self.denominator.ticks()
    }
}

/// Tempo expressed as `value` beats of `base` per minute (optionally dotted),
/// e.g. "dotted quarter = 60". The quarter-note BPM is derived exactly as a
/// float; TuxGuitar truncated it to an integer, so e.g. eighth = 125 played
/// at 62 instead of 62.5 quarter BPM.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tempo {
    pub value: f32,
    pub base: NoteValue,
    pub dotted: bool,
}

impl Default for Tempo {
    fn default() -> Self {
        Tempo::quarter(120.0)
    }
}

impl Tempo {
    pub const MIN_BPM: f32 = 1.0;
    pub const MAX_BPM: f32 = 960.0;

    pub fn quarter(bpm: f32) -> Self {
        Tempo { value: bpm.clamp(Self::MIN_BPM, Self::MAX_BPM), base: NoteValue::Quarter, dotted: false }
    }

    /// Quarter notes per minute.
    pub fn quarter_bpm(&self) -> f64 {
        let mut q = self.value as f64 * 4.0 / self.base as u8 as f64;
        if self.dotted {
            q *= 1.5;
        }
        q.max(Self::MIN_BPM as f64)
    }

    /// Seconds per precise tick.
    pub fn seconds_per_tick(&self) -> f64 {
        60.0 / self.quarter_bpm() / QUARTER as f64
    }

    /// Microseconds per quarter note (MIDI tempo meta event).
    pub fn usq(&self) -> u32 {
        (60_000_000.0 / self.quarter_bpm()).round() as u32
    }

    pub fn from_usq(usq: u32) -> Self {
        Tempo::quarter((60_000_000.0 / usq.max(1) as f64) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_durations_are_exact() {
        for division in Division::ALL {
            for value in NoteValue::ALL {
                for (dot, ddot) in [(false, false), (true, false), (false, true)] {
                    let d = Duration { value, dotted: dot, double_dotted: ddot, division };
                    let base = value.ticks();
                    let mut num = base * 4;
                    if dot {
                        num = base * 6;
                    }
                    if ddot {
                        num = base * 7;
                    }
                    assert_eq!(d.ticks() * 4 * division.enters as i64, num * division.times as i64, "{d:?}");
                }
            }
        }
    }

    #[test]
    fn seven_tuplets_sum_exactly() {
        let d = Duration::new(NoteValue::Sixteenth).with_division(Division { enters: 7, times: 4 });
        assert_eq!(d.ticks() * 7, QUARTER);
    }

    #[test]
    fn midi_conversion_rounds_absolute() {
        assert_eq!(to_midi_ticks(QUARTER), 960);
        assert_eq!(to_midi_ticks(QUARTER / 7 * 3), 411);
        assert_eq!(from_midi_ticks(960, 960), QUARTER);
    }

    #[test]
    fn tempo_is_not_truncated() {
        let t = Tempo { value: 125.0, base: NoteValue::Eighth, dotted: false };
        assert!((t.quarter_bpm() - 62.5).abs() < 1e-9);
    }

    #[test]
    fn split_fills_exactly() {
        let ts = TimeSignature::new(7, NoteValue::Eighth);
        let parts = Duration::split(ts.measure_length());
        assert_eq!(parts.iter().map(|d| d.ticks()).sum::<Tick>(), ts.measure_length());
    }
}
