//! `content.xml` tree -> [`Song`] (TuxGuitar `TGSongReaderImpl`).

use tg_model::{
    Beat, Bend, Channel, Chord, Color, CurvePoint, Division, Duration, Grace, GraceTransition, GuitarString, Harmonic, Lyrics, MAX_VOICES,
    Marker, Measure, MeasureHeader, Note, NoteEffect, NoteValue, QUARTER, Slide, Song, SongInfo, Stroke, Tempo, Tick, TimeSignature, Track,
    TremoloBar, TremoloPicking, Trill, Voice, velocity,
};

use crate::TgError;
use crate::dom::Element;
use crate::tags::*;

type Result<T> = std::result::Result<T, TgError>;

fn invalid(msg: impl Into<String>) -> TgError {
    TgError::Content(msg.into())
}

fn parse_int(s: &str, what: &str) -> Result<i64> {
    s.trim().parse::<i64>().map_err(|_| invalid(format!("invalid number {s:?} in {what}")))
}

fn clamp_u8(v: i64) -> u8 {
    v.clamp(0, u8::MAX as i64) as u8
}

fn clamp_i8(v: i64) -> i8 {
    v.clamp(i8::MIN as i64, i8::MAX as i64) as i8
}

/// Required integer attribute.
fn attr_int(e: &Element, name: &str) -> Result<i64> {
    let v = e.attr(name).ok_or_else(|| invalid(format!("<{}> lacks attribute {name}", e.name)))?;
    parse_int(v, name)
}

/// Optional integer attribute.
fn attr_int_opt(e: &Element, name: &str) -> Result<Option<i64>> {
    e.attr(name).map(|v| parse_int(v, name)).transpose()
}

/// Required integer child element.
fn child_int(e: &Element, name: &str) -> Result<i64> {
    let c = e.child(name).ok_or_else(|| invalid(format!("<{}> lacks <{name}>", e.name)))?;
    parse_int(c.text(), name)
}

/// Optional integer child element.
fn child_int_opt(e: &Element, name: &str) -> Result<Option<i64>> {
    e.child(name).map(|c| parse_int(c.text(), name)).transpose()
}

fn child_text(e: &Element, name: &str) -> String {
    e.child(name).map(|c| c.text().to_string()).unwrap_or_default()
}

fn read_color(e: &Element) -> Result<Color> {
    Ok(Color::rgb(clamp_u8(attr_int(e, COLOR_R)?), clamp_u8(attr_int(e, COLOR_G)?), clamp_u8(attr_int(e, COLOR_B)?)))
}

fn note_value(v: i64) -> NoteValue {
    NoteValue::nearest(v.clamp(0, 1024) as u32)
}

/// Read a `<TuxGuitarFile>` root element.
pub(crate) fn read_document(root: &Element) -> Result<Song> {
    if root.name != TUXGUITAR_FILE {
        return Err(invalid(format!("root element is <{}>, expected <{TUXGUITAR_FILE}>", root.name)));
    }
    let song_node = root.child(SONG).ok_or_else(|| invalid("missing <TGSong>"))?;
    let mut song = read_song(song_node)?;
    song.update_starts();
    song.normalize();
    Ok(song)
}

fn read_song(node: &Element) -> Result<Song> {
    let info = SongInfo {
        name: child_text(node, NAME),
        artist: child_text(node, ARTIST),
        album: child_text(node, ALBUM),
        author: child_text(node, AUTHOR),
        date: child_text(node, DATE),
        copyright: child_text(node, COPYRIGHT),
        writer: child_text(node, WRITER),
        transcriber: child_text(node, TRANSCRIBER),
        comments: child_text(node, COMMENTS),
    };
    let channels = node.children_named(CHANNEL).map(read_channel).collect::<Result<Vec<_>>>()?;
    let headers = read_headers(node)?;
    let tracks = node.children_named(TRACK).map(|t| read_track(t, &headers)).collect::<Result<Vec<_>>>()?;
    Ok(Song { info, channels, headers, tracks })
}

/// TGChannelParameter entries (GM channel routing hints) have no model
/// field and are dropped; TuxGuitar re-routes channels without them.
fn read_channel(node: &Element) -> Result<Channel> {
    let id = child_int(node, ID)?;
    let id = u16::try_from(id).map_err(|_| invalid(format!("channel id {id} out of range")))?;
    let field = |name: &str, default: u8| -> Result<u8> { Ok(child_int_opt(node, name)?.map(clamp_u8).unwrap_or(default)) };
    Ok(Channel {
        id,
        name: child_text(node, NAME),
        bank: field(BANK, 0)?,
        program: field(PROGRAM, 0)?,
        volume: field(VOLUME, 127)?,
        balance: field(BALANCE, 64)?,
        chorus: field(CHORUS, 0)?,
        reverb: field(REVERB, 0)?,
        phaser: field(PHASER, 0)?,
        tremolo: field(TREMOLO, 0)?,
    })
}

/// Time signature and tempo carry over from the previous header when absent.
fn read_headers(song: &Element) -> Result<Vec<MeasureHeader>> {
    let mut time_signature = TimeSignature::default();
    let mut tempo = Tempo::default();
    let mut start: Tick = 0;
    let mut headers = Vec::new();
    for node in song.children_named(MEASURE_HEADER) {
        if let Some(ts) = node.child(TIME_SIGNATURE) {
            let numerator = attr_int(ts, NUMERATOR)?.clamp(1, u8::MAX as i64) as u8;
            time_signature = TimeSignature::new(numerator, note_value(attr_int(ts, DENOMINATOR)?));
        }
        if let Some(t) = node.child(TEMPO) {
            tempo = read_tempo(t)?;
        }
        let repeat_close = child_int_opt(node, REPEAT_CLOSE)?.map(clamp_u8).unwrap_or(0);
        // TuxGuitar summed 2^(n-1) into a signed byte, so endings past the
        // 7th overflowed and out-of-range numbers produced garbage bits.
        let mut repeat_alternative = 0u16;
        if let Some(alt) = node.child(REPEAT_ALTERNATIVE) {
            for a in alt.children_named(ALTERNATIVE) {
                let n = parse_int(a.text(), ALTERNATIVE)?;
                if (1..=16).contains(&n) {
                    repeat_alternative |= 1 << (n - 1);
                }
            }
        }
        let marker = node
            .child(MARKER)
            .map(|m| -> Result<Marker> { Ok(Marker { title: m.text().to_string(), color: read_color(m)? }) })
            .transpose()?;
        let triplet_feel = node.child(TRIPLET_FEEL).and_then(|t| TRIPLET_FEELS.read(t.text().trim())).unwrap_or_default();
        let header = MeasureHeader {
            start,
            time_signature,
            tempo,
            repeat_open: node.has_child(REPEAT_OPEN),
            repeat_close,
            repeat_alternative,
            marker,
            triplet_feel,
            line_break: node.has_child(LINE_BREAK),
        };
        start += header.length();
        headers.push(header);
    }
    Ok(headers)
}

/// `<tempo base="8" dotted="true">120</tempo>`; base defaults to a quarter.
/// TuxGuitar stores an integer; a fractional value is accepted too.
fn read_tempo(t: &Element) -> Result<Tempo> {
    let raw = t.text().trim();
    let value: f32 = raw.parse().map_err(|_| invalid(format!("invalid tempo {raw:?}")))?;
    if !value.is_finite() {
        return Err(invalid(format!("invalid tempo {raw:?}")));
    }
    let base = attr_int_opt(t, TEMPO_BASE)?.and_then(|b| NoteValue::from_denominator(b.clamp(0, 64) as u32)).unwrap_or(NoteValue::Quarter);
    Ok(Tempo { value: value.clamp(Tempo::MIN_BPM, Tempo::MAX_BPM), base, dotted: t.attr(TEMPO_DOTTED) == Some("true") })
}

fn read_track(node: &Element, headers: &[MeasureHeader]) -> Result<Track> {
    let channel_id = child_int(node, CHANNEL_ID)?;
    let channel_id = u16::try_from(channel_id).map_err(|_| invalid(format!("channel id {channel_id} out of range")))?;
    let solo_mute = node.child(SOLO_MUTE).map(|n| n.text().trim());
    let strings = node
        .children_named(STRING_TUNING)
        .take(Track::MAX_STRINGS)
        .map(|s| Ok(GuitarString { value: clamp_u8(parse_int(s.text(), STRING_TUNING)?) }))
        .collect::<Result<Vec<_>>>()?;
    let lyrics = match node.child(LYRIC) {
        Some(l) => Lyrics { from: attr_int_opt(l, FROM)?.unwrap_or(1).clamp(0, u32::MAX as i64) as u32, text: l.text().to_string() },
        None => Lyrics { from: 1, text: String::new() },
    };
    let measures = read_measures(node, headers)?;
    Ok(Track {
        name: child_text(node, NAME),
        channel_id,
        strings,
        offset: child_int_opt(node, OFFSET)?.map(clamp_i8).unwrap_or(0),
        color: node.child(COLOR).map(read_color).transpose()?.unwrap_or_default(),
        solo: solo_mute == Some(VAL_SOLO),
        mute: solo_mute == Some(VAL_MUTE),
        max_fret: attr_int_opt(node, MAX_FRET)?.map(clamp_u8).unwrap_or(Track::DEFAULT_MAX_FRET),
        lyrics,
        measures,
    })
}

/// Clef and key signature carry over from the previous measure when absent.
fn read_measures(track: &Element, headers: &[MeasureHeader]) -> Result<Vec<Measure>> {
    let nodes: Vec<&Element> = track.children_named(MEASURE).collect();
    if nodes.len() != headers.len() {
        return Err(invalid(format!("track has {} measures but the song has {} headers", nodes.len(), headers.len())));
    }
    let mut clef = Default::default();
    let mut key_signature = 0i8;
    let mut measures = Vec::with_capacity(nodes.len());
    for (index, (node, header)) in nodes.into_iter().zip(headers).enumerate() {
        if let Some(c) = node.child(CLEF) {
            clef = CLEFS.read(c.text().trim()).unwrap_or_default();
        }
        if let Some(k) = child_int_opt(node, KEY_SIGNATURE)? {
            key_signature = key_signature_read(k);
        }
        let beats = read_beats(node, header, index == 0)?;
        measures.push(Measure { clef, key_signature, beats });
    }
    Ok(measures)
}

fn read_beats(measure: &Element, header: &MeasureHeader, first_measure: bool) -> Result<Vec<Beat>> {
    // Where the next beat of each voice would start (used for beats that
    // lack a preciseStart: placed right after the previous beat of that voice).
    let mut voice_end = [header.start; MAX_VOICES];
    let mut beats = Vec::new();
    for (i, node) in measure.children_named(BEAT).enumerate() {
        let voices = read_voices(node)?;
        let start = match child_int_opt(node, PRECISE_START)? {
            Some(precise) => {
                // Same guard as TuxGuitar: rejects files from development
                // snapshots that used another time base.
                if first_measure && i == 0 && precise != QUARTER {
                    return Err(invalid(format!("first beat starts at {precise}, expected {QUARTER}")));
                }
                precise.saturating_sub(QUARTER)
            }
            None => {
                let v = voices.iter().position(|v| !v.empty).unwrap_or(0);
                voice_end[v]
            }
        };
        for (end, v) in voice_end.iter_mut().zip(&voices) {
            if !v.empty {
                *end = start.saturating_add(v.duration.ticks());
            }
        }
        let mut beat = Beat::new(start);
        beat.voices = voices;
        if let Some(s) = node.child(STROKE) {
            beat.stroke = Stroke {
                direction: s.attr(DIRECTION).and_then(|d| STROKES.read(d)).unwrap_or_default(),
                value: attr_int_opt(s, VALUE)?.map(clamp_u8).unwrap_or(0),
            };
        }
        if let Some(p) = node.child(PICK_STROKE) {
            beat.pick_stroke = PICK_STROKES.read(p.text().trim()).unwrap_or_default();
        }
        if let Some(c) = node.child(CHORD) {
            beat.chord = Some(read_chord(c)?);
        }
        if let Some(t) = node.child(TEXT) {
            beat.text = Some(t.text().to_string());
        }
        beats.push(beat);
    }
    Ok(beats)
}

fn read_chord(node: &Element) -> Result<Chord> {
    let strings = node
        .children_named(STRING)
        .take(Track::MAX_STRINGS)
        .map(|s| {
            if s.text().trim().is_empty() {
                return Ok(None);
            }
            let v = parse_int(s.text(), STRING)?;
            Ok((v >= 0).then(|| clamp_u8(v)))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Chord { name: child_text(node, NAME), first_fret: child_int_opt(node, FIRST_FRET)?.map(clamp_u8).unwrap_or(0), strings })
}

/// Extra voices beyond [`MAX_VOICES`] are ignored; missing ones stay empty.
fn read_voices(beat: &Element) -> Result<[Voice; MAX_VOICES]> {
    let mut voices: [Voice; MAX_VOICES] = Default::default();
    for (voice, node) in voices.iter_mut().zip(beat.children_named(VOICE)) {
        if let Some(d) = node.attr(DIRECTION) {
            voice.direction = VOICE_DIRECTIONS.read(d).unwrap_or_default();
        }
        let dur = node.child(DURATION).ok_or_else(|| invalid("<voice> lacks <duration>"))?;
        voice.duration = read_duration(dur)?;
        voice.notes = read_notes(node)?;
        voice.empty = match node.attr(EMPTY) {
            Some(e) => e == "true",
            None => voice.notes.is_empty(),
        };
    }
    Ok(voices)
}

fn read_duration(node: &Element) -> Result<Duration> {
    let mut d = Duration::new(note_value(attr_int(node, VALUE)?));
    match node.attr(DOTTED) {
        Some(VAL_DOTTED) => d.dotted = true,
        Some(VAL_DOUBLE_DOTTED) => d.double_dotted = true,
        _ => {}
    }
    if let Some(div) = node.child(DIVISION_TYPE) {
        d.division = Division::sanitized(clamp_u8(attr_int(div, ENTERS)?), clamp_u8(attr_int(div, TIMES)?));
    }
    Ok(d)
}

/// A note without a velocity attribute repeats the previous note's velocity.
fn read_notes(voice: &Element) -> Result<Vec<Note>> {
    let mut vel = velocity::DEFAULT;
    let mut notes = Vec::new();
    for node in voice.children_named(NOTE) {
        if let Some(v) = attr_int_opt(node, VELOCITY)? {
            vel = v.clamp(0, 127) as u8;
        }
        notes.push(Note {
            fret: clamp_u8(attr_int(node, VALUE)?),
            string: clamp_u8(attr_int(node, STRING)?),
            velocity: vel,
            tied: node.attr(TIED_NOTE) == Some("true"),
            effect: read_effect(node)?,
        });
    }
    Ok(notes)
}

/// The note's `alternativeEnharmonic` flag has no model field and is dropped.
fn read_effect(note: &Element) -> Result<NoteEffect> {
    let has = |name| note.has_child(name);
    Ok(NoteEffect {
        bend: note.child(BEND).map(|b| read_points(b).map(|points| Bend { points })).transpose()?,
        tremolo_bar: note.child(TREMOLO_BAR).map(|b| read_points(b).map(|points| TremoloBar { points })).transpose()?,
        harmonic: note.child(HARMONIC).map(read_harmonic).transpose()?,
        grace: note.child(GRACE).map(read_grace).transpose()?,
        trill: note
            .child(TRILL)
            .map(|t| -> Result<Trill> {
                Ok(Trill { fret: clamp_u8(attr_int(t, FRET)?), duration: Duration::new(note_value(attr_int(t, DURATION)?)) })
            })
            .transpose()?,
        tremolo_picking: note
            .child(TREMOLO_PICKING)
            .map(|t| -> Result<TremoloPicking> { Ok(TremoloPicking { duration: Duration::new(note_value(attr_int(t, DURATION)?)) }) })
            .transpose()?,
        slide: has(SLIDE).then_some(Slide::Shift),
        vibrato: has(VIBRATO),
        dead_note: has(DEAD_NOTE),
        hammer: has(HAMMER),
        ghost_note: has(GHOST_NOTE),
        accentuated: has(ACCENTUATED_NOTE),
        heavy_accentuated: has(HEAVY_ACCENTUATED_NOTE),
        palm_mute: has(PALM_MUTE),
        staccato: has(STACCATO),
        tapping: has(TAPPING),
        slapping: has(SLAPPING),
        popping: has(POPPING),
        fade_in: has(FADE_IN),
        let_ring: has(LET_RING),
    })
}

fn read_points(node: &Element) -> Result<Vec<CurvePoint>> {
    node.children_named(POINT)
        .take(64)
        .map(|p| Ok(CurvePoint::new(clamp_u8(attr_int(p, POSITION)?), clamp_i8(attr_int(p, VALUE)?))))
        .collect()
}

/// Harmonic `data` is clamped to the model's unsigned range (TuxGuitar
/// allows negative artificial offsets).
fn read_harmonic(node: &Element) -> Result<Harmonic> {
    let kind =
        node.attr(TYPE).and_then(|t| HARMONICS.read(t)).ok_or_else(|| invalid(format!("unknown harmonic type {:?}", node.attr(TYPE))))?;
    Ok(Harmonic { kind, data: attr_int_opt(node, DATA)?.map(clamp_u8).unwrap_or(0) })
}

fn read_grace(node: &Element) -> Result<Grace> {
    Ok(Grace {
        fret: clamp_u8(attr_int(node, FRET)?),
        duration: grace_duration_read(attr_int_opt(node, DURATION)?.unwrap_or(64)),
        velocity: attr_int_opt(node, DYNAMIC)?.map(|v| v.clamp(0, 127) as u8).unwrap_or(velocity::DEFAULT),
        transition: node.attr(TRANSITION).and_then(|t| TRANSITIONS.read(t)).unwrap_or(GraceTransition::None),
        on_beat: node.attr(ON_BEAT) == Some("true"),
        dead: node.attr(DEAD) == Some("true"),
    })
}
