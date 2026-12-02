//! GPIF XML tree -> [`Document`] (port of TuxGuitar's `GPXDocumentReader`).
//!
//! The reader auto-detects GP6 vs GP7+ layout per track (`GeneralMidi` vs
//! `MidiConnection`/`Sounds`, track `Properties` vs `Staves/Staff/Properties`)
//! instead of being told the version. Fixes vs TuxGuitar:
//! * A missing attribute (`<Tie/>` without `destination`, a `Property`
//!   without `name`, ...) threw a `NullPointerException`; it now reads as absent.
//! * Chord diagram positions with a negative or out-of-range string index
//!   crashed with `ArrayIndexOutOfBounds`; they are ignored.
//! * GP7 drum notes referencing `InstrumentArticulation` were not mapped at
//!   all; the track's articulation table is now read.
//! * GP7 `<Whammy .../>` attribute form of the whammy bar is supported.
//! * Elements without an `id` are skipped instead of all becoming id 0.

use crate::document::*;
use crate::xml::Element;

pub fn parse_document(root: &Element) -> Document {
    let mut doc = Document::default();
    if let Some(score) = root.child("Score") {
        doc.score = parse_score(score);
    }
    if let Some(master) = root.child("MasterTrack") {
        doc.automations = master.list("Automations", "Automation").map(parse_automation).collect();
    }
    doc.tracks = root.list("Tracks", "Track").enumerate().map(|(i, t)| parse_track(t, i)).collect();
    doc.master_bars = root.list("MasterBars", "MasterBar").map(parse_master_bar).collect();
    for (id, bar) in with_ids(root.list("Bars", "Bar"), parse_bar) {
        doc.bars.entry(id).or_insert(bar);
    }
    for (id, voice) in with_ids(root.list("Voices", "Voice"), parse_voice) {
        doc.voices.entry(id).or_insert(voice);
    }
    for (id, beat) in with_ids(root.list("Beats", "Beat"), parse_beat) {
        doc.beats.entry(id).or_insert(beat);
    }
    for (id, note) in with_ids(root.list("Notes", "Note"), parse_note) {
        doc.notes.entry(id).or_insert(note);
    }
    for (id, rhythm) in with_ids(root.list("Rhythms", "Rhythm"), parse_rhythm) {
        doc.rhythms.entry(id).or_insert(rhythm);
    }
    doc
}

/// Pair each element with its `id` attribute; elements without one are
/// skipped. Duplicate ids keep the first occurrence (TuxGuitar's lookup).
fn with_ids<'a, T: 'a>(
    items: impl Iterator<Item = &'a Element> + 'a,
    parse: impl Fn(&Element) -> T + 'a,
) -> impl Iterator<Item = (i32, T)> + 'a {
    items.filter_map(move |e| Some((attr_int(e, "id")?, parse(e))))
}

// ---------------------------------------------------------------- helpers

/// Integer like Java's `new BigDecimal(s).intValue()`: accepts decimals and
/// truncates them; saturates instead of wrapping.
pub(crate) fn parse_int(s: &str) -> Option<i32> {
    let t = s.trim();
    if let Ok(v) = t.parse::<i64>() {
        return Some(v.clamp(i32::MIN as i64, i32::MAX as i64) as i32);
    }
    parse_float(t).map(|f| f.trunc() as i32)
}

pub(crate) fn parse_float(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|f| f.is_finite())
}

/// Whitespace separated integers; unparsable tokens become `None` so list
/// positions (e.g. bar id per track) stay aligned.
fn int_list(s: &str) -> Vec<Option<i32>> {
    s.split_whitespace().map(parse_int).collect()
}

fn float_list(s: &str) -> Vec<f64> {
    s.split_whitespace().filter_map(parse_float).collect()
}

fn id_list(el: &Element, name: &str) -> Vec<i32> {
    el.child_text(name).map(|s| int_list(&s).into_iter().map(|v| v.unwrap_or(-1)).collect()).unwrap_or_default()
}

fn attr_int(el: &Element, name: &str) -> Option<i32> {
    el.attr(name).and_then(parse_int)
}

fn attr_float(el: &Element, name: &str) -> Option<f64> {
    el.attr(name).and_then(parse_float)
}

fn attr_bool(el: &Element, name: &str) -> bool {
    el.attr(name).is_some_and(|v| v.trim() == "true")
}

fn child_int(el: &Element, name: &str) -> Option<i32> {
    el.child_text(name).as_deref().and_then(parse_int)
}

fn child_float(el: &Element, name: &str) -> Option<f64> {
    el.child_text(name).as_deref().and_then(parse_float)
}

/// Trimmed text of a child, `None` when absent.
fn child_str(el: &Element, name: &str) -> Option<String> {
    el.child_text(name).map(|s| s.trim().to_string())
}

/// Trimmed single-line text (TuxGuitar strips newlines from names).
fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], "").trim().to_string()
}

fn properties(el: &Element) -> impl Iterator<Item = (&str, &Element)> {
    el.list("Properties", "Property").filter_map(|p| Some((p.attr("name")?, p)))
}

fn enabled(prop: &Element) -> bool {
    prop.child("Enable").is_some()
}

// ---------------------------------------------------------------- sections

fn parse_score(el: &Element) -> Score {
    let s = |n: &str| child_str(el, n).unwrap_or_default();
    Score {
        title: s("Title"),
        sub_title: s("SubTitle"),
        artist: s("Artist"),
        album: s("Album"),
        words: s("Words"),
        music: s("Music"),
        words_and_music: s("WordsAndMusic"),
        copyright: s("Copyright"),
        tabber: s("Tabber"),
        instructions: s("Instructions"),
        notices: s("Notices"),
    }
}

fn parse_automation(el: &Element) -> Automation {
    Automation {
        kind: child_str(el, "Type").unwrap_or_default(),
        bar: child_int(el, "Bar").unwrap_or(0),
        position: child_float(el, "Position").unwrap_or(0.0),
        linear: child_str(el, "Linear").is_some_and(|v| v == "true"),
        values: el.child_text("Value").map(|v| float_list(&v)).unwrap_or_default(),
    }
}

fn parse_track(el: &Element, index: usize) -> Track {
    let mut track = Track {
        id: attr_int(el, "id").unwrap_or(index as i32),
        name: el.child_text("Name").map(|n| one_line(&n)).unwrap_or_default(),
        ..Default::default()
    };
    if let Some(c) = el.child_text("Color").map(|c| int_list(&c))
        && c.len() == 3
    {
        track.color = Some([c[0].unwrap_or(0), c[1].unwrap_or(0), c[2].unwrap_or(0)]);
    }

    if let Some(gm) = el.child("GeneralMidi") {
        // Guitar Pro 6
        track.program = child_int(gm, "Program").unwrap_or(0);
        track.primary_channel = child_int(gm, "PrimaryChannel");
        track.secondary_channel = child_int(gm, "SecondaryChannel");
    } else {
        // Guitar Pro 7/8
        if let Some(mc) = el.child("MidiConnection") {
            track.primary_channel = child_int(mc, "PrimaryChannel").filter(|&c| c >= 0);
            track.secondary_channel = child_int(mc, "SecondaryChannel").filter(|&c| c >= 0);
        }
        // TuxGuitar took the *last* sound; the first one is the sound the
        // track starts with (later ones are switched to by automations).
        if let Some(program) = el.list("Sounds", "Sound").filter_map(|s| s.child("MIDI")).find_map(|m| child_int(m, "Program")) {
            track.program = program;
        }
        if let Some(set) = el.child("InstrumentSet") {
            let mentions_drum = |n: &str| child_str(set, n).is_some_and(|v| v.to_lowercase().contains("drum"));
            track.drum_instrument_set = mentions_drum("Name") || mentions_drum("Type");
            track.articulations = set
                .list("Elements", "Element")
                .flat_map(|e| e.list("Articulations", "Articulation"))
                .map(|a| child_int(a, "OutputMidiNumber").unwrap_or(-1))
                .collect();
        }
    }

    let props = el.child("Properties").map(|_| el).or_else(|| el.child("Staves")?.child("Staff"));
    if let Some(props) = props {
        for (name, prop) in properties(props) {
            match name {
                "Tuning" => {
                    track.tuning = prop.child_text("Pitches").map(|p| int_list(&p).into_iter().map(|v| v.unwrap_or(0)).collect());
                }
                "CapoFret" => track.capo = child_int(prop, "Fret").unwrap_or(0),
                "DiagramCollection" | "ChordCollection" => {
                    track.chords.extend(prop.list("Items", "Item").filter_map(parse_chord));
                }
                _ => {}
            }
        }
    }

    track.lyrics = el.list("Lyrics", "Line").find_map(|line| {
        let text = line.child_text("Text")?;
        let text = text.trim();
        (!text.is_empty()).then(|| (child_int(line, "Offset").unwrap_or(0), text.to_string()))
    });
    track
}

fn parse_chord(item: &Element) -> Option<Chord> {
    let diagram = item.child("Diagram")?;
    let string_count = attr_int(diagram, "stringCount").unwrap_or(0).clamp(0, 25) as usize;
    let base_fret = attr_int(diagram, "baseFret").unwrap_or(0);
    let mut chord = Chord {
        id: attr_int(item, "id").unwrap_or(0),
        name: item.attr("name").unwrap_or_default().trim().to_string(),
        string_count,
        base_fret,
        frets: vec![None; string_count],
    };
    let slot = |string: Option<i32>| string.and_then(|s| usize::try_from(s).ok()).filter(|&s| s < string_count);

    // TuxGuitar prefers the "Fingering" positions and falls back to frets.
    let mut found = false;
    for pos in diagram.list("Fingering", "Position") {
        let (Some(finger), Some(mut fret), Some(s)) = (pos.attr("finger"), attr_int(pos, "fret"), slot(attr_int(pos, "string"))) else {
            continue;
        };
        if fret < 0 {
            continue;
        }
        // finger "None" + fret 0 is an absolute open string; other frets
        // are relative to baseFret.
        if fret == 0 && finger == "None" {
            fret = -base_fret;
        }
        chord.frets[s] = Some(fret);
        found = true;
    }
    if !found {
        for f in diagram.children_named("Fret") {
            if let (Some(s), Some(fret)) = (slot(attr_int(f, "string")), attr_int(f, "fret")) {
                chord.frets[s] = Some(fret);
            }
        }
    }
    Some(chord)
}

fn parse_master_bar(el: &Element) -> MasterBar {
    let mut mb = MasterBar { bar_ids: id_list(el, "Bars"), ..Default::default() };
    if let Some(time) = el.child_text("Time") {
        let parts: Vec<Option<i32>> = time.split('/').map(parse_int).collect();
        if let [Some(n), Some(d)] = parts[..] {
            mb.time = Some((n, d));
        }
    }
    if let Some(repeat) = el.child("Repeat") {
        mb.repeat_start = attr_bool(repeat, "start");
        mb.repeat_end = attr_bool(repeat, "end");
        mb.repeat_count = attr_int(repeat, "count");
    }
    if let Some(key) = el.child("Key") {
        mb.key_accidentals = child_int(key, "AccidentalCount");
    }
    mb.triplet_feel = child_str(el, "TripletFeel");
    mb.alternate_endings = el.child_text("AlternateEndings").map(|s| int_list(&s).into_iter().flatten().collect()).unwrap_or_default();
    if let Some(section) = el.child("Section") {
        let text = section.child_text("Text").map(|t| one_line(&t)).unwrap_or_default();
        let letter = section.child_text("Letter").map(|t| one_line(&t)).unwrap_or_default();
        let title = if text.is_empty() { letter } else { text };
        if !title.is_empty() {
            mb.section = Some(title);
        }
    }
    mb
}

fn parse_bar(el: &Element) -> Bar {
    Bar { clef: child_str(el, "Clef"), voice_ids: id_list(el, "Voices"), simile: child_str(el, "SimileMark") }
}

fn parse_voice(el: &Element) -> Voice {
    Voice { beat_ids: id_list(el, "Beats") }
}

fn set_curve_value(curve: &mut Curve, suffix: &str, value: Option<f64>) -> bool {
    let slot = match suffix {
        "OriginValue" => &mut curve.origin_value,
        "MiddleValue" => &mut curve.middle_value,
        "DestinationValue" => &mut curve.destination_value,
        "OriginOffset" => &mut curve.origin_offset,
        "MiddleOffset1" => &mut curve.middle_offset1,
        "MiddleOffset2" => &mut curve.middle_offset2,
        "DestinationOffset" => &mut curve.destination_offset,
        _ => return false,
    };
    *slot = value;
    true
}

fn parse_beat(el: &Element) -> Beat {
    let mut beat = Beat {
        rhythm_id: el.child("Rhythm").and_then(|r| attr_int(r, "ref")),
        note_ids: id_list(el, "Notes"),
        dynamic: child_str(el, "Dynamic"),
        text: child_str(el, "FreeText").filter(|t| !t.is_empty()),
        chord_id: child_int(el, "Chord"),
        fadding: child_str(el, "Fadding"),
        grace_notes: child_str(el, "GraceNotes"),
        ..Default::default()
    };
    if let Some(t) = el.child_text("Tremolo") {
        let parts: Vec<Option<i32>> = t.split('/').map(parse_int).collect();
        if let [Some(n), Some(d)] = parts[..] {
            beat.tremolo = Some((n, d));
        }
    }
    if let Some(w) = el.child("Whammy") {
        beat.whammy.enabled = true;
        for (attr, suffix) in [
            ("originValue", "OriginValue"),
            ("middleValue", "MiddleValue"),
            ("destinationValue", "DestinationValue"),
            ("originOffset", "OriginOffset"),
            ("middleOffset1", "MiddleOffset1"),
            ("middleOffset2", "MiddleOffset2"),
            ("destinationOffset", "DestinationOffset"),
        ] {
            set_curve_value(&mut beat.whammy, suffix, attr_float(w, attr));
        }
    }
    for (name, prop) in properties(el) {
        match name {
            "PickStroke" => beat.pick_stroke = child_str(prop, "Direction"),
            "Brush" => beat.brush = child_str(prop, "Direction"),
            "Slapped" => beat.slapped = enabled(prop),
            "Popped" => beat.popped = enabled(prop),
            "WhammyBar" => beat.whammy.enabled = enabled(prop),
            _ => {
                if let Some(suffix) = name.strip_prefix("WhammyBar") {
                    set_curve_value(&mut beat.whammy, suffix, child_float(prop, "Float"));
                }
            }
        }
    }
    beat
}

/// XProperty id holding the trill speed.
const XPROPERTY_TRILL_DURATION: &str = "688062467";

fn parse_note(el: &Element) -> Note {
    let mut note = Note {
        tie_destination: el.child("Tie").is_some_and(|t| attr_bool(t, "destination")),
        ghost: child_str(el, "AntiAccent").is_some_and(|a| a == "Normal"),
        accent: child_int(el, "Accent").unwrap_or(0),
        trill: child_int(el, "Trill").unwrap_or(0),
        let_ring: el.child("LetRing").is_some(),
        vibrato: el.child("Vibrato").is_some(),
        articulation: child_int(el, "InstrumentArticulation"),
        ..Default::default()
    };
    for (name, prop) in properties(el) {
        match name {
            "String" => note.string = child_int(prop, "String"),
            "Fret" => note.fret = child_int(prop, "Fret"),
            "Midi" => note.midi = child_int(prop, "Number"),
            "Tone" => note.tone = child_int(prop, "Step"),
            "Octave" => note.octave = child_int(prop, "Number"),
            "Element" => note.element = child_int(prop, "Element"),
            "Variation" => note.variation = child_int(prop, "Variation"),
            "Muted" => note.muted = enabled(prop),
            "PalmMuted" => note.palm_muted = enabled(prop),
            "Slide" => note.slide_flags = Some(child_int(prop, "Flags").unwrap_or(0)),
            "Tapped" => note.tapped = enabled(prop),
            "Bended" => note.bend.enabled = enabled(prop),
            "HopoOrigin" => note.hopo_origin = true,
            "HarmonicFret" => note.harmonic_fret = child_float(prop, "HFret"),
            "HarmonicType" => note.harmonic_type = child_str(prop, "HType"),
            _ => {
                if let Some(suffix) = name.strip_prefix("Bend") {
                    set_curve_value(&mut note.bend, suffix, child_float(prop, "Float"));
                }
            }
        }
    }
    for xp in el.list("XProperties", "XProperty") {
        if xp.attr("id") == Some(XPROPERTY_TRILL_DURATION) {
            note.trill_duration = child_int(xp, "Int").unwrap_or(0);
        }
    }
    note
}

fn parse_rhythm(el: &Element) -> Rhythm {
    let tuplet = el.child("PrimaryTuplet");
    Rhythm {
        note_value: child_str(el, "NoteValue").unwrap_or_else(|| "Quarter".into()),
        tuplet_num: tuplet.and_then(|t| attr_int(t, "num")).unwrap_or(1),
        tuplet_den: tuplet.and_then(|t| attr_int(t, "den")).unwrap_or(1),
        dots: el.child("AugmentationDot").and_then(|d| attr_int(d, "count")).unwrap_or(0),
    }
}
