//! Measures, beats, notes and effects.

use std::collections::BTreeMap;

use tg_model::{
    Beat, Bend, Chord, Duration, Grace, Harmonic, HarmonicKind, Measure, NATURAL_HARMONICS, Note, NoteEffect, PickStroke, Slide, Stroke,
    StrokeDirection, Tempo, Tick, TremoloBar, TremoloPicking, Trill, Voice, VoiceDirection,
};

use super::Parser;
use crate::codec::*;
use crate::error::Result;

/// Smallest possible beat: flags, duration and string mask.
const MIN_BEAT_SIZE: usize = 3;

/// Beat-level data that is not part of a voice.
#[derive(Default)]
struct BeatAttrs {
    chord: Option<Chord>,
    text: Option<String>,
    stroke: Stroke,
    pick_stroke: PickStroke,
}

impl Parser<'_> {
    pub(super) fn measures(&mut self) -> Result<()> {
        let headers = self.song.headers.len();
        let tracks = self.song.tracks.len();
        // Every measure of every track needs at least its beat count(s);
        // check before allocating anything per measure. (The GP5 line-break
        // byte is not counted: the last one may be absent.)
        let min_measure = if self.gp5() { 8 } else { 4 };
        self.c.check_count(headers.saturating_mul(tracks) as i64, usize::MAX, min_measure, "measure")?;
        for t in &mut self.song.tracks {
            t.measures.reserve(headers);
        }
        for mi in 0..headers {
            for ti in 0..tracks {
                let m = self.measure(mi, ti)?;
                self.song.tracks[ti].measures.push(m);
                if self.gp5() {
                    let last = mi + 1 == headers && ti + 1 == tracks;
                    if self.line_break_gp5(last)? {
                        self.song.headers[mi].line_break = true;
                    }
                }
            }
            // Like TuxGuitar, a tempo change anywhere in the measure applies
            // to the whole measure.
            self.song.headers[mi].tempo = self.tempo;
        }
        Ok(())
    }

    /// The GP5 line-break byte after each measure of each track (0 none,
    /// 1 line break, 2 break protection). Guitar Pro writes it *between*
    /// measures: it omits it after the song's very last measure, where
    /// TuxGuitar (and [`crate::write_gp5`]) still write one. So only that
    /// final byte is optional, and only when the file ends there.
    fn line_break_gp5(&mut self, last: bool) -> Result<bool> {
        if last && self.c.remaining() == 0 {
            return Ok(false);
        }
        Ok(self.c.u8()? == 1)
    }

    fn measure(&mut self, mi: usize, ti: usize) -> Result<Measure> {
        let start = self.song.headers[mi].start;
        let mut beats: BTreeMap<Tick, Beat> = BTreeMap::new();
        let voices = if self.gp5() { 2 } else { 1 };
        for voice in 0..voices {
            let count = self.c.count(MAX_BEATS, MIN_BEAT_SIZE, "beat")?;
            let mut pos = start;
            for _ in 0..count {
                pos += self.beat(&mut beats, pos, ti, voice)?;
            }
        }
        Ok(Measure {
            clef: self.tracks[ti].clef,
            key_signature: self.key_signatures[mi],
            beats: beats.into_values().filter(|b| b.voices.iter().any(|v| !v.empty)).collect(),
        })
    }

    /// Read one beat of `voice` at `pos`; returns how far it advances.
    fn beat(&mut self, beats: &mut BTreeMap<Tick, Beat>, pos: Tick, ti: usize, voice: usize) -> Result<Tick> {
        let flags = self.c.u8()?;
        let status = if flags & 0x40 != 0 { Some(self.c.u8()?) } else { None };
        let mut duration = Duration::new(note_value_from_gp(self.c.i8()?)).with_dots(flags & 0x01 != 0, false);
        if flags & 0x20 != 0 {
            duration.division = division_from_gp(self.c.i32()?);
        }
        let mut attrs = BeatAttrs::default();
        if flags & 0x02 != 0 {
            attrs.chord = self.chord(self.tracks[ti].string_count)?;
        }
        if flags & 0x04 != 0 {
            attrs.text = Some(self.c.string_byte_size_of_int()?);
        }
        let mut base = NoteEffect::default();
        if flags & 0x08 != 0 {
            if self.v.major() == 3 {
                self.beat_effects_gp3(&mut base, &mut attrs)?;
            } else {
                self.beat_effects(&mut base, &mut attrs)?;
            }
        }
        if flags & 0x10 != 0 {
            self.mix_change()?;
        }
        let string_flags = self.c.u8()?;
        let mut notes = Vec::new();
        for string in 1..=GP_MAX_STRINGS as u8 {
            if string_flags & string_bit(string).unwrap_or(0) == 0 {
                continue;
            }
            // TuxGuitar skipped *reading* notes on strings the track does not
            // have, which desynchronised the rest of the file. Always read
            // them, then drop them.
            let note = self.note(ti, voice, string, &base)?;
            if (string as usize) <= self.tracks[ti].string_count {
                notes.push(note);
            }
        }
        if self.gp5() {
            self.c.skip(1)?;
            if self.c.u8()? & 0x08 != 0 {
                self.c.skip(1)?;
            }
        }

        // GP5 status: 0x00 empty, 0x02 rest. A beat without a status byte is
        // a normal beat; TuxGuitar treated a normal beat without notes as
        // empty and lost its duration, shifting the rest of the voice.
        let empty = self.gp5() && notes.is_empty() && status.is_some_and(|s| s & 0x02 == 0);

        let beat = beats.entry(pos).or_insert_with(|| Beat::new(pos));
        if attrs.chord.is_some() {
            beat.chord = attrs.chord;
        }
        if attrs.text.is_some() {
            beat.text = attrs.text;
        }
        if attrs.stroke.direction != StrokeDirection::None {
            beat.stroke = attrs.stroke;
        }
        if attrs.pick_stroke != PickStroke::None {
            beat.pick_stroke = attrs.pick_stroke;
        }
        if empty {
            return Ok(0);
        }
        beat.voices[voice] = Voice { duration, notes, empty: false, direction: VoiceDirection::Auto };
        Ok(duration.ticks())
    }

    fn chord(&mut self, string_count: usize) -> Result<Option<Chord>> {
        let c = &mut self.c;
        let mut frets = Vec::with_capacity(7);
        let (name, first_fret);
        let new_format = self.v.major() == 5 || c.u8()? & 0x01 != 0;
        if !new_format {
            name = c.string_byte_size_of_int()?;
            first_fret = c.i32()?;
            if first_fret != 0 {
                for _ in 0..6 {
                    frets.push(c.i32()?);
                }
            }
        } else if self.v.major() == 3 {
            c.skip(25)?;
            name = c.string_byte(34)?;
            first_fret = c.i32()?;
            for _ in 0..6 {
                frets.push(c.i32()?);
            }
            c.skip(36)?;
        } else {
            c.skip(if self.v.major() == 5 { 17 } else { 16 })?;
            name = c.string_byte(21)?;
            c.skip(4)?;
            first_fret = c.i32()?;
            for _ in 0..7 {
                frets.push(c.i32()?);
            }
            c.skip(32)?;
        }
        let strings: Vec<Option<u8>> = (0..string_count).map(|i| frets.get(i).and_then(|&f| u8::try_from(f).ok())).collect();
        if strings.iter().all(Option::is_none) {
            return Ok(None);
        }
        Ok(Some(Chord { name, first_fret: first_fret.clamp(0, 255) as u8, strings }))
    }

    fn beat_effects_gp3(&mut self, base: &mut NoteEffect, attrs: &mut BeatAttrs) -> Result<()> {
        let flags = self.c.u8()?;
        base.vibrato = flags & 0x03 != 0;
        base.fade_in = flags & 0x10 != 0;
        if flags & 0x20 != 0 {
            let kind = self.c.u8()?;
            let value = self.c.i32()?;
            if kind == 0 {
                let dip = java_round(-(value as f32 / GP_WHAMMY_SEMITONE as f32)).clamp(-128, 127) as i8;
                base.tremolo_bar = Some(TremoloBar {
                    points: vec![tg_model::CurvePoint::new(0, 0), tg_model::CurvePoint::new(6, dip), tg_model::CurvePoint::new(12, 0)],
                });
            } else {
                base.tapping = kind == 1;
                base.slapping = kind == 2;
                base.popping = kind == 3;
            }
        }
        if flags & 0x40 != 0 {
            let down = self.c.i8()?;
            let up = self.c.i8()?;
            attrs.stroke = stroke(down, up);
        }
        if flags & 0x04 != 0 {
            base.harmonic = Some(Harmonic { kind: HarmonicKind::Natural, data: 0 });
        }
        if flags & 0x08 != 0 {
            base.harmonic = Some(Harmonic { kind: HarmonicKind::Artificial, data: 0 });
        }
        Ok(())
    }

    fn beat_effects(&mut self, base: &mut NoteEffect, attrs: &mut BeatAttrs) -> Result<()> {
        let f1 = self.c.u8()?;
        let f2 = self.c.u8()?;
        base.fade_in = f1 & 0x10 != 0;
        base.vibrato = f1 & 0x02 != 0;
        if f1 & 0x20 != 0 {
            let kind = self.c.u8()?;
            base.tapping = kind == 1;
            base.slapping = kind == 2;
            base.popping = kind == 3;
        }
        if f2 & 0x04 != 0 {
            let points = self.curve(GP_WHAMMY_SEMITONE)?;
            base.tremolo_bar = (!points.is_empty()).then_some(TremoloBar { points });
        }
        if f1 & 0x40 != 0 {
            let a = self.c.i8()?;
            let b = self.c.i8()?;
            // GP4 stores (down, up); GP5 swapped the order.
            attrs.stroke = if self.gp5() { stroke(b, a) } else { stroke(a, b) };
        }
        if f2 & 0x02 != 0 {
            let d = self.c.i8()?;
            if d & 0x01 != 0 {
                attrs.pick_stroke = PickStroke::Up;
            } else if d & 0x02 != 0 {
                attrs.pick_stroke = PickStroke::Down;
            }
        }
        Ok(())
    }

    /// Bend / whammy curve: type byte, value int, point count, points.
    fn curve(&mut self, units_per_step: i32) -> Result<Vec<tg_model::CurvePoint>> {
        self.c.skip(5)?;
        let n = self.c.count(MAX_CURVE_POINTS, 9, "curve point")?;
        let mut points = Vec::with_capacity(n);
        for _ in 0..n {
            let position = self.c.i32()?;
            let value = self.c.i32()?;
            self.c.skip(1)?; // vibrato
            points.push(bend_point_from_gp(position, value, units_per_step));
        }
        Ok(points)
    }

    fn mix_change(&mut self) -> Result<()> {
        let gp5 = self.gp5();
        self.c.skip(1)?; // instrument
        if gp5 {
            self.c.skip(16)?; // RSE
        }
        let values = self.c.take(6)?;
        let present = values.iter().filter(|&&b| (b as i8) >= 0).count();
        if gp5 {
            self.c.string_byte_size_of_int()?; // tempo name
        }
        let tempo = self.c.i32()?;
        self.c.skip(present)?; // transition durations
        if tempo >= 0 {
            // TuxGuitar accepted 0 BPM; the model clamps to a playable tempo.
            if tempo > 0 {
                self.tempo = Tempo::quarter(tempo as f32);
            }
            self.c.skip(1)?;
            if self.v.is_510() {
                self.c.skip(1)?;
            }
        }
        if self.v.major() >= 4 {
            self.c.skip(1)?; // apply-to-all-tracks flags
        }
        if gp5 {
            self.c.skip(1)?; // wah
            if self.v.is_510() {
                self.c.string_byte_size_of_int()?;
                self.c.string_byte_size_of_int()?;
            }
        }
        Ok(())
    }

    fn note(&mut self, ti: usize, voice: usize, string: u8, base: &NoteEffect) -> Result<Note> {
        let flags = self.c.u8()?;
        let gp5 = self.gp5();
        let mut note = Note::new(string, 0);
        note.effect = base.clone();
        note.effect.ghost_note = flags & 0x04 != 0;
        if self.v.major() >= 4 {
            note.effect.accentuated = flags & 0x40 != 0;
        }
        if gp5 {
            note.effect.heavy_accentuated = flags & 0x02 != 0;
        }
        if flags & 0x20 != 0 {
            let kind = self.c.u8()?;
            note.tied = kind == 0x02;
            note.effect.dead_note = kind == 0x03;
        }
        if !gp5 && flags & 0x01 != 0 {
            self.c.skip(2)?; // time-independent duration
        }
        if flags & 0x10 != 0 {
            note.velocity = velocity_from_gp(self.c.i8()?);
        }
        let si = string as usize - 1;
        if flags & 0x20 != 0 {
            let stored = self.c.i8()?.max(0) as u8;
            note.fret = stored;
            if note.tied {
                // Like TuxGuitar, a tied note takes the fret of the note it
                // continues; unlike TuxGuitar it falls back to the stored
                // fret (not 0) when there is none.
                let last = &self.tracks[ti].last_fret;
                note.fret = last[voice][si].or(last[1 - voice][si]).unwrap_or(stored);
            }
        }
        if flags & 0x80 != 0 {
            self.c.skip(2)?; // fingering
        }
        if gp5 {
            if flags & 0x01 != 0 {
                self.c.skip(8)?; // duration percent
            }
            self.c.skip(1)?;
        }
        if flags & 0x08 != 0 {
            if self.v.major() == 3 {
                self.note_effects_gp3(&mut note.effect)?;
            } else {
                self.note_effects(&mut note.effect, note.fret)?;
            }
        }
        self.tracks[ti].last_fret[voice][si] = Some(note.fret);
        Ok(note)
    }

    fn note_effects_gp3(&mut self, e: &mut NoteEffect) -> Result<()> {
        let flags = self.c.u8()?;
        e.hammer = flags & 0x02 != 0;
        e.slide = (flags & 0x04 != 0).then_some(Slide::Shift);
        e.let_ring = flags & 0x08 != 0;
        if flags & 0x01 != 0 {
            self.bend(e)?;
        }
        if flags & 0x10 != 0 {
            self.grace(e)?;
        }
        Ok(())
    }

    fn note_effects(&mut self, e: &mut NoteEffect, fret: u8) -> Result<()> {
        let f1 = self.c.u8()?;
        let f2 = self.c.u8()?;
        if f1 & 0x01 != 0 {
            self.bend(e)?;
        }
        if f1 & 0x10 != 0 {
            self.grace(e)?;
        }
        if f2 & 0x04 != 0 {
            e.tremolo_picking = tremolo_picking_from_gp(self.c.u8()?).map(|v| TremoloPicking { duration: Duration::new(v) });
        }
        if f2 & 0x08 != 0 {
            let b = self.c.u8()?;
            e.slide = Some(if self.gp5() { slide_from_gp5(b) } else { slide_from_gp4(b as i8) });
        }
        if f2 & 0x10 != 0 {
            e.harmonic = self.harmonic(fret)?;
        }
        if f2 & 0x20 != 0 {
            let trill_fret = self.c.i8()?.max(0) as u8;
            e.trill = trill_from_gp(self.c.i8()?).map(|v| Trill { fret: trill_fret, duration: Duration::new(v) });
        }
        e.hammer = f1 & 0x02 != 0;
        e.let_ring = f1 & 0x08 != 0;
        e.vibrato |= f2 & 0x40 != 0;
        e.palm_mute = f2 & 0x02 != 0;
        e.staccato = f2 & 0x01 != 0;
        Ok(())
    }

    fn bend(&mut self, e: &mut NoteEffect) -> Result<()> {
        let points = self.curve(GP_BEND_SEMITONE)?;
        e.bend = (!points.is_empty()).then_some(Bend { points });
        Ok(())
    }

    fn grace(&mut self, e: &mut NoteEffect) -> Result<()> {
        let fret = self.c.u8()?;
        let dynamic = self.c.u8()?;
        let transition = if self.gp5() { self.c.i8()? as i32 } else { self.c.u8()? as i32 };
        let duration = self.c.u8()?.clamp(1, 3);
        let mut grace = Grace {
            fret,
            duration,
            velocity: velocity_from_gp(dynamic as i8),
            transition: grace_transition_from_gp(transition),
            on_beat: false,
            dead: false,
        };
        if self.gp5() {
            let flags = self.c.u8()?;
            grace.dead = flags & 0x01 != 0;
            grace.on_beat = flags & 0x02 != 0;
        } else if fret == 255 {
            grace.dead = true;
            grace.fret = 0;
        }
        e.grace = Some(grace);
        Ok(())
    }

    fn harmonic(&mut self, fret: u8) -> Result<Option<Harmonic>> {
        let kind = self.c.i8()?;
        let h = |kind, data| Some(Harmonic { kind, data });
        if !self.gp5() {
            return Ok(match kind {
                3 => h(HarmonicKind::Tapped, 0),
                4 => h(HarmonicKind::Pinch, 0),
                5 => h(HarmonicKind::Semi, 0),
                15 => h(HarmonicKind::Artificial, 2),
                17 => h(HarmonicKind::Artificial, 3),
                22 => h(HarmonicKind::Artificial, 0),
                _ => h(HarmonicKind::Natural, 0),
            });
        }
        Ok(match kind {
            1 => h(HarmonicKind::Natural, 0),
            2 => {
                self.c.skip(3)?; // note, accidental, octave
                h(HarmonicKind::Artificial, 0)
            }
            3 => {
                let right_hand = self.c.i8()? as i32;
                let offset = right_hand - fret as i32;
                let data = NATURAL_HARMONICS.iter().position(|&(f, _)| f as i32 == offset).unwrap_or(0);
                h(HarmonicKind::Tapped, data as u8)
            }
            4 => h(HarmonicKind::Pinch, 0),
            5 => h(HarmonicKind::Semi, 0),
            _ => None,
        })
    }
}

/// Stroke from (down speed, up speed); down wins when both are set.
fn stroke(down: i8, up: i8) -> Stroke {
    if down > 0 {
        Stroke { direction: StrokeDirection::Down, value: stroke_value_from_gp(down) }
    } else if up > 0 {
        Stroke { direction: StrokeDirection::Up, value: stroke_value_from_gp(up) }
    } else {
        Stroke::default()
    }
}
