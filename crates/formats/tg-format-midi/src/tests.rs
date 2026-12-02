//! Importer tests. SMF buffers are built with a tiny encoder below.

use super::*;
use tg_model::{Channel, Division, NoteValue, QUARTER, Song, Tick, Track};

const PPQ: u32 = 480;

// ---------------------------------------------------------------------------
// Tiny SMF encoder
// ---------------------------------------------------------------------------

fn vlq(mut v: u32, out: &mut Vec<u8>) {
    let mut buf = [0u8; 4];
    let mut n = 0;
    loop {
        buf[n] = (v & 0x7F) as u8;
        n += 1;
        v >>= 7;
        if v == 0 {
            break;
        }
    }
    for i in (0..n).rev() {
        out.push(buf[i] | if i > 0 { 0x80 } else { 0 });
    }
}

/// Events are sorted by tick (stable) when the track is finished.
#[derive(Default)]
struct TrackBuilder {
    events: Vec<(u32, Vec<u8>)>,
}

impl TrackBuilder {
    fn raw(&mut self, tick: u32, bytes: &[u8]) -> &mut Self {
        self.events.push((tick, bytes.to_vec()));
        self
    }
    fn on(&mut self, tick: u32, ch: u8, key: u8, vel: u8) -> &mut Self {
        self.raw(tick, &[0x90 | ch, key, vel])
    }
    fn off(&mut self, tick: u32, ch: u8, key: u8) -> &mut Self {
        self.raw(tick, &[0x80 | ch, key, 0])
    }
    fn note(&mut self, start: u32, len: u32, ch: u8, key: u8) -> &mut Self {
        self.on(start, ch, key, 100).off(start + len, ch, key)
    }
    fn meta(&mut self, tick: u32, kind: u8, data: &[u8]) -> &mut Self {
        let mut b = vec![0xFF, kind];
        vlq(data.len() as u32, &mut b);
        b.extend_from_slice(data);
        self.raw(tick, &b)
    }
    fn tempo(&mut self, tick: u32, bpm: u32) -> &mut Self {
        let usq = 60_000_000 / bpm;
        self.meta(tick, 0x51, &[(usq >> 16) as u8, (usq >> 8) as u8, usq as u8])
    }
    fn time_sig(&mut self, tick: u32, num: u8, den_pow: u8) -> &mut Self {
        self.meta(tick, 0x58, &[num, den_pow, 24, 8])
    }
    fn name(&mut self, tick: u32, name: &str) -> &mut Self {
        self.meta(tick, 0x03, name.as_bytes())
    }
    fn build(&mut self) -> Vec<u8> {
        let mut events = std::mem::take(&mut self.events);
        events.sort_by_key(|e| e.0);
        let mut data = Vec::new();
        let mut last = 0;
        for (tick, bytes) in &events {
            vlq(tick - last, &mut data);
            data.extend_from_slice(bytes);
            last = *tick;
        }
        data.extend_from_slice(&[0, 0xFF, 0x2F, 0]);
        let mut chunk = b"MTrk".to_vec();
        chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
        chunk.extend_from_slice(&data);
        chunk
    }
}

fn smf(format: u16, division: u16, tracks: &[Vec<u8>]) -> Vec<u8> {
    let mut f = b"MThd\0\0\0\x06".to_vec();
    f.extend_from_slice(&format.to_be_bytes());
    f.extend_from_slice(&(tracks.len() as u16).to_be_bytes());
    f.extend_from_slice(&division.to_be_bytes());
    for t in tracks {
        f.extend_from_slice(t);
    }
    f
}

fn q(n: u32) -> u32 {
    n * PPQ
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Every voice of every measure must fill its measure exactly, beats must be
/// contiguous, and tied notes must continue a note on the same string with
/// the same fret.
fn assert_valid(song: &Song) {
    for (ti, track) in song.tracks.iter().enumerate() {
        assert_eq!(track.measures.len(), song.headers.len());
        let mut prev_notes: Vec<(u8, u8)> = Vec::new();
        for (mi, (m, h)) in track.measures.iter().zip(&song.headers).enumerate() {
            let mut pos = h.start;
            for b in &m.beats {
                assert_eq!(b.start, pos, "track {ti} measure {mi}: gap or overlap");
                assert!(!b.voices[0].empty);
                pos += b.voices[0].duration.ticks();
                for n in &b.voices[0].notes {
                    if n.tied {
                        assert!(prev_notes.contains(&(n.string, n.fret)), "track {ti} measure {mi}: tie without matching previous note");
                    }
                }
                prev_notes = b.voices[0].notes.iter().map(|n| (n.string, n.fret)).collect();
            }
            assert_eq!(pos, h.end(), "track {ti} measure {mi} not filled");
        }
    }
}

fn pitches(track: &Track, beat: &tg_model::Beat) -> Vec<i32> {
    let mut p: Vec<i32> = beat.voices[0].notes.iter().map(|n| track.note_pitch(n)).collect();
    p.sort();
    p
}

fn values(m: &tg_model::Measure) -> Vec<u8> {
    m.beats.iter().map(|b| b.voices[0].duration.value.denominator()).collect()
}

fn rests(m: &tg_model::Measure) -> Vec<bool> {
    m.beats.iter().map(|b| b.is_rest_beat()).collect()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn detects_midi() {
    assert!(is_midi(b"MThd\0\0\0\x06"));
    assert!(!is_midi(b"FICHIER GUITAR PRO"));
    assert!(!is_midi(b""));
}

#[test]
fn rejects_bad_headers() {
    assert_eq!(read(b"hello world, not midi"), Err(MidiImportError::NotMidi));
    assert_eq!(read(b"MThd\0\0"), Err(MidiImportError::Truncated));
    let t = TrackBuilder::default().note(0, q(1), 0, 60).build();
    assert_eq!(read(&smf(2, 480, std::slice::from_ref(&t))), Err(MidiImportError::UnsupportedFormat(2)));
    assert_eq!(read(&smf(0, 0, std::slice::from_ref(&t))), Err(MidiImportError::InvalidDivision));
    assert_eq!(read(&smf(1, 480, &[])), Err(MidiImportError::NoTracks));
    let empty = TrackBuilder::default().tempo(0, 90).build();
    assert_eq!(read(&smf(1, 480, &[empty])), Err(MidiImportError::Empty));
}

#[test]
fn format0_scale() {
    let mut t = TrackBuilder::default();
    t.name(0, "Scale");
    for (i, key) in [60u8, 62, 64, 65].into_iter().enumerate() {
        t.note(q(i as u32), q(1), 0, key);
    }
    let song = read(&smf(0, PPQ as u16, &[t.build()])).unwrap();
    assert_valid(&song);
    assert_eq!(song.info.name, "Scale");
    assert_eq!(song.headers.len(), 1);
    assert_eq!(song.tracks.len(), 1);
    assert_eq!(song.channels.len(), 1);
    let track = &song.tracks[0];
    assert_eq!(track.strings.len(), 6);
    let m = &track.measures[0];
    assert_eq!(values(m), vec![4, 4, 4, 4]);
    let got: Vec<Vec<i32>> = m.beats.iter().map(|b| pitches(track, b)).collect();
    assert_eq!(got, vec![vec![60], vec![62], vec![64], vec![65]]);
    // Lowest fret: 60 is B string fret 1, 64 the open high E.
    assert_eq!((m.beats[0].voices[0].notes[0].string, m.beats[0].voices[0].notes[0].fret), (2, 1));
    assert_eq!((m.beats[2].voices[0].notes[0].string, m.beats[2].voices[0].notes[0].fret), (1, 0));
}

#[test]
fn format1_meter_and_tempo() {
    let mut conductor = TrackBuilder::default();
    conductor.name(0, "Song Title").tempo(0, 100).time_sig(0, 3, 2).time_sig(q(3), 4, 2).tempo(q(7), 140);
    let mut t = TrackBuilder::default();
    t.name(0, "Lead");
    t.note(0, q(3), 0, 64); // dotted half filling the 3/4 bar
    t.note(q(3), q(4), 0, 67); // whole note in the 4/4 bar
    t.note(q(7), q(2), 0, 69); // half note in bar 3
    let song = read(&smf(1, PPQ as u16, &[conductor.build(), t.build()])).unwrap();
    assert_valid(&song);
    assert_eq!(song.info.name, "Song Title");
    assert_eq!(song.tracks[0].name, "Lead");
    assert_eq!(song.headers.len(), 3);
    assert_eq!(song.headers[0].time_signature.numerator, 3);
    assert_eq!(song.headers[1].time_signature.numerator, 4);
    assert_eq!(song.headers[1].start, 3 * QUARTER);
    assert!((song.headers[0].tempo.quarter_bpm() - 100.0).abs() < 0.01);
    assert!((song.headers[1].tempo.quarter_bpm() - 100.0).abs() < 0.01);
    assert!((song.headers[2].tempo.quarter_bpm() - 140.0).abs() < 0.01);
    let m = &song.tracks[0].measures;
    assert_eq!(m[0].beats.len(), 1);
    assert!(m[0].beats[0].voices[0].duration.dotted);
    assert_eq!(values(&m[0]), vec![2]);
    assert_eq!(values(&m[1]), vec![1]);
    assert_eq!(values(&m[2]), vec![2, 2]);
    assert_eq!(rests(&m[2]), vec![false, true]);
}

#[test]
fn chord_on_distinct_strings() {
    let mut t = TrackBuilder::default();
    for key in [48u8, 52, 55, 60, 64] {
        t.note(0, q(4), 0, key); // C major chord, whole note
    }
    let song = read(&smf(0, PPQ as u16, &[t.build()])).unwrap();
    assert_valid(&song);
    let track = &song.tracks[0];
    let beat = &track.measures[0].beats[0];
    assert_eq!(pitches(track, beat), vec![48, 52, 55, 60, 64]);
    let mut strings: Vec<u8> = beat.voices[0].notes.iter().map(|n| n.string).collect();
    strings.dedup();
    assert_eq!(strings.len(), 5);
}

#[test]
fn too_many_notes_are_dropped_not_panicking() {
    let mut t = TrackBuilder::default();
    for key in 60u8..72 {
        t.note(0, q(1), 0, key); // 12-note cluster on a 6-string guitar
    }
    let song = read(&smf(0, PPQ as u16, &[t.build()])).unwrap();
    assert_valid(&song);
    let n = song.tracks[0].measures[0].beats[0].voices[0].notes.len();
    assert!((1..=6).contains(&n));
}

#[test]
fn overlapping_same_pitch() {
    // on@0, on@1q (no off), off@2q, off@3q (unmatched)
    let mut t = TrackBuilder::default();
    t.on(0, 0, 60, 90).on(q(1), 0, 60, 90).off(q(2), 0, 60).off(q(3), 0, 60);
    let song = read(&smf(0, PPQ as u16, &[t.build()])).unwrap();
    assert_valid(&song);
    let m = &song.tracks[0].measures[0];
    assert_eq!(rests(m), vec![false, false, true]);
    assert_eq!(values(m), vec![4, 4, 2]);
    assert!(!m.beats[1].voices[0].notes[0].tied, "re-attack, not a tie");
}

#[test]
fn note_crossing_barline_is_tied() {
    let mut t = TrackBuilder::default();
    t.note(q(3), q(2), 0, 57);
    let song = read(&smf(0, PPQ as u16, &[t.build()])).unwrap();
    assert_valid(&song);
    let m = &song.tracks[0].measures;
    assert_eq!(rests(&m[0]), vec![true, false]);
    assert_eq!(values(&m[0]), vec![2, 4]);
    assert!(m[0].beats[0].voices[0].duration.dotted);
    let first = &m[0].beats[1].voices[0].notes[0];
    let cont = &m[1].beats[0].voices[0].notes[0];
    assert!(!first.tied);
    assert!(cont.tied);
    assert_eq!((first.string, first.fret), (cont.string, cont.fret));
    assert_eq!(values(&m[1]), vec![4, 2]);
    assert!(m[1].beats[1].voices[0].duration.dotted);
}

#[test]
fn drums_on_channel_10() {
    let mut drums = TrackBuilder::default();
    drums.raw(0, &[0xC9, 5]); // program change on drums is ignored
    for i in 0..4 {
        drums.note(q(i), 10, 9, 42); // closed hi-hat, very short notes
        if i % 2 == 0 {
            drums.note(q(i), 10, 9, 36);
        } else {
            drums.note(q(i), 10, 9, 38);
        }
    }
    let settings = ImportSettings { transpose: 5, ..Default::default() };
    let song = read_with(&smf(0, PPQ as u16, &[drums.build()]), &settings).unwrap();
    assert_valid(&song);
    assert!(song.track_is_percussion(0));
    assert_eq!(song.channels[0].bank, Channel::PERCUSSION_BANK);
    let m = &song.tracks[0].measures[0];
    assert_eq!(values(m), vec![4, 4, 4, 4], "short drum hits fill to the next onset");
    let b0: Vec<(u8, u8)> = m.beats[0].voices[0].notes.iter().map(|n| (n.string, n.fret)).collect();
    assert_eq!(b0, vec![(2, 42), (6, 36)], "keys untransposed on preferred strings");
    let b1: Vec<(u8, u8)> = m.beats[1].voices[0].notes.iter().map(|n| (n.string, n.fret)).collect();
    assert_eq!(b1, vec![(2, 42), (4, 38)]);
}

#[test]
fn running_status_and_velocity_zero() {
    // 0x90 once, then running-status data bytes; note-offs as velocity 0.
    let mut data = Vec::new();
    let ev = |d: &mut Vec<u8>, delta: u32, bytes: &[u8]| {
        vlq(delta, d);
        d.extend_from_slice(bytes);
    };
    ev(&mut data, 0, &[0x90, 60, 100]);
    ev(&mut data, PPQ, &[60, 0]);
    ev(&mut data, 0, &[62, 80]);
    ev(&mut data, PPQ, &[62, 0]);
    ev(&mut data, 0, &[0xFF, 0x2F, 0]);
    let mut chunk = b"MTrk".to_vec();
    chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
    chunk.extend_from_slice(&data);
    let song = read(&smf(0, PPQ as u16, &[chunk])).unwrap();
    assert_valid(&song);
    let track = &song.tracks[0];
    let m = &track.measures[0];
    assert_eq!(rests(m), vec![false, false, true]);
    assert_eq!(pitches(track, &m.beats[1]), vec![62]);
    assert_eq!(m.beats[1].voices[0].notes[0].velocity, 80);
}

#[test]
fn unmatched_note_on_closed_at_track_end() {
    let mut t = TrackBuilder::default();
    t.on(0, 0, 60, 100).meta(q(2), 0x01, b"end");
    let song = read(&smf(0, PPQ as u16, &[t.build()])).unwrap();
    assert_valid(&song);
    let m = &song.tracks[0].measures[0];
    assert_eq!(rests(m), vec![false, true]);
    assert_eq!(values(m), vec![2, 2]);
}

#[test]
fn format0_splits_channels_into_tracks() {
    let mut t = TrackBuilder::default();
    t.raw(0, &[0xC0, 0]).raw(0, &[0xC1, 33]).raw(0, &[0xB1, 7, 90]).raw(0, &[0xB1, 10, 20]);
    t.note(0, q(4), 0, 72).note(0, q(4), 1, 33).note(0, q(4), 9, 36);
    let song = read(&smf(0, PPQ as u16, &[t.build()])).unwrap();
    assert_valid(&song);
    assert_eq!(song.tracks.len(), 3);
    assert_eq!(song.channels.len(), 3);
    let bass = &song.tracks[1];
    let ch = song.channel(bass.channel_id).unwrap();
    assert_eq!((ch.program, ch.volume, ch.balance), (33, 90, 20));
    assert_eq!(bass.strings.len(), 4, "bass range gets a bass tuning");
    assert_eq!(bass.measures[0].clef, tg_model::Clef::Bass);
    assert!(song.track_is_percussion(2));
    assert!(!song.track_is_percussion(0));
}

#[test]
fn transpose_setting() {
    let t = TrackBuilder::default().note(0, q(4), 0, 60).build();
    let settings = ImportSettings { transpose: -12, ..Default::default() };
    let song = read_with(&smf(0, PPQ as u16, &[t]), &settings).unwrap();
    let track = &song.tracks[0];
    assert_eq!(pitches(track, &track.measures[0].beats[0]), vec![48]);
}

/// Port of TuxGuitar's `testQuantizationDuration`: slightly too short / too
/// long notes and notes starting slightly early / late snap to the grid.
#[test]
fn quantization_snaps_humanized_notes() {
    let e = 25; // ~1/20 of a quarter
    let mut t = TrackBuilder::default();
    // bar 1: quarter that is too short
    t.note(0, q(1) - 2 * e, 0, 60);
    // bar 2: too long quarter on beat 1, quarter on beat 3
    t.note(q(4), q(1) + e, 0, 60);
    t.note(q(6), q(1) + e, 0, 62);
    // bar 3: quarter on beat 2, starting too early
    t.note(q(9) - e, q(1), 0, 60);
    // bar 4: early on beat 1 (crosses back into bar 3!), late on beat 4
    t.note(q(12) - e, q(1), 0, 60);
    t.note(q(15) + e, q(1) - e, 0, 62);
    // bar 5/6: quarter split over the barline (beat 4.5 to 1.5)
    t.note(q(19) + PPQ / 2, q(1), 0, 64);
    let song = read(&smf(0, PPQ as u16, &[t.build()])).unwrap();
    assert_valid(&song);
    let m = &song.tracks[0].measures;
    let quarter_note_at = |mi: usize, beat: i64| {
        let start = song.headers[mi].start + beat * QUARTER;
        let b = m[mi].beats.iter().find(|b| b.start == start).expect("beat on grid");
        assert!(!b.is_rest_beat());
        assert_eq!(b.voices[0].duration, tg_model::Duration::new(NoteValue::Quarter), "measure {mi}");
    };
    quarter_note_at(0, 0);
    assert!(m[0].beats[1].is_rest_beat());
    quarter_note_at(1, 0);
    quarter_note_at(1, 2);
    quarter_note_at(2, 1);
    quarter_note_at(3, 0);
    quarter_note_at(3, 3);
    assert!(m[2].beats.last().unwrap().is_rest_beat(), "early note snapped into bar 4");
    // split quarter: eighth at 3.5 in bar 5, tied eighth at 0 in bar 6
    let last = m[4].beats.last().unwrap();
    assert_eq!(last.start, song.headers[4].start + 7 * QUARTER / 2);
    assert_eq!(last.voices[0].duration.value, NoteValue::Eighth);
    let cont = &m[5].beats[0];
    assert_eq!(cont.voices[0].duration.value, NoteValue::Eighth);
    assert!(cont.voices[0].notes[0].tied);
}

/// TuxGuitar test: "1/16 + 1/2 is more readable than 1/2 + 1/16".
#[test]
fn readable_alignment_of_split_durations() {
    let s = PPQ / 4; // sixteenth
    let mut t = TrackBuilder::default();
    t.note(0, 5 * s, 0, 60).note(5 * s, 2 * s, 0, 62).note(7 * s, 9 * s, 0, 64);
    let song = read(&smf(0, PPQ as u16, &[t.build()])).unwrap();
    assert_valid(&song);
    let m = &song.tracks[0].measures[0];
    assert_eq!(values(m), vec![4, 16, 8, 16, 2]);
    let tied: Vec<bool> = m.beats.iter().map(|b| b.voices[0].notes[0].tied).collect();
    assert_eq!(tied, vec![false, true, false, false, true]);
}

#[test]
fn triplets_are_detected() {
    let third = PPQ / 3; // triplet eighth
    let mut t = TrackBuilder::default();
    for i in 0..6 {
        t.note(i * third, third, 0, 60 + i as u8);
    }
    t.note(q(2), q(2), 0, 67);
    let song = read(&smf(0, PPQ as u16, &[t.build()])).unwrap();
    assert_valid(&song);
    let m = &song.tracks[0].measures[0];
    assert_eq!(m.beats.len(), 7);
    for b in &m.beats[..6] {
        assert_eq!(b.voices[0].duration.division, Division::TRIPLET);
        assert_eq!(b.voices[0].duration.value, NoteValue::Eighth);
        assert!(!b.is_rest_beat());
    }
    // Straight grid only: no triplets in the output.
    let settings = ImportSettings { triplets: false, ..Default::default() };
    let mut t = TrackBuilder::default();
    for i in 0..6 {
        t.note(i * third, third, 0, 60 + i as u8);
    }
    let song = read_with(&smf(0, PPQ as u16, &[t.build()]), &settings).unwrap();
    assert_valid(&song);
    assert!(song.tracks[0].measures[0].beats.iter().all(|b| b.voices[0].duration.division == Division::NORMAL));
}

#[test]
fn odd_meters_and_coarse_grid_fill_exactly() {
    let mut t = TrackBuilder::default();
    t.time_sig(0, 7, 5); // 7/32
    t.time_sig(q(7) / 8, 5, 3); // 5/8
    t.note(0, 77, 0, 60).note(100, 333, 0, 64).note(500, 900, 0, 67).note(1700, 31, 0, 71);
    for grid in [NoteValue::Half, NoteValue::Quarter, NoteValue::Eighth, NoteValue::ThirtySecond, NoteValue::SixtyFourth] {
        for triplets in [false, true] {
            let settings = ImportSettings { grid, triplets, ..Default::default() };
            let song = read_with(&smf(0, PPQ as u16, &[t.build_clone()]), &settings).unwrap();
            assert_valid(&song);
            assert_eq!(song.headers[0].time_signature.numerator, 7);
        }
    }
}

impl TrackBuilder {
    fn build_clone(&self) -> Vec<u8> {
        TrackBuilder { events: self.events.clone() }.build()
    }
}

#[test]
fn smpte_division_is_approximated() {
    // 25 fps * 40 subframes = 1000 ticks/s; at the fixed 120 BPM a quarter is 500 ticks.
    let t = TrackBuilder::default().note(500, 500, 0, 60).tempo(0, 60).build();
    let song = read(&smf(0, 0xE728, &[t])).unwrap();
    assert_valid(&song);
    let m = &song.tracks[0].measures[0];
    assert_eq!(rests(m), vec![true, false, true]);
    assert_eq!(m.beats[1].start, QUARTER);
    assert!((song.headers[0].tempo.quarter_bpm() - 120.0).abs() < 0.01);
}

#[test]
fn markers_keys_and_names() {
    let mut t = TrackBuilder::default();
    t.meta(0, 0x02, b"(c) Someone").meta(q(4), 0x06, b"Chorus").meta(q(4), 0x59, &[0xFE, 0]); // 2 flats
    t.note(0, q(8), 0, 60);
    let mut t2 = TrackBuilder::default();
    t2.name(0, "Keys").note(0, q(1), 2, 60).note(0, q(1), 3, 70);
    let song = read(&smf(1, PPQ as u16, &[t.build(), t2.build()])).unwrap();
    assert_valid(&song);
    assert_eq!(song.info.copyright, "(c) Someone");
    assert_eq!(song.headers[1].marker.as_ref().unwrap().title, "Chorus");
    assert_eq!(song.tracks[0].measures[0].key_signature, 0);
    assert_eq!(song.tracks[0].measures[1].key_signature, -2);
    assert_eq!(song.tracks.len(), 3);
    assert!(song.tracks[1].name.starts_with("Keys ("));
}

#[test]
fn huge_measures_are_capped() {
    let mut t = TrackBuilder::default();
    t.time_sig(0, 255, 0); // 255/1
    t.note(0, q(1), 0, 60).note(0x0FFF_FFFF, 10, 0, 60);
    let song = read(&smf(0, 1, &[t.build()])).unwrap();
    assert!(song.length() <= 4096 * tg_model::WHOLE + 255 * tg_model::WHOLE);
    assert_valid(&song);
}

#[test]
fn huge_deltas_are_capped() {
    let mut t = TrackBuilder::default();
    t.note(0, q(1), 0, 60);
    t.note(0x0FFF_FFFF, 10, 0, 60); // far away in the future
    let f = smf(0, 1, &[t.build()]); // 1 tick per quarter: ~2^28 quarters
    let song = read(&f).unwrap();
    assert!(song.headers.len() <= 8192);
    assert_valid(&song);
}

fn rich_file() -> Vec<u8> {
    let mut conductor = TrackBuilder::default();
    conductor.name(0, "Rich").tempo(0, 90).time_sig(0, 3, 2).time_sig(q(6), 4, 2).raw(q(1), &[0xF0, 2, 1, 0xF7]);
    let mut a = TrackBuilder::default();
    a.raw(0, &[0xC0, 25]).raw(0, &[0xB0, 7, 100]);
    for i in 0..12 {
        a.note(q(i), q(1) + 7, 0, 55 + (i % 7) as u8);
    }
    a.raw(q(2), &[0xE0, 0, 64]);
    let mut d = TrackBuilder::default();
    for i in 0..10 {
        d.note(q(i), 30, 9, 36 + (i % 3) as u8 * 2);
    }
    smf(1, PPQ as u16, &[conductor.build(), a.build(), d.build()])
}

#[test]
fn every_prefix_is_handled_without_panic() {
    let f = rich_file();
    let full = read(&f).unwrap();
    assert_valid(&full);
    for len in 0..f.len() {
        if let Ok(song) = read(&f[..len]) {
            assert_valid(&song);
        }
    }
}

#[test]
fn corrupted_bytes_never_panic() {
    let f = rich_file();
    let mut seed: u32 = 0x1234_5678;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..400 {
        let mut g = f.clone();
        for _ in 0..1 + rnd() % 8 {
            let i = 14 + (rnd() as usize % (g.len() - 14));
            g[i] = rnd() as u8;
        }
        if let Ok(song) = read(&g) {
            assert_valid(&song);
        }
    }
    // Pure garbage after a valid header.
    for n in [1usize, 7, 64, 500] {
        let mut g = smf(1, 96, &[]);
        g[11] = 3; // claim 3 tracks
        g.extend_from_slice(b"MTrk\xFF\xFF\xFF\xFF");
        for _ in 0..n {
            g.push(rnd() as u8);
        }
        let _ = read(&g);
    }
}

#[test]
fn song_starts_at_zero() {
    let t = TrackBuilder::default().note(0, q(1), 0, 60).build();
    let song = read(&smf(0, PPQ as u16, &[t])).unwrap();
    assert_eq!(song.headers[0].start, 0);
    assert_eq!(song.tracks[0].measures[0].beats[0].start, 0 as Tick);
}
