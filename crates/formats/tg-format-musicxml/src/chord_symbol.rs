//! Chord names -> MusicXML `<harmony>` (root, kind, degrees, bass).
//!
//! Chord names in the model are free text typed by users or read from
//! Guitar Pro files ("Am7", "F#m7b5", "C/G", "D7(#9)", "Bbmaj7#11"). The
//! parser recognises the root, an optional slash bass, the chord quality
//! and trailing alterations/additions. The original suffix is always kept
//! as the `text` attribute of `<kind>`, so readers display the symbol
//! exactly as written even where the semantic kind is approximate; an
//! unrecognised suffix becomes `kind="other"`.

/// One chord degree change (`<degree>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Degree {
    pub value: u8,
    pub alter: i8,
    /// "add", "alter" or "subtract".
    pub kind: &'static str,
}

/// A parsed chord symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Symbol {
    /// (letter 0 = C, alteration).
    pub root: (u8, i8),
    /// MusicXML kind value.
    pub kind: &'static str,
    /// The suffix as written (display text), `None` when empty.
    pub text: Option<String>,
    pub bass: Option<(u8, i8)>,
    pub degrees: Vec<Degree>,
}

/// Parse a note name prefix ("C", "F#", "Bb", "E♭") and return the rest.
fn note_name(s: &str) -> Option<((u8, i8), &str)> {
    let mut chars = s.char_indices();
    let (_, c) = chars.next()?;
    let letter = match c {
        'C' => 0,
        'D' => 1,
        'E' => 2,
        'F' => 3,
        'G' => 4,
        'A' => 5,
        'B' => 6,
        _ => return None,
    };
    let mut alter = 0i8;
    let mut rest = &s[c.len_utf8()..];
    for _ in 0..2 {
        let Some(a) = rest.chars().next() else { break };
        let d = match a {
            '#' | '♯' => 1,
            'b' | '♭' => -1,
            _ => break,
        };
        alter += d;
        rest = &rest[a.len_utf8()..];
    }
    Some(((letter, alter), rest))
}

/// (suffix prefix, MusicXML kind, implied added degrees as (value, alter)).
type Quality = (&'static str, &'static str, &'static [(u8, i8)]);

/// Chord qualities, matched longest-first on the suffix with spaces,
/// parentheses, commas and slashes removed.
const QUALITIES: &[Quality] = &[
    ("", "major", &[]),
    ("maj", "major", &[]),
    ("M", "major", &[]),
    ("m", "minor", &[]),
    ("min", "minor", &[]),
    ("mi", "minor", &[]),
    ("-", "minor", &[]),
    ("7", "dominant", &[]),
    ("dom7", "dominant", &[]),
    ("maj7", "major-seventh", &[]),
    ("M7", "major-seventh", &[]),
    ("ma7", "major-seventh", &[]),
    ("Maj7", "major-seventh", &[]),
    ("j7", "major-seventh", &[]),
    ("Δ", "major-seventh", &[]),
    ("Δ7", "major-seventh", &[]),
    ("m7", "minor-seventh", &[]),
    ("min7", "minor-seventh", &[]),
    ("mi7", "minor-seventh", &[]),
    ("-7", "minor-seventh", &[]),
    ("dim", "diminished", &[]),
    ("°", "diminished", &[]),
    ("o", "diminished", &[]),
    ("dim7", "diminished-seventh", &[]),
    ("°7", "diminished-seventh", &[]),
    ("o7", "diminished-seventh", &[]),
    ("m7b5", "half-diminished", &[]),
    ("min7b5", "half-diminished", &[]),
    ("-7b5", "half-diminished", &[]),
    ("m7-5", "half-diminished", &[]),
    ("ø", "half-diminished", &[]),
    ("ø7", "half-diminished", &[]),
    ("aug", "augmented", &[]),
    ("+", "augmented", &[]),
    ("aug7", "augmented-seventh", &[]),
    ("+7", "augmented-seventh", &[]),
    ("7#5", "augmented-seventh", &[]),
    ("7+5", "augmented-seventh", &[]),
    ("6", "major-sixth", &[]),
    ("maj6", "major-sixth", &[]),
    ("M6", "major-sixth", &[]),
    ("69", "major-sixth", &[(9, 0)]),
    ("m6", "minor-sixth", &[]),
    ("min6", "minor-sixth", &[]),
    ("-6", "minor-sixth", &[]),
    ("m69", "minor-sixth", &[(9, 0)]),
    ("9", "dominant-ninth", &[]),
    ("maj9", "major-ninth", &[]),
    ("M9", "major-ninth", &[]),
    ("m9", "minor-ninth", &[]),
    ("min9", "minor-ninth", &[]),
    ("-9", "minor-ninth", &[]),
    ("11", "dominant-11th", &[]),
    ("maj11", "major-11th", &[]),
    ("m11", "minor-11th", &[]),
    ("min11", "minor-11th", &[]),
    ("13", "dominant-13th", &[]),
    ("maj13", "major-13th", &[]),
    ("m13", "minor-13th", &[]),
    ("min13", "minor-13th", &[]),
    ("mmaj7", "major-minor", &[]),
    ("mM7", "major-minor", &[]),
    ("minmaj7", "major-minor", &[]),
    ("-maj7", "major-minor", &[]),
    ("mΔ7", "major-minor", &[]),
    ("sus2", "suspended-second", &[]),
    ("sus4", "suspended-fourth", &[]),
    ("sus", "suspended-fourth", &[]),
    ("7sus4", "suspended-fourth", &[(7, 0)]),
    ("7sus", "suspended-fourth", &[(7, 0)]),
    ("7sus2", "suspended-second", &[(7, 0)]),
    ("9sus4", "suspended-fourth", &[(7, 0), (9, 0)]),
    ("9sus", "suspended-fourth", &[(7, 0), (9, 0)]),
    ("5", "power", &[]),
];

fn digits(s: &str) -> Option<(u8, &str)> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let n: u8 = s[..end].parse().ok()?;
    (1..=13).contains(&n).then_some((n, &s[end..]))
}

/// Parse trailing alterations ("b9", "#11", "add9", "no3", "b5").
/// Returns `None` if anything is left that is not understood.
fn alterations(mut s: &str) -> Option<Vec<Degree>> {
    let mut out = Vec::new();
    while !s.is_empty() {
        let (alter, kind_word, rest) = if let Some(r) = s.strip_prefix("add") {
            (0, Some("add"), r)
        } else if let Some(r) = s.strip_prefix("omit").or_else(|| s.strip_prefix("no")) {
            (0, Some("subtract"), r)
        } else if let Some(r) = s.strip_prefix(['b', '-']).or_else(|| s.strip_prefix('♭')) {
            (-1, None, r)
        } else if let Some(r) = s.strip_prefix(['#', '+']).or_else(|| s.strip_prefix('♯')) {
            (1, None, r)
        } else if s.starts_with(|c: char| c.is_ascii_digit()) {
            (0, Some("add"), s)
        } else {
            return None;
        };
        let (value, rest) = digits(rest)?;
        // Raising or lowering the fifth alters a chord tone; any other
        // altered degree is an added tension.
        let kind = kind_word.unwrap_or(if value == 5 { "alter" } else { "add" });
        out.push(Degree { value, alter, kind });
        s = rest;
    }
    Some(out)
}

/// Parse a chord name. `None` when it does not start with a note name.
pub(crate) fn parse(name: &str) -> Option<Symbol> {
    let name = name.trim();
    let (root, rest) = note_name(name)?;
    // A slash bass is a note name at the very end ("C/G"); "6/9" is not.
    let (suffix, bass) = match rest.rfind('/') {
        Some(i) => match note_name(rest[i + 1..].trim()) {
            Some((b, tail)) if tail.trim().is_empty() => (&rest[..i], Some(b)),
            _ => (rest, None),
        },
        None => (rest, None),
    };
    let suffix = suffix.trim();
    let norm: String = suffix.chars().filter(|c| !matches!(c, ' ' | '(' | ')' | ',' | '/')).collect();
    let (prefix, kind, implied) =
        QUALITIES.iter().filter(|(p, _, _)| norm.starts_with(p)).max_by_key(|(p, _, _)| p.len()).copied().unwrap_or(("", "major", &[]));
    let mut degrees: Vec<Degree> = implied.iter().map(|&(value, alter)| Degree { value, alter, kind: "add" }).collect();
    let kind = match alterations(&norm[prefix.len()..]) {
        Some(more) => {
            degrees.extend(more);
            kind
        }
        // Nothing recognisable at all: keep the text, mark the kind unknown.
        None if prefix.is_empty() => {
            degrees.clear();
            "other"
        }
        // A known quality with an odd tail: keep the quality; the text
        // attribute still shows the full suffix.
        None => kind,
    };
    Some(Symbol { root, kind, text: (!suffix.is_empty()).then(|| suffix.to_string()), bass, degrees })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(name: &str) -> &'static str {
        parse(name).unwrap().kind
    }

    #[test]
    fn qualities() {
        assert_eq!(kind("C"), "major");
        assert_eq!(kind("Am"), "minor");
        assert_eq!(kind("G7"), "dominant");
        assert_eq!(kind("Fmaj7"), "major-seventh");
        assert_eq!(kind("Em7"), "minor-seventh");
        assert_eq!(kind("Bm7b5"), "half-diminished");
        assert_eq!(kind("Bdim7"), "diminished-seventh");
        assert_eq!(kind("Dsus4"), "suspended-fourth");
        assert_eq!(kind("E5"), "power");
        assert_eq!(kind("Am(maj7)"), "major-minor");
        assert_eq!(kind("Cxyz"), "other");
    }

    #[test]
    fn root_bass_and_text() {
        let s = parse("F#m7/C#").unwrap();
        assert_eq!(s.root, (3, 1));
        assert_eq!(s.bass, Some((0, 1)));
        assert_eq!(s.kind, "minor-seventh");
        assert_eq!(s.text.as_deref(), Some("m7"));
        let s = parse("Bb").unwrap();
        assert_eq!((s.root, s.text), ((6, -1), None));
        assert!(parse("N.C.").is_none());
        assert!(parse("").is_none());
    }

    #[test]
    fn degrees() {
        let s = parse("D7(#9)").unwrap();
        assert_eq!(s.kind, "dominant");
        assert_eq!(s.degrees, vec![Degree { value: 9, alter: 1, kind: "add" }]);
        let s = parse("Cadd9").unwrap();
        assert_eq!((s.kind, s.degrees[0].value), ("major", 9));
        let s = parse("G7b5").unwrap();
        assert_eq!(s.degrees[0], Degree { value: 5, alter: -1, kind: "alter" });
        let s = parse("C6/9").unwrap();
        assert_eq!((s.kind, s.bass, s.degrees.len()), ("major-sixth", None, 1));
        let s = parse("A7sus4").unwrap();
        assert_eq!((s.kind, s.degrees[0].value), ("suspended-fourth", 7));
    }
}
