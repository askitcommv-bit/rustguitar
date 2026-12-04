//! Pitch spelling, accidentals, clefs and tunings.
//!
//! Spelling deliberately follows the app's own notation view
//! (`tg-render/src/notation.rs`): sharps when the key signature has
//! sharps or no accidentals, flats when it has flats. The exported score
//! then shows exactly the note names the user sees on screen.

use tg_model::{Clef, Track};

pub(crate) const STEP_NAMES: [&str; 7] = ["C", "D", "E", "F", "G", "A", "B"];

// (letter index 0..6 = C..B, alter) per pitch class.
const SHARP: [(u8, i8); 12] = [(0, 0), (0, 1), (1, 0), (1, 1), (2, 0), (3, 0), (3, 1), (4, 0), (4, 1), (5, 0), (5, 1), (6, 0)];
const FLAT: [(u8, i8); 12] = [(0, 0), (1, -1), (1, 0), (2, -1), (2, 0), (3, 0), (4, -1), (4, 0), (5, -1), (5, 0), (6, -1), (6, 0)];

/// Letters that the key signature alters, in the order they are added.
const SHARP_ORDER: [u8; 7] = [3, 0, 4, 1, 5, 2, 6]; // F C G D A E B
const FLAT_ORDER: [u8; 7] = [6, 2, 5, 1, 4, 0, 3]; // B E A D G C F

/// A spelled pitch: letter (0 = C), chromatic alteration and octave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Spelled {
    pub letter: u8,
    pub alter: i8,
    pub octave: i32,
}

impl Spelled {
    pub fn step(&self) -> &'static str {
        STEP_NAMES[self.letter as usize % 7]
    }
}

/// Spell a MIDI pitch in a key. Pitches are clamped to C0..G9, the range
/// MusicXML octaves (0..9) can express, so odd tunings cannot produce an
/// invalid octave.
pub(crate) fn spell(midi: i32, key: i8) -> Spelled {
    let m = midi.clamp(12, 127);
    let pc = m.rem_euclid(12) as usize;
    let (letter, alter) = if key < 0 { FLAT[pc] } else { SHARP[pc] };
    Spelled { letter, alter, octave: m.div_euclid(12) - 1 }
}

/// Alteration the key signature implies for a letter.
pub(crate) fn key_alter(letter: u8, key: i8) -> i8 {
    let n = key.unsigned_abs().min(7) as usize;
    if key > 0 && SHARP_ORDER[..n].contains(&letter) {
        1
    } else if key < 0 && FLAT_ORDER[..n].contains(&letter) {
        -1
    } else {
        0
    }
}

/// Which accidentals to print in one voice of one measure: an accidental
/// is shown when a note's alteration differs from what the key signature
/// or an earlier accidental on the same line/space already implies.
pub(crate) struct AccidentalState {
    key: i8,
    /// Current alteration per staff position (octave * 7 + letter);
    /// `i8::MIN` = untouched, the key signature applies.
    current: [i8; 80],
}

impl AccidentalState {
    pub fn new(key: i8) -> Self {
        AccidentalState { key, current: [i8::MIN; 80] }
    }

    /// The `<accidental>` value to print for this note, if any.
    pub fn print(&mut self, s: Spelled) -> Option<&'static str> {
        let pos = (s.octave * 7 + s.letter as i32).clamp(0, 79) as usize;
        let implied = if self.current[pos] == i8::MIN { key_alter(s.letter, self.key) } else { self.current[pos] };
        if implied == s.alter {
            return None;
        }
        self.current[pos] = s.alter;
        Some(match s.alter {
            1 => "sharp",
            -1 => "flat",
            _ => "natural",
        })
    }
}

/// MusicXML clef sign and line of a model clef.
pub(crate) fn clef_sign(clef: Clef) -> (&'static str, u8) {
    match clef {
        Clef::Treble => ("G", 2),
        Clef::Bass => ("F", 4),
        Clef::Tenor => ("C", 4),
        Clef::Alto => ("C", 3),
    }
}

/// Guitar-family parts are written an octave above sounding pitch. The app
/// decides this from the lowest string (below G3 = guitar or bass range);
/// the export uses the same rule and expresses it as
/// `<clef-octave-change>-1</clef-octave-change>`, so `<pitch>` stays the
/// real sounding pitch and readers draw the familiar "treble 8vb" staff.
pub(crate) fn octave_down(track: &Track) -> bool {
    track.strings.iter().map(|s| s.value).min().unwrap_or(60) < 55
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spelling_follows_key_like_the_app() {
        assert_eq!(spell(61, 0), Spelled { letter: 0, alter: 1, octave: 4 }); // C#4
        assert_eq!(spell(61, -1), Spelled { letter: 1, alter: -1, octave: 4 }); // Db4
        assert_eq!(spell(70, 0).step(), "A"); // A#, like the app (sharps in C)
        assert_eq!(spell(40, 0), Spelled { letter: 2, alter: 0, octave: 2 }); // E2
        assert_eq!(spell(-5, 0).octave, 0, "clamped");
        assert_eq!(spell(200, 0).octave, 9, "clamped");
    }

    #[test]
    fn accidentals_once_per_measure_and_key_aware() {
        let mut a = AccidentalState::new(1); // G major: F#
        assert_eq!(a.print(spell(66, 1)), None); // F#4 in key
        assert_eq!(a.print(spell(65, 1)), Some("natural")); // F4
        assert_eq!(a.print(spell(65, 1)), None); // again: already natural
        assert_eq!(a.print(spell(66, 1)), Some("sharp")); // back to F#
        assert_eq!(a.print(spell(61, 1)), Some("sharp")); // C#4
        assert_eq!(a.print(spell(73, 1)), Some("sharp"), "other octave is another position");
        let mut b = AccidentalState::new(-2); // Bb major
        assert_eq!(b.print(spell(70, -2)), None); // Bb
        assert_eq!(b.print(spell(71, -2)), Some("natural"));
    }

    #[test]
    fn octave_rule() {
        let g = Track::new("g", 1, &tg_model::tuning::GUITAR_STANDARD);
        assert!(octave_down(&g));
        let u = Track::new("u", 1, &tg_model::tuning::UKULELE);
        assert!(!octave_down(&u));
    }
}
