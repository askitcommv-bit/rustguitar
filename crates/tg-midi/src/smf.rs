//! Standard MIDI file (format 1) export.

use crate::builder::{BuildOptions, build};
use crate::message::MidiMessage;
use crate::sequence::{GLOBAL_TRACK, METRONOME_TRACK, Sequence};
use tg_model::{MIDI_PPQ, Song, to_midi_ticks};

/// Render a song to a format-1 SMF at 960 PPQ. Repeats are expanded.
pub fn export(song: &Song, opts: &BuildOptions) -> Vec<u8> {
    let seq = build(song, opts);
    write_sequence(song, &seq)
}

pub fn write_sequence(song: &Song, seq: &Sequence) -> Vec<u8> {
    let mut tracks: Vec<Vec<u8>> = Vec::new();

    // Conductor track: tempo + time signatures + song name.
    let mut conductor: Vec<(i64, Vec<u8>)> = Vec::new();
    conductor.push((0, meta(0x03, song.info.name.as_bytes())));
    for (tick, usq) in seq.tempo_map.changes() {
        conductor.push((to_midi_ticks(tick), meta(0x51, &usq.to_be_bytes()[1..])));
    }
    let mut last_ts = None;
    for p in &seq.order {
        let ts = song.headers[p.index].time_signature;
        if last_ts != Some(ts) {
            let dd = (ts.denominator as u8).trailing_zeros() as u8;
            conductor.push((to_midi_ticks(p.start), meta(0x58, &[ts.numerator, dd, 24, 8])));
            last_ts = Some(ts);
        }
    }
    tracks.push(encode_track(conductor, to_midi_ticks(seq.length_ticks)));

    for (ti, track) in song.tracks.iter().enumerate() {
        let mut evs: Vec<(i64, Vec<u8>)> = vec![(0, meta(0x03, track.name.as_bytes()))];
        for e in &seq.events {
            if e.track == ti as u16 {
                evs.push((to_midi_ticks(e.tick), bytes(&e.msg)));
            }
        }
        tracks.push(encode_track(evs, to_midi_ticks(seq.length_ticks)));
    }
    // Events not owned by any track (but never the click track).
    let orphan: Vec<(i64, Vec<u8>)> = seq
        .events
        .iter()
        .filter(|e| e.track == GLOBAL_TRACK && e.track != METRONOME_TRACK)
        .map(|e| (to_midi_ticks(e.tick), bytes(&e.msg)))
        .collect();
    if !orphan.is_empty() {
        tracks.push(encode_track(orphan, to_midi_ticks(seq.length_ticks)));
    }

    let mut out = Vec::new();
    out.extend_from_slice(b"MThd");
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&(tracks.len() as u16).to_be_bytes());
    out.extend_from_slice(&(MIDI_PPQ as u16).to_be_bytes());
    for t in tracks {
        out.extend_from_slice(b"MTrk");
        out.extend_from_slice(&(t.len() as u32).to_be_bytes());
        out.extend_from_slice(&t);
    }
    out
}

fn bytes(m: &MidiMessage) -> Vec<u8> {
    let (b, n) = m.to_bytes();
    b[..n].to_vec()
}

fn meta(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut v = vec![0xFF, kind];
    write_vlq(&mut v, data.len() as u32);
    v.extend_from_slice(data);
    v
}

fn encode_track(mut evs: Vec<(i64, Vec<u8>)>, end: i64) -> Vec<u8> {
    evs.sort_by_key(|e| e.0); // stable: keeps release-before-attack order
    let mut out = Vec::new();
    let mut last = 0i64;
    for (t, data) in evs {
        let t = t.max(last);
        write_vlq(&mut out, (t - last) as u32);
        out.extend_from_slice(&data);
        last = t;
    }
    write_vlq(&mut out, (end.max(last) - last) as u32);
    out.extend_from_slice(&[0xFF, 0x2F, 0x00]);
    out
}

fn write_vlq(out: &mut Vec<u8>, mut v: u32) {
    let mut buf = [0u8; 5];
    let mut i = 4;
    buf[i] = (v & 0x7F) as u8;
    v >>= 7;
    while v > 0 {
        i -= 1;
        buf[i] = 0x80 | (v & 0x7F) as u8;
        v >>= 7;
    }
    out.extend_from_slice(&buf[i..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vlq() {
        let mut v = Vec::new();
        write_vlq(&mut v, 0x0FFFFFFF);
        assert_eq!(v, vec![0xFF, 0xFF, 0xFF, 0x7F]);
        v.clear();
        write_vlq(&mut v, 0x80);
        assert_eq!(v, vec![0x81, 0x00]);
    }

    #[test]
    fn export_has_header_and_tracks() {
        let song = Song::new_default();
        let data = export(&song, &BuildOptions::default());
        assert_eq!(&data[..4], b"MThd");
        assert_eq!(u16::from_be_bytes([data[10], data[11]]), 2);
    }
}
