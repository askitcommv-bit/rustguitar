//! Glue to the song model: tunings of tracks and the notes of a beat.

use crate::recognize::{Candidate, NamingOptions, name_frets};
use tg_model::{Beat, Track};

/// Open-string MIDI notes of a track, string 1 first.
///
/// `with_offset = false` names chords by shape, like Guitar Pro with a capo:
/// a G shape under a +2 offset is still called G. `true` names the sounding
/// pitch (that shape would be A), matching the notation staff.
pub fn track_tuning(track: &Track, with_offset: bool) -> Vec<u8> {
    let offset = if with_offset { track.offset as i16 } else { 0 };
    track.strings.iter().map(|s| (s.value as i16 + offset).clamp(0, 127) as u8).collect()
}

/// Fret per string (index 0 = string 1) of the notes in a beat, for
/// pre-filling the chord diagram. Both voices count (voice 1 wins if both
/// use a string), tied notes are included because they still sound, and
/// dead notes are skipped because they have no pitch.
pub fn beat_frets(beat: &Beat, string_count: usize) -> Vec<Option<u8>> {
    let mut frets = vec![None; string_count];
    for voice in &beat.voices {
        for note in &voice.notes {
            if note.effect.dead_note {
                continue;
            }
            let Some(slot) = (note.string as usize).checked_sub(1).and_then(|i| frets.get_mut(i)) else { continue };
            if slot.is_none() {
                *slot = Some(note.fret);
            }
        }
    }
    frets
}

/// The result of naming a beat: its frets and the candidate names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BeatChord {
    pub frets: Vec<Option<u8>>,
    pub candidates: Vec<Candidate>,
}

/// "Name the chord I played": the frets of `beat` and their names, with
/// `tuning` from [`track_tuning`].
pub fn name_beat(beat: &Beat, tuning: &[u8], opts: &NamingOptions) -> BeatChord {
    let frets = beat_frets(beat, tuning.len());
    let candidates = name_frets(&frets, tuning, opts);
    BeatChord { frets, candidates }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_model::{GuitarString, Note, Voice};

    fn track(offset: i8) -> Track {
        let mut t = Track::new("Guitar", 0, &tg_model::tuning::GUITAR_STANDARD);
        t.offset = offset;
        t
    }

    #[test]
    fn tuning_with_and_without_offset() {
        let t = track(2);
        assert_eq!(track_tuning(&t, false), [64, 59, 55, 50, 45, 40]);
        assert_eq!(track_tuning(&t, true), [66, 61, 57, 52, 47, 42]);
        let mut low = track(-24);
        low.strings = vec![GuitarString { value: 10 }];
        assert_eq!(track_tuning(&low, true), [0], "clamped, no underflow");
    }

    #[test]
    fn name_a_beat() {
        let mut beat = Beat::new(0);
        // C major x32010 split over two voices, plus a dead note and a note
        // on a string the track does not have.
        let mut v0 = Voice::rest(Default::default());
        v0.notes = vec![Note::new(5, 3), Note::new(4, 2), Note::new(2, 1)];
        let mut v1 = Voice::rest(Default::default());
        let mut dead = Note::new(6, 3);
        dead.effect.dead_note = true;
        let mut tied = Note::new(3, 0);
        tied.tied = true;
        v1.notes = vec![tied, Note::new(1, 0), dead, Note::new(9, 5), Note::new(0, 1), Note::new(2, 7)];
        beat.voices = [v0, v1];
        let t = track(0);
        let got = name_beat(&beat, &track_tuning(&t, false), &NamingOptions::default());
        assert_eq!(got.frets, [Some(0), Some(1), Some(0), Some(2), Some(3), None]);
        assert_eq!(got.candidates[0].spec.to_string(), "C");
        // With a capo-like offset of 2 the sounding chord is D.
        let t2 = track(2);
        let sounding = name_beat(&beat, &track_tuning(&t2, true), &NamingOptions::default());
        assert_eq!(sounding.candidates[0].spec.to_string(), "D");
        assert!(name_beat(&Beat::new(0), &track_tuning(&t, false), &NamingOptions::default()).candidates.is_empty());
    }
}
