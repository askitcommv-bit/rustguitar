//! Which notes the fretboard shows: every note of the current measure
//! (dimmed), and the ones sounding at the playback position (lit). Sounding
//! notes come from the player's note spans, so ties, let-ring and long notes
//! stay lit for as long as they really sound, not just for their beat.

use tg_midi::{Sequence, note_key};
use tg_model::Song;

/// (string, fret)
pub type Position = (u8, u8);

/// Every position played in `measure` of `track` (both voices, tied
/// continuations included), each once with how often it is played; sorted.
pub fn measure_positions(song: &Song, track: usize, measure: usize) -> Vec<(Position, u16)> {
    let Some(m) = song.tracks.get(track).and_then(|t| t.measures.get(measure)) else { return Vec::new() };
    let mut all: Vec<Position> = m.beats.iter().flat_map(|b| b.notes()).map(|n| (n.string, n.fret)).collect();
    all.sort_unstable();
    let mut out: Vec<(Position, u16)> = Vec::with_capacity(all.len());
    for p in all {
        match out.last_mut() {
            Some((q, n)) if *q == p => *n += 1,
            _ => out.push((p, 1)),
        }
    }
    out
}

/// [`measure_positions`] computed once per (revision, track, measure).
#[derive(Default)]
pub struct MeasureNotes {
    key: Option<(u64, usize, usize)>,
    notes: Vec<(Position, u16)>,
}

impl MeasureNotes {
    pub fn get(&mut self, song: &Song, revision: u64, track: usize, measure: usize) -> &[(Position, u16)] {
        let key = (revision, track, measure);
        if self.key != Some(key) {
            self.notes = measure_positions(song, track, measure);
            self.key = Some(key);
        }
        &self.notes
    }
}

/// Positions of `track` sounding at `seconds` of `seq` (built from `song`
/// with `transpose`). Each span is traced back to the note that started it:
/// the beat covering its start tick (strums and swing start a little after
/// the beat) with the same MIDI key. Spans that match no note (grace notes,
/// trill alternations) are left out.
pub fn sounding_positions(seq: &Sequence, song: &Song, track: usize, transpose: i8, seconds: f64) -> Vec<Position> {
    let Some(t) = song.tracks.get(track) else { return Vec::new() };
    let percussion = song.track_is_percussion(track);
    let mut out: Vec<Position> = Vec::new();
    for span in seq.notes_sounding_at(seconds).filter(|s| s.track as usize == track) {
        let Some((k, tick)) = seq.locate(&song.headers, span.tick) else { continue };
        let Some(mi) = seq.order.get(k).map(|p| p.index) else { continue };
        let Some(m) = t.measures.get(mi) else { continue };
        let Some(bi) = m.beat_index_covering(tick) else { continue };
        let hit = m.beats[bi].notes().find(|n| !n.tied && note_key(t, percussion, n.string, n.fret as i32, transpose) == span.key as i32);
        if let Some(n) = hit
            && !out.contains(&(n.string, n.fret))
        {
            out.push((n.string, n.fret));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_midi::{BuildOptions, build};
    use tg_model::*;

    /// One 4/4 measure at 120 BPM (0.5 s per quarter): a half note on string
    /// 6 fret 3, then quarters on string 1 fret 0 and string 2 fret 1, plus a
    /// second-voice whole note on string 6 fret 3 (same position).
    fn song() -> Song {
        let mut s = Song::new_default();
        let m = &mut s.tracks[0].measures[0];
        m.beats.clear();
        let mut b0 = Beat::rest(0, Duration::new(NoteValue::Half));
        b0.voices[0].notes.push(Note::new(6, 3));
        b0.voices[1] = Voice::rest(Duration::new(NoteValue::Whole));
        b0.voices[1].notes.push(Note::new(6, 3));
        let mut b1 = Beat::rest(2 * QUARTER, Duration::new(NoteValue::Quarter));
        b1.voices[0].notes.push(Note::new(1, 0));
        let mut b2 = Beat::rest(3 * QUARTER, Duration::new(NoteValue::Quarter));
        b2.voices[0].notes.push(Note::new(2, 1));
        m.beats.extend([b0, b1, b2]);
        s
    }

    #[test]
    fn measure_positions_are_unique_with_counts_from_both_voices() {
        let s = song();
        assert_eq!(measure_positions(&s, 0, 0), vec![((1, 0), 1), ((2, 1), 1), ((6, 3), 2)]);
        assert!(measure_positions(&s, 0, 9).is_empty());
        let mut cache = MeasureNotes::default();
        assert_eq!(cache.get(&s, 1, 0, 0).len(), 3);
    }

    #[test]
    fn sustained_notes_stay_lit_for_their_real_length() {
        let s = song();
        let seq = build(&s, &BuildOptions::default());
        let at = |sec| {
            let mut v = sounding_positions(&seq, &s, 0, 0, sec);
            v.sort_unstable();
            v
        };
        assert_eq!(at(0.25), vec![(6, 3)]);
        // beat 3: the quarter on string 1 sounds, and the whole note (voice 2) is still ringing
        assert_eq!(at(1.25), vec![(1, 0), (6, 3)]);
        assert_eq!(at(1.75), vec![(2, 1), (6, 3)]);
        assert!(at(2.5).is_empty(), "after the measure");
    }

    #[test]
    fn transposed_playback_still_maps_to_the_written_fret() {
        let s = song();
        let seq = build(&s, &BuildOptions { transpose: 2, ..Default::default() });
        assert_eq!(sounding_positions(&seq, &s, 0, 2, 1.25).len(), 2);
        assert!(sounding_positions(&seq, &s, 0, 0, 1.25).is_empty(), "wrong transpose finds nothing rather than wrong frets");
    }
}
