//! Pitch classes and spelled note names.
//!
//! The engine works on pitch classes (0 = C … 11 = B) because chord
//! identity does not depend on octave or enharmonic spelling. Names shown
//! to the user are [`NoteName`]s: a letter plus an accidental, so that the
//! same pitch class can be written C# in A major and Db in Ab major.

use crate::kind::Interval;
use std::fmt;

/// The seven note letters, in scale order starting from C.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Letter {
    C,
    D,
    E,
    F,
    G,
    A,
    B,
}

impl Letter {
    pub const ALL: [Letter; 7] = [Letter::C, Letter::D, Letter::E, Letter::F, Letter::G, Letter::A, Letter::B];

    /// Pitch class of the letter without accidental.
    pub const fn natural(self) -> u8 {
        match self {
            Letter::C => 0,
            Letter::D => 2,
            Letter::E => 4,
            Letter::F => 5,
            Letter::G => 7,
            Letter::A => 9,
            Letter::B => 11,
        }
    }

    /// Position in C D E F G A B (0..=6).
    pub const fn index(self) -> u8 {
        self as u8
    }

    /// Letter at a scale position; wraps every 7 so `C + 8 steps` is D.
    pub fn from_index(i: u8) -> Letter {
        Self::ALL[(i % 7) as usize]
    }

    pub const fn as_char(self) -> char {
        match self {
            Letter::C => 'C',
            Letter::D => 'D',
            Letter::E => 'E',
            Letter::F => 'F',
            Letter::G => 'G',
            Letter::A => 'A',
            Letter::B => 'B',
        }
    }

    /// Case-insensitive, so hand-typed "am" or "f#" still parse.
    pub fn from_char(c: char) -> Option<Letter> {
        Some(match c.to_ascii_uppercase() {
            'C' => Letter::C,
            'D' => Letter::D,
            'E' => Letter::E,
            'F' => Letter::F,
            'G' => Letter::G,
            'A' => Letter::A,
            'B' => Letter::B,
            _ => return None,
        })
    }
}

/// How chord names are written: plain ASCII (`Bbmaj7`, `C#m7b5`) or with
/// music symbols (`B♭Δ7`, `C♯ø7`). ASCII is the canonical form stored in
/// files; Unicode is for display in fonts that have the glyphs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Style {
    #[default]
    Ascii,
    Unicode,
}

/// Which accidental to use for a black-key pitch class when nothing else
/// (such as the chord's own structure) decides it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Accidentals {
    /// C# D# F# G# A#.
    Sharps,
    /// Db Eb Gb Ab Bb.
    Flats,
    /// What chord charts use without a key context: C# Eb F# Ab Bb.
    #[default]
    Auto,
}

impl Accidentals {
    /// From a key signature (-7 = seven flats … +7 = seven sharps), as stored
    /// in `Measure::key_signature`. C major / A minor gives [`Accidentals::Auto`].
    pub fn from_key(key: i8) -> Self {
        match key {
            k if k > 0 => Accidentals::Sharps,
            k if k < 0 => Accidentals::Flats,
            _ => Accidentals::Auto,
        }
    }
}

/// A spelled note name such as `F#` or `Bb`, without octave.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NoteName {
    pub letter: Letter,
    /// Semitones added to the letter: -2 = double flat … +2 = double sharp.
    pub accidental: i8,
}

const SHARP_SPELLING: [(Letter, i8); 12] = [
    (Letter::C, 0),
    (Letter::C, 1),
    (Letter::D, 0),
    (Letter::D, 1),
    (Letter::E, 0),
    (Letter::F, 0),
    (Letter::F, 1),
    (Letter::G, 0),
    (Letter::G, 1),
    (Letter::A, 0),
    (Letter::A, 1),
    (Letter::B, 0),
];
const FLAT_SPELLING: [(Letter, i8); 12] = [
    (Letter::C, 0),
    (Letter::D, -1),
    (Letter::D, 0),
    (Letter::E, -1),
    (Letter::E, 0),
    (Letter::F, 0),
    (Letter::G, -1),
    (Letter::G, 0),
    (Letter::A, -1),
    (Letter::A, 0),
    (Letter::B, -1),
    (Letter::B, 0),
];
const AUTO_SPELLING: [(Letter, i8); 12] = [
    (Letter::C, 0),
    (Letter::C, 1),
    (Letter::D, 0),
    (Letter::E, -1),
    (Letter::E, 0),
    (Letter::F, 0),
    (Letter::F, 1),
    (Letter::G, 0),
    (Letter::A, -1),
    (Letter::A, 0),
    (Letter::B, -1),
    (Letter::B, 0),
];

impl NoteName {
    pub const fn new(letter: Letter, accidental: i8) -> Self {
        NoteName { letter, accidental }
    }

    pub const fn natural(letter: Letter) -> Self {
        NoteName { letter, accidental: 0 }
    }

    /// Pitch class 0..=11 (0 = C).
    pub fn pitch_class(self) -> u8 {
        (self.letter.natural() as i16 + self.accidental as i16).rem_euclid(12) as u8
    }

    /// Spell a pitch class. Never produces E#, B#, Cb, Fb or double
    /// accidentals: chord charts avoid them even in keys that would justify
    /// them, and they confuse readers more than they help.
    pub fn spell(pc: u8, accidentals: Accidentals) -> Self {
        let table = match accidentals {
            Accidentals::Sharps => &SHARP_SPELLING,
            Accidentals::Flats => &FLAT_SPELLING,
            Accidentals::Auto => &AUTO_SPELLING,
        };
        let (letter, accidental) = table[(pc % 12) as usize];
        NoteName { letter, accidental }
    }

    /// Parse a whole string such as "F#", "Bb", "e♭". Surrounding
    /// whitespace is ignored.
    pub fn parse(s: &str) -> Option<Self> {
        let (n, rest) = Self::parse_prefix(s.trim())?;
        rest.is_empty().then_some(n)
    }

    /// Parse a note at the start of `s` and return the remainder. A `b`
    /// right after the letter is always read as a flat, which is what every
    /// chord chart means by "Bb" or "Eb7".
    pub(crate) fn parse_prefix(s: &str) -> Option<(Self, &str)> {
        let mut chars = s.char_indices();
        let (_, first) = chars.next()?;
        let letter = Letter::from_char(first)?;
        let mut accidental = 0i8;
        let mut end = first.len_utf8();
        for (i, c) in chars {
            let step = match c {
                '#' | '♯' => 1,
                'b' | '♭' => -1,
                _ => break,
            };
            if accidental.abs() >= 2 || (accidental != 0 && accidental.signum() != step) {
                break;
            }
            accidental += step;
            end = i + c.len_utf8();
        }
        Some((NoteName { letter, accidental }, &s[end..]))
    }

    /// True for spellings chord charts avoid: E#, B#, Cb, Fb and doubles.
    pub fn is_unusual(self) -> bool {
        self.accidental.abs() > 1
            || matches!((self.letter, self.accidental), (Letter::E, 1) | (Letter::B, 1) | (Letter::C, -1) | (Letter::F, -1))
    }

    /// The note an interval above this one, spelled from the interval's
    /// degree (a minor third above C is Eb, not D#). Falls back to a plain
    /// spelling when the result would need more than a double accidental.
    pub fn interval_above(self, interval: Interval) -> NoteName {
        let steps = (interval.degree.max(1) - 1) % 7;
        let letter = Letter::from_index(self.letter.index() + steps);
        let target = (self.pitch_class() as i16 + interval.semitones as i16).rem_euclid(12);
        let mut acc = (target - letter.natural() as i16).rem_euclid(12);
        if acc > 6 {
            acc -= 12;
        }
        if acc.abs() > 2 {
            let fallback = if self.accidental < 0 { Accidentals::Flats } else { Accidentals::Sharps };
            return NoteName::spell(target as u8, fallback);
        }
        NoteName { letter, accidental: acc as i8 }
    }

    /// The name as text in the given style ("Bb" or "B♭").
    pub fn name(self, style: Style) -> String {
        let mut s = String::with_capacity(4);
        s.push(self.letter.as_char());
        let (sharp, flat) = match style {
            Style::Ascii => ("#", "b"),
            Style::Unicode => ("♯", "♭"),
        };
        for _ in 0..self.accidental.unsigned_abs() {
            s.push_str(if self.accidental > 0 { sharp } else { flat });
        }
        s
    }
}

impl fmt::Display for NoteName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name(Style::Ascii))
    }
}

/// Rotate a 12-bit pitch-class set so that `root` becomes bit 0.
pub(crate) fn rotate_down(mask: u16, root: u8) -> u16 {
    let m = (mask & 0xFFF) as u32;
    let r = (root % 12) as u32;
    (((m >> r) | (m << (12 - r))) & 0xFFF) as u16
}

/// Inverse of [`rotate_down`]: move a root-relative set up to `root`.
pub(crate) fn rotate_up(mask: u16, root: u8) -> u16 {
    rotate_down(mask, (12 - root % 12) % 12)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spelling_tables() {
        let names = |acc| (0..12).map(|pc| NoteName::spell(pc, acc).to_string()).collect::<Vec<_>>().join(" ");
        assert_eq!(names(Accidentals::Sharps), "C C# D D# E F F# G G# A A# B");
        assert_eq!(names(Accidentals::Flats), "C Db D Eb E F Gb G Ab A Bb B");
        assert_eq!(names(Accidentals::Auto), "C C# D Eb E F F# G Ab A Bb B");
        assert_eq!(Accidentals::from_key(-1), Accidentals::Flats);
        assert_eq!(Accidentals::from_key(3), Accidentals::Sharps);
        assert_eq!(Accidentals::from_key(0), Accidentals::Auto);
    }

    #[test]
    fn parse_notes() {
        assert_eq!(NoteName::parse("F#"), Some(NoteName::new(Letter::F, 1)));
        assert_eq!(NoteName::parse(" bb "), Some(NoteName::new(Letter::B, -1)));
        assert_eq!(NoteName::parse("E♭"), Some(NoteName::new(Letter::E, -1)));
        assert_eq!(NoteName::parse("Cbb").map(|n| n.pitch_class()), Some(10));
        assert_eq!(NoteName::parse("H"), None);
        assert_eq!(NoteName::parse(""), None);
        assert_eq!(NoteName::parse("C#b"), None, "mixed accidentals are not a note");
        assert_eq!(NoteName::parse_prefix("Bbm7").map(|(n, r)| (n.to_string(), r)), Some(("Bb".into(), "m7")));
    }

    #[test]
    fn intervals_spell_by_degree() {
        let c = NoteName::natural(Letter::C);
        assert_eq!(c.interval_above(Interval::MINOR3).to_string(), "Eb");
        assert_eq!(c.interval_above(Interval::SHARP9).to_string(), "D#");
        assert_eq!(c.interval_above(Interval::DIM7).to_string(), "Bbb");
        let fs = NoteName::new(Letter::F, 1);
        assert_eq!(fs.interval_above(Interval::MAJOR3).to_string(), "A#");
        assert_eq!(fs.interval_above(Interval::SHARP5).to_string(), "C##");
        assert_eq!(NoteName::new(Letter::G, -1).interval_above(Interval::FLAT9).to_string(), "Abb");
        assert_eq!(NoteName::new(Letter::B, -1).name(Style::Unicode), "B♭");
    }

    #[test]
    fn rotation() {
        let c_major = 0b1001_0001u16; // C E G
        assert_eq!(rotate_up(c_major, 2), (1 << 2) | (1 << 6) | (1 << 9)); // D F# A
        assert_eq!(rotate_down(rotate_up(c_major, 7), 7), c_major);
    }
}
