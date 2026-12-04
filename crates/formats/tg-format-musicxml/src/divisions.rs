//! Exact MusicXML durations.
//!
//! MusicXML measures time in `divisions` per quarter note, and every
//! `<duration>`, `<backup>` and `<forward>` must be an integer. The model
//! already counts time in exact integer ticks ([`tg_model::WHOLE`] per whole
//! note), so the exporter picks the coarsest unit that still divides every
//! length and position that appears in the exported tracks: the greatest
//! common divisor of all of them (and of a quarter note). A song in plain
//! eighths gets `divisions = 2`, one with sixteenth triplets 12, and a
//! song with septuplets 28; nothing is ever rounded.

use tg_model::{Duration, NoteValue, QUARTER, Song, Tick};

/// Exact length of a duration. Same arithmetic as [`Duration::ticks`], but
/// a corrupt tuplet ratio with a zero term counts as "no tuplet" instead
/// of dividing by zero, so no song can make the exporter panic.
pub(crate) fn ticks(d: &Duration) -> Tick {
    let base = d.value.ticks();
    let mut t = base;
    if d.double_dotted {
        t += base / 2 + base / 4;
    } else if d.dotted {
        t += base / 2;
    }
    if d.division.enters == 0 || d.division.times == 0 {
        return t;
    }
    t * d.division.times as Tick / d.division.enters as Tick
}

fn gcd(mut a: Tick, mut b: Tick) -> Tick {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// The divisions value of one export and the tick -> division conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Timing {
    /// MusicXML `<divisions>`: units per quarter note.
    pub divisions: i64,
    /// Ticks per division.
    unit: Tick,
}

impl Timing {
    /// Divisions for the given tracks of `song`: the largest unit dividing a
    /// quarter note, every measure length, every beat offset inside its
    /// measure and every voice duration. Every other length the exporter
    /// writes (gaps, clamped notes, spanner ends) is a sum or difference of
    /// those, so it is an exact multiple too.
    pub fn new(song: &Song, tracks: &[usize]) -> Timing {
        let mut g = QUARTER;
        for h in &song.headers {
            g = gcd(g, h.length());
        }
        for &ti in tracks {
            let Some(track) = song.tracks.get(ti) else { continue };
            for (h, m) in song.headers.iter().zip(&track.measures) {
                for b in &m.beats {
                    let off = b.start - h.start;
                    if off > 0 {
                        g = gcd(g, off);
                    }
                    for v in b.voices.iter().filter(|v| !v.empty) {
                        let t = ticks(&v.duration);
                        if t > 0 {
                            g = gcd(g, t);
                        }
                    }
                }
            }
        }
        let unit = g.max(1);
        Timing { divisions: QUARTER / unit, unit }
    }

    /// Convert an exact tick length to divisions.
    pub fn div(&self, t: Tick) -> i64 {
        t / self.unit
    }
}

/// MusicXML `<type>` for a note value.
pub(crate) fn type_name(v: NoteValue) -> &'static str {
    match v {
        NoteValue::Whole => "whole",
        NoteValue::Half => "half",
        NoteValue::Quarter => "quarter",
        NoteValue::Eighth => "eighth",
        NoteValue::Sixteenth => "16th",
        NoteValue::ThirtySecond => "32nd",
        NoteValue::SixtyFourth => "64th",
    }
}

/// Number of `<dot/>` elements.
pub(crate) fn dots(d: &Duration) -> usize {
    if d.double_dotted {
        2
    } else if d.dotted {
        1
    } else {
        0
    }
}

/// Number of beams (flags) a note value carries: eighth 1 ... 64th 4.
pub(crate) fn beam_levels(v: NoteValue) -> usize {
    match v {
        NoteValue::Eighth => 1,
        NoteValue::Sixteenth => 2,
        NoteValue::ThirtySecond => 3,
        NoteValue::SixtyFourth => 4,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_model::{Beat, Division, Voice};

    fn song_with(durations: &[Duration]) -> Song {
        let mut s = Song::new_default();
        let h = s.headers[0].clone();
        let m = &mut s.tracks[0].measures[0];
        m.beats.clear();
        let mut pos = h.start;
        for d in durations {
            let mut b = Beat::new(pos);
            b.voices[0] = Voice::rest(*d);
            m.beats.push(b);
            pos += d.ticks();
        }
        s
    }

    #[test]
    fn plain_rhythms_give_small_divisions() {
        let s = song_with(&[Duration::new(NoteValue::Quarter); 4]);
        assert_eq!(Timing::new(&s, &[0]).divisions, 1);
        let s = song_with(&[Duration::new(NoteValue::Eighth).with_dots(true, false), Duration::new(NoteValue::Sixteenth)]);
        assert_eq!(Timing::new(&s, &[0]).divisions, 4);
    }

    #[test]
    fn tuplets_are_exact() {
        let sept = Duration::new(NoteValue::Sixteenth).with_division(Division { enters: 7, times: 4 });
        let trip = Duration::new(NoteValue::Eighth).with_division(Division::TRIPLET);
        let s = song_with(&[sept; 7].iter().copied().chain([trip; 3]).collect::<Vec<_>>());
        let t = Timing::new(&s, &[0]);
        assert_eq!(t.divisions, 21);
        assert_eq!(t.div(sept.ticks()) * 7, t.divisions);
        assert_eq!(t.div(trip.ticks()) * 3, t.divisions);
    }

    #[test]
    fn corrupt_ratio_does_not_divide_by_zero() {
        let d = Duration::new(NoteValue::Quarter).with_division(Division { enters: 0, times: 2 });
        assert_eq!(ticks(&d), QUARTER);
    }
}
