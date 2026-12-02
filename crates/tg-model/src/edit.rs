//! Editing operations on a song (the "measure manager" of TuxGuitar).
//!
//! All operations keep measures consistent: in every voice, beats follow
//! each other without gaps or overlaps and exactly fill the measure. When a
//! duration grows, the overflowing beats move to the next measure (creating
//! one at the end of the song if needed); when it shrinks, the gap is filled
//! with rests. TuxGuitar's version could leave voices overlapping after
//! edits in the second voice, and silently dropped beats that overflowed
//! the last measure.

use crate::song::{Beat, Measure, Note, Song, Voice};
use crate::time::{Duration, Tick};

/// Address of a beat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BeatRef {
    pub track: usize,
    pub measure: usize,
    pub beat: usize,
}

/// Beat-level attributes that travel with a voice-0 entry when re-timing.
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    voice: Voice,
    attrs: Option<BeatAttrs>,
}

#[derive(Clone, Debug, PartialEq)]
struct BeatAttrs {
    stroke: crate::song::Stroke,
    pick_stroke: crate::song::PickStroke,
    chord: Option<crate::song::Chord>,
    text: Option<String>,
}

impl BeatAttrs {
    fn of(b: &Beat) -> Option<BeatAttrs> {
        let a = BeatAttrs { stroke: b.stroke, pick_stroke: b.pick_stroke, chord: b.chord.clone(), text: b.text.clone() };
        if a.chord.is_none() && a.text.is_none() && a.stroke == Default::default() && a.pick_stroke == Default::default() {
            None
        } else {
            Some(a)
        }
    }
}

/// Split a measure into one sequential entry list per voice.
fn decompose(m: &Measure) -> [Vec<Entry>; 2] {
    let mut out: [Vec<Entry>; 2] = [Vec::new(), Vec::new()];
    for b in &m.beats {
        let attrs = BeatAttrs::of(b);
        let mut attrs_used = false;
        for (v, list) in out.iter_mut().enumerate() {
            if !b.voices[v].empty {
                let a = if !attrs_used { attrs.clone() } else { None };
                attrs_used |= a.is_some();
                list.push(Entry { voice: b.voices[v].clone(), attrs: a });
            }
        }
    }
    out
}

/// Split an entry into pieces filling `fit` ticks and the remainder; notes in
/// every piece after the first are tied to the previous one.
fn split_entry(e: Entry, fit: Tick) -> (Vec<Entry>, Vec<Entry>) {
    let total = e.voice.duration.ticks();
    let piece = |d: Duration, first: bool, attrs: Option<BeatAttrs>| {
        let mut voice = e.voice.clone();
        voice.duration = d;
        if !first {
            for n in &mut voice.notes {
                n.tied = true;
                n.effect = Default::default();
            }
        }
        Entry { voice, attrs }
    };
    let mut head = Vec::new();
    for (i, d) in Duration::split(fit).into_iter().enumerate() {
        head.push(piece(d, i == 0, if i == 0 { e.attrs.clone() } else { None }));
    }
    let tail = Duration::split(total - fit).into_iter().map(|d| piece(d, false, None)).collect();
    (head, tail)
}

/// Rebuild beats from per-voice lists laid out sequentially from `start`.
/// Returns the entries of each voice that did not fit in `length`.
fn compose(m: &mut Measure, start: Tick, length: Tick, voices: [Vec<Entry>; 2]) -> [Vec<Entry>; 2] {
    let mut overflow: [Vec<Entry>; 2] = [Vec::new(), Vec::new()];
    let mut placed: Vec<(Tick, usize, Entry)> = Vec::new();
    for (v, list) in voices.into_iter().enumerate() {
        let mut pos = start;
        let mut iter = list.into_iter();
        for e in iter.by_ref() {
            let len = e.voice.duration.ticks();
            if pos + len > start + length {
                if pos == start {
                    // Longer than a whole measure: it can never fit by moving,
                    // so split it at the barline and tie the continuation
                    // (otherwise it would be pushed forward forever).
                    let (head, tail) = split_entry(e, length);
                    let mut p = pos;
                    for h in head {
                        let l = h.voice.duration.ticks();
                        placed.push((p, v, h));
                        p += l;
                    }
                    pos = p;
                    overflow[v].extend(tail);
                } else {
                    overflow[v].push(e);
                }
                break;
            }
            placed.push((pos, v, e));
            pos += len;
        }
        overflow[v].extend(iter);
        // fill the remainder of a used voice with rests
        let used = pos > start || v == 0;
        if used && pos < start + length {
            for d in Duration::split(start + length - pos) {
                placed.push((pos, v, Entry { voice: Voice::rest(d), attrs: None }));
                pos += d.ticks();
            }
        }
    }
    placed.sort_by_key(|p| (p.0, p.1));
    let mut beats: Vec<Beat> = Vec::new();
    for (pos, v, e) in placed {
        if beats.last().map(|b| b.start != pos).unwrap_or(true) {
            beats.push(Beat::new(pos));
        }
        let b = beats.last_mut().expect("just pushed");
        b.voices[v] = e.voice;
        if let Some(a) = e.attrs {
            b.stroke = a.stroke;
            b.pick_stroke = a.pick_stroke;
            b.chord = a.chord;
            b.text = a.text;
        }
    }
    m.beats = beats;
    overflow
}

impl Song {
    /// Re-time every voice of a measure sequentially, pushing overflow into
    /// the following measures (appending measures at the end if needed).
    pub fn fix_measure(&mut self, track: usize, measure: usize) {
        self.reflow(track, measure, None);
    }

    /// Lay out `first` (or the measure's current content) into `measure`
    /// and carry overflow forward.
    fn reflow(&mut self, track: usize, measure: usize, first: Option<[Vec<Entry>; 2]>) {
        let mut first = first;
        let mut mi = measure;
        let mut carry: [Vec<Entry>; 2] = [Vec::new(), Vec::new()];
        let mut guard = 0;
        loop {
            if mi >= self.headers.len() {
                if carry.iter().all(|c| c.is_empty()) {
                    break;
                }
                self.push_measure();
            }
            let (start, length) = (self.headers[mi].start, self.headers[mi].length());
            let m = &mut self.tracks[track].measures[mi];
            let mut voices = first.take().unwrap_or_else(|| decompose(m));
            for v in 0..2 {
                if !carry[v].is_empty() {
                    // carried beats go first; drop trailing rests of this measure that they replace
                    let mut new = std::mem::take(&mut carry[v]);
                    let carried: Tick = new.iter().map(|e| e.voice.duration.ticks()).sum();
                    let mut freed = 0;
                    while let Some(last) = voices[v].last() {
                        let content: Tick = voices[v].iter().map(|e| e.voice.duration.ticks()).sum();
                        if content + carried <= length || !last.voice.is_rest() || freed >= carried {
                            break;
                        }
                        freed += last.voice.duration.ticks();
                        voices[v].pop();
                    }
                    new.append(&mut voices[v]);
                    voices[v] = new;
                }
            }
            carry = compose(m, start, length, voices);
            // Pure rests overflowing are simply discarded.
            for c in &mut carry {
                if c.iter().all(|e| e.voice.is_rest()) {
                    c.clear();
                }
            }
            guard += 1;
            if carry.iter().all(|c| c.is_empty()) || guard > 10_000 {
                break;
            }
            mi += 1;
        }
    }

    pub fn beat(&self, r: BeatRef) -> Option<&Beat> {
        self.tracks.get(r.track)?.measures.get(r.measure)?.beats.get(r.beat)
    }

    pub fn beat_mut(&mut self, r: BeatRef) -> Option<&mut Beat> {
        self.tracks.get_mut(r.track)?.measures.get_mut(r.measure)?.beats.get_mut(r.beat)
    }

    /// Put `fret` on `string` in the given voice (replacing any note on that
    /// string). A rest becomes a note; an empty voice gets the beat's length.
    pub fn set_note(&mut self, r: BeatRef, voice: usize, string: u8, fret: u8) -> bool {
        let max_fret = self.tracks.get(r.track).map(|t| t.max_fret).unwrap_or(29);
        let strings = self.tracks.get(r.track).map(|t| t.strings.len()).unwrap_or(0) as u8;
        let percussion = self.track_is_percussion(r.track);
        if string == 0 || string > strings || (!percussion && fret > max_fret) || fret > 127 {
            return false;
        }
        let needs_fix;
        {
            let Some(b) = self.beat_mut(r) else { return false };
            let len = b.length();
            let v = &mut b.voices[voice.min(1)];
            needs_fix = v.empty;
            if v.empty {
                v.empty = false;
                v.duration = Duration::from_ticks(len).unwrap_or_default();
            }
            match v.note_on_string_mut(string) {
                Some(n) => {
                    n.fret = fret;
                    n.tied = false;
                }
                None => {
                    let velocity = v.notes.first().map(|n| n.velocity).unwrap_or(crate::velocity::DEFAULT);
                    v.notes.push(Note { velocity, ..Note::new(string, fret) });
                    v.notes.sort_by_key(|n| n.string);
                }
            }
        }
        if needs_fix {
            self.fix_measure(r.track, r.measure);
        }
        true
    }

    /// Remove the note on `string`. Returns the removed note.
    pub fn remove_note(&mut self, r: BeatRef, voice: usize, string: u8) -> Option<Note> {
        let b = self.beat_mut(r)?;
        let v = &mut b.voices[voice.min(1)];
        let i = v.notes.iter().position(|n| n.string == string)?;
        Some(v.notes.remove(i))
    }

    /// Change the duration of one voice of a beat and re-time the measure.
    pub fn set_duration(&mut self, r: BeatRef, voice: usize, duration: Duration) -> bool {
        let Some(b) = self.beat_mut(r) else { return false };
        let v = &mut b.voices[voice.min(1)];
        if v.empty {
            v.empty = false;
        }
        if v.duration == duration {
            return false;
        }
        v.duration = duration;
        self.fix_measure(r.track, r.measure);
        true
    }

    /// Insert a rest before beat `r` in `voice` (same duration as that beat's voice).
    pub fn insert_beat(&mut self, r: BeatRef, voice: usize) -> bool {
        let voice = voice.min(1);
        let Some(m) = self.tracks.get_mut(r.track).and_then(|t| t.measures.get_mut(r.measure)) else { return false };
        let mut voices = decompose(m);
        let before = m.beats.get(r.beat).map(|b| b.start);
        let dur = m.beats.get(r.beat).map(|b| b.voices[voice].duration).unwrap_or_default();
        // index of the entry in this voice that starts at or after the beat
        let mut pos = self.headers[r.measure].start;
        let mut idx = voices[voice].len();
        for (i, e) in voices[voice].iter().enumerate() {
            if Some(pos) >= before {
                idx = i;
                break;
            }
            pos += e.voice.duration.ticks();
        }
        voices[voice].insert(idx, Entry { voice: Voice::rest(dur), attrs: None });
        self.reflow(r.track, r.measure, Some(voices));
        true
    }

    /// Delete beat `r` in `voice`; following beats move earlier and the end
    /// of the measure is filled with rests.
    pub fn delete_beat(&mut self, r: BeatRef, voice: usize) -> bool {
        let voice = voice.min(1);
        let Some(m) = self.tracks.get_mut(r.track).and_then(|t| t.measures.get_mut(r.measure)) else { return false };
        let Some(target) = m.beats.get(r.beat).map(|b| b.start) else { return false };
        if m.beats[r.beat].voices[voice].empty {
            return false;
        }
        let mut voices = decompose(m);
        let mut pos = self.headers[r.measure].start;
        let mut remove = None;
        for (i, e) in voices[voice].iter().enumerate() {
            if pos == target {
                remove = Some(i);
                break;
            }
            pos += e.voice.duration.ticks();
        }
        let Some(i) = remove else { return false };
        voices[voice].remove(i);
        self.reflow(r.track, r.measure, Some(voices));
        true
    }

    /// Clear a voice of a beat to a rest of the same length.
    pub fn clear_beat(&mut self, r: BeatRef, voice: usize) {
        if let Some(b) = self.beat_mut(r) {
            let v = &mut b.voices[voice.min(1)];
            if !v.empty {
                v.notes.clear();
            }
        }
    }

    /// Find the note at a beat/voice/string.
    pub fn note(&self, r: BeatRef, voice: usize, string: u8) -> Option<&Note> {
        self.beat(r)?.voices.get(voice)?.note_on_string(string)
    }

    pub fn note_mut(&mut self, r: BeatRef, voice: usize, string: u8) -> Option<&mut Note> {
        self.beat_mut(r)?.voices.get_mut(voice)?.note_on_string_mut(string)
    }

    /// Change a measure's time signature from `measure` to the next change
    /// (or the end) and re-fit the affected measures in every track.
    pub fn set_time_signature(&mut self, measure: usize, ts: crate::time::TimeSignature, to_end: bool) {
        let n = self.headers.len();
        if measure >= n {
            return;
        }
        let old = self.headers[measure].time_signature;
        let mut last = measure;
        for i in measure..n {
            if i > measure && (!to_end || self.headers[i].time_signature != old) {
                break;
            }
            self.headers[i].time_signature = ts;
            last = i;
        }
        self.update_starts();
        for t in 0..self.tracks.len() {
            for m in measure..=last.min(self.headers.len() - 1) {
                // beats that no longer start inside the measure flow to the next
                self.fix_measure(t, m);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::*;

    fn r(beat: usize) -> BeatRef {
        BeatRef { track: 0, measure: 0, beat }
    }

    fn quarters(song: &mut Song) {
        let m = &mut song.tracks[0].measures[0];
        m.beats.clear();
        for i in 0..4 {
            m.beats.push(Beat::rest(i * QUARTER, Duration::new(NoteValue::Quarter)));
        }
    }

    fn assert_consistent(song: &Song) {
        for t in &song.tracks {
            for (mi, m) in t.measures.iter().enumerate() {
                let h = &song.headers[mi];
                for v in 0..2 {
                    let mut pos = h.start;
                    let mut used = false;
                    for b in &m.beats {
                        if b.voices[v].empty {
                            continue;
                        }
                        used = true;
                        assert_eq!(b.start, pos, "measure {mi} voice {v} has a gap/overlap");
                        pos += b.voices[v].duration.ticks();
                    }
                    if used {
                        assert_eq!(pos, h.end(), "measure {mi} voice {v} not filled");
                    }
                }
            }
        }
    }

    #[test]
    fn new_song_measure_is_filled() {
        let song = Song::new_default();
        assert_consistent(&song);
        assert_eq!(song.tracks[0].measures[0].beats.len(), 1);
    }

    #[test]
    fn set_note_turns_rest_into_note() {
        let mut song = Song::new_default();
        quarters(&mut song);
        assert!(song.set_note(r(1), 0, 2, 5));
        assert_eq!(song.note(r(1), 0, 2).unwrap().fret, 5);
        assert!(!song.set_note(r(1), 0, 9, 5), "string out of range");
        assert!(!song.set_note(r(1), 0, 1, 99), "fret out of range");
    }

    #[test]
    fn longer_duration_overflows_into_new_measure() {
        let mut song = Song::new_default();
        quarters(&mut song);
        song.set_note(r(3), 0, 1, 7);
        song.set_duration(r(0), 0, Duration::new(NoteValue::Half));
        assert_consistent(&song);
        assert_eq!(song.measure_count(), 2, "last note pushed to a new measure");
        let m1 = &song.tracks[0].measures[1];
        assert_eq!(m1.beats[0].voices[0].notes[0].fret, 7);
    }

    #[test]
    fn shorter_duration_fills_with_rests() {
        let mut song = Song::new_default();
        quarters(&mut song);
        song.set_duration(r(0), 0, Duration::new(NoteValue::Eighth));
        assert_consistent(&song);
        assert_eq!(song.measure_count(), 1);
    }

    #[test]
    fn note_longer_than_measure_is_split_and_tied() {
        let mut song = Song::new_default();
        quarters(&mut song);
        song.set_note(r(0), 0, 1, 5);
        song.set_duration(r(0), 0, Duration::new(NoteValue::Whole).with_dots(true, false));
        assert_consistent(&song);
        assert_eq!(song.measure_count(), 2);
        let next = &song.tracks[0].measures[1].beats[0].voices[0];
        assert!(next.notes[0].tied && next.notes[0].fret == 5);
        assert_eq!(next.duration.ticks(), NoteValue::Half.ticks());
    }

    #[test]
    fn insert_and_delete_beats() {
        let mut song = Song::new_default();
        quarters(&mut song);
        song.set_note(r(0), 0, 1, 1);
        song.insert_beat(r(0), 0);
        assert_consistent(&song);
        assert_eq!(song.tracks[0].measures[0].beats[1].voices[0].notes[0].fret, 1);
        song.delete_beat(r(0), 0);
        assert_consistent(&song);
        assert_eq!(song.tracks[0].measures[0].beats[0].voices[0].notes[0].fret, 1);
    }

    #[test]
    fn second_voice_is_independent() {
        let mut song = Song::new_default();
        quarters(&mut song);
        song.set_note(r(0), 1, 6, 0);
        assert_consistent(&song);
        song.set_duration(r(0), 1, Duration::new(NoteValue::Half));
        assert_consistent(&song);
        let m = &song.tracks[0].measures[0];
        assert_eq!(m.beats.iter().filter(|b| !b.voices[1].empty).count(), 2);
        assert_eq!(m.beats.iter().filter(|b| !b.voices[0].empty).count(), 4);
    }

    #[test]
    fn time_signature_change_refits() {
        let mut song = Song::new_default();
        quarters(&mut song);
        for i in 0..4 {
            song.set_note(r(i), 0, 1, i as u8);
        }
        song.set_time_signature(0, TimeSignature::new(3, NoteValue::Quarter), true);
        assert_consistent(&song);
        assert_eq!(song.measure_count(), 2);
        assert_eq!(song.tracks[0].measures[1].beats[0].voices[0].notes[0].fret, 3);
    }
}
