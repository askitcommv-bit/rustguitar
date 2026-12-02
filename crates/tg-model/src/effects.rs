//! Note effects (bends, slides, harmonics, ...).

use crate::time::{Duration, NoteValue, Tick};

/// A point on a bend or whammy curve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CurvePoint {
    /// Position along the note, 0..=[`CurvePoint::MAX_POSITION`].
    pub position: u8,
    /// Bend: quarter tones above the fretted pitch (4 = whole tone).
    /// Whammy: semitones (may be negative).
    pub value: i8,
}

impl CurvePoint {
    pub const MAX_POSITION: u8 = 12;

    pub fn new(position: u8, value: i8) -> Self {
        CurvePoint { position: position.min(Self::MAX_POSITION), value }
    }

    /// Offset of this point inside a note of the given length.
    pub fn time_in(&self, duration: Tick) -> Tick {
        duration * self.position as Tick / Self::MAX_POSITION as Tick
    }
}

/// String bend. Values are in quarter tones, same unit as TuxGuitar files.
/// (TuxGuitar's player scaled them with a 2.75 fudge factor against a
/// 7-bit pitch wheel, so a full bend came out about 3% sharp and stepped.)
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Bend {
    pub points: Vec<CurvePoint>,
}

impl Bend {
    /// Common "full bend and hold".
    pub fn full() -> Self {
        Bend { points: vec![CurvePoint::new(0, 0), CurvePoint::new(3, 4), CurvePoint::new(12, 4)] }
    }

    /// Pitch offset (in semitones) at a fractional position 0..=1, linear between points.
    pub fn semitones_at(&self, frac: f64) -> f64 {
        curve_value_at(&self.points, frac) / 2.0
    }

    pub fn max_quarter_tones(&self) -> i8 {
        self.points.iter().map(|p| p.value).max().unwrap_or(0)
    }
}

/// Whammy bar (tremolo bar). Values in semitones.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TremoloBar {
    pub points: Vec<CurvePoint>,
}

impl TremoloBar {
    pub fn dip() -> Self {
        TremoloBar { points: vec![CurvePoint::new(0, 0), CurvePoint::new(6, -2), CurvePoint::new(12, 0)] }
    }

    pub fn semitones_at(&self, frac: f64) -> f64 {
        curve_value_at(&self.points, frac)
    }
}

fn curve_value_at(points: &[CurvePoint], frac: f64) -> f64 {
    if points.is_empty() {
        return 0.0;
    }
    let pos = frac.clamp(0.0, 1.0) * CurvePoint::MAX_POSITION as f64;
    let first = points[0];
    if pos <= first.position as f64 {
        return first.value as f64;
    }
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (pa, pb) = (a.position as f64, b.position as f64);
        if pos <= pb {
            if pb <= pa {
                return b.value as f64;
            }
            let t = (pos - pa) / (pb - pa);
            return a.value as f64 + (b.value as f64 - a.value as f64) * t;
        }
    }
    points.last().map(|p| p.value as f64).unwrap_or(0.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HarmonicKind {
    Natural,
    /// Artificial harmonic; `data` is an index into [`NATURAL_HARMONICS`].
    Artificial,
    /// Tapped harmonic; `data` is the tapped fret offset index.
    Tapped,
    Pinch,
    Semi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Harmonic {
    pub kind: HarmonicKind,
    pub data: u8,
}

/// (fret, semitones above open string) of the natural harmonic nodes.
pub const NATURAL_HARMONICS: [(u8, u8); 6] = [(12, 12), (9, 28), (5, 24), (7, 19), (4, 28), (3, 31)];

impl Harmonic {
    /// Semitones above the *open string* that this harmonic sounds, for a
    /// note fretted at `fret`.
    pub fn sounding_offset(&self, fret: u8) -> i32 {
        match self.kind {
            HarmonicKind::Natural => {
                // Exact node match first (fret 12 -> octave, 7 -> octave+fifth, ...)
                for (f, semis) in NATURAL_HARMONICS {
                    if fret == f || (fret == 24 && f == 12) || (fret == 19 && f == 7) {
                        return semis as i32;
                    }
                }
                fret as i32 + 12
            }
            HarmonicKind::Artificial | HarmonicKind::Tapped => {
                let idx = (self.data as usize).min(NATURAL_HARMONICS.len() - 1);
                fret as i32 + NATURAL_HARMONICS[idx].1 as i32
            }
            HarmonicKind::Pinch | HarmonicKind::Semi => fret as i32 + 12,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum GraceTransition {
    #[default]
    None,
    Slide,
    Bend,
    Hammer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grace {
    pub fret: u8,
    /// 1 = sixty-fourth, 2 = thirty-second, 3 = sixteenth (TuxGuitar codes).
    pub duration: u8,
    pub velocity: u8,
    pub transition: GraceTransition,
    pub on_beat: bool,
    pub dead: bool,
}

impl Grace {
    pub fn ticks(&self) -> Tick {
        let v = match self.duration {
            1 => NoteValue::SixtyFourth,
            2 => NoteValue::ThirtySecond,
            _ => NoteValue::Sixteenth,
        };
        v.ticks()
    }
}

impl Default for Grace {
    fn default() -> Self {
        Grace { fret: 0, duration: 1, velocity: crate::velocity::DEFAULT, transition: GraceTransition::None, on_beat: false, dead: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trill {
    pub fret: u8,
    pub duration: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TremoloPicking {
    pub duration: Duration,
}

/// Slide kinds. TuxGuitar only had a boolean "slide to next note"; Guitar
/// Pro files carry richer information which used to be thrown away.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slide {
    /// Slide to the next note on the same string, which is re-picked.
    Shift,
    /// Legato slide into the next note (not re-picked).
    Legato,
    InFromBelow,
    InFromAbove,
    OutDownward,
    OutUpward,
}

impl Slide {
    pub fn targets_next_note(self) -> bool {
        matches!(self, Slide::Shift | Slide::Legato)
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct NoteEffect {
    pub bend: Option<Bend>,
    pub tremolo_bar: Option<TremoloBar>,
    pub harmonic: Option<Harmonic>,
    pub grace: Option<Grace>,
    pub trill: Option<Trill>,
    pub tremolo_picking: Option<TremoloPicking>,
    pub slide: Option<Slide>,
    pub vibrato: bool,
    pub dead_note: bool,
    /// Hammer-on / pull-off to the next note.
    pub hammer: bool,
    pub ghost_note: bool,
    pub accentuated: bool,
    pub heavy_accentuated: bool,
    pub palm_mute: bool,
    pub staccato: bool,
    pub tapping: bool,
    pub slapping: bool,
    pub popping: bool,
    pub fade_in: bool,
    pub let_ring: bool,
}

impl NoteEffect {
    /// True when the note needs its own pitch-bend lane during playback.
    pub fn uses_pitch_bend(&self) -> bool {
        self.bend.is_some()
            || self.tremolo_bar.is_some()
            || self.vibrato
            || self.slide.is_some()
            || self.grace.map(|g| g.transition == GraceTransition::Bend).unwrap_or(false)
    }

    pub fn is_default(&self) -> bool {
        *self == NoteEffect::default()
    }
}
