//! Compact, zero-dependency text codec for [`Clip`], enabling copy/paste
//! across separate RustGuitar windows and songs through the system clipboard.
//!
//! Format starts with `RUSTGUITAR-CLIP-1` so foreign clipboard text is rejected
//! immediately with `None`. All strings are hex-encoded UTF-8 so control
//! characters, tabs, spaces and newlines never break line framing.

use std::fmt::Write as _;

use crate::edit::{BeatAttrs, BeatClip, Clip, ClipMeasure, Entry, MeasureClip};
use crate::effects::{
    Bend, CurvePoint, Grace, GraceTransition, Harmonic, HarmonicKind, NoteEffect, Slide, TremoloBar, TremoloPicking, Trill,
};
use crate::song::{Chord, Color, Marker, MeasureHeader, Note, PickStroke, Stroke, StrokeDirection, TripletFeel, Voice, VoiceDirection};
use crate::time::{Division, Duration, NoteValue, Tempo, TimeSignature};

const MAGIC: &str = "RUSTGUITAR-CLIP-1";

fn hex_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.as_bytes() {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn hex_decode(s: &str) -> Option<String> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let mut bytes = Vec::with_capacity(s.len() / 2);
    for i in (0..s.len()).step_by(2) {
        bytes.push(u8::from_str_radix(&s[i..i + 2], 16).ok()?);
    }
    String::from_utf8(bytes).ok()
}

fn encode_duration(d: Duration) -> String {
    format!("{},{},{},{},{}", d.value.denominator(), u8::from(d.dotted), u8::from(d.double_dotted), d.division.enters, d.division.times)
}

fn decode_duration(s: &str) -> Option<Duration> {
    let p: Vec<&str> = s.split(',').collect();
    if p.len() != 5 {
        return None;
    }
    let value = NoteValue::nearest(p[0].parse().ok()?);
    let dotted = p[1] == "1";
    let double_dotted = p[2] == "1";
    let division = Division::sanitized(p[3].parse().ok()?, p[4].parse().ok()?);
    Some(Duration { value, dotted, double_dotted, division })
}

fn encode_points(pts: &[CurvePoint]) -> String {
    pts.iter().map(|p| format!("{}:{}", p.position, p.value)).collect::<Vec<_>>().join(";")
}

fn decode_points(s: &str) -> Option<Vec<CurvePoint>> {
    if s.is_empty() {
        return Some(Vec::new());
    }
    let mut pts = Vec::new();
    for part in s.split(';').take(64) {
        let (pos, val) = part.split_once(':')?;
        pts.push(CurvePoint::new(pos.parse().ok()?, val.parse().ok()?));
    }
    Some(pts)
}

fn encode_entry(out: &mut String, e: &Entry) {
    let dir = match e.voice.direction {
        VoiceDirection::Auto => 0,
        VoiceDirection::Up => 1,
        VoiceDirection::Down => 2,
    };
    let _ = writeln!(out, "E {} {dir} {}", encode_duration(e.voice.duration), u8::from(e.voice.empty));
    if let Some(a) = &e.attrs {
        let sd = match a.stroke.direction {
            StrokeDirection::None => 0,
            StrokeDirection::Up => 1,
            StrokeDirection::Down => 2,
        };
        let ps = match a.pick_stroke {
            PickStroke::None => 0,
            PickStroke::Up => 1,
            PickStroke::Down => 2,
        };
        let txt = a.text.as_deref().map(hex_encode).unwrap_or_else(|| "-".into());
        let _ = writeln!(out, "A {sd} {} {ps} {txt}", a.stroke.value);
        if let Some(ch) = &a.chord {
            let frets = ch.strings.iter().map(|f| f.map(|v| v.to_string()).unwrap_or_else(|| "-".into())).collect::<Vec<_>>().join(",");
            let _ = writeln!(out, "C {} {} {frets}", hex_encode(&ch.name), ch.first_fret);
        }
    }
    for n in &e.voice.notes {
        let ef = &n.effect;
        let mut bits = 0u32;
        if ef.vibrato {
            bits |= 1 << 0;
        }
        if ef.dead_note {
            bits |= 1 << 1;
        }
        if ef.hammer {
            bits |= 1 << 2;
        }
        if ef.ghost_note {
            bits |= 1 << 3;
        }
        if ef.accentuated {
            bits |= 1 << 4;
        }
        if ef.heavy_accentuated {
            bits |= 1 << 5;
        }
        if ef.palm_mute {
            bits |= 1 << 6;
        }
        if ef.staccato {
            bits |= 1 << 7;
        }
        if ef.tapping {
            bits |= 1 << 8;
        }
        if ef.slapping {
            bits |= 1 << 9;
        }
        if ef.popping {
            bits |= 1 << 10;
        }
        if ef.fade_in {
            bits |= 1 << 11;
        }
        if ef.let_ring {
            bits |= 1 << 12;
        }
        let slide = match ef.slide {
            None => 0,
            Some(Slide::Shift) => 1,
            Some(Slide::Legato) => 2,
            Some(Slide::InFromBelow) => 3,
            Some(Slide::InFromAbove) => 4,
            Some(Slide::OutDownward) => 5,
            Some(Slide::OutUpward) => 6,
        };
        let _ = writeln!(out, "N {} {} {} {} {bits} {slide}", n.string, n.fret, n.velocity, u8::from(n.tied));
        if let Some(b) = &ef.bend {
            let _ = writeln!(out, "EB {}", encode_points(&b.points));
        }
        if let Some(t) = &ef.tremolo_bar {
            let _ = writeln!(out, "ET {}", encode_points(&t.points));
        }
        if let Some(h) = ef.harmonic {
            let k = match h.kind {
                HarmonicKind::Natural => 0,
                HarmonicKind::Artificial => 1,
                HarmonicKind::Tapped => 2,
                HarmonicKind::Pinch => 3,
                HarmonicKind::Semi => 4,
            };
            let _ = writeln!(out, "EH {k} {}", h.data);
        }
        if let Some(g) = ef.grace {
            let tr = match g.transition {
                GraceTransition::None => 0,
                GraceTransition::Slide => 1,
                GraceTransition::Bend => 2,
                GraceTransition::Hammer => 3,
            };
            let _ = writeln!(out, "EG {} {} {} {tr} {} {}", g.fret, g.duration, g.velocity, u8::from(g.on_beat), u8::from(g.dead));
        }
        if let Some(tr) = ef.trill {
            let _ = writeln!(out, "ER {} {}", tr.fret, tr.duration.value.denominator());
        }
        if let Some(tp) = ef.tremolo_picking {
            let _ = writeln!(out, "EP {}", tp.duration.value.denominator());
        }
    }
}

fn encode_header(out: &mut String, h: &MeasureHeader) {
    let tf = match h.triplet_feel {
        TripletFeel::None => 0,
        TripletFeel::Eighth => 1,
        TripletFeel::Sixteenth => 2,
    };
    let _ = writeln!(
        out,
        "M {} {} {} {} {} {} {} {} {tf} {}",
        h.time_signature.numerator,
        h.time_signature.denominator.denominator(),
        h.tempo.value,
        h.tempo.base.denominator(),
        u8::from(h.tempo.dotted),
        u8::from(h.repeat_open),
        h.repeat_close,
        h.repeat_alternative,
        u8::from(h.line_break)
    );
    if let Some(m) = &h.marker {
        let _ = writeln!(out, "MK {} {} {} {}", m.color.r, m.color.g, m.color.b, hex_encode(&m.title));
    }
}

pub(crate) fn encode_clip(clip: &Clip) -> String {
    let mut out = String::with_capacity(512);
    let _ = writeln!(out, "{MAGIC}");
    match clip {
        Clip::Beats(b) => {
            out.push_str("KIND BEATS\n");
            for e in &b.entries {
                encode_entry(&mut out, e);
            }
        }
        Clip::Measures(m) => {
            out.push_str("KIND MEASURES\n");
            for cm in &m.measures {
                encode_header(&mut out, &cm.header);
                for (vi, voice) in cm.voices.iter().enumerate() {
                    let _ = writeln!(out, "V {vi}");
                    for e in voice {
                        encode_entry(&mut out, e);
                    }
                }
            }
        }
    }
    out
}

pub(crate) fn decode_clip(text: &str) -> Option<Clip> {
    let mut lines = text.lines();
    if lines.next()?.trim() != MAGIC {
        return None;
    }
    let kind = lines.next()?.trim();
    match kind {
        "KIND BEATS" => {
            let mut entries = Vec::new();
            for line in lines {
                parse_entry_line(line.trim(), &mut entries)?;
            }
            (!entries.is_empty()).then_some(Clip::Beats(BeatClip { entries }))
        }
        "KIND MEASURES" => {
            let mut measures: Vec<ClipMeasure> = Vec::new();
            let mut cur_voice = 0usize;
            for raw in lines {
                let line = raw.trim();
                if line.is_empty() {
                    continue;
                }
                if let Some(rest) = line.strip_prefix("M ") {
                    let p: Vec<&str> = rest.split_whitespace().collect();
                    if p.len() != 10 {
                        return None;
                    }
                    let ts = TimeSignature::new(p[0].parse::<u8>().ok()?.max(1), NoteValue::nearest(p[1].parse().ok()?));
                    let tempo = Tempo {
                        value: p[2].parse::<f32>().ok()?.clamp(Tempo::MIN_BPM, Tempo::MAX_BPM),
                        base: NoteValue::nearest(p[3].parse().ok()?),
                        dotted: p[4] == "1",
                    };
                    let header = MeasureHeader {
                        start: 0,
                        time_signature: ts,
                        tempo,
                        repeat_open: p[5] == "1",
                        repeat_close: p[6].parse().ok()?,
                        repeat_alternative: p[7].parse().ok()?,
                        marker: None,
                        triplet_feel: match p[8] {
                            "1" => TripletFeel::Eighth,
                            "2" => TripletFeel::Sixteenth,
                            _ => TripletFeel::None,
                        },
                        line_break: p[9] == "1",
                    };
                    measures.push(ClipMeasure { header, voices: [Vec::new(), Vec::new()] });
                    cur_voice = 0;
                } else if let Some(rest) = line.strip_prefix("MK ") {
                    let p: Vec<&str> = rest.split_whitespace().collect();
                    if p.len() != 4 {
                        return None;
                    }
                    let cm = measures.last_mut()?;
                    cm.header.marker = Some(Marker {
                        color: Color::rgb(p[0].parse().ok()?, p[1].parse().ok()?, p[2].parse().ok()?),
                        title: hex_decode(p[3])?,
                    });
                } else if let Some(rest) = line.strip_prefix("V ") {
                    cur_voice = rest.parse::<usize>().ok()?.min(1);
                } else {
                    let cm = measures.last_mut()?;
                    parse_entry_line(line, &mut cm.voices[cur_voice])?;
                }
            }
            (!measures.is_empty()).then_some(Clip::Measures(MeasureClip { measures }))
        }
        _ => None,
    }
}

fn parse_entry_line(line: &str, list: &mut Vec<Entry>) -> Option<()> {
    if line.is_empty() {
        return Some(());
    }
    let p: Vec<&str> = line.split_whitespace().collect();
    match *p.first()? {
        "E" => {
            if p.len() != 4 {
                return None;
            }
            let duration = decode_duration(p[1])?;
            let direction = match p[2] {
                "1" => VoiceDirection::Up,
                "2" => VoiceDirection::Down,
                _ => VoiceDirection::Auto,
            };
            let empty = p[3] == "1";
            list.push(Entry { voice: Voice { duration, notes: Vec::new(), empty, direction }, attrs: None });
        }
        "A" => {
            if p.len() != 5 {
                return None;
            }
            let e = list.last_mut()?;
            let direction = match p[1] {
                "1" => StrokeDirection::Up,
                "2" => StrokeDirection::Down,
                _ => StrokeDirection::None,
            };
            let value = p[2].parse().ok()?;
            let pick_stroke = match p[3] {
                "1" => PickStroke::Up,
                "2" => PickStroke::Down,
                _ => PickStroke::None,
            };
            let text = if p[4] == "-" { None } else { Some(hex_decode(p[4])?) };
            e.attrs = Some(BeatAttrs { stroke: Stroke { direction, value }, pick_stroke, chord: None, text });
        }
        "C" => {
            if p.len() < 3 {
                return None;
            }
            let e = list.last_mut()?;
            let name = hex_decode(p[1])?;
            let first_fret = p[2].parse().ok()?;
            let frets_str = p.get(3).copied().unwrap_or("");
            let strings = if frets_str.is_empty() {
                Vec::new()
            } else {
                frets_str
                    .split(',')
                    .map(|s| if s == "-" { Ok(None) } else { s.parse::<u8>().map(Some) })
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?
            };
            let attrs =
                e.attrs.get_or_insert(BeatAttrs { stroke: Stroke::default(), pick_stroke: PickStroke::None, chord: None, text: None });
            attrs.chord = Some(Chord { name, first_fret, strings });
        }
        "N" => {
            if p.len() != 7 {
                return None;
            }
            let e = list.last_mut()?;
            let string = p[1].parse().ok()?;
            let fret = p[2].parse().ok()?;
            let velocity = p[3].parse::<u8>().ok()?.min(127);
            let tied = p[4] == "1";
            let bits: u32 = p[5].parse().ok()?;
            let slide = match p[6] {
                "1" => Some(Slide::Shift),
                "2" => Some(Slide::Legato),
                "3" => Some(Slide::InFromBelow),
                "4" => Some(Slide::InFromAbove),
                "5" => Some(Slide::OutDownward),
                "6" => Some(Slide::OutUpward),
                _ => None,
            };
            let effect = NoteEffect {
                vibrato: (bits & (1 << 0)) != 0,
                dead_note: (bits & (1 << 1)) != 0,
                hammer: (bits & (1 << 2)) != 0,
                ghost_note: (bits & (1 << 3)) != 0,
                accentuated: (bits & (1 << 4)) != 0,
                heavy_accentuated: (bits & (1 << 5)) != 0,
                palm_mute: (bits & (1 << 6)) != 0,
                staccato: (bits & (1 << 7)) != 0,
                tapping: (bits & (1 << 8)) != 0,
                slapping: (bits & (1 << 9)) != 0,
                popping: (bits & (1 << 10)) != 0,
                fade_in: (bits & (1 << 11)) != 0,
                let_ring: (bits & (1 << 12)) != 0,
                slide,
                ..Default::default()
            };
            e.voice.notes.push(Note { fret, string, velocity, tied, effect });
        }
        "EB" => {
            let n = list.last_mut()?.voice.notes.last_mut()?;
            n.effect.bend = Some(Bend { points: decode_points(p.get(1).copied().unwrap_or(""))? });
        }
        "ET" => {
            let n = list.last_mut()?.voice.notes.last_mut()?;
            n.effect.tremolo_bar = Some(TremoloBar { points: decode_points(p.get(1).copied().unwrap_or(""))? });
        }
        "EH" => {
            if p.len() != 3 {
                return None;
            }
            let n = list.last_mut()?.voice.notes.last_mut()?;
            let kind = match p[1] {
                "1" => HarmonicKind::Artificial,
                "2" => HarmonicKind::Tapped,
                "3" => HarmonicKind::Pinch,
                "4" => HarmonicKind::Semi,
                _ => HarmonicKind::Natural,
            };
            n.effect.harmonic = Some(Harmonic { kind, data: p[2].parse().ok()? });
        }
        "EG" => {
            if p.len() != 7 {
                return None;
            }
            let n = list.last_mut()?.voice.notes.last_mut()?;
            let transition = match p[4] {
                "1" => GraceTransition::Slide,
                "2" => GraceTransition::Bend,
                "3" => GraceTransition::Hammer,
                _ => GraceTransition::None,
            };
            n.effect.grace = Some(Grace {
                fret: p[1].parse().ok()?,
                duration: p[2].parse().ok()?,
                velocity: p[3].parse::<u8>().ok()?.min(127),
                transition,
                on_beat: p[5] == "1",
                dead: p[6] == "1",
            });
        }
        "ER" => {
            if p.len() != 3 {
                return None;
            }
            let n = list.last_mut()?.voice.notes.last_mut()?;
            n.effect.trill = Some(Trill { fret: p[1].parse().ok()?, duration: Duration::new(NoteValue::nearest(p[2].parse().ok()?)) });
        }
        "EP" => {
            if p.len() != 2 {
                return None;
            }
            let n = list.last_mut()?.voice.notes.last_mut()?;
            n.effect.tremolo_picking = Some(TremoloPicking { duration: Duration::new(NoteValue::nearest(p[1].parse().ok()?)) });
        }
        _ => return None,
    }
    Some(())
}
