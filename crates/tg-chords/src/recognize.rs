//! Naming the chord formed by a set of notes.
//!
//! Every pitch class that sounds is tried as the root against every chord
//! type. A reading is valid when the notes contain the type's required
//! tones and nothing outside its tones (a bass that is not a chord tone is
//! allowed as a slash bass). Valid readings are ranked by a plausibility
//! score so the name a guitarist would write comes first: simple types beat
//! exotic ones, and a reading with the bass as root beats a slash chord.
//! The whole search is bit operations on 12-bit sets, so it runs in
//! microseconds and is fully deterministic.

use crate::kind::{ChordKind, Interval};
use crate::pitch::{Accidentals, NoteName, rotate_down};
use crate::spec::{ChordSpec, spell_bass};

/// Score added when the bass is a chord tone other than the root (C/E).
const SLASH_PENALTY: u16 = 6;
/// Score added when the bass is not a chord tone at all (C/D).
const FOREIGN_BASS_PENALTY: u16 = 9;
/// Score added when a required perfect 5th is missing (a bare third, "C" from C+E).
const MISSING_FIFTH_PENALTY: u16 = 3;
/// Score added per optional tone that is absent (the 5th of a C7, the 9th of a C13).
const MISSING_OPTIONAL_PENALTY: u16 = 1;
/// On re-entrant tunings the lowest pitch is only a hint: readings with
/// another root pay this instead of a slash penalty and are not written as
/// slash chords (ukulele 0000 is C6, 2000 is Am).
const SOFT_BASS_PENALTY: u16 = 2;

/// What the lowest note means for naming.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bass {
    /// A real bass: another root makes a slash chord.
    Lowest(u8),
    /// Re-entrant tuning: the lowest pitch class is a tie-breaking hint only.
    Soft(u8),
}

/// Options for naming.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NamingOptions {
    /// Spelling of a black-key root; use [`Accidentals::from_key`] with the
    /// measure's key signature.
    pub accidentals: Accidentals,
    /// At most this many candidates are returned (best first).
    pub max_candidates: usize,
}

impl Default for NamingOptions {
    fn default() -> Self {
        NamingOptions { accidentals: Accidentals::Auto, max_candidates: 8 }
    }
}

impl NamingOptions {
    /// Default options spelled for a key signature (-7..=7).
    pub fn for_key(key: i8) -> Self {
        NamingOptions { accidentals: Accidentals::from_key(key), ..Default::default() }
    }
}

/// One possible name for the notes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub spec: ChordSpec,
    /// Chord tones the notes do not contain, e.g. the 5th of a C7 shape
    /// x3231x. Empty when the chord is complete.
    pub omitted: Vec<Interval>,
    /// Plausibility, lower is better. Only meaningful for comparing
    /// candidates of the same notes.
    pub score: u16,
}

impl Candidate {
    /// The chord symbol, e.g. "D/F#".
    pub fn name(&self, style: crate::Style) -> String {
        self.spec.name(style)
    }
}

/// A reading of a pitch-class set, before spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Match {
    pub root: u8,
    pub kind: ChordKind,
    pub bass: u8,
    /// Root-relative set of chord tones that are absent.
    pub omitted: u16,
    pub score: u16,
}

/// Only plain major and minor triads may lose their 5th: a third alone is
/// still clearly major or minor, while a 6 chord or sus chord without its
/// 5th is really something else (A C E over C is Am/C, not C6).
fn fifth_may_be_missing(kind: ChordKind) -> bool {
    matches!(kind, ChordKind::Major | ChordKind::Minor)
}

/// All readings of `mask` (absolute pitch classes, bit 0 = C), best first.
pub(crate) fn matches(mask: u16, bass: Bass) -> Vec<Match> {
    let mask = mask & 0xFFF;
    let (lowest, soft) = match bass {
        Bass::Lowest(b) => (b % 12, false),
        Bass::Soft(b) => (b % 12, true),
    };
    let mut out = Vec::new();
    if mask.count_ones() < 2 || mask & (1 << lowest) == 0 {
        return out;
    }
    for root in 0..12u8 {
        if mask & (1 << root) == 0 {
            continue;
        }
        let rel = rotate_down(mask, root);
        let bass_rel = (lowest + 12 - root) % 12;
        // A soft bass is never written: the reading is in root position.
        let bass = if soft { root } else { lowest };
        for &kind in ChordKind::ALL {
            let (req, full) = (kind.required_mask(), kind.full_mask());
            let mut tones = rel;
            let mut score = kind.complexity() as u16;
            if soft {
                if bass_rel != 0 {
                    score += SOFT_BASS_PENALTY;
                }
            } else if bass_rel != 0 {
                if full & (1 << bass_rel) == 0 {
                    tones &= !(1 << bass_rel);
                    score += FOREIGN_BASS_PENALTY;
                } else {
                    score += SLASH_PENALTY;
                }
            }
            if tones & !full != 0 || tones.count_ones() < 2 {
                continue;
            }
            let missing_required = req & !tones;
            if missing_required != 0 {
                if missing_required == Interval::FIFTH.bit() && fifth_may_be_missing(kind) {
                    score += MISSING_FIFTH_PENALTY;
                } else {
                    continue;
                }
            }
            let missing_optional = full & !req & !tones;
            score += missing_optional.count_ones() as u16 * MISSING_OPTIONAL_PENALTY;
            out.push(Match { root, kind, bass, omitted: missing_required | missing_optional, score });
        }
    }
    out.sort_by_key(|m| (m.score, m.root != m.bass, m.kind as usize, (m.root + 12 - m.bass) % 12));
    out
}

/// Pitch-class set and lowest pitch class of some MIDI pitches.
pub(crate) fn pitch_set(pitches: impl IntoIterator<Item = u16>) -> Option<(u16, u8)> {
    let mut mask = 0u16;
    let mut lowest: Option<u16> = None;
    for p in pitches {
        mask |= 1 << (p % 12);
        lowest = Some(lowest.map_or(p, |l| l.min(p)));
    }
    lowest.map(|l| (mask, (l % 12) as u8))
}

/// True when some string is tuned higher than the string above it, like
/// the ukulele's high G or the banjo's drone string. On such instruments
/// the lowest pitch is not a bass the player chose, so chords are named and
/// voiced without slash basses unless one is asked for.
pub fn is_reentrant(tuning: &[u8]) -> bool {
    tuning.windows(2).any(|w| w[0] < w[1])
}

/// Pitch-class set and bass of a fret pattern (a soft bass on re-entrant tunings).
pub(crate) fn fret_set(frets: &[Option<u8>], tuning: &[u8]) -> Option<(u16, Bass)> {
    let (mask, lowest) = pitch_set(fret_pitches(frets, tuning))?;
    Some((mask, if is_reentrant(tuning) { Bass::Soft(lowest) } else { Bass::Lowest(lowest) }))
}

/// Sounding pitches of a fret pattern; strings without a tuning entry are
/// ignored, and a tuning of all zeros (a drum track) yields nothing.
pub(crate) fn fret_pitches<'a>(frets: &'a [Option<u8>], tuning: &'a [u8]) -> impl Iterator<Item = u16> + 'a {
    let drums = tuning.iter().all(|&v| v == 0);
    frets.iter().zip(tuning).filter(move |_| !drums).filter_map(|(f, &open)| f.map(|f| open as u16 + f as u16))
}

fn to_candidate(m: &Match, accidentals: Accidentals) -> Candidate {
    let root = NoteName::spell(m.root, accidentals);
    let mut spec = ChordSpec::new(root, m.kind);
    if m.bass != m.root {
        spec.bass = Some(spell_bass(root, m.kind, m.bass, accidentals));
    }
    let omitted = m.kind.tones().iter().map(|t| t.interval).filter(|i| m.omitted & i.bit() != 0).collect();
    Candidate { spec, omitted, score: m.score }
}

fn candidates(set: Option<(u16, Bass)>, opts: &NamingOptions) -> Vec<Candidate> {
    let Some((mask, bass)) = set else { return Vec::new() };
    matches(mask, bass).iter().take(opts.max_candidates).map(|m| to_candidate(m, opts.accidentals)).collect()
}

/// Name the chord of a fret pattern (index 0 = string 1, the highest).
/// `tuning` holds the MIDI note of each open string in the same order.
/// Returns candidates best first; empty when the notes form no chord the
/// engine knows (a single note, a cluster such as C C# D). On re-entrant
/// tunings (ukulele) the lowest pitch only breaks ties and no slash basses
/// are named, see [`is_reentrant`].
pub fn name_frets(frets: &[Option<u8>], tuning: &[u8], opts: &NamingOptions) -> Vec<Candidate> {
    candidates(fret_set(frets, tuning), opts)
}

/// Name the chord formed by MIDI pitches in any order (duplicates and
/// octave doublings are fine). The lowest pitch decides the bass.
pub fn name_pitches(pitches: &[u8], opts: &NamingOptions) -> Vec<Candidate> {
    candidates(pitch_set(pitches.iter().map(|&p| p as u16)).map(|(m, b)| (m, Bass::Lowest(b))), opts)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tg_model::tuning::*;

    /// Parse a diagram written low string first, like chord books: "x32010".
    pub(crate) fn shape(s: &str) -> Vec<Option<u8>> {
        let mut v: Vec<Option<u8>> = if s.contains(' ') {
            s.split_whitespace().map(|t| t.parse().ok()).collect()
        } else {
            s.chars().map(|c| c.to_digit(10).map(|d| d as u8)).collect()
        };
        v.reverse();
        v
    }

    fn top(s: &str, tuning: &[u8]) -> String {
        name_frets(&shape(s), tuning, &NamingOptions::default()).first().map(|c| c.spec.to_string()).unwrap_or_default()
    }

    #[test]
    fn open_chords() {
        let t = &GUITAR_STANDARD;
        let cases = [
            ("x32010", "C"),
            ("320003", "G"),
            ("320033", "G"),
            ("xx0232", "D"),
            ("x02220", "A"),
            ("022100", "E"),
            ("x02210", "Am"),
            ("022000", "Em"),
            ("xx0231", "Dm"),
            ("020100", "E7"),
            ("x02020", "A7"),
            ("xx0212", "D7"),
            ("x32310", "C7"),
            ("320001", "G7"),
            ("x21202", "B7"),
            ("x02010", "Am7"),
            ("022030", "Em7"),
            ("xx0211", "Dm7"),
            ("xx3210", "Fmaj7"),
            ("x32000", "Cmaj7"),
            ("x02120", "Amaj7"),
            ("xx0202", "D6"),
            ("xx0222", "Dmaj7"),
            ("x32030", "Cadd9"),
            ("x32033", "Cadd9"),
            ("xx0233", "Dsus4"),
            ("xx0230", "Dsus2"),
            ("x02230", "Asus4"),
            ("x02200", "Asus2"),
            ("002200", "Esus4"),
            ("x02030", "A7sus4"),
            ("133211", "F"),
            ("xx3211", "F"),
            ("x24432", "Bm"),
            ("x2323x", "Bm7b5"),
            ("2x0232", "D/F#"),
            ("3x2010", "C/G"),
            ("332010", "C/G"),
            ("x20003", "G/B"),
            ("0x2010", "C/E"),
            ("x355xx", "C5"),
            ("022xxx", "E5"),
            ("x022xx", "A5"),
            ("x3424x", "Cdim7"),
            ("x3211x", "Caug"),
            ("x32233", "C6/9"),
            ("x32xxx", "C"),
            ("x76780", "E7#9"),
            ("x7678x", "E7#9"),
            ("x32210", "Am/C"),
            ("x3232x", "C7b9"),
            ("x3233x", "C9"),
            ("x3333x", "C9sus4"),
            ("1x2100", "E/F"),
            ("x33333", "C9sus4"),
            ("8 x 8 9 10 x", "C13"),
            ("x35443", "Cm(maj7)"),
            ("x31213", "Cm6"),
        ];
        let mut failures = Vec::new();
        for (s, expected) in cases {
            let got = top(s, t);
            if got != expected {
                failures.push(format!("{s}: expected {expected}, got {got}"));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn other_tunings() {
        assert_eq!(top("000xxx", &GUITAR_DROP_D), "D5", "drop D one-finger power chord");
        assert_eq!(top("555xxx", &GUITAR_DROP_D), "G5");
        assert_eq!(top("000232", &GUITAR_DROP_D), "D");
        assert_eq!(top("000000", &GUITAR_OPEN_G), "G/D", "all six open strings put D in the bass");
        assert_eq!(top("x00000", &GUITAR_OPEN_G), "G");
        assert_eq!(top("x55555", &GUITAR_OPEN_G), "C");
        assert_eq!(top("000000", &GUITAR_DADGAD), "Dsus4");
        assert_eq!(top("x32x", &BASS_4_STANDARD), "C", "bass: C + E");
        assert_eq!(top("35xx", &BASS_4_STANDARD), "G5");
        assert_eq!(top("0003", &UKULELE), "C", "re-entrant G string, C in the bass");
        assert_eq!(top("2000", &UKULELE), "Am", "re-entrant: no slash bass from the low C string");
        assert_eq!(top("0232", &UKULELE), "G");
        assert_eq!(top("0000", &UKULELE), "C6", "what ukulele players call the open strings");
        assert_eq!(top("0035", &UKULELE), "Csus2", "C D G with C lowest");
        assert!(is_reentrant(&UKULELE) && is_reentrant(&BANJO_5) && !is_reentrant(&GUITAR_DROP_D));
        assert_eq!(top("xx24432", &GUITAR_7_STRING[..]), "Bm");
    }

    #[test]
    fn spelling_follows_key() {
        let bb = shape("x13331");
        let sharp = name_frets(&bb, &GUITAR_STANDARD, &NamingOptions::for_key(2));
        let flat = name_frets(&bb, &GUITAR_STANDARD, &NamingOptions::for_key(-2));
        assert_eq!(sharp[0].spec.to_string(), "A#");
        assert_eq!(flat[0].spec.to_string(), "Bb");
        assert_eq!(name_frets(&bb, &GUITAR_STANDARD, &NamingOptions::default())[0].spec.to_string(), "Bb");
        // D/F# keeps its F# even in a flat key; Ab/C keeps its C.
        assert_eq!(name_frets(&shape("2x0232"), &GUITAR_STANDARD, &NamingOptions::for_key(-1))[0].spec.to_string(), "D/F#");
        let ab_c = name_pitches(&[48, 56, 63, 68], &NamingOptions::for_key(3));
        assert_eq!(ab_c[0].spec.to_string(), "G#/C");
    }

    #[test]
    fn omitted_tones_are_reported() {
        let c7 = name_frets(&shape("x3231x"), &GUITAR_STANDARD, &NamingOptions::default());
        assert_eq!(c7[0].spec.to_string(), "C7");
        assert_eq!(c7[0].omitted, [Interval::FIFTH]);
        let dyad = name_pitches(&[60, 64], &NamingOptions::default());
        assert_eq!(dyad[0].spec.to_string(), "C");
        assert_eq!(dyad[0].omitted, [Interval::FIFTH]);
        assert!(name_frets(&shape("022100"), &GUITAR_STANDARD, &NamingOptions::default())[0].omitted.is_empty());
    }

    #[test]
    fn alternatives_are_listed() {
        let names: Vec<String> =
            name_frets(&shape("x02010"), &GUITAR_STANDARD, &NamingOptions::default()).iter().map(|c| c.spec.to_string()).collect();
        assert_eq!(names[0], "Am7");
        assert!(names.contains(&"C6/A".to_string()), "{names:?}");
        let limited = name_frets(&shape("x02010"), &GUITAR_STANDARD, &NamingOptions { max_candidates: 1, ..Default::default() });
        assert_eq!(limited.len(), 1);
    }

    #[test]
    fn non_chords_are_empty() {
        let opts = NamingOptions::default();
        assert!(name_pitches(&[], &opts).is_empty());
        assert!(name_pitches(&[60], &opts).is_empty());
        assert!(name_pitches(&[60, 72, 84], &opts).is_empty(), "octaves only");
        assert!(name_pitches(&[60, 61, 62], &opts).is_empty(), "cluster");
        assert!(name_frets(&[None; 6], &GUITAR_STANDARD, &opts).is_empty());
        assert!(name_frets(&shape("x32010"), &tg_model::tuning::DRUMS, &opts).is_empty());
    }

    #[test]
    fn deterministic() {
        for _ in 0..3 {
            let a = name_frets(&shape("x02010"), &GUITAR_STANDARD, &NamingOptions::default());
            let b = name_frets(&shape("x02010"), &GUITAR_STANDARD, &NamingOptions::default());
            assert_eq!(a, b);
        }
    }
}
