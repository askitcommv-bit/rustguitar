//! One `<part>`: measures, attributes, barlines and the voice streams.
//!
//! Inside a measure every staff/voice is written as its own stream, one
//! after the other, rewinding with `<backup>`:
//!
//! ```text
//! staff 1 voice 1 | backup | staff 1 voice 2 | backup | staff 2 voice 5 | backup | staff 2 voice 6
//! ```
//!
//! Each staff gets its own voice numbers (1-2 on staff 1, 5-6 on staff 2,
//! MuseScore's convention) so readers never merge the notation and tab
//! copies of a voice. Gaps inside a voice become `<forward>`. A note that
//! overlaps the next beat of its voice or the barline is shortened so
//! every stream adds up exactly; the measure can never overflow.
//!
//! Directions and chord symbols are interleaved into the first stream of
//! the measure at their position; one that falls where that stream has no
//! note onset is written with an `<offset>`.

use crate::analysis::{Dir, DirKind, TrackAnalysis};
use crate::divisions::{Timing, beam_levels, ticks};
use crate::pitch::{self, AccidentalState};
use crate::plan::{PartPlan, StaffKind};
use crate::xml::Xml;
use tg_model::{Beat, Measure, MeasureHeader, NoteValue, QUARTER, Song, Tick, TimeSignature, Track, TripletFeel, Voice};

/// Beam value of one level on one note.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Beam {
    #[default]
    None,
    Begin,
    Continue,
    End,
    ForwardHook,
    BackwardHook,
}

impl Beam {
    pub fn name(self) -> Option<&'static str> {
        Some(match self {
            Beam::None => return None,
            Beam::Begin => "begin",
            Beam::Continue => "continue",
            Beam::End => "end",
            Beam::ForwardHook => "forward hook",
            Beam::BackwardHook => "backward hook",
        })
    }
}

/// One beat of one voice inside a measure, ready to write.
pub(crate) struct Ev<'m> {
    pub bi: usize,
    pub beat: &'m Beat,
    pub voice: &'m Voice,
    /// Offset from the measure start.
    pub off: Tick,
    /// Written length (the model duration, shortened if it would overlap).
    pub len: Tick,
    /// Has at least one note that can be written (see
    /// [`PartWriter::playable`]); otherwise the beat is written as a rest.
    pub sounding: bool,
    pub tuplet_start: bool,
    pub tuplet_stop: bool,
    pub beams: [Beam; 4],
}

/// The staff/voice a stream belongs to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stream {
    /// 0-based staff index in the part.
    pub si: usize,
    /// Model voice (0 or 1).
    pub v: usize,
    pub kind: StaffKind,
    /// MusicXML `<voice>`.
    pub voice_no: usize,
    /// MusicXML `<staff>`, `None` in single-staff parts.
    pub staff_no: Option<usize>,
}

impl Stream {
    /// Number for slurs, tuplets and wavy lines of this stream; distinct per
    /// staff and voice so concurrent ones never collide (1..=8).
    pub fn number(&self) -> usize {
        self.si * 4 + self.v + 1
    }
}

/// Alternate-ending marks per measure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct EndingMarks {
    /// Ending numbers ("1, 2") starting at this measure.
    pub start: Option<String>,
    /// ("stop" | "discontinue", numbers) ending at this measure.
    pub stop: Option<(&'static str, String)>,
}

/// Group the measures' alternate-ending masks into endings: a run of
/// consecutive measures with the same mask is one ending bracket. It is
/// closed with a hook ("stop") when it ends with a repeat back, and left
/// open ("discontinue") when the music carries on (the last ending).
pub(crate) fn endings(headers: &[MeasureHeader]) -> Vec<EndingMarks> {
    let mut out = vec![EndingMarks::default(); headers.len()];
    let mut i = 0;
    while i < headers.len() {
        let mask = headers[i].repeat_alternative;
        if mask == 0 {
            i += 1;
            continue;
        }
        let mut j = i;
        while j + 1 < headers.len()
            && headers[j + 1].repeat_alternative == mask
            && !headers[j + 1].repeat_open
            && headers[j].repeat_close == 0
        {
            j += 1;
        }
        let numbers = (0..16).filter(|b| mask & (1 << b) != 0).map(|b| (b + 1).to_string()).collect::<Vec<_>>().join(", ");
        out[i].start = Some(numbers.clone());
        out[j].stop = Some((if headers[j].repeat_close > 0 { "stop" } else { "discontinue" }, numbers));
        i = j + 1;
    }
    out
}

/// Tuplet brackets: consecutive notes/rests of the same ratio form a group
/// that closes once it fills `times` units of its first note value
/// (3 triplet eighths = 2 eighths), or at a ratio change or gap.
fn mark_tuplets(evs: &mut [Ev]) {
    let mut i = 0;
    while i < evs.len() {
        let d = evs[i].voice.duration;
        if d.division.is_normal() || d.division.enters == 0 || d.division.times == 0 {
            i += 1;
            continue;
        }
        let full = d.division.times as Tick * d.value.ticks();
        let mut acc = 0;
        let mut j = i;
        loop {
            acc += ticks(&evs[j].voice.duration);
            let k = j + 1;
            if acc >= full || k >= evs.len() || evs[k].voice.duration.division != d.division || evs[k].off != evs[j].off + evs[j].len {
                break;
            }
            j = k;
        }
        if j > i {
            evs[i].tuplet_start = true;
            evs[j].tuplet_stop = true;
        }
        i = j + 1;
    }
}

/// Explicit beams: eighths and shorter are beamed within one beat group
/// (a quarter, or a dotted quarter in compound meters such as 6/8 and
/// 12/8), broken by rests and gaps. Secondary beams join notes that share
/// them; a lone short note gets a hook pointing into its group.
fn mark_beams(evs: &mut [Ev], ts: TimeSignature) {
    let unit = ts.denominator.ticks();
    let group = if ts.denominator >= NoteValue::Eighth && ts.numerator > 3 && ts.numerator.is_multiple_of(3) { 3 * unit } else { QUARTER };
    let levels: Vec<usize> = evs.iter().map(|e| if e.sounding { beam_levels(e.voice.duration.value) } else { 0 }).collect();
    let mut i = 0;
    while i < evs.len() {
        if levels[i] == 0 {
            i += 1;
            continue;
        }
        let window = evs[i].off / group;
        let mut j = i;
        while j + 1 < evs.len() && levels[j + 1] > 0 && evs[j + 1].off / group == window && evs[j + 1].off == evs[j].off + evs[j].len {
            j += 1;
        }
        if j > i {
            for level in 1..=4 {
                for k in i..=j {
                    if levels[k] < level {
                        continue;
                    }
                    let prev = k > i && levels[k - 1] >= level;
                    let next = k < j && levels[k + 1] >= level;
                    evs[k].beams[level - 1] = match (prev, next) {
                        (true, true) => Beam::Continue,
                        (true, false) => Beam::End,
                        (false, true) => Beam::Begin,
                        (false, false) if k == i => Beam::ForwardHook,
                        (false, false) => Beam::BackwardHook,
                    };
                }
            }
        }
        i = j + 1;
    }
}

/// How a voice is written in a measure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Notes,
    /// Only rests (or nothing at all): one whole-measure rest.
    MeasureRest,
    Skip,
}

pub(crate) struct PartWriter<'a> {
    pub song: &'a Song,
    pub track: &'a Track,
    pub plan: &'a PartPlan<'a>,
    pub timing: Timing,
    pub ana: TrackAnalysis<'a>,
    pub endings: &'a [EndingMarks],
    /// The first exported part carries the system-level directions
    /// (tempo, rehearsal marks, triplet feel), so readers don't show them
    /// once per part.
    pub first_part: bool,
    empty: Measure,
}

impl<'a> PartWriter<'a> {
    pub fn new(song: &'a Song, plan: &'a PartPlan<'a>, timing: Timing, endings: &'a [EndingMarks], first_part: bool) -> Self {
        let track = &song.tracks[plan.track];
        PartWriter { song, track, plan, timing, ana: crate::analysis::analyse(song, track), endings, first_part, empty: Measure::default() }
    }

    pub fn write(&self, x: &mut Xml) {
        x.start("part", &[("id", &self.plan.id)]);
        for mi in 0..self.song.headers.len() {
            self.write_measure(x, mi);
        }
        x.end("part");
    }

    /// A note can be written unless it sits on a string the track doesn't
    /// have (only possible in unnormalised songs). Drum notes always can.
    pub fn playable(&self, n: &tg_model::Note) -> bool {
        self.plan.is_percussion() || self.track.string_value(n.string).is_some()
    }

    fn measure(&self, mi: usize) -> &Measure {
        self.track.measures.get(mi).unwrap_or(&self.empty)
    }

    /// Key signature written for a measure (drums never have one).
    fn key(&self, mi: usize) -> i8 {
        if self.plan.is_percussion() { 0 } else { self.measure(mi).key_signature.clamp(-7, 7) }
    }

    fn events<'m>(&self, m: &'m Measure, h: &MeasureHeader, v: usize) -> Vec<Ev<'m>> {
        let mlen = h.length();
        let mut evs: Vec<Ev> = m
            .beats
            .iter()
            .enumerate()
            .filter(|(_, b)| !b.voices[v].empty)
            .filter_map(|(bi, beat)| {
                let off = beat.start - h.start;
                (0..mlen).contains(&off).then(|| Ev {
                    bi,
                    beat,
                    voice: &beat.voices[v],
                    off,
                    len: 0,
                    sounding: beat.voices[v].notes.iter().any(|n| self.playable(n)),
                    tuplet_start: false,
                    tuplet_stop: false,
                    beams: [Beam::None; 4],
                })
            })
            .collect();
        evs.sort_by_key(|e| e.off);
        evs.dedup_by_key(|e| e.off);
        for i in 0..evs.len() {
            let next = evs.get(i + 1).map_or(mlen, |e| e.off);
            evs[i].len = ticks(&evs[i].voice.duration).min(next - evs[i].off);
        }
        evs.retain(|e| e.len > 0);
        mark_tuplets(&mut evs);
        mark_beams(&mut evs, h.time_signature);
        evs
    }

    fn write_measure(&self, x: &mut Xml, mi: usize) {
        let song = self.song;
        let h = &song.headers[mi];
        let mlen = h.length();
        let m = self.measure(mi);
        x.start("measure", &[("number", &(mi + 1))]);
        if mi > 0 && song.headers[mi - 1].line_break {
            x.empty("print", &[("new-system", &"yes")]);
        }
        self.left_barline(x, mi);
        self.attributes(x, mi);

        // Directions of this measure in time order.
        let system = self.system_dirs(mi);
        let mut dirs: Vec<&Dir> = system.iter().chain(self.ana.dirs.get(mi).into_iter().flatten()).collect();
        dirs.sort_by_key(|d| (d.at, d.order));
        let mut di = 0;

        let evs = [self.events(m, h, 0), self.events(m, h, 1)];
        let has_notes = |v: usize| evs[v].iter().any(|e| e.sounding);
        let modes = [
            if has_notes(0) {
                Mode::Notes
            } else if has_notes(1) && evs[0].is_empty() {
                Mode::Skip
            } else {
                Mode::MeasureRest
            },
            if has_notes(1) { Mode::Notes } else { Mode::Skip },
        ];

        let mut cursor: Tick = 0;
        let mut first = true;
        for (si, &kind) in self.plan.staves.iter().enumerate() {
            for v in 0..tg_model::MAX_VOICES {
                if modes[v] == Mode::Skip {
                    continue;
                }
                if !first && cursor > 0 {
                    x.start("backup", &[]);
                    x.leaf("duration", &[], self.timing.div(cursor));
                    x.end("backup");
                }
                cursor = 0;
                let s = Stream { si, v, kind, voice_no: si * 4 + v + 1, staff_no: self.plan.staff_number(si) };
                if modes[v] == Mode::MeasureRest {
                    if first {
                        // Everything in a rest measure is placed from its start.
                        while di < dirs.len() {
                            self.write_dir(x, dirs[di], dirs[di].at);
                            di += 1;
                        }
                    }
                    self.write_measure_rest(x, &s, mlen);
                    cursor = mlen;
                } else {
                    let mut acc = AccidentalState::new(self.key(mi));
                    for ev in &evs[v] {
                        if first {
                            while di < dirs.len() && dirs[di].at < ev.off {
                                self.write_dir(x, dirs[di], dirs[di].at - cursor);
                                di += 1;
                            }
                        }
                        if ev.off > cursor {
                            x.start("forward", &[]);
                            x.leaf("duration", &[], self.timing.div(ev.off - cursor));
                            x.leaf("voice", &[], s.voice_no);
                            if let Some(n) = s.staff_no {
                                x.leaf("staff", &[], n);
                            }
                            x.end("forward");
                            cursor = ev.off;
                        }
                        if first {
                            while di < dirs.len() && dirs[di].at == ev.off {
                                self.write_dir(x, dirs[di], 0);
                                di += 1;
                            }
                        }
                        self.write_event(x, &s, mi, ev, &mut acc);
                        cursor += ev.len;
                    }
                }
                if first {
                    while di < dirs.len() {
                        self.write_dir(x, dirs[di], dirs[di].at - cursor);
                        di += 1;
                    }
                }
                first = false;
            }
        }
        self.right_barline(x, mi);
        x.end("measure");
    }

    /// Rehearsal mark, tempo and triplet feel (first part only).
    fn system_dirs(&self, mi: usize) -> Vec<Dir<'a>> {
        let mut out = Vec::new();
        if !self.first_part {
            return out;
        }
        let headers = &self.song.headers;
        let h = &headers[mi];
        let prev = mi.checked_sub(1).map(|p| &headers[p]);
        let mut push = |kind: DirKind<'a>| out.push(Dir { at: 0, order: Dir::order_of(&kind), kind });
        if let Some(marker) = h.marker.as_ref().map(|m| m.title.trim()).filter(|t| !t.is_empty()) {
            push(DirKind::Rehearsal(marker));
        }
        if prev.is_none_or(|p| p.tempo != h.tempo) {
            push(DirKind::Tempo(h.tempo));
        }
        let feel_changed = match prev {
            None => h.triplet_feel != TripletFeel::None,
            Some(p) => p.triplet_feel != h.triplet_feel,
        };
        if feel_changed {
            push(DirKind::Swing(h.triplet_feel));
        }
        out
    }

    fn attributes(&self, x: &mut Xml, mi: usize) {
        let headers = &self.song.headers;
        let h = &headers[mi];
        let first = mi == 0;
        let key = self.key(mi);
        let key_changed = first || self.key(mi - 1) != key;
        let time_changed = first || headers[mi - 1].time_signature != h.time_signature;
        let clef = self.measure(mi).clef;
        let has_notation = self.plan.staves.contains(&StaffKind::Notation);
        let clef_changed = !first && has_notation && self.measure(mi - 1).clef != clef;
        if !(first || key_changed || time_changed || clef_changed) {
            return;
        }
        x.start("attributes", &[]);
        if first {
            x.leaf("divisions", &[], self.timing.divisions);
        }
        if key_changed {
            x.start("key", &[]);
            x.leaf("fifths", &[], key);
            x.end("key");
        }
        if time_changed {
            x.start("time", &[]);
            x.leaf("beats", &[], h.time_signature.numerator.max(1));
            x.leaf("beat-type", &[], h.time_signature.denominator.denominator());
            x.end("time");
        }
        if first && self.plan.staves.len() > 1 {
            x.leaf("staves", &[], self.plan.staves.len());
        }
        for (si, &kind) in self.plan.staves.iter().enumerate() {
            if first || (clef_changed && kind == StaffKind::Notation) {
                self.write_clef(x, si, kind, clef);
            }
        }
        if first {
            for (si, &kind) in self.plan.staves.iter().enumerate() {
                if kind == StaffKind::Tab {
                    self.write_staff_details(x, si, self.key(0));
                }
            }
        }
        x.end("attributes");
    }

    fn write_clef(&self, x: &mut Xml, si: usize, kind: StaffKind, clef: tg_model::Clef) {
        let number = self.plan.staff_number(si);
        match number {
            Some(n) => x.start("clef", &[("number", &n)]),
            None => x.start("clef", &[]),
        }
        match kind {
            StaffKind::Notation => {
                let (sign, line) = pitch::clef_sign(clef);
                x.leaf("sign", &[], sign);
                x.leaf("line", &[], line);
                if self.plan.octave_down {
                    x.leaf("clef-octave-change", &[], -1);
                }
            }
            StaffKind::Tab => {
                x.leaf("sign", &[], "TAB");
                x.leaf("line", &[], self.track.strings.len().clamp(1, 5));
            }
            StaffKind::Percussion => {
                x.leaf("sign", &[], "percussion");
                x.leaf("line", &[], 2);
            }
        }
        x.end("clef");
    }

    /// Tab staff: one line per string, tuning from the lowest string
    /// (line 1) up. A positive track offset is a capo, so frets stay as in
    /// the app; a negative one (tuned down) shifts the written tuning.
    fn write_staff_details(&self, x: &mut Xml, si: usize, key: i8) {
        let number = self.plan.staff_number(si);
        match number {
            Some(n) => x.start("staff-details", &[("number", &n)]),
            None => x.start("staff-details", &[]),
        }
        let strings = &self.track.strings;
        x.leaf("staff-lines", &[], strings.len());
        let shift = self.track.offset.min(0) as i32;
        for line in 1..=strings.len() {
            let open = strings[strings.len() - line].value as i32 + shift;
            let sp = pitch::spell(open, key);
            x.start("staff-tuning", &[("line", &line)]);
            x.leaf("tuning-step", &[], sp.step());
            if sp.alter != 0 {
                x.leaf("tuning-alter", &[], sp.alter);
            }
            x.leaf("tuning-octave", &[], sp.octave);
            x.end("staff-tuning");
        }
        if self.track.offset > 0 {
            x.leaf("capo", &[], self.track.offset);
        }
        x.end("staff-details");
    }

    fn left_barline(&self, x: &mut Xml, mi: usize) {
        let h = &self.song.headers[mi];
        let ending = self.endings.get(mi).and_then(|e| e.start.as_deref());
        if !h.repeat_open && ending.is_none() {
            return;
        }
        x.start("barline", &[("location", &"left")]);
        if h.repeat_open {
            x.leaf("bar-style", &[], "heavy-light");
        }
        if let Some(numbers) = ending {
            let text: String = numbers.split(", ").map(|n| format!("{n}.")).collect::<Vec<_>>().join(", ");
            x.leaf("ending", &[("number", &numbers), ("type", &"start")], text);
        }
        if h.repeat_open {
            x.empty("repeat", &[("direction", &"forward")]);
        }
        x.end("barline");
    }

    fn right_barline(&self, x: &mut Xml, mi: usize) {
        let h = &self.song.headers[mi];
        let last = mi + 1 == self.song.headers.len();
        let ending = self.endings.get(mi).and_then(|e| e.stop.as_ref());
        if h.repeat_close == 0 && ending.is_none() && !last {
            return;
        }
        x.start("barline", &[("location", &"right")]);
        if h.repeat_close > 0 || last {
            x.leaf("bar-style", &[], "light-heavy");
        }
        if let Some((kind, numbers)) = ending {
            x.empty("ending", &[("number", numbers), ("type", kind)]);
        }
        if h.repeat_close > 0 {
            x.empty("repeat", &[("direction", &"backward"), ("times", &(h.repeat_close as u16 + 1))]);
        }
        x.end("barline");
    }

    fn write_measure_rest(&self, x: &mut Xml, s: &Stream, mlen: Tick) {
        x.start("note", &[]);
        x.empty("rest", &[("measure", &"yes")]);
        x.leaf("duration", &[], self.timing.div(mlen));
        x.leaf("voice", &[], s.voice_no);
        if let Some(n) = s.staff_no {
            x.leaf("staff", &[], n);
        }
        x.end("note");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(alt: u16, close: u8, open: bool) -> MeasureHeader {
        MeasureHeader { repeat_alternative: alt, repeat_close: close, repeat_open: open, ..Default::default() }
    }

    #[test]
    fn ending_runs() {
        // |: A | B (1. ... :| ) | C (2.) | D
        let hs = [header(0, 0, true), header(1, 1, false), header(2, 0, false), header(0, 0, false)];
        let e = endings(&hs);
        assert_eq!(e[1].start.as_deref(), Some("1"));
        assert_eq!(e[1].stop, Some(("stop", "1".into())));
        assert_eq!(e[2].start.as_deref(), Some("2"));
        assert_eq!(e[2].stop, Some(("discontinue", "2".into())));
        assert_eq!(e[3], EndingMarks::default());
        // a two-measure "1, 2" ending
        let hs = [header(3, 0, false), header(3, 1, false), header(4, 0, false)];
        let e = endings(&hs);
        assert_eq!(e[0].start.as_deref(), Some("1, 2"));
        assert_eq!(e[0].stop, None);
        assert_eq!(e[1].stop, Some(("stop", "1, 2".into())));
    }
}
