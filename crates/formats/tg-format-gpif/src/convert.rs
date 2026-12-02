//! [`Document`] -> [`tg_model::Song`] (port of TuxGuitar's `GPXDocumentParser`).
//!
//! Fixes vs TuxGuitar (besides model differences such as tick 0 song start):
//! * Dangling ids (beat, rhythm, note, voice, bar) are skipped / defaulted
//!   instead of throwing `NullPointerException`.
//! * Unknown `SimileMark` values looped forever; simile chains now always
//!   step backwards and stop at the first bar.
//! * Tempo: bars after a bar with several tempo automations inherited the
//!   *first* of them; they now inherit the last. Values are kept as floats
//!   with their real beat unit (eighth, dotted quarter, ...) instead of an
//!   integer quarter BPM; single-value automations are no longer ignored.
//! * Accent flags were compared with `==`, so combined flags (staccato +
//!   accent) were lost; they are now tested bit by bit.
//! * Trill fret used the note's `Midi` property even when absent (`-1`);
//!   the sounding pitch is now derived from string tuning + fret.
//! * Harmonic type `NoHarmonic` produced a natural harmonic; `Tap` and
//!   `Semi` now map to tapped / semi harmonics instead of natural.
//! * Bend / whammy curves could get out-of-order points (and the whammy
//!   middle-point condition had an operator-precedence bug); points are now
//!   sorted by position and de-duplicated.
//! * A second voice without a brush/pick stroke reset the first voice's
//!   stroke to "none"; strokes are only ever set, not cleared.
//! * Drum tracks with a stored tuning computed `key - string pitch` as the
//!   drum key; drum notes now always store the MIDI key in `fret`.
//! * Alternate ending 0 shifted by -1 (bit 31 in Java); only 1..=16 are used.
//! * Missing time signature / key in a master bar now inherits the previous
//!   bar's instead of resetting to 4/4 / C major.

use tg_model::*;

use crate::document::{self as gp, Document};
use crate::drums;

const PERCUSSION_MIDI_CHANNEL: i32 = 9;
/// GPIF bend/whammy offsets run 0..=100 along the note.
const GP_CURVE_POSITION: f64 = 100.0;
/// GPIF bend value of one quarter tone (100 = one whole tone).
const GP_BEND_QUARTER_TONE: f64 = 25.0;
/// GPIF whammy value of one semitone.
const GP_WHAMMY_SEMITONE: f64 = 50.0;
const WHAMMY_MAX_SEMITONES: i32 = 12;
/// GPIF ticks per quarter note used by trill speeds.
const GP_TICKS_PER_QUARTER: i32 = 480;
/// Brush speed used when the file gives only a direction.
const DEFAULT_STROKE_VALUE: u8 = 16;
const TRACK_MIN_OFFSET: i32 = -24;
const TRACK_MAX_OFFSET: i32 = 24;

pub fn to_song(doc: &Document) -> Song {
    let mut song = Song::empty();
    song.info = convert_info(&doc.score);
    let percussion = convert_tracks(doc, &mut song);
    convert_master_bars(doc, &mut song, &percussion);
    if song.tracks.is_empty() {
        let id = song.next_channel_id();
        song.channels.push(Channel::new(id, 25));
        song.tracks.push(Track::new("Track 1", id, &tuning::GUITAR_STANDARD));
    }
    if song.headers.is_empty() {
        song.push_measure();
    }
    song.update_starts();
    song.normalize();
    song
}

fn first_non_empty(values: &[&str]) -> String {
    values.iter().find(|v| !v.is_empty()).copied().unwrap_or_default().to_string()
}

fn convert_info(s: &gp::Score) -> SongInfo {
    let comments = [s.notices.as_str(), s.instructions.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
    SongInfo {
        name: s.title.clone(),
        artist: s.artist.clone(),
        album: s.album.clone(),
        author: first_non_empty(&[&s.words_and_music, &s.music]),
        copyright: s.copyright.clone(),
        writer: s.words.clone(),
        transcriber: s.tabber.clone(),
        comments,
        ..Default::default()
    }
}

// ------------------------------------------------------------------ tracks

/// Primary/secondary MIDI channel of a track (TuxGuitar's reader logic,
/// including its free-channel allocation for files that omit them).
fn resolve_channels(t: &gp::Track, used: &[(i32, i32)]) -> (i32, i32) {
    let free = |also_taken: Option<i32>| {
        (1..=used.len() as i32 * 2 + 18)
            .find(|&c| c != PERCUSSION_MIDI_CHANNEL && Some(c) != also_taken && !used.iter().any(|&(a, b)| a == c || b == c))
            .unwrap_or(1)
    };
    match (t.primary_channel, t.secondary_channel) {
        (Some(p), Some(s)) => (p, s),
        (Some(p), None) if p == PERCUSSION_MIDI_CHANNEL => (p, p),
        (Some(p), None) => (p, free(Some(p))),
        // Unusual GP7 file without channels: guess drums from the instrument set.
        (None, _) if t.drum_instrument_set && t.program == 0 => (PERCUSSION_MIDI_CHANNEL, PERCUSSION_MIDI_CHANNEL),
        (None, s) => {
            let p = free(None);
            (p, s.unwrap_or_else(|| free(Some(p))))
        }
    }
}

/// Create channels and tracks; returns whether each track is percussion.
fn convert_tracks(doc: &Document, song: &mut Song) -> Vec<bool> {
    let mut used_midi: Vec<(i32, i32)> = Vec::new();
    // Tracks on the same primary MIDI channel share one channel (TuxGuitar).
    let mut channel_by_midi: Vec<(i32, u16)> = Vec::new();
    let mut percussion = Vec::with_capacity(doc.tracks.len());

    for (index, gt) in doc.tracks.iter().enumerate() {
        let (primary, secondary) = resolve_channels(gt, &used_midi);
        used_midi.push((primary, secondary));
        let is_drum = primary == PERCUSSION_MIDI_CHANNEL;

        let channel_id = match channel_by_midi.iter().find(|(m, _)| *m == primary) {
            Some(&(_, id)) => id,
            None => {
                let id = song.next_channel_id();
                song.channels.push(if is_drum { Channel::percussion(id) } else { Channel::new(id, gt.program.clamp(0, 127) as u8) });
                channel_by_midi.push((primary, id));
                id
            }
        };

        let file_tuning: Option<Vec<u8>> = gt
            .tuning
            .as_ref()
            .filter(|t| !t.is_empty())
            .map(|t| t.iter().rev().take(Track::MAX_STRINGS).map(|&p| p.clamp(0, 127) as u8).collect());
        let strings: Vec<u8> = match (&file_tuning, is_drum) {
            (_, true) => tuning::DRUMS.to_vec(),
            (Some(t), false) => t.clone(),
            (None, false) => tuning::GUITAR_STANDARD.to_vec(),
        };
        let name = if gt.name.is_empty() { format!("Track {}", index + 1) } else { gt.name.clone() };
        let mut track = Track::new(name, channel_id, &strings);
        if file_tuning.is_some() && !is_drum {
            track.offset = gt.capo.clamp(TRACK_MIN_OFFSET, TRACK_MAX_OFFSET) as i8;
        }
        if let Some([r, g, b]) = gt.color {
            track.color = Color::rgb(r.clamp(0, 255) as u8, g.clamp(0, 255) as u8, b.clamp(0, 255) as u8);
        }
        if let Some((offset, text)) = &gt.lyrics {
            track.lyrics = Lyrics { from: offset.saturating_add(1).max(1) as u32, text: text.clone() };
        }
        song.tracks.push(track);
        percussion.push(is_drum);
    }
    percussion
}

// ------------------------------------------------------------- master bars

/// Tempo automations sorted by (bar, position).
struct TempoMap(Vec<(i32, f64, Tempo)>);

impl TempoMap {
    fn new(automations: &[gp::Automation]) -> Self {
        let mut points: Vec<(i32, f64, Tempo)> = automations
            .iter()
            .filter(|a| a.kind == "Tempo")
            .filter_map(|a| Some((a.bar, a.position, tempo_from_values(&a.values)?)))
            .collect();
        points.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        TempoMap(points)
    }

    /// Tempo of a measure: the first automation inside the bar (the model
    /// has one tempo per measure, as TuxGuitar), else the last one before it.
    fn at_bar(&self, bar: i32) -> Tempo {
        let idx = self.0.partition_point(|p| p.0 < bar);
        match self.0.get(idx) {
            Some(p) if p.0 == bar => p.2,
            _ if idx > 0 => self.0[idx - 1].2,
            _ => Tempo::default(),
        }
    }
}

/// GPIF tempo value: `"bpm unit"`, unit 1 = eighth, 2 = quarter,
/// 3 = dotted quarter, 4 = half, 5 = dotted half.
fn tempo_from_values(values: &[f64]) -> Option<Tempo> {
    let bpm = *values.first()?;
    if bpm <= 0.0 {
        return None;
    }
    let (base, dotted) = match values.get(1).map(|u| u.round() as i32).unwrap_or(2) {
        1 => (NoteValue::Eighth, false),
        3 => (NoteValue::Quarter, true),
        4 => (NoteValue::Half, false),
        5 => (NoteValue::Half, true),
        _ => (NoteValue::Quarter, false),
    };
    Some(Tempo { value: (bpm as f32).clamp(Tempo::MIN_BPM, Tempo::MAX_BPM), base, dotted })
}

fn time_signature(numerator: i32, denominator: i32) -> TimeSignature {
    let d = denominator.max(1) as u32;
    let value = NoteValue::from_denominator(d).unwrap_or_else(|| NoteValue::nearest(d));
    TimeSignature::new(numerator.clamp(1, 255) as u8, value)
}

fn triplet_feel(s: Option<&str>) -> TripletFeel {
    match s {
        Some("Triplet8th") => TripletFeel::Eighth,
        Some("Triplet16th") => TripletFeel::Sixteenth,
        _ => TripletFeel::None,
    }
}

fn convert_master_bars(doc: &Document, song: &mut Song, percussion: &[bool]) {
    let tempos = TempoMap::new(&doc.automations);
    let mut start: Tick = 0;
    let mut time_sig = TimeSignature::default();
    let mut key: i8 = 0;

    for (i, mb) in doc.master_bars.iter().enumerate() {
        if let Some((n, d)) = mb.time {
            time_sig = time_signature(n, d);
        }
        if let Some(k) = mb.key_accidentals {
            key = k.clamp(-7, 7) as i8;
        }
        let repeat_alternative = mb.alternate_endings.iter().filter(|&&e| (1..=16).contains(&e)).fold(0u16, |bits, &e| bits | 1 << (e - 1));
        let header = MeasureHeader {
            start,
            time_signature: time_sig,
            tempo: tempos.at_bar(i.try_into().unwrap_or(i32::MAX)),
            repeat_open: mb.repeat_start,
            // GPIF counts total passes; the model counts extra passes.
            repeat_close: if mb.repeat_end { mb.repeat_count.map_or(1, |c| c - 1).clamp(0, 255) as u8 } else { 0 },
            repeat_alternative,
            marker: mb.section.as_ref().map(|t| Marker { title: t.clone(), color: Color::RED }),
            triplet_feel: triplet_feel(mb.triplet_feel.as_deref()),
            line_break: false,
        };
        let length = header.length();
        song.headers.push(header);

        for t in 0..song.tracks.len() {
            let mut measure = Measure { key_signature: key, ..Default::default() };
            if let Some(bar) = resolve_bar(doc, i, t) {
                let ctx = BarContext {
                    doc,
                    gp_track: doc.tracks.get(t),
                    track: &song.tracks[t],
                    percussion: percussion.get(t).copied().unwrap_or(false),
                };
                ctx.convert_bar(bar, &mut measure, start, start + length);
            }
            if i == 0 {
                right_align_pickup(&mut measure, start + length);
            }
            song.tracks[t].measures.push(measure);
        }
        start += length;
    }
}

/// Bar of track `t` in master bar `i`, following simile marks ("repeat
/// previous bar(s)") backwards. Each step moves at least one bar back, so the
/// chain always terminates.
fn resolve_bar(doc: &Document, i: usize, t: usize) -> Option<&gp::Bar> {
    let bar_at = |idx: usize| doc.master_bars.get(idx)?.bar_ids.get(t).and_then(|id| doc.bars.get(id));
    let mut idx = i;
    let mut bar = bar_at(idx)?;
    loop {
        let back = match bar.simile.as_deref() {
            Some("Simple") => 1,
            Some("FirstOfDouble" | "SecondOfDouble") => 2,
            _ => return Some(bar),
        };
        idx = idx.checked_sub(back)?;
        bar = bar_at(idx)?;
    }
}

/// TuxGuitar right-aligns the content of an incomplete first measure
/// (anacrusis / pickup bar).
fn right_align_pickup(measure: &mut Measure, end: Tick) {
    let content_end =
        measure.beats.iter().flat_map(|b| b.voices.iter().filter(|v| !v.empty).map(move |v| b.start + v.duration.ticks())).max();
    if let Some(content_end) = content_end
        && content_end < end
    {
        let shift = end - content_end;
        for b in &mut measure.beats {
            b.start += shift;
        }
    }
}

// --------------------------------------------------------------- bar content

/// Grace notes are separate beats in GPIF but an effect of the following
/// note in the model.
struct GraceSource<'a> {
    beat: &'a gp::Beat,
    notes: Vec<&'a gp::Note>,
    duration: Duration,
}

impl GraceSource<'_> {
    fn grace_for(&self, note: &gp::Note) -> Option<Grace> {
        let g = self.notes.iter().find(|g| g.string == note.string)?;
        let fret = u8::try_from(g.fret?).ok()?;
        Some(Grace {
            fret,
            duration: match self.duration.value {
                NoteValue::Sixteenth => 3,
                NoteValue::ThirtySecond => 2,
                _ => 1,
            },
            velocity: dynamic_velocity(self.beat.dynamic.as_deref()),
            transition: if g.bend.enabled {
                GraceTransition::Bend
            } else if g.slide_flags.is_some() {
                GraceTransition::Slide
            } else if g.hopo_origin {
                GraceTransition::Hammer
            } else {
                GraceTransition::None
            },
            on_beat: self.beat.grace_notes.as_deref() == Some("OnBeat"),
            dead: g.muted,
        })
    }
}

struct BarContext<'a> {
    doc: &'a Document,
    gp_track: Option<&'a gp::Track>,
    track: &'a Track,
    percussion: bool,
}

impl<'a> BarContext<'a> {
    fn convert_bar(&self, bar: &gp::Bar, measure: &mut Measure, start: Tick, end: Tick) {
        measure.clef = match bar.clef.as_deref() {
            Some("F4") => Clef::Bass,
            Some("C3") => Clef::Alto,
            Some("C4") => Clef::Tenor,
            _ => Clef::Treble,
        };
        // GPIF has up to four voices; the model two. Keep the first two that
        // actually hold beats (TuxGuitar kept slots 0 and 1 even if unused).
        let voices = bar
            .voice_ids
            .iter()
            .filter(|&&id| id >= 0)
            .filter_map(|id| self.doc.voices.get(id))
            .filter(|v| !v.beat_ids.is_empty())
            .take(MAX_VOICES);
        for (slot, voice) in voices.enumerate() {
            self.convert_voice(voice, slot, measure, start, end);
        }
    }

    fn convert_voice(&self, voice: &'a gp::Voice, slot: usize, measure: &mut Measure, start: Tick, end: Tick) {
        let mut pos = start;
        let mut grace: Option<GraceSource<'a>> = None;
        for id in &voice.beat_ids {
            // Beats past the bar end are dropped by `Song::normalize` anyway;
            // stopping here also bounds work on hostile shared voices.
            if pos >= end {
                break;
            }
            let Some(gbeat) = self.doc.beats.get(id) else { continue };
            let duration = self.duration(gbeat);
            if gbeat.grace_notes.is_some() {
                // Back-to-back grace beats: only the last one is kept.
                grace = Some(GraceSource {
                    beat: gbeat,
                    notes: gbeat.note_ids.iter().filter_map(|n| self.doc.notes.get(n)).collect(),
                    duration,
                });
                continue;
            }

            let bi = match measure.beats.binary_search_by_key(&pos, |b| b.start) {
                Ok(i) => i,
                Err(i) => {
                    measure.beats.insert(i, Beat::new(pos));
                    i
                }
            };
            let beat = &mut measure.beats[bi];
            self.apply_beat_properties(gbeat, beat);
            beat.voices[slot] = Voice::rest(duration);

            let velocity = dynamic_velocity(gbeat.dynamic.as_deref());
            for nid in &gbeat.note_ids {
                let Some(gnote) = self.doc.notes.get(nid) else { continue };
                if let Some(note) = self.convert_note(gnote, gbeat, beat, velocity, grace.as_ref()) {
                    beat.voices[slot].notes.push(note);
                }
            }
            pos += duration.ticks();
            grace = None;
        }
    }

    fn duration(&self, beat: &gp::Beat) -> Duration {
        let default = gp::Rhythm::default();
        let r = beat.rhythm_id.and_then(|id| self.doc.rhythms.get(&id)).unwrap_or(&default);
        let value = match r.note_value.as_str() {
            "Whole" | "DoubleWhole" => NoteValue::Whole,
            "Half" => NoteValue::Half,
            "Eighth" => NoteValue::Eighth,
            "16th" => NoteValue::Sixteenth,
            "32nd" => NoteValue::ThirtySecond,
            "64th" | "128th" | "256th" => NoteValue::SixtyFourth,
            _ => NoteValue::Quarter,
        };
        let division = Division::sanitized(r.tuplet_num.clamp(0, 255) as u8, r.tuplet_den.clamp(0, 255) as u8);
        Duration::new(value).with_dots(r.dots == 1, r.dots >= 2).with_division(division)
    }

    fn apply_beat_properties(&self, gbeat: &gp::Beat, beat: &mut Beat) {
        let direction = |d: Option<&str>| match d {
            Some("Down") => Some(StrokeDirection::Down),
            Some("Up") => Some(StrokeDirection::Up),
            _ => None,
        };
        if let Some(dir) = direction(gbeat.brush.as_deref()) {
            beat.stroke = Stroke { direction: dir, value: DEFAULT_STROKE_VALUE };
        }
        match direction(gbeat.pick_stroke.as_deref()) {
            Some(StrokeDirection::Down) => beat.pick_stroke = PickStroke::Down,
            Some(StrokeDirection::Up) => beat.pick_stroke = PickStroke::Up,
            _ => {}
        }
        if beat.text.is_none() {
            beat.text = gbeat.text.clone();
        }
        if let Some(chord) = gbeat.chord_id.and_then(|id| self.chord(id)) {
            beat.chord = Some(chord);
        }
    }

    fn chord(&self, id: i32) -> Option<Chord> {
        let gc = self.gp_track?.chords.iter().find(|c| c.id == id)?;
        let n = gc.string_count;
        Some(Chord {
            name: gc.name.clone(),
            first_fret: gc.base_fret.clamp(0, 255) as u8,
            // GPIF string 0 is the lowest; model index 0 is string 1 (highest).
            strings: (0..n).map(|i| gc.frets[n - 1 - i].and_then(|f| u8::try_from(f.saturating_add(gc.base_fret)).ok())).collect(),
        })
    }

    /// MIDI key of a note given by pitch rather than string/fret.
    fn midi_key(&self, n: &gp::Note) -> Option<u8> {
        let from_tone = || match (n.tone, n.octave) {
            (Some(t), Some(o)) if t >= 0 && o >= 0 => Some(t.saturating_add(o.saturating_mul(12)) - 12),
            _ => None,
        };
        let from_element = || drums::midi_key(n.element?, n.variation.unwrap_or(0)).map(i32::from);
        let midi = n.midi.filter(|&m| m >= 0);
        let key = if self.percussion {
            let from_articulation = || {
                let idx = usize::try_from(n.articulation?).ok()?;
                self.gp_track?.articulations.get(idx).copied().filter(|&k| k >= 0)
            };
            midi.or_else(from_articulation).or_else(from_element).or_else(from_tone).or(n.fret)
        } else {
            midi.or_else(from_tone).or_else(from_element)
        };
        key.and_then(|k| u8::try_from(k).ok()).filter(|&k| k <= 127)
    }

    /// (string, fret) of a note in the model.
    fn place(&self, n: &gp::Note, beat: &Beat) -> Option<(u8, u8)> {
        let strings = &self.track.strings;
        if !self.percussion
            && let (Some(s), Some(f)) = (n.string, n.fret)
            && s >= 0
            && f >= 0
        {
            // GPIF string 0 is the lowest string.
            let string = u8::try_from(strings.len() as i32 - s).ok().filter(|&s| s >= 1)?;
            return Some((string, u8::try_from(f).ok()?));
        }
        // TuxGuitar `getStringFor`: the highest string tuned at or below the
        // key that is still free in this beat. Drum strings are tuned to 0,
        // so `fret` ends up holding the MIDI key.
        let key = self.midi_key(n)?;
        strings.iter().enumerate().find_map(|(i, s)| {
            let number = (i + 1) as u8;
            (key >= s.value && !beat.notes().any(|x| x.string == number)).then_some((number, key - s.value))
        })
    }

    fn convert_note(&self, n: &gp::Note, gbeat: &gp::Beat, beat: &Beat, velocity: u8, grace: Option<&GraceSource<'_>>) -> Option<Note> {
        let (string, fret) = self.place(n, beat)?;
        let mut note = Note::new(string, fret);
        note.velocity = velocity;
        note.tied = n.tie_destination;
        let e = &mut note.effect;
        e.fade_in = gbeat.fadding.as_deref() == Some("FadeIn");
        e.vibrato = n.vibrato;
        e.let_ring = n.let_ring;
        e.slide = n.slide_flags.map(slide_from_flags);
        e.dead_note = n.muted;
        e.palm_mute = n.palm_muted;
        e.tapping = n.tapped;
        e.hammer = n.hopo_origin;
        e.ghost_note = n.ghost;
        e.slapping = gbeat.slapped;
        e.popping = gbeat.popped;
        e.staccato = n.accent & 1 != 0;
        e.heavy_accentuated = n.accent & 4 != 0;
        e.accentuated = n.accent & 8 != 0;
        e.trill = self.trill(n, string, fret);
        e.tremolo_picking = tremolo_picking(gbeat);
        e.harmonic = harmonic(n);
        e.bend = bend(&n.bend);
        e.tremolo_bar = tremolo_bar(&gbeat.whammy);
        e.grace = grace.and_then(|g| g.grace_for(n));
        Some(note)
    }

    fn trill(&self, n: &gp::Note, string: u8, fret: u8) -> Option<Trill> {
        if n.trill <= 0 {
            return None;
        }
        let pitch = n.midi.filter(|&m| m >= 0).unwrap_or_else(|| self.track.string_value(string).map_or(0, i32::from) + i32::from(fret));
        let trill_fret = u8::try_from(i32::from(fret) + n.trill - pitch).ok()?;
        // Speed in 480-per-quarter ticks: 30 = 64th, 60 = 32nd, 120 = 16th.
        let value = if n.trill_duration > 0 {
            NoteValue::nearest((GP_TICKS_PER_QUARTER * 4 / n.trill_duration).max(1) as u32).max(NoteValue::Sixteenth)
        } else {
            NoteValue::Sixteenth
        };
        Some(Trill { fret: trill_fret, duration: Duration::new(value) })
    }
}

fn dynamic_velocity(d: Option<&str>) -> u8 {
    match d {
        Some("PPP") => velocity::PPP,
        Some("PP") => velocity::PP,
        Some("P") => velocity::P,
        Some("MP") => velocity::MP,
        Some("MF") => velocity::MF,
        Some("F") => velocity::F,
        Some("FF") => velocity::FF,
        Some("FFF") => velocity::FFF,
        _ => velocity::DEFAULT,
    }
}

/// GPIF slide flags: 1 shift, 2 legato, 4 out downwards, 8 out upwards,
/// 16 in from below, 32 in from above, 64 / 128 pick slide down / up.
/// The model holds one slide per note, so slides into the next note win over
/// out-slides, which win over in-slides. A `Slide` property without known
/// flags keeps TuxGuitar's meaning (plain slide to the next note).
fn slide_from_flags(flags: i32) -> Slide {
    const ORDER: [(i32, Slide); 8] = [
        (1, Slide::Shift),
        (2, Slide::Legato),
        (4, Slide::OutDownward),
        (8, Slide::OutUpward),
        (64, Slide::OutDownward),
        (128, Slide::OutUpward),
        (16, Slide::InFromBelow),
        (32, Slide::InFromAbove),
    ];
    ORDER.iter().find(|(bit, _)| flags & bit != 0).map_or(Slide::Shift, |&(_, s)| s)
}

fn tremolo_picking(beat: &gp::Beat) -> Option<TremoloPicking> {
    let (_, den) = beat.tremolo?;
    if den <= 0 {
        return None;
    }
    // "1/2" = eighths, "1/4" = sixteenths, "1/8" = thirty-seconds.
    let value = NoteValue::nearest(den.saturating_mul(4) as u32).max(NoteValue::Eighth);
    Some(TremoloPicking { duration: Duration::new(value) })
}

fn harmonic(n: &gp::Note) -> Option<Harmonic> {
    let kind = match n.harmonic_type.as_deref()? {
        "" | "NoHarmonic" => return None,
        "Artificial" => HarmonicKind::Artificial,
        "Pinch" => HarmonicKind::Pinch,
        "Tap" => HarmonicKind::Tapped,
        "Semi" => HarmonicKind::Semi,
        _ => HarmonicKind::Natural, // "Natural", "Feedback", unknown
    };
    let data = n
        .harmonic_fret
        .map(|f| f.round() as i64)
        .and_then(|hf| NATURAL_HARMONICS.iter().position(|&(fret, _)| i64::from(fret) == hf))
        .unwrap_or(0) as u8;
    Some(Harmonic { kind, data })
}

/// Raw curve points (offset 0..=100, GPIF value) following TuxGuitar's
/// point construction. `skip_middle_at_12` is TuxGuitar's bend-only rule
/// that drops a middle point stored at offset 12 (a placeholder).
fn curve_points(c: &gp::Curve, skip_middle_at_12: bool) -> Option<Vec<(f64, f64)>> {
    if !c.enabled {
        return None;
    }
    let origin = c.origin_value?;
    let dest = c.destination_value?;
    let mut pts = vec![(0.0, origin)];
    if let Some(o) = c.origin_offset {
        pts.push((o, origin));
    }
    if let Some(m) = c.middle_value {
        for off in [c.middle_offset1, c.middle_offset2] {
            if skip_middle_at_12 && off.is_some_and(|o| o.round() == 12.0) {
                continue;
            }
            pts.push((off.unwrap_or(GP_CURVE_POSITION / 2.0), m));
        }
    }
    if let Some(d) = c.destination_offset
        && d < GP_CURVE_POSITION
    {
        pts.push((d, dest));
    }
    pts.push((GP_CURVE_POSITION, dest));
    Some(pts)
}

fn to_curve(pts: Vec<(f64, f64)>, value: impl Fn(f64) -> i8) -> Vec<CurvePoint> {
    let max = CurvePoint::MAX_POSITION as f64;
    let mut out: Vec<CurvePoint> =
        pts.into_iter().map(|(o, v)| CurvePoint::new((o * max / GP_CURVE_POSITION).round().clamp(0.0, max) as u8, value(v))).collect();
    out.sort_by_key(|p| p.position); // stable: keeps file order at equal positions
    out.dedup();
    out
}

fn bend(c: &gp::Curve) -> Option<Bend> {
    let pts = curve_points(c, true)?;
    let points = to_curve(pts, |v| (v / GP_BEND_QUARTER_TONE).round().clamp(i8::MIN as f64, i8::MAX as f64) as i8);
    Some(Bend { points })
}

fn tremolo_bar(c: &gp::Curve) -> Option<TremoloBar> {
    let pts = curve_points(c, false)?;
    let max = WHAMMY_MAX_SEMITONES as f64;
    let points = to_curve(pts, |v| (v / GP_WHAMMY_SEMITONE).round().clamp(-max, max) as i8);
    Some(TremoloBar { points })
}
