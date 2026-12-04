//! Generating playable voicings for a chord on any tuning.
//!
//! The search slides a fret window (the hand position) up the neck. For each
//! window every string may be muted, open (if the open note is a chord tone)
//! or fretted inside the window on a chord tone. Shapes are kept when:
//! - every required chord tone sounds, and the lowest pitch is the root or
//!   the requested bass;
//! - muted strings sit at the edges, with at most `max_inner_mutes` inside;
//! - [`crate::fingering()`] finds a fingering with the available fingers.
//!
//! Each shape is searched in exactly one window (the one starting at its
//! lowest fretted fret), so there are no duplicates to remove. Shapes are
//! scored by how a guitarist would rank them: full, ringing chords with
//! open strings and few fingers in low positions first. Nothing in the
//! search depends on standard tuning, so it works for drop D, open G,
//! DADGAD, basses, 7- and 8-string guitars and re-entrant ukuleles.

use crate::fingering::{Fingering, FingeringOptions, base_fret, fingering_with, to_chord};
use crate::pitch::rotate_up;
use crate::recognize::{Bass, fret_set, is_reentrant, matches};
use crate::spec::ChordSpec;
use tg_model::Chord;

/// Limits for [`voicings`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoicingOptions {
    /// Highest fret used (the dialog caps it with `Track::max_fret`).
    pub max_fret: u8,
    /// Frets the fretting hand covers, counting both ends: 4 means the
    /// highest fretted note is at most 3 frets above the lowest.
    pub max_span: u8,
    /// Fingers available besides the thumb (a barre counts as one).
    pub max_fingers: u8,
    /// Muted strings allowed between sounding strings (2x0232 has one).
    pub max_inner_mutes: u8,
    /// Let the thumb fret the lowest string (labelled "T", not counted).
    pub allow_thumb: bool,
    /// At most this many voicings are returned.
    pub limit: usize,
}

impl Default for VoicingOptions {
    fn default() -> Self {
        VoicingOptions { max_fret: 15, max_span: 4, max_fingers: 4, max_inner_mutes: 1, allow_thumb: false, limit: 40 }
    }
}

/// A playable shape for a chord.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voicing {
    /// Fret per string (index 0 = string 1), `None` = muted. Absolute frets,
    /// like `tg_model::Chord::strings`.
    pub frets: Vec<Option<u8>>,
    pub fingering: Fingering,
    /// Lower is better; only meaningful between voicings of one call.
    pub score: i32,
}

impl Voicing {
    /// Lowest fretted fret, 0 for a shape with only open strings.
    pub fn position(&self) -> u8 {
        self.frets.iter().flatten().copied().filter(|&f| f > 0).min().unwrap_or(0)
    }

    /// First fret of a 5-row diagram (see [`base_fret`]).
    pub fn base_fret(&self) -> u8 {
        base_fret(&self.frets, 5)
    }

    /// The voicing as a model chord with the given name.
    pub fn to_chord(&self, name: &str) -> Chord {
        to_chord(name, &self.frets)
    }

    /// Neck region used to spread the first results: which string carries
    /// the bass, and whether the shape uses open strings or which part of
    /// the neck it sits on. G on the 6th string at the nut, the E-shape
    /// barre at fret 3 and the A-shape barre at fret 10 all differ.
    fn region(&self) -> (usize, u8) {
        let bass_string = self.frets.iter().rposition(Option::is_some).unwrap_or(0);
        let pos = self.position();
        let open = self.frets.contains(&Some(0)) && pos <= 4;
        (bass_string, if open { 0 } else { 1 + pos.saturating_sub(1) / 3 })
    }
}

/// Frets beyond this are never searched, whatever `max_fret` says, so huge
/// values cannot make the search slow.
const FRET_LIMIT: u16 = 36;
/// Search nodes after which the search stops (only reachable with very
/// many strings); keeps the call bounded on any input.
const NODE_BUDGET: usize = 1_000_000;
/// How many results are spread across the neck before the rest follow by score.
const SPREAD: usize = 8;

/// Playable voicings for `spec` on `tuning` (MIDI note per open string,
/// string 1 first), best first. The first few cover different neck
/// regions (open position, E-shape barre, A-shape barre, higher up), then
/// the rest follow by score. Empty for an empty or all-zero (drum) tuning.
pub fn voicings(spec: &ChordSpec, tuning: &[u8], opts: &VoicingOptions) -> Vec<Voicing> {
    let all = generate(spec, tuning, opts, true);
    // Power chords are two or three strings by nature; for everything else
    // a region is represented by a shape with at most two strings muted.
    let full_from = if spec.kind == crate::ChordKind::Power { 2 } else { tuning.len().saturating_sub(2) };
    spread(all, opts.limit, full_from)
}

/// All voicings sorted by score. With `verify`, shapes whose notes would be
/// named differently are dropped (a safety net: recognition and generation
/// share the chord table, so this should never remove anything).
pub(crate) fn generate(spec: &ChordSpec, tuning: &[u8], opts: &VoicingOptions, verify: bool) -> Vec<Voicing> {
    if tuning.is_empty() || tuning.iter().all(|&v| v == 0) {
        return Vec::new();
    }
    let root = spec.root.pitch_class();
    let bass = spec.bass_pitch_class();
    let kind = spec.kind;
    let full = rotate_up(kind.full_mask(), root);
    let required = rotate_up(kind.required_mask(), root);
    let foreign_bass = full & (1 << bass) == 0;
    let must_have = required | (1 << bass);
    let mut search = Search {
        tuning,
        opts,
        allowed: full | (1 << bass),
        must_have,
        optional: full & !required,
        bass,
        // On a re-entrant tuning only an explicit slash bass constrains the lowest note.
        check_bass: spec.bass.is_some() || !is_reentrant(tuning),
        foreign_bass,
        min_sounding: (must_have.count_ones() as usize).max(2),
        fingering: FingeringOptions { max_fingers: opts.max_fingers, allow_thumb: opts.allow_thumb },
        finger_limit: opts.max_fingers.min(4) + u8::from(opts.allow_thumb),
        power: kind == crate::ChordKind::Power,
        window: (1, 1),
        frets: vec![None; tuning.len()],
        out: Vec::new(),
        nodes: 0,
    };
    let max_fret = (opts.max_fret as u16).min(FRET_LIMIT);
    let span = (opts.max_span as u16).clamp(1, 12);
    for p in 1..=max_fret.max(1) {
        search.window = (p, (p + span - 1).min(max_fret));
        search.dfs(tuning.len(), State::default());
        if search.nodes > NODE_BUDGET {
            break;
        }
    }
    let mut out = search.out;
    if verify {
        out.retain(|v| recognized_as(spec, &v.frets, tuning));
    }
    out.sort_by(|a, b| a.score.cmp(&b.score).then_with(|| a.frets.cmp(&b.frets)));
    out
}

/// Does recognition name these frets as `spec`? Root-position specs must be
/// the top name; slash specs must be among the readings, since some slash
/// chords share their notes with another slash chord (Am7/G = C6/G).
pub(crate) fn recognized_as(spec: &ChordSpec, frets: &[Option<u8>], tuning: &[u8]) -> bool {
    let Some((mask, bass)) = fret_set(frets, tuning) else { return false };
    // An explicit slash bass is a real bass even on a re-entrant tuning.
    let bass = match bass {
        Bass::Soft(b) if spec.bass.is_some() => Bass::Lowest(b),
        b => b,
    };
    let found = matches(mask, bass);
    let is = |m: &crate::recognize::Match| m.kind == spec.kind && m.root == spec.root.pitch_class() && m.bass == spec.bass_pitch_class();
    match spec.bass {
        None => found.first().is_some_and(is),
        Some(_) => found.iter().any(is),
    }
}

/// Keep the best voicing of each neck region first, then the rest by score.
fn spread(sorted: Vec<Voicing>, limit: usize, full_from: usize) -> Vec<Voicing> {
    let mut first = Vec::with_capacity(SPREAD);
    let mut rest = Vec::with_capacity(sorted.len());
    let mut regions = Vec::with_capacity(SPREAD);
    // Only fairly full shapes represent a region; a three-string fragment
    // high up should not push the A-shape barre out of the first results.
    let full = |v: &Voicing| v.frets.iter().flatten().count() >= full_from;
    for v in sorted {
        let r = v.region();
        if first.len() < SPREAD && full(&v) && !regions.contains(&r) {
            regions.push(r);
            first.push(v);
        } else {
            rest.push(v);
        }
    }
    first.extend(rest);
    first.truncate(limit);
    first
}

/// Chord-book shapes for guitars with standard intervals (E A D G B E at
/// any pitch), written low string first in their open form. A voicing that
/// is one of these shifted up by k frets (k = 0: the open chord itself,
/// k > 0: its movable barre form, e.g. 022100 + 1 = F barre 133211) gets a
/// ranking bonus. Physical rules alone cannot tell a chord-book Fmaj7
/// (xx3210) from an odd but legal one (102210); this table encodes the
/// convention players expect to see first. The shapes are pure geometry,
/// so one list serves every root and chord type.
const STANDARD_SHAPES: &[&str] = &[
    // major
    "x32010", "x02220", "320003", "022100", "xx0232", "xx2100", // minor
    "x02210", "022000", "xx0231", // 7
    "020100", "020130", "x02020", "xx0212", "x32310", "320001", "x21202", // m7, maj7
    "x02010", "020000", "022030", "xx0211", "x32000", "x02120", "xx0222", "xx3210", "021100", "320002", // sus, add9, 6, m6
    "x02230", "xx0233", "022200", "x33011", "x02200", "xx0230", "x02030", "020200", "x32030", "x32033", "024100", "x02420", "x02222",
    "xx0202", "022120", "320000", "x02212", "xx0201", "022020", // m7b5, 9, 5, aug, 7#9, m(maj7), dim7
    "x0101x", "x3233x", "022xxx", "x022xx", "x3211x", "x1012x", "x02110", "xx0101", // slash chords
    "2x0232", "332010", "3x2010", "x20003", "032010", "x00232", "x33211",
];

/// Bonus for an exact chord-book shape (k = 0) and for its barre forms.
const OPEN_SHAPE_BONUS: i32 = 20;
const MOVED_SHAPE_BONUS: i32 = 14;

fn standard_shapes() -> &'static [[Option<u8>; 6]] {
    static SHAPES: std::sync::OnceLock<Vec<[Option<u8>; 6]>> = std::sync::OnceLock::new();
    SHAPES.get_or_init(|| {
        STANDARD_SHAPES
            .iter()
            .map(|s| {
                let mut a = [None; 6];
                for (i, c) in s.chars().rev().enumerate().take(6) {
                    a[i] = c.to_digit(10).map(|d| d as u8);
                }
                a
            })
            .collect()
    })
}

/// [`OPEN_SHAPE_BONUS`] / [`MOVED_SHAPE_BONUS`] if the top six strings
/// form a known shape on a standard-interval guitar (extra low strings of a
/// 7- or 8-string must be muted), else 0.
fn known_shape_bonus(frets: &[Option<u8>], tuning: &[u8]) -> i32 {
    const STANDARD_STEPS: [i16; 5] = [5, 4, 5, 5, 5];
    if frets.len() < 6 || tuning.len() < 6 || frets[6..].iter().any(Option::is_some) {
        return 0;
    }
    if (0..5).any(|i| tuning[i] as i16 - tuning[i + 1] as i16 != STANDARD_STEPS[i]) {
        return 0;
    }
    let top = &frets[..6];
    for shape in standard_shapes() {
        let mut shift: Option<i16> = None;
        let fits = top.iter().zip(shape).all(|(v, t)| match (v, t) {
            (None, None) => true,
            (Some(v), Some(t)) => {
                let k = *v as i16 - *t as i16;
                k >= 0 && *shift.get_or_insert(k) == k
            }
            _ => false,
        });
        if fits {
            return if shift == Some(0) { OPEN_SHAPE_BONUS } else { MOVED_SHAPE_BONUS };
        }
    }
    0
}

/// A low second (C3 + D3) sounds muddy; below this MIDI pitch (Eb3) it is penalised.
const MUDDY_BELOW: u16 = 51;

/// Cost of the hand stretch (highest − lowest fretted fret): grows quickly,
/// because a 3-fret stretch near the nut is hard while 1-2 frets is not.
const STRETCH_COST: [i32; 6] = [0, 1, 4, 10, 18, 28];

/// What the ranking looks at in a candidate shape.
struct Shape {
    sounding: usize,
    open: usize,
    position: u8,
    stretch: u8,
    bass_mutes: usize,
    treble_mutes: usize,
    /// Power chords are two or three strings by nature: muted treble
    /// strings cost little (just enough to prefer root-5-octave).
    power: bool,
    /// Re-entrant tunings have no bass side, so every edge mute thins the
    /// chord as much as a treble mute does.
    reentrant: bool,
    inner_mutes: usize,
    missing_optional: usize,
    unisons: usize,
    muddy_bottom: bool,
}

impl Shape {
    /// Lower is better. The weights encode chord-book conventions: full
    /// chords with open strings in low positions and few fingers first;
    /// muted treble strings (which make a chord sound thin) cost more than
    /// muted bass strings (which are normal when the root is on the A or D
    /// string); open strings only help near the nut, where they ring with
    /// the shape instead of being an odd leap from a high position.
    fn score(&self, fingering: &Fingering) -> i32 {
        let open_bonus = if self.position <= 4 { -3 } else { 1 };
        let treble_weight = if self.power { 2 } else { 12 };
        let bass_weight = if self.reentrant { treble_weight } else { 5 };
        self.bass_mutes as i32 * bass_weight
            + self.treble_mutes as i32 * treble_weight
            + self.inner_mutes as i32 * 15
            + fingering.fingers_used() as i32 * 5
            + fingering.barres.len() as i32 * 3
            + i32::from(fingering.uses_thumb()) * 3
            + self.open as i32 * open_bonus
            + self.position as i32 * 2
            + STRETCH_COST[(self.stretch as usize).min(STRETCH_COST.len() - 1)]
            + self.missing_optional as i32 * 4
            + self.unisons as i32 * 2
            + i32::from(self.muddy_bottom) * 6
            // Power chords are tight root-5-octave shapes; more strings
            // make them muddy rather than full.
            + if self.power { self.sounding.saturating_sub(3) as i32 * 4 } else { 0 }
    }
}

#[derive(Clone, Copy, Default)]
struct State {
    /// Pitch classes sounding so far.
    have: u16,
    /// Some string already sounds (scanning from the bass side).
    started: bool,
    /// Muted strings since the last sounding one: inner mutes if another
    /// sounding string follows, treble-side edge mutes otherwise.
    pending_mutes: u8,
    inner_mutes: u8,
    /// A note sits on the window's first fret.
    at_base: bool,
    /// Fretted notes per fret above the window's first fret.
    above: [u8; 12],
}

impl State {
    /// A lower bound on the fingers the shape needs so far: one for the
    /// notes on the first fret (a barre at best), one per note above it,
    /// except that the notes of one fret (the top one) may share a finger.
    fn min_fingers(&self) -> u32 {
        let total: u32 = self.above.iter().map(|&n| n as u32).sum();
        let most = self.above.iter().copied().max().unwrap_or(0) as u32;
        u32::from(self.at_base) + (total - most) + u32::from(total > 0)
    }
}

struct Search<'a> {
    tuning: &'a [u8],
    opts: &'a VoicingOptions,
    allowed: u16,
    must_have: u16,
    optional: u16,
    bass: u8,
    check_bass: bool,
    foreign_bass: bool,
    min_sounding: usize,
    fingering: FingeringOptions,
    /// Fingers plus the thumb if allowed: the search prunes beyond this.
    finger_limit: u8,
    power: bool,
    /// Current window: lowest and highest fret.
    window: (u16, u16),
    frets: Vec<Option<u8>>,
    out: Vec<Voicing>,
    nodes: usize,
}

impl Search<'_> {
    /// Choose strings from index `i - 1` down to 0 (bass side first in the
    /// usual low-to-high stringing).
    fn dfs(&mut self, i: usize, st: State) {
        self.nodes += 1;
        if self.nodes > NODE_BUDGET {
            return;
        }
        let missing = (self.must_have & !st.have).count_ones() as usize;
        if missing > i {
            return;
        }
        if i == 0 {
            self.leaf(st);
            return;
        }
        let s = i - 1;
        let open = self.tuning[s] as u16;
        // Muted.
        self.frets[s] = None;
        let mut next = st;
        if st.started {
            next.pending_mutes += 1;
        }
        self.dfs(s, next);
        // Open or fretted inside the window.
        let (lo, hi) = self.window;
        for fret in std::iter::once(0).chain(lo..=hi) {
            let pc = ((open + fret) % 12) as u8;
            if self.allowed & (1 << pc) == 0 {
                continue;
            }
            let mut next = st;
            if st.started {
                next.inner_mutes += st.pending_mutes;
                if next.inner_mutes > self.opts.max_inner_mutes {
                    continue;
                }
            }
            next.pending_mutes = 0;
            next.started = true;
            next.have |= 1 << pc;
            if fret == lo {
                next.at_base = true;
            } else if fret > lo {
                let slot = &mut next.above[(fret - lo).min(11) as usize];
                *slot = slot.saturating_add(1);
                if next.min_fingers() > self.finger_limit as u32 {
                    continue;
                }
            }
            self.frets[s] = Some(fret as u8);
            self.dfs(s, next);
        }
        self.frets[s] = None;
    }

    fn leaf(&mut self, st: State) {
        if st.have & self.must_have != self.must_have {
            return;
        }
        let frets = &self.frets;
        let sounding = frets.iter().flatten().count();
        if sounding < self.min_sounding {
            return;
        }
        let fretted = || frets.iter().flatten().copied().filter(|&f| f > 0);
        let (min, max) = (fretted().min(), fretted().max());
        match min {
            Some(m) if m as u16 != self.window.0 => return,
            None if self.window.0 != 1 => return,
            _ => {}
        }
        let pitches = || frets.iter().zip(self.tuning).filter_map(|(f, &o)| f.map(|f| o as u16 + f as u16));
        let Some(lowest) = pitches().min() else { return };
        if self.check_bass && (lowest % 12) as u8 != self.bass {
            return;
        }
        if self.foreign_bass && pitches().filter(|p| (p % 12) as u8 == self.bass).count() > 1 {
            return;
        }
        let Some(fingering) = fingering_with(frets, &self.fingering) else { return };
        let mut sorted: Vec<u16> = pitches().collect();
        sorted.sort_unstable();
        let shape = Shape {
            sounding,
            open: frets.iter().filter(|&&f| f == Some(0)).count(),
            position: min.unwrap_or(0),
            stretch: max.zip(min).map_or(0, |(a, b)| a - b),
            bass_mutes: frets.iter().rev().take_while(|f| f.is_none()).count(),
            treble_mutes: st.pending_mutes as usize,
            power: self.power,
            reentrant: !self.check_bass,
            inner_mutes: st.inner_mutes as usize,
            missing_optional: (self.optional & !st.have).count_ones() as usize,
            unisons: sorted.windows(2).filter(|w| w[0] == w[1]).count(),
            muddy_bottom: sorted.len() >= 2 && sorted[1] - sorted[0] < 3 && sorted[0] < MUDDY_BELOW,
        };
        let score = shape.score(&fingering) - known_shape_bonus(frets, self.tuning);
        self.out.push(Voicing { frets: frets.clone(), fingering, score });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recognize::tests::shape;
    use tg_model::tuning::*;

    fn gen_on(chord: &str, tuning: &[u8]) -> Vec<Vec<Option<u8>>> {
        voicings(&ChordSpec::parse(chord).unwrap(), tuning, &VoicingOptions::default()).into_iter().map(|v| v.frets).collect()
    }

    fn first(chord: &str) -> Vec<Option<u8>> {
        gen_on(chord, &GUITAR_STANDARD).into_iter().next().unwrap_or_default()
    }

    #[test]
    fn classic_open_shapes_come_first() {
        let cases = [
            ("C", "x32010"),
            ("G", "320003"),
            ("D", "xx0232"),
            ("A", "x02220"),
            ("E", "022100"),
            ("Am", "x02210"),
            ("Em", "022000"),
            ("Dm", "xx0231"),
            ("E7", "020100"),
            ("A7", "x02020"),
            ("Am7", "x02010"),
            ("Cadd9", "x32030"),
            ("Dsus4", "xx0233"),
            ("Asus2", "x02200"),
            ("Fmaj7", "xx3210"),
            ("F", "133211"),
            ("Bm", "x24432"),
            ("D/F#", "2x0232"),
            ("C/G", "332010"),
            ("G/B", "x20003"),
        ];
        let mut failures = Vec::new();
        for (chord, expected) in cases {
            let got = first(chord);
            if got != shape(expected) {
                failures.push(format!("{chord}: expected {expected}, got {}", show(&got)));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    pub(crate) fn show(frets: &[Option<u8>]) -> String {
        let wide = frets.iter().flatten().any(|&f| f > 9);
        let parts: Vec<String> = frets.iter().rev().map(|f| f.map_or("x".to_string(), |f| f.to_string())).collect();
        parts.join(if wide { " " } else { "" })
    }

    #[test]
    fn known_shapes_are_found() {
        let has = |chord: &str, s: &str| {
            let all = gen_on(chord, &GUITAR_STANDARD);
            assert!(all.contains(&shape(s)), "{chord} should include {s}: {:?}", all.iter().map(|f| show(f)).collect::<Vec<_>>());
        };
        has("Bm7b5", "x2323x");
        has("C5", "x355xx");
        has("E5", "022xxx");
        has("G", "355433");
        has("C", "x35553");
        has("E7#9", "x7678x");
        has("C9", "x3233x");
        has("Cdim7", "x3424x");
    }

    #[test]
    fn spread_across_the_neck() {
        let g = gen_on("G", &GUITAR_STANDARD);
        let top8: Vec<String> = g.iter().take(8).map(|f| show(f)).collect();
        assert!(top8.contains(&"355433".to_string()), "E-shape barre in the first results: {top8:?}");
        assert!(top8.contains(&"x 10 12 12 12 10".to_string()), "A-shape barre in the first results: {top8:?}");
        assert!(g.len() <= 40);
    }

    #[test]
    fn other_tunings() {
        assert_eq!(show(&gen_on("D5", &GUITAR_DROP_D)[0]), "000xxx", "drop-D open power chord first");
        assert_eq!(show(&gen_on("G5", &GUITAR_DROP_D)[0]), "555xxx", "one-finger drop-D power chord");
        assert_eq!(show(&gen_on("G", &GUITAR_OPEN_G)[0]), "x00000", "root in the bass");
        assert_eq!(show(&gen_on("Dsus4", &GUITAR_DADGAD)[0]), "000000");
        assert!(!gen_on("C", &BASS_4_STANDARD).is_empty());
        assert!(!gen_on("Bm", &GUITAR_7_STRING).is_empty());
        assert_eq!(show(&gen_on("C", &UKULELE)[0]), "0003");
        assert_eq!(show(&gen_on("G", &UKULELE)[0]), "0232");
        assert_eq!(show(&gen_on("Am", &UKULELE)[0]), "2000");
        assert!(gen_on("C", &DRUMS).is_empty());
        assert!(gen_on("C", &[]).is_empty());
    }

    #[test]
    fn options_are_respected() {
        let spec = ChordSpec::parse("F").unwrap();
        let low = voicings(&spec, &GUITAR_STANDARD, &VoicingOptions { max_fret: 5, ..Default::default() });
        assert!(low.iter().all(|v| v.frets.iter().flatten().all(|&f| f <= 5)));
        let tight = voicings(&spec, &GUITAR_STANDARD, &VoicingOptions { max_span: 3, ..Default::default() });
        assert!(tight.iter().all(|v| {
            let fr: Vec<u8> = v.frets.iter().flatten().copied().filter(|&f| f > 0).collect();
            fr.iter().max().unwrap_or(&0) - fr.iter().min().unwrap_or(&0) <= 2
        }));
        let three = voicings(&spec, &GUITAR_STANDARD, &VoicingOptions { max_fingers: 3, ..Default::default() });
        assert!(three.iter().all(|v| v.fingering.fingers_used() <= 3));
        let none_inner =
            voicings(&ChordSpec::parse("D/F#").unwrap(), &GUITAR_STANDARD, &VoicingOptions { max_inner_mutes: 0, ..Default::default() });
        assert!(!none_inner.iter().any(|v| v.frets == shape("2x0232")));
        let thumb =
            voicings(&ChordSpec::parse("D/F#").unwrap(), &GUITAR_STANDARD, &VoicingOptions { allow_thumb: true, ..Default::default() });
        assert!(thumb.iter().any(|v| v.fingering.uses_thumb()));
        let five = voicings(&spec, &GUITAR_STANDARD, &VoicingOptions { limit: 5, ..Default::default() });
        assert_eq!(five.len(), 5);
    }

    #[test]
    fn voicing_to_chord() {
        let v = &voicings(&ChordSpec::parse("Bm").unwrap(), &GUITAR_STANDARD, &VoicingOptions::default())[0];
        let c = v.to_chord("Bm");
        assert_eq!(c.first_fret, 1);
        assert_eq!(c.strings, v.frets);
        assert_eq!(v.position(), 2);
    }
}
