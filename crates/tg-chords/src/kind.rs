//! Chord types: their intervals, names and how plausible they are.
//!
//! One table drives everything (naming, parsing, recognition, voicing
//! generation and the UI picker), so adding a chord type is one entry and
//! every part of the engine agrees on what it means.

/// An interval above the root, with its degree so it can be spelled:
/// a sharp 9 (3 semitones, degree 9) is written D# above C, while a minor
/// third (3 semitones, degree 3) is Eb.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Interval {
    pub semitones: u8,
    pub degree: u8,
}

impl Interval {
    pub const ROOT: Interval = Interval::new(0, 1);
    pub const FLAT9: Interval = Interval::new(1, 9);
    pub const SECOND: Interval = Interval::new(2, 2);
    pub const NINE: Interval = Interval::new(2, 9);
    pub const SHARP9: Interval = Interval::new(3, 9);
    pub const MINOR3: Interval = Interval::new(3, 3);
    pub const MAJOR3: Interval = Interval::new(4, 3);
    pub const FOURTH: Interval = Interval::new(5, 4);
    pub const ELEVEN: Interval = Interval::new(5, 11);
    pub const FLAT5: Interval = Interval::new(6, 5);
    pub const SHARP11: Interval = Interval::new(6, 11);
    pub const FIFTH: Interval = Interval::new(7, 5);
    pub const SHARP5: Interval = Interval::new(8, 5);
    pub const SIXTH: Interval = Interval::new(9, 6);
    pub const THIRTEEN: Interval = Interval::new(9, 13);
    pub const DIM7: Interval = Interval::new(9, 7);
    pub const MINOR7: Interval = Interval::new(10, 7);
    pub const MAJOR7: Interval = Interval::new(11, 7);

    pub const fn new(semitones: u8, degree: u8) -> Self {
        Interval { semitones, degree }
    }

    /// Bit of this interval in a root-relative pitch-class set.
    pub const fn bit(self) -> u16 {
        1 << (self.semitones % 12)
    }

    /// Conventional short name: "1", "b3", "5", "bb7", "#11".
    pub fn name(self) -> String {
        const MAJOR_SCALE: [i16; 7] = [0, 2, 4, 5, 7, 9, 11];
        let natural = MAJOR_SCALE[((self.degree.max(1) - 1) % 7) as usize];
        let mut diff = (self.semitones as i16 - natural).rem_euclid(12);
        if diff > 6 {
            diff -= 12;
        }
        let acc = match diff {
            d if d < 0 => "b".repeat(d.unsigned_abs() as usize),
            d => "#".repeat(d as usize),
        };
        format!("{acc}{}", self.degree)
    }
}

/// A chord tone: an interval plus whether a voicing may leave it out
/// (the 5th of a seventh chord, the 9th of a 13th chord).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChordTone {
    pub interval: Interval,
    pub optional: bool,
}

/// Groups for the chord-type picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    Triad,
    Suspended,
    Sixth,
    Seventh,
    Added,
    Extended,
    Altered,
}

impl Category {
    pub const ALL: [Category; 7] =
        [Category::Triad, Category::Suspended, Category::Sixth, Category::Seventh, Category::Added, Category::Extended, Category::Altered];

    pub const fn label(self) -> &'static str {
        match self {
            Category::Triad => "Triads",
            Category::Suspended => "Suspended",
            Category::Sixth => "Sixths",
            Category::Seventh => "Sevenths",
            Category::Added => "Added tones",
            Category::Extended => "Extended",
            Category::Altered => "Altered",
        }
    }
}

/// A chord type, independent of root. Declaration order is the picker
/// order (grouped by [`Category`]) and the final tie-break in recognition.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChordKind {
    Major,
    Minor,
    Power,
    Dim,
    Aug,
    Sus2,
    Sus4,
    SevenSus4,
    SevenSus2,
    NineSus4,
    ThirteenSus4,
    Six,
    Minor6,
    SixNine,
    Seven,
    Major7,
    Minor7,
    MinorMajor7,
    Dim7,
    HalfDim,
    SevenSharp5,
    Minor7Sharp5,
    Add9,
    MinorAdd9,
    Add11,
    Nine,
    Major9,
    Minor9,
    Eleven,
    Minor11,
    Thirteen,
    Major13,
    Minor13,
    SevenFlat9,
    SevenSharp9,
    SevenSharp11,
    SevenFlat5,
}

pub(crate) struct KindInfo {
    pub kind: ChordKind,
    pub suffix: &'static str,
    pub unicode: &'static str,
    pub display: &'static str,
    pub category: Category,
    /// How unusual the name is; recognition prefers lower values. The
    /// numbers are tuned so that simple names win (C6 over Am7/C) but a
    /// root-position name still beats a slash chord of a simpler type when
    /// the bass is the root (Bm7b5 over Dm6/B).
    pub complexity: u8,
    pub tones: &'static [ChordTone],
    pub required: u16,
    pub full: u16,
}

const fn req(interval: Interval) -> ChordTone {
    ChordTone { interval, optional: false }
}
const fn opt(interval: Interval) -> ChordTone {
    ChordTone { interval, optional: true }
}

const fn masks(tones: &[ChordTone]) -> (u16, u16) {
    let (mut required, mut full) = (0u16, 0u16);
    let mut i = 0;
    while i < tones.len() {
        let bit = tones[i].interval.bit();
        full |= bit;
        if !tones[i].optional {
            required |= bit;
        }
        i += 1;
    }
    (required, full)
}

const fn info(
    kind: ChordKind,
    suffix: &'static str,
    unicode: &'static str,
    display: &'static str,
    category: Category,
    complexity: u8,
    tones: &'static [ChordTone],
) -> KindInfo {
    let (required, full) = masks(tones);
    KindInfo { kind, suffix, unicode, display, category, complexity, tones, required, full }
}

use Category as Cat;
use ChordKind as K;
use Interval as I;

const R: ChordTone = req(I::ROOT);
const M3: ChordTone = req(I::MAJOR3);
const MI3: ChordTone = req(I::MINOR3);
const P5: ChordTone = req(I::FIFTH);
const P5_OPT: ChordTone = opt(I::FIFTH);
const B7: ChordTone = req(I::MINOR7);
const MA7: ChordTone = req(I::MAJOR7);

#[rustfmt::skip]
static TABLE: [KindInfo; 37] = [
    info(K::Major, "", "", "Major", Cat::Triad, 0, &[R, M3, P5]),
    info(K::Minor, "m", "m", "Minor", Cat::Triad, 1, &[R, MI3, P5]),
    info(K::Power, "5", "5", "Power chord (5)", Cat::Triad, 2, &[R, P5]),
    info(K::Dim, "dim", "°", "Diminished", Cat::Triad, 6, &[R, MI3, req(I::FLAT5)]),
    info(K::Aug, "aug", "+", "Augmented", Cat::Triad, 6, &[R, M3, req(I::SHARP5)]),
    info(K::Sus2, "sus2", "sus2", "Suspended 2nd", Cat::Suspended, 5, &[R, req(I::SECOND), P5]),
    info(K::Sus4, "sus4", "sus4", "Suspended 4th", Cat::Suspended, 4, &[R, req(I::FOURTH), P5]),
    info(K::SevenSus4, "7sus4", "7sus4", "Dominant 7th sus4", Cat::Suspended, 6, &[R, req(I::FOURTH), P5_OPT, B7]),
    info(K::SevenSus2, "7sus2", "7sus2", "Dominant 7th sus2", Cat::Suspended, 9, &[R, req(I::SECOND), P5_OPT, B7]),
    info(K::NineSus4, "9sus4", "9sus4", "Dominant 9th sus4", Cat::Suspended, 8, &[R, req(I::FOURTH), P5_OPT, B7, req(I::NINE)]),
    info(K::ThirteenSus4, "13sus4", "13sus4", "Dominant 13th sus4", Cat::Suspended, 11, &[R, req(I::FOURTH), P5_OPT, B7, opt(I::NINE), req(I::THIRTEEN)]),
    info(K::Six, "6", "6", "Major 6th", Cat::Sixth, 5, &[R, M3, P5, req(I::SIXTH)]),
    info(K::Minor6, "m6", "m6", "Minor 6th", Cat::Sixth, 6, &[R, MI3, P5, req(I::SIXTH)]),
    info(K::SixNine, "6/9", "6/9", "Six-nine", Cat::Sixth, 8, &[R, M3, P5_OPT, req(I::SIXTH), req(I::NINE)]),
    info(K::Seven, "7", "7", "Dominant 7th", Cat::Seventh, 3, &[R, M3, P5_OPT, B7]),
    info(K::Major7, "maj7", "Δ7", "Major 7th", Cat::Seventh, 4, &[R, M3, P5_OPT, MA7]),
    info(K::Minor7, "m7", "m7", "Minor 7th", Cat::Seventh, 3, &[R, MI3, P5_OPT, B7]),
    info(K::MinorMajor7, "m(maj7)", "mΔ7", "Minor-major 7th", Cat::Seventh, 8, &[R, MI3, P5_OPT, MA7]),
    info(K::Dim7, "dim7", "°7", "Diminished 7th", Cat::Seventh, 6, &[R, MI3, req(I::FLAT5), req(I::DIM7)]),
    info(K::HalfDim, "m7b5", "ø7", "Half-diminished (m7b5)", Cat::Seventh, 6, &[R, MI3, req(I::FLAT5), B7]),
    info(K::SevenSharp5, "7#5", "7♯5", "Augmented 7th (7#5)", Cat::Seventh, 8, &[R, M3, req(I::SHARP5), B7]),
    info(K::Minor7Sharp5, "m7#5", "m7♯5", "Minor 7th sharp 5", Cat::Seventh, 10, &[R, MI3, req(I::SHARP5), B7]),
    info(K::Add9, "add9", "add9", "Added 9th", Cat::Added, 5, &[R, M3, P5_OPT, req(I::NINE)]),
    info(K::MinorAdd9, "madd9", "madd9", "Minor added 9th", Cat::Added, 6, &[R, MI3, P5_OPT, req(I::NINE)]),
    info(K::Add11, "add11", "add11", "Added 11th", Cat::Added, 8, &[R, M3, P5_OPT, req(I::ELEVEN)]),
    info(K::Nine, "9", "9", "Dominant 9th", Cat::Extended, 6, &[R, M3, P5_OPT, B7, req(I::NINE)]),
    info(K::Major9, "maj9", "Δ9", "Major 9th", Cat::Extended, 7, &[R, M3, P5_OPT, MA7, req(I::NINE)]),
    info(K::Minor9, "m9", "m9", "Minor 9th", Cat::Extended, 7, &[R, MI3, P5_OPT, B7, req(I::NINE)]),
    // With the 3rd left out an 11 chord is a 9sus4, which has its own entry,
    // so the 11 here keeps its 3rd.
    info(K::Eleven, "11", "11", "Dominant 11th", Cat::Extended, 9, &[R, M3, P5_OPT, B7, opt(I::NINE), req(I::ELEVEN)]),
    info(K::Minor11, "m11", "m11", "Minor 11th", Cat::Extended, 9, &[R, MI3, P5_OPT, B7, opt(I::NINE), req(I::ELEVEN)]),
    info(K::Thirteen, "13", "13", "Dominant 13th", Cat::Extended, 9, &[R, M3, P5_OPT, B7, opt(I::NINE), req(I::THIRTEEN)]),
    info(K::Major13, "maj13", "Δ13", "Major 13th", Cat::Extended, 10, &[R, M3, P5_OPT, MA7, opt(I::NINE), req(I::THIRTEEN)]),
    info(K::Minor13, "m13", "m13", "Minor 13th", Cat::Extended, 10, &[R, MI3, P5_OPT, B7, opt(I::NINE), req(I::THIRTEEN)]),
    info(K::SevenFlat9, "7b9", "7♭9", "7th flat 9", Cat::Altered, 8, &[R, M3, P5_OPT, B7, req(I::FLAT9)]),
    info(K::SevenSharp9, "7#9", "7♯9", "7th sharp 9", Cat::Altered, 8, &[R, M3, P5_OPT, B7, req(I::SHARP9)]),
    // The 5th is required: without it a 7#11 is the same notes as a 7b5.
    info(K::SevenSharp11, "7#11", "7♯11", "7th sharp 11", Cat::Altered, 9, &[R, M3, P5, B7, req(I::SHARP11)]),
    info(K::SevenFlat5, "7b5", "7♭5", "7th flat 5", Cat::Altered, 8, &[R, M3, req(I::FLAT5), B7]),
];

impl ChordKind {
    /// Every chord type in picker order (grouped by category).
    pub const ALL: &'static [ChordKind] = &[
        K::Major,
        K::Minor,
        K::Power,
        K::Dim,
        K::Aug,
        K::Sus2,
        K::Sus4,
        K::SevenSus4,
        K::SevenSus2,
        K::NineSus4,
        K::ThirteenSus4,
        K::Six,
        K::Minor6,
        K::SixNine,
        K::Seven,
        K::Major7,
        K::Minor7,
        K::MinorMajor7,
        K::Dim7,
        K::HalfDim,
        K::SevenSharp5,
        K::Minor7Sharp5,
        K::Add9,
        K::MinorAdd9,
        K::Add11,
        K::Nine,
        K::Major9,
        K::Minor9,
        K::Eleven,
        K::Minor11,
        K::Thirteen,
        K::Major13,
        K::Minor13,
        K::SevenFlat9,
        K::SevenSharp9,
        K::SevenSharp11,
        K::SevenFlat5,
    ];

    pub(crate) fn info(self) -> &'static KindInfo {
        let info = &TABLE[self as usize];
        debug_assert_eq!(info.kind, self, "TABLE must follow the enum order");
        info
    }

    /// Canonical ASCII suffix written after the root: "", "m", "maj7", "m7b5", "6/9".
    pub fn suffix(self) -> &'static str {
        self.info().suffix
    }

    /// Suffix in the given style (Unicode uses Δ ° ø ♭ ♯).
    pub fn suffix_styled(self, style: crate::Style) -> &'static str {
        match style {
            crate::Style::Ascii => self.info().suffix,
            crate::Style::Unicode => self.info().unicode,
        }
    }

    /// Human-readable name for the picker, e.g. "Minor 7th".
    pub fn display_name(self) -> &'static str {
        self.info().display
    }

    pub fn category(self) -> Category {
        self.info().category
    }

    /// The chord's tones from the root up, each marked required or optional.
    pub fn tones(self) -> &'static [ChordTone] {
        self.info().tones
    }

    /// Root-relative pitch-class set of the required tones (bit 0 = root).
    pub fn required_mask(self) -> u16 {
        self.info().required
    }

    /// Root-relative pitch-class set of all tones, optional ones included.
    pub fn full_mask(self) -> u16 {
        self.info().full
    }

    /// The tone `semitones` above the root, if the chord has one.
    pub fn tone_at(self, semitones: u8) -> Option<Interval> {
        self.tones().iter().map(|t| t.interval).find(|i| i.semitones == semitones % 12)
    }

    pub(crate) fn complexity(self) -> u8 {
        self.info().complexity
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_matches_enum_order() {
        assert_eq!(ChordKind::ALL.len(), TABLE.len());
        for (i, k) in ChordKind::ALL.iter().enumerate() {
            assert_eq!(*k as usize, i);
            assert_eq!(TABLE[i].kind, *k);
            assert!(k.tones()[0].interval == Interval::ROOT && !k.tones()[0].optional);
        }
    }

    #[test]
    fn categories_are_contiguous() {
        let cats: Vec<Category> = ChordKind::ALL.iter().map(|k| k.category()).collect();
        let mut sorted = cats.clone();
        sorted.sort();
        assert_eq!(cats, sorted, "ALL must be grouped by category in Category order");
    }

    #[test]
    fn no_two_kinds_share_notes() {
        // Two kinds with the same required and full sets could never be
        // told apart by recognition.
        for (i, a) in ChordKind::ALL.iter().enumerate() {
            for b in &ChordKind::ALL[i + 1..] {
                assert!((a.required_mask(), a.full_mask()) != (b.required_mask(), b.full_mask()), "{a:?} and {b:?} have identical tones");
            }
        }
    }

    #[test]
    fn interval_names() {
        let names: Vec<String> =
            [I::ROOT, I::MINOR3, I::FIFTH, I::DIM7, I::SHARP11, I::FLAT9, I::THIRTEEN].iter().map(|i| i.name()).collect();
        assert_eq!(names, ["1", "b3", "5", "bb7", "#11", "b9", "13"]);
    }
}
