//! Guitar Pro 7/8 (`.gp`) GPIF writer.
//!
//! Produces a standard `.gp` zip archive (`VERSION` + `Content/score.gpif`)
//! matching the GPIF 7 schema so files open cleanly in Guitar Pro 7/8,
//! TuxGuitar, MuseScore, alphaTab and round-trip through [`crate::read_gp`].

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use tg_model::*;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::GpifError;
use crate::container::GP7_SCORE_PATH;

const PERCUSSION_MIDI_CHANNEL: i32 = 9;
const GP_CURVE_POSITION: f64 = 100.0;
const GP_BEND_QUARTER_TONE: f64 = 25.0;
const GP_WHAMMY_SEMITONE: f64 = 50.0;
const GP_TICKS_PER_QUARTER: i32 = 480;

/// Write a Guitar Pro 7/8 `.gp` zip archive.
pub fn write_gp(song: &Song) -> Result<Vec<u8>, GpifError> {
    let xml = write_gpif_xml(song);
    let zip_err = |e: zip::result::ZipError| GpifError::Zip(e.to_string());
    let io_err = |e: std::io::Error| GpifError::Zip(e.to_string());
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file("VERSION", opts).map_err(zip_err)?;
    zip.write_all(b"7.0").map_err(io_err)?;
    zip.start_file(GP7_SCORE_PATH, opts).map_err(zip_err)?;
    zip.write_all(xml.as_bytes()).map_err(io_err)?;
    Ok(zip.finish().map_err(zip_err)?.into_inner())
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

fn tempo_unit(t: Tempo) -> i32 {
    match (t.base, t.dotted) {
        (NoteValue::Eighth, false) => 1,
        (NoteValue::Quarter, true) => 3,
        (NoteValue::Half, false) => 4,
        (NoteValue::Half, true) => 5,
        _ => 2,
    }
}

fn dynamic_name(vel: u8) -> &'static str {
    if vel <= velocity::PPP {
        "PPP"
    } else if vel <= velocity::PP {
        "PP"
    } else if vel <= velocity::P {
        "P"
    } else if vel <= velocity::MP {
        "MP"
    } else if vel <= velocity::MF {
        "MF"
    } else if vel <= velocity::F {
        "F"
    } else if vel <= velocity::FF {
        "FF"
    } else {
        "FFF"
    }
}

fn note_value_name(v: NoteValue) -> &'static str {
    match v {
        NoteValue::Whole => "Whole",
        NoteValue::Half => "Half",
        NoteValue::Quarter => "Quarter",
        NoteValue::Eighth => "Eighth",
        NoteValue::Sixteenth => "16th",
        NoteValue::ThirtySecond => "32nd",
        NoteValue::SixtyFourth => "64th",
    }
}

fn clef_name(c: Clef) -> &'static str {
    match c {
        Clef::Treble => "G2",
        Clef::Bass => "F4",
        Clef::Tenor => "C4",
        Clef::Alto => "C3",
    }
}

#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct RhythmKey {
    value: NoteValue,
    dots: u8,
    enters: u8,
    times: u8,
}

impl RhythmKey {
    fn of(d: Duration) -> Self {
        let dots = if d.double_dotted {
            2
        } else if d.dotted {
            1
        } else {
            0
        };
        RhythmKey { value: d.value, dots, enters: d.division.enters, times: d.division.times }
    }
}

struct OutBar {
    id: i32,
    clef: Clef,
    voice_ids: Vec<i32>,
}

struct OutVoice {
    id: i32,
    beat_ids: Vec<i32>,
}

struct OutBeat {
    id: i32,
    rhythm_id: i32,
    note_ids: Vec<i32>,
    dynamic: &'static str,
    text: Option<String>,
    chord_id: Option<i32>,
    tremolo: Option<(i32, i32)>,
    fade_in: bool,
    pick_stroke: PickStroke,
    stroke: Stroke,
    slapped: bool,
    popped: bool,
    whammy: Option<TremoloBar>,
}

struct OutNote {
    id: i32,
    is_percussion: bool,
    gp_string: i32,
    fret: u8,
    midi_pitch: i32,
    tied: bool,
    effect: NoteEffect,
}

/// Serialize a [`Song`] as a bare Guitar Pro 7/8 `score.gpif` XML document.
pub fn write_gpif_xml(song: &Song) -> String {
    let mut xml = String::with_capacity(8192);
    xml.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    xml.push_str("<GPIF>\n");
    xml.push_str("  <GPVersion>7</GPVersion>\n");
    xml.push_str("  <GPRevision required=\"12021\" recommended=\"12023\">12023</GPRevision>\n");
    xml.push_str("  <Encoding><EncodingDescription>GP7</EncodingDescription></Encoding>\n");

    // Score metadata
    let info = &song.info;
    xml.push_str("  <Score>\n");
    let _ = writeln!(xml, "    <Title>{}</Title>", xml_escape(&info.name));
    xml.push_str("    <SubTitle></SubTitle>\n");
    let _ = writeln!(xml, "    <Artist>{}</Artist>", xml_escape(&info.artist));
    let _ = writeln!(xml, "    <Album>{}</Album>", xml_escape(&info.album));
    let _ = writeln!(xml, "    <Words>{}</Words>", xml_escape(&info.writer));
    let _ = writeln!(xml, "    <Music>{}</Music>", xml_escape(&info.author));
    let _ = writeln!(xml, "    <WordsAndMusic>{}</WordsAndMusic>", xml_escape(&info.author));
    let _ = writeln!(xml, "    <Copyright>{}</Copyright>", xml_escape(&info.copyright));
    let _ = writeln!(xml, "    <Tabber>{}</Tabber>", xml_escape(&info.transcriber));
    xml.push_str("    <Instructions></Instructions>\n");
    let _ = writeln!(xml, "    <Notices>{}</Notices>", xml_escape(&info.comments));
    xml.push_str("  </Score>\n");

    // MasterTrack: track list + tempo automations
    xml.push_str("  <MasterTrack>\n");
    let track_ids: Vec<String> = (0..song.tracks.len()).map(|i| i.to_string()).collect();
    let _ = writeln!(xml, "    <Tracks>{}</Tracks>", track_ids.join(" "));
    xml.push_str("    <Automations>\n");
    let mut last_tempo: Option<Tempo> = None;
    for (mi, h) in song.headers.iter().enumerate() {
        if last_tempo != Some(h.tempo) {
            let unit = tempo_unit(h.tempo);
            xml.push_str("      <Automation>\n");
            xml.push_str("        <Type>Tempo</Type>\n");
            xml.push_str("        <Linear>false</Linear>\n");
            let _ = writeln!(xml, "        <Bar>{mi}</Bar>");
            xml.push_str("        <Position>0</Position>\n");
            xml.push_str("        <Visible>true</Visible>\n");
            let _ = writeln!(xml, "        <Value>{} {unit}</Value>", h.tempo.value);
            xml.push_str("      </Automation>\n");
            last_tempo = Some(h.tempo);
        }
    }
    xml.push_str("    </Automations>\n");
    xml.push_str("  </MasterTrack>\n");

    // Collect per-track chords, bars, voices, beats, notes, rhythms
    let mut track_chords: Vec<Vec<(i32, Chord)>> = vec![Vec::new(); song.tracks.len()];
    let mut rhythm_map: HashMap<RhythmKey, i32> = HashMap::new();
    let mut rhythms: Vec<(i32, RhythmKey)> = Vec::new();
    let mut bars: Vec<OutBar> = Vec::new();
    let mut voices: Vec<OutVoice> = Vec::new();
    let mut beats: Vec<OutBeat> = Vec::new();
    let mut notes: Vec<OutNote> = Vec::new();
    let mut master_bar_ids: Vec<Vec<i32>> = vec![Vec::with_capacity(song.tracks.len()); song.headers.len()];

    let mut next_bar_id = 0i32;
    let mut next_voice_id = 0i32;
    let mut next_beat_id = 0i32;
    let mut next_note_id = 0i32;

    let mut intern_rhythm = |d: Duration| -> i32 {
        let key = RhythmKey::of(d);
        if let Some(&id) = rhythm_map.get(&key) {
            return id;
        }
        let id = rhythms.len() as i32;
        rhythm_map.insert(key, id);
        rhythms.push((id, key));
        id
    };

    for (ti, track) in song.tracks.iter().enumerate() {
        let is_perc = song.track_is_percussion(ti);
        let n_str = track.strings.len() as i32;
        for (mi, measure) in track.measures.iter().enumerate() {
            if mi >= master_bar_ids.len() {
                break;
            }
            let bar_id = next_bar_id;
            next_bar_id += 1;
            master_bar_ids[mi].push(bar_id);

            let mut bar_voice_ids = Vec::with_capacity(4);
            for vi in 0..MAX_VOICES {
                let mut voice_beats: Vec<i32> = Vec::new();
                for beat in &measure.beats {
                    let v = &beat.voices[vi];
                    if v.empty {
                        continue;
                    }
                    let rhythm_id = intern_rhythm(v.duration);
                    let mut beat_note_ids = Vec::with_capacity(v.notes.len());
                    let mut vel = velocity::DEFAULT;
                    let mut tremolo = None;
                    let mut fade_in = false;
                    let mut slapped = false;
                    let mut popped = false;
                    let mut whammy = None;

                    for note in &v.notes {
                        vel = note.velocity;
                        if let Some(tp) = note.effect.tremolo_picking {
                            tremolo = Some((1, tp.duration.value.denominator() as i32));
                        }
                        fade_in |= note.effect.fade_in;
                        slapped |= note.effect.slapping;
                        popped |= note.effect.popping;
                        if whammy.is_none() && note.effect.tremolo_bar.is_some() {
                            whammy = note.effect.tremolo_bar.clone();
                        }
                        let note_id = next_note_id;
                        next_note_id += 1;
                        let gp_string = (n_str - i32::from(note.string)).max(0);
                        let midi_pitch = if is_perc { i32::from(note.fret) } else { track.note_pitch(note) };
                        notes.push(OutNote {
                            id: note_id,
                            is_percussion: is_perc,
                            gp_string,
                            fret: note.fret,
                            midi_pitch,
                            tied: note.tied,
                            effect: note.effect.clone(),
                        });
                        beat_note_ids.push(note_id);
                    }

                    let chord_id = if vi == 0 {
                        beat.chord.as_ref().map(|ch| {
                            if let Some((cid, _)) = track_chords[ti].iter().find(|(_, existing)| existing == ch) {
                                *cid
                            } else {
                                let cid = track_chords[ti].len() as i32;
                                track_chords[ti].push((cid, ch.clone()));
                                cid
                            }
                        })
                    } else {
                        None
                    };

                    let beat_id = next_beat_id;
                    next_beat_id += 1;
                    beats.push(OutBeat {
                        id: beat_id,
                        rhythm_id,
                        note_ids: beat_note_ids,
                        dynamic: dynamic_name(vel),
                        text: if vi == 0 { beat.text.clone() } else { None },
                        chord_id,
                        tremolo,
                        fade_in,
                        pick_stroke: if vi == 0 { beat.pick_stroke } else { PickStroke::None },
                        stroke: if vi == 0 { beat.stroke } else { Stroke::default() },
                        slapped,
                        popped,
                        whammy,
                    });
                    voice_beats.push(beat_id);
                }
                if voice_beats.is_empty() {
                    bar_voice_ids.push(-1);
                } else {
                    let vid = next_voice_id;
                    next_voice_id += 1;
                    voices.push(OutVoice { id: vid, beat_ids: voice_beats });
                    bar_voice_ids.push(vid);
                }
            }
            // GP7 expects 4 voice slots per bar (-1 for unused)
            while bar_voice_ids.len() < 4 {
                bar_voice_ids.push(-1);
            }
            bars.push(OutBar { id: bar_id, clef: measure.clef, voice_ids: bar_voice_ids });
        }
    }

    // Tracks
    xml.push_str("  <Tracks>\n");
    let mut next_midi_ch = 0i32;
    for (ti, track) in song.tracks.iter().enumerate() {
        let ch = song.channel(track.channel_id);
        let is_perc = ch.is_some_and(Channel::is_percussion);
        let program = ch.map(|c| c.program).unwrap_or(25);
        let (primary, secondary) = if is_perc {
            (PERCUSSION_MIDI_CHANNEL, PERCUSSION_MIDI_CHANNEL)
        } else {
            let mut alloc = || {
                if next_midi_ch == PERCUSSION_MIDI_CHANNEL {
                    next_midi_ch += 1;
                }
                let c = next_midi_ch;
                next_midi_ch += 1;
                c
            };
            (alloc(), alloc())
        };

        let _ = writeln!(xml, "    <Track id=\"{ti}\">");
        let _ = writeln!(xml, "      <Name>{}</Name>", xml_escape(&track.name));
        let _ = writeln!(xml, "      <Color>{} {} {}</Color>", track.color.r, track.color.g, track.color.b);
        xml.push_str("      <MidiConnection>\n");
        xml.push_str("        <Port>0</Port>\n");
        let _ = writeln!(xml, "        <PrimaryChannel>{primary}</PrimaryChannel>");
        let _ = writeln!(xml, "        <SecondaryChannel>{secondary}</SecondaryChannel>");
        xml.push_str("      </MidiConnection>\n");
        xml.push_str("      <Sounds>\n");
        xml.push_str("        <Sound>\n");
        let _ = writeln!(xml, "          <MIDI><LSB>0</LSB><MSB>0</MSB><Program>{program}</Program></MIDI>");
        xml.push_str("        </Sound>\n");
        xml.push_str("      </Sounds>\n");
        if is_perc {
            xml.push_str("      <InstrumentSet><Name>Drums</Name><Type>drumKit</Type></InstrumentSet>\n");
        }
        // Staves -> Staff -> Properties (Tuning, CapoFret, DiagramCollection)
        xml.push_str("      <Staves>\n        <Staff>\n          <Properties>\n");
        if !is_perc && !track.strings.is_empty() {
            // GPIF stores tuning lowest string first (reverse of tg-model's highest-first)
            let pitches: Vec<String> = track.strings.iter().rev().map(|s| s.value.to_string()).collect();
            xml.push_str("            <Property name=\"Tuning\">\n");
            let _ = writeln!(xml, "              <Pitches>{}</Pitches>", pitches.join(" "));
            xml.push_str("            </Property>\n");
        }
        if track.offset != 0 {
            xml.push_str("            <Property name=\"CapoFret\">\n");
            let _ = writeln!(xml, "              <Fret>{}</Fret>", track.offset);
            xml.push_str("            </Property>\n");
        }
        if !track_chords[ti].is_empty() {
            xml.push_str("            <Property name=\"DiagramCollection\">\n              <Items>\n");
            for (cid, chord) in &track_chords[ti] {
                let sc = chord.strings.len();
                let base = chord.first_fret.max(1);
                let _ = writeln!(xml, "                <Item id=\"{cid}\" name=\"{}\">", xml_escape(&chord.name));
                let _ = writeln!(xml, "                  <Diagram stringCount=\"{sc}\" fretCount=\"5\" baseFret=\"{base}\">");
                for (si, fret_opt) in chord.strings.iter().enumerate() {
                    if let Some(fret) = fret_opt {
                        // GPIF string 0 = lowest string
                        let gp_s = sc - 1 - si;
                        let _ = writeln!(xml, "                    <Fret string=\"{gp_s}\" fret=\"{fret}\"/>");
                    }
                }
                xml.push_str("                  </Diagram>\n                </Item>\n");
            }
            xml.push_str("              </Items>\n            </Property>\n");
        }
        xml.push_str("          </Properties>\n        </Staff>\n      </Staves>\n");
        if !track.lyrics.text.is_empty() {
            xml.push_str("      <Lyrics>\n        <Line>\n");
            let _ = writeln!(xml, "          <Text>{}</Text>", xml_escape(&track.lyrics.text));
            let _ = writeln!(xml, "          <Offset>{}</Offset>", track.lyrics.from.saturating_sub(1));
            xml.push_str("        </Line>\n      </Lyrics>\n");
        }
        xml.push_str("    </Track>\n");
    }
    xml.push_str("  </Tracks>\n");

    // MasterBars
    xml.push_str("  <MasterBars>\n");
    for (mi, h) in song.headers.iter().enumerate() {
        xml.push_str("    <MasterBar>\n");
        let key = song.tracks.first().and_then(|t| t.measures.get(mi)).map(|m| m.key_signature).unwrap_or(0);
        let _ = writeln!(xml, "      <Key><AccidentalCount>{key}</AccidentalCount><Mode>Major</Mode></Key>");
        let _ = writeln!(xml, "      <Time>{}/{}</Time>", h.time_signature.numerator, h.time_signature.denominator.denominator());
        if h.repeat_open || h.repeat_close > 0 {
            let start = if h.repeat_open { "true" } else { "false" };
            let end = if h.repeat_close > 0 { "true" } else { "false" };
            let count = if h.repeat_close > 0 { u16::from(h.repeat_close) + 1 } else { 1 };
            let _ = writeln!(xml, "      <Repeat start=\"{start}\" end=\"{end}\" count=\"{count}\"/>");
        }
        if h.repeat_alternative != 0 {
            let alts: Vec<String> = (1..=16u16).filter(|&b| (h.repeat_alternative & (1 << (b - 1))) != 0).map(|b| b.to_string()).collect();
            let _ = writeln!(xml, "      <AlternateEndings>{}</AlternateEndings>", alts.join(" "));
        }
        if let Some(m) = &h.marker {
            let _ = writeln!(xml, "      <Section><Text>{}</Text></Section>", xml_escape(&m.title));
        }
        match h.triplet_feel {
            TripletFeel::Eighth => xml.push_str("      <TripletFeel>Triplet8th</TripletFeel>\n"),
            TripletFeel::Sixteenth => xml.push_str("      <TripletFeel>Triplet16th</TripletFeel>\n"),
            TripletFeel::None => {}
        }
        let bar_id_strs: Vec<String> = master_bar_ids[mi].iter().map(ToString::to_string).collect();
        let _ = writeln!(xml, "      <Bars>{}</Bars>", bar_id_strs.join(" "));
        xml.push_str("    </MasterBar>\n");
    }
    xml.push_str("  </MasterBars>\n");

    // Bars
    xml.push_str("  <Bars>\n");
    for bar in &bars {
        let vids: Vec<String> = bar.voice_ids.iter().map(ToString::to_string).collect();
        let _ = writeln!(xml, "    <Bar id=\"{}\"><Clef>{}</Clef><Voices>{}</Voices></Bar>", bar.id, clef_name(bar.clef), vids.join(" "));
    }
    xml.push_str("  </Bars>\n");

    // Voices
    xml.push_str("  <Voices>\n");
    for v in &voices {
        let bids: Vec<String> = v.beat_ids.iter().map(ToString::to_string).collect();
        let _ = writeln!(xml, "    <Voice id=\"{}\"><Beats>{}</Beats></Voice>", v.id, bids.join(" "));
    }
    xml.push_str("  </Voices>\n");

    // Beats
    xml.push_str("  <Beats>\n");
    for b in &beats {
        let _ = writeln!(xml, "    <Beat id=\"{}\">", b.id);
        let _ = writeln!(xml, "      <Dynamic>{}</Dynamic>", b.dynamic);
        let _ = writeln!(xml, "      <Rhythm ref=\"{}\"/>", b.rhythm_id);
        if !b.note_ids.is_empty() {
            let nids: Vec<String> = b.note_ids.iter().map(ToString::to_string).collect();
            let _ = writeln!(xml, "      <Notes>{}</Notes>", nids.join(" "));
        }
        if let Some(txt) = &b.text {
            let _ = writeln!(xml, "      <FreeText>{}</FreeText>", xml_escape(txt));
        }
        if let Some(cid) = b.chord_id {
            let _ = writeln!(xml, "      <Chord>{cid}</Chord>");
        }
        if let Some((n, d)) = b.tremolo {
            let _ = writeln!(xml, "      <Tremolo>{n}/{d}</Tremolo>");
        }
        if b.fade_in {
            xml.push_str("      <Fadding>FadeIn</Fadding>\n");
        }
        if let Some(w) = &b.whammy
            && let Some((ov, mv, dv, oo, mo1, mo2, doff)) = encode_curve(&w.points, GP_WHAMMY_SEMITONE)
        {
            let _ = writeln!(
                xml,
                "      <Whammy originValue=\"{ov}\" middleValue=\"{mv}\" destinationValue=\"{dv}\" originOffset=\"{oo}\" middleOffset1=\"{mo1}\" middleOffset2=\"{mo2}\" destinationOffset=\"{doff}\"/>"
            );
        }
        let has_props = b.pick_stroke != PickStroke::None || b.stroke.direction != StrokeDirection::None || b.slapped || b.popped;
        if has_props {
            xml.push_str("      <Properties>\n");
            match b.pick_stroke {
                PickStroke::Up => xml.push_str("        <Property name=\"PickStroke\"><Direction>Up</Direction></Property>\n"),
                PickStroke::Down => xml.push_str("        <Property name=\"PickStroke\"><Direction>Down</Direction></Property>\n"),
                PickStroke::None => {}
            }
            match b.stroke.direction {
                StrokeDirection::Up => xml.push_str("        <Property name=\"Brush\"><Direction>Up</Direction></Property>\n"),
                StrokeDirection::Down => xml.push_str("        <Property name=\"Brush\"><Direction>Down</Direction></Property>\n"),
                StrokeDirection::None => {}
            }
            if b.slapped {
                xml.push_str("        <Property name=\"Slapped\"><Enable/></Property>\n");
            }
            if b.popped {
                xml.push_str("        <Property name=\"Popped\"><Enable/></Property>\n");
            }
            xml.push_str("      </Properties>\n");
        }
        xml.push_str("    </Beat>\n");
    }
    xml.push_str("  </Beats>\n");

    // Notes
    xml.push_str("  <Notes>\n");
    for n in &notes {
        let _ = writeln!(xml, "    <Note id=\"{}\">", n.id);
        let e = &n.effect;
        if n.tied {
            xml.push_str("      <Tie origin=\"false\" destination=\"true\"/>\n");
        }
        if e.ghost_note {
            xml.push_str("      <AntiAccent>Normal</AntiAccent>\n");
        }
        let mut accent = 0i32;
        if e.staccato {
            accent |= 1;
        }
        if e.heavy_accentuated {
            accent |= 4;
        }
        if e.accentuated {
            accent |= 8;
        }
        if accent != 0 {
            let _ = writeln!(xml, "      <Accent>{accent}</Accent>");
        }
        if e.let_ring {
            xml.push_str("      <LetRing/>\n");
        }
        if e.vibrato {
            xml.push_str("      <Vibrato>Slight</Vibrato>\n");
        }
        if let Some(trill) = e.trill {
            let partner = n.midi_pitch + i32::from(trill.fret) - i32::from(n.fret);
            let _ = writeln!(xml, "      <Trill>{partner}</Trill>");
            let dur_ticks = (GP_TICKS_PER_QUARTER * 4 / trill.duration.value.denominator() as i32).max(15);
            let _ = writeln!(xml, "      <XProperties><XProperty id=\"688062467\"><Int>{dur_ticks}</Int></XProperty></XProperties>");
        }
        xml.push_str("      <Properties>\n");
        if n.is_percussion {
            let _ = writeln!(xml, "        <Property name=\"Midi\"><Number>{}</Number></Property>", n.midi_pitch);
        } else {
            let _ = writeln!(xml, "        <Property name=\"String\"><String>{}</String></Property>", n.gp_string);
            let _ = writeln!(xml, "        <Property name=\"Fret\"><Fret>{}</Fret></Property>", n.fret);
            let _ = writeln!(xml, "        <Property name=\"Midi\"><Number>{}</Number></Property>", n.midi_pitch);
        }
        if e.dead_note {
            xml.push_str("        <Property name=\"Muted\"><Enable/></Property>\n");
        }
        if e.palm_mute {
            xml.push_str("        <Property name=\"PalmMuted\"><Enable/></Property>\n");
        }
        if let Some(slide) = e.slide {
            let flag = match slide {
                Slide::Shift => 1,
                Slide::Legato => 2,
                Slide::OutDownward => 4,
                Slide::OutUpward => 8,
                Slide::InFromBelow => 16,
                Slide::InFromAbove => 32,
            };
            let _ = writeln!(xml, "        <Property name=\"Slide\"><Flags>{flag}</Flags></Property>");
        }
        if e.tapping {
            xml.push_str("        <Property name=\"Tapped\"><Enable/></Property>\n");
        }
        if e.hammer {
            xml.push_str("        <Property name=\"HopoOrigin\"><Enable/></Property>\n");
        }
        if let Some(h) = e.harmonic {
            let htype = match h.kind {
                HarmonicKind::Natural => "Natural",
                HarmonicKind::Artificial => "Artificial",
                HarmonicKind::Tapped => "Tap",
                HarmonicKind::Pinch => "Pinch",
                HarmonicKind::Semi => "Semi",
            };
            let _ = writeln!(xml, "        <Property name=\"HarmonicType\"><HType>{htype}</HType></Property>");
            let _ = writeln!(xml, "        <Property name=\"HarmonicFret\"><HFret>{}</HFret></Property>", h.data);
        }
        if let Some(bend) = &e.bend
            && let Some((ov, mv, dv, oo, mo1, mo2, doff)) = encode_curve(&bend.points, GP_BEND_QUARTER_TONE)
        {
            xml.push_str("        <Property name=\"Bended\"><Enable/></Property>\n");
            let _ = writeln!(xml, "        <Property name=\"BendOriginValue\"><Float>{ov}</Float></Property>");
            let _ = writeln!(xml, "        <Property name=\"BendMiddleValue\"><Float>{mv}</Float></Property>");
            let _ = writeln!(xml, "        <Property name=\"BendDestinationValue\"><Float>{dv}</Float></Property>");
            let _ = writeln!(xml, "        <Property name=\"BendOriginOffset\"><Float>{oo}</Float></Property>");
            let _ = writeln!(xml, "        <Property name=\"BendMiddleOffset1\"><Float>{mo1}</Float></Property>");
            let _ = writeln!(xml, "        <Property name=\"BendMiddleOffset2\"><Float>{mo2}</Float></Property>");
            let _ = writeln!(xml, "        <Property name=\"BendDestinationOffset\"><Float>{doff}</Float></Property>");
        }
        xml.push_str("      </Properties>\n");
        xml.push_str("    </Note>\n");
    }
    xml.push_str("  </Notes>\n");

    // Rhythms
    xml.push_str("  <Rhythms>\n");
    for (id, key) in &rhythms {
        let _ = writeln!(xml, "    <Rhythm id=\"{id}\">");
        let _ = writeln!(xml, "      <NoteValue>{}</NoteValue>", note_value_name(key.value));
        if key.dots > 0 {
            let _ = writeln!(xml, "      <AugmentationDot count=\"{}\"/>", key.dots);
        }
        if key.enters != 1 || key.times != 1 {
            let _ = writeln!(xml, "      <PrimaryTuplet num=\"{}\" den=\"{}\"/>", key.enters, key.times);
        }
        xml.push_str("    </Rhythm>\n");
    }
    xml.push_str("  </Rhythms>\n");
    xml.push_str("</GPIF>\n");
    xml
}

fn encode_curve(points: &[CurvePoint], unit_scale: f64) -> Option<(f64, f64, f64, f64, f64, f64, f64)> {
    if points.len() < 2 {
        return None;
    }
    let first = points.first()?;
    let last = points.last()?;
    let mid = &points[points.len() / 2];
    let to_off = |p: u8| (f64::from(p) / 12.0 * GP_CURVE_POSITION).clamp(0.0, GP_CURVE_POSITION);
    let to_val = |v: i8| f64::from(v) * unit_scale;
    Some((
        to_val(first.value),
        to_val(mid.value),
        to_val(last.value),
        to_off(first.position),
        to_off(mid.position),
        to_off(mid.position),
        to_off(last.position),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read_gp;

    #[test]
    fn gp7_write_round_trips_rich_song() {
        let mut song = Song::new_default();
        song.info.name = "GP7 Round Trip & <Test>".into();
        song.info.artist = "RustGuitar".into();
        song.headers[0].tempo = Tempo::quarter(138.0);
        song.headers[0].repeat_open = true;
        song.headers[0].marker = Some(Marker { title: "Verse".into(), color: Color::RED });
        song.tracks[0].offset = 2;
        song.tracks[0].lyrics = Lyrics { from: 1, text: "hel-lo world".into() };
        song.set_note(BeatRef { track: 0, measure: 0, beat: 0 }, 0, 1, 7);
        let n = &mut song.tracks[0].measures[0].beats[0].voices[0].notes[0];
        n.effect.vibrato = true;
        n.effect.palm_mute = true;
        n.effect.hammer = true;
        n.effect.bend = Some(Bend::full());
        song.tracks[0].measures[0].beats[0].text = Some("let ring".into());
        song.tracks[0].measures[0].beats[0].chord =
            Some(Chord { name: "Am".into(), first_fret: 1, strings: vec![Some(0), Some(1), Some(2), Some(2), Some(0), None] });

        let bytes = write_gp(&song).expect("write_gp");
        let back = read_gp(&bytes).expect("read_gp");
        assert_eq!(back.info.name, song.info.name);
        assert_eq!(back.info.artist, song.info.artist);
        assert_eq!(back.headers[0].tempo.value, 138.0);
        assert!(back.headers[0].repeat_open);
        assert_eq!(back.headers[0].marker.as_ref().unwrap().title, "Verse");
        assert_eq!(back.tracks[0].offset, 2);
        assert_eq!(back.tracks[0].lyrics.text, "hel-lo world");
        let bn = &back.tracks[0].measures[0].beats[0].voices[0].notes[0];
        assert_eq!((bn.string, bn.fret), (1, 7));
        assert!(bn.effect.vibrato && bn.effect.palm_mute && bn.effect.hammer && bn.effect.bend.is_some());
        assert_eq!(back.tracks[0].measures[0].beats[0].text.as_deref(), Some("let ring"));
        assert_eq!(back.tracks[0].measures[0].beats[0].chord.as_ref().unwrap().name, "Am");
    }
}
