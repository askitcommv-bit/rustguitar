//! Editing operations on a song (the "measure manager" of TuxGuitar).
//!
//! All operations keep measures consistent: in every voice, beats follow
//! each other without gaps or overlaps and exactly fill the measure. When a
//! duration grows, the overflowing beats move to the next measure (creating
//! one at the end of the song if needed); when it shrinks, the gap is filled
//! with rests. TuxGuitar's version could leave voices overlapping after
//! edits in the second voice, and silently dropped beats that overflowed
//! the last measure.

use crate::drums;
use crate::song::{Beat, Chord, Measure, Note, Song, Track, Voice};
use crate::time::{Duration, Tick};

/// One note to move onto a new sounding pitch, or a new drum key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PitchPlacement {
    pub at: BeatRef,
    pub voice: usize,
    /// String the note is on now.
    pub string: u8,
    /// Sounding pitch, or the drum's staff pitch (used to order a chord).
    pub pitch: i32,
    /// New kit key. `None` on a pitched track.
    pub drum: Option<u8>,
}

fn place_key(m: &PitchPlacement) -> (usize, usize, usize, usize) {
    (m.at.track, m.at.measure, m.at.beat, m.voice.min(1))
}

/// Address of a beat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BeatRef {
    pub track: usize,
    pub measure: usize,
    pub beat: usize,
}

/// Beat-level attributes that travel with a voice-0 entry when re-timing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub(crate) voice: Voice,
    pub(crate) attrs: Option<BeatAttrs>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BeatAttrs {
    pub(crate) stroke: crate::song::Stroke,
    pub(crate) pick_stroke: crate::song::PickStroke,
    pub(crate) chord: Option<crate::song::Chord>,
    pub(crate) text: Option<String>,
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

    /// Move notes onto new pitches. Notes that share a beat and voice are
    /// placed together so two of them don't land on one string: each stays
    /// on its own string when that string can play the new pitch. A note no
    /// string can play is left where it was. Ties are cleared only on notes
    /// that actually move. The result lines up with `moves`; `None` means
    /// that note did not move.
    pub fn place_pitches(&mut self, moves: &[PitchPlacement]) -> Vec<Option<(u8, u8)>> {
        let mut landed = vec![None; moves.len()];
        if moves.is_empty() {
            return landed;
        }
        let mut order: Vec<usize> = (0..moves.len()).collect();
        order.sort_by(|&a, &b| {
            let ka = (moves[a].at.track, moves[a].at.measure, moves[a].at.beat, moves[a].voice);
            let kb = (moves[b].at.track, moves[b].at.measure, moves[b].at.beat, moves[b].voice);
            ka.cmp(&kb).then(moves[b].pitch.cmp(&moves[a].pitch))
        });
        let mut i = 0;
        while i < order.len() {
            let start = i;
            let key = place_key(&moves[order[i]]);
            i += 1;
            while i < order.len() && place_key(&moves[order[i]]) == key {
                i += 1;
            }
            self.place_pitch_group(&order[start..i], moves, &mut landed);
        }
        landed
    }

    fn place_pitch_group(&mut self, idxs: &[usize], moves: &[PitchPlacement], landed: &mut [Option<(u8, u8)>]) {
        let first = moves[idxs[0]];
        let voice_i = first.voice.min(1);
        let Some(originals) = self.beat(first.at).and_then(|b| b.voices.get(voice_i)).map(|v| v.notes.clone()) else {
            return;
        };
        let moving: Vec<u8> = idxs.iter().map(|&i| moves[i].string).collect();
        let mut occupied: Vec<u8> = originals.iter().map(|n| n.string).filter(|s| !moving.contains(s)).collect();
        let mut assigned: Vec<(usize, u8, u8, u8)> = Vec::new();
        for &i in idxs {
            let m = moves[i];
            if assigned.iter().any(|(_, from, _, _)| *from == m.string) {
                continue;
            }
            let Some(note) = originals.iter().find(|n| n.string == m.string) else { continue };
            let place = if let Some(key) = m.drum {
                let taken = originals.iter().any(|n| n.fret == key && !moving.contains(&n.string))
                    || assigned.iter().any(|(_, _, _, fret)| *fret == key);
                if taken {
                    None
                } else {
                    let strings = self.tracks.get(m.at.track).map(|t| t.strings.len()).unwrap_or(0) as u8;
                    let string = if !occupied.contains(&m.string) && (1..=strings).contains(&m.string) {
                        Some(m.string)
                    } else {
                        drums::free_string(key, strings, &occupied)
                    };
                    string.map(|s| (s, key))
                }
            } else {
                self.tracks.get(m.at.track).and_then(|t| t.position_for_pitch(m.pitch, m.string, &occupied))
            };
            let Some((to, fret)) = place else { continue };
            if note.string == to && note.fret == fret {
                continue;
            }
            occupied.push(to);
            assigned.push((i, m.string, to, fret));
        }
        if assigned.is_empty() {
            return;
        }
        let Some(v) = self.beat_mut(first.at).and_then(|b| b.voices.get_mut(voice_i)) else { return };
        let mut notes: Vec<Note> =
            originals.iter().filter(|n| !assigned.iter().any(|(_, from, _, _)| n.string == *from)).cloned().collect();
        for &(i, from, to, fret) in &assigned {
            if let Some(mut n) = originals.iter().find(|n| n.string == from).cloned() {
                n.string = to;
                n.fret = fret;
                n.tied = false;
                notes.push(n);
                landed[i] = Some((to, fret));
            }
        }
        notes.sort_by_key(|n| n.string);
        v.notes = notes;
    }

    /// The track's tuning is already the new one. Rewrite its notes (and
    /// chord diagrams) so each keeps the sounding pitch it had on `old`.
    /// A pitch the new neck cannot play stays on its string when that string
    /// still exists, and is dropped when it does not. Ties are cleared only
    /// on notes that move.
    pub fn transpose_to_tuning(&mut self, track: usize, old: &Track) {
        let Some(new) = self.tracks.get(track) else { return };
        let strings = new.strings.clone();
        let offset = new.offset;
        let max_fret = new.max_fret;
        let neck = Track { strings, offset, max_fret, ..Track::new("", 0, &[]) };
        let measures = old.measures.len().min(self.tracks[track].measures.len());
        for mi in 0..measures {
            let beats = old.measures[mi].beats.len().min(self.tracks[track].measures[mi].beats.len());
            for bi in 0..beats {
                for voice in 0..crate::song::MAX_VOICES {
                    let notes = retarget_notes(old, &neck, &old.measures[mi].beats[bi].voices[voice].notes);
                    self.tracks[track].measures[mi].beats[bi].voices[voice].notes = notes;
                }
                if let Some(chord) = old.measures[mi].beats[bi].chord.clone() {
                    self.tracks[track].measures[mi].beats[bi].chord = Some(retarget_chord(old, &neck, &chord));
                }
            }
        }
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
        for (i, header) in self.headers.iter_mut().enumerate().skip(measure) {
            if i > measure && (!to_end || header.time_signature != old) {
                break;
            }
            header.time_signature = ts;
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

// ------------------------------------------------------------ range editing

/// A span of one track, as covered by a selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    /// The entries of one voice whose start lies in `from..=to` (absolute
    /// ticks); may span several measures.
    Beats { voice: usize, from: Tick, to: Tick },
    /// Whole measures `first..=last`, all voices.
    Measures { first: usize, last: usize },
}

/// Copied content, independent of the track and position it came from.
///
/// A beat clip pastes by insertion (following beats move later, measures
/// are appended as needed). A measure clip pastes by replacing whole
/// measures of the target track, appending measures past the end of the
/// song; measure headers (time signature, tempo, repeats) are shared by all
/// tracks and are not overwritten.
#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    Beats(BeatClip),
    Measures(MeasureClip),
}

#[derive(Clone, Debug, PartialEq)]
pub struct BeatClip {
    pub(crate) entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeasureClip {
    pub(crate) measures: Vec<ClipMeasure>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ClipMeasure {
    pub(crate) header: crate::song::MeasureHeader,
    pub(crate) voices: [Vec<Entry>; 2],
}

/// How measures in a clip are pasted (TuxGuitar Paste-Special modes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PasteMode {
    /// Overwrite existing measures from the caret (appending past the song end).
    #[default]
    Replace,
    /// Insert new measures before the caret across all tracks so nothing is overwritten.
    Insert,
}

/// Options for [`Song::paste_clip_with`] (Paste Special).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasteOptions {
    pub mode: PasteMode,
    /// Copy shared measure headers (time signature, tempo, repeats, markers).
    pub copy_headers: bool,
    /// Repeat the pasted content this many times (clamped to 1..=64).
    pub repeat_count: usize,
}

impl Default for PasteOptions {
    fn default() -> Self {
        PasteOptions { mode: PasteMode::Replace, copy_headers: false, repeat_count: 1 }
    }
}

impl Clip {
    /// Number of beats (beat clip) or measures (measure clip).
    pub fn len(&self) -> usize {
        match self {
            Clip::Beats(c) => c.entries.len(),
            Clip::Measures(c) => c.measures.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Encode this clip as self-contained text for the system clipboard.
    pub fn encode_text(&self) -> String {
        crate::clip_codec::encode_clip(self)
    }

    /// Decode a clip previously produced by [`Clip::encode_text`].
    pub fn decode_text(text: &str) -> Option<Clip> {
        crate::clip_codec::decode_clip(text)
    }

    /// Pasted content never starts tied to whatever precedes the paste point.
    fn untie_start(entries: &mut [Entry]) {
        if let Some(first) = entries.first_mut() {
            for n in &mut first.voice.notes {
                n.tied = false;
            }
        }
    }
}

/// Drop notes on strings the target track does not have (a voice left
/// without notes becomes a rest).
fn fit_strings(entries: &mut [Entry], strings: u8) {
    for e in entries {
        e.voice.notes.retain(|n| n.string >= 1 && n.string <= strings);
    }
}

/// Entries of a decomposed voice paired with their absolute start.
fn with_starts(list: &[Entry], start: Tick) -> impl Iterator<Item = (Tick, &Entry)> {
    list.iter().scan(start, |pos, e| {
        let at = *pos;
        *pos += e.voice.duration.ticks();
        Some((at, e))
    })
}

impl Song {
    /// Measures overlapping the tick span `from..=to`.
    fn measures_spanning(&self, from: Tick, to: Tick) -> std::ops::RangeInclusive<usize> {
        let first = self.header_index_at(from).unwrap_or(0);
        let last = self.header_index_at(to).unwrap_or(0);
        first..=last.max(first)
    }

    /// Copy a range of one track. `None` if it covers nothing.
    pub fn copy_range(&self, track: usize, span: Span) -> Option<Clip> {
        let t = self.tracks.get(track)?;
        match span {
            Span::Beats { voice, from, to } => {
                let voice = voice.min(1);
                let mut entries = Vec::new();
                for mi in self.measures_spanning(from, to) {
                    let voices = decompose(t.measures.get(mi)?);
                    let start = self.headers[mi].start;
                    entries.extend(with_starts(&voices[voice], start).filter(|(at, _)| (from..=to).contains(at)).map(|(_, e)| e.clone()));
                }
                (!entries.is_empty()).then_some(Clip::Beats(BeatClip { entries }))
            }
            Span::Measures { first, last } => {
                let last = last.min(self.headers.len().checked_sub(1)?);
                let measures: Vec<ClipMeasure> = (first..=last)
                    .map(|mi| {
                        let mut header = self.headers[mi].clone();
                        header.start = 0;
                        ClipMeasure { header, voices: decompose(&t.measures[mi]) }
                    })
                    .collect();
                (!measures.is_empty()).then_some(Clip::Measures(MeasureClip { measures }))
            }
        }
    }

    /// Delete a range of one track. Deleted beats close up (later beats in
    /// the same measure move earlier, the measure end fills with rests);
    /// deleted measures become rests. Returns whether anything changed.
    pub fn delete_range(&mut self, track: usize, span: Span) -> bool {
        if track >= self.tracks.len() {
            return false;
        }
        match span {
            Span::Beats { voice, from, to } => {
                let voice = voice.min(1);
                let mut changed = false;
                for mi in self.measures_spanning(from, to) {
                    let Some(m) = self.tracks[track].measures.get(mi) else { break };
                    let mut voices = decompose(m);
                    let start = self.headers[mi].start;
                    let keep: Vec<bool> = with_starts(&voices[voice], start).map(|(at, _)| !(from..=to).contains(&at)).collect();
                    if keep.iter().all(|&k| k) {
                        continue;
                    }
                    let mut k = keep.into_iter();
                    voices[voice].retain(|_| k.next().unwrap_or(true));
                    // removing only shortens the measure, so nothing overflows
                    self.reflow(track, mi, Some(voices));
                    changed = true;
                }
                changed
            }
            Span::Measures { first, last } => {
                let n = self.headers.len();
                if first >= n {
                    return false;
                }
                for mi in first..=last.min(n - 1) {
                    let (start, length) = (self.headers[mi].start, self.headers[mi].length());
                    crate::song::fill_with_rests(&mut self.tracks[track].measures[mi], start, length);
                }
                true
            }
        }
    }

    /// Paste a clip into track `at.track` at the beat `at` (in `voice`, for a
    /// beat clip). Returns the tick where the pasted content starts, or
    /// `None` if nothing was pasted.
    pub fn paste_clip(&mut self, at: BeatRef, voice: usize, clip: &Clip) -> Option<Tick> {
        self.paste_clip_with(at, voice, clip, PasteOptions::default())
    }

    /// Paste a clip with [`PasteOptions`] (Replace vs. Insert measures, copy
    /// shared measure headers, and repeat count).
    pub fn paste_clip_with(&mut self, at: BeatRef, voice: usize, clip: &Clip, opts: PasteOptions) -> Option<Tick> {
        let strings = self.tracks.get(at.track)?.strings.len() as u8;
        let repeats = opts.repeat_count.clamp(1, 64);
        match clip {
            Clip::Beats(c) => {
                let mut entries = Vec::with_capacity(c.entries.len() * repeats);
                for rep in 0..repeats {
                    let mut chunk = c.entries.clone();
                    fit_strings(&mut chunk, strings);
                    if rep == 0 {
                        Clip::untie_start(&mut chunk);
                    }
                    if voice > 0 {
                        // beat attributes (chords, text, strokes) belong to voice 1
                        chunk.iter_mut().for_each(|e| e.attrs = None);
                    }
                    entries.extend(chunk);
                }
                self.insert_entries(at, voice.min(1), entries)
            }
            Clip::Measures(c) => {
                if at.measure >= self.headers.len() || c.measures.is_empty() {
                    return None;
                }
                let total = c.measures.len() * repeats;
                if opts.mode == PasteMode::Insert {
                    for _ in 0..total {
                        self.insert_measure(at.measure);
                    }
                }
                let mut headers_changed = false;
                for rep in 0..repeats {
                    for (k, cm) in c.measures.iter().enumerate() {
                        let mi = at.measure + rep * c.measures.len() + k;
                        if mi >= self.headers.len() {
                            self.append_measure_with(cm.header.time_signature);
                        }
                        if opts.copy_headers {
                            let old_ts = self.headers[mi].time_signature;
                            let start = self.headers[mi].start;
                            self.headers[mi] = cm.header.clone();
                            self.headers[mi].start = start;
                            if self.headers[mi].time_signature != old_ts {
                                headers_changed = true;
                            }
                        }
                        let mut voices = cm.voices.clone();
                        for list in &mut voices {
                            fit_strings(list, strings);
                            if rep == 0 && k == 0 {
                                Clip::untie_start(list);
                            }
                        }
                        let (start, length) = (self.headers[mi].start, self.headers[mi].length());
                        // A clip measure longer than its target is cut at the barline.
                        compose(&mut self.tracks[at.track].measures[mi], start, length, voices);
                    }
                }
                if headers_changed {
                    self.update_starts();
                    // Re-fit any other tracks whose measure length changed with the header's time signature.
                    for mi in at.measure..(at.measure + total).min(self.headers.len()) {
                        let (start, length) = (self.headers[mi].start, self.headers[mi].length());
                        for ti in 0..self.tracks.len() {
                            let voices = decompose(&self.tracks[ti].measures[mi]);
                            compose(&mut self.tracks[ti].measures[mi], start, length, voices);
                        }
                    }
                }
                Some(self.headers[at.measure].start)
            }
        }
    }

    /// Insert entries into `voice` before the beat `at` and carry overflow forward.
    fn insert_entries(&mut self, at: BeatRef, voice: usize, entries: Vec<Entry>) -> Option<Tick> {
        if entries.is_empty() {
            return None;
        }
        let m = self.tracks.get(at.track)?.measures.get(at.measure)?;
        let target = m.beats.get(at.beat)?.start;
        let start = self.headers[at.measure].start;
        let mut voices = decompose(m);
        // first entry of the voice starting at or after the target beat
        let (idx, end) = with_starts(&voices[voice], start)
            .enumerate()
            .find(|(_, (s, _))| *s >= target)
            .map(|(i, (s, _))| (i, s))
            .unwrap_or_else(|| (voices[voice].len(), start + voices[voice].iter().map(|e| e.voice.duration.ticks()).sum::<Tick>()));
        let mut new: Vec<Entry> = Vec::new();
        if end < target {
            // the voice was unused up to here: pad with rests to the target beat
            new.extend(Duration::split(target - end).into_iter().map(|d| Entry { voice: Voice::rest(d), attrs: None }));
        }
        new.extend(entries);
        voices[voice].splice(idx..idx, new);
        self.reflow(at.track, at.measure, Some(voices));
        Some(end.max(target))
    }

    /// Append a rest-filled measure with the given time signature.
    fn append_measure_with(&mut self, ts: crate::time::TimeSignature) {
        self.push_measure();
        let last = self.headers.len() - 1;
        if self.headers[last].time_signature != ts {
            self.headers[last].time_signature = ts;
            self.update_starts();
            let (start, length) = (self.headers[last].start, self.headers[last].length());
            for t in &mut self.tracks {
                crate::song::fill_with_rests(&mut t.measures[last], start, length);
            }
        }
    }
}

/// Notes of one chord or beat, highest pitch first, each kept on its string
/// when the new tuning can play it there.
fn retarget_notes(old: &Track, new: &Track, notes: &[Note]) -> Vec<Note> {
    let mut order: Vec<usize> = (0..notes.len()).collect();
    order.sort_by(|&a, &b| old.note_pitch(&notes[b]).cmp(&old.note_pitch(&notes[a])));
    let mut occupied = Vec::new();
    let mut out = vec![None; notes.len()];
    for i in order {
        let note = &notes[i];
        let pitch = old.note_pitch(note);
        if let Some((string, fret)) = new.position_for_pitch(pitch, note.string, &occupied) {
            occupied.push(string);
            let mut kept = note.clone();
            if kept.string != string || kept.fret != fret {
                kept.tied = false;
            }
            kept.string = string;
            kept.fret = fret;
            out[i] = Some(kept);
        } else if new.string_value(note.string).is_some() && !occupied.contains(&note.string) {
            occupied.push(note.string);
            out[i] = Some(note.clone());
        }
    }
    let mut notes: Vec<Note> = out.into_iter().flatten().collect();
    notes.sort_by_key(|n| n.string);
    notes
}

fn retarget_chord(old: &Track, new: &Track, chord: &Chord) -> Chord {
    let mut pitched: Vec<(usize, u8, i32)> = Vec::new();
    for (i, fret) in chord.strings.iter().enumerate() {
        let Some(fret) = *fret else { continue };
        let string = (i + 1) as u8;
        let Some(open) = old.string_value(string) else { continue };
        pitched.push((i, string, open as i32 + fret as i32 + old.offset as i32));
    }
    pitched.sort_by_key(|row| std::cmp::Reverse(row.2));
    let mut strings = vec![None; new.strings.len()];
    let mut occupied = Vec::new();
    for (_, string, pitch) in pitched {
        let Some((to, fret)) = new.position_for_pitch(pitch, string, &occupied) else { continue };
        let idx = (to as usize).saturating_sub(1);
        if idx < strings.len() {
            strings[idx] = Some(fret);
            occupied.push(to);
        }
    }
    let fretted = strings.iter().flatten().copied().filter(|f| *f > 0);
    let first_fret = match (fretted.clone().min(), fretted.max()) {
        (Some(min), Some(max)) if max > 5 => min,
        _ => 1,
    };
    Chord { name: chord.name.clone(), first_fret, strings }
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
            assert_eq!(t.measures.len(), song.headers.len(), "one measure per header");
            for (mi, m) in t.measures.iter().enumerate() {
                let h = &song.headers[mi];
                assert!(!m.beats.is_empty(), "measure {mi} has no beats");
                assert!(m.beats.iter().all(|b| b.voices.iter().any(|v| !v.empty)), "measure {mi} has a beat with no voice");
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
    fn transpose_to_drop_d_keeps_the_sounding_pitch() {
        let mut song = Song::new_default();
        quarters(&mut song);
        song.set_note(r(0), 0, 6, 0);
        song.set_note(r(0), 0, 1, 0);
        song.tracks[0].measures[0].beats[0].voices[0].notes.iter_mut().find(|n| n.string == 6).unwrap().tied = true;
        let old = song.tracks[0].clone();
        song.tracks[0].strings = crate::tuning::GUITAR_DROP_D.map(|value| crate::song::GuitarString { value }).to_vec();
        song.transpose_to_tuning(0, &old);
        assert_eq!(song.note(r(0), 0, 6).map(|n| (n.fret, n.tied)), Some((2, false)));
        let pitch = {
            let t = &song.tracks[0];
            let n = t.measures[0].beats[0].voices[0].notes.iter().find(|n| n.string == 6).unwrap();
            t.note_pitch(n)
        };
        assert_eq!(pitch, 40);
        assert_eq!(song.note(r(0), 0, 1).unwrap().fret, 0);
    }

    #[test]
    fn transpose_leaves_a_pitch_the_neck_cannot_play() {
        let mut song = Song::new_default();
        quarters(&mut song);
        song.set_note(r(0), 0, 6, 0);
        song.tracks[0].max_fret = 0;
        let old = song.tracks[0].clone();
        song.tracks[0].strings[5].value = 38;
        song.transpose_to_tuning(0, &old);
        assert_eq!(song.note(r(0), 0, 6).unwrap().fret, 0);
    }

    #[test]
    fn transpose_follows_a_string_inserted_above() {
        let mut song = Song::new_default();
        quarters(&mut song);
        song.set_note(r(0), 0, 1, 0);
        let old = song.tracks[0].clone();
        song.tracks[0].strings.insert(0, crate::song::GuitarString { value: 69 });
        song.transpose_to_tuning(0, &old);
        assert!(song.note(r(0), 0, 1).is_none());
        assert_eq!(song.note(r(0), 0, 2).unwrap().fret, 0);
    }

    #[test]
    fn place_pitches_keeps_the_string_and_skips_what_cannot_move() {
        let mut song = Song::new_default();
        quarters(&mut song);
        song.set_note(r(0), 0, 1, 0);
        song.set_note(r(0), 0, 2, 0);
        let at = r(0);
        let moves = [
            PitchPlacement { at, voice: 0, string: 1, pitch: 65, drum: None },
            PitchPlacement { at, voice: 0, string: 2, pitch: 60, drum: None },
        ];
        let landed = song.place_pitches(&moves);
        assert_eq!(landed, vec![Some((1, 1)), Some((2, 1))]);
        assert!(!song.note(at, 0, 1).unwrap().tied);
        // Nothing on the guitar reaches this.
        let stuck = [PitchPlacement { at, voice: 0, string: 1, pitch: 10, drum: None }];
        assert_eq!(song.place_pitches(&stuck), vec![None]);
        assert_eq!(song.note(at, 0, 1).unwrap().fret, 1);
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

    // ---- range editing ----

    /// `measures` measures of quarter notes on string 1, frets 0, 1, 2, ...
    fn numbered(measures: usize) -> Song {
        let mut song = Song::new_default();
        for _ in 1..measures {
            song.push_measure();
        }
        let mut fret = 0;
        for mi in 0..measures {
            let start = song.headers[mi].start;
            let m = &mut song.tracks[0].measures[mi];
            m.beats.clear();
            for i in 0..4 {
                let mut b = Beat::rest(start + i * QUARTER, Duration::new(NoteValue::Quarter));
                b.voices[0].notes.push(Note::new(1, fret));
                fret += 1;
                m.beats.push(b);
            }
        }
        song
    }

    /// Add a rest-filled track with the given tuning.
    fn add_track(song: &mut Song, tuning: &[u8]) -> usize {
        song.tracks.push(crate::song::Track::new("Other", 1, tuning));
        song.update_starts();
        let t = song.tracks.len() - 1;
        for mi in 0..song.headers.len() {
            let h = song.headers[mi].clone();
            crate::song::fill_with_rests(&mut song.tracks[t].measures[mi], h.start, h.length());
        }
        t
    }

    /// Frets of voice 0 in a measure (`None` for rests).
    fn frets(song: &Song, track: usize, measure: usize) -> Vec<Option<u8>> {
        song.tracks[track].measures[measure]
            .beats
            .iter()
            .filter(|b| !b.voices[0].empty)
            .map(|b| b.voices[0].notes.first().map(|n| n.fret))
            .collect()
    }

    fn beats(from: Tick, to: Tick) -> Span {
        Span::Beats { voice: 0, from, to }
    }

    fn at(track: usize, measure: usize) -> BeatRef {
        BeatRef { track, measure, beat: 0 }
    }

    #[test]
    fn copy_and_paste_beats_inserts_and_pushes_overflow_on() {
        let mut song = numbered(1);
        let clip = song.copy_range(0, beats(QUARTER, 2 * QUARTER)).unwrap();
        assert_eq!(clip.len(), 2);
        assert_eq!(song.paste_clip(r(0), 0, &clip), Some(0));
        assert_consistent(&song);
        assert_eq!(frets(&song, 0, 0), vec![Some(1), Some(2), Some(0), Some(1)]);
        assert_eq!(song.measure_count(), 2, "overflow appended a measure");
        assert_eq!(frets(&song, 0, 1), vec![Some(2), Some(3), None]);
    }

    #[test]
    fn copy_beats_across_a_barline() {
        let song = numbered(2);
        let clip = song.copy_range(0, beats(3 * QUARTER, WHOLE + QUARTER)).unwrap();
        let Clip::Beats(c) = &clip else { panic!("beat clip") };
        let got: Vec<u8> = c.entries.iter().map(|e| e.voice.notes[0].fret).collect();
        assert_eq!(got, vec![3, 4, 5]);
    }

    #[test]
    fn delete_beats_across_measures_closes_each_measure() {
        let mut song = numbered(2);
        assert!(song.delete_range(0, beats(2 * QUARTER, WHOLE + QUARTER)));
        assert_consistent(&song);
        assert_eq!(frets(&song, 0, 0), vec![Some(0), Some(1), None]);
        assert_eq!(frets(&song, 0, 1), vec![Some(6), Some(7), None]);
        assert!(!song.delete_range(0, beats(5 * WHOLE, 6 * WHOLE)), "nothing there");
        assert_consistent(&song);
    }

    #[test]
    fn paste_beats_into_unused_second_voice_starts_at_the_caret() {
        let mut song = numbered(1);
        let clip = song.copy_range(0, beats(0, QUARTER)).unwrap();
        assert_eq!(song.paste_clip(r(2), 1, &clip), Some(2 * QUARTER));
        assert_consistent(&song);
        let v1: Vec<(Tick, Option<u8>)> = song.tracks[0].measures[0]
            .beats
            .iter()
            .filter(|b| !b.voices[1].empty)
            .map(|b| (b.start, b.voices[1].notes.first().map(|n| n.fret)))
            .collect();
        assert_eq!(v1, vec![(0, None), (2 * QUARTER, Some(0)), (3 * QUARTER, Some(1))]);
        assert_eq!(frets(&song, 0, 0), vec![Some(0), Some(1), Some(2), Some(3)], "voice 1 untouched");
    }

    #[test]
    fn pasted_content_does_not_start_tied() {
        let mut song = numbered(1);
        song.note_mut(r(1), 0, 1).unwrap().tied = true;
        let clip = song.copy_range(0, beats(QUARTER, QUARTER)).unwrap();
        song.paste_clip(r(0), 0, &clip);
        assert!(!song.note(r(0), 0, 1).unwrap().tied);
        assert!(song.note(r(2), 0, 1).unwrap().tied, "the original keeps its tie");
    }

    #[test]
    fn paste_measures_into_another_track_appends_past_the_end() {
        let mut song = numbered(3);
        let other = add_track(&mut song, &crate::tuning::GUITAR_STANDARD);
        let clip = song.copy_range(0, Span::Measures { first: 0, last: 1 }).unwrap();
        assert_eq!(song.paste_clip(at(other, 2), 0, &clip), Some(2 * WHOLE));
        assert_consistent(&song);
        assert_eq!(song.measure_count(), 4);
        assert_eq!(frets(&song, other, 2), frets(&song, 0, 0));
        assert_eq!(frets(&song, other, 3), frets(&song, 0, 1));
        assert_eq!(frets(&song, 0, 3), vec![None], "other tracks get a rest measure");
        assert_eq!(frets(&song, other, 0), vec![None], "measures before the paste point untouched");
    }

    #[test]
    fn paste_measures_fits_target_time_signature() {
        let mut song = numbered(2);
        song.set_time_signature(1, TimeSignature::new(3, NoteValue::Quarter), false);
        assert_consistent(&song);
        let four = song.copy_range(0, Span::Measures { first: 0, last: 0 }).unwrap();
        song.paste_clip(at(0, 1), 0, &four);
        assert_consistent(&song);
        assert_eq!(frets(&song, 0, 1), vec![Some(0), Some(1), Some(2)], "4/4 content cut at the 3/4 barline");

        // [4/4, 3/4] pasted into a one-measure 4/4 song
        let both = song.copy_range(0, Span::Measures { first: 0, last: 1 }).unwrap();
        let mut target = Song::new_default();
        target.paste_clip(at(0, 0), 0, &both);
        assert_consistent(&target);
        assert_eq!(target.measure_count(), 2);
        assert_eq!(target.headers[0].time_signature.numerator, 4, "existing header kept");
        assert_eq!(target.headers[1].time_signature.numerator, 3, "appended measure takes the clip's time signature");
        assert_eq!(frets(&target, 0, 1), vec![Some(0), Some(1), Some(2)]);

        // 3/4 content in a 4/4 measure is filled with rests
        let three = song.copy_range(0, Span::Measures { first: 1, last: 1 }).unwrap();
        target.paste_clip(at(0, 0), 0, &three);
        assert_consistent(&target);
        assert_eq!(frets(&target, 0, 0), vec![Some(0), Some(1), Some(2), None]);
    }

    #[test]
    fn paste_drops_notes_on_missing_strings() {
        let mut song = numbered(1);
        song.tracks[0].measures[0].beats[0].voices[0].notes[0].string = 6;
        let clip = song.copy_range(0, Span::Measures { first: 0, last: 0 }).unwrap();
        let bass = add_track(&mut song, &crate::tuning::BASS_4_STANDARD);
        song.paste_clip(at(bass, 0), 0, &clip);
        assert_consistent(&song);
        assert_eq!(frets(&song, bass, 0), vec![None, Some(1), Some(2), Some(3)]);
    }

    #[test]
    fn delete_measures_clears_to_rests() {
        let mut song = numbered(3);
        assert!(song.delete_range(0, Span::Measures { first: 1, last: 5 }));
        assert_consistent(&song);
        assert_eq!(song.measure_count(), 3, "measures stay, content goes");
        assert_eq!(frets(&song, 0, 1), vec![None]);
        assert_eq!(frets(&song, 0, 2), vec![None]);
        assert_eq!(frets(&song, 0, 0), vec![Some(0), Some(1), Some(2), Some(3)]);
    }

    #[test]
    fn empty_ranges_copy_nothing() {
        let song = Song::new_default();
        assert!(song.copy_range(0, Span::Beats { voice: 1, from: 0, to: WHOLE }).is_none(), "voice 2 unused");
        assert!(song.copy_range(3, beats(0, 0)).is_none(), "no such track");
        assert!(song.copy_range(0, Span::Measures { first: 4, last: 6 }).is_none());
    }

    #[test]
    fn clip_text_codec_round_trips_beats_and_measures() {
        let mut song = numbered(2);
        song.headers[0].tempo = Tempo::quarter(145.0);
        song.headers[0].repeat_open = true;
        song.headers[0].marker = Some(crate::song::Marker { title: "Chorus A".into(), color: crate::song::Color::RED });
        let n = &mut song.tracks[0].measures[0].beats[0].voices[0].notes[0];
        n.effect.vibrato = true;
        n.effect.bend = Some(crate::effects::Bend::full());
        song.tracks[0].measures[0].beats[0].text = Some("let ring!".into());
        song.tracks[0].measures[0].beats[0].chord =
            Some(Chord { name: "Em".into(), first_fret: 1, strings: vec![Some(0), Some(0), Some(0), Some(2), Some(2), Some(0)] });

        let beat_clip = song.copy_range(0, beats(0, 1)).unwrap();
        let encoded = beat_clip.encode_text();
        assert_eq!(Clip::decode_text(&encoded), Some(beat_clip));

        let measure_clip = song.copy_range(0, Span::Measures { first: 0, last: 1 }).unwrap();
        let encoded_m = measure_clip.encode_text();
        assert_eq!(Clip::decode_text(&encoded_m), Some(measure_clip));

        assert!(Clip::decode_text("plain text from another app").is_none());
        assert!(Clip::decode_text("RUSTGUITAR-CLIP-1\nGARBAGE").is_none());
    }

    #[test]
    fn paste_special_insert_headers_and_repeat() {
        let mut song = numbered(2);
        song.headers[0].tempo = Tempo::quarter(160.0);
        song.headers[0].marker = Some(crate::song::Marker { title: "Riff".into(), color: crate::song::Color::RED });
        let clip = song.copy_range(0, Span::Measures { first: 0, last: 0 }).unwrap();

        let opts = PasteOptions { mode: PasteMode::Insert, copy_headers: true, repeat_count: 2 };
        song.paste_clip_with(at(0, 1), 0, &clip, opts);
        assert_consistent(&song);
        assert_eq!(song.measure_count(), 4, "inserted 2 measures before bar 1");
        assert_eq!(song.headers[1].tempo.value, 160.0);
        assert_eq!(song.headers[2].tempo.value, 160.0);
        assert_eq!(song.headers[1].marker.as_ref().unwrap().title, "Riff");
        assert_eq!(frets(&song, 0, 1), vec![Some(0), Some(1), Some(2), Some(3)]);
        assert_eq!(frets(&song, 0, 2), vec![Some(0), Some(1), Some(2), Some(3)]);
        assert_eq!(frets(&song, 0, 3), vec![Some(4), Some(5), Some(6), Some(7)], "original bar 1 shifted to bar 3");
    }
}
