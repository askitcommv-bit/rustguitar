//! A chord as root + type + optional bass, its text form and the parser.

use crate::kind::ChordKind;
use crate::pitch::{Accidentals, NoteName, Style, rotate_up};
use std::fmt;
use std::str::FromStr;

/// A chord symbol in structured form: `D/F#` is root D, [`ChordKind::Major`],
/// bass F#. The spelled names are kept so that a chord typed as "A#m" is
/// not silently rewritten to "Bbm".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChordSpec {
    pub root: NoteName,
    pub kind: ChordKind,
    /// A bass note other than the root (slash chord); `None` = root in the bass.
    pub bass: Option<NoteName>,
}

impl ChordSpec {
    pub const fn new(root: NoteName, kind: ChordKind) -> Self {
        ChordSpec { root, kind, bass: None }
    }

    /// Set a slash bass. A bass equal to the root is dropped, so "C/C" is "C".
    pub fn with_bass(mut self, bass: NoteName) -> Self {
        self.bass = (bass.pitch_class() != self.root.pitch_class()).then_some(bass);
        self
    }

    /// Parse a chord symbol such as "C#m7b5", "Bbmaj7", "D/F#", "C-7",
    /// "CΔ7", "B°", "Bø", "C+", "Cmin", "C6/9", "E7(#9)".
    pub fn parse(s: &str) -> Result<Self, ParseError> {
        parse(s)
    }

    /// The symbol as text, e.g. "C#m7b5", "D/F#" or, in Unicode, "C♯ø7".
    pub fn name(&self, style: Style) -> String {
        let mut s = self.root.name(style);
        s.push_str(self.kind.suffix_styled(style));
        if let Some(b) = self.bass {
            s.push('/');
            s.push_str(&b.name(style));
        }
        s
    }

    /// The chord tones spelled correctly from the root (C7 gives C E G Bb,
    /// F#dim7 gives F# A C Eb), optional tones included. A slash bass that
    /// is not a chord tone is not listed.
    pub fn tones(&self) -> Vec<NoteName> {
        self.kind.tones().iter().map(|t| self.root.interval_above(t.interval)).collect()
    }

    /// Pitch class of the lowest note: the bass if set, else the root.
    pub fn bass_pitch_class(&self) -> u8 {
        self.bass.unwrap_or(self.root).pitch_class()
    }

    /// Absolute 12-bit pitch-class set (bit 0 = C) of every chord tone
    /// including optional ones, plus the slash bass.
    pub fn pitch_classes(&self) -> u16 {
        let mut m = rotate_up(self.kind.full_mask(), self.root.pitch_class());
        if let Some(b) = self.bass {
            m |= 1 << b.pitch_class();
        }
        m
    }

    /// Same chord regardless of spelling (A#m7 and Bbm7 are the same chord).
    pub fn same_chord(&self, other: &ChordSpec) -> bool {
        self.kind == other.kind
            && self.root.pitch_class() == other.root.pitch_class()
            && self.bass_pitch_class() == other.bass_pitch_class()
    }

    /// Re-spell the root for a key or accidental preference; the bass is
    /// spelled as a chord tone where possible (D/F# stays D/F# in F major).
    pub fn respelled(&self, accidentals: Accidentals) -> Self {
        let root = NoteName::spell(self.root.pitch_class(), accidentals);
        let bass = self.bass.map(|b| spell_bass(root, self.kind, b.pitch_class(), accidentals));
        ChordSpec { root, kind: self.kind, bass }
    }
}

/// Spell a bass note relative to a chord: from the chord's own interval
/// when it is a chord tone (so the 3rd of D is F#, the 3rd of Ab is C),
/// otherwise from the accidental preference. Unusual results such as E#
/// fall back to the plain spelling.
pub(crate) fn spell_bass(root: NoteName, kind: ChordKind, bass_pc: u8, accidentals: Accidentals) -> NoteName {
    let rel = (bass_pc + 12 - root.pitch_class()) % 12;
    if let Some(interval) = kind.tone_at(rel) {
        let n = root.interval_above(interval);
        if !n.is_unusual() {
            return n;
        }
    }
    NoteName::spell(bass_pc, accidentals)
}

impl fmt::Display for ChordSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name(Style::Ascii))
    }
}

impl FromStr for ChordSpec {
    type Err = ParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse(s)
    }
}

/// Why a chord symbol could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    Empty,
    /// The text does not start with a note letter A-G.
    InvalidRoot,
    /// The part after the root is not a chord type the engine knows.
    UnknownQuality(String),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Empty => f.write_str("empty chord name"),
            ParseError::InvalidRoot => f.write_str("a chord name must start with a note A-G"),
            ParseError::UnknownQuality(q) => write!(f, "unknown chord type \"{q}\""),
        }
    }
}

impl std::error::Error for ParseError {}

/// Spellings accepted after normalisation (see [`normalize_suffix`]). The
/// canonical suffix of every kind is accepted too.
#[rustfmt::skip]
const ALIASES: &[(&str, ChordKind)] = &[
    ("maj", ChordKind::Major),
    ("dim", ChordKind::Dim), ("o", ChordKind::Dim), ("mb5", ChordKind::Dim),
    ("+", ChordKind::Aug), ("#5", ChordKind::Aug), ("+5", ChordKind::Aug),
    ("2", ChordKind::Sus2),
    ("sus", ChordKind::Sus4), ("4", ChordKind::Sus4),
    ("7sus", ChordKind::SevenSus4),
    ("9sus", ChordKind::NineSus4),
    ("13sus", ChordKind::ThirteenSus4),
    ("maj6", ChordKind::Six), ("add6", ChordKind::Six),
    ("madd6", ChordKind::Minor6),
    ("69", ChordKind::SixNine), ("6add9", ChordKind::SixNine),
    ("dom7", ChordKind::Seven), ("dom", ChordKind::Seven),
    ("mmaj7", ChordKind::MinorMajor7), ("m/maj7", ChordKind::MinorMajor7), ("mmaj", ChordKind::MinorMajor7),
    ("o7", ChordKind::Dim7),
    ("halfdim", ChordKind::HalfDim), ("halfdim7", ChordKind::HalfDim),
    ("aug7", ChordKind::SevenSharp5), ("+7", ChordKind::SevenSharp5), ("7+", ChordKind::SevenSharp5), ("7aug", ChordKind::SevenSharp5),
    ("m7+", ChordKind::Minor7Sharp5), ("m+7", ChordKind::Minor7Sharp5),
    ("add2", ChordKind::Add9),
    ("madd2", ChordKind::MinorAdd9),
    ("add4", ChordKind::Add11),
    ("dom9", ChordKind::Nine), ("79", ChordKind::Nine),
    ("m79", ChordKind::Minor9),
    ("dom11", ChordKind::Eleven),
    ("dom13", ChordKind::Thirteen),
];

fn kind_for(suffix: &str) -> Option<ChordKind> {
    ChordKind::ALL
        .iter()
        .copied()
        .find(|k| k.suffix() == suffix || normalize_suffix(k.suffix()) == suffix)
        .or_else(|| ALIASES.iter().find(|(a, _)| *a == suffix).map(|&(_, k)| k))
}

/// Replace symbols with letters so the alias table stays small: ♯ ♭ Δ ° ø,
/// typographic minus signs; spaces are dropped.
fn normalize_symbols(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let chars: Vec<char> = s.chars().filter(|c| !c.is_whitespace()).collect();
    let mut i = 0;
    while i < chars.len() {
        let next_is_digit = chars.get(i + 1).is_some_and(|c| c.is_ascii_digit());
        match chars[i] {
            '♯' => out.push('#'),
            '♭' => out.push('b'),
            '−' | '–' => out.push('-'),
            '°' | 'º' => out.push_str("dim"),
            'ø' | 'Ø' => {
                out.push_str("m7b5");
                // "ø7" means the same as "ø".
                if chars.get(i + 1) == Some(&'7') {
                    i += 1;
                }
            }
            // "CΔ" alone means maj7; "CΔ9" means maj9.
            'Δ' | '∆' => out.push_str(if next_is_digit { "maj" } else { "maj7" }),
            c => out.push(c),
        }
        i += 1;
    }
    out
}

/// Bring the many ways of writing a chord type to one spelling:
/// min/mi/- → m, M/ma/Maj/major/j → maj, "-5"/"+5" in alterations → b5/#5,
/// parentheses and "(no5)" dropped. Case matters only for M (major) vs
/// m (minor). Runs after the root is read, so "C(#5)" is not C#5.
fn normalize_suffix(s: &str) -> String {
    let mut s: String = s.chars().filter(|c| !matches!(c, '(' | ')' | ',')).collect();
    for tail in ["no5", "omit5"] {
        if let Some(stripped) = s.strip_suffix(tail) {
            s = stripped.to_string();
        }
    }
    // Minor prefix.
    for prefix in ["minor", "min", "mi", "-"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = format!("m{rest}");
            break;
        }
    }
    // Major words.
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len() + 4);
    let mut i = 0;
    while i < b.len() {
        let rest = &s[i..];
        let digit_at = |j: usize| b.get(j).is_some_and(|c| c.is_ascii_digit());
        if rest.starts_with("major") || rest.starts_with("Major") {
            out.push_str("maj");
            i += 5;
        } else if rest.starts_with("maj") || rest.starts_with("Maj") || rest.starts_with("MAJ") {
            out.push_str("maj");
            i += 3;
        } else if (rest.starts_with("ma") || rest.starts_with("MA")) && (digit_at(i + 2) || i + 2 == b.len()) {
            out.push_str("maj");
            i += 2;
        } else if b[i] == b'M' || (b[i] == b'j' && (digit_at(i + 1) || i + 1 == b.len())) {
            out.push_str("maj");
            i += 1;
        } else {
            out.push(b[i] as char);
            i += 1;
        }
    }
    // Alterations written with - and + after a number: 7-5 → 7b5, 7+9 → 7#9.
    let b: Vec<char> = out.chars().collect();
    let mut s = String::with_capacity(b.len());
    for (i, &c) in b.iter().enumerate() {
        let after_digit = i > 0 && b[i - 1].is_ascii_digit();
        let before_digit = b.get(i + 1).is_some_and(|c| c.is_ascii_digit());
        match c {
            '-' if after_digit && before_digit => s.push('b'),
            '+' if after_digit && before_digit => s.push('#'),
            c => s.push(c),
        }
    }
    s
}

fn parse(text: &str) -> Result<ChordSpec, ParseError> {
    let text = normalize_symbols(text);
    if text.is_empty() {
        return Err(ParseError::Empty);
    }
    let (root, rest) = NoteName::parse_prefix(&text).ok_or(ParseError::InvalidRoot)?;
    // A slash bass only counts if what follows the last '/' is a note, so
    // "C6/9" and "Cm/maj7" keep their slash.
    let (quality, bass) = match rest.rfind('/') {
        Some(at) => match NoteName::parse(&rest[at + 1..]) {
            Some(b) => (&rest[..at], Some(b)),
            None => (rest, None),
        },
        None => (rest, None),
    };
    let normalized = normalize_suffix(quality);
    let kind = kind_for(&normalized).ok_or_else(|| ParseError::UnknownQuality(quality.to_string()))?;
    let spec = ChordSpec::new(root, kind);
    Ok(match bass {
        Some(b) => spec.with_bass(b),
        None => spec,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pitch::Letter;

    fn p(s: &str) -> String {
        ChordSpec::parse(s).map(|c| c.to_string()).unwrap_or_else(|e| format!("ERR {e}"))
    }

    #[test]
    fn canonical_names_round_trip() {
        for &kind in ChordKind::ALL {
            for root in ["C", "F#", "Bb", "Eb", "G#"] {
                let spec = ChordSpec::new(NoteName::parse(root).unwrap(), kind);
                for style in [Style::Ascii, Style::Unicode] {
                    let text = spec.name(style);
                    assert_eq!(ChordSpec::parse(&text), Ok(spec), "{text}");
                    let slash = spec.with_bass(NoteName::natural(Letter::E));
                    if slash.bass.is_some() {
                        assert_eq!(ChordSpec::parse(&slash.name(style)), Ok(slash), "{}", slash.name(style));
                    }
                }
            }
        }
    }

    #[test]
    fn common_variants() {
        let cases = [
            ("C", "C"),
            ("Cmaj", "C"),
            ("CM", "C"),
            ("Cmin", "Cm"),
            ("C-", "Cm"),
            ("Cmi", "Cm"),
            ("am", "Am"),
            ("CM7", "Cmaj7"),
            ("CΔ", "Cmaj7"),
            ("CΔ7", "Cmaj7"),
            ("CΔ9", "Cmaj9"),
            ("Cma7", "Cmaj7"),
            ("Cj7", "Cmaj7"),
            ("Cmaj 7", "Cmaj7"),
            ("C-7", "Cm7"),
            ("Cmin7", "Cm7"),
            ("CmM7", "Cm(maj7)"),
            ("Cm(maj7)", "Cm(maj7)"),
            ("C-Δ7", "Cm(maj7)"),
            ("CmΔ", "Cm(maj7)"),
            ("Cm/maj7", "Cm(maj7)"),
            ("B°", "Bdim"),
            ("Bo7", "Bdim7"),
            ("B°7", "Bdim7"),
            ("Bø", "Bm7b5"),
            ("Bø7", "Bm7b5"),
            ("Bm7(b5)", "Bm7b5"),
            ("Bm7-5", "Bm7b5"),
            ("Bmin7b5", "Bm7b5"),
            ("C+", "Caug"),
            ("C#5", "C#5"),
            ("C(#5)", "Caug"),
            ("C+7", "C7#5"),
            ("C7+", "C7#5"),
            ("Caug7", "C7#5"),
            ("C7+5", "C7#5"),
            ("Cm7+", "Cm7#5"),
            ("Csus", "Csus4"),
            ("C2", "Csus2"),
            ("C7sus", "C7sus4"),
            ("C69", "C6/9"),
            ("C6/9", "C6/9"),
            ("C6/9/E", "C6/9/E"),
            ("C(add9)", "Cadd9"),
            ("Cadd2", "Cadd9"),
            ("Cm(add9)", "Cmadd9"),
            ("C7(b9)", "C7b9"),
            ("C7-9", "C7b9"),
            ("C7+9", "C7#9"),
            ("E7(#9)", "E7#9"),
            ("C7+11", "C7#11"),
            ("C7-5", "C7b5"),
            ("C(no5)", "C"),
            ("C♯m7♭5", "C#m7b5"),
            ("D/F#", "D/F#"),
            ("D / F#", "D/F#"),
            ("C/C", "C"),
            ("Bbmaj7", "Bbmaj7"),
            ("A#m", "A#m"),
            ("Gbm6", "Gbm6"),
            ("Cmajor", "C"),
            ("Cminor", "Cm"),
        ];
        for (input, expected) in cases {
            assert_eq!(p(input), expected, "input {input:?}");
        }
    }

    #[test]
    fn errors() {
        assert_eq!(ChordSpec::parse(""), Err(ParseError::Empty));
        assert_eq!(ChordSpec::parse("   "), Err(ParseError::Empty));
        assert_eq!(ChordSpec::parse("H7"), Err(ParseError::InvalidRoot));
        assert_eq!(ChordSpec::parse("7"), Err(ParseError::InvalidRoot));
        assert!(matches!(ChordSpec::parse("Cxyz"), Err(ParseError::UnknownQuality(_))));
        assert!(matches!(ChordSpec::parse("C/H"), Err(ParseError::UnknownQuality(_))));
        assert!(ChordSpec::parse("Cmaj7#11").is_err(), "not a kind the engine knows");
    }

    #[test]
    fn tones_are_spelled() {
        let t = |s: &str| ChordSpec::parse(s).unwrap().tones().iter().map(|n| n.to_string()).collect::<Vec<_>>().join(" ");
        assert_eq!(t("C7"), "C E G Bb");
        assert_eq!(t("F#dim7"), "F# A C Eb");
        assert_eq!(t("Bbmaj7"), "Bb D F A");
        assert_eq!(t("E7#9"), "E G# B D F##");
        assert_eq!(t("Ab6/9"), "Ab C Eb F Bb");
        assert_eq!(t("C#m7b5"), "C# E G B");
    }

    #[test]
    fn respelling() {
        let d_fs = ChordSpec::parse("D/F#").unwrap();
        assert_eq!(d_fs.respelled(Accidentals::Flats).to_string(), "D/F#", "bass spelled as the chord's 3rd");
        let gb = ChordSpec::parse("F#7/A#").unwrap();
        assert_eq!(gb.respelled(Accidentals::Flats).to_string(), "Gb7/Bb");
        let c_d = ChordSpec::parse("C/D").unwrap();
        assert!(c_d.same_chord(&ChordSpec::parse("C/D").unwrap()));
        assert!(ChordSpec::parse("A#m").unwrap().same_chord(&ChordSpec::parse("Bbm").unwrap()));
        assert_eq!(ChordSpec::parse("C/E").unwrap().pitch_classes(), 0b1001_0001);
    }
}
