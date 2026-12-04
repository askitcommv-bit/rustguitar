//! End-to-end tests: build songs, export them, check the documents with
//! the structural validator and look for the expected elements.

mod validate;

use crate::{ExportOptions, Staves, export};
use tg_model::*;
use validate::{El, check, parse};

/// Export, assert the document passes every structural check, return it
/// parsed.
fn export_ok(song: &Song, opts: &ExportOptions) -> (String, El) {
    let xml = export(song, opts);
    let rep = check(&xml);
    assert!(rep.errors.is_empty(), "{} errors, first: {:#?}\n", rep.errors.len(), &rep.errors[..rep.errors.len().min(10)]);
    let root = parse(&xml).unwrap();
    (xml, root)
}

fn all() -> ExportOptions {
    ExportOptions::default()
}

/// A one-track guitar song with `n` empty 4/4 measures.
fn guitar(n: usize) -> Song {
    let mut s = Song::new_default();
    s.info.name = "Test".into();
    for _ in 1..n {
        s.push_measure();
    }
    s
}

fn voice(d: Duration, notes: &[(u8, u8)]) -> Voice {
    Voice { duration: d, notes: notes.iter().map(|&(s, f)| Note::new(s, f)).collect(), empty: false, direction: VoiceDirection::Auto }
}

/// Replace measure `mi` of track `ti`, voice `v`, with the given beats
/// (duration, notes; empty notes = rest), laid end to end.
fn fill(s: &mut Song, ti: usize, mi: usize, v: usize, beats: &[(Duration, &[(u8, u8)])]) {
    let start = s.headers[mi].start;
    let m = &mut s.tracks[ti].measures[mi];
    if v == 0 {
        m.beats.clear();
    }
    let mut pos = start;
    for (d, notes) in beats {
        let vc = voice(*d, notes);
        match m.beat_index_at(pos) {
            Some(i) => m.beats[i].voices[v] = vc,
            None => {
                let mut b = Beat::new(pos);
                b.voices[v] = vc;
                m.beats.push(b);
                m.sort_beats();
            }
        }
        pos += d.ticks();
    }
}

fn q() -> Duration {
    Duration::new(NoteValue::Quarter)
}
fn e() -> Duration {
    Duration::new(NoteValue::Eighth)
}

/// All `<note>`s of the first part.
fn notes(root: &El) -> Vec<&El> {
    root.child("part").unwrap().descendants("note")
}

fn staff_of(n: &El) -> &str {
    n.text_of("staff").unwrap_or("1")
}

#[test]
fn degenerate_songs_still_give_valid_documents() {
    let mut no_measures = Song::new_default();
    no_measures.headers.clear();
    for t in &mut no_measures.tracks {
        t.measures.clear();
    }
    let mut no_tracks = Song::new_default();
    no_tracks.tracks.clear();
    for (song, opts) in [
        (Song::empty(), all()),
        (Song::new_default(), all()),
        (no_measures, all()),
        (no_tracks, all()),
        (Song::new_default(), ExportOptions { tracks: Some(vec![]), ..all() }),
        (Song::new_default(), ExportOptions { tracks: Some(vec![42, 0, 0]), ..all() }),
    ] {
        let (_, root) = export_ok(&song, &opts);
        assert_eq!(root.all("part").count(), 1);
        // an empty measure is one whole-measure rest per voice stream
        let n = notes(&root);
        assert!(n.iter().all(|n| n.child("rest").and_then(|r| r.attr("measure")) == Some("yes")));
    }
}

#[test]
fn guitar_gets_notation_and_tab_staves() {
    let mut s = guitar(1);
    fill(&mut s, 0, 0, 0, &[(q(), &[(6, 3)]), (q(), &[(1, 0), (2, 1)]), (Duration::new(NoteValue::Half), &[])]);
    let (_, root) = export_ok(&s, &all());
    let attrs = root.child("part").unwrap().child("measure").unwrap().child("attributes").unwrap();
    assert_eq!(attrs.text_of("staves"), Some("2"));
    let clefs: Vec<&El> = attrs.all("clef").collect();
    assert_eq!(clefs[0].text_of("sign"), Some("G"));
    assert_eq!(clefs[0].text_of("clef-octave-change"), Some("-1"));
    assert_eq!(clefs[1].text_of("sign"), Some("TAB"));
    let details = attrs.child("staff-details").unwrap();
    assert_eq!(details.attr("number"), Some("2"));
    assert_eq!(details.text_of("staff-lines"), Some("6"));
    let tuning: Vec<String> = details
        .all("staff-tuning")
        .map(|t| format!("{}{}{}", t.attr("line").unwrap(), t.text_of("tuning-step").unwrap(), t.text_of("tuning-octave").unwrap()))
        .collect();
    assert_eq!(tuning, ["1E2", "2A2", "3D3", "4G3", "5B3", "6E4"]);

    let n = notes(&root);
    let pitched: Vec<&&El> = n.iter().filter(|n| n.has("pitch")).collect();
    assert_eq!(pitched.len(), 6, "3 notes on each staff");
    // G2 (6th string, 3rd fret) sounding pitch, written with the 8vb clef
    let g = pitched[0].child("pitch").unwrap();
    assert_eq!((g.text_of("step"), g.text_of("octave")), (Some("G"), Some("2")));
    for n in &pitched {
        let tech = n.child("notations").and_then(|x| x.child("technical"));
        match staff_of(n) {
            "1" => assert!(tech.is_none_or(|t| !t.has("string"))),
            _ => assert!(tech.unwrap().has("fret")),
        }
    }
    // voices: 1 on the notation staff, 5 on the tab staff
    assert!(pitched.iter().all(|n| (staff_of(n) == "1") == (n.text_of("voice") == Some("1"))));
    assert!(pitched.iter().filter(|n| staff_of(n) == "2").all(|n| n.text_of("voice") == Some("5")));
}

#[test]
fn staves_option_and_non_fretted_tracks() {
    let mut s = guitar(1);
    let (_, root) = export_ok(&s, &ExportOptions { staves: Staves::TabOnly, ..all() });
    let a = root.child("part").unwrap().child("measure").unwrap().child("attributes").unwrap();
    assert!(!a.has("staves"));
    assert_eq!(a.child("clef").unwrap().text_of("sign"), Some("TAB"));
    let (_, root) = export_ok(&s, &ExportOptions { staves: Staves::NotationOnly, ..all() });
    let a = root.child("part").unwrap().child("measure").unwrap().child("attributes").unwrap();
    assert!(!a.has("staff-details"));
    // a piano track: notation only, whatever the option says
    s.channels[0].program = 0;
    let (_, root) = export_ok(&s, &all());
    let a = root.child("part").unwrap().child("measure").unwrap().child("attributes").unwrap();
    assert_eq!(a.all("clef").count(), 1);
    assert_eq!(a.child("clef").unwrap().text_of("sign"), Some("G"));
}

#[test]
fn capo_seven_strings_and_bass() {
    let mut s = guitar(1);
    s.tracks[0].offset = 2;
    let (_, root) = export_ok(&s, &all());
    assert_eq!(root.descendants("capo")[0].text, "2");
    // tuned down: no capo, the tuning itself moves
    s.tracks[0].offset = -2;
    let (_, root) = export_ok(&s, &all());
    assert!(root.descendants("capo").is_empty());
    let low = root.descendants("staff-tuning")[0];
    assert_eq!((low.text_of("tuning-step"), low.text_of("tuning-octave")), (Some("D"), Some("2")));

    let mut s = guitar(1);
    s.tracks[0].strings = tuning::GUITAR_7_STRING.iter().map(|&value| GuitarString { value }).collect();
    fill(&mut s, 0, 0, 0, &[(Duration::new(NoteValue::Whole), &[(7, 0)])]);
    let (_, root) = export_ok(&s, &all());
    assert_eq!(root.descendants("staff-lines")[0].text, "7");
    assert!(root.descendants("string").iter().any(|s| s.text == "7"));

    let mut s = guitar(1);
    s.channels[0].program = 33;
    s.tracks[0].strings = tuning::BASS_4_STANDARD.iter().map(|&value| GuitarString { value }).collect();
    s.tracks[0].measures[0].clef = Clef::Bass;
    fill(&mut s, 0, 0, 0, &[(Duration::new(NoteValue::Whole), &[(4, 0)])]);
    let (xml, root) = export_ok(&s, &all());
    assert!(xml.contains("pluck.bass.electric"));
    let clef = root.descendants("clef")[0];
    assert_eq!((clef.text_of("sign"), clef.text_of("clef-octave-change")), (Some("F"), Some("-1")));
    let p = root.descendants("pitch")[0];
    assert_eq!((p.text_of("step"), p.text_of("octave")), (Some("E"), Some("1")));
}

#[test]
fn drums_are_unpitched_with_one_instrument_per_sound() {
    let mut s = guitar(1);
    s.channels[0] = Channel::percussion(1);
    s.tracks[0].strings = tuning::DRUMS.iter().map(|&value| GuitarString { value }).collect();
    fill(&mut s, 0, 0, 0, &[(q(), &[(1, 36), (2, 42)]), (q(), &[(1, 38), (2, 42)]), (Duration::new(NoteValue::Half), &[(1, 36)])]);
    let (_, root) = export_ok(&s, &all());
    let sp = root.child("part-list").unwrap().child("score-part").unwrap();
    let ids: Vec<&str> = sp.all("score-instrument").filter_map(|i| i.attr("id")).collect();
    assert_eq!(ids, ["P1-I36", "P1-I38", "P1-I42"]);
    assert!(sp.all("midi-instrument").all(|m| m.text_of("midi-channel") == Some("10")));
    assert_eq!(sp.all("midi-instrument").next().unwrap().text_of("midi-unpitched"), Some("37"));
    assert_eq!(root.descendants("clef")[0].text_of("sign"), Some("percussion"));
    let n = notes(&root);
    assert!(n.iter().all(|n| n.has("unpitched") && n.has("instrument")));
    let hat = n.iter().find(|n| n.child("instrument").unwrap().attr("id") == Some("P1-I42")).unwrap();
    assert_eq!(hat.text_of("notehead"), Some("x"));
    let u = hat.child("unpitched").unwrap();
    assert_eq!((u.text_of("display-step"), u.text_of("display-octave")), (Some("G"), Some("5")));
}

#[test]
fn tuplets_ties_and_exact_divisions() {
    let mut s = guitar(2);
    let t = e().with_division(Division::TRIPLET);
    let sept = Duration::new(NoteValue::Sixteenth).with_division(Division { enters: 7, times: 4 });
    let mut beats: Vec<(Duration, &[(u8, u8)])> = vec![(t, &[(1, 0)]), (t, &[(1, 1)]), (t, &[(1, 2)])];
    const SEPT_NOTE: &[(u8, u8)] = &[(2, 1)];
    beats.extend(std::iter::repeat_n((sept, SEPT_NOTE), 7));
    beats.push((Duration::new(NoteValue::Half), &[(3, 2)]));
    fill(&mut s, 0, 0, 0, &beats);
    fill(&mut s, 0, 1, 0, &[(q(), &[(3, 0)]), (Duration::new(NoteValue::Half).with_dots(true, false), &[(1, 0)])]);
    s.tracks[0].measures[1].beats[0].voices[0].notes[0].tied = true; // fret 0 stored, continues fret 2
    let (_, root) = export_ok(&s, &all());
    let divisions: i64 = root.descendants("divisions")[0].text.parse().unwrap();
    assert_eq!(divisions, 21);
    let n = notes(&root);
    let first = n[0];
    assert_eq!(first.text_of("duration"), Some("7"));
    let tm = first.child("time-modification").unwrap();
    assert_eq!((tm.text_of("actual-notes"), tm.text_of("normal-notes")), (Some("3"), Some("2")));
    let tuplets: Vec<&El> = root.child("part").unwrap().descendants("tuplet");
    assert_eq!(tuplets.len(), 8, "triplet + septuplet, start and stop, on both staves");
    // the tied note keeps the pitch of the note it continues (D3, 3rd string fret 2)
    let tied: Vec<&&El> = n.iter().filter(|n| n.all("tie").any(|t| t.attr("type") == Some("stop"))).collect();
    assert_eq!(tied.len(), 2);
    let p = tied[0].child("pitch").unwrap();
    assert_eq!((p.text_of("step"), p.text_of("octave")), (Some("A"), Some("3")));
    let tab_fret = tied[1].descendants("fret")[0];
    assert_eq!(tab_fret.text, "2");
}

#[test]
fn two_voices_use_backup_and_forward() {
    let mut s = guitar(1);
    fill(&mut s, 0, 0, 0, &[(Duration::new(NoteValue::Half), &[(1, 0)]), (Duration::new(NoteValue::Half), &[(1, 2)])]);
    // voice 2: rest-free, starting on beat 2 (gap before it)
    let h = s.headers[0].start;
    let m = &mut s.tracks[0].measures[0];
    let mut b = Beat::new(h + QUARTER);
    b.voices[1] = voice(q(), &[(6, 0)]);
    m.beats.push(b);
    m.sort_beats();
    let (_, root) = export_ok(&s, &all());
    let m = root.child("part").unwrap().child("measure").unwrap();
    assert_eq!(m.all("backup").count(), 3);
    assert!(m.has("forward"));
    let voices: std::collections::BTreeSet<&str> = m.all("note").filter_map(|n| n.text_of("voice")).collect();
    assert_eq!(voices.into_iter().collect::<Vec<_>>(), ["1", "2", "5", "6"]);
}

#[test]
fn lyrics_follow_the_apps_placement() {
    let mut s = guitar(1);
    fill(&mut s, 0, 0, 0, &[(q(), &[(1, 0)]), (q(), &[(1, 0)]), (q(), &[]), (q(), &[(1, 3)])]);
    s.tracks[0].measures[0].beats[1].voices[0].notes[0].tied = true;
    s.tracks[0].lyrics = Lyrics { from: 1, text: "Hel-lo & <you>".into() };
    let (xml, root) = export_ok(&s, &all());
    let lyrics: Vec<(String, String)> = root
        .descendants("lyric")
        .iter()
        .map(|l| (l.text_of("syllabic").unwrap().to_string(), l.text_of("text").unwrap().to_string()))
        .collect();
    assert_eq!(lyrics, [("begin".to_string(), "Hel".to_string()), ("end".into(), "lo".into())]);
    // the `&` syllable would land on beat 5, which doesn't exist
    assert!(!xml.contains("&amp; "));

    let mut s = guitar(1);
    fill(&mut s, 0, 0, 0, &[(q(), &[(1, 0)]), (q(), &[(1, 0)]), (q(), &[(1, 0)]), (q(), &[(1, 0)])]);
    s.tracks[0].lyrics = Lyrics { from: 1, text: "a _ b-c-d".into() };
    let (_, root) = export_ok(&s, &all());
    let syl: Vec<&str> = root.descendants("syllabic").iter().map(|l| l.text.as_str()).collect();
    assert_eq!(syl, ["single", "begin", "middle"]);
}

#[test]
fn header_info_and_part_list() {
    let mut s = guitar(1);
    s.info = SongInfo {
        name: "Song & Dance".into(),
        artist: "Band".into(),
        album: "LP".into(),
        author: "Composer".into(),
        writer: "Lyricist".into(),
        copyright: "(c) 2026".into(),
        transcriber: "Tabber".into(),
        comments: "Notes".into(),
        date: String::new(),
    };
    s.channels[0].program = 29;
    s.channels[0].volume = 127;
    s.channels[0].balance = 0;
    let opts = ExportOptions { encoding_date: Some("2026-12-04".into()), software: Some("RustGuitar 0.1.6".into()), ..all() };
    let (_, root) = export_ok(&s, &opts);
    assert_eq!(root.descendants("work-title")[0].text, "Song & Dance");
    let creators: Vec<(&str, &str)> = root.descendants("creator").iter().map(|c| (c.attr("type").unwrap(), c.text.as_str())).collect();
    assert_eq!(creators, [("composer", "Composer"), ("lyricist", "Lyricist"), ("transcriber", "Tabber")]);
    assert_eq!(root.descendants("software")[0].text, "RustGuitar 0.1.6");
    assert_eq!(root.descendants("encoding-date")[0].text, "2026-12-04");
    let credits: Vec<&str> = root.all("credit").map(|c| c.text_of("credit-words").unwrap()).collect();
    assert_eq!(credits, ["Song & Dance", "Band", "LP", "Music by Composer", "Words by Lyricist", "(c) 2026"]);
    let mi = root.descendants("midi-instrument")[0];
    assert_eq!(
        (mi.text_of("midi-channel"), mi.text_of("midi-program"), mi.text_of("volume"), mi.text_of("pan")),
        (Some("1"), Some("30"), Some("100"), Some("-90"))
    );
    assert_eq!(root.descendants("instrument-sound")[0].text, "pluck.guitar.electric");
}

#[test]
fn measure_attributes_repeats_endings_and_markers() {
    let mut s = guitar(5);
    s.headers[0].repeat_open = true;
    s.headers[0].marker = Some(Marker { title: "Intro".into(), color: Color::RED });
    s.headers[1].repeat_alternative = 1;
    s.headers[1].repeat_close = 1;
    s.headers[2].repeat_alternative = 2;
    s.headers[2].tempo = Tempo { value: 90.0, base: NoteValue::Quarter, dotted: true };
    s.headers[2].triplet_feel = TripletFeel::Eighth;
    s.headers[3].time_signature = TimeSignature::new(6, NoteValue::Eighth);
    s.headers[3].line_break = true;
    s.update_starts();
    s.tracks[0].measures[3].beats.clear();
    s.tracks[0].measures[3].key_signature = -1;
    let h3 = s.headers[3].clone();
    fill_with_rests(&mut s.tracks[0].measures[3], h3.start, h3.length());
    fill(
        &mut s,
        0,
        3,
        0,
        &[(e(), &[(2, 0)]), (e(), &[(2, 1)]), (e(), &[(2, 0)]), (Duration::new(NoteValue::Quarter).with_dots(true, false), &[(3, 3)])],
    );
    s.tracks[0].measures[4].key_signature = -1;
    let h4 = s.headers[4].clone();
    fill_with_rests(&mut s.tracks[0].measures[4], h4.start, h4.length());
    let (_, root) = export_ok(&s, &all());
    let ms: Vec<&El> = root.child("part").unwrap().all("measure").collect();
    let bar = |m: &El, loc: &str| m.all("barline").find(|b| b.attr("location") == Some(loc)).cloned();
    let b0 = bar(ms[0], "left").unwrap();
    assert_eq!(b0.child("repeat").unwrap().attr("direction"), Some("forward"));
    assert_eq!(ms[0].descendants("rehearsal")[0].text, "Intro");
    assert_eq!(ms[0].descendants("per-minute")[0].text, "120");
    let e1 = bar(ms[1], "left").unwrap();
    assert_eq!((e1.child("ending").unwrap().attr("number"), e1.child("ending").unwrap().text.as_str()), (Some("1"), "1."));
    let r1 = bar(ms[1], "right").unwrap();
    assert_eq!(r1.child("ending").unwrap().attr("type"), Some("stop"));
    assert_eq!(r1.child("repeat").unwrap().attr("times"), Some("2"));
    assert_eq!(bar(ms[2], "right").unwrap().child("ending").unwrap().attr("type"), Some("discontinue"));
    assert!(ms[2].descendants("beat-unit-dot").len() == 1);
    assert_eq!(ms[2].descendants("sound").iter().find_map(|s| s.attr("tempo")), Some("135"));
    assert_eq!(ms[2].descendants("swing-type")[0].text, "eighth");
    // 6/8 and F major from measure 4; B is spelled flat; the eighths beam in one group
    let a3 = ms[3].child("attributes").unwrap();
    assert_eq!(a3.descendants("fifths")[0].text, "-1");
    assert_eq!(a3.descendants("beat-type")[0].text, "8");
    assert_eq!(ms[4].child("print").unwrap().attr("new-system"), Some("yes"));
    let beams: Vec<&str> =
        ms[3].all("note").filter(|n| n.text_of("staff") == Some("1")).flat_map(|n| n.all("beam")).map(|b| b.text.as_str()).collect();
    assert_eq!(beams, ["begin", "continue", "end"]);
    let bflat = ms[3].all("note").find_map(|n| n.child("pitch").filter(|p| p.text_of("step") == Some("B"))).unwrap();
    assert_eq!(bflat.text_of("alter"), None, "B natural (open B string) in F major...");
    // last measure ends with a final barline
    assert_eq!(bar(ms[4], "right").unwrap().text_of("bar-style"), Some("light-heavy"));
}

#[test]
fn accidentals_and_spelling() {
    let mut s = guitar(1);
    s.tracks[0].measures[0].key_signature = -1; // F major
    // 2nd string: fret 0 = B (natural, needs a sign), fret 1 = C, then A#=Bb on 3rd string fret 3 (in key)
    fill(&mut s, 0, 0, 0, &[(q(), &[(3, 3)]), (q(), &[(2, 0)]), (q(), &[(3, 3)]), (q(), &[(3, 3)])]);
    let (_, root) = export_ok(&s, &all());
    let n: Vec<&El> = notes(&root).into_iter().filter(|n| staff_of(n) == "1").collect();
    let p = n[0].child("pitch").unwrap();
    assert_eq!((p.text_of("step"), p.text_of("alter")), (Some("B"), Some("-1")));
    assert_eq!(n[0].text_of("accidental"), None, "Bb is in the key");
    assert_eq!(n[1].text_of("accidental"), Some("natural"));
    assert_eq!(n[2].text_of("accidental"), Some("flat"), "restored after the natural");
    assert_eq!(n[3].text_of("accidental"), None);
}

/// A song using every technique; returns the export.
fn effects_song() -> Song {
    let mut s = guitar(3);
    fill(
        &mut s,
        0,
        0,
        0,
        &[(e(), &[(3, 5)]), (e(), &[(3, 7)]), (e(), &[(3, 5)]), (e(), &[(2, 8)]), (q(), &[(2, 10)]), (q(), &[(1, 12), (2, 12), (3, 12)])],
    );
    fill(&mut s, 0, 1, 0, &[(q(), &[(6, 0)]), (q(), &[(6, 0)]), (q(), &[(1, 7)]), (q(), &[(5, 2), (4, 2)])]);
    fill(&mut s, 0, 2, 0, &[(q(), &[(2, 5)]), (q(), &[(2, 5)]), (q(), &[(1, 3)]), (q(), &[(1, 3)])]);
    {
        let m = &mut s.tracks[0].measures[0];
        m.beats[0].voices[0].notes[0].effect.hammer = true; // 5h7
        m.beats[1].voices[0].notes[0].effect.hammer = true; // 7p5
        m.beats[2].voices[0].notes[0].effect.slide = Some(Slide::Legato); // does not reach (other string)
        m.beats[3].voices[0].notes[0].effect.slide = Some(Slide::Shift); // 8 / 10
        m.beats[4].voices[0].notes[0].effect.bend =
            Some(Bend { points: vec![CurvePoint::new(0, 0), CurvePoint::new(3, 4), CurvePoint::new(6, 4), CurvePoint::new(9, 0)] });
        m.beats[4].voices[0].notes[0].effect.vibrato = true;
        for n in &mut m.beats[5].voices[0].notes {
            n.effect.harmonic = Some(Harmonic { kind: HarmonicKind::Natural, data: 0 });
        }
        m.beats[5].stroke = Stroke { direction: StrokeDirection::Down, value: 8 };
        m.beats[5].chord =
            Some(Chord { name: "Em7/B".into(), first_fret: 1, strings: vec![Some(0), Some(3), Some(0), Some(0), Some(2), Some(0)] });
        m.beats[0].text = Some("slowly".into());
        m.beats[0].pick_stroke = PickStroke::Down;
    }
    {
        let m = &mut s.tracks[0].measures[1];
        for b in &mut m.beats[0..2] {
            b.voices[0].notes[0].effect.palm_mute = true;
        }
        m.beats[0].voices[0].notes[0].effect.accentuated = true;
        m.beats[1].voices[0].notes[0].effect.staccato = true;
        m.beats[1].voices[0].notes[0].effect.dead_note = true;
        let n = &mut m.beats[2].voices[0].notes[0];
        n.effect.grace = Some(Grace { fret: 5, duration: 2, transition: GraceTransition::Hammer, ..Grace::default() });
        n.effect.harmonic = Some(Harmonic { kind: HarmonicKind::Artificial, data: 0 });
        n.velocity = velocity::PP;
        for n in &mut m.beats[3].voices[0].notes {
            n.effect.let_ring = true;
            n.effect.ghost_note = true;
            n.effect.tremolo_bar = Some(TremoloBar::dip());
        }
    }
    {
        let m = &mut s.tracks[0].measures[2];
        m.beats[0].voices[0].notes[0].effect.trill = Some(Trill { fret: 7, duration: Duration::new(NoteValue::Sixteenth) });
        m.beats[1].voices[0].notes[0].effect.tremolo_picking = Some(TremoloPicking { duration: Duration::new(NoteValue::ThirtySecond) });
        m.beats[1].voices[0].notes[0].effect.fade_in = true;
        m.beats[2].voices[0].notes[0].effect.tapping = true;
        m.beats[2].voices[0].notes[0].effect.slide = Some(Slide::OutDownward);
        m.beats[3].voices[0].notes[0].effect.slapping = true;
        m.beats[3].voices[0].notes[0].effect.heavy_accentuated = true;
        m.beats[3].voices[0].notes[0].effect.grace =
            Some(Grace { fret: 1, transition: GraceTransition::Slide, dead: true, ..Grace::default() });
        m.beats[3].stroke = Stroke { direction: StrokeDirection::Up, value: 8 };
        m.beats[3].pick_stroke = PickStroke::Up;
    }
    s
}

#[test]
fn every_technique_is_written() {
    let s = effects_song();
    let (xml, root) = export_ok(&s, &all());
    let has = |name: &str| !root.descendants(name).is_empty();
    for name in [
        "hammer-on",
        "pull-off",
        "slur",
        "slide",
        "bend",
        "release",
        "with-bar",
        "harmonic",
        "natural",
        "artificial",
        "wavy-line",
        "arpeggiate",
        "accent",
        "strong-accent",
        "staccato",
        "grace",
        "tremolo",
        "trill-mark",
        "tap",
        "other-technical",
        "falloff",
        "down-bow",
        "up-bow",
        "wedge",
        "dashes",
        "mute",
        "harmony",
        "frame",
        "dynamics",
    ] {
        assert!(has(name), "missing <{name}>");
    }
    assert!(xml.contains("<notehead>x</notehead>"));
    assert!(xml.contains("<notehead parentheses=\"yes\">normal</notehead>"));
    assert!(xml.contains("<words>P.M.</words>") && xml.contains("<words>let ring</words>") && xml.contains("<words>A.H.</words>"));
    assert!(xml.contains("<words>slowly</words>"));
    assert!(xml.contains("<mute>palm</mute>"));
    assert!(xml.contains(">H</hammer-on>") && xml.contains(">P</pull-off>"));
    // strum down = arpeggio rolling upwards
    assert_eq!(root.descendants("arpeggiate")[0].attr("direction"), Some("up"));
    // chord symbol: E minor seventh over B, six-string frame
    let h = root.descendants("harmony")[0];
    assert_eq!(h.descendants("kind")[0].text, "minor-seventh");
    assert_eq!(h.descendants("bass-step")[0].text, "B");
    assert_eq!(h.descendants("frame-note").len(), 6);
    // pp dynamic for the artificial harmonic, then back to f
    let dyns: Vec<&str> = root.descendants("dynamics").iter().map(|d| d.children[0].name.as_str()).collect();
    assert_eq!(dyns, ["pp", "f"]);
    // vibrato and P.M. lines only on the first staff; slurs on both
    assert!(root.descendants("wavy-line").len() == 2);
    assert!(root.descendants("slur").iter().any(|s| s.attr("number") == Some("5")));
}

/// Songs with broken data must still export cleanly.
#[test]
fn malformed_songs_never_panic() {
    let mut s = guitar(3);
    let h0 = s.headers[0].start;
    {
        let m = &mut s.tracks[0].measures[0];
        m.beats.clear();
        // overlapping voice 1, a whole note after a half, zero-term tuplet
        let mut b = Beat::new(h0);
        b.voices[0] = voice(Duration::new(NoteValue::Whole), &[(1, 255), (0, 3), (9, 1)]);
        b.voices[0].notes[0].tied = true; // tied with nothing before it
        m.beats.push(b);
        let mut b = Beat::new(h0 + QUARTER);
        b.voices[0] = voice(Duration::new(NoteValue::Half).with_division(Division { enters: 0, times: 3 }), &[(2, 2)]);
        b.voices[0].notes[0].effect.hammer = true;
        b.voices[0].notes[0].effect.slide = Some(Slide::Shift);
        m.beats.push(b);
        // a beat outside the measure and one starting at the same time
        m.beats.push(Beat::rest(h0 + 10 * QUARTER, q()));
        m.beats.push(Beat::rest(h0 + QUARTER, q()));
        m.key_signature = 12;
    }
    s.tracks[0].measures[1].beats.clear(); // empty measure
    s.tracks[0].measures.truncate(2); // a measure missing entirely
    s.tracks[0].offset = -40;
    s.headers[1].tempo = Tempo { value: f32::NAN, base: NoteValue::Eighth, dotted: false };
    s.headers[1].repeat_alternative = 0xFFFF;
    s.headers[2].repeat_close = 255;
    s.tracks[0].lyrics = Lyrics { from: 99, text: "\u{1}bad\u{FFFF} -- _ _".into() };
    s.info.name = "\u{0}<>&\"'".into();
    let mut drums = s.tracks[0].clone();
    drums.channel_id = 9;
    s.channels.push(Channel::percussion(9));
    s.tracks.push(drums);
    s.tracks.push(Track::new("no strings", 1, &[]));
    for staves in [Staves::NotationAndTab, Staves::NotationOnly, Staves::TabOnly] {
        export_ok(&s, &ExportOptions { staves, ..all() });
    }
}

/// Every sample file exports to a valid document, in every staff layout.
#[test]
fn sample_files() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../samples");
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    // samples/big holds large local files that aren't in git: used when it's there
    for d in [dir.clone(), dir.join("big")] {
        let Ok(entries) = std::fs::read_dir(&d) else {
            assert!(d != dir, "the samples folder is missing");
            continue;
        };
        for e in entries.flatten() {
            if e.path().is_file() {
                files.push(e.path());
            }
        }
    }
    files.sort();
    assert!(!files.is_empty());
    let scratch = std::env::var_os("MUSICXML_SCRATCH").map(std::path::PathBuf::from);
    for f in &files {
        let song = tg_io::open(f).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        for staves in [Staves::NotationAndTab, Staves::NotationOnly, Staves::TabOnly] {
            let t = std::time::Instant::now();
            let xml = export(&song, &ExportOptions { staves, ..all() });
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            let rep = check(&xml);
            assert!(rep.errors.is_empty(), "{} ({staves:?}): {:#?}", f.display(), &rep.errors[..rep.errors.len().min(10)]);
            println!(
                "{} {staves:?}: {} parts, {} measures, {} notes, {} short measures, {} KB, {ms:.1} ms",
                f.strip_prefix(&dir).unwrap_or(f).display(),
                rep.parts,
                rep.measures,
                rep.notes,
                rep.short_measures,
                xml.len() / 1024
            );
            if let Some(out) = &scratch
                && staves == Staves::NotationAndTab
            {
                let name = f.strip_prefix(&dir).unwrap_or(f).to_string_lossy().replace(['/', '\\'], "_");
                std::fs::create_dir_all(out).unwrap();
                std::fs::write(out.join(format!("{name}.musicxml")), &xml).unwrap();
            }
        }
    }
    if let Some(out) = &scratch {
        std::fs::write(out.join("effects.musicxml"), export(&effects_song(), &all())).unwrap();
    }
}

/// A 2000-bar, two-track song exports quickly (timed in release builds;
/// the bound here is loose so debug test runs pass too).
#[test]
fn large_song_is_fast() {
    let mut s = guitar(2000);
    let id = s.next_channel_id();
    s.channels.push(Channel::new(id, 33));
    let mut bass = Track::new("Bass", id, &tuning::BASS_4_STANDARD);
    bass.measures = s.tracks[0].measures.clone();
    s.tracks.push(bass);
    for mi in 0..2000 {
        let sixteenth = Duration::new(NoteValue::Sixteenth);
        let beats: Vec<(Duration, &[(u8, u8)])> =
            (0..16).map(|k| (sixteenth, if k % 2 == 0 { &[(1, 3), (2, 5)][..] } else { &[(3, 4)][..] })).collect();
        fill(&mut s, 0, mi, 0, &beats);
        fill(&mut s, 1, mi, 0, &[(q(), &[(4, 0)]), (q(), &[(4, 3)]), (q(), &[(3, 2)]), (q(), &[(3, 0)])]);
    }
    s.tracks[0].lyrics.text = "la ".repeat(20000);
    let t = std::time::Instant::now();
    let xml = export(&s, &all());
    let elapsed = t.elapsed();
    println!("2000 bars, {} notes: {:.1} ms, {:.1} MB", 2000 * 24 + 2000 * 4, elapsed.as_secs_f64() * 1000.0, xml.len() as f64 / 1e6);
    assert!(elapsed.as_secs_f64() < 5.0);
    assert!(check(&xml).errors.is_empty());
}
