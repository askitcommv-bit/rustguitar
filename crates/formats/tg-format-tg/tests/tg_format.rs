//! Tests for the TuxGuitar 2.0 reader/writer, including assertions ported
//! from TuxGuitar's `TestFileFormat20.java` and `TestTrack.java`.

use std::io::{Cursor, Write};

use tg_format_tg::{TgError, file_version, is_tg, read, read_xml, write, write_xml};
use tg_model::*;

fn data(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn load(name: &str) -> Song {
    read(&data(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, content) in entries {
        zip.start_file(*name, opts).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn tg_with_content(xml: &[u8]) -> Vec<u8> {
    make_zip(&[("version.txt", b"TuxGuitar_file_format 2.0"), ("content.xml", xml)])
}

fn round_trip(song: &Song) -> Song {
    let bytes = write(song).expect("write");
    assert!(is_tg(&bytes));
    read(&bytes).expect("re-read")
}

const VALID: &[&str] = &[
    "altRepeatLoop_20.tg",
    "letRing_20.tg",
    "getNextTied_20.tg",
    "fix_20.tg",
    "freeEditionMode_20.tg",
    "tiedNotes_20.tg",
    "tuxguitar_demo.tg",
    "reference_20.tg",
    "Untitled_20.tg",
    "Untitled_extended_21.tg",
    "tempo_20.tg",
    "track_pitch_20.tg",
    "template-1.tg",
    "template-2.tg",
    "template-default.tg",
    "template-default_ru.tg",
];

#[test]
fn valid_fixtures_read_and_round_trip() {
    for name in VALID {
        let song = load(name);
        assert!(!song.headers.is_empty(), "{name}");
        assert!(!song.tracks.is_empty(), "{name}");
        assert_eq!(round_trip(&song), song, "{name}: read(write(song)) != song");
        // Writing is deterministic and idempotent.
        let once = write(&song).unwrap();
        assert_eq!(write(&read(&once).unwrap()).unwrap(), once, "{name}");
    }
}

#[test]
fn invalid_fixtures_are_rejected() {
    for name in
        ["invalidContent.tg", "invalidContent2.tg", "invalidVersion.tg", "notTuxGuitar.tg", "noVersion.tg", "Untitled_extended_30.tg"]
    {
        assert!(read(&data(name)).is_err(), "{name} must be rejected");
    }
    assert!(matches!(read(&data("invalidContent.tg")), Err(TgError::ArchiveContent(_))));
    assert!(matches!(read(&data("invalidVersion.tg")), Err(TgError::InvalidVersion)));
    assert!(matches!(read(&data("noVersion.tg")), Err(TgError::ArchiveContent(_))));
    assert!(matches!(read(&data("notTuxGuitar.tg")), Err(TgError::Content(_))));
    // testNewMajorVersionIsDetected
    assert!(matches!(read(&data("Untitled_extended_30.tg")), Err(TgError::NewerMajorVersion { major: 3, minor: 0 })));
    assert!(!matches!(read(&data("notTuxGuitar.tg")), Err(TgError::NewerMajorVersion { .. })));
    assert!(read(b"").is_err());
    assert!(read(b"PK\x03\x04garbage").is_err());
    assert!(read(test_20_xml().as_bytes()).is_err());
}

#[test]
fn format_detection() {
    // testRecognizeValidFile / testInvalidFile / testXmlCanBeExtended
    assert!(is_tg(&data("Untitled_20.tg")));
    assert!(is_tg(&data("Untitled_extended_21.tg")));
    assert!(!is_tg(&data("noVersion.tg")));
    assert!(!is_tg(&data("invalidVersion.tg")));
    assert!(!is_tg(&data("Untitled_extended_30.tg")));
    assert!(!is_tg(b"random bytes"));
    assert!(!is_tg(test_20_xml().as_bytes()));
}

#[test]
fn newer_minor_version_is_accepted_and_reported() {
    // testCanOpenCompatibleExtendedFormat / testCanOpenValidFile
    let v = file_version(&data("Untitled_extended_21.tg")).unwrap();
    assert_eq!((v.major, v.minor), (2, 1));
    let song = load("Untitled_extended_21.tg");
    assert_eq!(song.tracks.len(), 1);
    let v = file_version(&data("Untitled_20.tg")).unwrap();
    assert_eq!((v.major, v.minor), (2, 0));
}

#[test]
fn legacy_binary_format_is_reported() {
    let mut bytes = vec![27u8];
    bytes.extend_from_slice(b"TuxGuitar File Format - 1.2");
    bytes.extend_from_slice(&[0; 32]);
    assert!(matches!(read(&bytes), Err(TgError::LegacyFormat(_))));
    assert!(!is_tg(&bytes));
}

/// The fixture has CRLF line ends; patches below assume LF.
fn test_20_xml() -> String {
    String::from_utf8(data("test_20.xml")).unwrap().replace(['\r'], "")
}

/// testOpenValidXMLFile. The file is deliberately inconsistent; after
/// `normalize()` notes on undefined strings and beats outside their
/// measure are gone, so string counts are patched to keep every note.
#[test]
fn hand_written_xml() {
    // CRLF in text content is normalised to LF like any XML parser does.
    let raw = read_xml(&String::from_utf8(data("test_20.xml")).unwrap()).unwrap();
    assert_eq!(raw.info.comments, "TGSong.comments\n2nd line");
    let original = read_xml(&test_20_xml()).unwrap();
    // Track 1 has 3 strings: notes on strings 4..6 are dropped.
    assert_eq!(original.tracks[0].measures[0].beats[0].voices[0].notes.len(), 3);

    let xml = test_20_xml()
        .replacen(
            "<TGString>50</TGString>",
            "<TGString>50</TGString><TGString>40</TGString><TGString>30</TGString><TGString>20</TGString>",
            1,
        )
        .replacen(
            "<TGString>100</TGString>\n            <TGMeasure>\n                <clef>bass</clef>",
            "<TGString>100</TGString><TGString>90</TGString>\n            <TGMeasure>\n                <clef>bass</clef>",
            1,
        );
    let song = read_xml(&xml).unwrap();
    let i = &song.info;
    assert_eq!(i.name, "TGSong.name");
    assert_eq!(i.artist, "TGSong.artist");
    assert_eq!(i.album, "TGSong.album");
    assert_eq!(i.author, "TGSong.author");
    assert_eq!(i.date, "TGSong.date");
    assert_eq!(i.copyright, "TGSong.copyright");
    assert_eq!(i.writer, "TGSong.writer");
    assert_eq!(i.transcriber, "TGSong.transcriber");
    assert_eq!(i.comments, "TGSong.comments\n2nd line");

    assert_eq!(song.channels.len(), 2);
    let c = &song.channels[0];
    assert_eq!((c.id, c.bank, c.program, c.volume, c.balance), (1, 0, 25, 127, 64));
    assert_eq!((c.chorus, c.reverb, c.phaser, c.tremolo), (10, 20, 30, 40));
    assert_eq!(c.name, "ChannelName");
    assert_eq!(song.channels[1].name, "ChannelName2");

    assert_eq!(song.headers.len(), 4);
    let h = &song.headers[0];
    assert_eq!(h.tempo.quarter_bpm(), 110.0);
    assert_eq!(h.time_signature, TimeSignature::new(3, NoteValue::Eighth));
    assert!(h.repeat_open);
    assert_eq!((h.repeat_close, h.repeat_alternative), (0, 0));
    assert!(h.marker.is_none());
    assert_eq!(h.triplet_feel, TripletFeel::None);
    let h = &song.headers[1];
    assert_eq!(h.tempo.quarter_bpm(), 110.0);
    assert_eq!(h.time_signature, TimeSignature::new(3, NoteValue::Eighth));
    assert!(!h.repeat_open);
    assert_eq!((h.repeat_close, h.repeat_alternative), (0, 5));
    let m = h.marker.as_ref().unwrap();
    assert_eq!(m.title, "header2.marker");
    assert_eq!(m.color, Color::rgb(255, 1, 2));
    let h = &song.headers[2];
    assert_eq!(h.tempo.quarter_bpm(), 40.0);
    assert_eq!(h.repeat_close, 1);
    assert_eq!(h.triplet_feel, TripletFeel::Eighth);
    assert_eq!(song.headers[1].start, song.headers[0].length());

    let t = &song.tracks[0];
    assert_eq!(t.name, "Track1.name");
    assert!(t.solo && !t.mute);
    assert_eq!((t.channel_id, t.offset), (1, -1));
    assert_eq!(t.color, Color::rgb(10, 20, 30));
    assert_eq!(t.strings[..3].iter().map(|s| s.value).collect::<Vec<_>>(), [200, 100, 50]);
    assert_eq!(t.lyrics, Lyrics { from: 2, text: "test lyrics".into() });
    assert_eq!(t.measures.len(), 4);
    let m = &t.measures[0];
    assert_eq!(m.clef, Clef::Treble);
    assert_eq!(m.key_signature, -1, "TuxGuitar key 8 = one flat");
    assert_eq!(m.beats.len(), 1);
    let b = &m.beats[0];
    assert_eq!(b.start, 0);
    assert_eq!(b.stroke, Stroke { direction: StrokeDirection::Up, value: 2 });
    let chord = b.chord.as_ref().unwrap();
    assert_eq!(chord.name, "Bm");
    assert_eq!(chord.first_fret, 2);
    assert_eq!(chord.strings, [Some(2), Some(3), Some(4), Some(4), Some(2), None]);
    assert_eq!(b.text.as_deref(), Some("Beat1.text"));

    let v = &b.voices[0];
    assert_eq!(v.duration, Duration::new(NoteValue::Eighth).with_dots(false, true));
    assert_eq!(v.direction, VoiceDirection::Up);
    assert!(!v.empty);
    assert_eq!(v.notes.len(), 6);
    let n = &v.notes[0];
    assert_eq!((n.fret, n.velocity, n.string, n.tied), (12, 90, 1, false));
    let e = &n.effect;
    assert!(e.vibrato && e.dead_note && e.ghost_note);
    assert!(e.slide.is_none() && !e.hammer && !e.accentuated && !e.heavy_accentuated && !e.palm_mute);
    assert!(!e.staccato && !e.tapping && !e.slapping && !e.popping && !e.fade_in && !e.let_ring);
    assert!(e.bend.is_none());
    let n = &v.notes[1];
    assert_eq!((n.fret, n.velocity, n.string, n.tied), (1, 90, 2, true));
    assert!(n.effect.heavy_accentuated && !n.effect.vibrato && !n.effect.ghost_note);
    let bend = v.notes[2].effect.bend.as_ref().unwrap();
    assert_eq!(bend.points, [CurvePoint::new(1, 2), CurvePoint::new(3, 4)]);
    let bar = v.notes[3].effect.tremolo_bar.as_ref().unwrap();
    assert_eq!(bar.points, [CurvePoint::new(5, 6), CurvePoint::new(7, 8)]);
    assert_eq!(v.notes[4].effect.harmonic, Some(Harmonic { kind: HarmonicKind::Artificial, data: 12 }));
    let g = v.notes[5].effect.grace.unwrap();
    assert_eq!((g.fret, g.duration, g.velocity, g.transition), (5, 1, 50, GraceTransition::Slide));
    assert!(g.on_beat && !g.dead);

    let v = &b.voices[1];
    assert_eq!(v.duration, Duration::new(NoteValue::Half).with_division(Division::TRIPLET));
    assert!(v.empty);

    let t = &song.tracks[1];
    assert_eq!(t.name, "Track2.name");
    assert!(!t.solo && !t.mute);
    assert_eq!((t.channel_id, t.offset), (2, 0));
    assert_eq!(t.color, Color::rgb(21, 22, 23));
    assert_eq!(t.measures[0].clef, Clef::Bass);
    let notes = &t.measures[0].beats[0].voices[0].notes;
    let trill = notes[0].effect.trill.unwrap();
    assert_eq!((trill.fret, trill.duration.value), (3, NoteValue::ThirtySecond));
    assert_eq!(notes[1].effect.tremolo_picking.unwrap().duration.value, NoteValue::Sixteenth);
    assert_eq!(song.tracks.len(), 2);

    // Bare XML round trip.
    assert_eq!(read_xml(&write_xml(&song)).unwrap(), song);
}

/// testCheckLineBreak
#[test]
fn line_break() {
    let mut song = load("reference_20.tg");
    assert!(song.headers.iter().all(|h| !h.line_break));
    song.headers[4].line_break = true;
    let song = round_trip(&song);
    assert!(song.headers.len() > 5);
    for (i, h) in song.headers.iter().enumerate() {
        assert_eq!(h.line_break, i == 4);
    }
}

/// testMaxFret: not stored for percussion tracks.
#[test]
fn max_fret() {
    let mut song = load("reference_20.tg");
    assert_eq!(song.tracks[0].max_fret, Track::DEFAULT_MAX_FRET);
    assert_eq!(song.tracks[2].max_fret, Track::DEFAULT_MAX_FRET);
    assert!(song.track_is_percussion(1));
    song.tracks[0].max_fret = Track::DEFAULT_MAX_FRET + 1;
    song.tracks[1].max_fret = Track::DEFAULT_MAX_FRET + 2;
    song.tracks[2].max_fret = Track::DEFAULT_MAX_FRET + 3;
    let song = round_trip(&song);
    assert_eq!(song.tracks[0].max_fret, Track::DEFAULT_MAX_FRET + 1);
    assert_eq!(song.tracks[1].max_fret, Track::DEFAULT_MAX_FRET);
    assert_eq!(song.tracks[2].max_fret, Track::DEFAULT_MAX_FRET + 3);
}

/// testTempoBase
#[test]
fn tempo_base() {
    let mut song = load("reference_20.tg");
    song.headers[10].tempo = Tempo { value: 60.0, base: NoteValue::Half, dotted: false };
    song.headers[20].tempo = Tempo { value: 40.0, base: NoteValue::Eighth, dotted: true };
    song.headers[21].tempo = Tempo { value: 40.0, base: NoteValue::Quarter, dotted: false };
    let song = round_trip(&song);
    assert_eq!(song.headers[10].tempo, Tempo { value: 60.0, base: NoteValue::Half, dotted: false });
    assert_eq!(song.headers[20].tempo, Tempo { value: 40.0, base: NoteValue::Eighth, dotted: true });
    assert_eq!(song.headers[21].tempo, Tempo { value: 40.0, base: NoteValue::Quarter, dotted: false });
}

/// testPickStroke
#[test]
fn pick_stroke() {
    let mut song = load("reference_20.tg");
    song.tracks[0].measures[2].beats[0].pick_stroke = PickStroke::Down;
    song.tracks[0].measures[2].beats[1].pick_stroke = PickStroke::Up;
    let song = round_trip(&song);
    let beats = &song.tracks[0].measures[2].beats;
    assert_eq!(beats[0].pick_stroke, PickStroke::Down);
    assert_eq!(beats[1].pick_stroke, PickStroke::Up);
    assert_eq!(beats[2].pick_stroke, PickStroke::None);
}

/// TestTrack.testMinMaxPitch (string tuning and maxFret are read).
#[test]
fn track_pitch() {
    let song = load("track_pitch_20.tg");
    let range = |t: &Track| {
        let lo = t.strings.iter().map(|s| s.value).min().unwrap() as i32;
        let hi = t.strings.iter().map(|s| s.value).max().unwrap() as i32 + t.max_fret as i32;
        (lo, hi)
    };
    assert_eq!(range(&song.tracks[0]), (40, 29 + 64));
    assert_eq!(range(&song.tracks[1]), (28, 25 + 43));
}

#[test]
fn reference_file_content() {
    let song = load("reference_20.tg");
    assert_eq!(song.info.name, "songName");
    assert_eq!(song.info.comments, "songComments line 1\nsongComments line 2");
    let c = &song.channels[0];
    assert!(c.is_percussion());
    assert_eq!((c.volume, c.balance, c.chorus, c.reverb, c.phaser, c.tremolo), (103, 52, 100, 28, 32, 60));
    let h = &song.headers;
    assert_eq!(h[0].time_signature, TimeSignature::new(4, NoteValue::Quarter));
    assert_eq!(h[1].time_signature, TimeSignature::new(6, NoteValue::Eighth));
    assert_eq!(h[1].start, QUARTER * 4);
    assert_eq!(h[2].tempo.value, 100.0);
    assert!(h[3].repeat_open);
    assert_eq!(h[4].repeat_close, 3);
    assert_eq!(h[4].marker.as_ref().unwrap().title, "testMarker");
    assert_eq!(h[4].marker.as_ref().unwrap().color, Color::rgb(87, 227, 137));
    assert_eq!(h[7].repeat_alternative, 0b101);
    assert_eq!(h[9].repeat_alternative, 0b1010);
    // Every beat lies inside its measure, first beat at the song start.
    for t in &song.tracks {
        assert_eq!(t.measures[0].beats[0].start, 0);
        for (m, hd) in t.measures.iter().zip(h) {
            assert!(m.beats.iter().all(|b| b.start >= hd.start && b.start < hd.end()));
        }
    }
}

/// A song using every effect and attribute the format can store.
fn full_song() -> Song {
    let mut song = Song::empty();
    song.info = SongInfo {
        name: "Name <&> \"quoted\"".into(),
        artist: "Artist\twith tab".into(),
        album: "Album ü 日本".into(),
        author: "a".into(),
        date: "2026".into(),
        copyright: "(c)".into(),
        writer: "w".into(),
        transcriber: "t".into(),
        comments: "line 1\r\nline 2\n  indented ".into(),
    };
    let mut guitar = Channel::new(1, 29);
    guitar.chorus = 10;
    guitar.reverb = 20;
    guitar.phaser = 30;
    guitar.tremolo = 40;
    guitar.balance = 0;
    song.channels.push(guitar);
    song.channels.push(Channel::percussion(5));

    let tempos = [
        Tempo::quarter(120.0),
        Tempo { value: 90.0, base: NoteValue::Eighth, dotted: true },
        Tempo { value: 60.0, base: NoteValue::Half, dotted: false },
    ];
    for i in 0..6 {
        song.headers.push(MeasureHeader {
            start: 0,
            time_signature: if i < 3 { TimeSignature::new(4, NoteValue::Quarter) } else { TimeSignature::new(6, NoteValue::Eighth) },
            tempo: tempos[i % 3],
            repeat_open: i == 1,
            repeat_close: if i == 4 { 2 } else { 0 },
            repeat_alternative: match i {
                3 => 0b1_0000_0101,
                4 => 0b1000_0000_0000_0010,
                _ => 0,
            },
            marker: (i == 2).then(|| Marker { title: "Verse & chorus".into(), color: Color::rgb(1, 2, 3) }),
            triplet_feel: [TripletFeel::None, TripletFeel::Eighth, TripletFeel::Sixteenth][i % 3],
            line_break: i == 5,
        });
    }

    let mut t = Track::new("Lead <1>", 1, &tuning::GUITAR_DROP_D);
    t.offset = -3;
    t.color = Color::rgb(10, 200, 30);
    t.solo = true;
    t.max_fret = 24;
    t.lyrics = Lyrics { from: 2, text: "la la\nla".into() };
    let mut drums = Track::new("Drums", 5, &tuning::DRUMS);
    drums.mute = true;
    song.tracks.push(t);
    song.tracks.push(drums);
    song.update_starts();

    for track in &mut song.tracks {
        track.measures.clear();
        for (mi, h) in song.headers.iter().enumerate() {
            let mut m = Measure::default();
            fill_with_rests(&mut m, h.start, h.length());
            m.clef = if mi >= 2 { Clef::Bass } else { Clef::Treble };
            m.key_signature = [0, 3, -3, -7, 7, -1][mi];
            track.measures.push(m);
        }
    }

    let eighth = Duration::new(NoteValue::Eighth);
    let effects: Vec<NoteEffect> = vec![
        NoteEffect { bend: Some(Bend::full()), vibrato: true, ..Default::default() },
        NoteEffect { tremolo_bar: Some(TremoloBar::dip()), let_ring: true, ..Default::default() },
        NoteEffect { harmonic: Some(Harmonic { kind: HarmonicKind::Natural, data: 0 }), ..Default::default() },
        NoteEffect { harmonic: Some(Harmonic { kind: HarmonicKind::Artificial, data: 3 }), ..Default::default() },
        NoteEffect { harmonic: Some(Harmonic { kind: HarmonicKind::Tapped, data: 12 }), ..Default::default() },
        NoteEffect { harmonic: Some(Harmonic { kind: HarmonicKind::Pinch, data: 0 }), ..Default::default() },
        NoteEffect { harmonic: Some(Harmonic { kind: HarmonicKind::Semi, data: 0 }), ..Default::default() },
        NoteEffect {
            grace: Some(Grace { fret: 3, duration: 1, velocity: 47, transition: GraceTransition::Slide, on_beat: true, dead: false }),
            ..Default::default()
        },
        NoteEffect {
            grace: Some(Grace { fret: 5, duration: 2, velocity: 95, transition: GraceTransition::Bend, on_beat: false, dead: true }),
            ..Default::default()
        },
        NoteEffect {
            grace: Some(Grace { fret: 7, duration: 3, velocity: 127, transition: GraceTransition::Hammer, ..Grace::default() }),
            ..Default::default()
        },
        NoteEffect { trill: Some(Trill { fret: 9, duration: Duration::new(NoteValue::ThirtySecond) }), ..Default::default() },
        NoteEffect { tremolo_picking: Some(TremoloPicking { duration: Duration::new(NoteValue::Sixteenth) }), ..Default::default() },
        NoteEffect { slide: Some(Slide::Shift), hammer: true, ..Default::default() },
        NoteEffect { dead_note: true, ghost_note: true, accentuated: true, ..Default::default() },
        NoteEffect { heavy_accentuated: true, palm_mute: true, staccato: true, ..Default::default() },
        NoteEffect { tapping: true, slapping: true, popping: true, fade_in: true, ..Default::default() },
    ];

    // Measure 0 and 1 of the guitar: 8 eighths each, one effect per beat.
    let guitar = &mut song.tracks[0];
    let mut effect_iter = effects.into_iter();
    for mi in 0..2 {
        let start = song.headers[mi].start;
        let m = &mut guitar.measures[mi];
        m.beats.clear();
        for bi in 0..8 {
            let mut beat = Beat::new(start + bi as Tick * eighth.ticks());
            let mut n1 = Note::new(1 + (bi % 6) as u8, bi as u8);
            n1.velocity = velocity::MF;
            n1.effect = effect_iter.next().unwrap_or_default();
            let mut n2 = Note::new(6, 0);
            n2.velocity = velocity::MF; // same as previous: velocity attribute omitted
            n2.tied = bi % 2 == 1;
            let mut n3 = Note::new(5, 2);
            n3.velocity = velocity::PPP;
            let notes = if bi % 6 == 5 { vec![n1, n3] } else { vec![n1, n2, n3] };
            beat.voices[0] = Voice { duration: eighth, notes, empty: false, direction: VoiceDirection::Auto };
            if bi == 0 {
                beat.voices[1] = Voice {
                    duration: Duration::new(NoteValue::Half).with_dots(false, true),
                    notes: vec![Note { fret: 12, string: 3, velocity: velocity::FFF, tied: false, effect: NoteEffect::default() }],
                    empty: false,
                    direction: VoiceDirection::Down,
                };
                beat.stroke = Stroke { direction: StrokeDirection::Down, value: 16 };
                beat.pick_stroke = PickStroke::Up;
                beat.chord = Some(Chord { name: "D5".into(), first_fret: 1, strings: vec![None, None, None, Some(7), Some(5), Some(0)] });
                beat.text = Some("intro <soft>".into());
            }
            if bi == 4 {
                beat.voices[1] = Voice::rest(Duration::new(NoteValue::Quarter).with_dots(true, false));
                beat.voices[1].direction = VoiceDirection::Up;
                beat.stroke = Stroke { direction: StrokeDirection::Up, value: 32 };
                beat.pick_stroke = PickStroke::Down;
                beat.text = Some(String::new());
            }
            m.beats.push(beat);
        }
    }
    // Tuplets in measure 2.
    {
        let start = song.headers[2].start;
        let m = &mut guitar.measures[2];
        m.beats.clear();
        let mut pos = start;
        for division in Division::ALL.iter().skip(1).take(4) {
            let d = Duration::new(NoteValue::Sixteenth).with_division(*division);
            for k in 0..division.enters {
                let mut beat = Beat::new(pos);
                beat.voices[0] = Voice { duration: d, notes: vec![Note::new(2, k)], empty: false, direction: VoiceDirection::Auto };
                m.beats.push(beat);
                pos += d.ticks();
            }
        }
        assert!(pos <= song.headers[2].end());
    }
    // Drums.
    let drums = &mut song.tracks[1];
    let start = song.headers[0].start;
    drums.measures[0].beats.clear();
    for bi in 0..4 {
        let mut beat = Beat::new(start + bi * QUARTER);
        beat.voices[0] = Voice {
            duration: Duration::new(NoteValue::Quarter),
            notes: vec![Note::new(1, 36), Note::new(2, 42)],
            empty: false,
            direction: VoiceDirection::Auto,
        };
        drums.measures[0].beats.push(beat);
    }
    song.normalize();
    song
}

#[test]
fn programmatic_song_with_all_effects_round_trips() {
    let song = full_song();
    let back = round_trip(&song);
    assert_eq!(back, song);
    // and through bare XML
    assert_eq!(read_xml(&write_xml(&song)).unwrap(), song);
    // the alternate endings beyond the 8th survive (TuxGuitar's byte overflowed)
    assert_eq!(back.headers[4].repeat_alternative, 0b1000_0000_0000_0010);
}

#[test]
fn slide_kinds_collapse_to_shift() {
    let mut song = full_song();
    let note = &mut song.tracks[0].measures[0].beats[0].voices[0].notes[0];
    note.effect.slide = Some(Slide::OutDownward);
    let back = round_trip(&song);
    assert_eq!(back.tracks[0].measures[0].beats[0].voices[0].notes[0].effect.slide, Some(Slide::Shift));
}

#[test]
fn fractional_tempo_is_rounded() {
    let mut song = full_song();
    song.headers[0].tempo = Tempo::quarter(62.6);
    assert_eq!(round_trip(&song).headers[0].tempo.value, 63.0);
}

#[test]
fn first_beat_not_at_song_start_stays_readable() {
    let mut song = full_song();
    song.tracks[1].measures[0].beats.remove(0);
    let back = round_trip(&song);
    let beats = &back.tracks[1].measures[0].beats;
    assert_eq!(beats[0].start, 0);
    assert!(beats[0].voices.iter().all(|v| v.empty));
    assert_eq!(beats[1..], song.tracks[1].measures[0].beats[..]);
}

#[test]
fn missing_precise_start_follows_previous_beat() {
    let xml = test_20_xml().replace("<preciseStart>1000000</preciseStart>", "").replace("<preciseStart>5000000</preciseStart>", "");
    let song = read_xml(&xml).unwrap();
    let h = &song.headers[1];
    let b = &song.tracks[0].measures[1].beats[0];
    assert_eq!(b.start, h.start);
}

#[test]
fn malformed_xml_never_panics() {
    let xml = String::from_utf8(zip_entry(&data("reference_20.tg"), "content.xml")).unwrap();
    let step = (xml.len() / 400).max(1);
    for cut in (0..xml.len()).step_by(step) {
        if !xml.is_char_boundary(cut) {
            continue;
        }
        let truncated = &xml[..cut];
        let _ = read_xml(truncated);
        let _ = read(&tg_with_content(truncated.as_bytes()));
        // corrupt a single byte
        let mut bytes = xml.as_bytes().to_vec();
        bytes[cut] = b"<>&\"0-9x/"[cut % 9];
        let _ = read(&tg_with_content(&bytes));
    }
    // truncated archives
    let tg = data("reference_20.tg");
    for cut in 0..tg.len() {
        assert!(read(&tg[..cut]).is_err());
        let _ = is_tg(&tg[..cut]);
    }
}

fn zip_entry(tg: &[u8], name: &str) -> Vec<u8> {
    use std::io::Read;
    let mut archive = zip::ZipArchive::new(Cursor::new(tg)).unwrap();
    let mut out = Vec::new();
    archive.by_name(name).unwrap().read_to_end(&mut out).unwrap();
    out
}

#[test]
fn hostile_xml_is_rejected() {
    let doctype =
        br#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY a "aaaa">]><TuxGuitarFile><TGSong><name>&a;</name></TGSong></TuxGuitarFile>"#;
    assert!(matches!(read(&tg_with_content(doctype)), Err(TgError::Xml(_))));
    let deep = format!("<TuxGuitarFile>{}{}</TuxGuitarFile>", "<a>".repeat(10_000), "</a>".repeat(10_000));
    assert!(matches!(read_xml(&deep), Err(TgError::TooLarge(_))));
    assert!(read_xml("<TuxGuitarFile><TGSong></TGSong></TuxGuitarFile><second/>").is_err());
    assert!(read_xml("<TuxGuitarFile><TGSong><name>&unknown;</name></TGSong></TuxGuitarFile>").is_err());
    // header/measure count mismatch
    let xml = test_20_xml().replacen("<TGMeasureHeader>\n            <tempo>110</tempo>\n        </TGMeasureHeader>", "", 1);
    assert!(matches!(read_xml(&xml), Err(TgError::Content(_))));
    // first beat must be at the starting point (TuxGuitar compatibility guard)
    let xml = test_20_xml().replacen("<preciseStart>2882880</preciseStart>", "<preciseStart>960</preciseStart>", 1);
    assert!(read_xml(&xml).is_err());
    // numbers out of range are clamped, not panicking
    let xml = test_20_xml().replace("value=\"12\"", "value=\"99999999999\"").replace("<id>2</id>", "<id>-5</id>");
    assert!(read_xml(&xml).is_err());
    // extreme positions do not overflow; the beat is dropped and the measure refilled
    let xml = test_20_xml().replace("<preciseStart>1000000</preciseStart>", "<preciseStart>-9223372036854775808</preciseStart>");
    assert!(read_xml(&xml).is_ok());
    let xml = test_20_xml().replace("value=\"12\"", "value=\"99999999999\"");
    assert_eq!(read_xml(&xml).unwrap().tracks[0].measures[0].beats[0].voices[0].notes[0].fret, 255);
}

#[test]
fn oversized_content_is_rejected() {
    let big = vec![b' '; 65 * 1024 * 1024];
    let mut xml = b"<TuxGuitarFile>".to_vec();
    xml.extend_from_slice(&big);
    xml.extend_from_slice(b"</TuxGuitarFile>");
    assert!(matches!(read(&tg_with_content(&xml)), Err(TgError::TooLarge(_))));
}

#[test]
fn written_file_layout() {
    let bytes = write(&full_song()).unwrap();
    assert_eq!(zip_entry(&bytes, "version.txt"), b"TuxGuitar_file_format 2.0");
    let xml = String::from_utf8(zip_entry(&bytes, "content.xml")).unwrap();
    assert!(xml.starts_with(r#"<?xml version="1.0" encoding="UTF-8" standalone="no"?><TuxGuitarFile>"#));
    assert!(xml.contains("<preciseStart>2882880</preciseStart>"));
    assert!(
        xml.contains("<keySignature>10</keySignature>"),
        "3 flats = 10: {:?}",
        xml.match_indices("<keySignature>").map(|(i, _)| &xml[i..i + 20]).collect::<Vec<_>>()
    );
    assert!(xml.contains(r#"<tempo base="8" dotted="true">90</tempo>"#));
    assert!(xml.contains("<alternative>9</alternative>"));
    assert!(xml.contains("line 1&#13;\nline 2"));
}

fn push_u8_utf16(buf: &mut Vec<u8>, s: &str) {
    let units: Vec<u16> = s.encode_utf16().collect();
    buf.push(units.len() as u8);
    for u in units {
        buf.extend_from_slice(&u.to_be_bytes());
    }
}

fn push_i32_utf16(buf: &mut Vec<u8>, s: &str) {
    let units: Vec<u16> = s.encode_utf16().collect();
    buf.extend_from_slice(&(units.len() as i32).to_be_bytes());
    for u in units {
        buf.extend_from_slice(&u.to_be_bytes());
    }
}

fn build_legacy_v15_sample() -> Vec<u8> {
    let mut b = Vec::new();
    push_u8_utf16(&mut b, "TuxGuitar File Format - 1.5");
    push_u8_utf16(&mut b, "Legacy Riff");
    push_u8_utf16(&mut b, "Old Band");
    push_u8_utf16(&mut b, "Tape 1");
    push_u8_utf16(&mut b, "Author");
    push_u8_utf16(&mut b, "2012");
    push_u8_utf16(&mut b, "CC");
    push_u8_utf16(&mut b, "Writer");
    push_u8_utf16(&mut b, "Tabber");
    push_i32_utf16(&mut b, "Line 1\nLine 2");

    // 1 shared channel
    b.push(1);
    b.extend_from_slice(&1i16.to_be_bytes()); // id
    b.extend_from_slice(&[0, 29, 110, 64, 10, 20, 0, 0]); // bank, program(29=overdriven), vol, bal, ch, rev, ph, tr
    push_u8_utf16(&mut b, "Lead");
    b.extend_from_slice(&0i16.to_be_bytes()); // 0 channel params

    // 1 measure header: 4/4, 140 BPM, repeat open, marker
    b.extend_from_slice(&1i16.to_be_bytes());
    b.push(0x01 | 0x02 | 0x04 | 0x20);
    b.push(4); // numerator
    b.push(0); // denom duration flags
    b.push(4); // denom value = quarter
    b.extend_from_slice(&140i16.to_be_bytes()); // tempo
    push_u8_utf16(&mut b, "Intro");
    b.extend_from_slice(&[200, 50, 10]); // marker RGB

    // 1 track
    b.push(1);
    b.push(0x04); // TRACK_LYRICS
    push_u8_utf16(&mut b, "Guitar 1");
    b.extend_from_slice(&1i16.to_be_bytes()); // channel_id

    // Measure 0: clef + key sig (2 sharps)
    b.push(0x01 | 0x02);
    // Single beat: voice 0 present + voice 0 changes + text
    b.push(0x10 | 0x20 | 0x08);
    // Voice 0 flags: has notes + next duration
    b.push(0x01 | 0x02);
    // Duration: quarter (value=4)
    b.push(0);
    b.push(4);
    // Note: has velocity + effect (vibrato + palm mute + let ring)
    b.push(0x08 | 0x04);
    b.push(7); // fret 7
    b.push(3); // string 3
    b.push(100); // velocity
    // 24-bit effect header: VIBRATO (0x40) | PALM_MUTE (0x2000) | LET_RING (0x80000)
    let eff: u32 = 0x00_0040 | 0x00_2000 | 0x08_0000;
    b.push(((eff >> 16) & 0xFF) as u8);
    b.push(((eff >> 8) & 0xFF) as u8);
    b.push((eff & 0xFF) as u8);
    // Beat text
    push_u8_utf16(&mut b, "palm");
    // Clef = Treble(1), KeySignature = 2 (D major / 2 sharps)
    b.push(1);
    b.push(2);

    // 6 strings standard tuning
    b.push(6);
    b.extend_from_slice(&[64, 59, 55, 50, 45, 40]);
    b.push(24); // offset = -24 + 24 = 0
    b.extend_from_slice(&[255, 0, 0]); // color
    // Lyrics
    b.extend_from_slice(&1i16.to_be_bytes());
    push_i32_utf16(&mut b, "la la");
    b
}

#[test]
fn legacy_v15_binary_reads_cleanly_and_truncations_never_panic() {
    let bytes = build_legacy_v15_sample();
    assert!(is_tg(&bytes));
    let song = read(&bytes).expect("read legacy v1.5");
    assert_eq!(song.info.name, "Legacy Riff");
    assert_eq!(song.info.artist, "Old Band");
    assert_eq!(song.info.comments, "Line 1\nLine 2");
    assert_eq!(song.channels.len(), 1);
    assert_eq!(song.channels[0].program, 29);
    assert_eq!(song.headers.len(), 1);
    assert_eq!(song.headers[0].tempo.value, 140.0);
    assert!(song.headers[0].repeat_open);
    assert_eq!(song.headers[0].marker.as_ref().unwrap().title, "Intro");
    let tr = &song.tracks[0];
    assert_eq!(tr.name, "Guitar 1");
    assert_eq!(tr.offset, 0);
    assert_eq!(tr.lyrics.text, "la la");
    assert_eq!(tr.measures[0].key_signature, 2);
    let beat = &tr.measures[0].beats[0];
    assert_eq!(beat.text.as_deref(), Some("palm"));
    let note = &beat.voices[0].notes[0];
    assert_eq!((note.string, note.fret, note.velocity), (3, 7, 100));
    assert!(note.effect.vibrato && note.effect.palm_mute && note.effect.let_ring);

    // Every truncation must return Err cleanly without panicking.
    for len in 0..bytes.len() {
        let _ = read(&bytes[..len]);
    }
}

#[test]
fn legacy_v10_and_v12_binary_read_cleanly() {
    // Minimal v1.0 file: inline channel with v1.0 flags byte and single-voice beat.
    let mut b = Vec::new();
    push_u8_utf16(&mut b, "TuxGuitar File Format - 1.0");
    push_u8_utf16(&mut b, "Old10");
    push_u8_utf16(&mut b, "Art");
    push_u8_utf16(&mut b, "Alb");
    push_u8_utf16(&mut b, "Auth");
    b.extend_from_slice(&1i16.to_be_bytes()); // 1 measure
    b.push(0x01 | 0x02);
    b.extend_from_slice(&[4, 0, 4]); // 4/4
    b.extend_from_slice(&120i16.to_be_bytes());
    b.push(1); // 1 track
    b.push(0); // track flags
    push_u8_utf16(&mut b, "Bass");
    b.push(0x01); // channel v1.0 flags: solo
    b.extend_from_slice(&[1, 2, 33, 127, 64, 0, 0, 0, 0]); // ch1, ch2, prog=33, vol..trem
    b.push(0x01); // measure flags: clef
    b.push(0x02 | 0x04); // v1.0 beat: has notes + next duration
    b.extend_from_slice(&[0, 4]); // quarter
    b.extend_from_slice(&[0, 5, 4]); // note flags=0, fret=5, string=4
    b.push(2); // clef = Bass
    b.push(4); // 4 strings
    b.extend_from_slice(&[43, 38, 33, 28]);
    b.push(24); // offset = 0
    b.extend_from_slice(&[0, 128, 255]);
    assert!(is_tg(&b));
    let song = read(&b).expect("read legacy v1.0");
    assert_eq!(song.info.name, "Old10");
    assert!(song.tracks[0].solo);
    assert_eq!(song.tracks[0].measures[0].clef, Clef::Bass);
    assert_eq!(song.tracks[0].measures[0].beats[0].voices[0].notes[0].fret, 5);
}
