//! MusicXML 4.0: exporter (`.musicxml`) and importer (`.musicxml` and `.mxl`).
//!
//! [`export`] turns a [`Song`] into an uncompressed, UTF-8, partwise
//! MusicXML 4.0 document that MuseScore, Guitar Pro, Finale, Dorico and
//! other notation programs can open.
//!
//! * Each fretted track becomes one part with two staves: standard
//!   notation (treble or bass clef, an octave above sounding pitch for
//!   guitars and basses, like the app shows it) and a tab staff carrying
//!   the tuning, capo and every note's string and fret.
//! * Drum tracks become a percussion staff with one instrument per General
//!   MIDI drum sound. Other instruments get a notation staff only.
//! * Durations are exact: `divisions` is chosen so every note, tuplet and
//!   gap of the song is an integer (see `divisions.rs`); nothing is rounded.
//! * Every technique the model stores is written (ties, hammer-ons, slides,
//!   bends, harmonics, palm mute, let ring, vibrato, dead and ghost notes,
//!   accents, grace notes, tremolo picking, trills, fade-in, tapping, slap,
//!   pop, strums, pick strokes, dynamics, text), plus chord symbols with
//!   fret diagrams, lyrics placed exactly as in the app, repeats, alternate
//!   endings, markers, tempo, triplet feel and line breaks.
//!
//! The exporter never panics and always produces a well-formed document,
//! whatever the song (empty tracks, no measures, 7/8-string guitars,
//! basses, malformed data from old files). It is a single linear pass:
//! a 2000-bar song exports in milliseconds.
//!
//! Module layout: `xml` (writer + escaping), `divisions` (exact timing),
//! `pitch` (spelling, clefs), `drums` (GM drum map), `chord_symbol`
//! (chord-name parser), `plan` (staves and channels per part),
//! `analysis` (cross-beat links per track), `header` (identification,
//! credits, part list), `part` (measures, attributes, voices), `note` and
//! `direction` (the elements themselves).

mod analysis;
mod chord_symbol;
mod direction;
mod divisions;
mod drums;
mod header;
mod import;
mod note;
mod part;
mod pitch;
mod plan;
mod xml;

#[cfg(test)]
mod tests;

pub use import::{ImportError, import, is_musicxml, is_mxl};

use tg_model::{Song, Track};

/// File extension of uncompressed MusicXML.
pub const EXTENSION: &str = "musicxml";

/// Which staves a fretted track gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Staves {
    /// Standard notation above tablature (the Guitar Pro layout).
    #[default]
    NotationAndTab,
    NotationOnly,
    TabOnly,
}

/// Export settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportOptions {
    /// Track indices to export, in output order; `None` exports all tracks.
    /// Out-of-range and repeated indices are ignored.
    pub tracks: Option<Vec<usize>>,
    /// Staves of fretted tracks. Drum tracks always get one percussion
    /// staff, other instruments one notation staff.
    pub staves: Staves,
    /// `YYYY-MM-DD` for `<encoding-date>`. `None` leaves it out, which
    /// keeps the export a pure function of the song (the app passes
    /// today's date).
    pub encoding_date: Option<String>,
    /// Software named in `<encoding>`; `None` writes "RustGuitar". The app
    /// can pass its full name and version.
    pub software: Option<String>,
}

/// Export `song` as a MusicXML 4.0 partwise document.
pub fn export(song: &Song, opts: &ExportOptions) -> String {
    let mut selected: Vec<usize> = match &opts.tracks {
        Some(list) => {
            let mut seen = vec![false; song.tracks.len()];
            list.iter().copied().filter(|&i| i < song.tracks.len() && !std::mem::replace(&mut seen[i], true)).collect()
        }
        None => (0..song.tracks.len()).collect(),
    };
    // MusicXML needs at least one part with at least one measure.
    let patched;
    let song = if song.headers.is_empty() || selected.is_empty() {
        patched = minimal(song, &mut selected);
        &patched
    } else {
        song
    };

    let plans = plan::plan(song, &selected, opts.staves);
    let timing = divisions::Timing::new(song, &selected);
    let endings = part::endings(&song.headers);
    let notes: usize =
        selected.iter().map(|&t| song.tracks[t].measures.iter().flat_map(|m| &m.beats).map(|b| b.notes().count() + 1).sum::<usize>()).sum();
    let mut x = xml::Xml::with_capacity(16 * 1024 + notes * 700);
    header::write(&mut x, song, opts, &plans);
    for (k, p) in plans.iter().enumerate() {
        part::PartWriter::new(song, p, timing, &endings, k == 0).write(&mut x);
    }
    x.end("score-partwise");
    x.finish()
}

/// A copy of `song` that has at least one measure and one selected track
/// (an empty, rest-filled guitar part if nothing else).
fn minimal(song: &Song, selected: &mut Vec<usize>) -> Song {
    let mut s = song.clone();
    if s.headers.is_empty() {
        s.push_measure();
    }
    if selected.is_empty() {
        let channel = match s.channels.first() {
            Some(c) => c.id,
            None => {
                let id = s.next_channel_id();
                s.channels.push(tg_model::Channel::new(id, 25));
                id
            }
        };
        s.tracks.push(Track::new("", channel, &tg_model::tuning::GUITAR_STANDARD));
        s.update_starts();
        *selected = vec![s.tracks.len() - 1];
    }
    s
}
