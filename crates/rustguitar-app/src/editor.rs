//! Caret and editing commands (what the keyboard, palette and fretboard do).

use crate::document::Document;
use std::time::{Duration as StdDuration, Instant};
use tg_model::*;

/// Where edits apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caret {
    pub track: usize,
    pub measure: usize,
    pub beat: usize,
    /// 1-based string.
    pub string: u8,
    pub voice: usize,
}

impl Default for Caret {
    fn default() -> Self {
        Caret { track: 0, measure: 0, beat: 0, string: 1, voice: 0 }
    }
}

impl Caret {
    pub fn beat_ref(&self) -> BeatRef {
        BeatRef { track: self.track, measure: self.measure, beat: self.beat }
    }

    /// Clamp to valid indices after the song changed.
    pub fn clamp(&mut self, song: &Song) {
        if song.tracks.is_empty() {
            *self = Caret::default();
            return;
        }
        self.track = self.track.min(song.tracks.len() - 1);
        self.measure = self.measure.min(song.headers.len().saturating_sub(1));
        let t = &song.tracks[self.track];
        let beats = t.measures.get(self.measure).map(|m| m.beats.len()).unwrap_or(0);
        self.beat = self.beat.min(beats.saturating_sub(1));
        self.string = self.string.clamp(1, t.strings.len().max(1) as u8);
        self.voice = self.voice.min(1);
    }

    pub fn tick(&self, song: &Song) -> Tick {
        song.beat(self.beat_ref()).map(|b| b.start).unwrap_or(0)
    }
}

/// Boolean note effects toggled from the palette / shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    Dead,
    Ghost,
    Accent,
    HeavyAccent,
    PalmMute,
    Staccato,
    LetRing,
    Vibrato,
    Hammer,
    Slide,
    Bend,
    TremoloBar,
    NaturalHarmonic,
    Tapping,
    Slapping,
    Popping,
    FadeIn,
    TremoloPicking,
    Trill,
    Grace,
    Tie,
}

impl Toggle {
    pub const ALL: [(Toggle, &'static str, &'static str); 21] = [
        (Toggle::Tie, "Tie", "Tie to previous note (L)"),
        (Toggle::Dead, "✖", "Dead note (X)"),
        (Toggle::Ghost, "( )", "Ghost note (G)"),
        (Toggle::Accent, ">", "Accent (A)"),
        (Toggle::HeavyAccent, "^", "Heavy accent"),
        (Toggle::PalmMute, "P.M.", "Palm mute (P)"),
        (Toggle::Staccato, "·", "Staccato"),
        (Toggle::LetRing, "L.R.", "Let ring (I)"),
        (Toggle::Vibrato, "~", "Vibrato (V)"),
        (Toggle::Hammer, "H/P", "Hammer-on / pull-off (H)"),
        (Toggle::Slide, "/", "Slide to next note (S)"),
        (Toggle::Bend, "⤴", "Bend: full (B)"),
        (Toggle::TremoloBar, "w/b", "Whammy bar dip (W)"),
        (Toggle::NaturalHarmonic, "◇", "Natural harmonic (N)"),
        (Toggle::Grace, "gr", "Grace note (two frets below)"),
        (Toggle::Trill, "tr", "Trill (two frets above)"),
        (Toggle::TremoloPicking, "≡", "Tremolo picking"),
        (Toggle::Tapping, "T", "Tapping"),
        (Toggle::Slapping, "S", "Slap"),
        (Toggle::Popping, "P", "Pop"),
        (Toggle::FadeIn, "<", "Fade in (volume swell)"),
    ];

    pub fn is_on(self, n: &Note) -> bool {
        let e = &n.effect;
        match self {
            Toggle::Dead => e.dead_note,
            Toggle::Ghost => e.ghost_note,
            Toggle::Accent => e.accentuated,
            Toggle::HeavyAccent => e.heavy_accentuated,
            Toggle::PalmMute => e.palm_mute,
            Toggle::Staccato => e.staccato,
            Toggle::LetRing => e.let_ring,
            Toggle::Vibrato => e.vibrato,
            Toggle::Hammer => e.hammer,
            Toggle::Slide => e.slide.is_some(),
            Toggle::Bend => e.bend.is_some(),
            Toggle::TremoloBar => e.tremolo_bar.is_some(),
            Toggle::NaturalHarmonic => e.harmonic.is_some(),
            Toggle::Tapping => e.tapping,
            Toggle::Slapping => e.slapping,
            Toggle::Popping => e.popping,
            Toggle::FadeIn => e.fade_in,
            Toggle::TremoloPicking => e.tremolo_picking.is_some(),
            Toggle::Trill => e.trill.is_some(),
            Toggle::Grace => e.grace.is_some(),
            Toggle::Tie => n.tied,
        }
    }

    fn apply(self, n: &mut Note, on: bool) {
        let e = &mut n.effect;
        match self {
            Toggle::Dead => e.dead_note = on,
            Toggle::Ghost => e.ghost_note = on,
            Toggle::Accent => {
                e.accentuated = on;
                if on {
                    e.heavy_accentuated = false;
                }
            }
            Toggle::HeavyAccent => {
                e.heavy_accentuated = on;
                if on {
                    e.accentuated = false;
                }
            }
            Toggle::PalmMute => e.palm_mute = on,
            Toggle::Staccato => e.staccato = on,
            Toggle::LetRing => e.let_ring = on,
            Toggle::Vibrato => e.vibrato = on,
            Toggle::Hammer => e.hammer = on,
            Toggle::Slide => e.slide = on.then_some(Slide::Shift),
            Toggle::Bend => e.bend = on.then(Bend::full),
            Toggle::TremoloBar => e.tremolo_bar = on.then(TremoloBar::dip),
            Toggle::NaturalHarmonic => e.harmonic = on.then_some(Harmonic { kind: HarmonicKind::Natural, data: 0 }),
            Toggle::Tapping => e.tapping = on,
            Toggle::Slapping => e.slapping = on,
            Toggle::Popping => e.popping = on,
            Toggle::FadeIn => e.fade_in = on,
            Toggle::TremoloPicking => e.tremolo_picking = on.then_some(TremoloPicking { duration: Duration::new(NoteValue::ThirtySecond) }),
            Toggle::Trill => {
                let fret = n.fret.saturating_add(2);
                n.effect.trill = on.then_some(Trill { fret, duration: Duration::new(NoteValue::Sixteenth) })
            }
            Toggle::Grace => {
                let fret = n.fret.saturating_sub(2);
                n.effect.grace = on.then_some(Grace { fret, transition: GraceTransition::Hammer, ..Default::default() })
            }
            Toggle::Tie => n.tied = on,
        }
    }
}

/// Multi-digit fret entry: "1" then "2" within the window = fret 12.
#[derive(Default)]
pub struct FretInput {
    last: Option<(Instant, u8, Caret)>,
}

const FRET_WINDOW: StdDuration = StdDuration::from_millis(700);

impl FretInput {
    pub fn digit(&mut self, caret: Caret, d: u8, max_fret: u8) -> u8 {
        let now = Instant::now();
        if let Some((t, prev, c)) = self.last
            && c == caret
            && now - t < FRET_WINDOW
        {
            let combined = prev as u16 * 10 + d as u16;
            if combined <= max_fret as u16 {
                self.last = None;
                return combined as u8;
            }
        }
        self.last = Some((now, d, caret));
        d
    }

    pub fn reset(&mut self) {
        self.last = None;
    }
}

pub struct Editor {
    pub caret: Caret,
    pub fret_input: FretInput,
    /// Duration used when the caret beat is set from the palette.
    pub duration: Duration,
}

impl Default for Editor {
    fn default() -> Self {
        Editor { caret: Caret::default(), fret_input: FretInput::default(), duration: Duration::new(NoteValue::Quarter) }
    }
}

/// Result of an edit, so the app can preview the note just entered.
pub struct Entered {
    pub track: usize,
    pub string: u8,
    pub fret: u8,
}

impl Editor {
    pub fn sync_duration(&mut self, song: &Song) {
        if let Some(b) = song.beat(self.caret.beat_ref()) {
            let v = &b.voices[self.caret.voice];
            // Rests don't change the selected duration, so typing into an
            // empty measure produces notes of the chosen length.
            if !v.empty && !v.notes.is_empty() {
                self.duration = v.duration;
            }
        }
    }

    // ---- navigation ----

    pub fn move_beat(&mut self, song: &Song, delta: i32) {
        let c = &mut self.caret;
        let t = &song.tracks[c.track];
        if delta > 0 {
            let beats = t.measures[c.measure].beats.len();
            if c.beat + 1 < beats {
                c.beat += 1;
            } else if c.measure + 1 < song.headers.len() {
                c.measure += 1;
                c.beat = 0;
            }
        } else if c.beat > 0 {
            c.beat -= 1;
        } else if c.measure > 0 {
            c.measure -= 1;
            c.beat = t.measures[c.measure].beats.len().saturating_sub(1);
        }
        self.fret_input.reset();
        self.sync_duration(song);
    }

    /// Right arrow at the very end of the song appends a measure (TuxGuitar behaviour).
    pub fn at_song_end(&self, song: &Song) -> bool {
        let c = self.caret;
        c.measure + 1 == song.headers.len() && c.beat + 1 >= song.tracks[c.track].measures[c.measure].beats.len()
    }

    pub fn move_measure(&mut self, song: &Song, delta: i32) {
        let c = &mut self.caret;
        let n = song.headers.len() as i32;
        c.measure = (c.measure as i32 + delta).clamp(0, n - 1) as usize;
        c.beat = 0;
        self.fret_input.reset();
        self.sync_duration(song);
    }

    pub fn move_string(&mut self, song: &Song, delta: i32) {
        let strings = song.tracks[self.caret.track].strings.len() as i32;
        self.caret.string = (self.caret.string as i32 + delta).clamp(1, strings.max(1)) as u8;
        self.fret_input.reset();
    }

    // ---- edits (each is one undo step) ----

    pub fn type_digit(&mut self, doc: &mut Document, d: u8) -> Option<Entered> {
        let c = self.caret;
        let percussion = doc.song.track_is_percussion(c.track);
        let max = if percussion { 127 } else { doc.song.tracks[c.track].max_fret };
        let fret = self.fret_input.digit(c, d, max);
        self.enter(doc, c.string, fret)
    }

    pub fn set_fret(&mut self, doc: &mut Document, string: u8, fret: u8) -> Option<Entered> {
        self.caret.string = string;
        self.enter(doc, string, fret)
    }

    /// Put a note at the caret. Entering into a rest first gives the beat
    /// the selected duration (the remainder becomes rests), like TuxGuitar.
    fn enter(&mut self, doc: &mut Document, string: u8, fret: u8) -> Option<Entered> {
        let c = self.caret;
        let d = self.duration;
        let ok = doc.edit_track("Enter note", c.track, |s| {
            let is_rest = s.beat(c.beat_ref()).map(|b| b.voices[c.voice].empty || b.voices[c.voice].is_rest()).unwrap_or(false);
            if is_rest {
                s.set_duration(c.beat_ref(), c.voice, d);
            }
            s.set_note(c.beat_ref(), c.voice, string, fret)
        });
        self.caret.clamp(&doc.song);
        ok.then_some(Entered { track: c.track, string, fret })
    }

    pub fn delete_note(&mut self, doc: &mut Document) {
        let c = self.caret;
        let has_note = doc.song.note(c.beat_ref(), c.voice, c.string).is_some();
        if has_note {
            doc.edit_track("Delete note", c.track, |s| s.remove_note(c.beat_ref(), c.voice, c.string).is_some());
        } else {
            // On an empty string, Delete removes the whole beat.
            doc.edit_track("Delete beat", c.track, |s| s.delete_beat(c.beat_ref(), c.voice));
        }
        self.caret.clamp(&doc.song);
    }

    pub fn insert_beat(&mut self, doc: &mut Document) {
        let c = self.caret;
        doc.edit_track("Insert beat", c.track, |s| s.insert_beat(c.beat_ref(), c.voice));
        self.caret.clamp(&doc.song);
    }

    pub fn set_duration(&mut self, doc: &mut Document, d: Duration) {
        self.duration = d;
        // On an empty voice this only selects the duration for the next note.
        let empty = doc.song.beat(self.caret.beat_ref()).map(|b| b.voices[self.caret.voice].empty).unwrap_or(true);
        if empty {
            return;
        }
        let c = self.caret;
        doc.edit_track("Change duration", c.track, |s| s.set_duration(c.beat_ref(), c.voice, d));
        self.caret.clamp(&doc.song);
    }

    pub fn change_duration(&mut self, doc: &mut Document, f: impl FnOnce(Duration) -> Duration) {
        self.sync_duration(&doc.song);
        let d = f(self.duration);
        self.set_duration(doc, d);
    }

    pub fn toggle(&mut self, doc: &mut Document, t: Toggle) {
        let c = self.caret;
        let Some(on) = doc.song.note(c.beat_ref(), c.voice, c.string).map(|n| !t.is_on(n)) else { return };
        doc.edit_track("Note effect", c.track, |s| match s.note_mut(c.beat_ref(), c.voice, c.string) {
            Some(n) => {
                t.apply(n, on);
                true
            }
            None => false,
        });
    }

    pub fn set_velocity(&mut self, doc: &mut Document, v: u8) {
        let c = self.caret;
        doc.edit_track("Dynamics", c.track, |s| {
            let Some(b) = s.beat_mut(c.beat_ref()) else { return false };
            let voice = &mut b.voices[c.voice];
            if voice.notes.is_empty() {
                return false;
            }
            for n in &mut voice.notes {
                n.velocity = v;
            }
            true
        });
    }

    pub fn set_stroke(&mut self, doc: &mut Document, dir: StrokeDirection) {
        let c = self.caret;
        doc.edit_track("Stroke", c.track, |s| {
            let Some(b) = s.beat_mut(c.beat_ref()) else { return false };
            b.stroke = if b.stroke.direction == dir { Stroke::default() } else { Stroke { direction: dir, value: 16 } };
            true
        });
    }

    pub fn set_beat_text(&mut self, doc: &mut Document, text: String) {
        let c = self.caret;
        doc.edit_track("Beat text", c.track, |s| {
            let Some(b) = s.beat_mut(c.beat_ref()) else { return false };
            b.text = (!text.trim().is_empty()).then_some(text);
            true
        });
    }

    /// Append a measure and move the caret into it.
    pub fn append_measure(&mut self, doc: &mut Document) {
        doc.edit_song("Add measure", |s| {
            s.push_measure();
            true
        });
        self.caret.measure = doc.song.headers.len() - 1;
        self.caret.beat = 0;
    }
}
