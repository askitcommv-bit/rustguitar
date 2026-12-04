//! Note arithmetic and matching a reading to an instrument's strings.
//!
//! Conventions match tg-model: MIDI note numbers, sharps, C4 = 60, and
//! tunings listed with string 1 (the highest) first.

use crate::reading::Reading;

const NOTE_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// Pitch-class name of a MIDI note, sharps ("C#"). No allocation.
pub fn note_name(midi: u8) -> &'static str {
    NOTE_NAMES[(midi % 12) as usize]
}

/// Scientific octave of a MIDI note (C4 = 60, so A0 = 21 is octave 0).
pub fn note_octave(midi: u8) -> i8 {
    (midi / 12) as i8 - 1
}

/// Frequency of a (fractional) MIDI note for a given A4.
pub fn midi_to_hz(midi: f32, a4: f32) -> f32 {
    a4 * 2f32.powf((midi - 69.0) / 12.0)
}

/// Fractional MIDI note of a frequency for a given A4.
pub fn hz_to_midi(hz: f32, a4: f32) -> f32 {
    69.0 + 12.0 * (hz / a4).log2()
}

/// Which string a reading most likely belongs to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StringMatch {
    /// 1-based string number (1 = highest string, as in the tuning list).
    pub string: usize,
    /// MIDI note of that open string.
    pub target_midi: u8,
    /// Its exact frequency at the reading's reference pitch.
    pub target_hz: f32,
    /// How far the reading is from it, in cents (positive = sharp). Can be
    /// several hundred when the string is far off or a fretted note is
    /// playing; the UI decides how far is "this string".
    pub cents: f32,
}

/// How much closer (in cents) another string must be before the match moves
/// away from `previous`. Keeps the highlighted string steady while a string
/// is being tuned up from far below its target.
const STICKY_CENTS: f32 = 30.0;

/// The string nearest to `reading`, given the open-string MIDI notes of the
/// track (`tuning`, string 1 first). Pass the previous result's `string` as
/// `previous` for stickiness. `None` when the reading has no note or the
/// tuning has no playable strings (drum tracks use 0 for every string).
pub fn match_string(reading: &Reading, tuning: &[u8], previous: Option<usize>) -> Option<StringMatch> {
    if !reading.has_note() || !reading.midi.is_finite() {
        return None;
    }
    let make = |i: usize| {
        let target = tuning[i];
        StringMatch {
            string: i + 1,
            target_midi: target,
            target_hz: midi_to_hz(target as f32, reading.reference_a4),
            cents: (reading.midi - target as f32) * 100.0,
        }
    };
    let best = (0..tuning.len()).filter(|&i| tuning[i] >= 12).map(make).min_by(|a, b| a.cents.abs().total_cmp(&b.cents.abs()))?;
    if let Some(p) = previous
        && (1..=tuning.len()).contains(&p)
        && tuning[p - 1] >= 12
    {
        let prev = make(p - 1);
        if prev.cents.abs() <= best.cents.abs() + STICKY_CENTS {
            return Some(prev);
        }
    }
    Some(best)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reading::PitchState;

    const GUITAR: [u8; 6] = [64, 59, 55, 50, 45, 40];
    const BASS5: [u8; 5] = [43, 38, 33, 28, 23];
    const UKULELE: [u8; 4] = [69, 64, 60, 67];

    fn reading(midi: f32) -> Reading {
        Reading { state: PitchState::Active, midi, note: midi.round() as u8, ..Default::default() }
    }

    #[test]
    fn names_and_octaves_follow_scientific_pitch() {
        assert_eq!((note_name(60), note_octave(60)), ("C", 4));
        assert_eq!((note_name(23), note_octave(23)), ("B", 0));
        assert_eq!((note_name(30), note_octave(30)), ("F#", 1));
        assert!((midi_to_hz(23.0, 440.0) - 30.8677).abs() < 1e-3);
        assert!((hz_to_midi(440.0, 440.0) - 69.0).abs() < 1e-6);
        assert!((hz_to_midi(415.0, 415.0) - 69.0).abs() < 1e-6);
    }

    #[test]
    fn picks_the_nearest_string_with_signed_cents() {
        let m = match_string(&reading(40.05), &GUITAR, None).unwrap();
        assert_eq!((m.string, m.target_midi), (6, 40));
        assert!((m.cents - 5.0).abs() < 1e-3);
        let m = match_string(&reading(22.9), &BASS5, None).unwrap();
        assert_eq!(m.string, 5);
        assert!((m.cents + 10.0).abs() < 1e-3);
        // Re-entrant ukulele: G4 (string 4) is above C4 (string 3).
        assert_eq!(match_string(&reading(67.2), &UKULELE, None).unwrap().string, 4);
        assert_eq!(match_string(&reading(59.8), &UKULELE, None).unwrap().string, 3);
    }

    #[test]
    fn previous_string_is_sticky_between_two_strings() {
        // Between A2 (45) and D3 (50): 47.6 is nearer D3 by 20 cents.
        let m = match_string(&reading(47.6), &GUITAR, Some(5)).unwrap();
        assert_eq!(m.string, 5, "stays on A while within 30 cents of the nearer string");
        let m = match_string(&reading(48.0), &GUITAR, Some(5)).unwrap();
        assert_eq!(m.string, 4, "moves on once D is clearly nearer");
    }

    #[test]
    fn silent_reading_or_drum_tuning_matches_nothing() {
        assert!(match_string(&Reading::default(), &GUITAR, None).is_none());
        assert!(match_string(&reading(40.0), &[0; 6], None).is_none());
        assert!(match_string(&reading(40.0), &[], None).is_none());
    }
}
