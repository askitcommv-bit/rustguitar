//! The instrument panel under the score: a guitar neck or a piano keyboard.
//!
//! Each track gets the view that fits its instrument (fretted instruments the
//! neck, everything else the keys), and the user can switch any track to the
//! other one, e.g. to play a guitar part on a piano. The marks come from the
//! same data as the fretboard ([`crate::fret_notes`]), converted to pitches.

use crate::fret_notes::Position;
use tg_model::{Song, Track};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewKind {
    Neck,
    Keys,
}

/// The view that fits a track's instrument.
pub fn default_kind(song: &Song, track: usize) -> ViewKind {
    let Some(t) = song.tracks.get(track) else { return ViewKind::Neck };
    match song.channel(t.channel_id) {
        Some(c) if !c.is_percussion() && !tg_model::gm::is_fretted(c.program) => ViewKind::Keys,
        _ => ViewKind::Neck,
    }
}

/// The user's per-track choice for this session (cleared when a song is
/// opened or the track list changes, since it is keyed by track position).
#[derive(Default)]
pub struct ViewChoice {
    overrides: Vec<(usize, ViewKind)>,
}

impl ViewChoice {
    pub fn get(&self, song: &Song, track: usize) -> ViewKind {
        self.overrides.iter().find(|(t, _)| *t == track).map(|(_, k)| *k).unwrap_or_else(|| default_kind(song, track))
    }

    /// Choosing the instrument's own default removes the override.
    pub fn set(&mut self, song: &Song, track: usize, kind: ViewKind) {
        self.overrides.retain(|(t, _)| *t != track);
        if kind != default_kind(song, track) {
            self.overrides.push((track, kind));
        }
    }

    pub fn clear(&mut self) {
        self.overrides.clear();
    }
}

/// Measure positions as sounding pitches, merged (two strings can play the
/// same pitch), with play counts; sorted by pitch.
pub fn measure_pitches(track: &Track, positions: &[(Position, u16)]) -> Vec<(i32, u16)> {
    let mut out: Vec<(i32, u16)> = Vec::with_capacity(positions.len());
    for &((string, fret), count) in positions {
        let pitch = pitch_of(track, string, fret);
        match out.iter_mut().find(|(p, _)| *p == pitch) {
            Some((_, n)) => *n += count,
            None => out.push((pitch, count)),
        }
    }
    out.sort_unstable();
    out
}

pub fn pitches(track: &Track, positions: &[Position]) -> Vec<i32> {
    let mut v: Vec<i32> = positions.iter().map(|&(s, f)| pitch_of(track, s, f)).collect();
    v.sort_unstable();
    v.dedup();
    v
}

fn pitch_of(track: &Track, string: u8, fret: u8) -> i32 {
    track.string_value(string).map(|v| v as i32).unwrap_or(0) + fret as i32 + track.offset as i32
}

/// Lowest and highest key to draw for a track: its notes' range widened to
/// whole octaves (C to B), at least three octaves, within a piano (A0–C8).
pub fn key_range(song: &Song, track: usize) -> (i32, i32) {
    let mut lo = i32::MAX;
    let mut hi = i32::MIN;
    if let Some(t) = song.tracks.get(track) {
        for n in t.measures.iter().flat_map(|m| m.beats.iter()).flat_map(|b| b.notes()) {
            let p = t.note_pitch(n);
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    if lo > hi {
        (lo, hi) = (48, 83); // C3..B5
    }
    let mut lo = lo.div_euclid(12) * 12;
    let mut hi = hi.div_euclid(12) * 12 + 11;
    while hi - lo + 1 < 36 {
        // grow towards the middle of the piano first
        if lo > 36 { lo -= 12 } else { hi += 12 }
    }
    (lo.max(21), hi.min(108))
}

/// Lowest and highest key of a full 88-key piano.
pub const PIANO: (i32, i32) = (21, 108);

const BLACK_KEYS: [bool; 12] = [false, true, false, true, false, false, true, false, true, false, true, false];

pub fn is_black(pitch: i32) -> bool {
    BLACK_KEYS[pitch.rem_euclid(12) as usize]
}

/// Which keys to draw when `whites` white keys fit: the whole piano if it
/// fits, otherwise a window of that many white keys centred on the track's
/// range, or on `focus` (the current bar's notes) when the track's range is
/// wider than the window. Starts and ends on white keys, inside the piano.
pub fn visible_range(whites: usize, track: (i32, i32), focus: Option<(i32, i32)>) -> (i32, i32) {
    let all: Vec<i32> = (PIANO.0..=PIANO.1).filter(|&p| !is_black(p)).collect();
    if whites >= all.len() {
        return PIANO;
    }
    let whites = whites.max(7);
    let white_pos = |p: i32| all.iter().position(|&q| q >= p).unwrap_or(all.len() - 1) as i32;
    let span = white_pos(track.1) - white_pos(track.0) + 1;
    let (lo, hi) = match focus {
        Some(f) if span > whites as i32 => f,
        _ => track,
    };
    let center = (white_pos(lo) + white_pos(hi)) / 2;
    let first = (center - whites as i32 / 2).clamp(0, all.len() as i32 - whites as i32) as usize;
    (all[first], all[first + whites - 1])
}

/// [`key_range`] computed once per (revision, track).
#[derive(Default)]
pub struct KeyRange {
    key: Option<(u64, usize)>,
    range: (i32, i32),
}

impl KeyRange {
    pub fn get(&mut self, song: &Song, revision: u64, track: usize) -> (i32, i32) {
        if self.key != Some((revision, track)) {
            self.range = key_range(song, track);
            self.key = Some((revision, track));
        }
        self.range
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_model::*;

    fn song_with(program: u8) -> Song {
        let mut s = Song::new_default();
        s.channels[0].program = program;
        s
    }

    #[test]
    fn instrument_picks_the_view_and_users_can_override() {
        assert_eq!(default_kind(&song_with(25), 0), ViewKind::Neck);
        assert_eq!(default_kind(&song_with(0), 0), ViewKind::Keys);
        let piano = song_with(0);
        let mut choice = ViewChoice::default();
        choice.set(&piano, 0, ViewKind::Neck);
        assert_eq!(choice.get(&piano, 0), ViewKind::Neck);
        choice.set(&piano, 0, ViewKind::Keys);
        assert!(choice.overrides.is_empty(), "back to the default drops the override");
    }

    #[test]
    fn positions_become_merged_pitches() {
        let t = Track::new("g", 1, &tuning::GUITAR_STANDARD);
        // E4 on string 1 open and on string 2 fret 5 are the same pitch
        let m = measure_pitches(&t, &[((1, 0), 1), ((2, 5), 2), ((6, 0), 1)]);
        assert_eq!(m, vec![(40, 1), (64, 3)]);
        assert_eq!(pitches(&t, &[(1, 0), (2, 5)]), vec![64]);
    }

    #[test]
    fn whole_piano_when_it_fits_else_a_window_on_the_music() {
        assert_eq!(visible_range(52, (48, 83), None), PIANO);
        assert_eq!(visible_range(80, (48, 83), None), PIANO);
        // 15 white keys centred on C3..B5 (21 whites): the middle two octaves and a bit
        let (lo, hi) = visible_range(15, (48, 83), None);
        assert!(!is_black(lo) && !is_black(hi));
        assert_eq!((lo..=hi).filter(|&p| !is_black(p)).count(), 15);
        assert!(lo > 48 && hi < 83 && (lo..=hi).contains(&65));
        // a range wider than the window follows the focus (the current bar)
        let (lo, hi) = visible_range(10, (24, 100), Some((84, 88)));
        assert!((lo..=hi).contains(&84) && (lo..=hi).contains(&88));
        // never past the ends of the piano
        let (lo, _) = visible_range(10, (21, 30), None);
        assert_eq!(lo, 21);
        let (_, hi) = visible_range(10, (100, 108), None);
        assert_eq!(hi, 108);
    }

    #[test]
    fn key_range_is_whole_octaves_and_at_least_three() {
        let mut s = Song::new_default();
        s.set_note(BeatRef { track: 0, measure: 0, beat: 0 }, 0, 1, 0); // E4 = 64
        let (lo, hi) = key_range(&s, 0);
        assert_eq!(lo % 12, 0);
        assert_eq!(hi % 12, 11);
        assert!(hi - lo + 1 >= 36 && (lo..=hi).contains(&64));
        assert_eq!(key_range(&Song::new_default(), 0), (48, 83), "empty track: C3..B5");
    }
}
