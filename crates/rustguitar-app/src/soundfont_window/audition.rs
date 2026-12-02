//! Previewing a SoundFont before using it: a second, short-lived player with its own synth plays
//! a few bars (of the open song, or a built-in demo when the song is empty). The main player and
//! its SoundFont are not touched, so "Use" is the only thing that switches.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use tg_midi::{BuildOptions, Sequence, build};
use tg_model::*;
use tg_player::{Output, Player, Status};

/// How many measures of the open song a preview plays.
const SONG_MEASURES: usize = 8;

pub enum State {
    Loading,
    Playing,
    Finished,
    Failed(String),
}

pub struct Audition {
    player: Player,
    font: PathBuf,
    /// Where the material came from, for the window ("your song from bar 5").
    pub label: String,
}

impl Audition {
    /// Opens its own synth on `font` (loaded on a background thread) and starts as soon as it's ready.
    pub fn start(font: &Path, song: &Song, from_measure: usize, volume: f32) -> Audition {
        let (seq, label) = material(song, from_measure);
        let mut player = Player::new();
        player.open(&Output::Synth { soundfont: font.to_path_buf() });
        player.set_master_volume(volume);
        player.set_sequence(seq, Some(0.0));
        player.play(Some(0.0), None);
        Audition { player, font: font.to_path_buf(), label }
    }

    pub fn font(&self) -> &Path {
        &self.font
    }

    /// Call every frame while it exists.
    pub fn poll(&mut self) -> State {
        let ended = self.player.poll();
        match self.player.status() {
            Status::Error(e) => State::Failed(e.clone()),
            Status::Loading(_) => State::Loading,
            Status::Ready(_) if ended || (!self.player.is_playing() && self.player.position() > 0.0) => State::Finished,
            Status::Ready(_) => State::Playing,
        }
    }
}

impl Drop for Audition {
    fn drop(&mut self) {
        self.player.stop();
    }
}

/// The open song from `from_measure` if it has any notes, else the demo.
fn material(song: &Song, from_measure: usize) -> (Arc<Sequence>, String) {
    let has_notes = song.tracks.iter().any(|t| t.measures.iter().any(|m| m.beats.iter().any(|b| b.notes().next().is_some())));
    if has_notes && !song.headers.is_empty() {
        let first = from_measure.min(song.headers.len() - 1);
        let last = (first + SONG_MEASURES - 1).min(song.headers.len() - 1);
        let seq = build(song, &BuildOptions { range: Some((first, last)), ..Default::default() });
        (Arc::new(seq), format!("your song, bars {}–{}", first + 1, last + 1))
    } else {
        (Arc::new(build(&demo_song(), &BuildOptions::default())), "a short demo (guitar, bass and drums)".into())
    }
}

/// Five bars of fingerpicked acoustic guitar, bass and drums: enough to hear the main GM sounds.
pub fn demo_song() -> Song {
    let mut song = Song::empty();
    song.info.name = "SoundFont preview".into();
    song.channels.push(Channel::new(1, 25)); // acoustic guitar (steel)
    song.channels.push(Channel::new(2, 33)); // electric bass (finger)
    song.channels.push(Channel::percussion(3));
    song.tracks.push(Track::new("Guitar", 1, &tuning::GUITAR_STANDARD));
    song.tracks.push(Track::new("Bass", 2, &tuning::BASS_4_STANDARD));
    song.tracks.push(Track::new("Drums", 3, &tuning::GUITAR_STANDARD));
    for _ in 0..5 {
        song.push_measure();
    }
    for h in &mut song.headers {
        h.tempo.value = 96.0;
    }
    // (string, fret), low to high; strings count from the highest (1)
    let g = [(6, 3), (5, 2), (4, 0), (3, 0), (2, 0), (1, 3)];
    let em = [(6, 0), (5, 2), (4, 2), (3, 0), (2, 0), (1, 0)];
    let c = [(5, 3), (4, 2), (3, 0), (2, 1), (1, 0)];
    let d = [(4, 0), (3, 2), (2, 3), (1, 2)];
    let chords: [&[(u8, u8)]; 4] = [&g, &em, &c, &d];
    let bass_roots = [(4, 3), (4, 0), (3, 3), (2, 0)]; // G, E, C, D
    let eighth = Duration::new(NoteValue::Eighth);
    let quarter = Duration::new(NoteValue::Quarter);
    let whole = Duration::new(NoteValue::Whole);

    for (m, chord) in chords.iter().enumerate() {
        let start = song.headers[m].start;
        let n = chord.len();
        let pattern = [0, n - 3, n - 2, n - 1, n - 2, n - 3, n - 2, n - 1];
        song.tracks[0].measures[m].beats = (0..8).map(|i| beat(start + i as Tick * eighth.ticks(), eighth, &[chord[pattern[i]]])).collect();
        song.tracks[1].measures[m].beats = (0..4).map(|i| beat(start + i as Tick * quarter.ticks(), quarter, &[bass_roots[m]])).collect();
        song.tracks[2].measures[m].beats = (0..8)
            .map(|i| {
                let mut hits = vec![(1, 42)]; // closed hi-hat
                match i {
                    0 | 4 => hits.push((3, 36)), // kick
                    2 | 6 => hits.push((2, 38)), // snare
                    _ => {}
                }
                beat(start + i as Tick * eighth.ticks(), eighth, &hits)
            })
            .collect();
    }
    // final bar: ring out on G with a crash
    let start = song.headers[4].start;
    song.tracks[0].measures[4].beats = vec![beat(start, whole, &g)];
    song.tracks[1].measures[4].beats = vec![beat(start, whole, &[(4, 3)])];
    song.tracks[2].measures[4].beats = vec![beat(start, whole, &[(1, 49), (3, 36)])];
    song
}

fn beat(start: Tick, duration: Duration, notes: &[(u8, u8)]) -> Beat {
    let mut b = Beat::new(start);
    b.voices[0] = Voice { duration, notes: notes.iter().map(|&(s, f)| Note::new(s, f)).collect(), empty: false, ..Default::default() };
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_plays_all_three_instruments_for_about_twelve_seconds() {
        let song = demo_song();
        let seq = build(&song, &BuildOptions::default());
        assert!((11.0..14.0).contains(&seq.length_seconds), "{}", seq.length_seconds);
        assert_eq!(seq.track_count, 3);
        let tracks: std::collections::HashSet<u16> = seq.notes.iter().map(|n| n.track).collect();
        assert!(tracks.contains(&0) && tracks.contains(&1) && tracks.contains(&2));
    }

    #[test]
    fn previews_the_open_song_when_it_has_notes() {
        let empty = Song::new_default();
        assert!(material(&empty, 0).1.contains("demo"));
        let song = demo_song();
        let (seq, label) = material(&song, 3);
        assert_eq!(label, "your song, bars 4–5");
        assert!(seq.length_seconds > 4.0 && seq.length_seconds < 6.0, "{}", seq.length_seconds);
    }
}
