//! Writes demo songs used for manual testing and benchmarks:
//!   cargo run -p tg-io --example make_demo -- <out_dir> [measures]
//! Produces demo.tg, demo.gp5 and demo.mid (a guitar/bass/drums riff with
//! effects, repeats and endings). With a large measure count it doubles as
//! a stress test for layout and sequence building.

use tg_model::*;

fn beat(start: Tick, value: NoteValue, notes: &[(u8, u8)]) -> Beat {
    let mut b = Beat::new(start);
    b.voices[0] = Voice {
        duration: Duration::new(value),
        notes: notes.iter().map(|&(s, f)| Note::new(s, f)).collect(),
        empty: false,
        ..Default::default()
    };
    b
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = std::path::PathBuf::from(args.get(1).cloned().unwrap_or_else(|| ".".into()));
    let measures: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(16);

    let mut song = Song::empty();
    song.info.name = "RustGuitar Demo".into();
    song.info.artist = "RustGuitar".into();
    song.channels.push(Channel::new(1, 29)); // overdriven guitar
    song.channels.push(Channel::new(2, 33)); // finger bass
    song.channels.push(Channel::percussion(3));
    song.channels.push(Channel::new(4, 0)); // acoustic grand piano
    let mut gtr = Track::new("Lead Guitar", 1, &tuning::GUITAR_STANDARD);
    gtr.color = Color::rgb(220, 50, 50);
    let mut bass = Track::new("Bass", 2, &tuning::BASS_4_STANDARD);
    bass.color = Color::rgb(50, 120, 220);
    let mut drums = Track::new("Drums", 3, &tuning::DRUMS);
    drums.color = Color::rgb(40, 160, 80);
    // keyboard parts are stored on "strings" too; a wide tuning covers the hands
    let mut keys = Track::new("Piano", 4, &[76, 69, 62, 55, 48, 41, 34]);
    keys.color = Color::rgb(150, 60, 190);
    keys.max_fret = 24;
    song.tracks = vec![gtr, bass, drums, keys];
    for _ in 0..measures {
        song.headers.push(MeasureHeader::default());
        for t in &mut song.tracks {
            t.measures.push(Measure::default());
        }
    }
    for h in &mut song.headers {
        h.tempo = Tempo::quarter(112.0);
    }
    song.headers[0].marker = Some(Marker { title: "Intro".into(), color: Color::RED });
    if measures >= 8 {
        song.headers[0].repeat_open = true;
        song.headers[3].repeat_alternative = 1;
        song.headers[3].repeat_close = 1;
        song.headers[4].repeat_alternative = 2;
        song.headers[5].marker = Some(Marker { title: "Verse".into(), color: Color::rgb(30, 120, 200) });
    }
    song.update_starts();

    let e8 = NoteValue::Eighth.ticks();
    for mi in 0..measures {
        let s = song.headers[mi].start;
        let roots = [0u8, 0, 3, 5, 0, 7, 5, 3];
        let r = roots[mi % roots.len()];
        // guitar: eighth-note riff with effects
        let g = &mut song.tracks[0].measures[mi];
        let riff = [(6, r), (6, r), (4, r + 2), (6, r), (3, r + 2), (6, r), (4, r + 2), (3, r + 4)];
        for (i, &(st, f)) in riff.iter().enumerate() {
            let mut b = beat(s + i as Tick * e8, NoteValue::Eighth, &[(st, f)]);
            let n = &mut b.voices[0].notes[0];
            match (mi % 4, i) {
                (_, 0) => {
                    // power chord on the downbeat
                    b.voices[0].notes.push(Note::new(5, r + 2));
                    b.voices[0].notes.iter_mut().for_each(|n| n.effect.palm_mute = true);
                }
                (1, 7) => n.effect.bend = Some(Bend::full()),
                (2, 4) => n.effect.hammer = true,
                (2, 5) => n.fret = r + 4,
                (3, 6) => n.effect.slide = Some(Slide::Shift),
                (3, 7) => n.effect.vibrato = true,
                (_, 1) | (_, 5) => n.effect.palm_mute = true,
                _ => {}
            }
            // bars 9-10: let ring over every note (a run across the barline)
            if (8..10).contains(&mi) {
                b.voices[0].notes.iter_mut().for_each(|n| {
                    n.effect.palm_mute = false;
                    n.effect.let_ring = true;
                });
            }
            g.beats.push(b);
        }
        // bass: quarter notes
        let bm = &mut song.tracks[1].measures[mi];
        for i in 0..4 {
            bm.beats.push(beat(s + i as Tick * QUARTER, NoteValue::Quarter, &[(4, r + if i == 3 { 2 } else { 0 })]));
        }
        // piano: a half-note triad in the right hand, the root an octave below;
        // each pitch goes on the string the editor would pick for it
        let roots_pitch = [52, 52, 55, 57, 52, 59, 57, 55];
        let root = roots_pitch[mi % roots_pitch.len()];
        let keys = song.tracks[3].clone();
        let pm = &mut song.tracks[3].measures[mi];
        for h in 0..2 {
            let mut b = Beat::new(s + h as Tick * 2 * QUARTER);
            let mut notes: Vec<Note> = Vec::new();
            for p in [root - 12, root, root + 4, root + 7] {
                let used: Vec<u8> = notes.iter().map(|n| n.string).collect();
                if let Some((string, fret)) = keys.position_for_pitch(p, 1, &used) {
                    notes.push(Note::new(string, fret));
                }
            }
            b.voices[0] = Voice { duration: Duration::new(NoteValue::Half), notes, empty: false, ..Default::default() };
            pm.beats.push(b);
        }
        // drums: kick/snare/hats
        let d = &mut song.tracks[2].measures[mi];
        for i in 0..8 {
            let mut notes = vec![(1, 42)];
            if i % 4 == 0 {
                notes.push((5, 36));
            }
            if i % 4 == 2 {
                notes.push((3, 38));
            }
            if i == 0 && mi % 4 == 0 {
                notes[0] = (1, 49);
            }
            d.beats.push(beat(s + i as Tick * e8, NoteValue::Eighth, &notes));
        }
    }
    // chord symbols on the guitar's downbeats (E5/G5/A5/B5 riffs under Em, G, A, Bm shapes)
    for mi in 0..measures {
        let shape = match [0u8, 0, 3, 5, 0, 7, 5, 3][mi % 8] {
            0 => ("Em", 1, [Some(0), Some(0), Some(0), Some(2), Some(2), Some(0)]),
            3 => ("G", 1, [Some(3), Some(0), Some(0), Some(0), Some(2), Some(3)]),
            5 => ("A", 1, [Some(0), Some(2), Some(2), Some(2), Some(0), None]),
            _ => ("Bm", 2, [Some(2), Some(3), Some(4), Some(4), Some(2), None]),
        };
        if mi > 0 && [0u8, 0, 3, 5, 0, 7, 5, 3][mi % 8] == [0u8, 0, 3, 5, 0, 7, 5, 3][(mi - 1) % 8] {
            continue;
        }
        if let Some(b) = song.tracks[0].measures[mi].beats.first_mut() {
            b.chord = Some(Chord { name: shape.0.into(), first_fret: shape.1, strings: shape.2.to_vec() });
        }
    }
    // lyrics on the piano, from the verse
    song.tracks[3].lyrics = Lyrics {
        from: 6,
        text: "Hold the line and let it ring,
ev-ery string a sto-ry told,
we keep play-ing through the night,
yeah!"
            .into(),
    };
    song.normalize();

    std::fs::create_dir_all(&out).expect("create out dir");
    for (name, fmt) in
        [("demo.tg", tg_io::SaveFormat::TuxGuitar), ("demo.gp5", tg_io::SaveFormat::Gp5), ("demo.mid", tg_io::SaveFormat::Midi)]
    {
        let bytes = tg_io::write_bytes(&song, fmt).expect("write");
        std::fs::write(out.join(name), bytes).expect("save");
        println!("wrote {}", out.join(name).display());
    }
}
