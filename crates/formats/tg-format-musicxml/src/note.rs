//! `<note>` elements: one beat of one voice on one staff, with its grace
//! notes, and every technique the model stores.
//!
//! Where marks go:
//! * Note-attached marks (ties, slurs, slides, tuplets, articulations,
//!   bends, harmonics, strums, pick strokes, tapping/slap/pop) are written
//!   on every staff, so the notation and the tab both show them, as in
//!   Guitar Pro and MuseScore's linked staves.
//! * `<string>`/`<fret>` and the H/P marks of hammer-ons go on the tab
//!   staff only: MuseScore shows `<string>` on a normal staff as circled
//!   string numbers, which would clutter the notation.
//! * Effect lines (vibrato wavy lines) only on the first staff; the
//!   bracketed lines (P.M., let ring) are directions, see `direction.rs`.
//! * Chord-level marks (accents, staccato, trill, tremolo picking, pick
//!   stroke, tapping/slap/pop, slide in/out) are written once per chord, on
//!   its first note; per-note marks (ties, slides to the next note,
//!   bends, harmonics, strum arrows, palm mute) on each note.
//!
//! Element order follows the MusicXML 4.0 `note` content model exactly.

use crate::analysis::NoteInfo;
use crate::divisions::{dots, type_name};
use crate::drums;
use crate::part::{Ev, PartWriter, Stream};
use crate::pitch::{AccidentalState, Spelled, spell};
use crate::plan::StaffKind;
use crate::xml::{Dec, Xml};
use tg_model::{CurvePoint, GraceTransition, HarmonicKind, Note, NoteValue, PickStroke, Slide, StrokeDirection, VoiceDirection};

/// One `<bend>` element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum BendStep {
    /// Bent before the note is struck.
    Pre(f64),
    Bend(f64),
    Release(f64),
}

/// Turn a bend/whammy curve into MusicXML bend steps: a pre-bend if the
/// curve starts away from zero, then one step per monotonic stretch
/// (0 -> 4 -> 0 quarter tones = "bend a whole tone, release").
/// `unit` converts curve values to semitones; `releases` marks downward
/// steps as releases (string bends), otherwise they stay plain negative
/// bends (whammy dips).
pub(crate) fn bend_steps(points: &[CurvePoint], unit: f64, releases: bool) -> Vec<BendStep> {
    let mut vals: Vec<i32> = points.iter().map(|p| p.value as i32).collect();
    vals.dedup();
    let mut ext: Vec<i32> = Vec::with_capacity(vals.len());
    for v in vals {
        if let [.., a, b] = ext[..]
            && (b - a).signum() == (v - b).signum()
        {
            *ext.last_mut().unwrap_or(&mut 0) = v;
            continue;
        }
        ext.push(v);
    }
    let mut out = Vec::new();
    if let Some(&first) = ext.first()
        && first != 0
    {
        out.push(BendStep::Pre(first as f64 * unit));
    }
    for w in ext.windows(2) {
        let d = (w[1] - w[0]) as f64 * unit;
        out.push(if d < 0.0 && releases { BendStep::Release(d) } else { BendStep::Bend(d) });
    }
    out
}

/// Notations collected for one note, written in one `<notations>`.
#[derive(Default)]
struct Marks<'n> {
    tied: [Option<&'static str>; 2],
    slurs: [Option<(&'static str, usize)>; 3],
    tuplet: Option<(&'static str, usize)>,
    slides: [Option<(&'static str, usize)>; 3],
    arpeggiate: Option<&'static str>,
    // ornaments
    trill: Option<Option<&'static str>>,
    wavy: [Option<(&'static str, usize)>; 2],
    tremolo: Option<u8>,
    // technical
    bow: Option<&'static str>,
    harmonic: Option<bool>,
    string_fret: Option<(u8, u8)>,
    legato: [Option<(bool, &'static str, usize)>; 3],
    bends: Option<&'n [CurvePoint]>,
    whammy: Option<&'n [CurvePoint]>,
    tap: bool,
    slap: bool,
    pop: bool,
    // articulations
    accent: bool,
    strong_accent: bool,
    staccato: bool,
    slide_art: Option<&'static str>,
}

impl Marks<'_> {
    fn has_ornaments(&self) -> bool {
        self.trill.is_some() || self.wavy.iter().any(Option::is_some) || self.tremolo.is_some()
    }
    fn has_technical(&self) -> bool {
        self.bow.is_some()
            || self.harmonic.is_some()
            || self.string_fret.is_some()
            || self.legato.iter().any(Option::is_some)
            || self.bends.is_some()
            || self.whammy.is_some()
            || self.tap
            || self.slap
            || self.pop
    }
    fn has_articulations(&self) -> bool {
        self.accent || self.strong_accent || self.staccato || self.slide_art.is_some()
    }
    fn is_empty(&self) -> bool {
        self.tied.iter().all(Option::is_none)
            && self.slurs.iter().all(Option::is_none)
            && self.tuplet.is_none()
            && self.slides.iter().all(Option::is_none)
            && self.arpeggiate.is_none()
            && !self.has_ornaments()
            && !self.has_technical()
            && !self.has_articulations()
    }

    fn write(&self, x: &mut Xml) {
        if self.is_empty() {
            return;
        }
        x.start("notations", &[]);
        for t in self.tied.iter().flatten() {
            x.empty("tied", &[("type", t)]);
        }
        for (t, n) in self.slurs.iter().flatten() {
            x.empty("slur", &[("type", t), ("number", n)]);
        }
        if let Some((t, n)) = self.tuplet {
            x.empty("tuplet", &[("type", &t), ("number", &n)]);
        }
        for (t, n) in self.slides.iter().flatten() {
            x.empty("slide", &[("type", t), ("number", n), ("line-type", &"solid")]);
        }
        if self.has_ornaments() {
            x.start("ornaments", &[]);
            match self.trill {
                Some(Some(step)) => x.empty("trill-mark", &[("trill-step", &step)]),
                Some(None) => x.empty("trill-mark", &[]),
                None => {}
            }
            for (t, n) in self.wavy.iter().flatten() {
                x.empty("wavy-line", &[("type", t), ("number", n)]);
            }
            if let Some(marks) = self.tremolo {
                x.leaf("tremolo", &[("type", &"single")], marks);
            }
            x.end("ornaments");
        }
        if self.has_technical() {
            x.start("technical", &[]);
            if let Some(b) = self.bow {
                x.empty(b, &[]);
            }
            if let Some(natural) = self.harmonic {
                x.start("harmonic", &[]);
                x.empty(if natural { "natural" } else { "artificial" }, &[]);
                x.end("harmonic");
            }
            if let Some((s, f)) = self.string_fret {
                x.leaf("string", &[], s);
                x.leaf("fret", &[], f);
            }
            for &(hammer, t, n) in self.legato.iter().flatten() {
                let tag = if hammer { "hammer-on" } else { "pull-off" };
                if t == "start" {
                    x.leaf(tag, &[("type", &t), ("number", &n)], if hammer { "H" } else { "P" });
                } else {
                    x.empty(tag, &[("type", &t), ("number", &n)]);
                }
            }
            for (points, unit, releases, bar) in [(self.bends, 0.5, true, false), (self.whammy, 1.0, false, true)] {
                for step in points.map(|p| bend_steps(p, unit, releases)).unwrap_or_default() {
                    x.start("bend", &[]);
                    match step {
                        BendStep::Pre(a) => {
                            x.leaf("bend-alter", &[], Dec(a));
                            x.empty("pre-bend", &[]);
                        }
                        BendStep::Bend(a) => x.leaf("bend-alter", &[], Dec(a)),
                        BendStep::Release(a) => {
                            x.leaf("bend-alter", &[], Dec(a));
                            x.empty("release", &[]);
                        }
                    }
                    if bar {
                        x.empty("with-bar", &[]);
                    }
                    x.end("bend");
                }
            }
            if self.tap {
                x.leaf("tap", &[("hand", &"right")], "T");
            }
            if self.slap {
                x.leaf("other-technical", &[], "S");
            }
            if self.pop {
                x.leaf("other-technical", &[], "P");
            }
            x.end("technical");
        }
        if self.has_articulations() {
            x.start("articulations", &[]);
            if self.accent {
                x.empty("accent", &[]);
            }
            if self.strong_accent {
                x.empty("strong-accent", &[]);
            }
            if self.staccato {
                x.empty("staccato", &[]);
            }
            if let Some(a) = self.slide_art {
                x.empty(a, &[]);
            }
            x.end("articulations");
        }
        if let Some(d) = self.arpeggiate {
            x.empty("arpeggiate", &[("direction", &d)]);
        }
        x.end("notations");
    }
}

fn tremolo_marks(v: NoteValue) -> u8 {
    match v {
        NoteValue::Sixteenth => 2,
        NoteValue::ThirtySecond => 3,
        NoteValue::SixtyFourth => 4,
        _ => 1,
    }
}

/// Numbers for string-specific spanners, unique within MusicXML's 1..=16
/// so concurrent slides on different strings never collide: chain slides
/// use 1-7 (staff 1) and 8-14 (staff 2), grace slides 15/16.
fn slide_number(s: &Stream, string: u8) -> usize {
    (string.saturating_sub(1) as usize % 7) + 1 + s.si.min(1) * 7
}

fn grace_slide_number(s: &Stream) -> usize {
    15 + s.si.min(1)
}

/// Hammer-on/pull-off numbers (tab staff only): 1-8 per string for
/// note-to-note legato, 9-16 for a grace note hammered into its note.
fn legato_number(string: u8, grace: bool) -> usize {
    (string.saturating_sub(1) as usize % 8) + 1 + if grace { 8 } else { 0 }
}

impl PartWriter<'_> {
    fn sounding(&self, string: u8, fret: u8) -> i32 {
        self.track.string_value(string).unwrap_or(0) as i32 + fret as i32 + self.track.offset as i32
    }

    fn write_pitch(&self, x: &mut Xml, sp: Spelled) {
        x.start("pitch", &[]);
        x.leaf("step", &[], sp.step());
        if sp.alter != 0 {
            x.leaf("alter", &[], sp.alter);
        }
        x.leaf("octave", &[], sp.octave);
        x.end("pitch");
    }

    fn write_unpitched(&self, x: &mut Xml, key: u8) {
        let (letter, octave, _) = drums::display(key);
        x.start("unpitched", &[]);
        x.leaf("display-step", &[], crate::pitch::STEP_NAMES[letter as usize]);
        x.leaf("display-octave", &[], octave);
        x.end("unpitched");
    }

    fn write_voice(&self, x: &mut Xml, s: &Stream) {
        x.leaf("voice", &[], s.voice_no);
    }

    fn write_staff(&self, x: &mut Xml, s: &Stream) {
        if let Some(n) = s.staff_no {
            x.leaf("staff", &[], n);
        }
    }

    fn write_type(&self, x: &mut Xml, ev: &Ev) {
        let d = &ev.voice.duration;
        x.leaf("type", &[], type_name(d.value));
        for _ in 0..dots(d) {
            x.empty("dot", &[]);
        }
    }

    fn write_time_modification(&self, x: &mut Xml, ev: &Ev) {
        let div = ev.voice.duration.division;
        if !div.is_normal() && div.enters > 0 && div.times > 0 {
            x.start("time-modification", &[]);
            x.leaf("actual-notes", &[], div.enters);
            x.leaf("normal-notes", &[], div.times);
            x.end("time-modification");
        }
    }

    fn write_beams(&self, x: &mut Xml, ev: &Ev) {
        for (i, b) in ev.beams.iter().enumerate() {
            if let Some(name) = b.name() {
                x.leaf("beam", &[("number", &(i + 1))], name);
            }
        }
    }

    fn tuplet_mark(&self, ev: &Ev, s: &Stream) -> Option<(&'static str, usize)> {
        if ev.tuplet_start {
            Some(("start", s.number()))
        } else if ev.tuplet_stop {
            Some(("stop", s.number()))
        } else {
            None
        }
    }

    fn write_rest(&self, x: &mut Xml, s: &Stream, ev: &Ev) {
        x.start("note", &[]);
        x.empty("rest", &[]);
        x.leaf("duration", &[], self.timing.div(ev.len));
        self.write_voice(x, s);
        self.write_type(x, ev);
        self.write_time_modification(x, ev);
        self.write_staff(x, s);
        let marks = Marks { tuplet: self.tuplet_mark(ev, s), ..Default::default() };
        marks.write(x);
        x.end("note");
    }

    /// Write one beat of one voice (grace notes first, then the chord).
    pub(crate) fn write_event(&self, x: &mut Xml, s: &Stream, mi: usize, ev: &Ev, acc: &mut AccidentalState) {
        let voice = ev.voice;
        if !ev.sounding {
            self.write_rest(x, s, ev);
            return;
        }
        let percussion = s.kind == StaffKind::Percussion;
        let info = |ni: usize| self.ana.note(mi, ev.bi, s.v, ni);
        // Chord notes from low to high.
        let mut order: Vec<(i32, usize)> = voice
            .notes
            .iter()
            .enumerate()
            .filter(|(_, n)| self.playable(n))
            .map(|(ni, n)| (if percussion { n.fret as i32 } else { self.sounding(n.string, info(ni).fret) }, ni))
            .collect();
        order.sort_unstable();

        // Grace notes, as a grace chord in front of the beat.
        let mut first_grace = true;
        for &(_, ni) in &order {
            let note = &voice.notes[ni];
            let Some(g) = note.effect.grace else { continue };
            x.start("note", &[]);
            if g.on_beat {
                x.empty("grace", &[]);
            } else {
                x.empty("grace", &[("slash", &"yes")]);
            }
            if !first_grace {
                x.empty("chord", &[]);
            }
            first_grace = false;
            let sp = if percussion {
                self.write_unpitched(x, note.fret.min(127));
                None
            } else {
                let sp = spell(self.sounding(note.string, g.fret), self.key_of(mi));
                self.write_pitch(x, sp);
                Some(sp)
            };
            if percussion {
                x.empty("instrument", &[("id", &self.plan.instrument_id(Some(note.fret.min(127))))]);
            }
            self.write_voice(x, s);
            x.leaf("type", &[], "eighth");
            if let Some(sp) = sp.filter(|_| s.kind == StaffKind::Notation)
                && let Some(a) = acc.print(sp)
            {
                x.leaf("accidental", &[], a);
            }
            if g.dead {
                x.leaf("notehead", &[], "x");
            }
            self.write_staff(x, s);
            let mut m = Marks::default();
            match g.transition {
                GraceTransition::Hammer | GraceTransition::Bend => m.slurs[0] = Some(("start", s.number() + 2)),
                GraceTransition::Slide => m.slides[0] = Some(("start", grace_slide_number(s))),
                GraceTransition::None => {}
            }
            if s.kind == StaffKind::Tab {
                m.string_fret = Some((note.string, g.fret));
                if g.transition == GraceTransition::Hammer {
                    m.legato[0] = Some((info(ni).fret >= g.fret, "start", legato_number(note.string, true)));
                }
            }
            m.write(x);
            x.end("note");
        }

        // Chord-level marks, written on the first note.
        let any = |f: fn(&Note) -> bool| voice.notes.iter().any(f);
        let bi = self.ana.beat(mi, ev.bi, s.v);
        let lyric = (s.si == 0 && s.v == 0).then(|| self.ana.lyrics.get(&(mi, ev.bi))).flatten();
        let stem = match voice.direction {
            VoiceDirection::Up if s.kind != StaffKind::Tab => Some("up"),
            VoiceDirection::Down if s.kind != StaffKind::Tab => Some("down"),
            _ => None,
        };
        let arpeggiate = match ev.beat.stroke.direction {
            // Strumming down plays the low strings first: pitches rise.
            StrokeDirection::Down => Some("up"),
            StrokeDirection::Up => Some("down"),
            StrokeDirection::None => None,
        };

        for (k, &(_, ni)) in order.iter().enumerate() {
            let note = &voice.notes[ni];
            let ni_info: NoteInfo = info(ni);
            let fx = &note.effect;
            x.start("note", &[]);
            if k > 0 {
                x.empty("chord", &[]);
            }
            let mut spelled = None;
            if percussion {
                self.write_unpitched(x, note.fret.min(127));
            } else {
                let sp = spell(self.sounding(note.string, ni_info.fret), self.key_of(mi));
                self.write_pitch(x, sp);
                spelled = Some(sp);
            }
            x.leaf("duration", &[], self.timing.div(ev.len));
            if ni_info.tie_stop {
                x.empty("tie", &[("type", &"stop")]);
            }
            if ni_info.tie_start {
                x.empty("tie", &[("type", &"start")]);
            }
            if percussion {
                x.empty("instrument", &[("id", &self.plan.instrument_id(Some(note.fret.min(127))))]);
            }
            self.write_voice(x, s);
            self.write_type(x, ev);
            if let Some(sp) = spelled.filter(|_| s.kind == StaffKind::Notation && !ni_info.tie_stop)
                && let Some(a) = acc.print(sp)
            {
                x.leaf("accidental", &[], a);
            }
            self.write_time_modification(x, ev);
            if let Some(st) = stem {
                x.leaf("stem", &[], st);
            }
            let head = if fx.dead_note {
                Some("x")
            } else if percussion {
                drums::display(note.fret.min(127)).2
            } else {
                None
            };
            match (head, fx.ghost_note) {
                (h, true) => x.leaf("notehead", &[("parentheses", &"yes")], h.unwrap_or("normal")),
                (Some(h), false) => x.leaf("notehead", &[], h),
                (None, false) => {}
            }
            self.write_staff(x, s);
            if k == 0 {
                self.write_beams(x, ev);
            }

            let mut m = Marks::default();
            if ni_info.tie_stop {
                m.tied[0] = Some("stop");
            }
            if ni_info.tie_start {
                m.tied[1] = Some("start");
            }
            if k == 0 {
                if bi.slur_stop {
                    m.slurs[0] = Some(("stop", s.number()));
                }
                if bi.slur_start {
                    m.slurs[1] = Some(("start", s.number()));
                }
                m.tuplet = self.tuplet_mark(ev, s);
            }
            if let Some(g) = fx.grace
                && matches!(g.transition, GraceTransition::Hammer | GraceTransition::Bend)
            {
                m.slurs[2] = Some(("stop", s.number() + 2));
            }
            let sn = slide_number(s, note.string);
            let ln = legato_number(note.string, false);
            if fx.grace.is_some_and(|g| g.transition == GraceTransition::Slide) {
                m.slides[0] = Some(("stop", grace_slide_number(s)));
            }
            if ni_info.slide_stop {
                m.slides[1] = Some(("stop", sn));
            }
            if ni_info.slide_start {
                m.slides[2] = Some(("start", sn));
            }
            m.arpeggiate = arpeggiate;
            if k == 0 {
                m.trill = voice.notes.iter().find_map(|n| n.effect.trill.map(|t| (t, n))).map(|(t, n)| match t.fret.abs_diff(n.fret) {
                    1 => Some("half"),
                    2 => Some("whole"),
                    _ => None,
                });
                if s.si == 0 {
                    if bi.vibrato_start {
                        m.wavy[0] = Some(("start", s.number()));
                    }
                    if bi.vibrato_stop {
                        m.wavy[1] = Some(("stop", s.number()));
                    }
                }
                m.tremolo = voice.notes.iter().find_map(|n| n.effect.tremolo_picking).map(|t| tremolo_marks(t.duration.value));
                m.bow = match ev.beat.pick_stroke {
                    PickStroke::Up => Some("up-bow"),
                    PickStroke::Down => Some("down-bow"),
                    PickStroke::None => None,
                };
                m.tap = any(|n| n.effect.tapping);
                m.slap = any(|n| n.effect.slapping);
                m.pop = any(|n| n.effect.popping);
                m.accent = any(|n| n.effect.accentuated);
                m.strong_accent = any(|n| n.effect.heavy_accentuated);
                m.staccato = any(|n| n.effect.staccato);
                m.slide_art = voice.notes.iter().find_map(|n| match n.effect.slide {
                    Some(Slide::InFromBelow) => Some("scoop"),
                    Some(Slide::InFromAbove) => Some("plop"),
                    Some(Slide::OutDownward) => Some("falloff"),
                    Some(Slide::OutUpward) => Some("doit"),
                    _ => None,
                });
            }
            m.harmonic = fx.harmonic.map(|h| h.kind == HarmonicKind::Natural);
            m.bends = fx.bend.as_ref().map(|b| b.points.as_slice()).filter(|p| !p.is_empty());
            m.whammy = fx.tremolo_bar.as_ref().map(|b| b.points.as_slice()).filter(|p| !p.is_empty());
            if s.kind == StaffKind::Tab {
                m.string_fret = Some((note.string, ni_info.fret));
                if let Some(up) = ni_info.legato_stop {
                    m.legato[0] = Some((up, "stop", ln));
                }
                if let Some(g) = fx.grace.filter(|g| g.transition == GraceTransition::Hammer) {
                    m.legato[1] = Some((ni_info.fret >= g.fret, "stop", legato_number(note.string, true)));
                }
                if let Some(up) = ni_info.legato_start {
                    m.legato[2] = Some((up, "start", ln));
                }
            }
            m.write(x);

            if k == 0
                && let Some(l) = lyric
            {
                x.start("lyric", &[("number", &1)]);
                x.leaf("syllabic", &[], l.syllabic);
                x.leaf("text", &[], &l.text);
                x.end("lyric");
            }
            if fx.palm_mute {
                x.start("play", &[]);
                x.leaf("mute", &[], "palm");
                x.end("play");
            }
            x.end("note");
        }
    }

    fn key_of(&self, mi: usize) -> i8 {
        self.track.measures.get(mi).map_or(0, |m| m.key_signature.clamp(-7, 7))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pts(v: &[(u8, i8)]) -> Vec<CurvePoint> {
        v.iter().map(|&(p, v)| CurvePoint::new(p, v)).collect()
    }

    #[test]
    fn bend_curves() {
        assert_eq!(bend_steps(&pts(&[(0, 0), (3, 4), (12, 4)]), 0.5, true), vec![BendStep::Bend(2.0)]);
        assert_eq!(bend_steps(&pts(&[(0, 0), (3, 4), (6, 4), (9, 0)]), 0.5, true), vec![BendStep::Bend(2.0), BendStep::Release(-2.0)]);
        assert_eq!(bend_steps(&pts(&[(0, 4), (6, 0)]), 0.5, true), vec![BendStep::Pre(2.0), BendStep::Release(-2.0)]);
        assert_eq!(bend_steps(&pts(&[(0, 0), (2, 1), (4, 2), (12, 2)]), 0.5, true), vec![BendStep::Bend(1.0)]);
        // whammy dip: signed bends, no release
        assert_eq!(bend_steps(&pts(&[(0, 0), (6, -2), (12, 0)]), 1.0, false), vec![BendStep::Bend(-2.0), BendStep::Bend(2.0)]);
        assert!(bend_steps(&[], 0.5, true).is_empty());
    }
}
