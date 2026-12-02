//! Hand-built GP3, GP4 and GP 5.10 byte fixtures (no real files are
//! available offline), laid out field by field after the format
//! specifications. (GP 5.00 is covered by the writer round trip.)

use tg_format_gtp::{GtpVersion, detect, read};
use tg_model::*;

#[derive(Default)]
struct B(Vec<u8>);

impl B {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn i8(&mut self, v: i8) -> &mut Self {
        self.u8(v as u8)
    }
    fn i32(&mut self, v: i32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn zeros(&mut self, n: usize) -> &mut Self {
        self.0.resize(self.0.len() + n, 0);
        self
    }
    /// Length byte + fixed-size field.
    fn sb(&mut self, s: &[u8], size: usize) -> &mut Self {
        self.u8(s.len() as u8);
        self.0.extend_from_slice(s);
        self.zeros(size - s.len())
    }
    /// Int size + length byte + bytes.
    fn sbi(&mut self, s: &[u8]) -> &mut Self {
        self.i32(s.len() as i32 + 1).u8(s.len() as u8);
        self.0.extend_from_slice(s);
        self
    }
    /// Int length + bytes.
    fn si(&mut self, s: &[u8]) -> &mut Self {
        self.i32(s.len() as i32);
        self.0.extend_from_slice(s);
        self
    }
    fn info(&mut self, title: &[u8]) -> &mut Self {
        self.sbi(title);
        for _ in 0..7 {
            self.sbi(b"");
        }
        self.i32(1).sbi(b"notice")
    }
    /// 64-entry channel table; slot 0 gets program 30.
    fn channels(&mut self) -> &mut Self {
        for i in 0..64 {
            self.i32(if i == 0 { 30 } else { 0 });
            self.0.extend_from_slice(&[13, 8, 0, 0, 0, 0, 0, 0]);
        }
        self
    }
    fn track(&mut self, flags: u8, name: &[u8], tuning: [i32; 7], channel: i32) -> &mut Self {
        self.u8(flags).sb(name, 40).i32(6);
        for t in tuning {
            self.i32(t);
        }
        self.i32(1).i32(channel).i32(channel + 1).i32(24).i32(0);
        self.0.extend_from_slice(&[0, 0, 255, 0]);
        self
    }
    /// The GP 5.10 fields that follow [`B::track`]: clef (12 = bass),
    /// RSE block and the two RSE effect names.
    fn track_gp510_tail(&mut self, clef: i32) -> &mut Self {
        self.zeros(5).i32(clef).zeros(40).sbi(b"").sbi(b"")
    }
    /// One GP5 measure whose first voice holds a single whole beat (a note
    /// on string 1 at `fret`, or a rest) and whose second voice is unused.
    fn measure_gp5(&mut self, fret: Option<i8>) -> &mut Self {
        self.i32(1);
        match fret {
            // Beat flags, duration, string mask; note flags, type, fret, skip.
            Some(f) => self.u8(0x00).i8(-2).u8(0x40).u8(0x20).u8(1).i8(f).u8(0),
            // Status byte 0x02 = rest.
            None => self.u8(0x40).u8(0x02).i8(-2).u8(0),
        };
        self.u8(0).u8(0); // beat trailer
        self.i32(0) // second voice: no beats
    }
}

const GUITAR: [i32; 7] = [64, 59, 55, 50, 45, 40, 0];

fn gp4_file() -> Vec<u8> {
    let mut b = B::default();
    b.sb(b"FICHIER GUITAR PRO v4.06", 30);
    b.info(b"Gr\xfc\xdfe"); // cp1252 "Grüße"
    b.u8(0); // triplet feel
    b.i32(1).i32(2).si(b"hello"); // lyrics on track 1 from measure 2
    for _ in 0..4 {
        b.i32(0).si(b"");
    }
    b.i32(100); // tempo
    b.i8(1).zeros(3); // key: G major
    b.u8(0); // octave
    b.channels();
    b.i32(2).i32(2); // measures, tracks
    // Measure headers.
    b.u8(0x01 | 0x02 | 0x04).i8(4).i8(4);
    b.u8(0x08 | 0x10 | 0x40).i8(1).u8(1).i8(-3).u8(0);
    // Tracks.
    b.track(0, b"Guitar", GUITAR, 1);
    b.track(0x01, b"Drums", [0; 7], 10);

    // Measure 1, guitar: half note with slide-in-from-below, half rest
    // carrying a tempo change.
    b.i32(2);
    b.u8(0x00).i8(-1).u8(0x40);
    b.u8(0x20 | 0x08).u8(1).i8(5).u8(0x00).u8(0x08).i8(-1);
    b.u8(0x10 | 0x40).u8(0x02).i8(-1);
    b.i8(-1).i8(-1).i8(-1).i8(-1).i8(-1).i8(-1).i8(-1).i32(150).u8(0).u8(0);
    b.u8(0);
    // Measure 1, drums: whole beat, notes on strings 1 and 4 (+ string 7,
    // which the 6-string track does not have and must be skipped cleanly).
    b.i32(1);
    b.u8(0x00).i8(-2).u8(0x40 | 0x08 | 0x01);
    b.u8(0x20).u8(1).i8(42);
    b.u8(0x20 | 0x10).u8(1).i8(8).i8(36);
    b.u8(0x20).u8(1).i8(99);

    // Measure 2, guitar: three triplet eighths, a tied quarter, a half
    // note with an artificial harmonic (type 22 = A.H. +12).
    b.i32(5);
    for _ in 0..3 {
        b.u8(0x20).i8(1).i32(3).u8(0x40).u8(0x20).u8(1).i8(7);
    }
    b.u8(0x00).i8(0).u8(0x40).u8(0x20).u8(2).i8(0);
    b.u8(0x00).i8(-1).u8(0x20).u8(0x20 | 0x08).u8(1).i8(12).u8(0x00).u8(0x10).i8(22);
    // Measure 2, drums: whole rest.
    b.i32(1);
    b.u8(0x40).u8(0x02).i8(-2).u8(0);
    b.0
}

#[test]
fn gp4_fixture() {
    let bytes = gp4_file();
    assert_eq!(detect(&bytes), Some(GtpVersion::Gp406));
    let song = read(&bytes).expect("gp4 fixture");

    assert_eq!(song.info.name, "Gr\u{fc}\u{df}e");
    assert_eq!(song.info.comments, "notice");
    assert_eq!(song.headers.len(), 2);
    assert!(song.headers[0].repeat_open);
    assert_eq!(song.headers[1].repeat_close, 1);
    assert_eq!(song.headers[1].repeat_alternative, 0b1);
    // A mid-measure tempo change applies to the measure (TuxGuitar).
    assert_eq!(song.headers[0].tempo, Tempo::quarter(150.0));

    assert_eq!(song.channels.len(), 2);
    assert_eq!(song.channels[0].program, 30);
    assert_eq!(song.channels[0].volume, 104);
    assert_eq!(song.channels[0].balance, 64);
    assert!(song.channels[1].is_percussion());
    assert!(song.track_is_percussion(1));

    let guitar = &song.tracks[0];
    assert_eq!(guitar.lyrics, Lyrics { from: 2, text: "hello".into() });
    assert_eq!(guitar.color, Color::rgb(0, 0, 255));
    assert_eq!(guitar.max_fret, 24);
    let m0 = &guitar.measures[0];
    assert_eq!(m0.key_signature, 1);
    assert_eq!(guitar.measures[1].key_signature, -3);
    assert_eq!(m0.beats.len(), 2);
    let first = &m0.beats[0].voices[0].notes[0];
    assert_eq!((first.string, first.fret), (1, 5));
    assert_eq!(first.effect.slide, Some(Slide::InFromBelow));
    assert!(m0.beats[1].voices[0].is_rest());
    assert_eq!(m0.beats[1].start, song.headers[0].start + WHOLE / 2);

    let m1 = &guitar.measures[1];
    let h1 = song.headers[1].start;
    assert_eq!(m1.beats.len(), 5);
    let trip = Duration::new(NoteValue::Eighth).with_division(Division::TRIPLET);
    for (i, b) in m1.beats[..3].iter().enumerate() {
        assert_eq!(b.start, h1 + trip.ticks() * i as i64);
        assert_eq!(b.voices[0].duration, trip);
    }
    let tied = &m1.beats[3].voices[0].notes[0];
    assert!(tied.tied);
    assert_eq!(tied.fret, 7, "tied note takes the previous fret");
    assert_eq!(m1.beats[3].start, h1 + QUARTER);
    let harm = &m1.beats[4].voices[0].notes[0];
    assert_eq!(harm.effect.harmonic, Some(Harmonic { kind: HarmonicKind::Artificial, data: 0 }));

    let drums = &song.tracks[1];
    let notes: Vec<(u8, u8, u8)> = drums.measures[0].beats[0].notes().map(|n| (n.string, n.fret, n.velocity)).collect();
    assert_eq!(notes, vec![(1, 42, velocity::DEFAULT), (4, 36, 127)]);
    assert_eq!(drums.measures[0].clef, Clef::Treble);
    assert!(drums.measures[1].beats[0].voices[0].is_rest());
}

#[test]
fn gp4_truncations_fail() {
    let bytes = gp4_file();
    for len in 0..bytes.len() {
        assert!(read(&bytes[..len]).is_err(), "prefix of {len} bytes parsed");
    }
}

fn gp3_file() -> Vec<u8> {
    let mut b = B::default();
    b.sb(b"FICHIER GUITAR PRO v3.00", 30);
    b.info(b"Three");
    b.u8(1); // triplet feel (eighth)
    b.i32(90); // tempo
    b.i8(-1).zeros(3); // key: F
    b.channels();
    b.i32(1).i32(1);
    b.u8(0x01 | 0x02 | 0x20).i8(3).i8(4).sbi(b"A").u8(1).u8(2).u8(3).u8(0);
    b.track(0, b"Bass", [43, 38, 33, 28, 0, 0, 0], 1);
    // Need a 4-string track: patch the string count written by track().
    let count_at = b.0.len() - (4 * 7 + 4 * 5 + 4) - 4;
    b.0[count_at..count_at + 4].copy_from_slice(&4i32.to_le_bytes());

    // One dotted half beat with beat effects (natural harmonic + whammy
    // dip of 100 = 2 semitones), one note with a slide and a grace note.
    b.i32(1);
    b.u8(0x01 | 0x08).i8(-1);
    b.u8(0x04 | 0x20).u8(0).i32(100);
    b.u8(0x40);
    b.u8(0x20 | 0x08).u8(1).i8(3);
    b.u8(0x04 | 0x10).u8(2).u8(6).u8(1).u8(2);
    b.0
}

#[test]
fn gp3_fixture() {
    let bytes = gp3_file();
    assert_eq!(detect(&bytes), Some(GtpVersion::Gp300));
    let song = read(&bytes).expect("gp3 fixture");
    let h = &song.headers[0];
    assert_eq!(h.time_signature, TimeSignature::new(3, NoteValue::Quarter));
    assert_eq!(h.triplet_feel, TripletFeel::Eighth);
    assert_eq!(h.tempo, Tempo::quarter(90.0));
    assert_eq!(h.marker, Some(Marker { title: "A".into(), color: Color::rgb(1, 2, 3) }));

    let t = &song.tracks[0];
    assert_eq!(t.strings.len(), 4);
    let m = &t.measures[0];
    assert_eq!(m.clef, Clef::Bass, "low tuning selects the bass clef");
    assert_eq!(m.key_signature, -1);
    let v = &m.beats[0].voices[0];
    assert_eq!(v.duration, Duration::new(NoteValue::Half).with_dots(true, false));
    let note = &v.notes[0];
    assert_eq!(note.fret, 3);
    assert_eq!(note.effect.harmonic, Some(Harmonic { kind: HarmonicKind::Natural, data: 0 }));
    assert_eq!(note.effect.tremolo_bar, Some(TremoloBar::dip()));
    assert_eq!(note.effect.slide, Some(Slide::Shift));
    assert_eq!(
        note.effect.grace,
        Some(Grace { fret: 2, duration: 2, velocity: velocity::F, transition: GraceTransition::Slide, on_beat: false, dead: false })
    );
}

#[test]
fn gp3_truncations_fail() {
    let bytes = gp3_file();
    for len in 0..bytes.len() {
        assert!(read(&bytes[..len]).is_err(), "prefix of {len} bytes parsed");
    }
}

/// GP 5.10 as Guitar Pro itself writes it: the line-break byte that follows
/// each measure of each track is a separator, so there is none after the
/// last measure of the last track.
fn gp510_file() -> Vec<u8> {
    let mut b = B::default();
    b.sb(b"FICHIER GUITAR PRO v5.10", 30);
    b.sbi(b"Five");
    for _ in 0..8 {
        b.sbi(b"");
    }
    b.i32(0); // comment lines
    b.i32(0); // lyrics track
    for _ in 0..5 {
        b.i32(0).si(b"");
    }
    b.zeros(49); // page setup
    for _ in 0..11 {
        b.sbi(b""); // header/footer lines, tempo name
    }
    b.i32(120).u8(0); // tempo, hide tempo
    b.i8(0).zeros(3).u8(0); // key, octave
    b.channels();
    b.zeros(42); // musical directions, master reverb
    b.i32(2).i32(2); // measures, tracks
    // Measure headers: 4/4 (+ beam grouping), alternative, triplet feel;
    // the second starts with a separator byte.
    b.u8(0x01 | 0x02).i8(4).i8(4).zeros(4).u8(0).i8(0);
    b.u8(0).u8(0).u8(0).i8(0);
    // Tracks: in 5.10 only the first is preceded by a separator byte.
    b.u8(0);
    b.track(0, b"Guitar", GUITAR, 1).track_gp510_tail(0);
    b.track(0, b"Bass", GUITAR, 3).track_gp510_tail(12);
    b.u8(0);
    // Measure 1 (line break requested on it), then measure 2 with no
    // trailing line-break byte at the very end.
    b.measure_gp5(Some(3)).u8(1);
    b.measure_gp5(None).u8(0);
    b.measure_gp5(Some(5)).u8(0);
    b.measure_gp5(None);
    b.0
}

#[test]
fn gp510_fixture_without_final_line_break() {
    let bytes = gp510_file();
    assert_eq!(detect(&bytes), Some(GtpVersion::Gp510));
    let song = read(&bytes).expect("gp510 fixture");

    assert_eq!(song.info.name, "Five");
    assert_eq!(song.headers.len(), 2);
    assert!(song.headers[0].line_break);
    assert!(!song.headers[1].line_break);
    assert_eq!(song.headers[0].tempo, Tempo::quarter(120.0));

    let guitar = &song.tracks[0];
    let frets: Vec<u8> = guitar.measures.iter().map(|m| m.beats[0].voices[0].notes[0].fret).collect();
    assert_eq!(frets, vec![3, 5]);
    assert_eq!(guitar.measures[1].beats[0].start, song.headers[1].start);

    let bass = &song.tracks[1];
    assert_eq!(bass.measures.len(), 2);
    assert!(bass.measures.iter().all(|m| m.clef == Clef::Bass && m.beats[0].voices[0].is_rest()));

    // TuxGuitar (and write_gp5) also write the final byte: same song.
    let mut with_final = bytes.clone();
    with_final.push(0);
    assert_eq!(read(&with_final).expect("with final line break"), song);
}

#[test]
fn gp510_truncations_fail() {
    // The fixture already ends without the optional final byte, so every
    // shorter prefix cuts into required data.
    let bytes = gp510_file();
    for len in 0..bytes.len() {
        assert!(read(&bytes[..len]).is_err(), "prefix of {len} bytes parsed");
    }
}
