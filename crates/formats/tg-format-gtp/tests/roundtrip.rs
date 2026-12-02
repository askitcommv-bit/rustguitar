//! GP5 write -> read round trip and robustness against malformed input.

use tg_format_gtp::{GtpError, GtpVersion, detect, read, write_gp5};
use tg_model::*;

fn dur(v: NoteValue) -> Duration {
    Duration::new(v)
}

fn n(string: u8, fret: u8) -> Note {
    Note::new(string, fret)
}

fn fx(string: u8, fret: u8, f: impl FnOnce(&mut Note)) -> Note {
    let mut note = n(string, fret);
    f(&mut note);
    note
}

fn play(d: Duration, notes: Vec<Note>) -> Voice {
    Voice { duration: d, notes, empty: false, direction: VoiceDirection::Auto }
}

fn rest(d: Duration) -> Voice {
    Voice::rest(d)
}

/// Lay out two voices end to end from `start` and merge them into beats.
fn beats(start: Tick, v0: Vec<Voice>, v1: Vec<Voice>) -> Vec<Beat> {
    let mut out: Vec<Beat> = Vec::new();
    for (vi, voices) in [v0, v1].into_iter().enumerate() {
        let mut pos = start;
        for v in voices {
            let len = v.duration.ticks();
            let i = match out.iter().position(|b| b.start == pos) {
                Some(i) => i,
                None => {
                    out.push(Beat::new(pos));
                    out.len() - 1
                }
            };
            out[i].voices[vi] = v;
            pos += len;
        }
    }
    out.sort_by_key(|b| b.start);
    out
}

fn measure(key: i8, clef: Clef, beats: Vec<Beat>) -> Measure {
    Measure { clef, key_signature: key, beats }
}

/// A song exercising everything the GP5 writer can store.
fn rich_song() -> Song {
    let mut song = Song::empty();
    song.info = SongInfo {
        name: "Caf\u{e9} \u{2013} Song".into(),
        artist: "Artist".into(),
        album: "Album".into(),
        author: "Words".into(),
        date: String::new(),
        copyright: "(c) 2026".into(),
        writer: "Music".into(),
        transcriber: "Tabber".into(),
        comments: "line one\nline two".into(),
    };
    let mut lead = Channel::new(1, 29);
    lead.chorus = 32;
    lead.reverb = 16;
    let bass = Channel { volume: 96, balance: 40, ..Channel::new(2, 33) };
    let drums = Channel { volume: 120, ..Channel::percussion(3) };
    song.channels = vec![lead, bass, drums];

    let header = |ts: (u8, NoteValue), bpm: f32| MeasureHeader {
        time_signature: TimeSignature::new(ts.0, ts.1),
        tempo: Tempo::quarter(bpm),
        ..MeasureHeader::default()
    };
    let q = NoteValue::Quarter;
    let mut h0 = header((4, q), 120.0);
    h0.repeat_open = true;
    h0.marker = Some(Marker { title: "Intro".into(), color: Color::rgb(1, 2, 3) });
    let mut h1 = header((4, q), 120.0);
    h1.repeat_alternative = 0b1;
    h1.repeat_close = 1;
    let mut h2 = header((4, q), 140.0);
    h2.repeat_alternative = 0b10;
    h2.triplet_feel = TripletFeel::Eighth;
    h2.marker = Some(Marker { title: "Verse".into(), color: Color::rgb(0, 128, 255) });
    let mut h3 = header((3, q), 90.0);
    h3.repeat_open = true;
    h3.repeat_close = 2;
    h3.line_break = true;
    let mut h4 = header((6, NoteValue::Eighth), 90.0);
    h4.triplet_feel = TripletFeel::Sixteenth;
    song.headers = vec![h0, h1, h2, h3, h4];
    song.update_starts();
    let s: Vec<Tick> = song.headers.iter().map(|h| h.start).collect();
    let keys = [-2i8, -2, -2, 3, 3];

    use NoteValue::*;
    let triplet = |v| dur(v).with_division(Division::TRIPLET);

    // ---- Lead guitar --------------------------------------------------
    let mut lead = Track::new("Lead", 1, &tuning::GUITAR_STANDARD);
    lead.color = Color::rgb(10, 20, 30);
    lead.offset = 2;
    lead.max_fret = 24;
    lead.solo = true;
    lead.lyrics = Lyrics { from: 1, text: "la la la".into() };

    let mut m0 = beats(
        s[0],
        vec![
            play(
                dur(Quarter).with_dots(true, false),
                vec![fx(1, 5, |n| {
                    n.effect.bend = Some(Bend::full());
                    n.effect.vibrato = true;
                })],
            ),
            play(dur(Eighth), vec![fx(2, 7, |n| n.effect.slide = Some(Slide::Shift))]),
            play(triplet(Eighth), vec![fx(3, 7, |n| n.effect.harmonic = Some(Harmonic { kind: HarmonicKind::Natural, data: 0 }))]),
            play(triplet(Eighth), vec![fx(3, 9, |n| n.effect.harmonic = Some(Harmonic { kind: HarmonicKind::Tapped, data: 2 }))]),
            play(
                triplet(Eighth),
                vec![fx(4, 7, |n| {
                    n.effect.heavy_accentuated = true;
                    n.effect.grace = Some(Grace {
                        fret: 5,
                        duration: 2,
                        velocity: velocity::MF,
                        transition: GraceTransition::Hammer,
                        on_beat: true,
                        dead: false,
                    });
                })],
            ),
            rest(dur(Quarter)),
        ],
        vec![
            play(
                dur(Half),
                vec![fx(6, 3, |n| {
                    n.effect.palm_mute = true;
                    n.effect.staccato = true;
                })],
            ),
            rest(dur(Half)),
        ],
    );
    m0[0].chord = Some(Chord { name: "Am".into(), first_fret: 1, strings: vec![Some(0), Some(1), Some(2), Some(2), Some(0), None] });
    m0[0].text = Some("intro \u{e9}".into());
    m0[0].stroke = Stroke { direction: StrokeDirection::Down, value: 16 };

    let m1 = beats(
        s[1],
        vec![play(
            dur(Whole),
            vec![fx(3, 9, |n| {
                n.tied = true;
                n.effect.let_ring = true;
            })],
        )],
        vec![
            play(dur(Quarter), vec![fx(5, 2, |n| n.effect.hammer = true)]),
            play(dur(Quarter), vec![fx(5, 4, |n| n.effect.slide = Some(Slide::Legato))]),
            play(dur(Quarter), vec![fx(5, 5, |n| n.effect.slide = Some(Slide::OutDownward))]),
            play(dur(Quarter), vec![fx(5, 5, |n| n.effect.dead_note = true)]),
        ],
    );

    let mut m2 = beats(
        s[2],
        vec![
            play(
                dur(Eighth),
                vec![fx(1, 12, |n| {
                    n.effect.harmonic = Some(Harmonic { kind: HarmonicKind::Pinch, data: 0 });
                    n.effect.fade_in = true;
                })],
            ),
            play(
                dur(Eighth),
                vec![fx(1, 12, |n| {
                    n.effect.harmonic = Some(Harmonic { kind: HarmonicKind::Semi, data: 0 });
                    n.effect.tapping = true;
                })],
            ),
            play(dur(Eighth), vec![fx(2, 5, |n| n.effect.tremolo_bar = Some(TremoloBar::dip()))]),
            play(dur(Eighth), vec![fx(2, 5, |n| n.effect.trill = Some(Trill { fret: 7, duration: dur(Sixteenth) }))]),
            play(dur(Eighth), vec![fx(2, 5, |n| n.effect.tremolo_picking = Some(TremoloPicking { duration: dur(ThirtySecond) }))]),
            play(
                dur(Eighth),
                vec![fx(3, 4, |n| {
                    n.effect.harmonic = Some(Harmonic { kind: HarmonicKind::Artificial, data: 0 });
                    n.effect.slide = Some(Slide::InFromBelow);
                })],
            ),
            play(
                dur(Eighth),
                vec![fx(3, 6, |n| {
                    n.effect.slide = Some(Slide::InFromAbove);
                    n.effect.ghost_note = true;
                    n.effect.accentuated = true;
                    n.effect.slapping = true;
                })],
            ),
            play(
                dur(Eighth),
                vec![
                    fx(1, 0, |n| n.velocity = velocity::PP),
                    fx(2, 1, |n| {
                        n.velocity = velocity::PP;
                        n.effect.slide = Some(Slide::OutUpward);
                    }),
                ],
            ),
        ],
        vec![],
    );
    m2[7].pick_stroke = PickStroke::Up;

    let mut m3 = beats(
        s[3],
        vec![play(dur(Half).with_dots(true, false), vec![n(4, 2), n(5, 2), fx(6, 0, |n| n.velocity = velocity::FFF)])],
        vec![rest(dur(Quarter)), play(dur(Half), vec![fx(6, 3, |n| n.effect.popping = true)])],
    );
    m3[0].stroke = Stroke { direction: StrokeDirection::Up, value: 32 };
    // Beat-level text on a beat where only voice 1 plays.
    m3[1].text = Some("v2 text".into());

    let quintuplet = dur(Sixteenth).with_division(Division { enters: 5, times: 4 });
    let m4 = beats(
        s[4],
        vec![
            play(quintuplet, vec![n(1, 1)]),
            play(quintuplet, vec![n(1, 2)]),
            play(quintuplet, vec![n(1, 3)]),
            play(quintuplet, vec![n(1, 4)]),
            play(quintuplet, vec![n(1, 5)]),
            rest(dur(Quarter).with_dots(true, false)),
            play(dur(Eighth), vec![n(1, 1)]),
        ],
        vec![],
    );
    lead.measures = vec![m0, m1, m2, m3, m4].into_iter().enumerate().map(|(i, b)| measure(keys[i], Clef::Treble, b)).collect();

    // ---- Bass ---------------------------------------------------------
    let mut bass = Track::new("Bass", 2, &tuning::BASS_4_STANDARD);
    bass.mute = true;
    let septuplet = dur(Sixteenth).with_division(Division { enters: 7, times: 4 });
    let bass_measures = vec![
        beats(s[0], vec![play(dur(Half), vec![n(4, 3)]), play(dur(Half), vec![n(4, 5)])], vec![]),
        beats(s[1], vec![play(dur(Whole), vec![n(3, 2)])], vec![]),
        beats(
            s[2],
            (0..7).map(|i| play(septuplet, vec![n(2, i)])).chain([play(dur(Quarter), vec![n(1, 0)]), rest(dur(Half))]).collect(),
            vec![],
        ),
        beats(s[3], vec![rest(dur(Half).with_dots(true, false))], vec![]),
        beats(
            s[4],
            vec![play(dur(Quarter).with_dots(true, false), vec![n(2, 5)]), play(dur(Quarter).with_dots(true, false), vec![n(2, 7)])],
            vec![],
        ),
    ];
    bass.measures = bass_measures.into_iter().enumerate().map(|(i, b)| measure(keys[i], Clef::Bass, b)).collect();

    // ---- Drums --------------------------------------------------------
    let mut drums = Track::new("Drums", 3, &tuning::DRUMS);
    drums.color = Color::rgb(200, 200, 0);
    let drum_measures = vec![
        beats(s[0], (0..4).map(|_| play(dur(Quarter), vec![n(1, 42), n(5, 36)])).collect(), vec![]),
        beats(s[1], vec![rest(dur(Whole))], vec![]),
        beats(s[2], (0..8).map(|_| play(dur(Eighth), vec![n(1, 42)])).collect(), vec![]),
        beats(s[3], (0..3).map(|_| play(dur(Quarter), vec![n(5, 36)])).collect(), vec![]),
        beats(s[4], (0..6).map(|_| play(dur(Eighth), vec![n(2, 38)])).collect(), vec![]),
    ];
    drums.measures = drum_measures.into_iter().enumerate().map(|(i, b)| measure(keys[i], Clef::Treble, b)).collect();

    song.tracks = vec![lead, bass, drums];
    song
}

/// Structural comparison with readable failure messages.
fn assert_song_eq(actual: &Song, expected: &Song) {
    assert_eq!(actual.info, expected.info, "song info");
    assert_eq!(actual.channels, expected.channels, "channels");
    assert_eq!(actual.headers.len(), expected.headers.len(), "measure count");
    for (i, (a, e)) in actual.headers.iter().zip(&expected.headers).enumerate() {
        assert_eq!(a, e, "header {i}");
    }
    assert_eq!(actual.tracks.len(), expected.tracks.len(), "track count");
    for (ti, (a, e)) in actual.tracks.iter().zip(&expected.tracks).enumerate() {
        let strip = |t: &Track| Track { measures: Vec::new(), ..t.clone() };
        assert_eq!(strip(a), strip(e), "track {ti} properties");
        assert_eq!(a.measures.len(), e.measures.len(), "track {ti} measure count");
        for (mi, (am, em)) in a.measures.iter().zip(&e.measures).enumerate() {
            assert_eq!((am.clef, am.key_signature), (em.clef, em.key_signature), "track {ti} measure {mi}");
            assert_eq!(am.beats.len(), em.beats.len(), "track {ti} measure {mi} beat count");
            for (bi, (ab, eb)) in am.beats.iter().zip(&em.beats).enumerate() {
                assert_eq!(ab, eb, "track {ti} measure {mi} beat {bi}");
            }
        }
    }
    assert_eq!(actual, expected);
}

#[test]
fn rich_song_is_valid_model() {
    let mut song = rich_song();
    let before = song.clone();
    assert_eq!(song.normalize(), 0, "test song must already be normalised");
    assert_eq!(song, before);
}

#[test]
fn gp5_round_trip() {
    let song = rich_song();
    let bytes = write_gp5(&song).expect("write");
    assert_eq!(detect(&bytes), Some(GtpVersion::Gp500));
    let back = read(&bytes).expect("read");
    assert_song_eq(&back, &song);
    // Writing again is byte-identical.
    assert_eq!(write_gp5(&back).unwrap(), bytes);
}

#[test]
fn default_song_round_trips() {
    let mut song = Song::new_default();
    song.channels[0] = Channel::new(1, 25);
    let back = read(&write_gp5(&song).unwrap()).unwrap();
    assert_song_eq(&back, &song);
}

#[test]
fn every_truncation_is_an_error() {
    // The writer ends with the line-break byte of the last measure, which
    // Guitar Pro itself omits (see `guitar_pro_layout_without_final_line_break`),
    // so the prefix one byte short is a valid file; every shorter one is not.
    let bytes = write_gp5(&rich_song()).unwrap();
    for len in 0..bytes.len() - 1 {
        assert!(read(&bytes[..len]).is_err(), "prefix of {len} bytes parsed");
    }
}

#[test]
fn guitar_pro_layout_without_final_line_break() {
    let mut song = rich_song();
    song.headers[0].line_break = true;
    let bytes = write_gp5(&song).unwrap();
    let without = read(&bytes[..bytes.len() - 1]).expect("file without the final line-break byte");
    assert_song_eq(&without, &read(&bytes).unwrap());
    assert!(without.headers[0].line_break);
}

#[test]
fn corrupted_files_never_panic() {
    let bytes = write_gp5(&rich_song()).unwrap();
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut ok = 0;
    for _ in 0..3_000 {
        let mut data = bytes.clone();
        for _ in 0..(1 + next() % 4) {
            let i = 31 + (next() as usize) % (data.len() - 31);
            data[i] = next() as u8;
        }
        if read(&data).is_ok() {
            ok += 1;
        }
    }
    // Most single-byte corruptions land in note data and still parse.
    assert!(ok > 0);
}

#[test]
fn absurd_lengths_are_rejected_without_allocating() {
    let mut data = Vec::new();
    data.push(24);
    data.extend_from_slice(b"FICHIER GUITAR PRO v5.00");
    data.extend_from_slice(&[0; 6]);
    data.extend_from_slice(&i32::MAX.to_le_bytes()); // title field size
    data.push(5); // title length byte
    assert!(matches!(read(&data), Err(GtpError::Invalid { .. })));
}

#[test]
fn unsupported_versions() {
    let mut data = vec![22];
    data.extend_from_slice(b"FICHIER GUITARE PRO v1");
    data.resize(31 + 100, 0);
    assert!(matches!(read(&data), Err(GtpError::UnsupportedVersion(v)) if v == "FICHIER GUITARE PRO v1"));
    assert_eq!(detect(&data), None);
    assert_eq!(detect(b"PK\x03\x04"), None);
    assert!(matches!(read(b""), Err(GtpError::UnexpectedEof { .. })));
}

#[test]
fn notes_outside_gp_limits_are_dropped_not_misplaced() {
    let mut song = Song::new_default();
    // An 8-string track: GP holds 7 strings; the 8th string's note is
    // dropped and the rest of the file stays readable.
    song.tracks[0].strings = [64u8, 59, 55, 50, 45, 40, 35, 30].iter().map(|&value| GuitarString { value }).collect();
    let start = song.headers[0].start;
    let mut beat = Beat::new(start);
    beat.voices[0] = play(dur(NoteValue::Whole), vec![n(1, 3), n(8, 3)]);
    song.tracks[0].measures[0].beats = vec![beat];
    let back = read(&write_gp5(&song).unwrap()).unwrap();
    assert_eq!(back.tracks[0].strings.len(), 7);
    let notes: Vec<_> = back.tracks[0].measures[0].beats[0].notes().map(|n| n.string).collect();
    assert_eq!(notes, vec![1]);
}
