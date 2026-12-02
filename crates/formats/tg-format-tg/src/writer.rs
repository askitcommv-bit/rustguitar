//! [`Song`] -> `content.xml` (TuxGuitar `TGSongWriterImpl`).
//!
//! Element order follows TuxGuitar's writer: its reader scans some
//! siblings forward from a starting element, so the order matters.

use tg_model::{
    Beat, Channel, Clef, Division, Duration, MAX_VOICES, Measure, MeasureHeader, Note, NoteEffect, NoteValue, PickStroke, QUARTER, Song,
    StrokeDirection, Track, TripletFeel, Voice, VoiceDirection, fill_with_rests,
};

use crate::container::{FORMAT_MAJOR, FORMAT_MINOR};
use crate::dom::XmlWriter;
use crate::tags::*;

pub(crate) fn write_document(song: &Song) -> String {
    let mut w = XmlWriter::new();
    w.open(TUXGUITAR_FILE, &[]);
    let (major, minor) = (FORMAT_MAJOR.to_string(), FORMAT_MINOR.to_string());
    w.leaf(TG_VERSION, &[("major", &major), ("minor", &minor), ("revision", "0")], "");
    w.open(SONG, &[]);
    write_song(&mut w, song);
    w.close(SONG);
    w.close(TUXGUITAR_FILE);
    w.finish()
}

fn write_int(w: &mut XmlWriter, name: &str, v: impl ToString) {
    w.leaf(name, &[], &v.to_string());
}

fn write_song(w: &mut XmlWriter, song: &Song) {
    let i = &song.info;
    for (tag, value) in [
        (NAME, &i.name),
        (ARTIST, &i.artist),
        (ALBUM, &i.album),
        (AUTHOR, &i.author),
        (DATE, &i.date),
        (COPYRIGHT, &i.copyright),
        (WRITER, &i.writer),
        (TRANSCRIBER, &i.transcriber),
        (COMMENTS, &i.comments),
    ] {
        w.leaf(tag, &[], value);
    }
    for c in &song.channels {
        write_channel(w, c);
    }
    for h in &song.headers {
        write_header(w, h);
    }
    for t in &song.tracks {
        let percussion = song.channel(t.channel_id).is_some_and(Channel::is_percussion);
        write_track(w, t, &song.headers, percussion);
    }
}

/// No TGChannelParameter is written: TuxGuitar's GM router assigns MIDI
/// channels itself when the gm-channel-1/2 hints are absent (its own
/// templates have none).
fn write_channel(w: &mut XmlWriter, c: &Channel) {
    w.open(CHANNEL, &[]);
    write_int(w, ID, c.id);
    write_int(w, BANK, c.bank);
    write_int(w, PROGRAM, c.program);
    write_int(w, VOLUME, c.volume);
    write_int(w, BALANCE, c.balance);
    write_int(w, CHORUS, c.chorus);
    write_int(w, REVERB, c.reverb);
    write_int(w, PHASER, c.phaser);
    write_int(w, TREMOLO, c.tremolo);
    w.leaf(NAME, &[], &c.name);
    w.close(CHANNEL);
}

fn write_header(w: &mut XmlWriter, h: &MeasureHeader) {
    w.open(MEASURE_HEADER, &[]);
    let (num, den) = (h.time_signature.numerator.to_string(), h.time_signature.denominator.denominator().to_string());
    w.leaf(TIME_SIGNATURE, &[(NUMERATOR, &num), (DENOMINATOR, &den)], "");
    // The format stores an integer tempo (TuxGuitar parses it with
    // Integer.valueOf), so fractional values are rounded.
    let tempo = (h.tempo.value.round() as i64).max(1).to_string();
    let base = h.tempo.base.denominator().to_string();
    let mut attrs: Vec<(&str, &str)> = Vec::new();
    if h.tempo.base != NoteValue::Quarter {
        attrs.push((TEMPO_BASE, &base));
    }
    if h.tempo.dotted {
        attrs.push((TEMPO_DOTTED, "true"));
    }
    w.leaf(TEMPO, &attrs, &tempo);
    if h.repeat_open {
        w.leaf(REPEAT_OPEN, &[], "");
    }
    if h.repeat_close != 0 {
        write_int(w, REPEAT_CLOSE, h.repeat_close);
    }
    if h.repeat_alternative != 0 {
        w.open(REPEAT_ALTERNATIVE, &[]);
        for bit in 0..16 {
            if h.repeat_alternative & (1 << bit) != 0 {
                write_int(w, ALTERNATIVE, bit + 1);
            }
        }
        w.close(REPEAT_ALTERNATIVE);
    }
    if let Some(m) = &h.marker {
        let (r, g, b) = (m.color.r.to_string(), m.color.g.to_string(), m.color.b.to_string());
        w.leaf(MARKER, &[(COLOR_R, &r), (COLOR_G, &g), (COLOR_B, &b)], &m.title);
    }
    if h.triplet_feel != TripletFeel::None {
        w.leaf(TRIPLET_FEEL, &[], TRIPLET_FEELS.write(h.triplet_feel));
    }
    if h.line_break {
        w.leaf(LINE_BREAK, &[], "");
    }
    w.close(MEASURE_HEADER);
}

fn write_track(w: &mut XmlWriter, t: &Track, headers: &[MeasureHeader], percussion: bool) {
    let max_fret = t.max_fret.to_string();
    // Like TuxGuitar, maxFret is not stored for percussion tracks.
    let attrs: &[(&str, &str)] = if percussion { &[] } else { &[(MAX_FRET, &max_fret)] };
    w.open(TRACK, attrs);
    w.leaf(NAME, &[], &t.name);
    if t.mute {
        w.leaf(SOLO_MUTE, &[], VAL_MUTE);
    } else if t.solo {
        w.leaf(SOLO_MUTE, &[], VAL_SOLO);
    }
    write_int(w, CHANNEL_ID, t.channel_id);
    if t.offset != 0 {
        write_int(w, OFFSET, t.offset);
    }
    let (r, g, b) = (t.color.r.to_string(), t.color.g.to_string(), t.color.b.to_string());
    w.leaf(COLOR, &[(COLOR_R, &r), (COLOR_G, &g), (COLOR_B, &b)], "");
    for s in &t.strings {
        write_int(w, STRING_TUNING, s.value);
    }
    let from = t.lyrics.from.to_string();
    w.leaf(LYRIC, &[(FROM, &from)], &t.lyrics.text);
    write_measures(w, t, headers);
    w.close(TRACK);
}

/// Writes exactly one measure per header (rest-filled if the track is
/// short), and only clef / key changes, like TuxGuitar.
fn write_measures(w: &mut XmlWriter, t: &Track, headers: &[MeasureHeader]) {
    let mut previous: Option<(Clef, i8)> = None;
    for (index, header) in headers.iter().enumerate() {
        let filler;
        let measure = match t.measures.get(index) {
            Some(m) => m,
            None => {
                let (clef, key_signature) = previous.unwrap_or_default();
                let mut m = Measure { clef, key_signature, beats: Vec::new() };
                fill_with_rests(&mut m, header.start, header.length());
                filler = m;
                &filler
            }
        };
        w.open(MEASURE, &[]);
        if previous.is_none_or(|(clef, _)| clef != measure.clef) {
            w.leaf(CLEF, &[], CLEFS.write(measure.clef));
        }
        if previous.is_none_or(|(_, key)| key != measure.key_signature) {
            write_int(w, KEY_SIGNATURE, key_signature_write(measure.key_signature));
        }
        // TuxGuitar rejects a file whose first beat is not at the song start;
        // keep it readable with an empty beat there.
        if index == 0 && measure.beats.first().is_some_and(|b| b.start != header.start) {
            write_beat(w, &Beat::new(header.start));
        }
        for beat in &measure.beats {
            write_beat(w, beat);
        }
        w.close(MEASURE);
        previous = Some((measure.clef, measure.key_signature));
    }
}

fn write_beat(w: &mut XmlWriter, beat: &Beat) {
    w.open(BEAT, &[]);
    write_int(w, PRECISE_START, beat.start + QUARTER);
    if beat.stroke.direction != StrokeDirection::None {
        let value = beat.stroke.value.to_string();
        w.leaf(STROKE, &[(DIRECTION, STROKES.write(beat.stroke.direction)), (VALUE, &value)], "");
    }
    if beat.pick_stroke != PickStroke::None {
        w.leaf(PICK_STROKE, &[], PICK_STROKES.write(beat.pick_stroke));
    }
    if let Some(chord) = &beat.chord {
        w.open(CHORD, &[]);
        w.leaf(NAME, &[], &chord.name);
        write_int(w, FIRST_FRET, chord.first_fret);
        for s in &chord.strings {
            match s {
                Some(fret) => write_int(w, STRING, fret),
                None => w.leaf(STRING, &[], ""),
            }
        }
        w.close(CHORD);
    }
    if let Some(text) = &beat.text {
        w.leaf(TEXT, &[], text);
    }
    for voice in beat.voices.iter().take(MAX_VOICES) {
        write_voice(w, voice);
    }
    w.close(BEAT);
}

fn write_duration(w: &mut XmlWriter, d: &Duration) {
    let value = d.value.denominator().to_string();
    let mut attrs: Vec<(&str, &str)> = vec![(VALUE, &value)];
    // Double-dotted wins, matching Duration::ticks.
    if d.double_dotted {
        attrs.push((DOTTED, VAL_DOUBLE_DOTTED));
    } else if d.dotted {
        attrs.push((DOTTED, VAL_DOTTED));
    }
    if d.division == Division::NORMAL {
        w.leaf(DURATION, &attrs, "");
    } else {
        w.open(DURATION, &attrs);
        let (enters, times) = (d.division.enters.to_string(), d.division.times.to_string());
        w.leaf(DIVISION_TYPE, &[(ENTERS, &enters), (TIMES, &times)], "");
        w.close(DURATION);
    }
}

fn write_voice(w: &mut XmlWriter, v: &Voice) {
    let mut attrs: Vec<(&str, &str)> = Vec::new();
    if v.notes.is_empty() {
        attrs.push((EMPTY, if v.empty { "true" } else { "false" }));
    }
    if v.direction != VoiceDirection::Auto {
        attrs.push((DIRECTION, VOICE_DIRECTIONS.write(v.direction)));
    }
    w.open(VOICE, &attrs);
    write_duration(w, &v.duration);
    let mut previous: Option<&Note> = None;
    for note in &v.notes {
        write_note(w, note, previous);
        previous = Some(note);
    }
    w.close(VOICE);
}

fn write_note(w: &mut XmlWriter, note: &Note, previous: Option<&Note>) {
    let (fret, string, vel) = (note.fret.to_string(), note.string.to_string(), note.velocity.to_string());
    let mut attrs: Vec<(&str, &str)> = vec![(VALUE, &fret), (STRING, &string)];
    if note.tied {
        attrs.push((TIED_NOTE, "true"));
    }
    if previous.is_none_or(|p| p.velocity != note.velocity) {
        attrs.push((VELOCITY, &vel));
    }
    if note.effect.is_default() {
        w.leaf(NOTE, &attrs, "");
    } else {
        w.open(NOTE, &attrs);
        write_effect(w, &note.effect);
        w.close(NOTE);
    }
}

fn write_effect(w: &mut XmlWriter, e: &NoteEffect) {
    for (on, tag) in [
        (e.vibrato, VIBRATO),
        (e.dead_note, DEAD_NOTE),
        (e.slide.is_some(), SLIDE),
        (e.hammer, HAMMER),
        (e.ghost_note, GHOST_NOTE),
        (e.accentuated, ACCENTUATED_NOTE),
        (e.heavy_accentuated, HEAVY_ACCENTUATED_NOTE),
        (e.palm_mute, PALM_MUTE),
        (e.staccato, STACCATO),
        (e.tapping, TAPPING),
        (e.slapping, SLAPPING),
        (e.popping, POPPING),
        (e.fade_in, FADE_IN),
        (e.let_ring, LET_RING),
    ] {
        if on {
            w.leaf(tag, &[], "");
        }
    }
    let curves = [(BEND, e.bend.as_ref().map(|b| &b.points)), (TREMOLO_BAR, e.tremolo_bar.as_ref().map(|b| &b.points))];
    for (tag, points) in curves {
        if let Some(points) = points {
            w.open(tag, &[]);
            for p in points {
                let (pos, val) = (p.position.to_string(), p.value.to_string());
                w.leaf(POINT, &[(POSITION, &pos), (VALUE, &val)], "");
            }
            w.close(tag);
        }
    }
    if let Some(h) = &e.harmonic {
        let data = h.data.to_string();
        w.leaf(HARMONIC, &[(TYPE, HARMONICS.write(h.kind)), (DATA, &data)], "");
    }
    if let Some(g) = &e.grace {
        let (fret, dur, dynamic) = (g.fret.to_string(), grace_duration_write(g.duration).to_string(), g.velocity.to_string());
        w.leaf(
            GRACE,
            &[
                (FRET, &fret),
                (DURATION, &dur),
                (DYNAMIC, &dynamic),
                (TRANSITION, TRANSITIONS.write(g.transition)),
                (ON_BEAT, if g.on_beat { "true" } else { "false" }),
                (DEAD, if g.dead { "true" } else { "false" }),
            ],
            "",
        );
    }
    if let Some(t) = &e.trill {
        let (fret, dur) = (t.fret.to_string(), t.duration.value.denominator().to_string());
        w.leaf(TRILL, &[(FRET, &fret), (DURATION, &dur)], "");
    }
    if let Some(t) = &e.tremolo_picking {
        let dur = t.duration.value.denominator().to_string();
        w.leaf(TREMOLO_PICKING, &[(DURATION, &dur)], "");
    }
}
