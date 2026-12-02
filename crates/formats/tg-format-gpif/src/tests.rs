//! End-to-end tests with hand-written minimal GPIF documents and in-memory
//! GPX / GP containers.

use tg_model::*;

use crate::{GpifError, read, read_gp, read_gpif_xml, read_gpx};

const Q: Tick = QUARTER;

// ------------------------------------------------------------ GPIF builder

/// Standard rhythm ids available in every built document.
const R_WHOLE: i32 = 0;
const R_HALF: i32 = 1;
const R_QUARTER: i32 = 2;
const R_EIGHTH: i32 = 3;
const R_TRIPLET_EIGHTH: i32 = 5;
const R_DOTTED_QUARTER: i32 = 6;
const R_32ND: i32 = 7;

struct Gpif {
    automations: Vec<String>,
    tracks: Vec<String>,
    master_bars: Vec<String>,
    bars: Vec<String>,
    voices: Vec<String>,
    beats: Vec<String>,
    notes: Vec<String>,
    rhythms: Vec<String>,
}

impl Gpif {
    fn new() -> Self {
        let rhythms = vec![
            rhythm(R_WHOLE, "Whole", ""),
            rhythm(R_HALF, "Half", ""),
            rhythm(R_QUARTER, "Quarter", ""),
            rhythm(R_EIGHTH, "Eighth", ""),
            rhythm(4, "16th", ""),
            rhythm(R_TRIPLET_EIGHTH, "Eighth", r#"<PrimaryTuplet num="3" den="2"/>"#),
            rhythm(R_DOTTED_QUARTER, "Quarter", r#"<AugmentationDot count="1"/>"#),
            rhythm(R_32ND, "32nd", ""),
        ];
        Gpif {
            automations: vec![],
            tracks: vec![],
            master_bars: vec![],
            bars: vec![],
            voices: vec![],
            beats: vec![],
            notes: vec![],
            rhythms,
        }
    }

    /// One standard-tuned GP6 guitar track on MIDI channel 0.
    fn with_guitar() -> Self {
        let mut g = Gpif::new();
        g.tracks.push(gp6_track("Guitar", "40 45 50 55 59 64", 25, 0));
        g
    }

    fn automation(&mut self, kind: &str, bar: i32, position: f64, value: &str) -> &mut Self {
        self.automations.push(format!(
            "<Automation><Type>{kind}</Type><Linear>false</Linear><Bar>{bar}</Bar><Position>{position}</Position><Visible>true</Visible><Value>{value}</Value></Automation>"
        ));
        self
    }

    fn master_bar(&mut self, bars: &str, time: &str, extra: &str) -> &mut Self {
        self.master_bars.push(format!("<MasterBar><Key><AccidentalCount>0</AccidentalCount><Mode>Major</Mode></Key><Time>{time}</Time><Bars>{bars}</Bars>{extra}</MasterBar>"));
        self
    }

    fn bar(&mut self, id: i32, voices: &str, extra: &str) -> &mut Self {
        self.bars.push(format!(r#"<Bar id="{id}"><Clef>G2</Clef><Voices>{voices}</Voices>{extra}</Bar>"#));
        self
    }

    fn voice(&mut self, id: i32, beats: &str) -> &mut Self {
        self.voices.push(format!(r#"<Voice id="{id}"><Beats>{beats}</Beats></Voice>"#));
        self
    }

    fn beat(&mut self, id: i32, rhythm: i32, notes: &str, extra: &str) -> &mut Self {
        let notes = if notes.is_empty() { String::new() } else { format!("<Notes>{notes}</Notes>") };
        self.beats.push(format!(r#"<Beat id="{id}"><Rhythm ref="{rhythm}"/>{notes}{extra}</Beat>"#));
        self
    }

    fn note(&mut self, id: i32, inner: &str) -> &mut Self {
        self.notes.push(format!(r#"<Note id="{id}">{inner}</Note>"#));
        self
    }

    fn xml(&self) -> String {
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<GPIF>
<GPRevision>1</GPRevision>
<Score><Title><![CDATA[ Test Song ]]></Title><Artist><![CDATA[Band]]></Artist><Album>LP</Album><Words>W</Words><Music>M</Music><WordsAndMusic></WordsAndMusic><Copyright>C</Copyright><Tabber>T</Tabber><Notices>N</Notices></Score>
<MasterTrack><Tracks>0</Tracks><Automations>{}</Automations></MasterTrack>
<Tracks>{}</Tracks>
<MasterBars>{}</MasterBars>
<Bars>{}</Bars>
<Voices>{}</Voices>
<Beats>{}</Beats>
<Notes>{}</Notes>
<Rhythms>{}</Rhythms>
</GPIF>"#,
            self.automations.concat(),
            self.tracks.concat(),
            self.master_bars.concat(),
            self.bars.concat(),
            self.voices.concat(),
            self.beats.concat(),
            self.notes.concat(),
            self.rhythms.concat(),
        )
    }

    fn song(&self) -> Song {
        read_gpif_xml(&self.xml()).expect("valid GPIF")
    }
}

fn rhythm(id: i32, value: &str, extra: &str) -> String {
    format!(r#"<Rhythm id="{id}"><NoteValue>{value}</NoteValue>{extra}</Rhythm>"#)
}

fn gp6_track(name: &str, tuning: &str, program: i32, channel: i32) -> String {
    let tuning = if tuning.is_empty() {
        String::new()
    } else {
        format!(r#"<Properties><Property name="Tuning"><Pitches>{tuning}</Pitches></Property></Properties>"#)
    };
    format!(
        r#"<Track id="0"><Name><![CDATA[{name}]]></Name><Color>10 20 30</Color><GeneralMidi table="Instrument"><Program>{program}</Program><Port>0</Port><PrimaryChannel>{channel}</PrimaryChannel><SecondaryChannel>{}</SecondaryChannel></GeneralMidi>{tuning}</Track>"#,
        channel + 1
    )
}

fn prop(name: &str, inner: &str) -> String {
    format!(r#"<Property name="{name}">{inner}</Property>"#)
}

fn props(p: &[String]) -> String {
    format!("<Properties>{}</Properties>", p.concat())
}

/// Note properties for GPIF string (0 = lowest) and fret.
fn sf(string: i32, fret: i32) -> Vec<String> {
    vec![prop("String", &format!("<String>{string}</String>")), prop("Fret", &format!("<Fret>{fret}</Fret>"))]
}

fn sf_with(string: i32, fret: i32, more: &[String]) -> String {
    let mut p = sf(string, fret);
    p.extend_from_slice(more);
    props(&p)
}

fn float_prop(name: &str, v: f64) -> String {
    prop(name, &format!("<Float>{v}</Float>"))
}

fn enable(name: &str) -> String {
    prop(name, "<Enable/>")
}

fn first_note(song: &Song, track: usize, measure: usize, beat: usize) -> &Note {
    &song.tracks[track].measures[measure].beats[beat].voices[0].notes[0]
}

// ------------------------------------------------------------------- score

#[test]
fn score_info() {
    let song = Gpif::with_guitar().song();
    assert_eq!(song.info.name, "Test Song");
    assert_eq!(song.info.artist, "Band");
    assert_eq!(song.info.album, "LP");
    assert_eq!(song.info.author, "M");
    assert_eq!(song.info.writer, "W");
    assert_eq!(song.info.transcriber, "T");
    assert_eq!(song.info.copyright, "C");
    assert_eq!(song.info.comments, "N");
    // No master bars: one empty measure is created so the song is usable.
    assert_eq!(song.headers.len(), 1);
    assert!(song.tracks[0].measures[0].beats[0].voices[0].is_rest());
}

#[test]
fn tracks_tuning_and_channels() {
    let mut g = Gpif::new();
    g.tracks.push(
        r#"<Track id="0"><Name><![CDATA[ Lead
]]></Name><Color>10 20 30</Color><GeneralMidi><Program>29</Program><PrimaryChannel>0</PrimaryChannel><SecondaryChannel>1</SecondaryChannel></GeneralMidi>
<Properties><Property name="Tuning"><Pitches>38 45 50 55 59 64</Pitches></Property><Property name="CapoFret"><Fret>2</Fret></Property></Properties>
<Lyrics dispatched="true"><Line><Text><![CDATA[]]></Text><Offset>0</Offset></Line><Line><Text><![CDATA[la la]]></Text><Offset>3</Offset></Line></Lyrics></Track>"#
            .into(),
    );
    // Drum track with a (meaningless) tuning: must still get drum strings.
    g.tracks.push(gp6_track("Drums", "40 45 50 55 59 64", 0, 9));
    // Same primary channel as track 0: shares its channel (TuxGuitar).
    g.tracks.push(gp6_track("Rhythm", "", 30, 0));
    // GP7 layout.
    g.tracks.push(
        r#"<Track id="3"><Name>Bass</Name><MidiConnection><Port>0</Port><PrimaryChannel>3</PrimaryChannel><SecondaryChannel>4</SecondaryChannel></MidiConnection>
<Sounds><Sound><Name>A</Name><MIDI><Program>33</Program></MIDI></Sound><Sound><Name>B</Name><MIDI><Program>40</Program></MIDI></Sound></Sounds>
<Staves><Staff><Properties><Property name="Tuning"><Pitches>28 33 38 43</Pitches></Property></Properties></Staff></Staves></Track>"#
            .into(),
    );
    // GP7 without MIDI channels: drums guessed from the instrument set.
    g.tracks.push(r#"<Track id="4"><Name>Kit</Name><InstrumentSet><Name>Drums</Name><Type>drumKit</Type></InstrumentSet></Track>"#.into());
    let song = g.song();
    assert_eq!(song.tracks.len(), 5);

    let t0 = &song.tracks[0];
    assert_eq!(t0.name, "Lead");
    assert_eq!(t0.strings.iter().map(|s| s.value).collect::<Vec<_>>(), [64, 59, 55, 50, 45, 38]);
    assert_eq!(t0.offset, 2);
    assert_eq!(t0.color, Color::rgb(10, 20, 30));
    assert_eq!(t0.lyrics, Lyrics { from: 4, text: "la la".into() });
    let c0 = song.channel(t0.channel_id).unwrap();
    assert_eq!((c0.program, c0.bank), (29, 0));

    let t1 = &song.tracks[1];
    assert!(song.track_is_percussion(1));
    assert_eq!(t1.strings.iter().map(|s| s.value).collect::<Vec<_>>(), tuning::DRUMS);

    assert_eq!(song.tracks[2].channel_id, t0.channel_id);
    assert_eq!(song.tracks[2].strings.len(), 6);

    let t3 = &song.tracks[3];
    assert_eq!(t3.strings.iter().map(|s| s.value).collect::<Vec<_>>(), [43, 38, 33, 28]);
    assert_eq!(song.channel(t3.channel_id).unwrap().program, 33);

    assert!(song.track_is_percussion(4));
    // Track 4 is on MIDI channel 9 like track 1, so they share a channel.
    assert_eq!(song.tracks[4].channel_id, t1.channel_id);
    assert_eq!(song.channels.len(), 3);
}

// --------------------------------------------------------------- structure

#[test]
fn master_bars_time_signatures_and_keys() {
    let mut g = Gpif::with_guitar();
    g.master_bars.push("<MasterBar><Key><AccidentalCount>-2</AccidentalCount></Key><Time>3/4</Time><Bars>0</Bars></MasterBar>".into());
    g.master_bars.push("<MasterBar><Time>6/8</Time><Bars>1</Bars></MasterBar>".into());
    g.master_bars.push("<MasterBar><Bars>2</Bars><TripletFeel>Triplet8th</TripletFeel></MasterBar>".into());
    let song = g.song();
    let h = &song.headers;
    assert_eq!(h.len(), 3);
    assert_eq!(h[0].time_signature, TimeSignature::new(3, NoteValue::Quarter));
    assert_eq!(h[1].time_signature, TimeSignature::new(6, NoteValue::Eighth));
    assert_eq!(h[2].time_signature, TimeSignature::new(6, NoteValue::Eighth), "inherited");
    assert_eq!(h[2].triplet_feel, TripletFeel::Eighth);
    assert_eq!([h[0].start, h[1].start, h[2].start], [0, 3 * Q, 6 * Q]);
    let m = &song.tracks[0].measures;
    assert_eq!(m[0].key_signature, -2);
    assert_eq!(m[1].key_signature, -2, "inherited");
    // Bars without content are filled with rests.
    assert!(m.iter().all(|m| !m.beats.is_empty()));
}

#[test]
fn repeats_alternate_endings_and_markers() {
    let mut g = Gpif::with_guitar();
    g.master_bar("0", "4/4", r#"<Repeat start="true" end="false" count="0"/>"#)
        .master_bar("1", "4/4", r#"<Repeat start="false" end="true" count="3"/><AlternateEndings>1 2</AlternateEndings>"#)
        .master_bar(
            "2",
            "4/4",
            "<AlternateEndings>3</AlternateEndings><Section><Letter>A</Letter><Text><![CDATA[Chorus]]></Text></Section>",
        )
        .master_bar("3", "4/4", r#"<Repeat end="true"/><AlternateEndings>0 99</AlternateEndings>"#);
    let song = g.song();
    let h = &song.headers;
    assert!(h[0].repeat_open);
    assert_eq!(h[0].repeat_close, 0);
    assert_eq!(h[1].repeat_close, 2, "GPIF count 3 = 2 extra passes");
    assert_eq!(h[1].repeat_alternative, 0b11);
    assert_eq!(h[2].repeat_alternative, 0b100);
    assert_eq!(h[2].marker.as_ref().unwrap().title, "Chorus");
    assert_eq!(h[3].repeat_close, 1, "missing count = play twice");
    assert_eq!(h[3].repeat_alternative, 0, "out-of-range endings ignored");
}

#[test]
fn tempo_automations() {
    let mut g = Gpif::with_guitar();
    for i in 0..5 {
        g.master_bar(&i.to_string(), "4/4", "");
    }
    g.automation("Tempo", 0, 0.0, "120 2")
        .automation("Tempo", 2, 0.0, "90 1")
        .automation("Tempo", 2, 0.5, "200 2")
        .automation("Tempo", 4, 0.0, "60 3")
        .automation("Volume", 1, 0.0, "10 2");
    let song = g.song();
    let t: Vec<Tempo> = song.headers.iter().map(|h| h.tempo).collect();
    assert_eq!(t[0], Tempo::quarter(120.0));
    assert_eq!(t[1], Tempo::quarter(120.0));
    assert_eq!(t[2], Tempo { value: 90.0, base: NoteValue::Eighth, dotted: false });
    assert!((t[2].quarter_bpm() - 45.0).abs() < 1e-9);
    // TuxGuitar would carry 90 (the first automation of bar 2) here.
    assert_eq!(t[3], Tempo::quarter(200.0));
    assert!((t[4].quarter_bpm() - 90.0).abs() < 1e-9, "dotted quarter = 60");
}

// ------------------------------------------------------------------ rhythm

#[test]
fn rhythms_tuplets_dots_and_rests() {
    let mut g = Gpif::with_guitar();
    g.master_bar("0", "4/4", "").bar(0, "0 -1 -1 -1", "").voice(0, "0 1 2 3 4 5");
    g.beat(0, R_TRIPLET_EIGHTH, "0", "")
        .beat(1, R_TRIPLET_EIGHTH, "1", "")
        .beat(2, R_TRIPLET_EIGHTH, "2", "")
        .beat(3, R_DOTTED_QUARTER, "3", "")
        .beat(4, R_EIGHTH, "", "")
        .beat(5, R_QUARTER, "4", "");
    for n in 0..5 {
        g.note(n, &props(&sf(0, n)));
    }
    let song = g.song();
    let beats = &song.tracks[0].measures[0].beats;
    let starts: Vec<Tick> = beats.iter().map(|b| b.start).collect();
    assert_eq!(starts, [0, Q / 3, 2 * Q / 3, Q, Q + Q * 3 / 2, 3 * Q]);
    let d0 = beats[0].voices[0].duration;
    assert_eq!(d0.value, NoteValue::Eighth);
    assert_eq!(d0.division, Division::TRIPLET);
    assert!(beats[3].voices[0].duration.dotted);
    assert!(beats[4].voices[0].is_rest());
    assert_eq!(beats[5].voices[0].notes[0].fret, 4);
}

#[test]
fn ties_and_string_numbering() {
    let mut g = Gpif::with_guitar();
    g.master_bar("0", "4/4", "").bar(0, "0", "").voice(0, "0");
    g.beat(0, R_WHOLE, "0 1 2", "");
    g.note(0, &format!(r#"<Tie origin="false" destination="true"/>{}"#, props(&sf(0, 5))));
    g.note(1, &props(&sf(5, 0)));
    g.note(2, &props(&sf(6, 1))); // no 7th string: dropped
    let song = g.song();
    let notes = &song.tracks[0].measures[0].beats[0].voices[0].notes;
    assert_eq!(notes.len(), 2);
    assert_eq!((notes[0].string, notes[0].fret, notes[0].tied), (6, 5, true));
    assert_eq!((notes[1].string, notes[1].fret, notes[1].tied), (1, 0, false));
}

#[test]
fn two_of_four_voices_are_kept() {
    let mut g = Gpif::with_guitar();
    g.master_bar("0", "4/4", "").bar(0, "-1 10 11 12", "");
    g.voice(10, "0").voice(11, "1 2").voice(12, "3");
    g.beat(0, R_WHOLE, "0", "").beat(1, R_HALF, "1", "").beat(2, R_HALF, "2", "").beat(3, R_WHOLE, "3", "");
    g.note(0, &props(&sf(5, 1))).note(1, &props(&sf(0, 2))).note(2, &props(&sf(0, 3))).note(3, &props(&sf(1, 9)));
    let song = g.song();
    let beats = &song.tracks[0].measures[0].beats;
    assert_eq!(beats.len(), 2);
    assert_eq!(beats[0].voices[0].duration.value, NoteValue::Whole);
    assert_eq!(beats[0].voices[1].notes[0].fret, 2);
    assert_eq!(beats[1].start, 2 * Q);
    assert!(beats[1].voices[0].empty);
    assert_eq!(beats[1].voices[1].notes[0].fret, 3);
    assert!(song.tracks[0].measures[0].beats.iter().all(|b| b.notes().all(|n| n.fret != 9)));
}

#[test]
fn simile_marks_repeat_previous_bar() {
    let mut g = Gpif::with_guitar();
    g.master_bar("0", "4/4", "").master_bar("1", "4/4", "").master_bar("2", "4/4", "");
    g.bar(0, "0", "").bar(1, "", "<SimileMark>Simple</SimileMark>").bar(2, "", "<SimileMark>Bogus</SimileMark>");
    g.voice(0, "0").beat(0, R_WHOLE, "0", "").note(0, &props(&sf(0, 7)));
    let song = g.song();
    let m = &song.tracks[0].measures;
    assert_eq!(m[1].beats[0].start, 4 * Q);
    assert_eq!(m[1].beats[0].voices[0].notes[0].fret, 7);
    // Unknown simile marks used to loop forever in TuxGuitar.
    assert!(m[2].beats[0].voices[0].is_rest());
}

#[test]
fn pickup_measure_is_right_aligned() {
    let mut g = Gpif::with_guitar();
    g.master_bar("0", "4/4", "").master_bar("1", "4/4", "");
    g.bar(0, "0", "").bar(1, "1", "").voice(0, "0").voice(1, "1");
    g.beat(0, R_QUARTER, "0", "").beat(1, R_QUARTER, "1", "");
    g.note(0, &props(&sf(0, 1))).note(1, &props(&sf(0, 2)));
    let song = g.song();
    let m = &song.tracks[0].measures;
    let first_with_note = m[0].beats.iter().find(|b| b.notes().next().is_some()).unwrap();
    assert_eq!(first_with_note.start, 3 * Q);
    assert_eq!(m[1].beats[0].start, 4 * Q);
}

#[test]
fn dangling_references_are_skipped() {
    let mut g = Gpif::with_guitar();
    g.master_bar("0 7", "4/4", "").master_bar("99", "4/4", "").bar(0, "0 55", "").voice(0, "0 404 1");
    g.beat(0, 1234, "0 999", ""); // unknown rhythm -> quarter, unknown note skipped
    g.beat(1, R_QUARTER, "", "");
    g.note(0, &props(&sf(0, 3)));
    g.notes.push("<Note><Properties/></Note>".into()); // no id
    let song = g.song();
    let beats = &song.tracks[0].measures[0].beats;
    assert_eq!(beats[0].voices[0].duration, Duration::new(NoteValue::Quarter));
    assert_eq!(beats[0].voices[0].notes.len(), 1);
    // (The incomplete first bar is right-aligned, see `pickup_measure_...`.)
    assert_eq!(beats[1].start - beats[0].start, Q);
    assert!(song.tracks[0].measures[1].beats[0].voices[0].is_rest());
}

// ----------------------------------------------------------------- effects

#[test]
fn bends() {
    let mut g = Gpif::with_guitar();
    g.master_bar("0", "4/4", "").bar(0, "0", "").voice(0, "0 1");
    g.beat(0, R_HALF, "0", "").beat(1, R_HALF, "1", "");
    g.note(
        0,
        &sf_with(
            2,
            7,
            &[
                enable("Bended"),
                float_prop("BendOriginValue", 0.0),
                float_prop("BendDestinationValue", 100.0),
                float_prop("BendDestinationOffset", 50.0),
            ],
        ),
    );
    g.note(
        1,
        &sf_with(
            2,
            7,
            &[
                enable("Bended"),
                float_prop("BendOriginValue", 0.0),
                float_prop("BendMiddleValue", 100.0),
                float_prop("BendMiddleOffset1", 25.0),
                float_prop("BendMiddleOffset2", 50.0),
                float_prop("BendDestinationValue", 0.0),
            ],
        ),
    );
    let song = g.song();
    let full = first_note(&song, 0, 0, 0).effect.bend.clone().unwrap();
    assert_eq!(full.points, vec![CurvePoint::new(0, 0), CurvePoint::new(6, 4), CurvePoint::new(12, 4)]);
    assert_eq!(full.max_quarter_tones(), 4, "100 = whole tone = 4 quarter tones");
    let release = first_note(&song, 0, 0, 1).effect.bend.clone().unwrap();
    assert_eq!(release.points, vec![CurvePoint::new(0, 0), CurvePoint::new(3, 4), CurvePoint::new(6, 4), CurvePoint::new(12, 0)]);
}

#[test]
fn whammy_bar() {
    let mut g = Gpif::with_guitar();
    g.master_bar("0", "4/4", "").bar(0, "0", "").voice(0, "0 1");
    let whammy = props(&[
        enable("WhammyBar"),
        float_prop("WhammyBarOriginValue", 0.0),
        float_prop("WhammyBarMiddleValue", -100.0),
        float_prop("WhammyBarMiddleOffset1", 50.0),
        float_prop("WhammyBarMiddleOffset2", 50.0),
        float_prop("WhammyBarDestinationValue", 0.0),
    ]);
    g.beat(0, R_HALF, "0", &whammy);
    // GP7 attribute form.
    g.beat(1, R_HALF, "1", r#"<Whammy originValue="0" middleValue="0" destinationValue="-200" originOffset="0" middleOffset1="50" middleOffset2="50" destinationOffset="100"/>"#);
    g.note(0, &props(&sf(0, 0))).note(1, &props(&sf(0, 0)));
    let song = g.song();
    let dip = first_note(&song, 0, 0, 0).effect.tremolo_bar.clone().unwrap();
    assert_eq!(dip.points, vec![CurvePoint::new(0, 0), CurvePoint::new(6, -2), CurvePoint::new(12, 0)]);
    let dive = first_note(&song, 0, 0, 1).effect.tremolo_bar.clone().unwrap();
    assert_eq!(dive.points, vec![CurvePoint::new(0, 0), CurvePoint::new(6, 0), CurvePoint::new(12, -4)]);
}

#[test]
fn slides_keep_their_kind() {
    let flags = [
        (1, Slide::Shift),
        (2, Slide::Legato),
        (4, Slide::OutDownward),
        (8, Slide::OutUpward),
        (16, Slide::InFromBelow),
        (32, Slide::InFromAbove),
        (17, Slide::Shift),
        (0, Slide::Shift),
    ];
    let mut g = Gpif::with_guitar();
    g.master_bar("0", "4/4", "").bar(0, "0", "");
    let mut beat_ids = vec![];
    for (i, (f, _)) in flags.iter().enumerate() {
        let i = i as i32;
        g.beat(i, R_EIGHTH, &i.to_string(), "");
        g.note(i, &sf_with(0, 3, &[prop("Slide", &format!("<Flags>{f}</Flags>"))]));
        beat_ids.push(i.to_string());
    }
    g.voice(0, &beat_ids.join(" "));
    let song = g.song();
    for (i, (f, kind)) in flags.iter().enumerate() {
        assert_eq!(first_note(&song, 0, 0, i).effect.slide, Some(*kind), "flags {f}");
    }
}

#[test]
fn harmonics() {
    let cases: [(&str, f64, Option<Harmonic>); 6] = [
        ("Natural", 12.0, Some(Harmonic { kind: HarmonicKind::Natural, data: 0 })),
        ("Artificial", 7.0, Some(Harmonic { kind: HarmonicKind::Artificial, data: 3 })),
        ("Pinch", 12.0, Some(Harmonic { kind: HarmonicKind::Pinch, data: 0 })),
        ("Tap", 5.0, Some(Harmonic { kind: HarmonicKind::Tapped, data: 2 })),
        ("Semi", 12.0, Some(Harmonic { kind: HarmonicKind::Semi, data: 0 })),
        ("NoHarmonic", 12.0, None),
    ];
    let mut g = Gpif::with_guitar();
    g.master_bar("0", "4/4", "").bar(0, "0", "");
    let mut ids = vec![];
    for (i, (kind, fret, _)) in cases.iter().enumerate() {
        let i = i as i32;
        g.beat(i, R_EIGHTH, &i.to_string(), "");
        g.note(
            i,
            &sf_with(
                0,
                12,
                &[prop("HarmonicType", &format!("<HType>{kind}</HType>")), prop("HarmonicFret", &format!("<HFret>{fret}</HFret>"))],
            ),
        );
        ids.push(i.to_string());
    }
    g.voice(0, &ids.join(" "));
    let song = g.song();
    for (i, (kind, _, expected)) in cases.iter().enumerate() {
        assert_eq!(first_note(&song, 0, 0, i).effect.harmonic, *expected, "{kind}");
    }
}

#[test]
fn note_and_beat_effects() {
    let mut g = Gpif::with_guitar();
    g.master_bar("0", "4/4", "").bar(0, "0", "").voice(0, "0 1");
    let beat_props =
        props(&[prop("Brush", "<Direction>Down</Direction>"), prop("PickStroke", "<Direction>Up</Direction>"), enable("Slapped")]);
    g.beat(
        0,
        R_HALF,
        "0 1",
        &format!("<Dynamic>PP</Dynamic><FreeText>  intro </FreeText><Fadding>FadeIn</Fadding><Tremolo>1/4</Tremolo>{beat_props}"),
    );
    g.beat(1, R_HALF, "2", "");
    g.note(
        0,
        &format!(
            "<Accent>9</Accent><AntiAccent>Normal</AntiAccent><LetRing/><Vibrato>Slight</Vibrato>{}",
            sf_with(0, 3, &[enable("PalmMuted"), enable("Tapped"), prop("HopoOrigin", "<Enable/>")])
        ),
    );
    g.note(
        1,
        &format!(
            r#"<Trill>45</Trill>{}<XProperties><XProperty id="688062467"><Int>60</Int></XProperty></XProperties>"#,
            sf_with(1, 0, &[enable("Muted")])
        ),
    );
    g.note(2, &format!("<Accent>4</Accent>{}", props(&sf(0, 0))));
    let song = g.song();
    let beat = &song.tracks[0].measures[0].beats[0];
    assert_eq!(beat.stroke.direction, StrokeDirection::Down);
    assert_eq!(beat.pick_stroke, PickStroke::Up);
    assert_eq!(beat.text.as_deref(), Some("intro"));
    let n0 = &beat.voices[0].notes[0];
    assert_eq!(n0.velocity, velocity::PP);
    let e = &n0.effect;
    assert!(e.staccato && e.accentuated && !e.heavy_accentuated, "accent flags are bits");
    assert!(e.ghost_note && e.let_ring && e.vibrato && e.palm_mute && e.tapping && e.hammer);
    assert!(e.fade_in && e.slapping && !e.popping);
    assert_eq!(e.tremolo_picking, Some(TremoloPicking { duration: Duration::new(NoteValue::Sixteenth) }));
    let n1 = &beat.voices[0].notes[1];
    assert!(n1.effect.dead_note);
    // Open A string (45) trilled with MIDI 45: trill fret 0.
    assert_eq!(n1.effect.trill, Some(Trill { fret: 0, duration: Duration::new(NoteValue::ThirtySecond) }));
    let n2 = first_note(&song, 0, 0, 1);
    assert!(n2.effect.heavy_accentuated);
    assert_eq!(n2.velocity, velocity::DEFAULT);
}

#[test]
fn trill_without_midi_property_uses_tuning() {
    let mut g = Gpif::with_guitar();
    g.master_bar("0", "4/4", "").bar(0, "0", "").voice(0, "0").beat(0, R_WHOLE, "0", "");
    // Low E (40) fret 3 = 43; trill partner 45 -> fret 5.
    g.note(0, &format!("<Trill>45</Trill>{}", props(&sf(0, 3))));
    let song = g.song();
    let trill = first_note(&song, 0, 0, 0).effect.trill.unwrap();
    assert_eq!(trill.fret, 5);
    assert_eq!(trill.duration.value, NoteValue::Sixteenth);
}

#[test]
fn grace_notes_attach_to_next_note() {
    let mut g = Gpif::with_guitar();
    g.master_bar("0", "4/4", "").bar(0, "0", "").voice(0, "0 1 2");
    g.beat(0, R_32ND, "0", "<GraceNotes>OnBeat</GraceNotes><Dynamic>MF</Dynamic>");
    g.beat(1, R_HALF, "1", "");
    g.beat(2, R_HALF, "2", "");
    g.note(0, &sf_with(0, 3, &[prop("HopoOrigin", "<Enable/>")]));
    g.note(1, &props(&sf(0, 5)));
    g.note(2, &props(&sf(0, 7)));
    let song = g.song();
    let beats = &song.tracks[0].measures[0].beats;
    assert_eq!(beats[0].start, 0, "grace beats take no time");
    assert_eq!(beats[1].start, 2 * Q);
    let grace = beats[0].voices[0].notes[0].effect.grace.unwrap();
    assert_eq!(grace.fret, 3);
    assert_eq!(grace.duration, 2);
    assert_eq!(grace.transition, GraceTransition::Hammer);
    assert!(grace.on_beat);
    assert_eq!(grace.velocity, velocity::MF);
    assert!(beats[1].voices[0].notes[0].effect.grace.is_none());
}

#[test]
fn chord_diagrams() {
    let mut g = Gpif::new();
    g.tracks.push(
        r#"<Track id="0"><Name>G</Name><GeneralMidi><Program>25</Program><PrimaryChannel>0</PrimaryChannel><SecondaryChannel>1</SecondaryChannel></GeneralMidi>
<Properties><Property name="Tuning"><Pitches>40 45 50 55 59 64</Pitches></Property>
<Property name="DiagramCollection"><Items><Item id="0" name="G"><Diagram stringCount="6" fretCount="5" baseFret="0">
<Fret string="0" fret="3"/><Fret string="1" fret="2"/><Fret string="2" fret="0"/><Fret string="3" fret="0"/><Fret string="4" fret="0"/><Fret string="5" fret="3"/><Fret string="-1" fret="3"/><Fret string="9" fret="3"/>
</Diagram></Item></Items></Property></Properties></Track>"#
            .into(),
    );
    g.master_bar("0", "4/4", "").bar(0, "0", "").voice(0, "0").beat(0, R_WHOLE, "", "<Chord>0</Chord>");
    let song = g.song();
    let chord = song.tracks[0].measures[0].beats[0].chord.clone().unwrap();
    assert_eq!(chord.name, "G");
    assert_eq!(chord.strings, vec![Some(3), Some(0), Some(0), Some(0), Some(2), Some(3)]);
}

#[test]
fn percussion_gp6_elements_and_midi() {
    let mut g = Gpif::new();
    g.tracks.push(gp6_track("Drums", "", 0, 9));
    g.master_bar("0", "4/4", "").bar(0, "0", "").voice(0, "0").beat(0, R_WHOLE, "0 1 2 3 4", "");
    let ev = |e: i32, v: i32| {
        props(&[prop("Element", &format!("<Element>{e}</Element>")), prop("Variation", &format!("<Variation>{v}</Variation>"))])
    };
    g.note(0, &ev(0, 0)).note(1, &ev(10, 2)).note(2, &props(&[prop("Midi", "<Number>49</Number>")]));
    g.note(3, &ev(99, 0)); // unknown element: dropped
    g.note(4, &ev(10, 1)); // unknown variation: falls back to variation 0
    let song = g.song();
    let notes = &song.tracks[0].measures[0].beats[0].voices[0].notes;
    let keys: Vec<(u8, u8)> = notes.iter().map(|n| (n.string, n.fret)).collect();
    assert_eq!(keys, [(1, 36), (2, 46), (3, 49), (4, 42)]);
}

#[test]
fn percussion_gp7_articulations() {
    let mut g = Gpif::new();
    g.tracks.push(
        r#"<Track id="0"><Name>Drums</Name><MidiConnection><PrimaryChannel>9</PrimaryChannel><SecondaryChannel>9</SecondaryChannel></MidiConnection>
<InstrumentSet><Name>Drums</Name><Type>drumKit</Type><Elements>
<Element><Name>Kick</Name><Articulations><Articulation><Name>Kick</Name><OutputMidiNumber>36</OutputMidiNumber></Articulation></Articulations></Element>
<Element><Name>Snare</Name><Articulations><Articulation><OutputMidiNumber>38</OutputMidiNumber></Articulation><Articulation><OutputMidiNumber>37</OutputMidiNumber></Articulation></Articulations></Element>
</Elements></InstrumentSet></Track>"#
            .into(),
    );
    g.master_bar("0", "4/4", "").bar(0, "0", "").voice(0, "0").beat(0, R_WHOLE, "0 1 2", "");
    g.note(0, "<InstrumentArticulation>2</InstrumentArticulation>");
    g.note(1, "<InstrumentArticulation>0</InstrumentArticulation>");
    g.note(2, "<InstrumentArticulation>7</InstrumentArticulation>"); // out of range
    let song = g.song();
    assert!(song.track_is_percussion(0));
    let frets: Vec<u8> = song.tracks[0].measures[0].beats[0].voices[0].notes.iter().map(|n| n.fret).collect();
    assert_eq!(frets, [37, 36]);
}

// -------------------------------------------------------------- containers

fn minimal_xml() -> String {
    let mut g = Gpif::with_guitar();
    g.master_bar("0", "4/4", "").bar(0, "0", "").voice(0, "0").beat(0, R_WHOLE, "0", "").note(0, &props(&sf(0, 3)));
    g.xml()
}

fn check_minimal(song: &Song) {
    assert_eq!(song.info.name, "Test Song");
    assert_eq!(first_note(song, 0, 0, 0).fret, 3);
}

fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        zw.start_file(*name, options).unwrap();
        zw.write_all(data).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

#[test]
fn read_gp_zip() {
    let xml = minimal_xml();
    let bytes = build_zip(&[("VERSION", b"7.0"), ("Content/score.gpif", xml.as_bytes())]);
    check_minimal(&read_gp(&bytes).unwrap());
    check_minimal(&read(&bytes).unwrap());

    let no_score = build_zip(&[("VERSION", b"7.0")]);
    assert!(matches!(read_gp(&no_score), Err(GpifError::MissingScore)));
    assert!(read_gp(&bytes[..bytes.len() / 2]).is_err());
}

const SECTOR: usize = 0x1000;

/// Build a BCFS image (with magic) holding the given files.
fn build_bcfs(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut img = vec![0u8; SECTOR]; // sector 0: header
    for (name, data) in files {
        let entry = img.len();
        img.resize(entry + SECTOR, 0);
        img[entry..entry + 4].copy_from_slice(&2u32.to_le_bytes());
        img[entry + 4..entry + 4 + name.len()].copy_from_slice(name.as_bytes());
        img[entry + 0x8C..entry + 0x90].copy_from_slice(&(data.len() as u32).to_le_bytes());
        for (i, chunk) in data.chunks(SECTOR).enumerate() {
            let block = img.len() / SECTOR;
            let slot = entry + 0x94 + 4 * i;
            img[slot..slot + 4].copy_from_slice(&(block as u32).to_le_bytes());
            let start = img.len();
            img.resize(start + SECTOR, 0);
            img[start..start + chunk.len()].copy_from_slice(chunk);
        }
    }
    let mut out = b"BCFS".to_vec();
    out.extend(img);
    out
}

#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    bits: usize,
}

impl BitWriter {
    fn bit(&mut self, b: u32) {
        if self.bits.is_multiple_of(8) {
            self.bytes.push(0);
        }
        if b != 0 {
            *self.bytes.last_mut().unwrap() |= 0x80 >> (self.bits % 8);
        }
        self.bits += 1;
    }
    fn bits(&mut self, v: u32, n: u32) {
        for i in (0..n).rev() {
            self.bit((v >> i) & 1);
        }
    }
    fn bits_reversed(&mut self, v: u32, n: u32) {
        for i in 0..n {
            self.bit((v >> i) & 1);
        }
    }
    fn literal(&mut self, chunk: &[u8]) {
        assert!(chunk.len() <= 3);
        self.bit(0);
        self.bits_reversed(chunk.len() as u32, 2);
        for &b in chunk {
            self.bits(b as u32, 8);
        }
    }
    fn back_ref(&mut self, offset: u32, size: u32) {
        self.bit(1);
        self.bits(15, 4);
        self.bits_reversed(offset, 15);
        self.bits_reversed(size, 15);
    }
}

/// BCFZ encoder: literals, plus a back-reference for every repeat of the
/// previous 64 bytes (exercises both token kinds).
fn bcfz(data: &[u8]) -> Vec<u8> {
    let mut w = BitWriter::default();
    let mut i = 0;
    while i < data.len() {
        if i >= 64 && i + 64 <= data.len() && data[i..i + 64] == data[i - 64..i] {
            w.back_ref(64, 64);
            i += 64;
        } else {
            let n = 3.min(data.len() - i);
            w.literal(&data[i..i + n]);
            i += n;
        }
    }
    let mut out = b"BCFZ".to_vec();
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(w.bytes);
    out
}

#[test]
fn bcfz_round_trip_with_back_references() {
    let data: Vec<u8> = b"0123456789abcdef".iter().copied().cycle().take(64 * 5 + 7).collect();
    let packed = bcfz(&data);
    assert!(packed.len() < data.len() * 9 / 8, "back-references were used");
    assert_eq!(crate::container::decompress_bcfz(&packed[4..]).unwrap(), data);
}

#[test]
fn read_gpx_bcfs_and_bcfz() {
    let xml = minimal_xml();
    // Pad so the score spans several sectors.
    let xml = format!("{xml}{}", "<!-- pad -->".repeat(800));
    let bcfs = build_bcfs(&[("misc.xml", b"<x/>"), ("score.gpif", xml.as_bytes())]);
    check_minimal(&read_gpx(&bcfs).unwrap());
    let files = crate::container::gpx_files(&bcfs).unwrap();
    assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["misc.xml", "score.gpif"]);

    let packed = bcfz(&bcfs);
    check_minimal(&read_gpx(&packed).unwrap());
    check_minimal(&read(&packed).unwrap());
}

#[test]
fn gpx_errors() {
    // No score inside.
    let bcfs = build_bcfs(&[("misc.xml", b"<x/>")]);
    assert!(matches!(read_gpx(&bcfs), Err(GpifError::MissingScore)));
    // Truncated BCFS: score blocks missing.
    let full = build_bcfs(&[("score.gpif", minimal_xml().as_bytes())]);
    assert!(read_gpx(&full[..SECTOR * 2 + 10]).is_err());
    // BCFZ: truncated header, absurd size, back-reference before start.
    assert!(matches!(read_gpx(b"BCFZ\x01"), Err(GpifError::Container(_))));
    assert!(matches!(read_gpx(b"BCFZ\xff\xff\xff\xff"), Err(GpifError::TooLarge { .. })));
    let mut w = BitWriter::default();
    w.back_ref(5, 5);
    let mut bad = b"BCFZ\x10\x00\x00\x00".to_vec();
    bad.extend(w.bytes);
    assert!(matches!(read_gpx(&bad), Err(GpifError::Container(_))));
    // BCFZ payload that is not BCFS.
    let mut w = BitWriter::default();
    w.literal(b"abc");
    w.literal(b"d");
    let mut not_fs = b"BCFZ\x04\x00\x00\x00".to_vec();
    not_fs.extend(w.bytes);
    assert!(matches!(read_gpx(&not_fs), Err(GpifError::Container(_))));
    // Self-referencing / out-of-range block tables do not hang or panic.
    let mut cyc = build_bcfs(&[("score.gpif", b"<GPIF/>")]);
    let entry = 4 + SECTOR;
    for i in 0..200 {
        let slot = entry + 0x94 + 4 * i;
        cyc[slot..slot + 4].copy_from_slice(&1u32.to_le_bytes());
    }
    cyc[entry + 0x8C..entry + 0x90].copy_from_slice(&(10 * SECTOR as u32).to_le_bytes());
    assert!(read_gpx(&cyc).is_err());
}

#[test]
fn garbage_never_panics() {
    assert!(matches!(read(b""), Err(GpifError::UnknownFormat)));
    assert!(matches!(read(b"hello world"), Err(GpifError::UnknownFormat)));
    assert!(read(b"<html><body/></html>").is_err());
    assert!(read(b"PK\x03\x04garbage").is_err());
    assert!(read_gpif_xml("<GPIF><Tracks>").is_err());

    let xml = minimal_xml();
    let packed = bcfz(&build_bcfs(&[("score.gpif", xml.as_bytes())]));
    let zipped = build_zip(&[("Content/score.gpif", xml.as_bytes())]);
    // Every truncation must return (Ok or Err) without panicking.
    for input in [xml.as_bytes(), &packed[..], &zipped[..]] {
        for len in (0..input.len()).step_by(7) {
            let _ = read(&input[..len]);
        }
    }
    // Pseudo-random bytes behind each magic.
    let mut state = 0x1234_5678u32;
    for magic in [&b"BCFZ"[..], b"BCFS", b"PK\x03\x04", b"<GPIF>"] {
        for _ in 0..50 {
            let mut data = magic.to_vec();
            for _ in 0..600 {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                data.push(state as u8);
            }
            let _ = read(&data);
        }
    }
}

#[test]
fn hostile_values_are_clamped() {
    let mut g = Gpif::new();
    g.tracks.push(gp6_track("X", "999 -5", 1000, 0));
    g.master_bar("0", "0/0", r#"<Repeat start="true" end="true" count="99999"/>"#).bar(0, "0", "").voice(0, "0 0 0 0 0 0");
    g.rhythms.push(rhythm(50, "Garbage", r#"<PrimaryTuplet num="1000" den="-3"/><AugmentationDot count="7"/>"#));
    g.beat(0, 50, "0", "<Tremolo>1/0</Tremolo>");
    g.note(0, &sf_with(0, 9999, &[]));
    g.automation("Tempo", 0, 0.0, "1e30 9");
    let song = g.song();
    assert_eq!(song.tracks[0].strings.iter().map(|s| s.value).collect::<Vec<_>>(), [0, 127]);
    assert_eq!(song.channels[0].program, 127);
    assert_eq!(song.headers[0].time_signature, TimeSignature::new(1, NoteValue::Whole));
    assert_eq!(song.headers[0].repeat_close, 255);
    assert_eq!(song.headers[0].tempo.value, Tempo::MAX_BPM);
    // The shared voice repeats its beat until the bar is full, nothing more.
    assert!(song.tracks[0].measures[0].beats.len() <= 6);
}
