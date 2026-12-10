//! Plain-text ASCII tablature exporter (`.txt`), matching TuxGuitar's
//! `TuxGuitar-ascii` layout with 80-column line wrapping, tuning labels,
//! aligned chord names and common guitar technique markers.

use std::fmt::Write as _;

use tg_model::{Beat, HarmonicKind, Note, QUARTER, Song, Tick, Track};

const NOTE_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const MAX_LINE_LEN: usize = 80;

/// Export a song as human-readable ASCII tablature.
pub fn export_ascii(song: &Song) -> String {
    let mut out = String::with_capacity(4096);
    if !song.info.name.is_empty() {
        let _ = writeln!(out, "Title: {}", song.info.name);
    }
    if !song.info.artist.is_empty() {
        let _ = writeln!(out, "Artist: {}", song.info.artist);
    }
    if !song.info.album.is_empty() {
        let _ = writeln!(out, "Album: {}", song.info.album);
    }
    if !song.info.author.is_empty() {
        let _ = writeln!(out, "Author: {}", song.info.author);
    }
    if let Some(h) = song.headers.first() {
        let _ = writeln!(out, "Tempo: {} BPM", h.tempo.quarter_bpm().round() as i32);
    }

    for (ti, track) in song.tracks.iter().enumerate() {
        out.push('\n');
        write_track(&mut out, song, ti, track);
    }
    out
}

fn format_note(note: &Note, next: Option<&Note>) -> String {
    if note.effect.dead_note {
        return "x".into();
    }
    if note.tied {
        return format!("({})", note.fret);
    }
    let mut s = if note.effect.ghost_note {
        format!("({})", note.fret)
    } else if matches!(note.effect.harmonic.map(|h| h.kind), Some(HarmonicKind::Natural)) {
        format!("<{}>", note.fret)
    } else {
        note.fret.to_string()
    };
    if note.effect.hammer {
        if let Some(nn) = next {
            s.push(if nn.fret < note.fret { 'p' } else { 'h' });
        } else {
            s.push('h');
        }
    } else if note.effect.slide.is_some() {
        s.push('/');
    } else if note.effect.bend.is_some() {
        s.push('b');
    } else if note.effect.vibrato {
        s.push('~');
    } else if note.effect.tapping {
        s.push('t');
    }
    s
}

fn note_on(beat: &Beat, string: u8) -> Option<&Note> {
    beat.voices[0].note_on_string(string).or_else(|| beat.voices[1].note_on_string(string))
}

fn duration_spacing(len: Tick) -> usize {
    if len <= QUARTER / 8 {
        1
    } else if len <= QUARTER / 4 {
        2
    } else if len <= QUARTER / 2 {
        3
    } else if len <= QUARTER {
        4
    } else if len <= QUARTER * 2 {
        5
    } else {
        6
    }
}

fn beat_cell_width(beat: &Beat, next: Option<&Beat>, m_end: Tick, string_count: usize) -> usize {
    let mut max_len = beat.chord.as_ref().map(|c| c.name.len()).unwrap_or(0);
    for s in 1..=(string_count as u8) {
        if let Some(n) = note_on(beat, s) {
            let next_n = next.and_then(|nb| note_on(nb, s));
            max_len = max_len.max(format_note(n, next_n).len());
        }
    }
    let len = next.map(|nb| nb.start - beat.start).unwrap_or_else(|| m_end - beat.start);
    let mut w = duration_spacing(len);
    if w <= max_len {
        w = max_len + 1;
    }
    w
}

fn write_track(out: &mut String, song: &Song, ti: usize, track: &Track) {
    let _ = writeln!(out, "Track {}: {}", ti + 1, track.name);
    let is_perc = song.track_is_percussion(ti);
    let n_str = track.strings.len();
    if n_str == 0 || track.measures.is_empty() {
        return;
    }
    let labels: Vec<String> = if is_perc {
        (0..n_str).map(|i| format!("D{}", i + 1)).collect()
    } else {
        track.strings.iter().map(|s| NOTE_NAMES[(s.value as usize) % 12].to_string()).collect()
    };
    let label_w = labels.iter().map(String::len).max().unwrap_or(1);

    let mut mi = 0usize;
    while mi < track.measures.len() {
        // Choose how many measures fit on this line (at least 1).
        let start_m = mi;
        let mut line_w = label_w + 1;
        while mi < track.measures.len() {
            let m = &track.measures[mi];
            let m_end = song.headers.get(mi).map(|h| h.end()).unwrap_or(0);
            let mut mw = 2usize; // "|-"
            for bi in 0..m.beats.len() {
                let next = m.beats.get(bi + 1);
                mw += beat_cell_width(&m.beats[bi], next, m_end, n_str);
            }
            if mi > start_m && line_w + mw > MAX_LINE_LEN {
                break;
            }
            line_w += mw;
            mi += 1;
        }
        let end_m = mi;

        // Chord / marker line above the staff (only if any bar in this row has chords or markers)
        let has_top = (start_m..end_m).any(|m_idx| {
            song.headers.get(m_idx).and_then(|h| h.marker.as_ref()).is_some()
                || track.measures[m_idx].beats.iter().any(|b| b.chord.is_some())
        });
        if has_top {
            let mut top = " ".repeat(label_w);
            for (m_idx, m) in track.measures.iter().enumerate().take(end_m).skip(start_m) {
                let m_end = song.headers.get(m_idx).map(|h| h.end()).unwrap_or(0);
                top.push_str("  ");
                for bi in 0..m.beats.len() {
                    let b = &m.beats[bi];
                    let next = m.beats.get(bi + 1);
                    let w = beat_cell_width(b, next, m_end, n_str);
                    let label = b.chord.as_ref().map(|c| c.name.as_str()).unwrap_or("");
                    top.push_str(label);
                    if w > label.len() {
                        top.push_str(&" ".repeat(w - label.len()));
                    }
                }
            }
            let _ = writeln!(out, "{}", top.trim_end());
        }

        // String lines
        for (si, label) in labels.iter().enumerate() {
            let s_num = (si + 1) as u8;
            let _ = write!(out, "{label:<label_w$}");
            for (m_idx, m) in track.measures.iter().enumerate().take(end_m).skip(start_m) {
                let m_end = song.headers.get(m_idx).map(|h| h.end()).unwrap_or(0);
                out.push_str("|-");
                for bi in 0..m.beats.len() {
                    let b = &m.beats[bi];
                    let next = m.beats.get(bi + 1);
                    let w = beat_cell_width(b, next, m_end, n_str);
                    let cell = note_on(b, s_num).map(|n| format_note(n, next.and_then(|nb| note_on(nb, s_num)))).unwrap_or_default();
                    out.push_str(&cell);
                    for _ in cell.len()..w {
                        out.push('-');
                    }
                }
            }
            out.push_str("|\n");
        }
        out.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_model::*;

    #[test]
    fn ascii_tab_renders_notes_and_chords() {
        let mut song = Song::new_default();
        song.info.name = "Smoke".into();
        song.set_note(BeatRef { track: 0, measure: 0, beat: 0 }, 0, 1, 5);
        song.tracks[0].measures[0].beats[0].voices[0].notes[0].effect.hammer = true;
        song.tracks[0].measures[0].beats[0].chord = Some(Chord { name: "Am".into(), first_fret: 1, strings: vec![Some(0); 6] });
        let txt = export_ascii(&song);
        assert!(txt.contains("Title: Smoke"));
        assert!(txt.contains("Am"));
        assert!(txt.contains("E|-5h"));
    }
}
