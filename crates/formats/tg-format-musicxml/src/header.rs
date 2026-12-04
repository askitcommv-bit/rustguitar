//! Score header: prolog, work, identification, page defaults, the
//! visible title block (credits) and the part list.
//!
//! Song info is written twice on purpose: semantically (`<work-title>`,
//! `<creator>`, `<rights>`) so libraries and Guitar Pro pick it up as
//! metadata, and as positioned `<credit>`s so MuseScore and other
//! engravers print the same title block the app shows. The page is A4
//! with MuseScore's default staff size.

use crate::plan::PartPlan;
use crate::xml::{Dec, Xml};
use crate::{ExportOptions, drums};
use tg_model::{Channel, Song};

// A4 in tenths, at 7.0556 mm per 40 tenths (MuseScore's default staff).
const MM: f64 = 7.0556;
const TENTHS: f64 = 40.0;
const PAGE_W: f64 = 210.0 / MM * TENTHS;
const PAGE_H: f64 = 297.0 / MM * TENTHS;
const MARGIN: f64 = 10.0 / MM * TENTHS;

pub(crate) fn write(x: &mut Xml, song: &Song, opts: &ExportOptions, plans: &[PartPlan]) {
    x.raw("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\n");
    x.raw(
        "<!DOCTYPE score-partwise PUBLIC \"-//Recordare//DTD MusicXML 4.0 Partwise//EN\" \"http://www.musicxml.org/dtds/partwise.dtd\">\n",
    );
    x.start("score-partwise", &[("version", &"4.0")]);
    let info = &song.info;
    let name = info.name.trim();
    if !name.is_empty() {
        x.start("work", &[]);
        x.leaf("work-title", &[], name);
        x.end("work");
    }
    identification(x, song, opts);
    defaults(x);
    credits(x, song);
    part_list(x, song, plans);
}

fn identification(x: &mut Xml, song: &Song, opts: &ExportOptions) {
    let info = &song.info;
    x.start("identification", &[]);
    for (kind, value) in [("composer", &info.author), ("lyricist", &info.writer), ("transcriber", &info.transcriber)] {
        if !value.trim().is_empty() {
            x.leaf("creator", &[("type", &kind)], value.trim());
        }
    }
    if !info.copyright.trim().is_empty() {
        x.leaf("rights", &[], info.copyright.trim());
    }
    x.start("encoding", &[]);
    x.leaf("software", &[], opts.software.as_deref().unwrap_or("RustGuitar"));
    if let Some(date) = opts.encoding_date.as_deref().filter(|d| !d.is_empty()) {
        x.leaf("encoding-date", &[], date);
    }
    // Tell readers that every beam and accidental is written, so they use
    // them instead of recomputing. (System breaks are deliberately not
    // declared: by the spec that would mean "no break anywhere else", and
    // the app's line breaks are only occasional user choices.)
    x.empty("supports", &[("element", &"accidental"), ("type", &"yes")]);
    x.empty("supports", &[("element", &"beam"), ("type", &"yes")]);
    x.end("encoding");
    let fields = [("artist", &info.artist), ("album", &info.album), ("date", &info.date), ("comments", &info.comments)];
    if fields.iter().any(|(_, v)| !v.trim().is_empty()) {
        x.start("miscellaneous", &[]);
        for (name, value) in fields {
            if !value.trim().is_empty() {
                x.leaf("miscellaneous-field", &[("name", &name)], value.trim());
            }
        }
        x.end("miscellaneous");
    }
    x.end("identification");
}

fn defaults(x: &mut Xml) {
    x.start("defaults", &[]);
    x.start("scaling", &[]);
    x.leaf("millimeters", &[], MM);
    x.leaf("tenths", &[], Dec(TENTHS));
    x.end("scaling");
    x.start("page-layout", &[]);
    x.leaf("page-height", &[], Dec(PAGE_H));
    x.leaf("page-width", &[], Dec(PAGE_W));
    x.start("page-margins", &[("type", &"both")]);
    x.leaf("left-margin", &[], Dec(MARGIN));
    x.leaf("right-margin", &[], Dec(MARGIN));
    x.leaf("top-margin", &[], Dec(MARGIN));
    x.leaf("bottom-margin", &[], Dec(MARGIN * 2.0));
    x.end("page-margins");
    x.end("page-layout");
    x.end("defaults");
}

/// One positioned line of the title block.
struct Credit<'a> {
    kind: &'a str,
    text: String,
    x: f64,
    y: f64,
    justify: &'a str,
    valign: &'a str,
    size: u8,
}

fn credits(x: &mut Xml, song: &Song) {
    let info = &song.info;
    let t = |s: &String| s.trim().to_string();
    let top = PAGE_H - MARGIN;
    let center = PAGE_W / 2.0;
    let mut lines = Vec::new();
    let mut y = top;
    for (kind, text, size, step) in
        [("title", t(&info.name), 22, 50.0), ("subtitle", t(&info.artist), 15, 30.0), ("album", t(&info.album), 12, 25.0)]
    {
        if !text.is_empty() {
            lines.push(Credit { kind, text, x: center, y, justify: "center", valign: "top", size });
            y -= step;
        }
    }
    let by = y - 20.0;
    if !info.author.trim().is_empty() {
        lines.push(Credit {
            kind: "composer",
            text: format!("Music by {}", info.author.trim()),
            x: PAGE_W - MARGIN,
            y: by,
            justify: "right",
            valign: "bottom",
            size: 10,
        });
    }
    if !info.writer.trim().is_empty() {
        lines.push(Credit {
            kind: "lyricist",
            text: format!("Words by {}", info.writer.trim()),
            x: MARGIN,
            y: by,
            justify: "left",
            valign: "bottom",
            size: 10,
        });
    }
    if !info.copyright.trim().is_empty() {
        lines.push(Credit { kind: "rights", text: t(&info.copyright), x: center, y: MARGIN, justify: "center", valign: "bottom", size: 8 });
    }
    for c in lines {
        x.start("credit", &[("page", &1)]);
        x.leaf("credit-type", &[], c.kind);
        x.leaf(
            "credit-words",
            &[("default-x", &Dec(c.x)), ("default-y", &Dec(c.y)), ("justify", &c.justify), ("valign", &c.valign), ("font-size", &c.size)],
            &c.text,
        );
        x.end("credit");
    }
}

/// MusicXML standard sound id for a GM program (lets readers choose the
/// matching instrument, e.g. MuseScore's electric guitar or bass).
fn instrument_sound(program: u8) -> Option<&'static str> {
    Some(match program {
        0..=3 => "keyboard.piano",
        4 | 5 => "keyboard.piano.electric",
        6 => "keyboard.harpsichord",
        24 => "pluck.guitar.nylon-string",
        25 => "pluck.guitar.steel-string",
        26..=31 => "pluck.guitar.electric",
        32 => "pluck.bass.acoustic",
        35 => "pluck.bass.fretless",
        33 | 34 | 36..=39 => "pluck.bass.electric",
        104 => "pluck.sitar",
        105 => "pluck.banjo",
        106 => "pluck.shamisen",
        _ => return None,
    })
}

fn midi_instrument(x: &mut Xml, id: &str, midi_channel: u8, channel: Option<&Channel>, unpitched: Option<u8>) {
    x.start("midi-instrument", &[("id", &id)]);
    x.leaf("midi-channel", &[], midi_channel);
    if let Some(c) = channel {
        if !c.is_percussion() && c.bank > 0 {
            x.leaf("midi-bank", &[], c.bank as u16 + 1);
        }
        x.leaf("midi-program", &[], if c.is_percussion() { 1 } else { (c.program & 0x7F) + 1 });
    }
    if let Some(key) = unpitched {
        x.leaf("midi-unpitched", &[], key as u16 + 1);
    }
    if let Some(c) = channel {
        x.leaf("volume", &[], Dec(c.volume.min(127) as f64 / 127.0 * 100.0));
        x.leaf("pan", &[], Dec((c.balance.min(127) as f64 - 64.0) / 64.0 * 90.0));
    }
    x.end("midi-instrument");
}

fn part_list(x: &mut Xml, song: &Song, plans: &[PartPlan]) {
    x.start("part-list", &[]);
    for p in plans {
        let track = &song.tracks[p.track];
        x.start("score-part", &[("id", &p.id)]);
        let name = track.name.trim();
        x.leaf("part-name", &[], if name.is_empty() { format!("Track {}", p.track + 1) } else { name.to_string() });
        if p.is_percussion() {
            for &key in &p.drum_keys {
                x.start("score-instrument", &[("id", &p.instrument_id(Some(key)))]);
                x.leaf("instrument-name", &[], drums::name(key));
                x.leaf("instrument-sound", &[], "drum.group.set");
                x.end("score-instrument");
            }
            for &key in &p.drum_keys {
                midi_instrument(x, &p.instrument_id(Some(key)), 10, p.channel, Some(key));
            }
        } else {
            let id = p.instrument_id(None);
            x.start("score-instrument", &[("id", &id)]);
            let program = p.channel.map_or(25, |c| c.program & 0x7F);
            let instrument = p.channel.map(|c| c.name.trim()).filter(|n| !n.is_empty()).unwrap_or(tg_model::gm::instrument_name(program));
            x.leaf("instrument-name", &[], instrument);
            if let Some(sound) = instrument_sound(program) {
                x.leaf("instrument-sound", &[], sound);
            }
            x.end("score-instrument");
            midi_instrument(x, &id, p.midi_channel, p.channel, None);
        }
        x.end("score-part");
    }
    x.end("part-list");
}
