//! Guitar Pro 5 (v5.00) writer.
//!
//! The byte layout follows TuxGuitar's `GP5OutputStream` (so files open in
//! the same applications), with these differences:
//! * Text is encoded as Windows-1252 and byte-length fields are truncated
//!   to 255 bytes instead of overflowing the length byte.
//! * Both voices are written with their real beat grid; a gap inside a
//!   voice is filled with rests so later beats keep their position.
//! * Slide kinds, grace "dead"/"on beat", solo/mute, fret count, line
//!   breaks, "music by" and "tab by" are kept instead of being dropped.
//! * Beat-level data (chord, text, strokes) is written on the first voice
//!   that plays at that beat, so it survives when voice 1 is empty there.
//! * A tempo change is written once per measure (not once per voice).

mod routing;

// GP5 stores exactly two voices per measure.
const _: () = assert!(tg_model::MAX_VOICES == 2);

use tg_model::{
    Beat, Chord, CurvePoint, Duration, HarmonicKind, Measure, MeasureHeader, NATURAL_HARMONICS, Note, NoteEffect, PickStroke, Song,
    StrokeDirection, Tempo, TimeSignature, Track, TripletFeel, Voice,
};

use crate::codec::*;
use crate::cp1252;
use crate::error::{GtpError, Result};
use crate::version::{GtpVersion, VERSION_FIELD};
use routing::Routing;

const PAGE_SETUP_LINES: [&str; 11] = [
    "%TITLE%",
    "%SUBTITLE%",
    "%ARTIST%",
    "%ALBUM%",
    "Words by %WORDS%",
    "Music by %MUSIC%",
    "Words & Music by %WORDSMUSIC%",
    "Copyright %COPYRIGHT%",
    "All Rights Reserved - International Copyright Secured",
    "Page %N%/%P%",
    "Moderate",
];

/// Track settings block TuxGuitar writes after the clef.
const TRACK_TRAILER: [u8; 35] = [
    0, 0, 0, 0, 100, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 0xff, 3, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff,
];

pub(crate) fn write_gp5(song: &Song) -> Result<Vec<u8>> {
    check_limits(song)?;
    let mut w = Writer { out: Out::default(), song, routing: Routing::assign(song), keys: key_signatures(song) };
    w.song();
    Ok(w.out.buf)
}

fn check_limits(song: &Song) -> Result<()> {
    let too_many = |what: &str, n: usize, max: usize| {
        if n > max { Err(GtpError::Unwritable(format!("{n} {what} (limit {max})"))) } else { Ok(()) }
    };
    too_many("measures", song.headers.len(), MAX_MEASURES)?;
    too_many("tracks", song.tracks.len(), MAX_TRACKS)?;
    for t in &song.tracks {
        for m in &t.measures {
            // Gap-filling rests can add a few beats; keep a margin.
            too_many("beats in a measure", m.beats.len(), MAX_BEATS / 2)?;
            for n in m.beats.iter().flat_map(|b| b.notes()) {
                let e = &n.effect;
                let points = e.bend.as_ref().map_or(0, |b| b.points.len()).max(e.tremolo_bar.as_ref().map_or(0, |b| b.points.len()));
                too_many("curve points", points, MAX_CURVE_POINTS)?;
            }
        }
    }
    Ok(())
}

/// Key signature per measure, taken from the first track (GP stores it on
/// the measure header).
fn key_signatures(song: &Song) -> Vec<i8> {
    (0..song.headers.len())
        .map(|i| song.tracks.first().and_then(|t| t.measures.get(i)).map_or(0, |m| m.key_signature.clamp(-7, 7)))
        .collect()
}

fn tempo_value(t: &Tempo) -> i32 {
    t.quarter_bpm().round() as i32
}

#[derive(Default)]
struct Out {
    buf: Vec<u8>,
}

impl Out {
    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    fn i8(&mut self, v: i8) {
        self.buf.push(v as u8);
    }
    fn i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn bytes(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }
    fn zeros(&mut self, n: usize) {
        self.buf.resize(self.buf.len() + n, 0);
    }

    /// Length byte plus a `size`-byte field (`size == 0`: exact length).
    fn string_byte(&mut self, s: &str, size: usize) {
        let mut b = cp1252::encode(s);
        b.truncate(if size > 0 { size.min(255) } else { 255 });
        self.u8(b.len() as u8);
        self.bytes(&b);
        if size > b.len() {
            self.zeros(size - b.len());
        }
    }

    fn string_byte_size_of_int(&mut self, s: &str) {
        let mut b = cp1252::encode(s);
        b.truncate(255);
        self.i32(b.len() as i32 + 1);
        self.u8(b.len() as u8);
        self.bytes(&b);
    }

    fn string_int(&mut self, s: &str) {
        let b = cp1252::encode(s);
        self.i32(b.len() as i32);
        self.bytes(&b);
    }

    fn color(&mut self, c: tg_model::Color) {
        self.bytes(&[c.r, c.g, c.b, 0]);
    }
}

struct Writer<'a> {
    out: Out,
    song: &'a Song,
    routing: Routing,
    keys: Vec<i8>,
}

impl Writer<'_> {
    fn song(&mut self) {
        let song = self.song;
        self.out.string_byte(GtpVersion::Gp500.version_string(), VERSION_FIELD);
        self.info();
        self.lyrics();
        self.page_setup();
        self.out.i32(song.headers.first().map_or(120, |h| tempo_value(&h.tempo)));
        self.out.i32(self.keys.first().copied().unwrap_or(0) as i32);
        self.out.u8(0); // octave
        self.channels();
        self.out.bytes(&[0xff; 42]);
        self.out.i32(song.headers.len() as i32);
        self.out.i32(song.tracks.len() as i32);
        let mut previous = None;
        for (i, h) in song.headers.iter().enumerate() {
            self.header(i, h, previous);
            previous = Some(h.time_signature);
        }
        for t in &song.tracks {
            self.track(t);
        }
        self.out.zeros(2);
        self.measures();
    }

    fn info(&mut self) {
        let info = &self.song.info;
        let o = &mut self.out;
        o.string_byte_size_of_int(&info.name);
        o.string_byte_size_of_int(""); // subtitle
        o.string_byte_size_of_int(&info.artist);
        o.string_byte_size_of_int(&info.album);
        o.string_byte_size_of_int(&info.author);
        o.string_byte_size_of_int(&info.writer);
        o.string_byte_size_of_int(&info.copyright);
        o.string_byte_size_of_int(&info.transcriber);
        o.string_byte_size_of_int(""); // instructions
        let lines = comment_lines(&info.comments);
        o.i32(lines.len() as i32);
        for l in &lines {
            o.string_byte_size_of_int(l);
        }
    }

    fn lyrics(&mut self) {
        let lyric = self.song.tracks.iter().enumerate().find(|(_, t)| !t.lyrics.text.is_empty());
        let o = &mut self.out;
        match lyric {
            Some((i, t)) => {
                o.i32(i as i32 + 1);
                o.i32(t.lyrics.from.min(i32::MAX as u32) as i32);
                o.string_int(&t.lyrics.text);
            }
            None => {
                o.i32(0);
                o.i32(0);
                o.string_int("");
            }
        }
        for _ in 0..4 {
            o.i32(lyric.is_some() as i32);
            o.string_int("");
        }
    }

    fn page_setup(&mut self) {
        let o = &mut self.out;
        for v in [210, 297, 10, 10, 15, 10, 100] {
            o.i32(v); // page size, margins, score size
        }
        o.bytes(&[0xff, 0x01]); // view flags
        for line in PAGE_SETUP_LINES {
            o.i32(line.len() as i32 + 1);
            o.string_byte(line, 0);
        }
    }

    fn channels(&mut self) {
        for s in self.routing.table {
            self.out.i32(s.program);
            for v in s.mixer {
                self.out.i8(v);
            }
            self.out.zeros(2);
        }
    }

    fn header(&mut self, index: usize, h: &MeasureHeader, previous: Option<TimeSignature>) {
        let o = &mut self.out;
        if index > 0 {
            o.zeros(1);
        }
        let new_key = index == 0 || self.keys[index] != self.keys[index - 1];
        let new_ts = previous != Some(h.time_signature);
        let alternative = (h.repeat_alternative & 0xff) as u8;
        let mut flags = 0u8;
        if new_ts {
            flags |= 0x03;
        }
        if h.repeat_open {
            flags |= 0x04;
        }
        if h.repeat_close > 0 {
            flags |= 0x08;
        }
        if alternative != 0 {
            flags |= 0x10;
        }
        if h.marker.is_some() {
            flags |= 0x20;
        }
        if new_key {
            flags |= 0x40;
        }
        o.u8(flags);
        if new_ts {
            o.i8(h.time_signature.numerator.min(127) as i8);
            o.i8(h.time_signature.denominator.denominator() as i8);
        }
        if h.repeat_close > 0 {
            o.i8(h.repeat_close.min(126) as i8 + 1);
        }
        if let Some(m) = &h.marker {
            o.string_byte_size_of_int(&m.title);
            o.color(m.color);
        }
        if new_key {
            o.i8(self.keys[index]);
            o.u8(0); // major
        }
        if new_ts {
            o.bytes(&beam_bytes(h.time_signature));
        }
        o.u8(alternative);
        o.u8(match h.triplet_feel {
            TripletFeel::None => 0,
            TripletFeel::Eighth => 1,
            TripletFeel::Sixteenth => 2,
        });
    }

    fn track(&mut self, t: &Track) {
        let route = self.routing.route(t.channel_id);
        let o = &mut self.out;
        o.u8(0); // GP 5.00: placeholder before every track
        let mut flags = 0x08; // visible
        if route.percussion {
            flags |= 0x01;
        }
        if t.solo {
            flags |= 0x10;
        }
        if t.mute {
            flags |= 0x20;
        }
        o.u8(flags);
        o.string_byte(&t.name, 40);
        let strings = writable_strings(t, route.percussion);
        o.i32(strings.len() as i32);
        for i in 0..GP_MAX_STRINGS {
            o.i32(strings.get(i).copied().unwrap_or(0) as i32);
        }
        o.i32(route.port());
        o.i32(route.channel());
        o.i32(route.effect_channel());
        o.i32(t.max_fret as i32);
        o.i32(t.offset as i32);
        o.color(t.color);
        o.bytes(&[67, 1, 0, 0, 0]);
        let bass = t.measures.first().is_some_and(|m| m.clef == tg_model::Clef::Bass);
        o.i32(if bass { 12 } else { 0 });
        o.bytes(&TRACK_TRAILER);
    }

    fn measures(&mut self) {
        let song = self.song;
        let mut tempo = song.headers.first().map_or(120, |h| tempo_value(&h.tempo));
        let empty = Measure::default();
        for (mi, h) in song.headers.iter().enumerate() {
            let t = tempo_value(&h.tempo);
            let change = (t != tempo).then_some(t);
            tempo = t;
            for (ti, track) in song.tracks.iter().enumerate() {
                let m = track.measures.get(mi).unwrap_or(&empty);
                self.measure(m, h, if ti == 0 { change } else { None });
                self.out.u8(h.line_break as u8);
            }
        }
    }

    fn measure(&mut self, m: &Measure, h: &MeasureHeader, mut tempo: Option<i32>) {
        for v in 0..2 {
            let beats: Vec<&Beat> = m.beats.iter().filter(|b| !b.voices[v].empty).collect();
            if beats.is_empty() {
                // TuxGuitar's filler for an unused voice: one empty beat per
                // time-signature beat.
                let n = h.time_signature.numerator.max(1) as usize;
                let filler = Voice { duration: Duration::new(h.time_signature.denominator), ..Voice::default() };
                self.out.i32(n as i32);
                for _ in 0..n {
                    self.beat(&filler, None, v, tempo.take());
                }
                continue;
            }
            // Lay the voice out end to end; fill gaps with rests.
            let mut items: Vec<(Voice, Option<&Beat>)> = Vec::with_capacity(beats.len());
            let mut pos = h.start;
            for b in beats {
                if b.start > pos {
                    items.extend(Duration::split(b.start - pos).into_iter().map(|d| (Voice::rest(d), None)));
                }
                pos = pos.max(b.start) + b.voices[v].duration.ticks();
                items.push((b.voices[v].clone(), Some(b)));
            }
            self.out.i32(items.len() as i32);
            for (voice, beat) in &items {
                self.beat(voice, *beat, v, tempo.take());
            }
        }
    }

    fn beat(&mut self, voice: &Voice, beat: Option<&Beat>, voice_index: usize, tempo: Option<i32>) {
        let notes = writable_notes(voice);
        // Beat-level data goes with the first voice playing at this beat.
        let owner = beat.filter(|b| b.voices.iter().position(|v| !v.empty) == Some(voice_index));
        let chord = owner.and_then(|b| b.chord.as_ref());
        let text = owner.and_then(|b| b.text.as_ref());
        let stroke = owner.map(|b| b.stroke).filter(|s| s.direction != StrokeDirection::None);
        let pick = owner.map(|b| b.pick_stroke).filter(|p| *p != PickStroke::None);
        let fx = BeatFx::from_notes(&notes);
        let d = voice.duration;

        let mut flags = 0u8;
        if d.dotted || d.double_dotted {
            flags |= 0x01;
        }
        if chord.is_some() {
            flags |= 0x02;
        }
        if text.is_some() {
            flags |= 0x04;
        }
        if stroke.is_some() || pick.is_some() || fx.any() {
            flags |= 0x08;
        }
        if tempo.is_some() {
            flags |= 0x10;
        }
        if !d.division.is_normal() {
            flags |= 0x20;
        }
        if voice.empty || notes.is_empty() {
            flags |= 0x40;
        }
        let o = &mut self.out;
        o.u8(flags);
        if flags & 0x40 != 0 {
            o.u8(if voice.empty { 0x00 } else { 0x02 });
        }
        o.i8(note_value_to_gp(d.value));
        if flags & 0x20 != 0 {
            o.i32(d.division.enters as i32);
        }
        if let Some(c) = chord {
            write_chord(o, c);
        }
        if let Some(t) = text {
            o.string_byte_size_of_int(t);
        }
        if flags & 0x08 != 0 {
            let mut f1 = 0u8;
            let mut f2 = 0u8;
            if fx.fade_in {
                f1 |= 0x10;
            }
            if fx.slap_code.is_some() {
                f1 |= 0x20;
            }
            if stroke.is_some() {
                f1 |= 0x40;
            }
            if fx.tremolo_bar.is_some() {
                f2 |= 0x04;
            }
            if pick.is_some() {
                f2 |= 0x02;
            }
            o.u8(f1);
            o.u8(f2);
            if let Some(code) = fx.slap_code {
                o.u8(code);
            }
            if let Some(points) = fx.tremolo_bar {
                write_curve(o, points, GP_WHAMMY_SEMITONE);
            }
            if let Some(s) = stroke {
                let speed = stroke_value_to_gp(s.value);
                o.u8(if s.direction == StrokeDirection::Up { speed } else { 0 });
                o.u8(if s.direction == StrokeDirection::Down { speed } else { 0 });
            }
            if let Some(p) = pick {
                o.u8(if p == PickStroke::Up { 1 } else { 2 });
            }
        }
        if let Some(t) = tempo {
            write_tempo_change(o, t);
        }
        let mask = notes.iter().filter_map(|n| string_bit(n.string)).fold(0, |m, b| m | b);
        o.u8(mask);
        for n in &notes {
            write_note(o, n);
        }
        o.zeros(2);
    }
}

/// Beat-level effects that the model stores per note.
struct BeatFx<'n> {
    fade_in: bool,
    slap_code: Option<u8>,
    tremolo_bar: Option<&'n [CurvePoint]>,
}

impl<'n> BeatFx<'n> {
    fn from_notes(notes: &[&'n Note]) -> Self {
        let any = |f: fn(&NoteEffect) -> bool| notes.iter().any(|n| f(&n.effect));
        let slap_code = if any(|e| e.tapping) {
            Some(1)
        } else if any(|e| e.slapping) {
            Some(2)
        } else if any(|e| e.popping) {
            Some(3)
        } else {
            None
        };
        BeatFx {
            fade_in: any(|e| e.fade_in),
            slap_code,
            tremolo_bar: notes.iter().find_map(|n| n.effect.tremolo_bar.as_ref()).map(|t| t.points.as_slice()),
        }
    }

    fn any(&self) -> bool {
        self.fade_in || self.slap_code.is_some() || self.tremolo_bar.is_some()
    }
}

/// Notes that fit a GP track (strings 1..=7, one per string), in the order
/// the file stores them.
fn writable_notes(voice: &Voice) -> Vec<&Note> {
    if voice.empty {
        return Vec::new();
    }
    let mut notes: Vec<&Note> = Vec::with_capacity(voice.notes.len());
    for n in &voice.notes {
        if string_bit(n.string).is_some() && !notes.iter().any(|m| m.string == n.string) {
            notes.push(n);
        }
    }
    notes.sort_by_key(|n| n.string);
    notes
}

/// GP tracks hold 4..=7 strings (TuxGuitar `createWritableStrings`): extra
/// strings are dropped, missing ones padded with a default tuning.
fn writable_strings(t: &Track, percussion: bool) -> Vec<u8> {
    let count = t.strings.len().clamp(4, GP_MAX_STRINGS);
    (0..count)
        .map(|i| match t.strings.get(i) {
            Some(s) => s.value,
            None if percussion => 0,
            None => tg_model::tuning::GUITAR_7_STRING[i],
        })
        .collect()
}

/// Comment lines: one per text line, split further to fit the 255-byte
/// length field.
fn comment_lines(comments: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for line in comments.split('\n') {
        let chars: Vec<char> = line.chars().collect();
        if chars.is_empty() {
            lines.push(String::new());
        }
        lines.extend(chars.chunks(255).map(|c| c.iter().collect::<String>()));
    }
    lines
}

/// Eighth notes per beam group (TuxGuitar `makeBeamEighthNoteBytes`).
fn beam_bytes(ts: TimeSignature) -> [u8; 4] {
    let mut bytes = [0u8; 4];
    let denominator = ts.denominator.denominator() as u32;
    if denominator <= 8 {
        let total = (8 / denominator) * ts.numerator as u32;
        let each = (total / 4).min(255) as u8;
        bytes = [each; 4];
        bytes[0] = bytes[0].saturating_add((total % 4) as u8);
    }
    bytes
}

fn write_chord(o: &mut Out, c: &Chord) {
    o.bytes(&[1, 1, 0, 0, 0, 12, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0]);
    o.string_byte(&c.name, 21);
    o.zeros(4);
    o.i32(c.first_fret as i32);
    for i in 0..GP_MAX_STRINGS {
        o.i32(c.strings.get(i).copied().flatten().map_or(-1, |f| f as i32));
    }
    o.zeros(32);
}

fn write_curve(o: &mut Out, points: &[CurvePoint], units_per_step: i32) {
    o.u8(1);
    o.i32(0);
    o.i32(points.len() as i32);
    for p in points {
        o.i32(bend_position_to_gp(p));
        o.i32(p.value as i32 * units_per_step);
        o.u8(0);
    }
}

fn write_tempo_change(o: &mut Out, tempo: i32) {
    o.i8(-1); // instrument unchanged
    o.bytes(&[0xff; 16]); // RSE
    o.bytes(&[0xff; 6]); // volume, pan, chorus, reverb, phaser, tremolo unchanged
    o.string_byte_size_of_int(""); // tempo name
    o.i32(tempo);
    o.u8(0); // tempo transition
    o.u8(1); // apply-to-all flags
    o.u8(0xff); // wah
}

fn write_note(o: &mut Out, n: &Note) {
    let e = &n.effect;
    let (f1, f2) = note_effect_flags(e);
    let mut flags = 0x20 | 0x10;
    if f1 != 0 || f2 != 0 {
        flags |= 0x08;
    }
    if e.ghost_note {
        flags |= 0x04;
    }
    if e.heavy_accentuated {
        flags |= 0x02;
    }
    if e.accentuated {
        flags |= 0x40;
    }
    o.u8(flags);
    o.u8(if n.tied {
        0x02
    } else if e.dead_note {
        0x03
    } else {
        0x01
    });
    o.i8(velocity_to_gp(n.velocity));
    o.i8(n.fret.min(127) as i8);
    o.zeros(1);
    if flags & 0x08 == 0 {
        return;
    }
    o.u8(f1);
    o.u8(f2);
    if let Some(b) = &e.bend {
        write_curve(o, &b.points, GP_BEND_SEMITONE);
    }
    if let Some(g) = &e.grace {
        o.u8(g.fret);
        o.i8(velocity_to_gp(g.velocity));
        o.u8(grace_transition_to_gp(g.transition));
        o.u8(g.duration.clamp(1, 3));
        o.u8((g.dead as u8) | ((g.on_beat as u8) << 1));
    }
    if let Some(t) = &e.tremolo_picking {
        o.i8(tremolo_picking_to_gp(t.duration.value));
    }
    if let Some(s) = e.slide {
        o.u8(slide_to_gp5(s));
    }
    if let Some(h) = &e.harmonic {
        o.i8(harmonic_to_gp5(h.kind));
        match h.kind {
            // The model's artificial-harmonic index has no exact GP5
            // equivalent (GP5 stores the harmonic's pitch name).
            HarmonicKind::Artificial => o.zeros(3),
            HarmonicKind::Tapped => {
                let idx = (h.data as usize).min(NATURAL_HARMONICS.len() - 1);
                o.i8((n.fret as i32 + NATURAL_HARMONICS[idx].0 as i32).min(127) as i8);
            }
            _ => {}
        }
    }
    if let Some(t) = &e.trill {
        o.i8(t.fret.min(127) as i8);
        o.i8(trill_to_gp(t.duration.value));
    }
}

fn note_effect_flags(e: &NoteEffect) -> (u8, u8) {
    let bits = |pairs: &[(bool, u8)]| pairs.iter().filter(|(on, _)| *on).fold(0u8, |m, (_, b)| m | b);
    let f1 = bits(&[(e.bend.is_some(), 0x01), (e.hammer, 0x02), (e.let_ring, 0x08), (e.grace.is_some(), 0x10)]);
    let f2 = bits(&[
        (e.staccato, 0x01),
        (e.palm_mute, 0x02),
        (e.tremolo_picking.is_some(), 0x04),
        (e.slide.is_some(), 0x08),
        (e.harmonic.is_some(), 0x10),
        (e.trill.is_some(), 0x20),
        (e.vibrato, 0x40),
    ]);
    (f1, f2)
}
