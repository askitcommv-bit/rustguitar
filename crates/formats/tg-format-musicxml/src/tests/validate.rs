//! Structural MusicXML 4.0 checker used by the tests.
//!
//! No XSD is available offline, so this checks what schema validation
//! would, plus the musical consistency a schema cannot see:
//! * well-formedness (parsed with quick-xml into a small tree);
//! * child element order of every container the exporter writes,
//!   following the MusicXML 4.0 content models, and no unknown elements;
//! * enumerated values (note types, beam values, kinds, bar styles, ...);
//! * timing: per measure the `<backup>`/`<forward>`/duration arithmetic
//!   never goes below zero or past the measure length, voices never
//!   overlap, chord notes share their duration;
//! * spanner pairing: every slur, tuplet, slide, hammer-on, wavy line,
//!   dash line, wedge and ending that starts also stops (per number), and
//!   ties balance per staff, voice and pitch;
//! * tab staves carry string/fret on every note, other staves never do.

use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::HashMap;

#[derive(Debug, Default, Clone)]
pub struct El {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<El>,
    pub text: String,
}

impl El {
    pub fn attr(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }
    pub fn child(&self, name: &str) -> Option<&El> {
        self.children.iter().find(|c| c.name == name)
    }
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a El> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }
    pub fn has(&self, name: &str) -> bool {
        self.child(name).is_some()
    }
    pub fn text_of(&self, name: &str) -> Option<&str> {
        self.child(name).map(|c| c.text.as_str())
    }
    /// All descendants named `name`, depth first.
    pub fn find_all<'a>(&'a self, name: &str, out: &mut Vec<&'a El>) {
        for c in &self.children {
            if c.name == name {
                out.push(c);
            }
            c.find_all(name, out);
        }
    }
    pub fn descendants(&self, name: &str) -> Vec<&El> {
        let mut v = Vec::new();
        self.find_all(name, &mut v);
        v
    }
}

pub fn parse(xml: &str) -> Result<El, String> {
    let mut r = Reader::from_str(xml);
    let mut stack: Vec<El> = Vec::new();
    let mut root: Option<El> = None;
    let start = |e: &quick_xml::events::BytesStart| -> Result<El, String> {
        let mut el = El { name: e.name().into_inner().to_string(), ..Default::default() };
        for a in e.attributes() {
            let a = a.map_err(|e| e.to_string())?;
            el.attrs.push((
                a.key.into_inner().to_string(),
                a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map_err(|e| e.to_string())?.into_owned(),
            ));
        }
        Ok(el)
    };
    loop {
        match r.read_event().map_err(|e| format!("at {}: {e}", r.buffer_position()))? {
            Event::Start(e) => stack.push(start(&e)?),
            Event::Empty(e) => {
                let el = start(&e)?;
                match stack.last_mut() {
                    Some(p) => p.children.push(el),
                    None => return Err("empty root".into()),
                }
            }
            Event::End(_) => {
                let mut el = stack.pop().ok_or("unbalanced end")?;
                el.text = el.text.trim().to_string();
                match stack.last_mut() {
                    Some(p) => p.children.push(el),
                    None if root.is_none() => root = Some(el),
                    None => return Err("two roots".into()),
                }
            }
            Event::Text(t) => {
                if let Some(p) = stack.last_mut() {
                    p.text.push_str(&t.xml10_content());
                } else if !t.trim().is_empty() {
                    return Err("text outside root".into());
                }
            }
            Event::GeneralRef(g) => {
                let s: &str = &g;
                let c = match s {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    _ => match g.resolve_char_ref().map_err(|e| e.to_string())? {
                        Some(c) => c,
                        None => return Err(format!("unknown entity &{s};")),
                    },
                };
                if let Some(p) = stack.last_mut() {
                    p.text.push(c);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err("unclosed elements".into());
    }
    root.ok_or_else(|| "no root".into())
}

/// Child order per container: groups in required order; names in one
/// group may appear in any order among themselves.
fn order(parent: &str) -> Option<&'static [&'static [&'static str]]> {
    Some(match parent {
        "score-partwise" => &[
            &["work"],
            &["movement-number"],
            &["movement-title"],
            &["identification"],
            &["defaults"],
            &["credit"],
            &["part-list"],
            &["part"],
        ],
        "work" => &[&["work-number"], &["work-title"], &["opus"]],
        "identification" => &[&["creator"], &["rights"], &["encoding"], &["source"], &["relation"], &["miscellaneous"]],
        "encoding" => &[&["encoding-date", "encoder", "software", "encoding-description", "supports"]],
        "miscellaneous" => &[&["miscellaneous-field"]],
        "defaults" => &[
            &["scaling"],
            &["concert-score"],
            &["page-layout"],
            &["system-layout"],
            &["staff-layout"],
            &["appearance"],
            &["music-font"],
            &["word-font"],
            &["lyric-font"],
            &["lyric-language"],
        ],
        "scaling" => &[&["millimeters"], &["tenths"]],
        "page-layout" => &[&["page-height"], &["page-width"], &["page-margins"]],
        "page-margins" => &[&["left-margin"], &["right-margin"], &["top-margin"], &["bottom-margin"]],
        "credit" => &[&["credit-type"], &["link"], &["bookmark"], &["credit-image", "credit-words", "credit-symbol"]],
        "part-list" => &[&["part-group", "score-part"]],
        "score-part" => &[
            &["identification"],
            &["part-link"],
            &["part-name"],
            &["part-name-display"],
            &["part-abbreviation"],
            &["part-abbreviation-display"],
            &["group"],
            &["score-instrument"],
            &["player"],
            &["midi-device", "midi-instrument"],
        ],
        "score-instrument" => {
            &[&["instrument-name"], &["instrument-abbreviation"], &["instrument-sound"], &["solo", "ensemble"], &["virtual-instrument"]]
        }
        "midi-instrument" => &[
            &["midi-channel"],
            &["midi-name"],
            &["midi-bank"],
            &["midi-program"],
            &["midi-unpitched"],
            &["volume"],
            &["pan"],
            &["elevation"],
        ],
        "part" => &[&["measure"]],
        "measure" => &[&[
            "note",
            "backup",
            "forward",
            "direction",
            "attributes",
            "harmony",
            "figured-bass",
            "print",
            "sound",
            "listening",
            "barline",
            "grouping",
            "link",
            "bookmark",
        ]],
        "attributes" => &[
            &["footnote"],
            &["level"],
            &["divisions"],
            &["key"],
            &["time"],
            &["staves"],
            &["part-symbol"],
            &["instruments"],
            &["clef"],
            &["staff-details"],
            &["transpose", "for-part"],
            &["directive"],
            &["measure-style"],
        ],
        "key" => &[&["cancel"], &["fifths"], &["mode"], &["key-octave"]],
        "time" => &[&["beats"], &["beat-type"]],
        "clef" => &[&["sign"], &["line"], &["clef-octave-change"]],
        "staff-details" => &[&["staff-type"], &["staff-lines"], &["line-detail"], &["staff-tuning"], &["capo"], &["staff-size"]],
        "staff-tuning" => &[&["tuning-step"], &["tuning-alter"], &["tuning-octave"]],
        "barline" => {
            &[&["bar-style"], &["footnote"], &["level"], &["wavy-line"], &["segno"], &["coda"], &["fermata"], &["ending"], &["repeat"]]
        }
        "direction" => &[&["direction-type"], &["offset"], &["footnote"], &["level"], &["voice"], &["staff"], &["sound"], &["listening"]],
        "direction-type" => &[&[
            "rehearsal",
            "segno",
            "coda",
            "words",
            "symbol",
            "wedge",
            "dynamics",
            "dashes",
            "bracket",
            "pedal",
            "metronome",
            "octave-shift",
            "other-direction",
        ]],
        "metronome" => &[&["beat-unit"], &["beat-unit-dot"], &["beat-unit-tied"], &["per-minute"]],
        "sound" => &[&["instrument-change", "midi-device", "midi-instrument", "play"], &["swing"], &["offset"]],
        "swing" => &[&["straight", "first"], &["second"], &["swing-type"], &["swing-style"]],
        "dynamics" => &[&["p", "pp", "ppp", "pppp", "f", "ff", "fff", "ffff", "mp", "mf", "sf", "sfz", "fp", "other-dynamics"]],
        "harmony" => &[
            &["root", "numeral", "function"],
            &["kind"],
            &["inversion"],
            &["bass"],
            &["degree"],
            &["footnote"],
            &["level"],
            &["frame"],
            &["offset"],
            &["staff"],
        ],
        "root" => &[&["root-step"], &["root-alter"]],
        "bass" => &[&["bass-separator"], &["bass-step"], &["bass-alter"]],
        "degree" => &[&["degree-value"], &["degree-alter"], &["degree-type"]],
        "frame" => &[&["frame-strings"], &["frame-frets"], &["first-fret"], &["frame-note"]],
        "frame-note" => &[&["string"], &["fret"], &["fingering"], &["barre"]],
        "backup" => &[&["duration"], &["footnote"], &["level"]],
        "forward" => &[&["duration"], &["footnote"], &["level"], &["voice"], &["staff"]],
        "note" => &[
            &["grace", "cue"],
            &["chord"],
            &["pitch", "unpitched", "rest"],
            &["duration"],
            &["tie"],
            &["instrument"],
            &["footnote"],
            &["level"],
            &["voice"],
            &["type"],
            &["dot"],
            &["accidental"],
            &["time-modification"],
            &["stem"],
            &["notehead"],
            &["notehead-text"],
            &["staff"],
            &["beam"],
            &["notations"],
            &["lyric"],
            &["play"],
            &["listen"],
        ],
        "pitch" => &[&["step"], &["alter"], &["octave"]],
        "unpitched" | "rest" => &[&["display-step"], &["display-octave"]],
        "time-modification" => &[&["actual-notes"], &["normal-notes"], &["normal-type"], &["normal-dot"]],
        "notations" => &[
            &["footnote"],
            &["level"],
            &[
                "tied",
                "slur",
                "tuplet",
                "glissando",
                "slide",
                "ornaments",
                "technical",
                "articulations",
                "dynamics",
                "fermata",
                "arpeggiate",
                "non-arpeggiate",
                "accidental-mark",
                "other-notation",
            ],
        ],
        "ornaments" => &[
            &["trill-mark", "turn", "shake", "wavy-line", "mordent", "inverted-mordent", "tremolo", "other-ornament"],
            &["accidental-mark"],
        ],
        "technical" => &[&[
            "up-bow",
            "down-bow",
            "harmonic",
            "open-string",
            "fingering",
            "pluck",
            "fret",
            "string",
            "hammer-on",
            "pull-off",
            "bend",
            "tap",
            "other-technical",
        ]],
        "harmonic" => &[&["natural", "artificial"], &["base-pitch", "touching-pitch", "sounding-pitch"]],
        "bend" => &[&["bend-alter"], &["pre-bend", "release"], &["with-bar"]],
        "articulations" => &[&[
            "accent",
            "strong-accent",
            "staccato",
            "tenuto",
            "detached-legato",
            "staccatissimo",
            "spiccato",
            "scoop",
            "plop",
            "doit",
            "falloff",
            "breath-mark",
            "caesura",
            "stress",
            "unstress",
            "soft-accent",
            "other-articulation",
        ]],
        "lyric" => &[&["syllabic"], &["text"], &["extend"], &["end-line", "end-paragraph"]],
        "play" => &[&["ipa", "mute", "semi-pitched", "other-play"]],
        _ => return None,
    })
}

/// Allowed text values of enumerated leaf elements.
fn enumeration(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "type" | "beat-unit" | "swing-type" => {
            &["1024th", "512th", "256th", "128th", "64th", "32nd", "16th", "eighth", "quarter", "half", "whole", "breve", "long"]
        }
        "stem" => &["down", "up", "double", "none"],
        "accidental" => &["sharp", "natural", "flat", "double-sharp", "flat-flat"],
        "notehead" => &["slash", "triangle", "diamond", "square", "cross", "x", "circle-x", "inverted triangle", "normal", "none"],
        "beam" => &["begin", "continue", "end", "forward hook", "backward hook"],
        "syllabic" => &["single", "begin", "end", "middle"],
        "step" | "root-step" | "bass-step" | "display-step" | "tuning-step" => &["A", "B", "C", "D", "E", "F", "G"],
        "degree-type" => &["add", "alter", "subtract"],
        "bar-style" => {
            &["regular", "dotted", "dashed", "heavy", "light-light", "light-heavy", "heavy-light", "heavy-heavy", "tick", "short", "none"]
        }
        "sign" => &["G", "F", "C", "percussion", "TAB", "jianpu", "none"],
        "mute" => &[
            "on",
            "off",
            "palm",
            "straight",
            "cup",
            "harmon-no-stem",
            "harmon-stem",
            "bucket",
            "plunger",
            "hat",
            "solotone",
            "practice",
            "stop-mute",
            "stop-hand",
            "echo",
        ],
        "kind" => &[
            "major",
            "minor",
            "augmented",
            "diminished",
            "dominant",
            "major-seventh",
            "minor-seventh",
            "diminished-seventh",
            "augmented-seventh",
            "half-diminished",
            "major-minor",
            "major-sixth",
            "minor-sixth",
            "dominant-ninth",
            "major-ninth",
            "minor-ninth",
            "dominant-11th",
            "major-11th",
            "minor-11th",
            "dominant-13th",
            "major-13th",
            "minor-13th",
            "suspended-second",
            "suspended-fourth",
            "Neapolitan",
            "Italian",
            "French",
            "German",
            "pedal",
            "power",
            "Tristan",
            "other",
            "none",
        ],
        _ => return None,
    })
}

/// Elements that must have no element children.
const LEAVES: &[&str] = &[
    "work-title",
    "creator",
    "rights",
    "software",
    "encoding-date",
    "supports",
    "miscellaneous-field",
    "millimeters",
    "tenths",
    "page-height",
    "page-width",
    "left-margin",
    "right-margin",
    "top-margin",
    "bottom-margin",
    "credit-type",
    "credit-words",
    "part-name",
    "instrument-name",
    "instrument-sound",
    "midi-channel",
    "midi-bank",
    "midi-program",
    "midi-unpitched",
    "volume",
    "pan",
    "print",
    "divisions",
    "fifths",
    "mode",
    "beats",
    "beat-type",
    "staves",
    "sign",
    "line",
    "clef-octave-change",
    "staff-lines",
    "tuning-step",
    "tuning-alter",
    "tuning-octave",
    "capo",
    "bar-style",
    "ending",
    "repeat",
    "offset",
    "voice",
    "staff",
    "rehearsal",
    "words",
    "wedge",
    "dashes",
    "beat-unit",
    "beat-unit-dot",
    "per-minute",
    "straight",
    "first",
    "second",
    "swing-type",
    "p",
    "pp",
    "ppp",
    "pppp",
    "f",
    "ff",
    "fff",
    "ffff",
    "mp",
    "mf",
    "root-step",
    "root-alter",
    "kind",
    "bass-step",
    "bass-alter",
    "degree-value",
    "degree-alter",
    "degree-type",
    "frame-strings",
    "frame-frets",
    "first-fret",
    "string",
    "fret",
    "duration",
    "grace",
    "chord",
    "step",
    "alter",
    "octave",
    "display-step",
    "display-octave",
    "tie",
    "instrument",
    "type",
    "dot",
    "accidental",
    "actual-notes",
    "normal-notes",
    "stem",
    "notehead",
    "beam",
    "tied",
    "slur",
    "tuplet",
    "slide",
    "arpeggiate",
    "trill-mark",
    "wavy-line",
    "tremolo",
    "up-bow",
    "down-bow",
    "natural",
    "artificial",
    "hammer-on",
    "pull-off",
    "bend-alter",
    "pre-bend",
    "release",
    "with-bar",
    "tap",
    "other-technical",
    "accent",
    "strong-accent",
    "staccato",
    "scoop",
    "plop",
    "doit",
    "falloff",
    "syllabic",
    "text",
    "mute",
];

const START_STOP: &[&str] = &["start", "stop"];

/// Attribute enumerations: (element, attribute, allowed).
fn attr_enum(el: &str, attr: &str) -> Option<&'static [&'static str]> {
    Some(match (el, attr) {
        ("tie" | "slur" | "tuplet" | "slide" | "dashes" | "hammer-on" | "pull-off", "type") => START_STOP,
        ("tied", "type") => &["start", "stop", "continue", "let-ring"],
        ("wavy-line", "type") => &["start", "stop", "continue"],
        ("wedge", "type") => &["crescendo", "diminuendo", "stop", "continue"],
        ("ending", "type") => &["start", "stop", "discontinue"],
        ("repeat", "direction") => &["forward", "backward"],
        ("arpeggiate", "direction") => &["up", "down"],
        ("barline", "location") => &["right", "left", "middle"],
        ("direction", "placement") => &["above", "below"],
        ("tremolo", "type") => &["start", "stop", "single", "unmeasured"],
        ("grace", "slash") | ("rest", "measure") | ("notehead", "parentheses") | ("print", "new-system") => &["yes", "no"],
        ("harmony", "print-frame") | ("metronome", "parentheses") | ("offset", "sound") => &["yes", "no"],
        ("trill-mark", "trill-step") => &["whole", "half", "unison"],
        ("tap", "hand") => &["left", "right"],
        _ => return None,
    })
}

fn check_structure(el: &El, path: &str, errors: &mut Vec<String>) {
    let here = format!("{path}/{}", el.name);
    if let Some(groups) = order(&el.name) {
        let rank = |n: &str| groups.iter().position(|g| g.contains(&n));
        let mut last = 0;
        for c in &el.children {
            match rank(&c.name) {
                None => errors.push(format!("{here}: unexpected child <{}>", c.name)),
                Some(r) if r < last => errors.push(format!("{here}: <{}> out of order", c.name)),
                Some(r) => last = r,
            }
        }
    } else if LEAVES.contains(&el.name.as_str()) {
        if !el.children.is_empty() {
            errors.push(format!("{here}: leaf has children"));
        }
    } else {
        errors.push(format!("{here}: unknown element"));
    }
    if let Some(allowed) = enumeration(&el.name)
        && !allowed.contains(&el.text.as_str())
    {
        errors.push(format!("{here}: bad value {:?}", el.text));
    }
    for (k, v) in &el.attrs {
        if let Some(allowed) = attr_enum(&el.name, k)
            && !allowed.contains(&v.as_str())
        {
            errors.push(format!("{here}@{k}: bad value {v:?}"));
        }
        if k == "number"
            && matches!(
                el.name.as_str(),
                "slur" | "tuplet" | "slide" | "wavy-line" | "dashes" | "hammer-on" | "pull-off" | "wedge" | "beam"
            )
            && !v.parse::<u8>().is_ok_and(|n| (1..=16).contains(&n))
        {
            errors.push(format!("{here}@number: {v:?} not in 1..=16"));
        }
    }
    match el.name.as_str() {
        "duration" | "divisions" if !el.text.parse::<i64>().is_ok_and(|d| d > 0) => {
            errors.push(format!("{here}: not a positive integer: {:?}", el.text))
        }
        "octave" | "display-octave" | "tuning-octave" if !el.text.parse::<i32>().is_ok_and(|o| (0..=9).contains(&o)) => {
            errors.push(format!("{here}: octave {:?}", el.text))
        }
        "fifths" if !el.text.parse::<i32>().is_ok_and(|f| (-7..=7).contains(&f)) => errors.push(format!("{here}: fifths {:?}", el.text)),
        "string" | "staff-lines" | "frame-strings" | "frame-frets" if !el.text.parse::<u32>().is_ok_and(|s| s >= 1) => {
            errors.push(format!("{here}: {:?}", el.text))
        }
        "ending" => {
            let n = el.attr("number").unwrap_or("");
            if n.is_empty() || !n.split(", ").all(|p| p.parse::<u32>().is_ok_and(|x| x >= 1)) {
                errors.push(format!("{here}: ending number {n:?}"));
            }
        }
        _ => {}
    }
    for c in &el.children {
        check_structure(c, &here, errors);
    }
}

/// Opens and closes of numbered spanners, per part.
#[derive(Default)]
struct Spanners {
    open: HashMap<(String, String), u32>,
}

impl Spanners {
    fn event(&mut self, kind: &str, number: &str, t: &str, where_: &str, errors: &mut Vec<String>) {
        let key = (kind.to_string(), number.to_string());
        let n = self.open.entry(key).or_default();
        match t {
            "start" | "crescendo" | "diminuendo" => {
                if *n > 0 {
                    errors.push(format!("{where_}: {kind} {number} started twice"));
                }
                *n += 1;
            }
            "stop" | "discontinue" => {
                if *n == 0 {
                    errors.push(format!("{where_}: {kind} {number} stopped but not started"));
                } else {
                    *n -= 1;
                }
            }
            _ => {}
        }
    }
    fn finish(&self, part: &str, errors: &mut Vec<String>) {
        for ((k, n), c) in &self.open {
            if *c > 0 {
                errors.push(format!("{part}: {k} {n} never stopped"));
            }
        }
    }
}

/// Statistics of a checked document.
#[derive(Debug, Default)]
pub struct Report {
    pub errors: Vec<String>,
    pub parts: usize,
    pub measures: usize,
    pub notes: usize,
    /// Measures where no voice reaches the barline (allowed: incomplete
    /// measures exist in real files).
    pub short_measures: usize,
}

fn pitch_key(n: &El) -> String {
    if let Some(p) = n.child("pitch") {
        format!("{}{}{}", p.text_of("step").unwrap_or(""), p.text_of("alter").unwrap_or("0"), p.text_of("octave").unwrap_or(""))
    } else if let Some(u) = n.child("unpitched") {
        format!("u{}{}", u.text_of("display-step").unwrap_or(""), u.text_of("display-octave").unwrap_or(""))
    } else {
        String::new()
    }
}

fn int(el: Option<&El>, name: &str) -> Option<i64> {
    el?.text_of(name)?.parse().ok()
}

pub fn check(xml: &str) -> Report {
    let mut rep = Report::default();
    let root = match parse(xml) {
        Ok(r) => r,
        Err(e) => {
            rep.errors.push(format!("not well-formed: {e}"));
            return rep;
        }
    };
    if root.name != "score-partwise" || root.attr("version") != Some("4.0") {
        rep.errors.push("root must be <score-partwise version=\"4.0\">".into());
    }
    check_structure(&root, "", &mut rep.errors);

    let ids: Vec<&str> = root.child("part-list").map(|pl| pl.all("score-part").filter_map(|p| p.attr("id")).collect()).unwrap_or_default();
    let parts: Vec<&El> = root.all("part").collect();
    if parts.is_empty() {
        rep.errors.push("no part".into());
    }
    if parts.iter().map(|p| p.attr("id").unwrap_or("")).collect::<Vec<_>>() != ids {
        rep.errors.push("part ids do not match the part-list".into());
    }
    let measure_counts: Vec<usize> = parts.iter().map(|p| p.all("measure").count()).collect();
    if measure_counts.windows(2).any(|w| w[0] != w[1]) {
        rep.errors.push(format!("parts have different measure counts {measure_counts:?}"));
    }
    rep.parts = parts.len();

    for part in parts {
        let pid = part.attr("id").unwrap_or("?").to_string();
        let mut divisions = 0i64;
        let (mut beats, mut beat_type) = (4i64, 4i64);
        let mut staves = 1usize;
        let mut tab_staff: Vec<bool> = vec![false; 9];
        let mut spans = Spanners::default();
        let mut ties: HashMap<String, i64> = HashMap::new();
        let mut beam_open: HashMap<String, bool> = HashMap::new();
        for (mi, m) in part.all("measure").enumerate() {
            rep.measures += 1;
            let at = format!("{pid} m{}", mi + 1);
            if m.attr("number") != Some(&(mi + 1).to_string()) {
                rep.errors.push(format!("{at}: measure number {:?}", m.attr("number")));
            }
            if let Some(a) = m.child("attributes") {
                if let Some(d) = int(Some(a), "divisions") {
                    divisions = d;
                }
                if let Some(t) = a.child("time") {
                    beats = int(Some(t), "beats").unwrap_or(4);
                    beat_type = int(Some(t), "beat-type").unwrap_or(4);
                }
                if let Some(s) = int(Some(a), "staves") {
                    staves = s as usize;
                }
                for c in a.all("clef") {
                    let n: usize = c.attr("number").and_then(|n| n.parse().ok()).unwrap_or(1);
                    if n < tab_staff.len() {
                        tab_staff[n] = c.text_of("sign") == Some("TAB");
                    }
                }
            }
            if divisions == 0 {
                rep.errors.push(format!("{at}: no divisions before the first note"));
                break;
            }
            let mlen4 = beats * divisions * 4;
            if mlen4 % beat_type != 0 {
                rep.errors.push(format!("{at}: measure length not integral"));
            }
            let mlen = mlen4 / beat_type;
            let mut cursor = 0i64;
            let mut max_cursor = 0i64;
            let mut voice_end: HashMap<String, i64> = HashMap::new();
            let mut last: Option<(i64, i64, String)> = None; // (start, duration, voice) of the last non-chord note
            for c in &m.children {
                match c.name.as_str() {
                    "backup" => {
                        cursor -= int(Some(c), "duration").unwrap_or(0);
                        if cursor < 0 {
                            rep.errors.push(format!("{at}: backup before measure start"));
                        }
                    }
                    "forward" => {
                        cursor += int(Some(c), "duration").unwrap_or(0);
                        let v = c.text_of("voice").unwrap_or("1").to_string();
                        let e = voice_end.entry(v).or_default();
                        *e = (*e).max(cursor);
                    }
                    "note" => {
                        rep.notes += 1;
                        let voice = c.text_of("voice").unwrap_or("").to_string();
                        if voice.is_empty() {
                            rep.errors.push(format!("{at}: note without voice"));
                        }
                        let staff: usize = c.text_of("staff").and_then(|s| s.parse().ok()).unwrap_or(1);
                        if staff > staves {
                            rep.errors.push(format!("{at}: staff {staff} > {staves}"));
                        }
                        let grace = c.has("grace");
                        let dur = int(Some(c), "duration");
                        if grace && dur.is_some() {
                            rep.errors.push(format!("{at}: grace note with duration"));
                        }
                        if !grace {
                            let Some(d) = dur else {
                                rep.errors.push(format!("{at}: note without duration"));
                                continue;
                            };
                            if c.has("chord") {
                                match &last {
                                    Some((_, ld, lv)) if *ld == d && *lv == voice => {}
                                    _ => rep.errors.push(format!("{at}: chord note does not match the previous note")),
                                }
                            } else {
                                if voice_end.get(&voice).copied().unwrap_or(0) > cursor {
                                    rep.errors.push(format!("{at}: voice {voice} overlaps itself"));
                                }
                                last = Some((cursor, d, voice.clone()));
                                cursor += d;
                                voice_end.insert(voice.clone(), cursor);
                            }
                        }
                        // Tab staves: string/fret on every pitched note, and only there.
                        let technical = c.child("notations").and_then(|n| n.child("technical"));
                        let has_sf = technical.is_some_and(|t| t.has("string") && t.has("fret"));
                        let has_string = technical.is_some_and(|t| t.has("string") || t.has("fret"));
                        let is_tab = tab_staff.get(staff).copied().unwrap_or(false);
                        if c.has("pitch") && is_tab && !has_sf {
                            rep.errors.push(format!("{at}: tab note without string/fret"));
                        }
                        if !is_tab && has_string {
                            rep.errors.push(format!("{at}: string/fret on a non-tab staff"));
                        }
                        if c.has("rest") && c.has("lyric") {
                            rep.errors.push(format!("{at}: lyric on a rest"));
                        }
                        // Ties balance per staff, voice and pitch.
                        let tk = format!("{staff}/{voice}/{}", pitch_key(c));
                        for t in c.all("tie") {
                            *ties.entry(tk.clone()).or_default() += if t.attr("type") == Some("start") { 1 } else { -1 };
                        }
                        // Beams: begin ... end per staff, voice and level.
                        for b in c.all("beam") {
                            let key = format!("{staff}/{voice}/{}", b.attr("number").unwrap_or("1"));
                            let open = beam_open.entry(key).or_default();
                            match b.text.as_str() {
                                "begin" if *open => rep.errors.push(format!("{at}: beam begins twice")),
                                "begin" => *open = true,
                                "continue" if !*open => rep.errors.push(format!("{at}: beam continues without begin")),
                                "end" if !*open => rep.errors.push(format!("{at}: beam ends without begin")),
                                "end" => *open = false,
                                _ => {}
                            }
                        }
                        if let Some(n) = c.child("notations") {
                            for s in &n.children {
                                if matches!(s.name.as_str(), "slur" | "tuplet" | "slide") {
                                    spans.event(
                                        &s.name,
                                        s.attr("number").unwrap_or("1"),
                                        s.attr("type").unwrap_or(""),
                                        &at,
                                        &mut rep.errors,
                                    );
                                }
                            }
                            for group in ["ornaments", "technical"] {
                                for s in n.all(group).flat_map(|g| g.children.iter()) {
                                    if matches!(s.name.as_str(), "wavy-line" | "hammer-on" | "pull-off") {
                                        spans.event(
                                            &s.name,
                                            s.attr("number").unwrap_or("1"),
                                            s.attr("type").unwrap_or(""),
                                            &at,
                                            &mut rep.errors,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    "direction" => {
                        for dt in c.all("direction-type") {
                            for s in &dt.children {
                                if matches!(s.name.as_str(), "dashes" | "wedge") {
                                    spans.event(
                                        &s.name,
                                        s.attr("number").unwrap_or("1"),
                                        s.attr("type").unwrap_or(""),
                                        &at,
                                        &mut rep.errors,
                                    );
                                }
                            }
                        }
                    }
                    "barline" => {
                        if let Some(e) = c.child("ending") {
                            spans.event("ending", "", e.attr("type").unwrap_or(""), &at, &mut rep.errors);
                        }
                    }
                    _ => {}
                }
                if cursor > mlen {
                    rep.errors.push(format!("{at}: content runs past the barline ({cursor} > {mlen})"));
                }
                max_cursor = max_cursor.max(cursor);
            }
            if max_cursor < mlen {
                rep.short_measures += 1;
            }
        }
        spans.finish(&pid, &mut rep.errors);
        for (k, v) in ties {
            if v != 0 {
                rep.errors.push(format!("{pid}: ties unbalanced for {k} ({v:+})"));
            }
        }
        for (k, open) in beam_open {
            if open {
                rep.errors.push(format!("{pid}: beam {k} never ended"));
            }
        }
    }
    rep
}
