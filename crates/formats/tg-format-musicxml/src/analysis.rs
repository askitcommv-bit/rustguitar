//! One pass over a track, before any XML is written, to find everything
//! that connects notes across beats and measures.
//!
//! MusicXML is written strictly left to right, but much of it depends on
//! what comes later: a tie or hammer-on starts on a note only if a
//! matching note follows on the same string; a slur, vibrato line or
//! "P.M." bracket needs to know where its run ends; a dynamic is written
//! only where the level changes. Doing this once per track keeps the
//! writer a simple single pass and the whole export linear in song size.
//!
//! Notes are linked to the *next note on the same string in the same
//! voice*, with a rest in that voice breaking every link. A tie may skip
//! beats that don't use the string (the note rings on); hammer-ons, pull-
//! offs and slides only connect neighbouring beats of the voice.

use crate::chord_symbol::{self, Symbol};
use crate::divisions::ticks;
use std::collections::HashMap;
use tg_model::{Chord, HarmonicKind, MAX_VOICES, Note, Slide, Song, Tempo, Tick, Track, TripletFeel, lyrics, velocity};

/// What the writer needs to know about one note beyond the model.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct NoteInfo {
    /// Fret to write. A tied note takes the fret of the note it continues
    /// (files sometimes store 0 or garbage there).
    pub fret: u8,
    pub tie_start: bool,
    pub tie_stop: bool,
    /// Hammer-on/pull-off from this note (`true` = hammer-on, the next
    /// fret is higher or equal; `false` = pull-off).
    pub legato_start: Option<bool>,
    pub legato_stop: Option<bool>,
    /// Shift/legato slide into the next note on the string.
    pub slide_start: bool,
    pub slide_stop: bool,
}

/// What the writer needs to know about one beat of one voice.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BeatInfo {
    /// A slur (hammer-on/pull-off chain, legato slide) starts/ends here.
    pub slur_start: bool,
    pub slur_stop: bool,
    /// A vibrato wavy line starts/ends here.
    pub vibrato_start: bool,
    pub vibrato_stop: bool,
}

/// A bracketed effect line drawn with words + dashes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    PalmMute,
    LetRing,
}

impl Line {
    pub fn label(self) -> &'static str {
        match self {
            Line::PalmMute => "P.M.",
            Line::LetRing => "let ring",
        }
    }
    /// Dashes number, distinct per line kind so both can overlap.
    pub fn number(self) -> u8 {
        match self {
            Line::PalmMute => 1,
            Line::LetRing => 2,
        }
    }
}

/// Something written as `<direction>` (or `<harmony>`) at a position in a
/// measure, independent of which voice has a note there.
#[derive(Clone, Debug)]
pub(crate) enum DirKind<'a> {
    Rehearsal(&'a str),
    Tempo(Tempo),
    Swing(TripletFeel),
    Words(&'a str),
    Harmony(Box<Symbol>, &'a Chord),
    Dynamic(&'static str),
    LineStart(Line),
    LineStop(Line),
    WedgeStart,
    WedgeStop,
}

#[derive(Clone, Debug)]
pub(crate) struct Dir<'a> {
    /// Offset from the measure start, in ticks.
    pub at: Tick,
    /// Tie-break for directions at the same position: a line ending comes
    /// before one starting there, the rehearsal mark before the tempo, ...
    pub order: u8,
    pub kind: DirKind<'a>,
}

impl Dir<'_> {
    pub fn order_of(kind: &DirKind) -> u8 {
        match kind {
            DirKind::LineStop(_) | DirKind::WedgeStop => 0,
            DirKind::Rehearsal(_) => 1,
            DirKind::Tempo(_) => 2,
            DirKind::Swing(_) => 3,
            DirKind::Harmony(..) => 4,
            DirKind::LineStart(_) | DirKind::WedgeStart => 5,
            DirKind::Words(_) => 6,
            DirKind::Dynamic(_) => 7,
        }
    }
}

/// A lyric syllable placed on a beat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Lyric {
    pub text: String,
    /// "single", "begin", "middle" or "end".
    pub syllabic: &'static str,
}

pub(crate) struct TrackAnalysis<'a> {
    /// Per measure: index of the slot of (beat 0, voice 0).
    beat_base: Vec<usize>,
    /// Per slot (beat * 2 + voice): index of its first note.
    note_base: Vec<usize>,
    notes: Vec<NoteInfo>,
    beats: Vec<BeatInfo>,
    /// Syllables by (measure, beat), as placed by `tg_model::lyrics::place`.
    pub lyrics: HashMap<(usize, usize), Lyric>,
    /// Track-level directions per measure, sorted by (at, order).
    pub dirs: Vec<Vec<Dir<'a>>>,
}

impl TrackAnalysis<'_> {
    fn slot(&self, m: usize, b: usize, v: usize) -> Option<usize> {
        let s = self.beat_base.get(m)? + b * MAX_VOICES + v;
        (s < self.beats.len()).then_some(s)
    }

    pub fn beat(&self, m: usize, b: usize, v: usize) -> BeatInfo {
        self.slot(m, b, v).map(|s| self.beats[s]).unwrap_or_default()
    }

    pub fn note(&self, m: usize, b: usize, v: usize, n: usize) -> NoteInfo {
        self.slot(m, b, v).and_then(|s| self.notes.get(self.note_base[s] + n)).copied().unwrap_or_default()
    }
}

/// Merge overlapping intervals. `touching` also merges intervals that just
/// meet (consecutive palm-muted beats form one bracket; two consecutive
/// fade-ins stay two hairpins).
fn merge(mut v: Vec<(Tick, Tick)>, touching: bool) -> Vec<(Tick, Tick)> {
    v.sort_unstable();
    let mut out: Vec<(Tick, Tick)> = Vec::with_capacity(v.len());
    for (s, e) in v {
        match out.last_mut() {
            Some(last) if s < last.1 || (touching && s == last.1) => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

fn harmonic_label(kind: HarmonicKind) -> Option<&'static str> {
    match kind {
        HarmonicKind::Natural => None,
        HarmonicKind::Artificial => Some("A.H."),
        HarmonicKind::Tapped => Some("T.H."),
        HarmonicKind::Pinch => Some("P.H."),
        HarmonicKind::Semi => Some("S.H."),
    }
}

pub(crate) fn analyse<'a>(song: &'a Song, track: &'a Track) -> TrackAnalysis<'a> {
    let headers = &song.headers;
    let measures = || headers.iter().enumerate().filter_map(|(mi, h)| track.measures.get(mi).map(|m| (mi, h, m)));

    // Slot and note index tables.
    let mut beat_base = Vec::with_capacity(headers.len());
    let mut note_base = Vec::new();
    let mut note_count = 0;
    for mi in 0..headers.len() {
        beat_base.push(note_base.len());
        for b in track.measures.get(mi).map(|m| m.beats.as_slice()).unwrap_or_default() {
            for v in &b.voices {
                note_base.push(note_count);
                note_count += v.notes.len();
            }
        }
    }
    let slot_count = note_base.len();
    let mut notes = vec![NoteInfo::default(); note_count];
    let mut beats = vec![BeatInfo::default(); slot_count];

    // Note links, slurs and vibrato runs, per voice.
    let mut slur_out: Vec<bool> = vec![false; slot_count];
    let mut slur_in: Vec<bool> = vec![false; slot_count];
    for v in 0..MAX_VOICES {
        let mut last: Vec<Option<(usize, usize, &Note)>> = vec![None; 256];
        let mut prev_slot: Option<usize> = None;
        let mut prev_vibrato: Option<usize> = None;
        for (mi, _, m) in measures() {
            for (bi, beat) in m.beats.iter().enumerate() {
                let voice = &beat.voices[v];
                if voice.empty {
                    continue;
                }
                let slot = beat_base[mi] + bi * MAX_VOICES + v;
                if voice.notes.is_empty() {
                    last.fill(None);
                }
                for (ni, note) in voice.notes.iter().enumerate() {
                    let id = note_base[slot] + ni;
                    let mut fret = note.fret;
                    if let Some((pid, pslot, prev)) = last[note.string as usize] {
                        if note.tied {
                            notes[pid].tie_start = true;
                            notes[id].tie_stop = true;
                            fret = notes[pid].fret;
                        }
                        // Hammer-ons and slides only connect neighbouring
                        // beats of the voice: a slide or H/P drawn across
                        // other notes would not be what the player meant.
                        if prev_slot == Some(pslot) && !note.tied {
                            if prev.effect.hammer {
                                let up = fret >= notes[pid].fret;
                                notes[pid].legato_start = Some(up);
                                notes[id].legato_stop = Some(up);
                                slur_out[pslot] = true;
                                slur_in[slot] = true;
                            }
                            if let Some(slide) = prev.effect.slide.filter(|s| s.targets_next_note()) {
                                notes[pid].slide_start = true;
                                notes[id].slide_stop = true;
                                if slide == Slide::Legato {
                                    slur_out[pslot] = true;
                                    slur_in[slot] = true;
                                }
                            }
                        }
                    }
                    notes[id].fret = fret;
                    last[note.string as usize] = Some((id, slot, note));
                }
                // Vibrato: one wavy line over consecutive vibrato beats.
                let vibrato = voice.notes.iter().any(|n| n.effect.vibrato);
                if vibrato {
                    if prev_vibrato.is_none() {
                        beats[slot].vibrato_start = true;
                    }
                    prev_vibrato = Some(slot);
                } else if let Some(p) = prev_vibrato.take() {
                    beats[p].vibrato_stop = true;
                }
                prev_slot = Some(slot);
            }
        }
        if let Some(p) = prev_vibrato {
            beats[p].vibrato_stop = true;
        }
    }
    for s in 0..slot_count {
        beats[s].slur_start = slur_out[s] && !slur_in[s];
        beats[s].slur_stop = slur_in[s] && !slur_out[s];
    }

    // Directions: chord symbols, beat text, harmonic labels, dynamics and
    // effect lines.
    let mut dirs: Vec<Vec<Dir>> = (0..headers.len()).map(|_| Vec::new()).collect();
    let push = |dirs: &mut Vec<Vec<Dir<'a>>>, mi: usize, at: Tick, kind: DirKind<'a>| {
        let order = Dir::order_of(&kind);
        dirs[mi].push(Dir { at, order, kind });
    };
    let mut level = velocity::name(velocity::DEFAULT);
    let mut spans: [Vec<(Tick, Tick)>; 3] = Default::default(); // palm mute, let ring, fade in
    for (mi, h, m) in measures() {
        let mlen = h.length();
        for beat in &m.beats {
            let at = beat.start - h.start;
            if !(0..mlen).contains(&at) {
                continue;
            }
            if let Some(chord) = &beat.chord {
                match chord_symbol::parse(&chord.name) {
                    Some(sym) => push(&mut dirs, mi, at, DirKind::Harmony(Box::new(sym), chord)),
                    None if !chord.name.trim().is_empty() => push(&mut dirs, mi, at, DirKind::Words(chord.name.trim())),
                    None => {}
                }
            }
            if let Some(text) = beat.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                push(&mut dirs, mi, at, DirKind::Words(text));
            }
            let mut labels: Vec<&'static str> =
                beat.notes().filter_map(|n| n.effect.harmonic.and_then(|h| harmonic_label(h.kind))).collect();
            labels.sort_unstable();
            labels.dedup();
            for l in labels {
                push(&mut dirs, mi, at, DirKind::Words(l));
            }
            // Dynamics follow the loudest newly struck, non-ghost note.
            if let Some(vel) = beat.notes().filter(|n| !n.tied && !n.effect.ghost_note).map(|n| n.velocity).max() {
                let name = velocity::name(vel);
                if name != level {
                    push(&mut dirs, mi, at, DirKind::Dynamic(name));
                    level = name;
                }
            }
            for voice in beat.voices.iter().filter(|v| !v.empty && !v.notes.is_empty()) {
                let end = beat.start + ticks(&voice.duration).min(mlen - at);
                let flags = [
                    voice.notes.iter().any(|n| n.effect.palm_mute),
                    voice.notes.iter().any(|n| n.effect.let_ring),
                    voice.notes.iter().any(|n| n.effect.fade_in),
                ];
                for (k, f) in flags.into_iter().enumerate() {
                    if f {
                        spans[k].push((beat.start, end));
                    }
                }
            }
        }
    }
    let [palm, ring, fade] = spans;
    let mut place_span = |start: Tick, end: Tick, begin: DirKind<'a>, finish: DirKind<'a>| {
        let (Some(a), Some(b)) = (song.header_index_at(start), song.header_index_at(end - 1)) else { return };
        push(&mut dirs, a, start - headers[a].start, begin);
        push(&mut dirs, b, end - headers[b].start, finish);
    };
    for (s, e) in merge(palm, true) {
        place_span(s, e, DirKind::LineStart(Line::PalmMute), DirKind::LineStop(Line::PalmMute));
    }
    for (s, e) in merge(ring, true) {
        place_span(s, e, DirKind::LineStart(Line::LetRing), DirKind::LineStop(Line::LetRing));
    }
    for (s, e) in merge(fade, false) {
        place_span(s, e, DirKind::WedgeStart, DirKind::WedgeStop);
    }
    for d in &mut dirs {
        d.sort_by_key(|d| (d.at, d.order));
    }

    // Lyrics: exactly the app's placement; syllabic from the hyphens.
    let mut lyric_map = HashMap::new();
    let mut prev_hyphen = false;
    for p in lyrics::place(track) {
        let syllabic = match (prev_hyphen, p.hyphen) {
            (false, false) => "single",
            (false, true) => "begin",
            (true, true) => "middle",
            (true, false) => "end",
        };
        prev_hyphen = p.hyphen;
        if !p.text.is_empty() {
            lyric_map.insert((p.measure, p.beat), Lyric { text: p.text, syllabic });
        }
    }

    TrackAnalysis { beat_base, note_base, notes, beats, lyrics: lyric_map, dirs }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_intervals() {
        assert_eq!(merge(vec![(4, 6), (0, 2), (2, 4)], true), vec![(0, 6)]);
        assert_eq!(merge(vec![(0, 2), (2, 4)], false), vec![(0, 2), (2, 4)]);
        assert_eq!(merge(vec![(0, 3), (2, 4)], false), vec![(0, 4)]);
    }
}
