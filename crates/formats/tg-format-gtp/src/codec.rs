//! Value conversions between Guitar Pro encodings and the model.
//!
//! Reader and writer both go through these functions so the two directions
//! cannot drift apart.

use tg_model::{CurvePoint, Division, GraceTransition, HarmonicKind, NoteValue, Slide, velocity};

/// GP bend/whammy positions run 0..=60 along the note.
pub const GP_BEND_POSITION: i32 = 60;
/// GP bend units per model unit (model bend values are quarter tones;
/// TuxGuitar's `GP_BEND_SEMITONE`, kept for compatibility).
pub const GP_BEND_SEMITONE: i32 = 25;
/// GP whammy units per semitone.
pub const GP_WHAMMY_SEMITONE: i32 = GP_BEND_SEMITONE * 2;

/// Number of MIDI channels stored in a GP file (4 ports x 16).
pub const GP_CHANNELS: usize = 64;
/// Strings a GP3/4/5 track can hold.
pub const GP_MAX_STRINGS: usize = 7;

/// Sanity limits shared by reader and writer (the writer refuses to
/// produce a file its own reader would reject). Real files stay far below
/// all of them; anything above is treated as corrupt instead of allocated.
pub const MAX_MEASURES: usize = 32_768;
pub const MAX_TRACKS: usize = 256;
pub const MAX_BEATS: usize = 4_096;
pub const MAX_CURVE_POINTS: usize = 256;

/// Java's `Math.round(float)`: round half up.
pub fn java_round(x: f32) -> i32 {
    (x + 0.5).floor() as i32
}

pub fn velocity_from_gp(v: i8) -> u8 {
    let v = velocity::MIN as i32 + velocity::INCREMENT as i32 * v as i32 - velocity::INCREMENT as i32;
    v.clamp(velocity::MIN as i32, 127) as u8
}

pub fn velocity_to_gp(v: u8) -> i8 {
    let v = v.max(velocity::MIN);
    ((v - velocity::MIN) / velocity::INCREMENT + 1) as i8
}

/// Mixer values (volume, pan, chorus, ...) are stored as 0..=16.
///
/// TuxGuitar read them as `b * 8 - 1` and wrote `(v + 1) / 8`, so a
/// centred pan (64) came back as 63 and never round-tripped. Here `b * 8`
/// (capped at 127) and round-to-nearest on write keep 0, 64 and 127 exact.
pub fn mixer_from_gp(b: i8) -> u8 {
    (b.max(0) as i32 * 8).min(127) as u8
}

pub fn mixer_to_gp(v: u8) -> i8 {
    ((v.min(127) as i32 + 4) / 8).min(16) as i8
}

/// Duration byte: -2 = whole ... 4 = sixty-fourth.
pub fn note_value_from_gp(b: i8) -> NoteValue {
    let exp = (b as i32 + 2).clamp(0, 6) as u32;
    NoteValue::from_denominator(1 << exp).unwrap_or(NoteValue::Quarter)
}

pub fn note_value_to_gp(v: NoteValue) -> i8 {
    (v.denominator().trailing_zeros() as i8) - 2
}

/// Tuplet numerator as stored in the file.
pub fn division_from_gp(enters: i32) -> Division {
    match u8::try_from(enters) {
        Ok(e) => Division::sanitized(e, Division::from_enters(e).times),
        Err(_) => Division::NORMAL,
    }
}

/// Stroke speed code -> duration value (TuxGuitar `toStrokeValue`).
pub fn stroke_value_from_gp(v: i8) -> u8 {
    match v {
        3 => 32,
        4 => 16,
        5 => 8,
        6 => 4,
        _ => 64,
    }
}

pub fn stroke_value_to_gp(v: u8) -> u8 {
    match v {
        32 => 3,
        16 => 4,
        8 => 5,
        4 => 6,
        _ => 2,
    }
}

pub fn bend_point_from_gp(position: i32, value: i32, units_per_step: i32) -> CurvePoint {
    let pos = java_round(position as f32 * CurvePoint::MAX_POSITION as f32 / GP_BEND_POSITION as f32);
    let val = java_round(value as f32 / units_per_step as f32);
    CurvePoint::new(pos.clamp(0, CurvePoint::MAX_POSITION as i32) as u8, val.clamp(-128, 127) as i8)
}

pub fn bend_position_to_gp(p: &CurvePoint) -> i32 {
    p.position.min(CurvePoint::MAX_POSITION) as i32 * GP_BEND_POSITION / CurvePoint::MAX_POSITION as i32
}

pub fn grace_transition_from_gp(t: i32) -> GraceTransition {
    match t {
        1 => GraceTransition::Slide,
        2 => GraceTransition::Bend,
        3 => GraceTransition::Hammer,
        _ => GraceTransition::None,
    }
}

pub fn grace_transition_to_gp(t: GraceTransition) -> u8 {
    match t {
        GraceTransition::None => 0,
        GraceTransition::Slide => 1,
        GraceTransition::Bend => 2,
        GraceTransition::Hammer => 3,
    }
}

/// GP5 slide byte is a bitmask. TuxGuitar collapsed every kind into "slide
/// to next note"; the model keeps the kind. When several bits are set the
/// one that connects to the next note wins.
pub fn slide_from_gp5(bits: u8) -> Slide {
    const ORDER: [(u8, Slide); 6] = [
        (0x01, Slide::Shift),
        (0x02, Slide::Legato),
        (0x04, Slide::OutDownward),
        (0x08, Slide::OutUpward),
        (0x10, Slide::InFromBelow),
        (0x20, Slide::InFromAbove),
    ];
    ORDER.iter().find(|(bit, _)| bits & bit != 0).map(|&(_, s)| s).unwrap_or(Slide::Shift)
}

pub fn slide_to_gp5(s: Slide) -> u8 {
    match s {
        Slide::Shift => 0x01,
        Slide::Legato => 0x02,
        Slide::OutDownward => 0x04,
        Slide::OutUpward => 0x08,
        Slide::InFromBelow => 0x10,
        Slide::InFromAbove => 0x20,
    }
}

/// GP4 slide byte is a signed type code.
pub fn slide_from_gp4(code: i8) -> Slide {
    match code {
        -2 => Slide::InFromAbove,
        -1 => Slide::InFromBelow,
        2 => Slide::Legato,
        3 => Slide::OutDownward,
        4 => Slide::OutUpward,
        _ => Slide::Shift,
    }
}

/// Trill period code -> note value.
pub fn trill_from_gp(period: i8) -> Option<NoteValue> {
    match period {
        1 => Some(NoteValue::Sixteenth),
        2 => Some(NoteValue::ThirtySecond),
        3 => Some(NoteValue::SixtyFourth),
        _ => None,
    }
}

pub fn trill_to_gp(v: NoteValue) -> i8 {
    match v {
        NoteValue::ThirtySecond => 2,
        NoteValue::SixtyFourth => 3,
        _ => 1,
    }
}

pub fn tremolo_picking_from_gp(code: u8) -> Option<NoteValue> {
    match code {
        1 => Some(NoteValue::Eighth),
        2 => Some(NoteValue::Sixteenth),
        3 => Some(NoteValue::ThirtySecond),
        _ => None,
    }
}

pub fn tremolo_picking_to_gp(v: NoteValue) -> i8 {
    match v {
        NoteValue::Whole | NoteValue::Half | NoteValue::Quarter | NoteValue::Eighth => 1,
        NoteValue::Sixteenth => 2,
        _ => 3,
    }
}

/// GP5 harmonic type byte.
pub fn harmonic_to_gp5(kind: HarmonicKind) -> i8 {
    match kind {
        HarmonicKind::Natural => 1,
        HarmonicKind::Artificial => 2,
        HarmonicKind::Tapped => 3,
        HarmonicKind::Pinch => 4,
        HarmonicKind::Semi => 5,
    }
}

/// Bit in the beat's string mask for a 1-based string number
/// (bit 6 = string 1 ... bit 0 = string 7).
pub fn string_bit(string: u8) -> Option<u8> {
    (1..=GP_MAX_STRINGS as u8).contains(&string).then(|| 1u8 << (7 - string))
}

/// Key signature byte: positive = sharps, negative = flats.
pub fn key_from_gp(b: i8) -> i8 {
    b.clamp(-7, 7)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn velocities_round_trip() {
        for (_, v) in velocity::NAMES {
            assert_eq!(velocity_from_gp(velocity_to_gp(v)), v);
        }
    }

    #[test]
    fn mixer_keeps_landmarks() {
        for v in [0u8, 8, 64, 120, 127] {
            assert_eq!(mixer_from_gp(mixer_to_gp(v)), v);
        }
    }

    #[test]
    fn durations_round_trip() {
        for v in NoteValue::ALL {
            assert_eq!(note_value_from_gp(note_value_to_gp(v)), v);
        }
        assert_eq!(note_value_from_gp(-2), NoteValue::Whole);
        assert_eq!(note_value_from_gp(100), NoteValue::SixtyFourth);
    }

    #[test]
    fn string_bits() {
        assert_eq!(string_bit(1), Some(0x40));
        assert_eq!(string_bit(7), Some(0x01));
        assert_eq!(string_bit(8), None);
        assert_eq!(string_bit(0), None);
    }
}
