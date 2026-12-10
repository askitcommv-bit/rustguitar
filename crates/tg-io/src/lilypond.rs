//! LilyPond (`.ly`) score exporter, ported cleanly onto `tg-model` for
//! LilyPond 2.24+ with paired standard notation (`\Staff`) and tablature
//! (`\TabStaff`), custom string tunings, repeats, tuplets, chords, lyrics
//! and drum staves.

use std::fmt::Write as _;

use tg_model::{Beat, Clef, Division, Duration, Measure, MeasureHeader, NoteValue, Song, Tempo, Track};

const SHARP_NAMES: [&str; 12] = ["c", "cis", "d", "dis", "e", "f", "fis", "g", "gis", "a", "ais", "b"];
const FLAT_NAMES: [&str; 12] = ["c", "des", "d", "ees", "e", "f", "ges", "g", "aes", "a", "bes", "b"];

fn ly_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"").replace(['\r', '\n'], " ")
}

fn pitch_name(midi: i32, use_flats: bool) -> String {
    let clamped = midi.clamp(0, 127);
    let pc = (clamped % 12) as usize;
    let octave = (clamped / 12) - 4; // MIDI 48 (C3) = c, MIDI 60 (C4) = c', MIDI 36 (C2) = c,
    let mut name = String::from(if use_flats { FLAT_NAMES[pc] } else { SHARP_NAMES[pc] });
    if octave > 0 {
        for _ in 0..octave {
            name.push('\'');
        }
    } else if octave < 0 {
        for _ in 0..(-octave) {
            name.push(',');
        }
    }
    name
}

fn key_name(key: i8) -> &'static str {
    match key.clamp(-7, 7) {
        -7 => "ces",
        -6 => "ges",
        -5 => "des",
        -4 => "aes",
        -3 => "ees",
        -2 => "bes",
        -1 => "f",
        0 => "c",
        1 => "g",
        2 => "d",
        3 => "a",
        4 => "e",
        5 => "b",
        6 => "fis",
        _ => "cis",
    }
}

fn clef_str(c: Clef) -> &'static str {
    match c {
        Clef::Treble => "treble_8",
        Clef::Bass => "bass_8",
        Clef::Tenor => "tenor",
        Clef::Alto => "alto",
    }
}

fn duration_str(d: Duration) -> String {
    let mut s = d.value.denominator().to_string();
    if d.double_dotted {
        s.push_str("..");
    } else if d.dotted {
        s.push('.');
    }
    s
}

fn drum_name(midi: u8) -> &'static str {
    match midi {
        35 | 36 => "bd",
        37 => "ss",
        38 | 40 => "sn",
        41 | 43 => "toml",
        42 => "hhc",
        44 => "hhp",
        45 | 47 => "tomm",
        46 => "hho",
        48 | 50 => "tomh",
        49 | 57 => "cymc",
        51 | 59 => "cymr",
        52 => "cymch",
        53 => "rb",
        55 => "cyms",
        56 => "cb",
        _ => "sn",
    }
}

fn track_id(i: usize) -> String {
    let mut n = i + 1;
    let mut out = String::from("track");
    let mut letters = Vec::new();
    while n > 0 {
        n -= 1;
        letters.push((b'A' + (n % 26) as u8) as char);
        n /= 26;
    }
    for c in letters.into_iter().rev() {
        out.push(c);
    }
    out
}

/// Export a song as a LilyPond (`.ly`) source file.
pub fn export_lilypond(song: &Song) -> String {
    let mut out = String::with_capacity(8192);
    out.push_str("\\version \"2.24.0\"\n\n");
    out.push_str("\\header {\n");
    if !song.info.name.is_empty() {
        let _ = writeln!(out, "  title = \"{}\"", ly_escape(&song.info.name));
    }
    if !song.info.artist.is_empty() {
        let _ = writeln!(out, "  subtitle = \"{}\"", ly_escape(&song.info.artist));
    }
    if !song.info.author.is_empty() {
        let _ = writeln!(out, "  composer = \"{}\"", ly_escape(&song.info.author));
    }
    if !song.info.copyright.is_empty() {
        let _ = writeln!(out, "  copyright = \"{}\"", ly_escape(&song.info.copyright));
    }
    out.push_str("  tagline = \"Exported by RustGuitar\"\n");
    out.push_str("}\n\n");

    out.push_str("\\paper {\n  ragged-bottom = ##t\n}\n\n");

    for (ti, track) in song.tracks.iter().enumerate() {
        let id = track_id(ti);
        let is_perc = song.track_is_percussion(ti);
        let _ = writeln!(out, "{id}Music = {{");
        write_track_music(&mut out, song, track, is_perc);
        out.push_str("}\n\n");
    }

    out.push_str("\\score {\n  <<\n");
    for (ti, track) in song.tracks.iter().enumerate() {
        let id = track_id(ti);
        let is_perc = song.track_is_percussion(ti);
        let name = ly_escape(&track.name);
        if is_perc {
            let _ = writeln!(out, "    \\new DrumStaff \\with {{ instrumentName = \"{name}\" }} {{");
            let _ = writeln!(out, "      \\drummode {{ \\{id}Music }}");
            out.push_str("    }\n");
        } else {
            let tuning_notes: Vec<String> = track.strings.iter().rev().map(|s| pitch_name(i32::from(s.value), false)).collect();
            let _ = writeln!(out, "    \\new StaffGroup \\with {{ instrumentName = \"{name}\" }} <<");
            let _ = writeln!(out, "      \\new Staff {{ \\{id}Music }}");
            if !tuning_notes.is_empty() {
                let _ = writeln!(
                    out,
                    "      \\new TabStaff \\with {{ stringTunings = \\stringTuning <{}> }} {{ \\{id}Music }}",
                    tuning_notes.join(" ")
                );
            }
            if !track.lyrics.text.trim().is_empty() {
                let words = track.lyrics.text.split_whitespace().map(ly_escape).collect::<Vec<_>>().join(" ");
                let _ = writeln!(out, "      \\addlyrics {{ {words} }}");
            }
            out.push_str("    >>\n");
        }
    }
    out.push_str("  >>\n  \\layout {}\n}\n");
    out
}

fn write_track_music(out: &mut String, song: &Song, track: &Track, is_perc: bool) {
    let mut prev_ts = None;
    let mut prev_tempo: Option<Tempo> = None;
    let mut prev_clef = None;
    let mut prev_key = None;

    for (mi, measure) in track.measures.iter().enumerate() {
        let header = song.headers.get(mi).cloned().unwrap_or_default();
        write_measure(out, track, measure, &header, is_perc, &mut prev_ts, &mut prev_tempo, &mut prev_clef, &mut prev_key);
    }
    out.push_str("  \\bar \"|.\"\n");
}

#[allow(clippy::too_many_arguments)]
fn write_measure(
    out: &mut String,
    track: &Track,
    measure: &Measure,
    header: &MeasureHeader,
    is_perc: bool,
    prev_ts: &mut Option<(u8, u8)>,
    prev_tempo: &mut Option<Tempo>,
    prev_clef: &mut Option<Clef>,
    prev_key: &mut Option<i8>,
) {
    out.push_str("  ");
    if header.repeat_open {
        out.push_str("\\bar \".|:\" ");
    }
    if !is_perc && *prev_clef != Some(measure.clef) {
        let _ = write!(out, "\\clef \"{}\" ", clef_str(measure.clef));
        *prev_clef = Some(measure.clef);
    }
    if !is_perc && *prev_key != Some(measure.key_signature) {
        let _ = write!(out, "\\key {} \\major ", key_name(measure.key_signature));
        *prev_key = Some(measure.key_signature);
    }
    let ts = (header.time_signature.numerator, header.time_signature.denominator.denominator());
    if *prev_ts != Some(ts) {
        let _ = write!(out, "\\time {}/{} ", ts.0, ts.1);
        *prev_ts = Some(ts);
    }
    if *prev_tempo != Some(header.tempo) {
        let unit = match (header.tempo.base, header.tempo.dotted) {
            (NoteValue::Eighth, false) => "8",
            (NoteValue::Quarter, true) => "4.",
            (NoteValue::Half, false) => "2",
            (NoteValue::Half, true) => "2.",
            _ => "4",
        };
        let _ = write!(out, "\\tempo {unit} = {} ", header.tempo.value.round() as i32);
        *prev_tempo = Some(header.tempo);
    }
    if let Some(m) = &header.marker {
        let _ = write!(out, "\\mark \"{}\" ", ly_escape(&m.title));
    }

    let use_flats = measure.key_signature < 0;
    let mut in_tuplet: Option<Division> = None;

    for (bi, beat) in measure.beats.iter().enumerate() {
        let v = &beat.voices[0];
        if v.empty {
            continue;
        }
        let div = v.duration.division;
        if in_tuplet != Some(div) {
            if in_tuplet.is_some() {
                out.push_str("} ");
                in_tuplet = None;
            }
            if div != Division::NORMAL {
                let _ = write!(out, "\\tuplet {}/{} {{ ", div.enters, div.times);
                in_tuplet = Some(div);
            }
        }
        write_beat(out, track, beat, measure.beats.get(bi + 1), is_perc, use_flats);
    }
    if in_tuplet.is_some() {
        out.push_str("} ");
    }
    if header.repeat_close > 0 {
        out.push_str("\\bar \":|.\" ");
    } else {
        out.push_str("| ");
    }
    if header.line_break {
        out.push_str("\\break ");
    }
    out.push('\n');
}

fn write_beat(out: &mut String, track: &Track, beat: &Beat, next: Option<&Beat>, is_perc: bool, use_flats: bool) {
    let v = &beat.voices[0];
    let dur = duration_str(v.duration);
    if v.notes.is_empty() {
        let _ = write!(out, "r{dur} ");
        return;
    }

    let mut need_tie = false;
    let mut is_dead = false;
    let mut is_pm = false;
    let mut is_slide = false;
    let mut is_accent = false;
    let mut is_staccato = false;

    for n in &v.notes {
        is_dead |= n.effect.dead_note;
        is_pm |= n.effect.palm_mute;
        is_slide |= n.effect.slide.is_some();
        is_accent |= n.effect.accentuated || n.effect.heavy_accentuated;
        is_staccato |= n.effect.staccato;
        if let Some(nb) = next
            && nb.voices[0].notes.iter().any(|nn| nn.string == n.string && nn.tied)
        {
            need_tie = true;
        }
    }

    if is_dead {
        out.push_str("\\deadNote ");
    }
    if is_pm {
        out.push_str("\\palmMute ");
    }

    if v.notes.len() == 1 {
        let n = &v.notes[0];
        if is_perc {
            let _ = write!(out, "{}{dur}", drum_name(n.fret));
        } else {
            let p = pitch_name(track.note_pitch(n), use_flats);
            let harm = if n.effect.harmonic.is_some() { "\\harmonic" } else { "" };
            let _ = write!(out, "{p}\\{}{harm}{dur}", n.string);
        }
    } else {
        out.push('<');
        for (i, n) in v.notes.iter().enumerate() {
            if i > 0 {
                out.push(' ');
            }
            if is_perc {
                out.push_str(drum_name(n.fret));
            } else {
                let p = pitch_name(track.note_pitch(n), use_flats);
                let harm = if n.effect.harmonic.is_some() { "\\harmonic" } else { "" };
                let _ = write!(out, "{p}\\{}{harm}", n.string);
            }
        }
        let _ = write!(out, ">{dur}");
    }

    if is_staccato {
        out.push_str("-.");
    }
    if is_accent {
        out.push_str("->");
    }
    if is_slide {
        out.push_str("\\glissando");
    }
    if let Some(ch) = &beat.chord
        && !ch.name.is_empty()
    {
        let _ = write!(out, "^\"{}\"", ly_escape(&ch.name));
    } else if let Some(txt) = &beat.text
        && !txt.is_empty()
    {
        let _ = write!(out, "^\"{}\"", ly_escape(txt));
    }
    if need_tie {
        out.push('~');
    }
    out.push(' ');
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_model::*;

    #[test]
    fn lilypond_exports_staff_and_tab() {
        let mut song = Song::new_default();
        song.info.name = "Etude".into();
        song.set_note(BeatRef { track: 0, measure: 0, beat: 0 }, 0, 1, 0);
        let ly = export_lilypond(&song);
        assert!(ly.contains("\\version \"2.24.0\""));
        assert!(ly.contains("title = \"Etude\""));
        assert!(ly.contains("\\new TabStaff"));
        assert!(ly.contains("\\stringTuning"));
        assert!(ly.contains("e'\\1"));
    }
}
