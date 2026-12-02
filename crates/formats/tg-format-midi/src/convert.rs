//! Conversion of parsed SMF events into a [`Song`] (port of TuxGuitar's
//! `MidiSongReader`).
//!
//! Pipeline:
//! 1. [`gather`]: pair note-on/off per (MIDI track, channel) "line", collect
//!    tempo / time signature / key signature / marker meta events and the
//!    first program and controller values of every channel.
//! 2. [`build_headers`]: lay measures over the whole file length.
//! 3. [`Grid::quantize`]: snap note starts and ends to the grid. Each window
//!    of two grid steps is snapped to straight or triplet positions,
//!    whichever fits the note onsets in it best.
//! 4. [`build_beats`]: cut the line at every note start/end and barline; each
//!    segment holds the notes sounding in it (continuations are tied) and is
//!    split into notatable durations ([`split_span`]); gaps become rests, so
//!    every measure is filled exactly.
//! 5. [`assign_strings`]: pick a tuning for the pitch range and put every
//!    note on the free string with the lowest fret, keeping tied notes on
//!    their string.
//!
//! Differences from TuxGuitar (bugs fixed / behaviour improved):
//! - Java made one track per MIDI *track*, so a format 0 file (or any track
//!   using several channels) collapsed into a single track and single
//!   channel. Here every (track, channel) pair is its own track.
//! - Java matched an already-sounding note by pitch only (any channel) and
//!   ignored the repeated note-on, merging the two notes into one. A repeated
//!   note-on now ends the previous note and starts a new one.
//! - Note-on with key 0 was ignored; MIDI velocity was replaced by a fixed 64.
//!   Both are kept now.
//! - Transposition was applied to drum keys too (changing the instrument).
//! - Strings were allocated per beat without regard to ties, then invalid
//!   ties were "fixed" afterwards. Tied notes now stay on their string.
//! - The fallback tuning (no preset fits the range) could produce negative or
//!   descending string values; it is now always valid.
//! - `Math.abs(QUARTER * tick / resolution)` could overflow; ticks are
//!   saturated before conversion and the song length is capped.
//! - Notes still sounding at the end of a track were dropped; they are now
//!   closed at the track's last tick.

use std::collections::{HashMap, HashSet};

use tg_model::{
    Beat, Channel, Clef, Division, Duration, Marker, Measure, MeasureHeader, Note, NoteValue, QUARTER, Song, Tempo, Tick, TimeSignature,
    Track, Voice, WHOLE, from_midi_ticks, tuning, velocity,
};

use crate::smf::{EventKind, Smf, Timing};
use crate::{ImportSettings, MidiImportError};

/// Measures created at most; events after the last one are dropped.
const MAX_MEASURES: usize = 8192;
/// Song length cap (about 2.3 hours of 4/4 at 120 BPM). With the measure cap
/// this bounds the number of rest beats a crafted file (e.g. 255/1 measures)
/// can make us allocate.
const MAX_LENGTH: Tick = 4096 * WHOLE;
/// Song tracks created at most.
const MAX_TRACKS: usize = 128;
/// GM percussion channel (channel 10).
const PERCUSSION_CHANNEL: u8 = 9;
/// Max fret used to choose a tuning (TuxGuitar's default track max fret).
const TUNING_MAX_FRET: i32 = 24;
const SIXTY_FOURTH: Tick = WHOLE / 64;

pub fn convert(smf: &Smf, settings: &ImportSettings) -> Result<Song, MidiImportError> {
    let g = gather(smf, settings);
    if g.lines.iter().all(|l| l.notes.is_empty()) {
        return Err(MidiImportError::Empty);
    }
    let grid = Grid::new(settings);

    let raw_end = g
        .lines
        .iter()
        .flat_map(|l| l.notes.iter().map(|n| n.end.max(n.start + 1)))
        .chain(g.tempos.iter().map(|e| e.0 + 1))
        .chain(g.time_sigs.iter().map(|e| e.0 + 1))
        .max()
        .unwrap_or(1);
    let mut headers = build_headers(&g.time_sigs, raw_end);

    // Quantize every line, then make sure a note snapped onto the very end of
    // the song still has a measure to live in.
    let lines: Vec<&Line> = g.lines.iter().filter(|l| !l.notes.is_empty()).take(MAX_TRACKS).collect();
    let mut quantized: Vec<Quantized> = lines.iter().map(|l| grid.quantize(&headers, &l.notes)).collect();
    let song_end = headers.last().map_or(0, |h| h.end());
    if quantized.iter().any(|(q, _)| q.iter().any(|&(s, _)| s == song_end)) && headers.len() < MAX_MEASURES && song_end < MAX_LENGTH {
        let last = headers.last().cloned().unwrap_or_default();
        headers.push(MeasureHeader { start: last.end(), time_signature: last.time_signature, ..Default::default() });
    }
    apply_tempos(&mut headers, &g.tempos);
    apply_markers(&mut headers, &g.markers);
    let keys = key_signatures(&headers, &g.keys);

    let mut song = Song::empty();
    song.info.name = g.song_name.clone().unwrap_or_default();
    song.info.copyright = g.copyright.clone().unwrap_or_default();

    // One Channel per used MIDI channel, in order of first use.
    let mut channel_ids: [Option<u16>; 16] = [None; 16];
    for line in &lines {
        let ch = line.channel as usize;
        if channel_ids[ch].is_none() {
            let id = song.channels.len() as u16 + 1;
            channel_ids[ch] = Some(id);
            song.channels.push(g.setups[ch].to_channel(id, line.channel == PERCUSSION_CHANNEL));
        }
    }

    let multi_channel_tracks: HashSet<usize> = {
        let mut seen = HashSet::new();
        lines.iter().filter(|l| !seen.insert(l.track)).map(|l| l.track).collect()
    };

    for (line, (q, triplet_windows)) in lines.iter().zip(quantized.iter_mut()) {
        let percussion = line.channel == PERCUSSION_CHANNEL;
        let notes = finish_notes(line, q, triplet_windows, &grid, &headers, percussion);

        let strings: Vec<u8> = if percussion {
            tuning::DRUMS.to_vec()
        } else {
            let lo = notes.iter().map(|n| n.pitch).min().unwrap_or(40);
            let hi = notes.iter().map(|n| n.pitch).max().unwrap_or(64);
            choose_tuning(lo, hi)
        };
        let channel_id = channel_ids[line.channel as usize].unwrap_or(1);
        let mut track = Track::new(track_name(&g, line, &song, channel_id, &multi_channel_tracks), channel_id, &strings);
        let clef = if !percussion && strings.iter().copied().max().unwrap_or(0) < 50 { Clef::Bass } else { Clef::Treble };

        let is_point = |p: Tick| grid.is_point(&headers, triplet_windows, p);
        let beats = build_beats(&notes, &headers, &is_point);
        let assigned = assign_strings(&beats, &strings, track.max_fret, percussion);
        track.measures = (0..headers.len()).map(|i| Measure { clef, key_signature: keys[i], beats: Vec::new() }).collect();
        for (b, notes) in beats.iter().zip(assigned) {
            let mut beat = Beat::new(b.start);
            beat.voices[0] = Voice { notes, ..Voice::rest(b.duration) };
            track.measures[b.measure].beats.push(beat);
        }
        song.tracks.push(track);
    }

    song.headers = headers;
    song.update_starts();
    song.normalize();
    Ok(song)
}

// ---------------------------------------------------------------------------
// 1. Event gathering
// ---------------------------------------------------------------------------

struct RawNote {
    start: Tick,
    end: Tick,
    /// Pitch after transposition (melodic) or drum key (percussion).
    pitch: u8,
    velocity: u8,
}

/// The notes of one MIDI channel inside one MIDI track.
struct Line {
    track: usize,
    channel: u8,
    notes: Vec<RawNote>,
}

/// First value (earliest tick) of a channel setting.
type First = Option<(Tick, u8)>;

#[derive(Default)]
struct ChannelSetup {
    program: First,
    volume: First,
    balance: First,
    chorus: First,
    reverb: First,
    phaser: First,
    tremolo: First,
}

fn set_first(slot: &mut First, tick: Tick, value: u8) {
    if slot.is_none_or(|(t, _)| tick < t) {
        *slot = Some((tick, value));
    }
}

impl ChannelSetup {
    fn control(&mut self, tick: Tick, controller: u8, value: u8) {
        let slot = match controller {
            7 => &mut self.volume,
            10 => &mut self.balance,
            91 => &mut self.reverb,
            92 => &mut self.tremolo,
            93 => &mut self.chorus,
            95 => &mut self.phaser,
            _ => return,
        };
        set_first(slot, tick, value);
    }

    fn to_channel(&self, id: u16, percussion: bool) -> Channel {
        let program = self.program.map_or(0, |v| v.1);
        let mut c = if percussion { Channel::percussion(id) } else { Channel::new(id, program) };
        let get = |f: First, default: u8| f.map_or(default, |v| v.1);
        c.volume = get(self.volume, 127);
        c.balance = get(self.balance, 64);
        c.chorus = get(self.chorus, 0);
        c.reverb = get(self.reverb, 0);
        c.phaser = get(self.phaser, 0);
        c.tremolo = get(self.tremolo, 0);
        c
    }
}

#[derive(Default)]
struct Gathered {
    song_name: Option<String>,
    copyright: Option<String>,
    track_names: HashMap<usize, String>,
    tempos: Vec<(Tick, u32)>,
    time_sigs: Vec<(Tick, TimeSignature)>,
    keys: Vec<(Tick, i8)>,
    markers: Vec<(Tick, String)>,
    setups: [ChannelSetup; 16],
    lines: Vec<Line>,
}

fn to_precise(timing: Timing, tick: u64) -> Tick {
    let tick = tick.min(crate::smf::MAX_TICK);
    match timing {
        // tick <= 2^40, so `tick * QUARTER` cannot overflow.
        Timing::Ppq(ppq) => from_midi_ticks(tick as i64, ppq as i64),
        // SMPTE time is absolute: map it to quarters at a fixed 120 BPM
        // (2 quarters per second). 29 means 29.97 drop-frame.
        Timing::Smpte { fps, subframes } => {
            let (num, den) = if fps == 29 { (200u128, 2997 * subframes as u128) } else { (2, fps as u128 * subframes as u128) };
            ((tick as u128 * QUARTER as u128 * num + den / 2) / den) as Tick
        }
    }
}

fn gather(smf: &Smf, settings: &ImportSettings) -> Gathered {
    let mut g = Gathered::default();
    let smpte = matches!(smf.timing, Timing::Smpte { .. });
    for (ti, events) in smf.tracks.iter().enumerate() {
        let mut line_of: [Option<usize>; 16] = [None; 16];
        // open[channel][key] = index of the sounding note in its line
        let mut open = vec![[None::<usize>; 128]; 16];
        let mut track_end = 0;
        let mut i = 0;
        while i < events.len() {
            let tick = events[i].tick;
            let mut j = i;
            while j < events.len() && events[j].tick == tick {
                j += 1;
            }
            let group = &events[i..j];
            let t = to_precise(smf.timing, tick);
            track_end = t;
            // Note-offs first, so an off and an on at the same tick do not
            // close the new note (same as TuxGuitar).
            for e in group {
                if let EventKind::NoteOff { channel, key } = e.kind {
                    let ch = channel as usize;
                    if let (Some(line), Some(n)) = (line_of[ch], open[ch][key as usize].take()) {
                        g.lines[line].notes[n].end = t;
                    }
                }
            }
            for e in group {
                match &e.kind {
                    EventKind::NoteOn { channel, key, velocity } => {
                        let ch = *channel as usize;
                        let percussion = *channel == PERCUSSION_CHANNEL;
                        let pitch = if percussion { *key as i32 } else { *key as i32 + settings.transpose as i32 };
                        let Ok(pitch) = u8::try_from(pitch) else {
                            continue;
                        };
                        if pitch > 127 {
                            continue;
                        }
                        let line = *line_of[ch].get_or_insert_with(|| {
                            g.lines.push(Line { track: ti, channel: *channel, notes: Vec::new() });
                            g.lines.len() - 1
                        });
                        let notes = &mut g.lines[line].notes;
                        if let Some(n) = open[ch][*key as usize] {
                            if notes[n].start == t {
                                continue; // duplicated note-on at the same tick
                            }
                            notes[n].end = t; // re-attack ends the sounding note
                        }
                        open[ch][*key as usize] = Some(notes.len());
                        notes.push(RawNote { start: t, end: t, pitch, velocity: *velocity });
                    }
                    EventKind::ProgramChange { channel, program } => {
                        set_first(&mut g.setups[*channel as usize].program, t, *program);
                    }
                    EventKind::ControlChange { channel, controller, value } => {
                        g.setups[*channel as usize].control(t, *controller, *value);
                    }
                    // SMPTE timing is absolute; tempo events do not move it.
                    EventKind::Tempo(usq) if !smpte => g.tempos.push((t, *usq)),
                    EventKind::TimeSignature { numerator, denominator_pow } => {
                        let denominator = match denominator_pow {
                            0 => NoteValue::Whole,
                            1 => NoteValue::Half,
                            3 => NoteValue::Eighth,
                            4 => NoteValue::Sixteenth,
                            5 => NoteValue::ThirtySecond,
                            6 => NoteValue::SixtyFourth,
                            _ => NoteValue::Quarter,
                        };
                        g.time_sigs.push((t, TimeSignature::new(*numerator, denominator)));
                    }
                    EventKind::KeySignature { sharps, .. } => g.keys.push((t, (*sharps).clamp(-7, 7))),
                    EventKind::Marker(text) if !text.is_empty() => g.markers.push((t, text.clone())),
                    // The first track's name is the song name (TuxGuitar).
                    EventKind::TrackName(name) if !name.is_empty() => {
                        if ti == 0 {
                            g.song_name.get_or_insert_with(|| name.clone());
                        } else {
                            g.track_names.entry(ti).or_insert_with(|| name.clone());
                        }
                    }
                    EventKind::Copyright(text) if !text.is_empty() => {
                        g.copyright.get_or_insert_with(|| text.clone());
                    }
                    _ => {}
                }
            }
            i = j;
        }
        // Close notes still sounding at the end of the track.
        for (ch, keys) in open.iter().enumerate() {
            if let Some(line) = line_of[ch] {
                for n in keys.iter().flatten() {
                    g.lines[line].notes[*n].end = track_end;
                }
            }
        }
    }
    g
}

fn track_name(g: &Gathered, line: &Line, song: &Song, channel_id: u16, multi: &HashSet<usize>) -> String {
    let instrument = song.channel(channel_id).map(|c| c.name.clone()).unwrap_or_default();
    match g.track_names.get(&line.track) {
        Some(name) if multi.contains(&line.track) => format!("{name} ({instrument})"),
        Some(name) => name.clone(),
        None => instrument,
    }
}

// ---------------------------------------------------------------------------
// 2. Measures
// ---------------------------------------------------------------------------

/// Lay measures from 0 until `end` is covered. A time signature event takes
/// effect from the start of the measure containing it (as in TuxGuitar).
fn build_headers(time_sigs: &[(Tick, TimeSignature)], end: Tick) -> Vec<MeasureHeader> {
    let mut events = time_sigs.to_vec();
    events.sort_by_key(|e| e.0);
    let mut headers = Vec::new();
    let mut pos = 0;
    let mut ts = TimeSignature::default();
    let mut i = 0;
    while headers.len() < MAX_MEASURES {
        while i < events.len() && events[i].0 < pos + ts.measure_length() {
            ts = events[i].1;
            i += 1;
        }
        headers.push(MeasureHeader { start: pos, time_signature: ts, ..Default::default() });
        pos += ts.measure_length();
        if pos >= end || pos >= MAX_LENGTH {
            break;
        }
    }
    headers
}

/// Index of the measure containing `tick`, if any.
fn measure_at(headers: &[MeasureHeader], tick: Tick) -> Option<usize> {
    if tick < 0 || headers.last().is_none_or(|h| tick >= h.end()) {
        return None;
    }
    Some(match headers.binary_search_by_key(&tick, |h| h.start) {
        Ok(i) => i,
        Err(i) => i - 1,
    })
}

/// The tempo of a measure is the last tempo event before its end (TuxGuitar
/// semantics: the model has one tempo per measure).
fn apply_tempos(headers: &mut [MeasureHeader], tempos: &[(Tick, u32)]) {
    let mut events = tempos.to_vec();
    events.sort_by_key(|e| e.0);
    let mut tempo = Tempo::default();
    let mut i = 0;
    for h in headers {
        while i < events.len() && events[i].0 < h.end() {
            tempo = Tempo::from_usq(events[i].1);
            i += 1;
        }
        h.tempo = tempo;
    }
}

fn apply_markers(headers: &mut [MeasureHeader], markers: &[(Tick, String)]) {
    for (tick, title) in markers {
        if let Some(i) = measure_at(headers, *tick)
            && headers[i].marker.is_none()
        {
            headers[i].marker = Some(Marker { title: title.clone(), color: Default::default() });
        }
    }
}

fn key_signatures(headers: &[MeasureHeader], keys: &[(Tick, i8)]) -> Vec<i8> {
    let mut events = keys.to_vec();
    events.sort_by_key(|e| e.0);
    let mut key = 0;
    let mut i = 0;
    headers
        .iter()
        .map(|h| {
            while i < events.len() && events[i].0 < h.end() {
                key = events[i].1;
                i += 1;
            }
            key
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 3. Quantization
// ---------------------------------------------------------------------------

/// (measure index, window index inside the measure)
type WindowKey = (usize, i64);
/// Snapped (start, end) per note, and the windows using the triplet grid.
type Quantized = (Vec<(Tick, Tick)>, HashSet<WindowKey>);

struct Grid {
    /// Straight step.
    s: Tick,
    /// Triplet step (`2s/3`), if triplets are enabled.
    t: Option<Tick>,
    /// Window length (`2s` = `3t`); windows start at every measure start.
    w: Tick,
}

struct Window {
    key: WindowKey,
    start: Tick,
    end: Tick,
    /// A window cut short by the end of its measure only uses the straight
    /// grid (plus the barline).
    full: bool,
}

impl Grid {
    fn new(settings: &ImportSettings) -> Self {
        let value = settings.grid.clamp(NoteValue::Half, NoteValue::SixtyFourth);
        let s = value.ticks();
        Grid { s, t: settings.triplets.then_some(s * 2 / 3), w: 2 * s }
    }

    fn window(&self, headers: &[MeasureHeader], p: Tick) -> Option<Window> {
        let mi = measure_at(headers, p)?;
        let h = &headers[mi];
        let k = (p - h.start) / self.w;
        let start = h.start + k * self.w;
        let end = (start + self.w).min(h.end());
        Some(Window { key: (mi, k), start, end, full: end - start == self.w })
    }

    fn snap(p: Tick, win: &Window, step: Tick) -> Tick {
        (win.start + (p - win.start + step / 2) / step * step).min(win.end)
    }

    /// Snap note starts and ends; returns the snapped notes and the set of
    /// windows that use the triplet grid.
    ///
    /// The grid of a window is decided by the note *onsets* in it only: note
    /// ends are much less precise in played MIDI, and a single ragged end
    /// would otherwise often happen to sit closer to a triplet position. A
    /// window turns triplet only when that halves the snapping error.
    fn quantize(&self, headers: &[MeasureHeader], notes: &[RawNote]) -> Quantized {
        let mut errors: HashMap<WindowKey, (i64, i64)> = HashMap::new();
        if let Some(t) = self.t {
            for p in notes.iter().map(|n| n.start) {
                let Some(win) = self.window(headers, p) else {
                    continue;
                };
                if !win.full {
                    continue;
                }
                let e = errors.entry(win.key).or_insert((0, 0));
                e.0 = e.0.saturating_add((p - Self::snap(p, &win, self.s)).abs());
                e.1 = e.1.saturating_add((p - Self::snap(p, &win, t)).abs());
            }
        }
        let triplet: HashSet<WindowKey> = errors.into_iter().filter(|(_, (es, et))| et.saturating_mul(2) < *es).map(|(k, _)| k).collect();
        let snap = |p: Tick| match self.window(headers, p) {
            None => p,
            Some(win) => Self::snap(p, &win, self.step(&win, &triplet)),
        };
        (notes.iter().map(|n| (snap(n.start), snap(n.end))).collect(), triplet)
    }

    fn step(&self, win: &Window, triplet: &HashSet<WindowKey>) -> Tick {
        match self.t {
            Some(t) if triplet.contains(&win.key) => t,
            _ => self.s,
        }
    }

    /// End of a note that collapsed to zero length: one grid step (of its
    /// window's grid) after its start, never past the window.
    fn min_end(&self, headers: &[MeasureHeader], triplet: &HashSet<WindowKey>, start: Tick) -> Option<Tick> {
        let win = self.window(headers, start)?;
        Some((start + self.step(&win, triplet)).min(win.end))
    }

    /// Whether a beat may start at `p`: a window boundary, a point of its
    /// window's triplet grid, or any sixty-fourth inside a straight window.
    /// Durations are only chosen so that they end on such points, which
    /// guarantees the rest of a span can always be filled exactly.
    fn is_point(&self, headers: &[MeasureHeader], triplet: &HashSet<WindowKey>, p: Tick) -> bool {
        match self.window(headers, p) {
            None => true,
            Some(win) => {
                let unit = match self.t {
                    Some(t) if triplet.contains(&win.key) => t,
                    _ => SIXTY_FOURTH,
                };
                (p - win.start) % unit == 0
            }
        }
    }
}

struct QNote {
    start: Tick,
    end: Tick,
    pitch: u8,
    velocity: u8,
}

/// Turn quantized positions into final notes: give collapsed notes a minimum
/// length and drop notes outside the song. Drums are one-shots, so a drum
/// note lasts until the next drum onset or the end of its measure, whatever
/// its MIDI length: no rests between hits and no tied drum notes.
fn finish_notes(
    line: &Line,
    q: &[(Tick, Tick)],
    triplet: &HashSet<WindowKey>,
    grid: &Grid,
    headers: &[MeasureHeader],
    percussion: bool,
) -> Vec<QNote> {
    let mut notes: Vec<QNote> = line
        .notes
        .iter()
        .zip(q)
        .filter_map(|(raw, &(start, end))| {
            let end = if end > start { end } else { grid.min_end(headers, triplet, start)? };
            (end > start).then_some(QNote { start, end, pitch: raw.pitch, velocity: raw.velocity })
        })
        .collect();
    notes.sort_by_key(|n| (n.start, n.pitch));
    if percussion {
        let mut starts: Vec<Tick> = notes.iter().map(|n| n.start).collect();
        starts.dedup();
        for n in &mut notes {
            let i = starts.partition_point(|&s| s <= n.start);
            let measure_end = measure_at(headers, n.start).map_or(n.end, |m| headers[m].end());
            n.end = starts.get(i).map_or(measure_end, |&next| next.min(measure_end));
        }
    }
    notes
}

// ---------------------------------------------------------------------------
// 4. Beats and durations
// ---------------------------------------------------------------------------

struct PNote {
    /// Index of the source note (identifies a note across tied beats).
    id: usize,
    pitch: u8,
    velocity: u8,
    tied: bool,
}

struct PBeat {
    start: Tick,
    measure: usize,
    duration: Duration,
    notes: Vec<PNote>,
}

/// Cut a line into beats covering every measure exactly.
fn build_beats(notes: &[QNote], headers: &[MeasureHeader], is_point: &dyn Fn(Tick) -> bool) -> Vec<PBeat> {
    let song_end = headers.last().map_or(0, |h| h.end());
    let mut points: Vec<Tick> = headers
        .iter()
        .map(|h| h.start)
        .chain([song_end])
        .chain(notes.iter().flat_map(|n| [n.start, n.end]).filter(|&p| p <= song_end))
        .collect();
    points.sort_unstable();
    points.dedup();

    let mut out = Vec::new();
    let mut active: Vec<usize> = Vec::new();
    let mut next = 0;
    let mut mi = 0;
    for pair in points.windows(2) {
        let (x, y) = (pair[0], pair[1]);
        while mi + 1 < headers.len() && headers[mi + 1].start <= x {
            mi += 1;
        }
        active.retain(|&i| notes[i].end > x);
        while next < notes.len() && notes[next].start <= x {
            if notes[next].end > x {
                active.push(next);
            }
            next += 1;
        }
        // One note per pitch; keep the longest (only zero-length fixes can
        // make two notes of the same pitch overlap).
        let mut sounding: Vec<usize> = Vec::with_capacity(active.len());
        for &i in &active {
            match sounding.iter().position(|&j| notes[j].pitch == notes[i].pitch) {
                Some(k) if notes[i].end > notes[sounding[k]].end => sounding[k] = i,
                Some(_) => {}
                None => sounding.push(i),
            }
        }
        let mut pos = x;
        for (k, duration) in split_span(x, y, headers[mi].start, is_point).into_iter().enumerate() {
            let notes = sounding
                .iter()
                .map(|&i| PNote { id: i, pitch: notes[i].pitch, velocity: notes[i].velocity, tied: k > 0 || notes[i].start < x })
                .collect();
            out.push(PBeat { start: pos, measure: mi, duration, notes });
            pos += duration.ticks();
        }
    }
    out
}

/// Split the span `a..b` (inside the measure starting at `mstart`) into
/// durations: greedily the longest straight, dotted or triplet value that is
/// suitably aligned (see [`fits`]) and ends on a grid point (`is_point`), so
/// e.g. 7/16..16/16 becomes 1/16 + 1/2, not 1/2 + 1/16. Since consecutive
/// grid points are always one notatable step apart, the span is always
/// filled exactly.
fn split_span(a: Tick, b: Tick, mstart: Tick, is_point: &dyn Fn(Tick) -> bool) -> Vec<Duration> {
    let mut out = Vec::new();
    let mut p = a;
    while p < b {
        let (r, off) = (b - p, p - mstart);
        let pick = CANDIDATES.with(|c| {
            c.iter().copied().find(|d| {
                let len = d.ticks();
                len <= r && fits(d, off) && (p + len == b || is_point(p + len))
            })
        });
        match pick {
            Some(d) => {
                out.push(d);
                p += d.ticks();
            }
            None => {
                // Unreachable for spans between grid points; stay total anyway.
                out.extend(Duration::split(r));
                break;
            }
        }
    }
    out
}

thread_local! {
    /// Plain, dotted and triplet values, longest first (no double dots, like
    /// TuxGuitar's importer).
    static CANDIDATES: Vec<Duration> = {
        let mut c: Vec<Duration> = NoteValue::ALL
            .iter()
            .flat_map(|&v| {
                let mut ds = vec![Duration::new(v), Duration::new(v).with_dots(true, false)];
                if v != NoteValue::Whole {
                    ds.push(Duration::new(v).with_division(Division::TRIPLET));
                }
                ds
            })
            .collect();
        c.sort_by_key(|d| std::cmp::Reverse(d.ticks()));
        c
    };
}

/// Readability rule for a duration starting `off` ticks into its measure.
/// Values of a quarter or longer start on a beat. Shorter plain values may
/// start on half their length (a syncopated eighth on a sixteenth) and
/// dotted ones on their base value, but neither may cross a beat. Triplets
/// start on their own length and stay inside their group (3 in the time of 2).
fn fits(d: &Duration, off: Tick) -> bool {
    let len = d.ticks();
    let base = d.value.ticks();
    let within = |block: Tick| off / block == (off + len - 1) / block;
    if !d.division.is_normal() {
        off % len == 0 && within(2 * base)
    } else if base >= QUARTER {
        off % QUARTER == 0
    } else if d.dotted {
        off % base == 0 && within(QUARTER)
    } else {
        off % (len / 2) == 0 && within(QUARTER)
    }
}

// ---------------------------------------------------------------------------
// 5. Strings
// ---------------------------------------------------------------------------

/// Pick the first TuxGuitar priority tuning covering the pitch range, else
/// build an evenly spaced one (fixed: Java's fallback could go negative).
fn choose_tuning(lo: u8, hi: u8) -> Vec<u8> {
    const PRIORITY: [&[u8]; 5] =
        [&tuning::GUITAR_STANDARD, &tuning::GUITAR_DROP_D, &tuning::GUITAR_7_STRING, &tuning::BASS_4_STANDARD, &tuning::BASS_5_STANDARD];
    let (lo, hi) = (lo as i32, hi as i32);
    for t in PRIORITY {
        let lowest = t.iter().copied().min().unwrap_or(0) as i32;
        let highest = t.iter().copied().max().unwrap_or(0) as i32;
        if lo >= lowest && hi - TUNING_MAX_FRET <= highest {
            return t.to_vec();
        }
    }
    let needed = (hi - TUNING_MAX_FRET - lo).max(0);
    let mut count = 6;
    let mut spacing = (needed + count - 2) / (count - 1);
    if spacing > 5 {
        count = 7;
        spacing = (needed + count - 2) / (count - 1);
    }
    let spacing = spacing.max(5);
    (0..count).rev().map(|i| (lo + spacing * i).clamp(0, 127) as u8).collect()
}

/// Preferred string per drum key (TuxGuitar's `TGDrumMap`); default 1.
fn drum_string(key: u8) -> u8 {
    match key {
        35 | 36 => 6,
        41 | 43 | 45 => 5,
        37 | 38 | 40 | 47 => 4,
        48 | 50 => 3,
        42 | 44 | 46 | 51 | 53 | 59 => 2,
        _ => 1,
    }
}

/// Place the notes of every beat on strings. Tied notes keep the string of
/// the note they continue (or are dropped with it); new notes take the free
/// string with the lowest fret, highest pitch first. Notes that fit nowhere
/// are dropped.
fn assign_strings(beats: &[PBeat], strings: &[u8], max_fret: u8, percussion: bool) -> Vec<Vec<Note>> {
    let make = |n: &PNote, string: usize, fret: u8| Note {
        tied: n.tied,
        velocity: n.velocity.clamp(velocity::MIN, 127),
        ..Note::new(string as u8, fret)
    };
    let fret_on = |pitch: u8, string: usize| -> Option<u8> {
        if percussion {
            return Some(pitch);
        }
        let fret = pitch.checked_sub(strings[string - 1])?;
        (fret <= max_fret).then_some(fret)
    };

    let mut prev: HashMap<usize, usize> = HashMap::new();
    let mut out = Vec::with_capacity(beats.len());
    for beat in beats {
        let mut used = vec![false; strings.len() + 1]; // 1-based
        let mut current = HashMap::new();
        let mut notes = Vec::new();
        for n in beat.notes.iter().filter(|n| n.tied) {
            if let Some(&s) = prev.get(&n.id)
                && !used[s]
                && let Some(fret) = fret_on(n.pitch, s)
            {
                used[s] = true;
                current.insert(n.id, s);
                notes.push(make(n, s, fret));
            }
        }
        let mut fresh: Vec<&PNote> = beat.notes.iter().filter(|n| !n.tied).collect();
        if percussion {
            fresh.sort_by_key(|n| drum_string(n.pitch));
        } else {
            fresh.sort_by_key(|n| std::cmp::Reverse(n.pitch));
        }
        for n in fresh {
            let string = if percussion {
                let preferred = drum_string(n.pitch) as usize;
                if preferred <= strings.len() && !used[preferred] {
                    Some(preferred)
                } else {
                    // Closest free string; the last one wins ties (Java `<=`).
                    (1..=strings.len()).filter(|&s| !used[s]).min_by_key(|&s| (s.abs_diff(preferred), usize::MAX - s))
                }
            } else {
                (1..=strings.len()).filter(|&s| !used[s]).filter_map(|s| fret_on(n.pitch, s).map(|f| (f, s))).min().map(|(_, s)| s)
            };
            if let Some(s) = string
                && let Some(fret) = fret_on(n.pitch, s)
            {
                used[s] = true;
                current.insert(n.id, s);
                notes.push(make(n, s, fret));
            }
        }
        notes.sort_by_key(|n| n.string);
        prev = current;
        out.push(notes);
    }
    out
}
