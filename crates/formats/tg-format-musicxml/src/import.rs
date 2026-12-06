//! MusicXML import: uncompressed `.musicxml` and compressed `.mxl`.
//!
//! Partwise scores only. A part that carries string/fret (our own exporter
//! writes every fretted note twice, once on the notation staff and once on
//! the tab staff) keeps the tab copy and drops the notation duplicate.
//! Notes that only have a pitch are fretted onto the nearest playable
//! string. Drum notes land on a percussion track with the GM key stored as
//! the fret, the same way the editor writes them.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use quick_xml::events::Event;
use quick_xml::name::QName;
use tg_model::drums;
use tg_model::*;

const MAX_DEPTH: usize = 64;
const MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("not a MusicXML file")]
    NotMusicXml,
    #[error("timewise MusicXML is not supported; save it as partwise")]
    Timewise,
    #[error("{0}")]
    Xml(String),
    #[error("MusicXML file has no parts")]
    Empty,
    #[error("cannot read the compressed MusicXML package: {0}")]
    Zip(String),
}

/// Uncompressed MusicXML: `score-partwise` or `score-timewise` near the start.
/// A zip (`.mxl`, `.gp`) is not matched here.
pub fn is_musicxml(bytes: &[u8]) -> bool {
    if bytes.starts_with(b"PK") {
        return false;
    }
    let n = bytes.len().min(2048);
    let text = String::from_utf8_lossy(&bytes[..n]);
    let text = text.trim_start_matches('\u{feff}');
    text.contains("score-partwise") || text.contains("score-timewise")
}

/// A compressed MusicXML package: a zip whose `META-INF/container.xml`
/// names the score. Guitar Pro files are zips too, and do not have that entry.
pub fn is_mxl(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"PK") {
        return false;
    }
    let Ok(archive) = zip::ZipArchive::new(Cursor::new(bytes)) else { return false };
    archive.index_for_name("META-INF/container.xml").is_some()
}

/// Read a `.musicxml` or `.mxl` document into a song.
pub fn import(bytes: &[u8]) -> Result<Song, ImportError> {
    let owned;
    let xml: &[u8] = if is_mxl(bytes) {
        owned = unpack(bytes)?;
        &owned
    } else {
        bytes
    };
    if xml.len() > MAX_BYTES {
        return Err(ImportError::Xml(format!("file is larger than {MAX_BYTES} bytes")));
    }
    let root = parse_xml(xml)?;
    if find(&root, "score-partwise").is_none() {
        if find(&root, "score-timewise").is_some() {
            return Err(ImportError::Timewise);
        }
        return Err(ImportError::NotMusicXml);
    }
    let parts = read_parts(&root)?;
    if parts.is_empty() {
        return Err(ImportError::Empty);
    }
    Ok(build(parts))
}

fn unpack(bytes: &[u8]) -> Result<Vec<u8>, ImportError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| ImportError::Zip(e.to_string()))?;
    let container = read_zip_file(&mut archive, "META-INF/container.xml")?;
    let text = String::from_utf8_lossy(&container);
    let path = rootfile_path(&text).ok_or_else(|| ImportError::Zip("container.xml has no rootfile".into()))?;
    read_zip_file(&mut archive, &path)
}

fn read_zip_file(archive: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<Vec<u8>, ImportError> {
    let index = archive.index_for_name(name).ok_or_else(|| ImportError::Zip(format!("missing {name}")))?;
    let file = archive.by_index(index).map_err(|e| ImportError::Zip(e.to_string()))?;
    if file.size() > MAX_BYTES as u64 {
        return Err(ImportError::Xml(format!("{name} is larger than {MAX_BYTES} bytes")));
    }
    let mut out = Vec::new();
    file.take(MAX_BYTES as u64).read_to_end(&mut out).map_err(|e| ImportError::Zip(e.to_string()))?;
    Ok(out)
}

fn rootfile_path(container: &str) -> Option<String> {
    for key in ["full-path=\"", "full-path='"] {
        let Some(i) = container.find(key) else { continue };
        let rest = &container[i + key.len()..];
        let end = rest.find(if key.ends_with('"') { '"' } else { '\'' })?;
        let path = &rest[..end];
        if !path.is_empty() {
            return Some(path.to_string());
        }
    }
    None
}

// ---------------------------------------------------------------- XML DOM

struct El {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<El>,
    text: String,
}

impl El {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn child(&self, name: &str) -> Option<&El> {
        self.children.iter().find(|c| c.name == name)
    }

    fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a El> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    fn child_text(&self, name: &str) -> Option<String> {
        self.child(name).map(|c| c.text_content())
    }

    fn text_content(&self) -> String {
        let mut s = String::new();
        collect_text(self, &mut s);
        s.trim().to_string()
    }

    fn descendants<'a>(&'a self, name: &'a str) -> Vec<&'a El> {
        let mut out = Vec::new();
        walk_named(self, name, &mut out);
        out
    }
}

fn collect_text(el: &El, out: &mut String) {
    out.push_str(el.text.trim());
    for c in &el.children {
        collect_text(c, out);
    }
}

fn walk_named<'a>(el: &'a El, name: &str, out: &mut Vec<&'a El>) {
    if el.name == name {
        out.push(el);
    }
    for c in &el.children {
        walk_named(c, name, out);
    }
}

fn find<'a>(el: &'a El, name: &str) -> Option<&'a El> {
    if el.name == name {
        return Some(el);
    }
    el.children.iter().find_map(|c| find(c, name))
}

fn local(q: QName<'_>) -> String {
    let s = q.as_ref();
    s.rsplit(':').next().unwrap_or(s).to_string()
}

fn parse_xml(bytes: &[u8]) -> Result<El, ImportError> {
    let xml = String::from_utf8_lossy(bytes);
    let xml = xml.trim_start_matches('\u{feff}');
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut stack: Vec<El> = Vec::new();
    let mut root: Option<El> = None;
    loop {
        let pos = reader.buffer_position();
        let event = reader.read_event().map_err(|e| ImportError::Xml(format!("{e} at byte {pos}")))?;
        match event {
            Event::Start(e) => {
                if stack.len() >= MAX_DEPTH {
                    return Err(ImportError::Xml("elements nested too deeply".into()));
                }
                stack.push(element_from(&e));
            }
            Event::Empty(e) => {
                let el = element_from(&e);
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None if root.is_none() => root = Some(el),
                    None => return Err(ImportError::Xml("content after the root element".into())),
                }
            }
            Event::End(_) => {
                let Some(el) = stack.pop() else { return Err(ImportError::Xml("unmatched end tag".into())) };
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None => root = Some(el),
                }
            }
            Event::Text(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.xml10_content());
                }
            }
            Event::CData(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.xml10_content());
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(ImportError::Xml("unexpected end of document".into()));
    }
    root.ok_or_else(|| ImportError::Xml("no root element".into()))
}

fn element_from(e: &quick_xml::events::BytesStart<'_>) -> El {
    let mut attrs = Vec::new();
    for attr in e.attributes().flatten() {
        if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
            attrs.push((local(attr.key), v.into_owned()));
        }
    }
    El { name: local(e.name()), attrs, children: Vec::new(), text: String::new() }
}

// --------------------------------------------------------------- document

struct MxPart {
    name: String,
    program: u8,
    percussion: bool,
    /// MIDI of each string, line 1 (lowest) last, so index 0 is string 1.
    tuning: Vec<u8>,
    capo: i8,
    clef: Clef,
    instruments: BTreeMap<String, u8>,
    measures: Vec<MxMeasure>,
}

struct MxMeasure {
    time: Option<TimeSignature>,
    tempo: Option<f32>,
    key: Option<i8>,
    clef: Option<Clef>,
    percussion_clef: bool,
    repeat_open: bool,
    repeat_close: u8,
    ending: u16,
    events: Vec<MxEvent>,
    chords: Vec<(Tick, String)>,
    /// Syllables in file order. Notation-staff lyrics win over a tab copy.
    lyric_text: String,
}

struct MxEvent {
    start: Tick,
    dur: Tick,
    voice: usize,
    pitch: Option<i32>,
    string: Option<u8>,
    fret: Option<u8>,
    tied: bool,
    drum: Option<u8>,
    lyric: Option<String>,
}

fn read_parts(root: &El) -> Result<Vec<MxPart>, ImportError> {
    let Some(score) = find(root, "score-partwise") else { return Err(ImportError::NotMusicXml) };
    let metas = score.child("part-list").map(read_part_list).unwrap_or_default();
    let mut parts = Vec::new();
    for part in score.children_named("part") {
        let id = part.attr("id").unwrap_or("");
        let meta = metas.iter().find(|m| m.id == id);
        let mut mx = MxPart {
            name: meta.map(|m| m.name.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| format!("Track {}", parts.len() + 1)),
            program: meta.map(|m| m.program).unwrap_or(24),
            percussion: meta.is_some_and(|m| m.percussion),
            tuning: Vec::new(),
            capo: 0,
            clef: Clef::Treble,
            instruments: meta.map(|m| m.instruments.clone()).unwrap_or_default(),
            measures: Vec::new(),
        };
        let mut divisions: i64 = 1;
        for measure in part.children_named("measure") {
            if mx.measures.len() > 8000 {
                return Err(ImportError::Xml("too many measures".into()));
            }
            let parsed = read_measure(measure, &mx.instruments, &mut divisions);
            if parsed.measure.percussion_clef {
                mx.percussion = true;
            }
            if mx.tuning.is_empty() && !parsed.tuning.is_empty() {
                mx.tuning = parsed.tuning;
            }
            if mx.capo == 0 && parsed.capo > 0 {
                mx.capo = parsed.capo;
            }
            if let Some(c) = parsed.measure.clef {
                mx.clef = c;
            }
            mx.measures.push(parsed.measure);
        }
        let any_tab = mx.measures.iter().any(|m| m.events.iter().any(|e| e.string.is_some() && e.fret.is_some()));
        if any_tab {
            for m in &mut mx.measures {
                m.events.retain(|e| (e.string.is_some() && e.fret.is_some()) || e.drum.is_some());
            }
        }
        parts.push(mx);
    }
    Ok(parts)
}

struct Meta {
    id: String,
    name: String,
    program: u8,
    percussion: bool,
    instruments: BTreeMap<String, u8>,
}

fn read_part_list(list: &El) -> Vec<Meta> {
    let mut out = Vec::new();
    for part in list.children_named("score-part") {
        let mut meta = Meta {
            id: part.attr("id").unwrap_or("").to_string(),
            name: part.child_text("part-name").unwrap_or_default(),
            program: 24,
            percussion: false,
            instruments: BTreeMap::new(),
        };
        for inst in part.descendants("midi-instrument") {
            let id = inst.attr("id").unwrap_or("").to_string();
            if let Some(raw) = inst.child_text("midi-unpitched").and_then(|s| s.parse::<i32>().ok()) {
                let key = (raw - 1).clamp(0, 127) as u8;
                if !id.is_empty() {
                    meta.instruments.insert(id, key);
                }
                meta.percussion = true;
            }
            if let Some(program) = inst.child_text("midi-program").and_then(|s| s.parse::<i32>().ok()) {
                meta.program = (program - 1).clamp(0, 127) as u8;
            }
            if inst.child_text("midi-channel").and_then(|s| s.parse::<u8>().ok()) == Some(10) {
                meta.percussion = true;
            }
        }
        out.push(meta);
    }
    out
}

struct ParsedMeasure {
    measure: MxMeasure,
    tuning: Vec<u8>,
    capo: i8,
}

fn read_measure(el: &El, instruments: &BTreeMap<String, u8>, divisions: &mut i64) -> ParsedMeasure {
    let mut measure = MxMeasure {
        time: None,
        tempo: None,
        key: None,
        clef: None,
        percussion_clef: false,
        repeat_open: false,
        repeat_close: 0,
        ending: 0,
        events: Vec::new(),
        chords: Vec::new(),
        lyric_text: String::new(),
    };
    let mut tuning = Vec::new();
    let mut capo = 0i8;
    let mut cursor: Tick = 0;
    let mut last_start: Tick = 0;
    for child in &el.children {
        match child.name.as_str() {
            "attributes" => {
                if let Some(d) = child.child_text("divisions").and_then(|s| s.parse::<i64>().ok())
                    && d > 0
                {
                    *divisions = d;
                }
                if let Some(time) = child.child("time") {
                    let beats = time.child_text("beats").and_then(|s| s.parse().ok()).unwrap_or(4u8).max(1);
                    let beat = time.child_text("beat-type").and_then(|s| s.parse().ok()).unwrap_or(4u32);
                    let denom = NoteValue::from_denominator(beat).unwrap_or(NoteValue::Quarter);
                    measure.time = Some(TimeSignature::new(beats, denom));
                }
                if let Some(fifths) = child.child("key").and_then(|k| k.child_text("fifths")).and_then(|s| s.parse::<i32>().ok()) {
                    measure.key = Some(fifths.clamp(-7, 7) as i8);
                }
                if let Some(clef) = child.child("clef") {
                    let sign = clef.child_text("sign").unwrap_or_default();
                    let line = clef.child_text("line").and_then(|s| s.parse::<u8>().ok());
                    match sign.as_str() {
                        "percussion" => measure.percussion_clef = true,
                        "F" => measure.clef = Some(Clef::Bass),
                        "C" if line == Some(4) => measure.clef = Some(Clef::Tenor),
                        "C" => measure.clef = Some(Clef::Alto),
                        "G" => measure.clef = Some(Clef::Treble),
                        _ => {}
                    }
                }
                let (found, found_capo) = staff_setup(child);
                if tuning.is_empty() && !found.is_empty() {
                    tuning = found;
                }
                if found_capo > 0 {
                    capo = found_capo;
                }
            }
            "note" => {
                if let Some(ev) = read_note(child, instruments, *divisions, cursor, last_start) {
                    let advance = !ev.chord;
                    let start = ev.start;
                    if advance {
                        cursor = start + ev.event.dur;
                        last_start = start;
                    }
                    if !ev.skip {
                        measure.events.push(ev.event);
                    }
                }
            }
            "backup" => {
                let ticks = child.child_text("duration").and_then(|s| s.parse().ok()).map(|d| div_to_ticks(d, *divisions)).unwrap_or(0);
                cursor = (cursor - ticks).max(0);
            }
            "forward" => {
                let ticks = child.child_text("duration").and_then(|s| s.parse().ok()).map(|d| div_to_ticks(d, *divisions)).unwrap_or(0);
                cursor += ticks;
            }
            "harmony" => {
                if let Some(name) = harmony_name(child) {
                    measure.chords.push((cursor, name));
                }
            }
            "direction" => {
                if measure.tempo.is_none()
                    && let Some(bpm) = tempo_of(child)
                {
                    measure.tempo = Some(bpm);
                }
            }
            "barline" => read_barline(child, &mut measure),
            _ => {}
        }
    }
    measure.lyric_text = lyric_text(&measure.events);
    ParsedMeasure { measure, tuning, capo }
}

struct ReadNote {
    event: MxEvent,
    chord: bool,
    skip: bool,
    start: Tick,
}

fn read_note(el: &El, instruments: &BTreeMap<String, u8>, divisions: i64, cursor: Tick, last_start: Tick) -> Option<ReadNote> {
    let grace = el.child("grace").is_some() || el.child("cue").is_some();
    let chord = el.child("chord").is_some();
    let rest = el.child("rest").is_some();
    let start = if chord { last_start } else { cursor };
    if grace {
        return Some(ReadNote {
            event: MxEvent { start, dur: 0, voice: 0, pitch: None, string: None, fret: None, tied: false, drum: None, lyric: None },
            chord,
            skip: true,
            start,
        });
    }
    let dur_div = el.child_text("duration").and_then(|s| s.parse::<i64>().ok());
    let dots = el.children_named("dot").count() as u8;
    let actual = el.child("time-modification").and_then(|t| t.child_text("actual-notes")).and_then(|s| s.parse().ok());
    let normal = el.child("time-modification").and_then(|t| t.child_text("normal-notes")).and_then(|s| s.parse().ok());
    let typed = el.child_text("type").and_then(|name| type_duration(&name, dots, actual, normal));
    let dur = if let Some(d) = dur_div { div_to_ticks(d, divisions).max(0) } else { typed.map(|d| d.ticks()).unwrap_or(0) };
    let voice = voice_index(&el.child_text("voice").unwrap_or_else(|| "1".into()));
    let pitch = el.child("pitch").and_then(pitch_of_el);
    let (string, fret) = technical(el);
    let tied = el.children_named("tie").any(|t| t.attr("type") == Some("stop"))
        || el.descendants("tied").iter().any(|t| t.attr("type") == Some("stop"));
    let inst = el.child("instrument").and_then(|i| i.attr("id")).unwrap_or("");
    let mut drum = instruments.get(inst).copied().or_else(|| key_from_instrument_id(inst));
    if drum.is_none()
        && let Some(unpitched) = el.child("unpitched").and_then(pitch_of_el)
    {
        drum = drums::key_at(unpitched);
    }
    let lyric = lyric_fragment(el);
    let skip = rest || (pitch.is_none() && string.is_none() && drum.is_none());
    Some(ReadNote { event: MxEvent { start, dur, voice, pitch, string, fret, tied, drum, lyric }, chord, skip, start })
}

fn technical(el: &El) -> (Option<u8>, Option<u8>) {
    let Some(tech) = el.descendants("technical").into_iter().next() else { return (None, None) };
    let string = tech.child_text("string").and_then(|s| s.parse().ok());
    let fret = tech.child_text("fret").and_then(|s| s.parse().ok());
    (string, fret)
}

fn lyric_text(events: &[MxEvent]) -> String {
    let notation: String = events.iter().filter(|e| e.string.is_none()).filter_map(|e| e.lyric.clone()).collect();
    if !notation.is_empty() {
        return notation;
    }
    events.iter().filter_map(|e| e.lyric.clone()).collect()
}

fn lyric_fragment(el: &El) -> Option<String> {
    let lyric = el.child("lyric")?;
    let text = lyric.child_text("text").unwrap_or_default();
    if text.is_empty() {
        return None;
    }
    let syllabic = lyric.child_text("syllabic").unwrap_or_else(|| "single".into());
    let piece = match syllabic.as_str() {
        "begin" | "middle" => format!("{text}-"),
        _ => format!("{text} "),
    };
    Some(piece)
}

fn staff_setup(attrs: &El) -> (Vec<u8>, i8) {
    let mut lines: Vec<(i32, u8)> = Vec::new();
    let mut capo = 0i8;
    for details in attrs.descendants("staff-details") {
        for tuning in details.children_named("staff-tuning") {
            let line = tuning.attr("line").and_then(|s| s.parse().ok()).unwrap_or(0);
            if let Some(midi) = pitch_of_named(tuning, "tuning-step", "tuning-alter", "tuning-octave") {
                lines.push((line, midi.clamp(0, 127) as u8));
            }
        }
        if let Some(c) = details.child_text("capo").and_then(|s| s.parse::<i16>().ok())
            && (0..=24).contains(&c)
        {
            capo = c as i8;
        }
    }
    // Line 1 is the lowest string. String 1 in the model is the highest.
    lines.sort_by_key(|(line, _)| -line);
    lines.dedup_by_key(|(line, _)| *line);
    (lines.into_iter().map(|(_, midi)| midi).collect(), capo)
}

fn read_barline(el: &El, measure: &mut MxMeasure) {
    if let Some(rep) = el.child("repeat") {
        let times: u16 = rep.attr("times").and_then(|s| s.parse().ok()).unwrap_or(2);
        match rep.attr("direction").unwrap_or("") {
            "forward" => measure.repeat_open = true,
            "backward" => measure.repeat_close = times.saturating_sub(1).min(255) as u8,
            _ => {}
        }
    }
    if let Some(ending) = el.child("ending") {
        let number = ending.attr("number").unwrap_or("");
        for part in number.split(',') {
            if let Ok(n) = part.trim().parse::<u32>()
                && (1..=16).contains(&n)
            {
                measure.ending |= 1 << (n - 1);
            }
        }
    }
}

fn tempo_of(el: &El) -> Option<f32> {
    if el.name == "sound"
        && let Some(t) = el.attr("tempo").and_then(|s| s.parse::<f32>().ok())
        && t > 0.0
    {
        return Some(t);
    }
    if el.name == "metronome" {
        let per = el.child_text("per-minute").and_then(|s| s.parse::<f32>().ok()).filter(|n| *n > 0.0)?;
        let unit = el.child_text("beat-unit").unwrap_or_else(|| "quarter".into());
        let quarters = match unit.as_str() {
            "whole" => 4.0,
            "half" => 2.0,
            "eighth" => 0.5,
            "16th" => 0.25,
            _ => 1.0,
        };
        let dotted = if el.child("beat-unit-dot").is_some() { 1.5 } else { 1.0 };
        return Some(per * quarters * dotted);
    }
    el.children.iter().find_map(tempo_of)
}

fn harmony_name(el: &El) -> Option<String> {
    let root = el.child("root")?;
    let step = root.child_text("root-step")?;
    if step.is_empty() {
        return None;
    }
    let alter: i32 = root.child_text("root-alter").and_then(|s| s.parse().ok()).unwrap_or(0);
    let accidental = match alter {
        -2 => "bb",
        -1 => "b",
        1 => "#",
        2 => "##",
        _ => "",
    };
    let kind = el.child_text("kind").unwrap_or_default();
    Some(format!("{step}{accidental}{}", kind_suffix(kind.trim())))
}

fn kind_suffix(kind: &str) -> &'static str {
    match kind {
        "minor" => "m",
        "major" | "" => "",
        "dominant" | "dominant-seventh" => "7",
        "minor-seventh" => "m7",
        "major-seventh" => "maj7",
        "suspended-fourth" => "sus4",
        "suspended-second" => "sus2",
        "diminished" => "dim",
        "augmented" => "aug",
        "power" => "5",
        "minor-sixth" => "m6",
        "major-sixth" => "6",
        "minor-ninth" => "m9",
        "major-ninth" => "maj9",
        _ => "",
    }
}

fn pitch_of_el(el: &El) -> Option<i32> {
    if el.child("display-step").is_some() {
        return pitch_of_named(el, "display-step", "display-alter", "display-octave");
    }
    pitch_of_named(el, "step", "alter", "octave")
}

fn pitch_of_named(el: &El, step: &str, alter: &str, octave: &str) -> Option<i32> {
    let semi = step_semi(&el.child_text(step)?)?;
    let alt: i32 = el.child_text(alter).and_then(|s| s.parse().ok()).unwrap_or(0);
    let oct: i32 = el.child_text(octave)?.parse().ok()?;
    Some((oct + 1) * 12 + semi + alt)
}

fn step_semi(step: &str) -> Option<i32> {
    Some(match step {
        "C" => 0,
        "D" => 2,
        "E" => 4,
        "F" => 5,
        "G" => 7,
        "A" => 9,
        "B" => 11,
        _ => return None,
    })
}

fn key_from_instrument_id(id: &str) -> Option<u8> {
    let (head, tail) = id.rsplit_once("-I")?;
    if head.is_empty() {
        return None;
    }
    tail.parse().ok()
}

fn voice_index(voice: &str) -> usize {
    let n: usize = voice.trim().parse().unwrap_or(1);
    let idx = if n >= 5 { n - 5 } else { n.saturating_sub(1) };
    idx.min(1)
}

fn div_to_ticks(duration: i64, divisions: i64) -> Tick {
    if divisions <= 0 || duration <= 0 {
        return 0;
    }
    (duration * QUARTER + divisions / 2) / divisions
}

fn type_duration(name: &str, dots: u8, actual: Option<u8>, normal: Option<u8>) -> Option<Duration> {
    let value = match name {
        "breve" | "whole" => NoteValue::Whole,
        "half" => NoteValue::Half,
        "quarter" => NoteValue::Quarter,
        "eighth" => NoteValue::Eighth,
        "16th" => NoteValue::Sixteenth,
        "32nd" => NoteValue::ThirtySecond,
        "64th" | "128th" => NoteValue::SixtyFourth,
        _ => return None,
    };
    let division = match (actual, normal) {
        (Some(a), Some(n)) => Division::sanitized(a.max(1), n.max(1)),
        _ => Division::NORMAL,
    };
    Some(Duration { value, dotted: dots == 1, double_dotted: dots >= 2, division })
}

fn duration_for(ticks: Tick) -> Duration {
    if ticks <= 0 {
        return Duration::new(NoteValue::Quarter);
    }
    Duration::from_ticks(ticks).unwrap_or_else(|| Duration::split(ticks).into_iter().next().unwrap_or(Duration::new(NoteValue::Quarter)))
}

// ------------------------------------------------------------------- song

fn build(mut parts: Vec<MxPart>) -> Song {
    let nmeas = parts.iter().map(|p| p.measures.len()).max().unwrap_or(0).max(1);
    let mut song = Song::empty();
    let mut time = TimeSignature::default();
    let mut tempo = Tempo::default();
    for i in 0..nmeas {
        if let Some(t) = parts.first().and_then(|p| p.measures.get(i)).and_then(|m| m.time) {
            time = t;
        }
        let mut header = MeasureHeader { time_signature: time, tempo, ..Default::default() };
        if let Some(m) = parts.first().and_then(|p| p.measures.get(i)) {
            header.repeat_open = m.repeat_open;
            header.repeat_close = m.repeat_close;
            header.repeat_alternative = m.ending;
        }
        if let Some(bpm) = parts.iter().find_map(|p| p.measures.get(i).and_then(|m| m.tempo)) {
            header.tempo = Tempo::quarter(bpm);
            tempo = header.tempo;
        }
        song.headers.push(header);
    }
    song.update_starts();

    for part in &mut parts {
        let id = song.next_channel_id();
        if part.percussion {
            song.channels.push(Channel::percussion(id));
        } else {
            song.channels.push(Channel::new(id, part.program));
        }
        let tuning = if part.percussion {
            tuning::DRUMS.to_vec()
        } else if !part.tuning.is_empty() {
            part.tuning.clone()
        } else {
            choose_tuning(part)
        };
        let mut track = Track::new(&part.name, id, &tuning);
        track.offset = part.capo;
        let mut clef = if part.percussion { Clef::Treble } else { part.clef };
        let mut key = 0i8;
        for (i, header) in song.headers.iter().enumerate() {
            if let Some(m) = part.measures.get(i) {
                if let Some(c) = m.clef
                    && !part.percussion
                {
                    clef = c;
                }
                if let Some(k) = m.key {
                    key = k;
                }
            }
            let mut measure = Measure { clef, key_signature: key, ..Default::default() };
            let origin = header.start;
            let length = header.length();
            if let Some(mx) = part.measures.get(i) {
                place_events(&track, &mut measure, origin, &mx.events);
                fill_gaps(&mut measure, origin, length);
                for (at, name) in &mx.chords {
                    let tick = origin + *at;
                    let idx = measure.beats.iter().position(|b| b.start == tick).or_else(|| measure.beat_index_covering(tick));
                    if let Some(idx) = idx {
                        measure.beats[idx].chord =
                            Some(Chord { name: name.clone(), first_fret: 1, strings: vec![None; track.strings.len()] });
                    }
                }
                let text = &mx.lyric_text;
                if !text.is_empty() {
                    track.lyrics.text.push_str(text);
                }
            } else {
                fill_gaps(&mut measure, origin, length);
            }
            track.measures.push(measure);
        }
        if !track.lyrics.text.is_empty() {
            track.lyrics.from = 1;
            track.lyrics.text = track.lyrics.text.trim().to_string();
        }
        song.tracks.push(track);
    }
    song.normalize();
    song
}

struct Draft {
    string: u8,
    fret: u8,
    tied: bool,
    dur: Tick,
}

fn place_events(track: &Track, measure: &mut Measure, origin: Tick, events: &[MxEvent]) {
    let mut groups: BTreeMap<Tick, [Vec<Draft>; 2]> = BTreeMap::new();
    for ev in events {
        if ev.start < 0 {
            continue;
        }
        let voice = &mut groups.entry(ev.start).or_default()[ev.voice];
        let occupied: Vec<u8> = voice.iter().map(|d| d.string).collect();
        let placed = if let (Some(string), Some(fret)) = (ev.string, ev.fret) {
            Some((string, fret))
        } else if let Some(key) = ev.drum {
            drums::free_string(key, track.strings.len() as u8, &occupied).map(|s| (s, key))
        } else if track.strings.iter().all(|s| s.value == 0)
            && let Some(key) = ev.pitch.and_then(drums::key_at)
        {
            drums::free_string(key, track.strings.len() as u8, &occupied).map(|s| (s, key))
        } else if let Some(pitch) = ev.pitch {
            track.position_for_pitch(pitch, 1, &occupied)
        } else {
            None
        };
        let Some((string, fret)) = placed else { continue };
        if voice.iter().any(|d| d.string == string) {
            continue;
        }
        voice.push(Draft { string, fret, tied: ev.tied, dur: ev.dur.max(1) });
    }
    for (start, voices) in groups {
        let mut beat = Beat::new(origin + start);
        for (vi, drafts) in voices.iter().enumerate() {
            if drafts.is_empty() {
                continue;
            }
            let dur = drafts.iter().map(|d| d.dur).max().unwrap_or(QUARTER);
            beat.voices[vi].empty = false;
            beat.voices[vi].duration = duration_for(dur);
            for d in drafts {
                let mut note = Note::new(d.string, d.fret);
                note.tied = d.tied;
                beat.voices[vi].notes.push(note);
            }
        }
        if beat.voices.iter().any(|v| !v.empty) {
            measure.beats.push(beat);
        }
    }
    measure.sort_beats();
}

fn fill_gaps(measure: &mut Measure, origin: Tick, length: Tick) {
    let end = origin + length;
    let mut spans: Vec<(Tick, Tick)> = measure
        .beats
        .iter()
        .filter_map(|b| {
            let dur = b.voices.iter().filter(|v| !v.empty).map(|v| v.duration.ticks()).max()?;
            Some((b.start, dur.max(1)))
        })
        .collect();
    spans.sort_by_key(|(s, _)| *s);
    let mut pos = origin;
    let mut rests = Vec::new();
    for (start, dur) in spans {
        if start > pos {
            push_rests(&mut rests, pos, start - pos);
        }
        pos = pos.max(start + dur);
    }
    if pos < end {
        push_rests(&mut rests, pos, end - pos);
    }
    measure.beats.extend(rests);
    measure.sort_beats();
}

fn push_rests(out: &mut Vec<Beat>, mut pos: Tick, mut length: Tick) {
    for d in Duration::split(length) {
        let ticks = d.ticks();
        if ticks <= 0 || length <= 0 {
            break;
        }
        out.push(Beat::rest(pos, d));
        pos += ticks;
        length -= ticks;
    }
}

fn choose_tuning(part: &MxPart) -> Vec<u8> {
    let mut lo = i32::MAX;
    let mut hi = i32::MIN;
    for m in &part.measures {
        for e in &m.events {
            if let Some(p) = e.pitch {
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
    }
    if lo > hi {
        return tuning::GUITAR_STANDARD.to_vec();
    }
    const MAX_FRET: i32 = 24;
    const PRIORITY: [&[u8]; 5] =
        [&tuning::GUITAR_STANDARD, &tuning::GUITAR_DROP_D, &tuning::GUITAR_7_STRING, &tuning::BASS_4_STANDARD, &tuning::BASS_5_STANDARD];
    for t in PRIORITY {
        let lowest = t.iter().copied().min().unwrap_or(0) as i32;
        let highest = t.iter().copied().max().unwrap_or(0) as i32;
        if lo >= lowest && hi - MAX_FRET <= highest {
            return t.to_vec();
        }
    }
    let needed = (hi - MAX_FRET - lo).max(0);
    let mut count = 6i32;
    let mut spacing = (needed + count - 2) / (count - 1).max(1);
    if spacing > 5 {
        count = 7;
        spacing = (needed + count - 2) / (count - 1).max(1);
    }
    let spacing = spacing.max(5);
    (0..count).rev().map(|i| (lo + spacing * i).clamp(0, 127) as u8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_keeps_a_fret_and_a_drum() {
        let mut song = Song::new_default();
        song.set_note(BeatRef { track: 0, measure: 0, beat: 0 }, 0, 1, 3);
        let id = song.next_channel_id();
        song.channels.push(Channel::percussion(id));
        let mut drums_track = Track::new("Drums", id, &tuning::DRUMS);
        for h in &song.headers {
            let mut m = Measure::default();
            fill_with_rests(&mut m, h.start, h.length());
            drums_track.measures.push(m);
        }
        song.tracks.push(drums_track);
        song.set_note(BeatRef { track: 1, measure: 0, beat: 0 }, 0, 4, 38);

        let xml = crate::export(&song, &Default::default());
        let back = import(xml.as_bytes()).unwrap();
        let frets: Vec<u8> = back.tracks[0].measures[0].beats.iter().flat_map(|b| b.notes()).map(|n| n.fret).collect();
        assert!(frets.contains(&3), "{frets:?}");
        assert!(back.track_is_percussion(1));
        let drums: Vec<u8> = back.tracks[1].measures[0].beats.iter().flat_map(|b| b.notes()).map(|n| n.fret).collect();
        assert!(drums.contains(&38), "{drums:?}");
    }

    #[test]
    fn pitch_only_note_is_fretted() {
        let xml = r#"<?xml version="1.0"?>
            <score-partwise version="4.0">
              <part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
              <part id="P1"><measure number="1">
                <attributes><divisions>1</divisions>
                  <time><beats>4</beats><beat-type>4</beat-type></time></attributes>
                <note><pitch><step>C</step><octave>4</octave></pitch>
                  <duration>1</duration><type>quarter</type></note>
              </measure></part>
            </score-partwise>"#;
        let song = import(xml.as_bytes()).unwrap();
        assert_eq!(song.headers[0].time_signature.numerator, 4);
        let note = song.tracks[0].measures[0].beats.iter().flat_map(|b| b.notes()).next().unwrap();
        assert_eq!(song.tracks[0].note_pitch(note), 60);
    }

    #[test]
    fn mxl_round_trips_the_same_note() {
        let xml = br#"<?xml version="1.0"?><score-partwise version="4.0">
              <part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
              <part id="P1"><measure number="1">
                <note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><type>quarter</type></note>
              </measure></part></score-partwise>"#;
        let bytes = mxl(xml);
        assert!(is_mxl(&bytes));
        assert!(!is_musicxml(&bytes));
        let song = import(&bytes).unwrap();
        let note = song.tracks[0].measures[0].beats.iter().flat_map(|b| b.notes()).next().unwrap();
        assert_eq!(song.tracks[0].note_pitch(note), 64);
    }

    fn mxl(score: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("META-INF/container.xml", opts).unwrap();
        zip.write_all(br#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="score.musicxml"/></rootfiles></container>"#)
            .unwrap();
        zip.start_file("score.musicxml", opts).unwrap();
        zip.write_all(score).unwrap();
        zip.finish().unwrap().into_inner()
    }
}
