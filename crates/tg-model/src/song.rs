//! Core song structure.
//!
//! The model is plain owned data (no back-pointers, no shared mutability):
//! a [`Song`] owns its measure headers and tracks, a [`Track`] owns one
//! [`Measure`] per header, a measure owns its [`Beat`]s. Positions are
//! absolute [`Tick`]s from the start of the song (song start = 0).
//! [`Song::update_starts`] keeps header and beat positions consistent after
//! structural edits.

use crate::effects::NoteEffect;
use crate::time::{Duration, Tempo, Tick, TimeSignature};
use crate::velocity;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SongInfo {
    pub name: String,
    pub artist: String,
    pub album: String,
    pub author: String,
    pub date: String,
    pub copyright: String,
    pub writer: String,
    pub transcriber: String,
    pub comments: String,
}

/// A sound: MIDI program, bank and mixer settings. Several tracks may share
/// one channel (TuxGuitar semantics).
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    /// Stable id referenced by [`Track::channel_id`].
    pub id: u16,
    pub name: String,
    /// MIDI bank; [`Channel::PERCUSSION_BANK`] marks a drum kit.
    pub bank: u8,
    pub program: u8,
    pub volume: u8,
    pub balance: u8,
    pub chorus: u8,
    pub reverb: u8,
    pub phaser: u8,
    pub tremolo: u8,
}

impl Channel {
    pub const PERCUSSION_BANK: u8 = 128;

    pub fn new(id: u16, program: u8) -> Self {
        Channel {
            id,
            name: crate::gm::instrument_name(program).to_string(),
            bank: 0,
            program,
            volume: 127,
            balance: 64,
            chorus: 0,
            reverb: 0,
            phaser: 0,
            tremolo: 0,
        }
    }

    pub fn percussion(id: u16) -> Self {
        Channel { name: "Drum Kit".into(), bank: Self::PERCUSSION_BANK, program: 0, ..Channel::new(id, 0) }
    }

    pub fn is_percussion(&self) -> bool {
        self.bank == Self::PERCUSSION_BANK
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TripletFeel {
    #[default]
    None,
    Eighth,
    Sixteenth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const RED: Color = Color { r: 255, g: 0, b: 0 };
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b }
    }
}

impl Default for Color {
    fn default() -> Self {
        Color::RED
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub title: String,
    pub color: Color,
}

/// Per-measure data shared by all tracks.
#[derive(Clone, Debug, PartialEq)]
pub struct MeasureHeader {
    /// Absolute start (maintained by [`Song::update_starts`]).
    pub start: Tick,
    pub time_signature: TimeSignature,
    pub tempo: Tempo,
    pub repeat_open: bool,
    /// Number of times the repeat is played *again* (0 = no repeat close).
    pub repeat_close: u8,
    /// Bitmask of the alternate endings this measure belongs to (bit 0 = 1st ending).
    pub repeat_alternative: u16,
    pub marker: Option<Marker>,
    pub triplet_feel: TripletFeel,
    pub line_break: bool,
}

impl Default for MeasureHeader {
    fn default() -> Self {
        MeasureHeader {
            start: 0,
            time_signature: TimeSignature::default(),
            tempo: Tempo::default(),
            repeat_open: false,
            repeat_close: 0,
            repeat_alternative: 0,
            marker: None,
            triplet_feel: TripletFeel::None,
            line_break: false,
        }
    }
}

impl MeasureHeader {
    pub fn length(&self) -> Tick {
        self.time_signature.measure_length()
    }
    pub fn end(&self) -> Tick {
        self.start + self.length()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Clef {
    #[default]
    Treble,
    Bass,
    Tenor,
    Alto,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StrokeDirection {
    #[default]
    None,
    Up,
    Down,
}

/// Strum (brush) with speed expressed as a duration value (4..=64).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Stroke {
    pub direction: StrokeDirection,
    pub value: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PickStroke {
    #[default]
    None,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VoiceDirection {
    #[default]
    Auto,
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chord {
    pub name: String,
    pub first_fret: u8,
    /// Fret per string (index 0 = string 1), `None` = not played.
    pub strings: Vec<Option<u8>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// Fret number (or drum key on percussion tracks).
    pub fret: u8,
    /// 1-based string number; string 1 is the highest-pitched string.
    pub string: u8,
    pub velocity: u8,
    /// Continues the previous note on the same string.
    pub tied: bool,
    pub effect: NoteEffect,
}

impl Note {
    pub fn new(string: u8, fret: u8) -> Self {
        Note { fret, string, velocity: velocity::DEFAULT, tied: false, effect: NoteEffect::default() }
    }
}

/// One voice of a beat. A voice with `notes` empty and `empty == false`
/// is a rest; `empty == true` means the voice is unused at this beat.
#[derive(Clone, Debug, PartialEq)]
pub struct Voice {
    pub duration: Duration,
    pub notes: Vec<Note>,
    pub empty: bool,
    pub direction: VoiceDirection,
}

impl Default for Voice {
    fn default() -> Self {
        Voice { duration: Duration::default(), notes: Vec::new(), empty: true, direction: VoiceDirection::Auto }
    }
}

impl Voice {
    pub fn rest(duration: Duration) -> Self {
        Voice { duration, notes: Vec::new(), empty: false, direction: VoiceDirection::Auto }
    }

    pub fn is_rest(&self) -> bool {
        !self.empty && self.notes.is_empty()
    }

    pub fn note_on_string(&self, string: u8) -> Option<&Note> {
        self.notes.iter().find(|n| n.string == string)
    }

    pub fn note_on_string_mut(&mut self, string: u8) -> Option<&mut Note> {
        self.notes.iter_mut().find(|n| n.string == string)
    }
}

pub const MAX_VOICES: usize = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Beat {
    /// Absolute start (maintained by [`Song::update_starts`]).
    pub start: Tick,
    pub voices: [Voice; MAX_VOICES],
    pub stroke: Stroke,
    pub pick_stroke: PickStroke,
    pub chord: Option<Chord>,
    pub text: Option<String>,
}

impl Beat {
    pub fn new(start: Tick) -> Self {
        Beat { start, voices: Default::default(), stroke: Stroke::default(), pick_stroke: PickStroke::None, chord: None, text: None }
    }

    /// A beat with a rest of the given duration in voice 0.
    pub fn rest(start: Tick, duration: Duration) -> Self {
        let mut b = Beat::new(start);
        b.voices[0] = Voice::rest(duration);
        b
    }

    pub fn is_rest_beat(&self) -> bool {
        self.voices.iter().all(|v| v.empty || v.notes.is_empty())
    }

    /// Length of the longest non-empty voice.
    pub fn length(&self) -> Tick {
        self.voices.iter().filter(|v| !v.empty).map(|v| v.duration.ticks()).max().unwrap_or(0)
    }

    pub fn notes(&self) -> impl Iterator<Item = &Note> {
        self.voices.iter().filter(|v| !v.empty).flat_map(|v| v.notes.iter())
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Measure {
    pub clef: Clef,
    /// Key signature: positive = sharps, negative = flats (-7..=7).
    pub key_signature: i8,
    /// Sorted by `start`.
    pub beats: Vec<Beat>,
}

impl Measure {
    /// Index of the beat starting exactly at `start`.
    pub fn beat_index_at(&self, start: Tick) -> Option<usize> {
        self.beats.binary_search_by_key(&start, |b| b.start).ok()
    }

    /// Index of the beat sounding at `tick` (last beat with start <= tick).
    pub fn beat_index_covering(&self, tick: Tick) -> Option<usize> {
        match self.beats.binary_search_by_key(&tick, |b| b.start) {
            Ok(i) => Some(i),
            Err(0) => None,
            Err(i) => Some(i - 1),
        }
    }

    pub fn sort_beats(&mut self) {
        self.beats.sort_by_key(|b| b.start);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuitarString {
    /// MIDI note of the open string.
    pub value: u8,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Lyrics {
    /// 1-based measure where the lyrics start.
    pub from: u32,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub name: String,
    pub channel_id: u16,
    /// String 1 (highest) first.
    pub strings: Vec<GuitarString>,
    /// Transposition in semitones (TuxGuitar "offset"; capo-like).
    pub offset: i8,
    pub color: Color,
    pub solo: bool,
    pub mute: bool,
    pub max_fret: u8,
    pub lyrics: Lyrics,
    /// One measure per [`Song::headers`] entry.
    pub measures: Vec<Measure>,
}

impl Track {
    pub const MAX_STRINGS: usize = 25;
    pub const DEFAULT_MAX_FRET: u8 = 29;

    pub fn new(name: impl Into<String>, channel_id: u16, tuning: &[u8]) -> Self {
        Track {
            name: name.into(),
            channel_id,
            strings: tuning.iter().map(|&value| GuitarString { value }).collect(),
            offset: 0,
            color: Color::RED,
            solo: false,
            mute: false,
            max_fret: Self::DEFAULT_MAX_FRET,
            lyrics: Lyrics { from: 1, text: String::new() },
            measures: Vec::new(),
        }
    }

    pub fn string_count(&self) -> usize {
        self.strings.len()
    }

    /// Open-string MIDI value for a 1-based string number.
    pub fn string_value(&self, string: u8) -> Option<u8> {
        self.strings.get((string as usize).checked_sub(1)?).map(|s| s.value)
    }

    /// Where to play `pitch` (sounding, like [`Track::note_pitch`]): on
    /// `prefer` if that string can reach it, otherwise on the free string
    /// (not in `occupied`) with the lowest fret. `None` if no free string
    /// reaches it within `max_fret`.
    pub fn position_for_pitch(&self, pitch: i32, prefer: u8, occupied: &[u8]) -> Option<(u8, u8)> {
        let fret_on = |string: u8| -> Option<u8> {
            let open = self.string_value(string)? as i32 + self.offset as i32;
            let fret = pitch - open;
            (0..=self.max_fret as i32).contains(&fret).then_some(fret as u8)
        };
        if !occupied.contains(&prefer)
            && let Some(f) = fret_on(prefer)
        {
            return Some((prefer, f));
        }
        (1..=self.strings.len() as u8).filter(|s| !occupied.contains(s)).filter_map(|s| fret_on(s).map(|f| (s, f))).min_by_key(|&(_, f)| f)
    }

    /// Sounding MIDI pitch of a note (without playback transposition).
    pub fn note_pitch(&self, note: &Note) -> i32 {
        self.string_value(note.string).map(|v| v as i32).unwrap_or(0) + note.fret as i32 + self.offset as i32
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Song {
    pub info: SongInfo,
    pub channels: Vec<Channel>,
    pub headers: Vec<MeasureHeader>,
    pub tracks: Vec<Track>,
}

impl Default for Song {
    fn default() -> Self {
        Song::new_default()
    }
}

impl Song {
    /// An empty song (no tracks, no measures).
    pub fn empty() -> Self {
        Song { info: SongInfo::default(), channels: Vec::new(), headers: Vec::new(), tracks: Vec::new() }
    }

    /// A new song with one standard-tuned guitar track and one empty 4/4 measure.
    pub fn new_default() -> Self {
        let mut song = Song::empty();
        song.info.name = "Untitled".into();
        song.channels.push(Channel::new(1, 25));
        song.tracks.push(Track::new("Track 1", 1, &crate::tuning::GUITAR_STANDARD));
        song.push_measure();
        song
    }

    pub fn channel(&self, id: u16) -> Option<&Channel> {
        self.channels.iter().find(|c| c.id == id)
    }

    pub fn channel_mut(&mut self, id: u16) -> Option<&mut Channel> {
        self.channels.iter_mut().find(|c| c.id == id)
    }

    pub fn next_channel_id(&self) -> u16 {
        self.channels.iter().map(|c| c.id).max().unwrap_or(0) + 1
    }

    pub fn track_is_percussion(&self, track: usize) -> bool {
        self.tracks.get(track).and_then(|t| self.channel(t.channel_id)).map(|c| c.is_percussion()).unwrap_or(false)
    }

    pub fn measure_count(&self) -> usize {
        self.headers.len()
    }

    /// Total length of one pass through the score (repeats not expanded).
    pub fn length(&self) -> Tick {
        self.headers.last().map(|h| h.end()).unwrap_or(0)
    }

    /// Index of the measure containing `tick`.
    pub fn header_index_at(&self, tick: Tick) -> Option<usize> {
        if self.headers.is_empty() {
            return None;
        }
        Some(match self.headers.binary_search_by_key(&tick, |h| h.start) {
            Ok(i) => i,
            Err(0) => 0,
            Err(i) => i - 1,
        })
    }

    /// Insert an empty measure (rest-filled in every track) at `index`,
    /// copying time signature and tempo from its neighbour.
    pub fn insert_measure(&mut self, index: usize) {
        let index = index.min(self.headers.len());
        let template = self.headers.get(index.saturating_sub(1)).or(self.headers.get(index)).cloned();
        let mut header = MeasureHeader::default();
        if let Some(t) = template {
            header.time_signature = t.time_signature;
            header.tempo = t.tempo;
            header.triplet_feel = t.triplet_feel;
        }
        self.headers.insert(index, header);
        for track in &mut self.tracks {
            let mut m = Measure::default();
            if let Some(prev) = track.measures.get(index.saturating_sub(1)).or(track.measures.get(index)) {
                m.clef = prev.clef;
                m.key_signature = prev.key_signature;
            }
            track.measures.insert(index, m);
        }
        self.update_starts();
        let len = self.headers[index].length();
        let start = self.headers[index].start;
        for track in &mut self.tracks {
            fill_with_rests(&mut track.measures[index], start, len);
        }
    }

    /// Append an empty measure at the end of the song.
    pub fn push_measure(&mut self) {
        let n = self.headers.len();
        self.insert_measure(n);
    }

    /// Move a track to another position in the track list.
    pub fn move_track(&mut self, from: usize, to: usize) -> bool {
        if from >= self.tracks.len() || to >= self.tracks.len() || from == to {
            return false;
        }
        let t = self.tracks.remove(from);
        self.tracks.insert(to, t);
        true
    }

    /// Copy a track (music, tuning, sound) right after it. The copy gets its
    /// own channel so its mixer settings are independent. Returns its index.
    pub fn duplicate_track(&mut self, index: usize) -> Option<usize> {
        let mut copy = self.tracks.get(index)?.clone();
        let id = self.next_channel_id();
        let mut channel = self.channel(copy.channel_id).cloned().unwrap_or_else(|| Channel::new(id, 25));
        channel.id = id;
        self.channels.push(channel);
        copy.channel_id = id;
        copy.name = format!("{} (copy)", copy.name);
        copy.solo = false;
        self.tracks.insert(index + 1, copy);
        Some(index + 1)
    }

    /// Remove a track (never the last one) and its channel if no other track uses it.
    pub fn remove_track(&mut self, index: usize) -> bool {
        if index >= self.tracks.len() || self.tracks.len() <= 1 {
            return false;
        }
        let id = self.tracks.remove(index).channel_id;
        if !self.tracks.iter().any(|t| t.channel_id == id) {
            self.channels.retain(|c| c.id != id);
        }
        true
    }

    pub fn remove_measure(&mut self, index: usize) {
        if index >= self.headers.len() || self.headers.len() <= 1 {
            return;
        }
        self.headers.remove(index);
        for track in &mut self.tracks {
            if index < track.measures.len() {
                track.measures.remove(index);
            }
        }
        self.update_starts();
    }

    /// Recompute header starts from time signatures and shift every beat so
    /// that its offset inside its measure is preserved.
    pub fn update_starts(&mut self) {
        let mut pos = 0;
        let mut old_starts = Vec::with_capacity(self.headers.len());
        for h in &mut self.headers {
            old_starts.push(h.start);
            h.start = pos;
            pos += h.length();
        }
        for track in &mut self.tracks {
            // Every track must have exactly one measure per header.
            while track.measures.len() < self.headers.len() {
                track.measures.push(Measure::default());
            }
            track.measures.truncate(self.headers.len());
            for (i, m) in track.measures.iter_mut().enumerate() {
                let delta = self.headers[i].start - old_starts[i];
                if delta != 0 {
                    for b in &mut m.beats {
                        b.start += delta;
                    }
                }
            }
        }
    }

    /// Ensure every measure of every track is internally consistent:
    /// beats sorted, inside the measure, and voices not overlapping.
    /// Returns the number of fixes applied. Used after loading files so a
    /// malformed input can never crash the editor or the player.
    pub fn normalize(&mut self) -> usize {
        let mut fixes = 0;
        self.update_starts();
        let headers = self.headers.clone();
        let string_counts: Vec<usize> = self.tracks.iter().map(|t| t.strings.len()).collect();
        for (ti, track) in self.tracks.iter_mut().enumerate() {
            let strings = string_counts[ti] as u8;
            for (mi, m) in track.measures.iter_mut().enumerate() {
                let h = &headers[mi];
                let before = m.beats.len();
                m.beats.retain(|b| b.start >= h.start && b.start < h.end());
                fixes += before - m.beats.len();
                m.sort_beats();
                // Merge beats that start at the same tick.
                let mut merged: Vec<Beat> = Vec::with_capacity(m.beats.len());
                for b in m.beats.drain(..) {
                    if let Some(last) = merged.last_mut()
                        && last.start == b.start
                    {
                        for (v, nv) in last.voices.iter_mut().zip(b.voices) {
                            if v.empty && !nv.empty {
                                *v = nv;
                            }
                        }
                        fixes += 1;
                        continue;
                    }
                    merged.push(b);
                }
                m.beats = merged;
                for b in &mut m.beats {
                    for v in &mut b.voices {
                        let n = v.notes.len();
                        v.notes.retain(|note| note.string >= 1 && note.string <= strings);
                        // one note per string per voice
                        let mut seen = 0u32;
                        v.notes.retain(|note| {
                            let bit = 1u32 << (note.string.min(31));
                            let dup = seen & bit != 0;
                            seen |= bit;
                            !dup
                        });
                        for note in &mut v.notes {
                            note.velocity = note.velocity.clamp(velocity::MIN, 127);
                        }
                        fixes += n - v.notes.len();
                    }
                }
                if m.beats.is_empty() {
                    fill_with_rests(m, h.start, h.length());
                    fixes += 1;
                }
            }
        }
        fixes
    }

    /// Iterate (measure index, beat index) over all beats of a track.
    pub fn beats_of(&self, track: usize) -> impl Iterator<Item = (usize, usize, &Beat)> {
        self.tracks[track].measures.iter().enumerate().flat_map(|(mi, m)| m.beats.iter().enumerate().map(move |(bi, b)| (mi, bi, b)))
    }
}

/// Replace a measure's content with rests that exactly fill `length`.
pub fn fill_with_rests(m: &mut Measure, start: Tick, length: Tick) {
    m.beats.clear();
    let mut pos = start;
    for d in Duration::split(length) {
        m.beats.push(Beat::rest(pos, d));
        pos += d.ticks();
    }
}

#[cfg(test)]
mod pitch_position_tests {
    use super::*;

    #[test]
    fn position_for_pitch_prefers_caret_string_then_lowest_fret() {
        let t = Track::new("g", 1, &crate::tuning::GUITAR_STANDARD);
        // E4 (64): open high E string
        assert_eq!(t.position_for_pitch(64, 1, &[]), Some((1, 0)));
        // preferred string 2 can play it at fret 5
        assert_eq!(t.position_for_pitch(64, 2, &[]), Some((2, 5)));
        // preferred string too high for A2 (45): lowest fret elsewhere = string 5 open
        assert_eq!(t.position_for_pitch(45, 1, &[]), Some((5, 0)));
        // string 5 occupied: E string fret 5
        assert_eq!(t.position_for_pitch(45, 1, &[5]), Some((6, 5)));
        // below the lowest string: impossible
        assert_eq!(t.position_for_pitch(30, 1, &[]), None);
    }
}

#[cfg(test)]
mod track_list_tests {
    use super::*;

    fn three_tracks() -> Song {
        let mut s = Song::new_default();
        for name in ["B", "C"] {
            let id = s.next_channel_id();
            s.channels.push(Channel::new(id, 33));
            let mut t = s.tracks[0].clone();
            t.name = name.into();
            t.channel_id = id;
            s.tracks.push(t);
        }
        s.tracks[0].name = "A".into();
        s
    }

    fn names(s: &Song) -> Vec<&str> {
        s.tracks.iter().map(|t| t.name.as_str()).collect()
    }

    #[test]
    fn move_duplicate_remove() {
        let mut s = three_tracks();
        assert!(s.move_track(2, 0));
        assert_eq!(names(&s), ["C", "A", "B"]);
        assert!(!s.move_track(0, 9));

        let i = s.duplicate_track(1).unwrap();
        assert_eq!(names(&s), ["C", "A", "A (copy)", "B"]);
        assert_ne!(s.tracks[i].channel_id, s.tracks[1].channel_id, "own channel");
        assert_eq!(s.channel(s.tracks[i].channel_id).unwrap().program, s.channel(s.tracks[1].channel_id).unwrap().program);

        let copy_channel = s.tracks[i].channel_id;
        assert!(s.remove_track(i));
        assert!(s.channel(copy_channel).is_none(), "unused channel removed");
        while s.tracks.len() > 1 {
            assert!(s.remove_track(0));
        }
        assert!(!s.remove_track(0), "last track stays");
    }
}
