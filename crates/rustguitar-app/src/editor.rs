//! Caret and editing commands (what the keyboard, palette and fretboard do).

use crate::document::Document;
use std::time::{Duration as StdDuration, Instant};
use tg_model::drums;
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
        // ⤴ is in Segoe UI Symbol but not in the fonts Linux has (DejaVu); ↗ is in both
        (Toggle::Bend, if cfg!(windows) { "⤴" } else { "↗" }, "Bend: full (B)"),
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionKind {
    Beats,
    Measures,
}

/// A range selection from an anchor beat to the caret, in one track (like a
/// text selection: the caret is the moving end).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub track: usize,
    pub measure: usize,
    pub beat: usize,
    pub kind: SelectionKind,
}

pub struct Editor {
    pub caret: Caret,
    pub fret_input: FretInput,
    /// Duration used when the caret beat is set from the palette.
    pub duration: Duration,
    pub selection: Option<Selection>,
    pub clipboard: Option<Clip>,
    /// String of the notehead last clicked. Arrows move that note.
    /// `None` moves every note of the beat (or the selection, when there is one).
    pub note_focus: Option<u8>,
}

impl Default for Editor {
    fn default() -> Self {
        Editor {
            caret: Caret::default(),
            fret_input: FretInput::default(),
            duration: Duration::new(NoteValue::Quarter),
            selection: None,
            clipboard: None,
            note_focus: None,
        }
    }
}

/// Result of an edit, so the app can preview the note just entered.
pub struct Entered {
    pub track: usize,
    pub string: u8,
    pub fret: u8,
}

/// The note a pitch move landed on: the one that was on `watch`, else the first that moved.
fn landed_note(
    track: usize,
    moves: &[tg_model::PitchPlacement],
    landed: &[Option<(u8, u8)>],
    beat: BeatRef,
    voice: usize,
    watch: u8,
) -> Option<Entered> {
    let pick = |i: usize| landed.get(i).copied().flatten().map(|(string, fret)| Entered { track, string, fret });
    moves
        .iter()
        .enumerate()
        .find(|(_, m)| m.at == beat && m.voice == voice && m.string == watch)
        .and_then(|(i, _)| pick(i))
        .or_else(|| landed.iter().enumerate().find_map(|(i, l)| l.as_ref().and_then(|_| pick(i))))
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

    // ---- navigation (plain moves drop the selection) ----

    pub fn move_beat(&mut self, song: &Song, delta: i32) {
        self.selection = None;
        self.step_beat(song, delta);
    }

    pub fn move_measure(&mut self, song: &Song, delta: i32) {
        self.selection = None;
        self.step_measure(song, delta);
    }

    /// Put the caret on a beat (clicks, Home/End, the measure grid).
    pub fn goto(&mut self, song: &Song, track: usize, measure: usize, beat: usize) {
        self.selection = None;
        self.place(song, track, measure, beat);
    }

    fn place(&mut self, song: &Song, track: usize, measure: usize, beat: usize) {
        self.caret.track = track;
        self.caret.measure = measure;
        self.caret.beat = beat;
        self.caret.clamp(song);
        self.fret_input.reset();
        self.sync_duration(song);
        self.note_focus = None;
    }

    fn step_beat(&mut self, song: &Song, delta: i32) {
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
        self.note_focus = None;
    }

    /// Right arrow at the very end of the song appends a measure (TuxGuitar behaviour).
    pub fn at_song_end(&self, song: &Song) -> bool {
        let c = self.caret;
        c.measure + 1 == song.headers.len() && c.beat + 1 >= song.tracks[c.track].measures[c.measure].beats.len()
    }

    fn step_measure(&mut self, song: &Song, delta: i32) {
        let c = &mut self.caret;
        let n = song.headers.len() as i32;
        c.measure = (c.measure as i32 + delta).clamp(0, n - 1) as usize;
        c.beat = 0;
        self.fret_input.reset();
        self.sync_duration(song);
        self.note_focus = None;
    }

    pub fn move_string(&mut self, song: &Song, delta: i32) {
        let strings = song.tracks[self.caret.track].strings.len() as i32;
        self.caret.string = (self.caret.string as i32 + delta).clamp(1, strings.max(1)) as u8;
        self.fret_input.reset();
        self.note_focus = None;
    }

    /// Up or down by staff steps. A selection moves together. Otherwise the
    /// clicked notehead moves, or every note of the beat when none was singled out.
    pub fn transpose(&mut self, doc: &mut Document, steps: i32) -> Option<Entered> {
        if steps == 0 {
            return None;
        }
        let song = doc.song.clone();
        if self.span(&song).is_none()
            && let Some(string) = self.note_focus
            && crate::pitch::hold_one(&song, self.caret.beat_ref(), self.caret.voice, string).is_none()
        {
            self.note_focus = None;
        }
        let held = crate::pitch::active_targets(&song, self.caret.beat_ref(), self.caret.voice, self.note_focus, self.span(&song));
        if held.is_empty() {
            return None;
        }
        let moves = crate::pitch::arrow_moves(&held, steps);
        if moves.is_empty() {
            return None;
        }
        let track = self.caret.track;
        let focus = self.note_focus;
        let watch = focus.unwrap_or(self.caret.string);
        let beat = self.caret.beat_ref();
        let voice = self.caret.voice;
        let mut landed = Vec::new();
        let ok = doc.edit_track("Move notes", track, |s| {
            landed = s.place_pitches(&moves);
            landed.iter().any(|p| p.is_some())
        });
        if !ok {
            return None;
        }
        let entered = landed_note(track, &moves, &landed, beat, voice, watch);
        if self.selection.is_none()
            && let Some(e) = &entered
            && moves.iter().any(|m| m.at == beat && m.voice == voice && m.string == watch)
        {
            self.caret.string = e.string;
            if focus.is_some() {
                self.note_focus = Some(e.string);
            }
        }
        self.caret.clamp(&doc.song);
        entered
    }

    // ---- selection ----

    /// Start a selection at the caret (or keep the current one) as `kind`.
    fn anchor(&mut self, kind: SelectionKind) {
        let c = self.caret;
        match &mut self.selection {
            Some(s) if s.track == c.track => s.kind = kind,
            _ => self.selection = Some(Selection { track: c.track, measure: c.measure, beat: c.beat, kind }),
        }
    }

    /// Shift+Left/Right.
    pub fn extend_beat(&mut self, song: &Song, delta: i32) {
        self.anchor(SelectionKind::Beats);
        self.step_beat(song, delta);
    }

    /// Ctrl+Shift+Left/Right.
    pub fn extend_measure(&mut self, song: &Song, delta: i32) {
        self.anchor(SelectionKind::Measures);
        self.step_measure(song, delta);
    }

    /// Shift+click. A click in another track starts over there.
    pub fn extend_to(&mut self, song: &Song, track: usize, measure: usize, beat: usize) {
        if track != self.caret.track {
            self.goto(song, track, measure, beat);
            return;
        }
        let kind = self.selection.map(|s| s.kind).unwrap_or(SelectionKind::Beats);
        self.anchor(kind);
        self.place(song, track, measure, beat);
    }

    /// Every measure of the current track.
    pub fn select_all(&mut self, song: &Song) {
        let c = self.caret;
        self.selection = Some(Selection { track: c.track, measure: 0, beat: 0, kind: SelectionKind::Measures });
        self.place(song, c.track, song.headers.len().saturating_sub(1), 0);
    }

    /// What the selection covers in the caret's track (the caret's voice for
    /// a beat range), or `None` without a valid selection.
    pub fn span(&self, song: &Song) -> Option<Span> {
        let s = self.selection.filter(|s| s.track == self.caret.track)?;
        let c = self.caret;
        Some(match s.kind {
            SelectionKind::Measures => Span::Measures { first: s.measure.min(c.measure), last: s.measure.max(c.measure) },
            SelectionKind::Beats => {
                let a = song.beat(BeatRef { track: s.track, measure: s.measure, beat: s.beat })?.start;
                let b = song.beat(c.beat_ref())?.start;
                Span::Beats { voice: c.voice, from: a.min(b), to: a.max(b) }
            }
        })
    }

    /// Move the caret to the beat sounding at `tick` in the current track.
    fn caret_to_tick(&mut self, song: &Song, tick: Tick) {
        let Some(measure) = song.header_index_at(tick) else { return };
        let beat = song.tracks[self.caret.track].measures[measure].beat_index_covering(tick).unwrap_or(0);
        self.place(song, self.caret.track, measure, beat);
    }

    // ---- clipboard (each edit is one undo step) ----

    /// "3 beats" / "2 measures", for the status bar and the system clipboard.
    pub fn clipboard_summary(&self) -> Option<String> {
        let clip = self.clipboard.as_ref()?;
        let (n, what) = match clip {
            Clip::Beats(_) => (clip.len(), "beat"),
            Clip::Measures(_) => (clip.len(), "measure"),
        };
        Some(format!("{n} {what}{}", if n == 1 { "" } else { "s" }))
    }

    pub fn copy(&mut self, song: &Song) -> bool {
        let Some(span) = self.span(song) else { return false };
        match song.copy_range(self.caret.track, span) {
            Some(clip) => {
                self.clipboard = Some(clip);
                true
            }
            None => false,
        }
    }

    pub fn cut(&mut self, doc: &mut Document) -> bool {
        self.copy(&doc.song) && self.delete_selection(doc)
    }

    /// Delete the selected beats (they close up) or clear the selected measures.
    pub fn delete_selection(&mut self, doc: &mut Document) -> bool {
        let Some(span) = self.span(&doc.song) else { return false };
        let track = self.caret.track;
        let ok = doc.edit_track("Delete selection", track, |s| s.delete_range(track, span));
        self.selection = None;
        match span {
            Span::Beats { from, .. } => self.caret_to_tick(&doc.song, from),
            Span::Measures { first, .. } => self.place(&doc.song, track, first, 0),
        }
        ok
    }

    /// Paste at the caret, or at the start of the selection. A beat
    /// selection is replaced by beats; measures overwrite from the first
    /// selected measure (appending measures past the end of the song). The
    /// caret goes to the first pasted beat, or to the measure after pasted
    /// measures so repeated pastes continue in sequence (at the end of the
    /// song it stays on the last measure; Right arrow there appends one).
    #[cfg(test)]
    pub fn paste(&mut self, doc: &mut Document) -> bool {
        self.paste_with(doc, PasteOptions::default())
    }

    pub fn paste_with(&mut self, doc: &mut Document, opts: PasteOptions) -> bool {
        let Some(clip) = self.clipboard.clone() else { return false };
        let span = self.span(&doc.song);
        let c = self.caret;
        let mut start = None;
        let whole_song = matches!(clip, Clip::Measures(_)) && (opts.mode == PasteMode::Insert || opts.copy_headers);
        let apply = |s: &mut Song| {
            let at = match (span, &clip) {
                (Some(Span::Measures { first, .. }), Clip::Measures(_)) => BeatRef { track: c.track, measure: first, beat: 0 },
                (Some(sp @ Span::Beats { from, .. }), Clip::Beats(_)) => {
                    s.delete_range(c.track, sp);
                    let measure = s.header_index_at(from).unwrap_or(0);
                    let beat = s.tracks[c.track].measures[measure].beat_index_covering(from).unwrap_or(0);
                    BeatRef { track: c.track, measure, beat }
                }
                (Some(Span::Beats { from, .. }), Clip::Measures(_)) => {
                    BeatRef { track: c.track, measure: s.header_index_at(from).unwrap_or(0), beat: 0 }
                }
                (Some(Span::Measures { first, .. }), Clip::Beats(_)) => BeatRef { track: c.track, measure: first, beat: 0 },
                (None, _) => c.beat_ref(),
            };
            start = s.paste_clip_with(at, c.voice, &clip, opts);
            start.is_some()
        };
        let label = if opts == PasteOptions::default() { "Paste" } else { "Paste special" };
        let ok = if whole_song { doc.edit_song(label, apply) } else { doc.edit_track(label, c.track, apply) };
        self.selection = None;
        if let Some(tick) = start {
            match clip {
                Clip::Beats(_) => self.caret_to_tick(&doc.song, tick),
                Clip::Measures(_) => {
                    let first = doc.song.header_index_at(tick).unwrap_or(0);
                    let pasted = clip.len() * opts.repeat_count.clamp(1, 64);
                    self.place(&doc.song, c.track, first + pasted, 0);
                }
            }
        }
        ok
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

    /// Enter a pitch (from the piano keyboard): on the caret's string if it
    /// can play it, otherwise on a free string with the lowest fret, so
    /// clicking several keys builds a chord. A pitch already in the beat is
    /// only previewed; one no string can reach does nothing.
    pub fn enter_pitch(&mut self, doc: &mut Document, pitch: i32) -> Option<Entered> {
        let c = self.caret;
        let track = doc.song.tracks.get(c.track)?;
        let voice = doc.song.beat(c.beat_ref()).map(|b| &b.voices[c.voice]);
        let notes: Vec<&tg_model::Note> = voice.map(|v| v.notes.iter().collect()).unwrap_or_default();
        if let Some(n) = notes.iter().find(|n| track.note_pitch(n) == pitch) {
            return Some(Entered { track: c.track, string: n.string, fret: n.fret });
        }
        let occupied: Vec<u8> = notes.iter().map(|n| n.string).collect();
        let (string, fret) = track.position_for_pitch(pitch, c.string, &occupied)?;
        self.set_fret(doc, string, fret)
    }

    /// Click on an empty staff: a new note at that line or space.
    pub fn enter_staff_step(&mut self, doc: &mut Document, step: i32) -> Option<Entered> {
        let c = self.caret;
        if doc.song.track_is_percussion(c.track) {
            return None;
        }
        let pitch = crate::pitch::sounding_at(&doc.song, c.track, c.measure, step)?;
        self.enter_pitch(doc, pitch)
    }

    /// Enter a drum. The GM key is stored as the fret. A key already in the
    /// beat is only previewed; the caret does not move on. Nothing happens
    /// on a pitched track, or when every string of the beat is taken.
    pub fn enter_drum(&mut self, doc: &mut Document, key: u8) -> Option<Entered> {
        let c = self.caret;
        if !doc.song.track_is_percussion(c.track) {
            return None;
        }
        let strings = doc.song.tracks.get(c.track)?.strings.len() as u8;
        let notes: Vec<Note> = doc.song.beat(c.beat_ref()).map(|b| b.voices[c.voice].notes.clone()).unwrap_or_default();
        if let Some(n) = notes.iter().find(|n| n.fret == key) {
            return Some(Entered { track: c.track, string: n.string, fret: n.fret });
        }
        let occupied: Vec<u8> = notes.iter().map(|n| n.string).collect();
        let string = drums::free_string(key, strings, &occupied)?;
        self.caret.string = string;
        self.enter(doc, string, key)
    }

    /// Pads and shortcut keys toggle: a piece already in the beat is removed.
    /// MIDI note-on uses [`Editor::enter_drum`] instead, so a pad held down
    /// does not immediately erase the note it just added.
    pub fn toggle_drum(&mut self, doc: &mut Document, key: u8) -> Option<Entered> {
        let c = self.caret;
        if !doc.song.track_is_percussion(c.track) {
            return None;
        }
        if let Some(string) =
            doc.song.beat(c.beat_ref()).and_then(|b| b.voices[c.voice].notes.iter().find(|n| n.fret == key).map(|n| n.string))
        {
            doc.edit_track("Remove drum", c.track, |s| s.remove_note(c.beat_ref(), c.voice, string).is_some());
            self.caret.clamp(&doc.song);
            return None;
        }
        self.enter_drum(doc, key)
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

    /// Delete key: the selection if there is one, else the note at the caret,
    /// else (on an empty string) the beat.
    pub fn delete_note(&mut self, doc: &mut Document) {
        if self.span(&doc.song).is_some() {
            self.delete_selection(doc);
            return;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// One measure of quarter notes, frets 0..4 on string 1.
    fn doc() -> Document {
        let mut song = Song::new_default();
        let m = &mut song.tracks[0].measures[0];
        m.beats.clear();
        for i in 0..4u8 {
            let mut b = Beat::rest(i as Tick * QUARTER, Duration::new(NoteValue::Quarter));
            b.voices[0].notes.push(Note::new(1, i));
            m.beats.push(b);
        }
        Document::new(song, None)
    }

    fn frets(doc: &Document, measure: usize) -> Vec<Option<u8>> {
        doc.song.tracks[0].measures[measure].beats.iter().map(|b| b.voices[0].notes.first().map(|n| n.fret)).collect()
    }

    #[test]
    fn shift_select_copy_paste_and_undo() {
        let mut doc = doc();
        let mut ed = Editor::default();
        ed.goto(&doc.song, 0, 0, 1);
        ed.extend_beat(&doc.song, 1);
        assert_eq!(ed.span(&doc.song), Some(Span::Beats { voice: 0, from: QUARTER, to: 2 * QUARTER }));
        assert!(ed.copy(&doc.song));
        assert_eq!(ed.clipboard_summary().as_deref(), Some("2 beats"));
        ed.move_beat(&doc.song, 1);
        assert!(ed.selection.is_none(), "a plain move drops the selection");
        assert!(ed.paste(&mut doc));
        assert_eq!(frets(&doc, 0), vec![Some(0), Some(1), Some(2), Some(1)]);
        assert_eq!((ed.caret.measure, ed.caret.beat), (0, 3), "caret on the first pasted beat");
        doc.undo();
        assert_eq!(frets(&doc, 0), vec![Some(0), Some(1), Some(2), Some(3)]);
        assert_eq!(doc.song.measure_count(), 1);
    }

    #[test]
    fn paste_replaces_a_beat_selection_in_one_undo_step() {
        let mut doc = doc();
        let mut ed = Editor::default();
        ed.extend_beat(&doc.song, 1); // beats 0..=1
        ed.copy(&doc.song);
        ed.goto(&doc.song, 0, 0, 2);
        ed.extend_beat(&doc.song, 1); // beats 2..=3
        assert!(ed.paste(&mut doc));
        assert_eq!(frets(&doc, 0), vec![Some(0), Some(1), Some(0), Some(1)]);
        assert_eq!(doc.song.measure_count(), 1, "replaced, not inserted");
        doc.undo();
        assert_eq!(frets(&doc, 0), vec![Some(0), Some(1), Some(2), Some(3)]);
    }

    #[test]
    fn measure_selection_cut_and_repeated_paste_continue_in_sequence() {
        let mut doc = doc();
        doc.edit_song("measures", |s| {
            s.push_measure();
            s.push_measure();
            true
        });
        let mut ed = Editor::default();
        ed.select_all(&doc.song);
        assert_eq!(ed.span(&doc.song), Some(Span::Measures { first: 0, last: 2 }));
        ed.goto(&doc.song, 0, 0, 0);
        ed.extend_measure(&doc.song, 0);
        assert_eq!(ed.span(&doc.song), Some(Span::Measures { first: 0, last: 0 }));
        assert!(ed.cut(&mut doc));
        assert_eq!(frets(&doc, 0), vec![None]);
        assert!(ed.paste(&mut doc));
        assert_eq!(ed.caret.measure, 1);
        assert!(ed.paste(&mut doc), "second paste goes after the first");
        let full = vec![Some(0), Some(1), Some(2), Some(3)];
        assert_eq!((frets(&doc, 0), frets(&doc, 1), frets(&doc, 2)), (full.clone(), full, vec![None]));
        assert_eq!(doc.song.measure_count(), 3);
        assert!(ed.span(&doc.song).is_none());
        ed.delete_note(&mut doc); // no selection: only the caret's beat/note
        assert_eq!(doc.song.measure_count(), 3);
    }

    #[test]
    fn drum_pad_toggles_and_a_second_hit_only_previews() {
        let mut song = Song::empty();
        song.channels.push(Channel::percussion(1));
        song.tracks.push(Track::new("Drums", 1, &tg_model::tuning::DRUMS));
        song.push_measure();
        let mut doc = Document::new(song, None);
        let mut ed = Editor::default();
        assert_eq!(ed.toggle_drum(&mut doc, 36).unwrap().fret, 36);
        assert!(ed.toggle_drum(&mut doc, 36).is_none(), "the pad removes the kick");
        assert!(ed.enter_drum(&mut doc, 38).is_some());
        assert!(ed.enter_drum(&mut doc, 38).is_some(), "MIDI-style entry does not toggle off");
        let snares = doc.song.tracks[0].measures[0].beats.iter().flat_map(|b| b.notes()).filter(|n| n.fret == 38).count();
        assert_eq!(snares, 1);
    }
}
