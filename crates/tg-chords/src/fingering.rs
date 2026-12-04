//! Fingering and diagram geometry for a fret pattern.
//!
//! Used twice: the voicing generator rejects shapes no hand can play, and
//! the chord diagram draws finger numbers and barres. Both must agree, so
//! the rules live here once.
//!
//! The rules follow how guitarists actually finger chords:
//! - The index finger may lie flat across several strings at the lowest
//!   fretted fret (a barre), but only across strings that are all fretted
//!   at that fret or higher; an open or muted string under it would sound
//!   or stay silent wrongly.
//! - A barre is drawn when the shape needs it (more notes than fingers),
//!   or when it is a natural flat barre with nothing ringing on its treble
//!   side (small F xx3211, Dm7 xx0211, drop-D 555xxx). Open A (x02220),
//!   whose high E rings, is fingered 1-2-3, not barred.
//! - Fingers are numbered by fret, lower-pitched string first on the same
//!   fret, one finger per fret where possible: C x32010 is 3-2-1, E 022100
//!   is 2-3-1, D xx0232 is 1-3-2.
//! - A second, shorter barre (ring or pinky over adjacent strings on the
//!   top fret) is only used when the shape needs it.
//! - The thumb can fret the lowest string when allowed; it is labelled "T"
//!   and does not count toward the four fingers.

use tg_model::Chord;

/// A fretting finger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Finger {
    Thumb,
    Index,
    Middle,
    Ring,
    Pinky,
}

impl Finger {
    /// 1 = index … 4 = pinky.
    pub fn from_number(n: u8) -> Option<Finger> {
        Some(match n {
            1 => Finger::Index,
            2 => Finger::Middle,
            3 => Finger::Ring,
            4 => Finger::Pinky,
            _ => return None,
        })
    }

    /// 1..=4, or `None` for the thumb.
    pub fn number(self) -> Option<u8> {
        match self {
            Finger::Thumb => None,
            f => Some(f as u8),
        }
    }

    /// The label drawn on the diagram: "T", "1" … "4".
    pub fn label(self) -> &'static str {
        match self {
            Finger::Thumb => "T",
            Finger::Index => "1",
            Finger::Middle => "2",
            Finger::Ring => "3",
            Finger::Pinky => "4",
        }
    }
}

/// One finger lying across several strings on one fret.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Barre {
    pub fret: u8,
    pub finger: Finger,
    /// Covered string indices (0 = string 1, the highest), first <= last.
    pub strings: (usize, usize),
}

/// How to finger a fret pattern.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Fingering {
    /// Finger per string (index 0 = string 1); `None` for open or muted strings.
    pub fingers: Vec<Option<Finger>>,
    /// Barres, the index-finger barre first.
    pub barres: Vec<Barre>,
}

impl Fingering {
    /// Number of distinct fingers used, the thumb not counted.
    pub fn fingers_used(&self) -> u8 {
        let mut used = [false; 5];
        for f in self.fingers.iter().flatten() {
            used[*f as usize] = true;
        }
        used[1..].iter().filter(|&&u| u).count() as u8
    }

    pub fn uses_thumb(&self) -> bool {
        self.fingers.contains(&Some(Finger::Thumb))
    }
}

/// Limits for [`fingering_with`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FingeringOptions {
    /// Fingers available besides the thumb (at most 4).
    pub max_fingers: u8,
    /// Let the thumb fret the lowest string.
    pub allow_thumb: bool,
}

impl Default for FingeringOptions {
    fn default() -> Self {
        FingeringOptions { max_fingers: 4, allow_thumb: false }
    }
}

/// The widest stretch (highest fretted − lowest fretted) a fingering accepts.
/// Wider than the generator's default so that shapes clicked in by hand
/// still get finger numbers; the generator applies its own span limit.
const MAX_STRETCH: u8 = 4;

/// Fingering with four fingers and no thumb; `None` if the pattern cannot
/// be fingered that way.
pub fn fingering(frets: &[Option<u8>]) -> Option<Fingering> {
    fingering_with(frets, &FingeringOptions::default())
}

/// Fingering under the given limits; `None` if no hand can play it.
pub fn fingering_with(frets: &[Option<u8>], opts: &FingeringOptions) -> Option<Fingering> {
    let n = frets.len();
    let fretted: Vec<(usize, u8)> = frets.iter().enumerate().filter_map(|(i, f)| f.filter(|&f| f > 0).map(|f| (i, f))).collect();
    let mut out = Fingering { fingers: vec![None; n], barres: Vec::new() };
    if fretted.is_empty() {
        return Some(out);
    }
    let max_fingers = opts.max_fingers.min(4);
    let low = n - 1;
    let thumb_ok = opts.allow_thumb && n >= 4 && fretted.iter().any(|&(i, _)| i == low);
    // A muted string next to the bass note is the classic thumb shape
    // (2x0232): the wrapped thumb frets the bass and damps its neighbour.
    let isolated = thumb_ok && frets[low - 1].is_none();
    let tries: &[bool] = match (thumb_ok, isolated) {
        (true, true) => &[true, false],
        (true, false) => &[false, true],
        _ => &[false],
    };
    for &thumb in tries {
        let rest: Vec<(usize, u8)> = fretted.iter().copied().filter(|&(i, _)| !(thumb && i == low)).collect();
        if thumb && let Some(min) = rest.iter().map(|&(_, f)| f).min() {
            let thumb_fret = frets[low].unwrap_or(0);
            if thumb_fret.abs_diff(min) > 1 {
                continue;
            }
        }
        let skip = if thumb { Some(low) } else { None };
        if let Some((fingers, barres)) = assign(frets, &rest, max_fingers, skip) {
            for (i, f) in fingers {
                out.fingers[i] = Some(f);
            }
            if thumb {
                out.fingers[low] = Some(Finger::Thumb);
            }
            out.barres = barres;
            return Some(out);
        }
    }
    None
}

struct Unit {
    fret: u8,
    strings: Vec<usize>,
}

type Assignment = (Vec<(usize, Finger)>, Vec<Barre>);

/// Finger the notes in `rest` (string, fret) with at most `max` fingers.
fn assign(frets: &[Option<u8>], rest: &[(usize, u8)], max: u8, skip: Option<usize>) -> Option<Assignment> {
    let Some(b) = rest.iter().map(|&(_, f)| f).min() else {
        return Some((Vec::new(), Vec::new()));
    };
    let top = rest.iter().map(|&(_, f)| f).max().unwrap_or(b);
    if top - b > MAX_STRETCH || max == 0 {
        return None;
    }
    let barre = find_barre(frets, b, skip);
    // A flat barre is the natural fingering when nothing on its treble side
    // has to ring open: small F (xx3211) or the drop-D power chord (555xxx).
    let flat = barre.is_some_and(|(first, last)| (first..=last).all(|i| frets[i] == Some(b)) && frets[..first].iter().all(Option::is_none));
    // (use main barre, use mini barre)
    let plans: &[(bool, bool)] =
        if flat { &[(true, false), (false, false), (true, true)] } else { &[(false, false), (true, false), (true, true)] };
    for &(use_barre, mini) in plans {
        let barre = if use_barre {
            match barre {
                Some(r) => Some(r),
                None => continue,
            }
        } else {
            None
        };
        if let Some(a) = try_plan(frets, rest, b, top, barre, mini, max) {
            return Some(a);
        }
    }
    None
}

/// The best index-finger barre at fret `b`: the run of adjacent strings all
/// fretted at `b` or higher that covers the most notes on `b` (at least
/// two). Returns the covered string range.
fn find_barre(frets: &[Option<u8>], b: u8, skip: Option<usize>) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize, usize)> = None; // first, last, notes covered
    let mut i = 0;
    while i < frets.len() {
        let in_run = |j: usize| Some(j) != skip && frets[j].is_some_and(|f| f >= b && f > 0);
        if !in_run(i) {
            i += 1;
            continue;
        }
        let start = i;
        while i < frets.len() && in_run(i) {
            i += 1;
        }
        let on_b: Vec<usize> = (start..i).filter(|&j| frets[j] == Some(b)).collect();
        if on_b.len() >= 2 {
            let (first, last) = (on_b[0], on_b[on_b.len() - 1]);
            if best.is_none_or(|(_, _, n)| on_b.len() > n) {
                best = Some((first, last, on_b.len()));
            }
        }
    }
    best.map(|(f, l, _)| (f, l))
}

fn try_plan(
    frets: &[Option<u8>],
    rest: &[(usize, u8)],
    b: u8,
    top: u8,
    barre: Option<(usize, usize)>,
    mini: bool,
    max: u8,
) -> Option<Assignment> {
    let covered = |i: usize| barre.is_some_and(|(first, last)| (first..=last).contains(&i) && frets[i] == Some(b));
    let mut units: Vec<Unit> = rest.iter().filter(|&&(i, _)| !covered(i)).map(|&(i, f)| Unit { fret: f, strings: vec![i] }).collect();
    // With a barre, the index finger owns fret `b`; another finger on the
    // same fret outside the barre would have to squeeze in beside it.
    if barre.is_some() && units.iter().any(|u| u.fret == b) {
        return None;
    }
    if mini {
        merge_top_run(&mut units, top);
    }
    units.sort_by_key(|u| (u.fret, std::cmp::Reverse(u.strings.iter().copied().max().unwrap_or(0))));
    let base = u8::from(barre.is_some());
    if units.len() + base as usize > max as usize {
        return None;
    }
    let mut fingers = Vec::with_capacity(rest.len());
    let mut barres = Vec::new();
    if let Some((first, last)) = barre {
        barres.push(Barre { fret: b, finger: Finger::Index, strings: (first, last) });
        fingers.extend((first..=last).filter(|&i| frets[i] == Some(b)).map(|i| (i, Finger::Index)));
    }
    let mut prev = base;
    let count = units.len();
    for (k, unit) in units.iter().enumerate() {
        let left_after = (count - k - 1) as u8;
        let ideal = 1 + (unit.fret - b);
        let f = (prev + 1).max(ideal).min(max - left_after);
        if f <= prev {
            return None;
        }
        prev = f;
        let finger = Finger::from_number(f)?;
        fingers.extend(unit.strings.iter().map(|&i| (i, finger)));
        if unit.strings.len() >= 2 {
            let (lo, hi) = (unit.strings.iter().copied().min().unwrap_or(0), unit.strings.iter().copied().max().unwrap_or(0));
            barres.push(Barre { fret: unit.fret, finger, strings: (lo, hi) });
        }
    }
    Some((fingers, barres))
}

/// Merge the longest run of adjacent strings on the top fret into one unit
/// (a ring- or pinky-finger barre, as in the A-shape barre chord x57775).
fn merge_top_run(units: &mut Vec<Unit>, top: u8) {
    let mut on_top: Vec<usize> = units.iter().filter(|u| u.fret == top).map(|u| u.strings[0]).collect();
    on_top.sort_unstable();
    let (mut best, mut run_start) = ((0usize, 0usize), 0usize);
    for k in 1..=on_top.len() {
        if k == on_top.len() || on_top[k] != on_top[k - 1] + 1 {
            if k - run_start > best.1 - best.0 {
                best = (run_start, k);
            }
            run_start = k;
        }
    }
    if best.1 - best.0 < 2 {
        return;
    }
    let run: Vec<usize> = on_top[best.0..best.1].to_vec();
    units.retain(|u| !(u.fret == top && run.contains(&u.strings[0])));
    units.push(Unit { fret: top, strings: run });
}

/// The fret shown on the top row of a diagram with `rows` fret rows
/// (TuxGuitar's `first_fret`): 1 (the nut) when every fretted note fits in
/// rows 1..=rows, otherwise the lowest fretted fret. Open and muted
/// strings never move the window.
pub fn base_fret(frets: &[Option<u8>], rows: u8) -> u8 {
    let rows = rows.max(1);
    let fretted = frets.iter().flatten().copied().filter(|&f| f > 0);
    match (fretted.clone().min(), fretted.max()) {
        (Some(min), Some(max)) if max > rows => min,
        _ => 1,
    }
}

/// A model chord from a name and fret pattern, with `first_fret` for a
/// standard 5-row diagram.
pub fn to_chord(name: &str, frets: &[Option<u8>]) -> Chord {
    Chord { name: name.to_string(), first_fret: base_fret(frets, 5), strings: frets.to_vec() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recognize::tests::shape;

    /// Finger labels low string first, "." for open/muted, e.g. "x32010" -> ".32.1.".
    fn labels(s: &str, opts: &FingeringOptions) -> Option<String> {
        let f = fingering_with(&shape(s), opts)?;
        Some(f.fingers.iter().rev().map(|f| f.map_or(".", |f| f.label())).collect())
    }

    fn l(s: &str) -> String {
        labels(s, &FingeringOptions::default()).unwrap_or_else(|| "NONE".into())
    }

    #[test]
    fn open_chord_fingerings() {
        assert_eq!(l("x32010"), ".32.1.");
        assert_eq!(l("320003"), "21...3");
        assert_eq!(l("xx0232"), "...132");
        assert_eq!(l("022100"), ".231..");
        assert_eq!(l("x02210"), "..231.");
        assert_eq!(l("x02220"), "..123.");
        assert_eq!(l("020100"), ".2.1..");
        assert_eq!(l("x32030"), ".21.3.");
        assert_eq!(l("xx0233"), "...123");
        assert_eq!(l("2x0232"), "1..243");
    }

    #[test]
    fn barre_chords() {
        let f = fingering(&shape("133211")).unwrap();
        assert_eq!(l("133211"), "134211");
        assert_eq!(f.barres, [Barre { fret: 1, finger: Finger::Index, strings: (0, 5) }]);
        assert_eq!(l("x24432"), ".13421");
        assert_eq!(fingering(&shape("x24432")).unwrap().barres, [Barre { fret: 2, finger: Finger::Index, strings: (0, 4) }]);
        // Small F and Dm7: the natural two-string barre.
        assert_eq!(l("xx3211"), "..3211");
        assert_eq!(fingering(&shape("xx3211")).unwrap().barres[0].strings, (0, 1));
        assert_eq!(l("xx0211"), "...211");
        // A-shape barre: index barre plus three fingers.
        assert_eq!(l("x57775"), ".12341");
        assert_eq!(fingering(&shape("x57775")).unwrap().fingers_used(), 4);
    }

    #[test]
    fn mini_barre_when_needed() {
        // B with an extra note: index barre, ring barre over three strings,
        // pinky on top would be five fingers without the second barre.
        let f = fingering(&shape("799877")).unwrap();
        assert_eq!(f.barres.len(), 1, "E-shape needs only the index barre: {f:?}");
        let f = fingering(&shape("x 7 9 9 9 7")).unwrap();
        assert_eq!(f.fingers_used(), 4);
        let g = fingering(&shape("3 5 5 5 5 3")).unwrap(); // G with 4 notes on fret 5
        assert_eq!(g.barres.len(), 2, "{g:?}");
        assert_eq!(g.barres[1], Barre { fret: 5, finger: Finger::Ring, strings: (1, 4) });
    }

    #[test]
    fn thumb() {
        let thumb = FingeringOptions { allow_thumb: true, ..Default::default() };
        assert_eq!(labels("2x0232", &thumb).unwrap(), "T..132");
        assert!(fingering_with(&shape("2x0232"), &thumb).unwrap().uses_thumb());
        // F with the thumb over the top: 1x3211.
        assert_eq!(labels("1x3211", &thumb).unwrap(), "T.3211");
        // Without a muted neighbour the thumb is only used when needed.
        assert_eq!(labels("320003", &thumb).unwrap(), "21...3");
        // Not isolated and playable as a barre: no thumb.
        assert_eq!(labels("2 4 4 3 2 x", &thumb).unwrap(), "13421.");
    }

    #[test]
    fn unplayable() {
        assert!(fingering(&shape("x 1 6 x x x")).is_none(), "six-fret stretch");
        assert!(fingering(&shape("1 2 3 4 5 x")).is_none(), "five fingers, no barre possible");
        assert!(fingering(&shape("1 3 0 2 4 1")).is_none(), "open string blocks the barre");
        assert_eq!(fingering(&[]), Some(Fingering::default()));
        assert_eq!(fingering(&[None; 6]).unwrap().fingers_used(), 0);
        assert!(fingering(&[Some(250), Some(252), Some(0)]).is_some());
        assert!(fingering(&[Some(250), Some(255), Some(0)]).is_none());
    }

    #[test]
    fn diagram_window() {
        assert_eq!(base_fret(&shape("x32010"), 5), 1);
        assert_eq!(base_fret(&shape("x24432"), 5), 1);
        assert_eq!(base_fret(&shape("x 5 7 7 7 5"), 5), 5);
        assert_eq!(base_fret(&shape("x 5 7 7 7 0"), 5), 5, "open strings do not move the window");
        assert_eq!(base_fret(&shape("x24432"), 3), 2);
        assert_eq!(base_fret(&[None; 6], 5), 1);
        assert_eq!(base_fret(&shape("000000"), 0), 1);
        let c = to_chord("Bm", &shape("x24432"));
        assert_eq!((c.name.as_str(), c.first_fret), ("Bm", 1));
        assert_eq!(c.strings, [Some(2), Some(3), Some(4), Some(4), Some(2), None]);
    }
}
