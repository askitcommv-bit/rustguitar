//! `<direction>` and `<harmony>` elements.
//!
//! All of them belong to the part's first staff: tempo and rehearsal
//! marks, words, dynamics, effect lines (P.M., let ring), fade-in hairpins
//! and chord symbols with their fret diagrams. Written once (not per
//! staff) so the notation and tab staves don't both repeat them.

use crate::analysis::{Dir, DirKind};
use crate::chord_symbol::Symbol;
use crate::part::PartWriter;
use crate::pitch::STEP_NAMES;
use crate::xml::{Dec, Xml};
use tg_model::{Chord, NoteValue, Tick, TripletFeel, velocity};

fn beat_unit(v: NoteValue) -> &'static str {
    crate::divisions::type_name(v)
}

impl PartWriter<'_> {
    /// Write a direction or chord symbol; `offset` is its distance from the
    /// current stream position (0 = exactly here).
    pub(crate) fn write_dir(&self, x: &mut Xml, d: &Dir, offset: Tick) {
        match &d.kind {
            DirKind::Harmony(sym, chord) => self.write_harmony(x, sym, chord, offset),
            kind => self.write_direction(x, kind, offset),
        }
    }

    fn offset_and_staff(&self, x: &mut Xml, offset: Tick) {
        let off = self.timing.div(offset);
        if off != 0 {
            // `sound="yes"`: a tempo or dynamic change takes effect at the
            // offset position, not at the note it is attached to.
            x.leaf("offset", &[("sound", &"yes")], off);
        }
        if let Some(n) = self.plan.staff_number(0) {
            x.leaf("staff", &[], n);
        }
    }

    fn write_direction(&self, x: &mut Xml, kind: &DirKind, offset: Tick) {
        let below = matches!(kind, DirKind::Dynamic(_) | DirKind::WedgeStart | DirKind::WedgeStop);
        x.start("direction", &[("placement", &if below { "below" } else { "above" })]);
        let words = |x: &mut Xml, text: &str| {
            x.start("direction-type", &[]);
            x.leaf("words", &[], text);
            x.end("direction-type");
        };
        match kind {
            DirKind::Rehearsal(text) => {
                x.start("direction-type", &[]);
                x.leaf("rehearsal", &[], text);
                x.end("direction-type");
            }
            DirKind::Tempo(t) => {
                x.start("direction-type", &[]);
                x.start("metronome", &[("parentheses", &"no")]);
                x.leaf("beat-unit", &[], beat_unit(t.base));
                if t.dotted {
                    x.empty("beat-unit-dot", &[]);
                }
                x.leaf("per-minute", &[], Dec(t.value as f64));
                x.end("metronome");
                x.end("direction-type");
            }
            DirKind::Swing(feel) => words(
                x,
                match feel {
                    TripletFeel::None => "Straight feel",
                    TripletFeel::Eighth => "Triplet feel (8ths)",
                    TripletFeel::Sixteenth => "Triplet feel (16ths)",
                },
            ),
            DirKind::Words(text) => words(x, text),
            DirKind::Dynamic(name) => {
                x.start("direction-type", &[]);
                x.start("dynamics", &[]);
                x.empty(name, &[]);
                x.end("dynamics");
                x.end("direction-type");
            }
            DirKind::LineStart(line) => {
                words(x, line.label());
                x.start("direction-type", &[]);
                x.empty("dashes", &[("type", &"start"), ("number", &line.number())]);
                x.end("direction-type");
            }
            DirKind::LineStop(line) => {
                x.start("direction-type", &[]);
                x.empty("dashes", &[("type", &"stop"), ("number", &line.number())]);
                x.end("direction-type");
            }
            DirKind::WedgeStart | DirKind::WedgeStop => {
                let kind = if matches!(kind, DirKind::WedgeStart) { "crescendo" } else { "stop" };
                x.start("direction-type", &[]);
                x.empty("wedge", &[("type", &kind), ("number", &1)]);
                x.end("direction-type");
            }
            DirKind::Harmony(..) => {}
        }
        self.offset_and_staff(x, offset);
        match kind {
            DirKind::Tempo(t) => x.empty("sound", &[("tempo", &Dec(t.quarter_bpm()))]),
            DirKind::Dynamic(name) => {
                // MusicXML dynamics are a percentage of MIDI velocity 90.
                let v = velocity::NAMES.iter().find(|(n, _)| n == name).map_or(velocity::DEFAULT, |&(_, v)| v);
                x.empty("sound", &[("dynamics", &Dec(v as f64 / 90.0 * 100.0))]);
            }
            DirKind::Swing(feel) => {
                x.start("sound", &[]);
                x.start("swing", &[]);
                match feel {
                    TripletFeel::None => x.empty("straight", &[]),
                    TripletFeel::Eighth | TripletFeel::Sixteenth => {
                        x.leaf("first", &[], 2);
                        x.leaf("second", &[], 1);
                        x.leaf("swing-type", &[], if *feel == TripletFeel::Eighth { "eighth" } else { "16th" });
                    }
                }
                x.end("swing");
                x.end("sound");
            }
            _ => {}
        }
        x.end("direction");
    }

    fn write_harmony(&self, x: &mut Xml, sym: &Symbol, chord: &Chord, offset: Tick) {
        let played: Vec<(usize, u8)> = chord.strings.iter().enumerate().filter_map(|(i, f)| f.map(|f| (i, f))).collect();
        let frame = !played.is_empty();
        x.start("harmony", &[("print-frame", &if frame { "yes" } else { "no" })]);
        x.start("root", &[]);
        x.leaf("root-step", &[], STEP_NAMES[sym.root.0 as usize % 7]);
        if sym.root.1 != 0 {
            x.leaf("root-alter", &[], sym.root.1);
        }
        x.end("root");
        match &sym.text {
            Some(text) => x.leaf("kind", &[("text", text)], sym.kind),
            None => x.leaf("kind", &[], sym.kind),
        }
        if let Some((step, alter)) = sym.bass {
            x.start("bass", &[]);
            x.leaf("bass-step", &[], STEP_NAMES[step as usize % 7]);
            if alter != 0 {
                x.leaf("bass-alter", &[], alter);
            }
            x.end("bass");
        }
        for d in &sym.degrees {
            x.start("degree", &[]);
            x.leaf("degree-value", &[], d.value);
            x.leaf("degree-alter", &[], d.alter);
            x.leaf("degree-type", &[], d.kind);
            x.end("degree");
        }
        if frame {
            // Diagram window: frets 1-4 when the shape fits there, else it
            // starts at the lowest fretted note. Frets are absolute.
            let max = played.iter().map(|&(_, f)| f).max().unwrap_or(0);
            let min_fretted = played.iter().map(|&(_, f)| f).filter(|&f| f > 0).min().unwrap_or(1);
            let base = if max <= 4 { 1 } else { min_fretted };
            x.start("frame", &[]);
            x.leaf("frame-strings", &[], chord.strings.len());
            x.leaf("frame-frets", &[], (max.saturating_sub(base) as usize + 1).max(4));
            if base > 1 {
                x.leaf("first-fret", &[], base);
            }
            for (i, f) in played {
                x.start("frame-note", &[]);
                x.leaf("string", &[], i + 1);
                x.leaf("fret", &[], f);
                x.end("frame-note");
            }
            x.end("frame");
        }
        self.offset_and_staff(x, offset);
        x.end("harmony");
    }
}
