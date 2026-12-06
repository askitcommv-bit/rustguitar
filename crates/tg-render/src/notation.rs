//! Standard notation helpers: pitch spelling, staff positions, accidentals.

use tg_model::Clef;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accidental {
    Natural,
    Sharp,
    Flat,
}

/// A spelled pitch: diatonic step (C0 = 0, D0 = 1, ...) and its accidental.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spelled {
    pub step: i32,
    pub accidental: Accidental,
}

// (letter index 0..6 = C..B, accidental) for each pitch class, sharp and flat spellings
const SHARP: [(i32, Accidental); 12] = [
    (0, Accidental::Natural),
    (0, Accidental::Sharp),
    (1, Accidental::Natural),
    (1, Accidental::Sharp),
    (2, Accidental::Natural),
    (3, Accidental::Natural),
    (3, Accidental::Sharp),
    (4, Accidental::Natural),
    (4, Accidental::Sharp),
    (5, Accidental::Natural),
    (5, Accidental::Sharp),
    (6, Accidental::Natural),
];
const FLAT: [(i32, Accidental); 12] = [
    (0, Accidental::Natural),
    (1, Accidental::Flat),
    (1, Accidental::Natural),
    (2, Accidental::Flat),
    (2, Accidental::Natural),
    (3, Accidental::Natural),
    (4, Accidental::Flat),
    (4, Accidental::Natural),
    (5, Accidental::Flat),
    (5, Accidental::Natural),
    (6, Accidental::Flat),
    (6, Accidental::Natural),
];

/// Order in which sharps / flats are added to key signatures (letter indices).
pub const SHARP_ORDER: [i32; 7] = [3, 0, 4, 1, 5, 2, 6]; // F C G D A E B
pub const FLAT_ORDER: [i32; 7] = [6, 2, 5, 1, 4, 0, 3]; // B E A D G C F

pub fn spell(midi: i32, key: i8) -> Spelled {
    let pc = midi.rem_euclid(12) as usize;
    let octave = midi.div_euclid(12) - 1;
    let (letter, acc) = if key < 0 { FLAT[pc] } else { SHARP[pc] };
    Spelled { step: octave * 7 + letter, accidental: acc }
}

/// Accidental implied by the key signature for a letter.
pub fn key_accidental(letter: i32, key: i8) -> Accidental {
    let n = key.unsigned_abs() as usize;
    if key > 0 && SHARP_ORDER[..n.min(7)].contains(&letter) {
        Accidental::Sharp
    } else if key < 0 && FLAT_ORDER[..n.min(7)].contains(&letter) {
        Accidental::Flat
    } else {
        Accidental::Natural
    }
}

/// Diatonic step of the bottom staff line for a clef.
pub fn bottom_line_step(clef: Clef) -> i32 {
    match clef {
        Clef::Treble => 4 * 7 + 2, // E4
        Clef::Bass => 2 * 7 + 4,   // G2
        Clef::Alto => 3 * 7 + 3,   // F3
        Clef::Tenor => 3 * 7 + 1,  // D3
    }
}

/// Guitar-family parts are written an octave above sounding pitch.
/// `lowest_open` is the lowest open string, in MIDI.
pub fn written_shift(lowest_open: u8) -> i32 {
    if lowest_open < 55 { 12 } else { 0 }
}

/// Staff step of a written pitch (0 = bottom line), spelled in `key`.
pub fn staff_step_of(midi: i32, clef: Clef, key: i8) -> i32 {
    spell(midi, key).step - bottom_line_step(clef)
}

/// Written pitch of a staff step, spelled the way the key signature would.
pub fn pitch_at_step(step: i32, clef: Clef, key: i8) -> i32 {
    midi_of_step(step + bottom_line_step(clef), key)
}

/// Move `midi` by diatonic steps, spelling the arrival in `key`.
pub fn shift_diatonic(midi: i32, key: i8, steps: i32) -> i32 {
    midi_of_step(spell(midi, key).step + steps, key)
}

fn midi_of_step(abs_step: i32, key: i8) -> i32 {
    let letter = abs_step.rem_euclid(7);
    let octave = abs_step.div_euclid(7);
    // C D E F G A B
    const PC: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
    let mut midi = (octave + 1) * 12 + PC[letter as usize];
    midi += match key_accidental(letter, key) {
        Accidental::Sharp => 1,
        Accidental::Flat => -1,
        Accidental::Natural => 0,
    };
    midi
}

/// Tracks the accidentals already written in a measure.
pub struct AccidentalState {
    key: i8,
    // per absolute step, the accidental currently in force
    altered: Vec<(i32, Accidental)>,
}

impl AccidentalState {
    pub fn new(key: i8) -> Self {
        AccidentalState { key, altered: Vec::new() }
    }

    /// Returns the accidental to print (if any) and records it.
    pub fn print(&mut self, s: Spelled) -> Option<Accidental> {
        let current = self
            .altered
            .iter()
            .rev()
            .find(|(st, _)| *st == s.step)
            .map(|(_, a)| *a)
            .unwrap_or_else(|| key_accidental(s.step.rem_euclid(7), self.key));
        if current == s.accidental {
            None
        } else {
            self.altered.push((s.step, s.accidental));
            Some(s.accidental)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spelling_follows_key() {
        assert_eq!(spell(61, 2), Spelled { step: 4 * 7, accidental: Accidental::Sharp });
        assert_eq!(spell(61, -3), Spelled { step: 4 * 7 + 1, accidental: Accidental::Flat });
        assert_eq!(spell(64, 0).step, bottom_line_step(Clef::Treble));
    }

    #[test]
    fn accidentals_print_once_per_measure() {
        let mut st = AccidentalState::new(0);
        assert_eq!(st.print(spell(61, 0)), Some(Accidental::Sharp));
        assert_eq!(st.print(spell(61, 0)), None);
        assert_eq!(st.print(spell(60, 0)), Some(Accidental::Natural));
        let mut g = AccidentalState::new(1); // G major: F#
        assert_eq!(g.print(spell(66, 1)), None);
        assert_eq!(g.print(spell(65, 1)), Some(Accidental::Natural));
    }

    #[test]
    fn staff_step_round_trips_through_the_key() {
        assert_eq!(pitch_at_step(0, Clef::Treble, 0), 64);
        assert_eq!(staff_step_of(64, Clef::Treble, 0), 0);
        assert_eq!(pitch_at_step(1, Clef::Treble, 0), 65);
        assert_eq!(pitch_at_step(1, Clef::Treble, 1), 66); // G major: the F line is F#
        assert_eq!(shift_diatonic(64, 0, 1), 65);
        assert_eq!(shift_diatonic(64, 0, -1), 62);
        assert_eq!(shift_diatonic(64, 1, 1), 66);
        assert_eq!(shift_diatonic(66, 1, 1), 67);
        assert_eq!(shift_diatonic(64, 0, 7), 76);
        assert_eq!(written_shift(40), 12);
        assert_eq!(written_shift(60), 0);
    }
}
