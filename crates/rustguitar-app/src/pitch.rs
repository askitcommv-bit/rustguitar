//! Moving notes by staff position.
//!
//! A step is one line or space, spelled in the measure's key. Guitar parts
//! written an octave up are converted back to sounding pitch before the note
//! is placed. Drums move between kit pieces instead of semitones.

use tg_model::drums;
use tg_model::*;
use tg_render::notation;

/// A note as it was when a drag or an arrow key started, so each new
/// position is computed from the original and not from the last move.
#[derive(Clone, Debug)]
pub struct Held {
    pub at: BeatRef,
    pub voice: usize,
    pub string: u8,
    /// Sounding MIDI, or the drum's staff pitch.
    pub pitch: i32,
    pub drum_key: Option<u8>,
    pub key: i8,
    pub clef: Clef,
    pub shift: i32,
}

/// The notes of one voice, captured so a drag can put them back before
/// applying the next position.
#[derive(Clone, Debug)]
pub struct VoiceSnap {
    pub at: BeatRef,
    pub voice: usize,
    pub notes: Vec<Note>,
}

pub fn track_shift(track: &Track) -> i32 {
    notation::written_shift(track.strings.iter().map(|s| s.value).min().unwrap_or(60))
}

/// Sounding pitch of a staff step on a pitched track.
pub fn sounding_at(song: &Song, track: usize, measure: usize, step: i32) -> Option<i32> {
    if song.track_is_percussion(track) {
        return None;
    }
    let t = song.tracks.get(track)?;
    let m = t.measures.get(measure)?;
    Some(notation::pitch_at_step(step, m.clef, m.key_signature) - track_shift(t))
}

pub fn beat_has_notes(song: &Song, track: usize, measure: usize, beat: usize) -> bool {
    song.beat(BeatRef { track, measure, beat }).is_some_and(|b| b.voices.iter().any(|v| !v.notes.is_empty()))
}

/// Voice to edit when the click was not on a notehead: the caret's voice
/// when it has notes, otherwise the other one.
pub fn voice_with_notes(song: &Song, track: usize, measure: usize, beat: usize, prefer: usize) -> Option<usize> {
    let b = song.beat(BeatRef { track, measure, beat })?;
    let prefer = prefer.min(1);
    [prefer, 1 - prefer].into_iter().find(|&v| !b.voices[v].notes.is_empty())
}

pub fn string_has_note(song: &Song, track: usize, measure: usize, beat: usize, voice: usize, string: u8) -> bool {
    song.note(BeatRef { track, measure, beat }, voice.min(1), string).is_some()
}

/// The notehead drawn on `step`, preferring `prefer` when both voices have one.
pub fn note_on_step(song: &Song, track: usize, measure: usize, beat: usize, step: i32, prefer: usize) -> Option<(usize, u8)> {
    let beat = song.beat(BeatRef { track, measure, beat })?;
    let prefer = prefer.min(1);
    for voice in [prefer, 1 - prefer] {
        for n in &beat.voices[voice].notes {
            if written_step(song, track, measure, n) == Some(step) {
                return Some((voice, n.string));
            }
        }
    }
    None
}

/// A beat range is a group when it covers more than one beat. A measure
/// selection is always a group.
pub fn selection_moves_together(span: Span) -> bool {
    match span {
        Span::Beats { from, to, .. } => from != to,
        Span::Measures { .. } => true,
    }
}

pub fn span_contains(song: &Song, track: usize, measure: usize, beat: usize, span: Span) -> bool {
    match span {
        Span::Measures { first, last } => (first..=last).contains(&measure),
        Span::Beats { from, to, .. } => song
            .beat(BeatRef { track, measure, beat })
            .is_some_and(|b| (from..=to).contains(&b.start)),
    }
}

/// The notes Up/Down or a staff drag will move: the selection, the clicked
/// notehead, or every note of the beat.
pub fn active_targets(song: &Song, at: BeatRef, voice: usize, note_focus: Option<u8>, span: Option<Span>) -> Vec<Held> {
    if let Some(span) = span {
        return hold_span(song, at.track, span);
    }
    if let Some(string) = note_focus
        && let Some(h) = hold_one(song, at, voice, string)
    {
        return vec![h];
    }
    hold_beat(song, at, voice)
}

pub fn hold_one(song: &Song, at: BeatRef, voice: usize, string: u8) -> Option<Held> {
    let n = song.note(at, voice.min(1), string)?.clone();
    hold_note(song, at.track, at.measure, at.beat, voice.min(1), &n)
}

pub fn hold_beat(song: &Song, at: BeatRef, voice: usize) -> Vec<Held> {
    let voice = voice.min(1);
    let Some(notes) = song.beat(at).map(|b| b.voices[voice].notes.clone()) else { return Vec::new() };
    notes.iter().filter_map(|n| hold_note(song, at.track, at.measure, at.beat, voice, n)).collect()
}

pub fn hold_span(song: &Song, track: usize, span: Span) -> Vec<Held> {
    let mut out = Vec::new();
    let Some(track_m) = song.tracks.get(track) else { return out };
    match span {
        Span::Measures { first, last } => {
            let end = last.min(track_m.measures.len().saturating_sub(1));
            for (measure, m) in track_m.measures.iter().enumerate().take(end + 1).skip(first) {
                for (beat, b) in m.beats.iter().enumerate() {
                    for (voice, v) in b.voices.iter().enumerate() {
                        for n in &v.notes {
                            if let Some(h) = hold_note(song, track, measure, beat, voice, n) {
                                out.push(h);
                            }
                        }
                    }
                }
            }
        }
        Span::Beats { voice, from, to } => {
            let voice = voice.min(1);
            for (measure, m) in track_m.measures.iter().enumerate() {
                for (beat, b) in m.beats.iter().enumerate() {
                    if !(from..=to).contains(&b.start) {
                        continue;
                    }
                    for n in &b.voices[voice].notes {
                        if let Some(h) = hold_note(song, track, measure, beat, voice, n) {
                            out.push(h);
                        }
                    }
                }
            }
        }
    }
    out
}

pub fn snaps(song: &Song, held: &[Held]) -> Vec<VoiceSnap> {
    let mut out = Vec::new();
    for h in held {
        if out.iter().any(|s: &VoiceSnap| s.at == h.at && s.voice == h.voice) {
            continue;
        }
        if let Some(notes) = song.beat(h.at).and_then(|b| b.voices.get(h.voice)).map(|v| v.notes.clone()) {
            out.push(VoiceSnap { at: h.at, voice: h.voice, notes });
        }
    }
    out
}

pub fn restore(song: &mut Song, snaps: &[VoiceSnap]) {
    for s in snaps {
        if let Some(v) = song.beat_mut(s.at).and_then(|b| b.voices.get_mut(s.voice)) {
            v.notes = s.notes.clone();
        }
    }
}

/// Where a drag puts the notes. `follow` makes the one grabbed note sit on
/// `step`; a chord or a selection moves by the number of steps since `origin`.
/// Back on the step the drag started, nothing changes, so an accidental
/// survives a drag that returns home.
pub fn placements(held: &[Held], origin: i32, step: i32, follow: bool) -> Vec<PitchPlacement> {
    if follow && held.len() == 1 {
        if step == origin {
            return Vec::new();
        }
        return held[0].at_step(step).into_iter().collect();
    }
    let delta = step - origin;
    if delta == 0 {
        return Vec::new();
    }
    held.iter().filter_map(|h| h.shifted(delta)).collect()
}

/// Up or down by arrow key. Drums jump to the next kit piece in that
/// direction, and a drum chord keeps that same staff distance.
pub fn arrow_moves(held: &[Held], steps: i32) -> Vec<PitchPlacement> {
    if steps == 0 || held.is_empty() {
        return Vec::new();
    }
    if held.iter().all(|h| h.drum_key.is_some()) {
        let extreme = if steps > 0 { held.iter().max_by_key(|h| h.pitch) } else { held.iter().min_by_key(|h| h.pitch) };
        let Some(delta) = extreme.and_then(|h| drum_delta(h, steps)) else { return Vec::new() };
        return held.iter().filter_map(|h| h.shifted(delta)).collect();
    }
    held.iter().filter_map(|h| h.shifted(steps)).collect()
}

fn written_step(song: &Song, track: usize, measure: usize, n: &Note) -> Option<i32> {
    let t = song.tracks.get(track)?;
    let m = t.measures.get(measure)?;
    let written = if song.track_is_percussion(track) { drums::piece(n.fret).staff_pitch } else { t.note_pitch(n) + track_shift(t) };
    Some(notation::staff_step_of(written, m.clef, m.key_signature))
}

fn hold_note(song: &Song, track: usize, measure: usize, beat: usize, voice: usize, n: &Note) -> Option<Held> {
    let t = song.tracks.get(track)?;
    let m = t.measures.get(measure)?;
    let drum = song.track_is_percussion(track);
    let (pitch, drum_key) = if drum { (drums::piece(n.fret).staff_pitch, Some(n.fret)) } else { (t.note_pitch(n), None) };
    Some(Held {
        at: BeatRef { track, measure, beat },
        voice,
        string: n.string,
        pitch,
        drum_key,
        key: m.key_signature,
        clef: m.clef,
        shift: if drum { 0 } else { track_shift(t) },
    })
}

fn drum_delta(h: &Held, direction: i32) -> Option<i32> {
    let pitches = drums::staff_pitches();
    let next = if direction > 0 {
        pitches.iter().copied().find(|&p| p > h.pitch)
    } else {
        pitches.iter().copied().rev().find(|&p| p < h.pitch)
    }?;
    let from = notation::staff_step_of(h.pitch, h.clef, h.key);
    let to = notation::staff_step_of(next, h.clef, h.key);
    let d = to - from;
    (d != 0).then_some(d)
}

impl Held {
    fn placement(&self, pitch: i32, drum: Option<u8>) -> PitchPlacement {
        PitchPlacement { at: self.at, voice: self.voice, string: self.string, pitch, drum }
    }

    /// The line or space under the pointer.
    fn at_step(&self, step: i32) -> Option<PitchPlacement> {
        if self.drum_key.is_some() {
            let key = drums::key_at(drums::pitch_on_step(step))?;
            if Some(key) == self.drum_key {
                return None;
            }
            return Some(self.placement(drums::piece(key).staff_pitch, Some(key)));
        }
        let sounding = notation::pitch_at_step(step, self.clef, self.key) - self.shift;
        if sounding == self.pitch {
            return None;
        }
        Some(self.placement(sounding, None))
    }

    fn shifted(&self, steps: i32) -> Option<PitchPlacement> {
        if steps == 0 {
            return None;
        }
        if let Some(key) = self.drum_key {
            let written = notation::shift_diatonic(self.pitch, self.key, steps);
            let new_key = drums::key_at(written)?;
            if new_key == key {
                return None;
            }
            return Some(self.placement(drums::piece(new_key).staff_pitch, Some(new_key)));
        }
        let sounding = notation::shift_diatonic(self.pitch + self.shift, self.key, steps) - self.shift;
        if sounding == self.pitch {
            return None;
        }
        Some(self.placement(sounding, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song_with(frets: &[(u8, u8)]) -> Song {
        let mut song = Song::new_default();
        let at = BeatRef { track: 0, measure: 0, beat: 0 };
        for &(string, fret) in frets {
            song.set_note(at, 0, string, fret);
        }
        song
    }

    #[test]
    fn a_third_moves_up_one_staff_step() {
        // Open high E (64) and the B under it (59): up one letter is F and C.
        let mut song = song_with(&[(1, 0), (2, 0)]);
        let at = BeatRef { track: 0, measure: 0, beat: 0 };
        let held = hold_beat(&song, at, 0);
        let moves = arrow_moves(&held, 1);
        let landed = song.place_pitches(&moves);
        assert_eq!(landed, vec![Some((1, 1)), Some((2, 1))]);
        assert_eq!(song.tracks[0].note_pitch(song.note(at, 0, 1).unwrap()), 65);
        assert_eq!(song.tracks[0].note_pitch(song.note(at, 0, 2).unwrap()), 60);
    }

    #[test]
    fn dragging_back_to_the_start_keeps_the_accidental() {
        // F# on the high E string. The F line in C major is F natural, so a
        // drag that returns there must not respell the note.
        let song = song_with(&[(1, 2)]);
        let at = BeatRef { track: 0, measure: 0, beat: 0 };
        let held = hold_one(&song, at, 0, 1).unwrap();
        assert_eq!(held.pitch, 66);
        let origin = notation::staff_step_of(held.pitch + held.shift, held.clef, held.key);
        assert!(placements(std::slice::from_ref(&held), origin, origin, true).is_empty());
        let up = placements(std::slice::from_ref(&held), origin, origin + 1, true);
        assert_eq!(up[0].pitch, 67);
    }

    #[test]
    fn an_empty_staff_step_is_the_written_pitch_minus_the_octave() {
        // Top space of the treble staff is the guitar's open high E.
        let song = Song::new_default();
        assert_eq!(sounding_at(&song, 0, 0, 7), Some(64));
        assert_eq!(sounding_at(&song, 0, 0, 0), Some(52));
    }
}
