use crate::message::{MidiMessage, PITCH_BEND_CENTER};
use crate::{BuildOptions, METRONOME_TRACK, build};
use tg_model::*;

fn song_with(notes: &[(u8, u8)], dur: NoteValue) -> Song {
    let mut song = Song::new_default();
    let m = &mut song.tracks[0].measures[0];
    m.beats.clear();
    let mut pos = 0;
    for &(string, fret) in notes {
        let mut b = Beat::new(pos);
        b.voices[0] = Voice { duration: Duration::new(dur), notes: vec![Note::new(string, fret)], empty: false, ..Default::default() };
        m.beats.push(b);
        pos += Duration::new(dur).ticks();
    }
    song
}

fn note_ons(seq: &crate::Sequence) -> Vec<(Tick, u8)> {
    seq.events
        .iter()
        .filter(|e| e.track != METRONOME_TRACK)
        .filter_map(|e| match e.msg {
            MidiMessage::NoteOn { key, .. } => Some((e.tick, key)),
            _ => None,
        })
        .collect()
}

#[test]
fn plays_notes_with_correct_pitch_and_time() {
    let song = song_with(&[(6, 0), (1, 3), (2, 1), (3, 2)], NoteValue::Quarter);
    let seq = build(&song, &BuildOptions::default());
    assert_eq!(note_ons(&seq), vec![(0, 40), (QUARTER, 67), (2 * QUARTER, 60), (3 * QUARTER, 57)]);
    assert!((seq.length_seconds - 2.0).abs() < 1e-9);
}

#[test]
fn transpose_skips_drums_but_applies_to_grace() {
    let mut song = song_with(&[(1, 5)], NoteValue::Half);
    song.tracks[0].measures[0].beats[0].voices[0].notes[0].effect.grace = Some(Grace { fret: 3, ..Default::default() });
    // shift the main note so the grace can precede it
    song.tracks[0].measures[0].beats[0].start = QUARTER;
    let seq = build(&song, &BuildOptions { transpose: 2, ..Default::default() });
    let ons = note_ons(&seq);
    assert_eq!(ons[0].1, 64 + 3 + 2, "grace transposed");
    assert_eq!(ons[1].1, 64 + 5 + 2);

    let mut drums = song_with(&[(1, 38)], NoteValue::Quarter);
    drums.channels[0] = Channel::percussion(1);
    drums.tracks[0].strings = vec![GuitarString { value: 0 }; 6];
    let seq = build(&drums, &BuildOptions { transpose: 5, ..Default::default() });
    assert_eq!(note_ons(&seq)[0].1, 38);
}

#[test]
fn ties_extend_notes() {
    let mut song = song_with(&[(1, 0), (1, 0)], NoteValue::Half);
    song.tracks[0].measures[0].beats[1].voices[0].notes[0].tied = true;
    let seq = build(&song, &BuildOptions::default());
    let span = seq.notes.iter().find(|n| n.track == 0).unwrap();
    assert_eq!(span.end_tick - span.tick, WHOLE);
    assert_eq!(note_ons(&seq).len(), 1);
}

#[test]
fn bends_use_effect_channel_and_14bit_values() {
    let mut song = song_with(&[(1, 5), (2, 5)], NoteValue::Half);
    song.tracks[0].measures[0].beats[0].voices[0].notes[0].effect.bend = Some(Bend::full());
    let seq = build(&song, &BuildOptions::default());
    let route = seq.router.route(1);
    assert_ne!(route.main, route.effect);
    let max = seq
        .events
        .iter()
        .filter_map(|e| match e.msg {
            MidiMessage::PitchBend { channel, value } if channel == route.effect => Some(value),
            _ => None,
        })
        .max()
        .unwrap();
    // full bend = 2 semitones of a 12 semitone range
    assert_eq!(max, PITCH_BEND_CENTER + (8192.0 * 2.0 / 12.0f64).round() as u16);
    // second note stays on the main channel
    let second = seq.events.iter().find(|e| matches!(e.msg, MidiMessage::NoteOn { key: 64, .. })).unwrap();
    assert_eq!(second.msg.channel(), route.main);
}

#[test]
fn repeats_are_expanded() {
    let mut song = song_with(&[(1, 0)], NoteValue::Whole);
    song.headers[0].repeat_close = 1;
    let seq = build(&song, &BuildOptions::default());
    assert_eq!(note_ons(&seq), vec![(0, 64), (WHOLE, 64)]);
}

#[test]
fn swing_is_relative_to_measure() {
    let mut song = Song::new_default();
    song.headers[0].time_signature = TimeSignature::new(7, NoteValue::Eighth);
    song.insert_measure(1);
    song.headers[1].time_signature = TimeSignature::new(4, NoteValue::Quarter);
    song.headers[1].triplet_feel = TripletFeel::Eighth;
    song.update_starts();
    let start = song.headers[1].start;
    let m = &mut song.tracks[0].measures[1];
    m.beats.clear();
    for i in 0..2 {
        let mut b = Beat::new(start + i * QUARTER / 2);
        b.voices[0] =
            Voice { duration: Duration::new(NoteValue::Eighth), notes: vec![Note::new(1, i as u8)], empty: false, ..Default::default() };
        m.beats.push(b);
    }
    let seq = build(&song, &BuildOptions::default());
    let ons: Vec<_> = note_ons(&seq).into_iter().filter(|(t, _)| *t >= start).collect();
    // second eighth lands on the swung triplet position
    assert_eq!(ons[1].0 - start, QUARTER * 2 / 3);
}

#[test]
fn chase_restores_last_controller_values() {
    let mut song = song_with(&[(1, 0), (1, 0)], NoteValue::Half);
    song.tracks[0].measures[0].beats[0].voices[0].notes[0].effect.fade_in = true;
    let seq = build(&song, &BuildOptions::default());
    let state = seq.chase_state(0.5);
    assert!(state.iter().any(|m| matches!(m, MidiMessage::ControlChange { controller: 11, value, .. } if *value < 127)));
}

#[test]
fn sounding_notes_found_for_mid_note_start() {
    let song = song_with(&[(1, 0)], NoteValue::Whole);
    let seq = build(&song, &BuildOptions::default());
    assert_eq!(seq.notes_sounding_at(1.0).filter(|n| n.track == 0).count(), 1);
    assert_eq!(seq.notes_sounding_at(0.0).count(), 0);
}

#[test]
fn malformed_strings_do_not_panic() {
    let mut song = song_with(&[(1, 0)], NoteValue::Quarter);
    song.tracks[0].measures[0].beats[0].voices[0].notes[0].string = 40;
    song.tracks[0].measures[0].beats[0].voices[0].notes[0].fret = 200;
    let _ = build(&song, &BuildOptions::default());
    song.tracks[0].measures[0].beats[0].voices[0].notes[0].string = 0;
    song.tracks[0].measures[0].beats[0].stroke = Stroke { direction: StrokeDirection::Down, value: 16 };
    let _ = build(&song, &BuildOptions::default());
}

#[test]
fn overlapping_same_key_notes_never_stick() {
    let mut song = song_with(&[(1, 0), (1, 0)], NoteValue::Quarter);
    for b in &mut song.tracks[0].measures[0].beats {
        b.voices[0].notes[0].effect.let_ring = true;
    }
    // second track sharing the same sound plays the same pitch, overlapping
    song.tracks.push(song.tracks[0].clone());
    song.tracks[1].measures[0].beats[0].start = QUARTER / 2;
    let seq = build(&song, &BuildOptions::default());
    let mut active = std::collections::HashMap::new();
    for e in &seq.events {
        match e.msg {
            MidiMessage::NoteOn { channel, key, .. } => {
                let c = active.entry((channel, key)).or_insert(0);
                assert_eq!(*c, 0, "note-on while already sounding");
                *c += 1;
            }
            MidiMessage::NoteOff { channel, key } => *active.entry((channel, key)).or_insert(1) -= 1,
            _ => {}
        }
    }
    assert!(active.values().all(|&c| c == 0));
}
