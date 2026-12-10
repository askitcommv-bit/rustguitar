//! The score painter: standard notation and tablature for the systems of a
//! [`Layout`], drawn through a [`Canvas`].
//!
//! Interactive marks (caret, selection, playback) come in [`Marks`]; a
//! printed page passes none. Colours and options come in [`Style`].

use crate::canvas::{Anchor, Canvas, Color, Font, Point, Rect, pt};
use crate::notation::{self, Accidental, AccidentalState};
use crate::palette::Palette;
use tg_layout::{Layout, MeasureLayout, Metrics, SystemLayout};
use tg_model::*;

/// How the score looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub palette: Palette,
    /// A font with music symbols is available (else simple fallbacks).
    pub music_font: bool,
}

/// The caret position to mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaretMark {
    pub track: usize,
    pub measure: usize,
    pub beat: usize,
    /// 1-based string.
    pub string: u8,
}

/// One note whose head is drawn in [`Palette::moving`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MovingNote {
    pub track: usize,
    pub measure: usize,
    pub beat: usize,
    pub voice: usize,
    pub string: u8,
}

/// Interactive marks drawn over the score (all empty on paper).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Marks<'a> {
    pub caret: Option<CaretMark>,
    /// Selected range of the caret's track.
    pub selection: Option<Span>,
    /// Playing measure and tick.
    pub play: Option<(usize, Tick)>,
    /// Track whose name is highlighted in the multi-track gutter.
    pub current_track: Option<usize>,
    /// Notes a pitch edit will move. Empty on paper.
    pub moving: &'a [MovingNote],
}

/// Ink for one notehead: `hi` when `note` is in the pitch-edit set.
fn moving_ink(base: Color, hi: Color, moving: &[MovingNote], note: MovingNote) -> Color {
    if hi.is_transparent() {
        return base;
    }
    if moving.contains(&note) { hi } else { base }
}

/// Draws systems of one layout. `origin` is where the layout's (0, 0) lands
/// on the canvas.
pub struct ScorePainter<'a> {
    pub canvas: &'a dyn Canvas,
    pub layout: &'a Layout,
    pub song: &'a Song,
    pub style: Style,
    pub origin: Point,
}

impl ScorePainter<'_> {
    pub fn system(&self, sys: &SystemLayout, marks: &Marks<'_>) {
        self.system_in(sys, marks, None);
    }

    /// Draw only the measures that overlap `x0..x1` (layout x): a
    /// single-line score can be thousands of measures wide.
    pub fn system_in(&self, sys: &SystemLayout, marks: &Marks<'_>, visible: Option<(f32, f32)>) {
        let Some(first) = sys.measures.first() else { return };
        let x0 = first.x;
        let z = self.layout.zoom;
        let (top, bottom) = self.layout.content_range();
        let pal = self.style.palette;

        // background for the playing measure, across all staves
        if let Some((mi, _)) = marks.play
            && let Some(ml) = sys.measures.iter().find(|ml| ml.index == mi)
        {
            let r = Rect::from_min_max(self.p(ml.x, sys.y + top - 8.0), self.p(ml.right(), sys.y + bottom + 8.0));
            self.canvas.fill_rect(r, 0.0, pal.play_bg);
        }

        for (si, staff) in self.layout.staves.iter().enumerate() {
            let ctx = Ctx {
                canvas: self.canvas,
                origin: self.origin,
                m: &staff.metrics,
                pal,
                song: self.song,
                track: staff.track,
                staff: si,
                music_font: self.style.music_font,
            };
            ctx.system(sys, marks, si == 0, visible);
            if self.layout.label_width > 0.0 {
                ctx.track_label(sys.y, self.layout.margin_x, self.layout.label_width, marks.current_track == Some(staff.track));
            }
        }

        // bracket joining the staves of a system
        if self.layout.staves.len() > 1 {
            let x = x0 - 4.0 * z;
            self.canvas.line(self.p(x, sys.y + top), self.p(x, sys.y + bottom), 2.0 * z, pal.ink);
        }
    }

    /// Track names pinned at layout x `x` (the left edge of the view when a
    /// single-line score is scrolled), over a strip of paper.
    pub fn sticky_labels(&self, sys: &SystemLayout, x: f32, marks: &Marks<'_>) {
        let w = self.layout.label_width;
        if w <= 0.0 {
            return;
        }
        let pal = self.style.palette;
        let r = Rect::from_min_max(self.p(x, sys.y), self.p(x + w, sys.y + self.layout.system_height));
        self.canvas.fill_rect(r, 0.0, pal.paper);
        self.canvas.line(self.p(x + w, sys.y), self.p(x + w, sys.y + self.layout.system_height), 1.0, pal.staff.faded(0.5));
        for (si, staff) in self.layout.staves.iter().enumerate() {
            let ctx = Ctx {
                canvas: self.canvas,
                origin: self.origin,
                m: &staff.metrics,
                pal,
                song: self.song,
                track: staff.track,
                staff: si,
                music_font: self.style.music_font,
            };
            ctx.track_label(sys.y, x + 4.0 * self.layout.zoom, w, marks.current_track == Some(staff.track));
        }
    }

    fn p(&self, x: f32, y: f32) -> Point {
        pt(self.origin.x + x, self.origin.y + y)
    }
}

/// Drawing context for one staff.
#[derive(Clone, Copy)]
struct Ctx<'a> {
    canvas: &'a dyn Canvas,
    origin: Point,
    m: &'a Metrics,
    pal: Palette,
    song: &'a Song,
    track: usize,
    /// Index of this staff in the layout.
    staff: usize,
    music_font: bool,
}

/// One drawable voice entry inside a measure.
struct Entry<'a> {
    x: f32,
    beat: usize,
    voice: &'a Voice,
    offset: Tick,
}

impl<'a> Ctx<'a> {
    fn p(&self, x: f32, y: f32) -> Point {
        pt(self.origin.x + x, self.origin.y + y)
    }

    fn z(&self) -> f32 {
        self.m.zoom
    }

    fn text(&self, x: f32, y: f32, anchor: Anchor, s: &str, size: f32, color: Color) {
        self.canvas.text(self.p(x, y), anchor, s, Font::Text, size * self.z(), color);
    }

    fn glyph(&self, x: f32, y: f32, anchor: Anchor, s: &str, size: f32, color: Color) {
        self.canvas.text(self.p(x, y), anchor, s, Font::Music, size * self.z(), color);
    }

    fn line(&self, a: (f32, f32), b: (f32, f32), w: f32, c: Color) {
        self.canvas.line(self.p(a.0, a.1), self.p(b.0, b.1), w, c);
    }

    fn polyline(&self, pts: &[(f32, f32)], w: f32, c: Color) {
        let pts: Vec<Point> = pts.iter().map(|&(x, y)| self.p(x, y)).collect();
        self.canvas.polyline(&pts, w, c);
    }

    fn dot(&self, x: f32, y: f32, r: f32, c: Color) {
        self.canvas.fill_circle(self.p(x, y), r, c);
    }

    /// Track name in the left gutter of a multi-track system, clipped to it.
    fn track_label(&self, y: f32, x: f32, width: f32, current: bool) {
        let (top, bottom) = self.m.content_range();
        let name = &self.song.tracks[self.track].name;
        let color = if current && !self.pal.caret.is_transparent() { self.pal.caret } else { self.pal.ink };
        let clip = Rect::from_min_max(self.p(x, y + top - 10.0), self.p(x + width - 6.0 * self.z(), y + bottom + 10.0));
        self.canvas.text_clipped(clip, self.p(x, y + (top + bottom) / 2.0), Anchor::LEFT_CENTER, name, Font::Text, 10.0 * self.z(), color);
    }

    /// Selection highlight behind one measure of this staff.
    fn selection(&self, ml: &MeasureLayout, y: f32, span: Span, measure: &Measure) {
        let z = self.z();
        let h = &self.song.headers[ml.index];
        let (x0, x1) = match span {
            Span::Measures { first, last } => {
                if !(first..=last).contains(&ml.index) {
                    return;
                }
                (ml.x, ml.right())
            }
            Span::Beats { from, to, .. } => {
                if to < h.start || from >= h.end() {
                    return;
                }
                let bx = ml.beat_x(self.staff);
                let mut selected = measure.beats.iter().zip(bx).filter(|(b, _)| (from..=to).contains(&b.start)).map(|(_, &x)| x);
                let Some(first) = selected.next() else { return };
                let last = selected.next_back().unwrap_or(first);
                let pad = 12.0 * z;
                let left = if from < h.start { ml.x } else { first - pad };
                let right = if to >= h.end() { ml.right() } else { last + pad };
                (left, right)
            }
        };
        let (top, bottom) = self.m.content_range();
        let r = Rect::from_min_max(self.p(x0, y + top - 8.0 * z), self.p(x1, y + bottom + 8.0 * z));
        self.canvas.fill_rect(r, 0.0, self.pal.select);
    }

    fn system(&self, sys: &SystemLayout, marks: &Marks<'_>, first_staff: bool, visible: Option<(f32, f32)>) {
        let m = self.m;
        let y = sys.y;
        let Some(first) = sys.measures.first() else { return };
        let last = sys.measures.last().expect("non-empty");
        // the measures in view (all of them on a page)
        let (vx0, vx1) = visible.unwrap_or((f32::MIN, f32::MAX));
        let from = sys.measures.partition_point(|ml| ml.right() < vx0);
        let to = sys.measures.partition_point(|ml| ml.x <= vx1);
        let shown = &sys.measures[from..to.max(from)];
        let (Some(first_shown), Some(last_shown)) = (shown.first(), shown.last()) else { return };
        let x0 = first_shown.x;
        let x1 = last_shown.right();
        let starts_line = first_shown.index == first.index;
        let ends_line = last_shown.index == last.index;
        let ink = self.pal.ink;
        let staff = self.pal.staff;

        if m.show_notation {
            for i in 0..5 {
                let ly = y + m.notation_top + i as f32 * m.staff_gap;
                self.line((x0, ly), (x1, ly), 1.0, staff);
            }
        }
        if m.show_tab {
            for s in 1..=m.strings as u8 {
                let ly = y + m.string_y(s);
                self.line((x0, ly), (x1, ly), 1.0, staff);
            }
        }
        if m.show_tab && starts_line {
            // "TAB" clef
            let mid = y + (m.tab_top + m.tab_bottom()) / 2.0;
            let x = x0 + 8.0 * self.z();
            let step = m.tab_gap.min(10.0 * self.z());
            for (i, ch) in ["T", "A", "B"].iter().enumerate() {
                self.text(x, mid + (i as f32 - 1.0) * step * 1.1, Anchor::CENTER_CENTER, ch, 10.0, ink);
            }
        }

        for ml in shown {
            self.measure(ml, y, ml.index == first.index, ml.index == last.index, first_staff, marks);
        }
        if !ends_line {
            return;
        }
        // final barline of the system
        self.barline(x1, y, ink, 1.0);
        if last.index + 1 == self.song.headers.len() {
            self.barline(x1 - 3.0 * self.z(), y, ink, 1.0);
            self.barline(x1, y, ink, 3.0);
        }
    }

    fn barline(&self, x: f32, y: f32, c: Color, w: f32) {
        let m = self.m;
        let (top, bottom) = m.content_range();
        if m.show_notation && m.show_tab {
            self.line((x, y + m.notation_top), (x, y + m.notation_top + 4.0 * m.staff_gap), w, c);
            self.line((x, y + m.tab_top), (x, y + m.tab_bottom()), w, c);
        } else {
            self.line((x, y + top), (x, y + bottom), w, c);
        }
    }

    fn measure(&self, ml: &MeasureLayout, y: f32, first_in_system: bool, last_in_system: bool, first_staff: bool, marks: &Marks<'_>) {
        let m = self.m;
        let z = self.z();
        let pal = self.pal;
        let song = self.song;
        let h = &song.headers[ml.index];
        let track = &song.tracks[self.track];
        let measure = &track.measures[ml.index];
        let percussion = song.track_is_percussion(self.track);
        let beat_x = ml.beat_x(self.staff);
        let caret = marks.caret.filter(|c| c.track == self.track);

        if caret.is_some()
            && let Some(span) = marks.selection
        {
            self.selection(ml, y, span, measure);
        }
        self.barline(ml.x, y, pal.ink, 1.0);
        if first_staff {
            self.measure_header(ml, y);
        }

        // repeats
        let top = m.content_range().0;
        if h.repeat_open {
            // at the start of a line the sign goes after the clef and signatures
            let x = if first_in_system { ml.content_x - 6.0 * z } else { ml.x + 2.0 * z };
            self.barline(x, y, pal.ink, 3.0);
            self.barline(x + 4.0 * z, y, pal.ink, 1.0);
            self.repeat_dots(x + 8.0 * z, y);
        }
        if h.repeat_close > 0 {
            let x = ml.right();
            self.barline(x - 1.5 * z, y, pal.ink, 3.0);
            self.barline(x - 5.0 * z, y, pal.ink, 1.0);
            self.repeat_dots(x - 9.0 * z, y);
            if h.repeat_close > 1 && first_staff {
                self.text(x - 4.0 * z, y + top - 4.0 * z, Anchor::RIGHT_BOTTOM, &format!("x{}", h.repeat_close + 1), 10.0, pal.ink);
            }
        }

        // clef / key / time signature
        let mut hx = ml.x + 6.0 * z;
        if m.show_notation {
            if ml.show_clef {
                if percussion {
                    self.percussion_clef(hx, y);
                } else {
                    self.clef(hx, y, measure.clef);
                }
                hx += 30.0 * z;
            }
            if ml.staves[self.staff].show_key {
                hx = self.key_signature(hx, y, measure.key_signature, measure.clef);
            }
        } else if first_in_system {
            hx += 14.0 * z;
        }
        if ml.show_time {
            let ts = h.time_signature;
            let size = if m.show_notation { 17.0 } else { 15.0 };
            let draw = |top_y: f32, bottom_y: f32| {
                self.text(hx + 8.0 * z, top_y, Anchor::CENTER_CENTER, &ts.numerator.to_string(), size, pal.ink);
                self.text(hx + 8.0 * z, bottom_y, Anchor::CENTER_CENTER, &(ts.denominator as u8).to_string(), size, pal.ink);
            };
            if m.show_notation {
                draw(y + m.notation_top + m.staff_gap, y + m.notation_top + 3.0 * m.staff_gap);
            }
            if m.show_tab {
                let mid = y + (m.tab_top + m.tab_bottom()) / 2.0;
                draw(mid - 8.0 * z, mid + 8.0 * z);
            }
        }

        // caret
        if let Some(c) = caret
            && c.measure == ml.index
            && let Some(&bx) = beat_x.get(c.beat)
        {
            let w = 9.0 * z;
            if m.show_tab {
                let sy = y + m.string_y(c.string);
                let r = Rect::from_center_size(self.p(bx, sy), w * 2.2, m.tab_gap * 1.05);
                self.canvas.stroke_rect(r, 2.0, 1.5, pal.caret);
                let (t0, _) = m.content_range();
                let col = Rect::from_min_max(self.p(bx - w * 1.2, y + t0 - 6.0 * z), self.p(bx + w * 1.2, y + m.tab_bottom() + 6.0 * z));
                self.canvas.stroke_rect(col, 3.0, 1.0, pal.caret.faded(0.5));
            } else {
                let col = Rect::from_min_max(
                    self.p(bx - w * 1.2, y + m.notation_top - 10.0 * z),
                    self.p(bx + w * 1.2, y + m.notation_top + 4.0 * m.staff_gap + 10.0 * z),
                );
                self.canvas.stroke_rect(col, 3.0, 1.5, pal.caret);
            }
        }

        // beats (and where playback is inside this measure, relative to its start)
        let play_at = marks.play.filter(|(mi, _)| *mi == ml.index).map(|(_, tick)| tick - h.start);
        let two_voices = measure.beats.iter().any(|b| !b.voices[1].empty && !b.voices[1].notes.is_empty());
        for v in 0..MAX_VOICES {
            let entries: Vec<Entry> = measure
                .beats
                .iter()
                .enumerate()
                .filter(|(_, b)| !b.voices[v].empty)
                .filter_map(|(bi, b)| beat_x.get(bi).map(|&x| Entry { x, beat: bi, voice: &b.voices[v], offset: b.start - h.start }))
                .collect();
            if entries.is_empty() {
                continue;
            }
            let color = if v == 0 { pal.ink } else { pal.voice2 };
            if m.show_notation {
                self.notation_voice(y, &entries, measure, track, h, v, two_voices, percussion, color, ml.index, marks.moving);
            } else if m.show_tab && v == 0 {
                self.tab_rhythm(y, &entries, h, color);
            }
            if m.show_tab {
                let lines = LineRuns {
                    measure_x: ml.x,
                    measure_right: ml.right(),
                    continues_from: if first_in_system { Vec::new() } else { edge_kinds(track, ml.index.checked_sub(1), v, true) },
                    continues_into: if last_in_system { Vec::new() } else { edge_kinds(track, Some(ml.index + 1), v, false) },
                };
                // a run only continues when this measure's edge note has it too
                self.tab_voice(y, &entries, v, color, play_at, lines, ml.index, marks.moving);
            }
        }

        // beat level decorations (text, strokes, chords)
        let content_top = y + m.content_range().0;
        for (bi, b) in measure.beats.iter().enumerate() {
            let Some(&x) = beat_x.get(bi) else { continue };
            if let Some(t) = &b.text {
                self.text(x, content_top - m.text_up - m.diagram_h, Anchor::LEFT_BOTTOM, t, 10.0, pal.ink);
            }
            if let Some(c) = &b.chord {
                // name above the diagram (or just above the staff without
                // diagrams), clear of an alternate-ending bracket
                let ending = first_staff && h.repeat_alternative != 0;
                let name_y = content_top - if ending && m.diagram_h == 0.0 { m.chord_up_ending } else { m.chord_up } - m.diagram_h;
                if !c.name.is_empty() {
                    // clear of the measure number at the barline
                    let half = self.canvas.text_width(&c.name, Font::Text, 11.0 * z) / 2.0;
                    let nx = if first_staff && m.diagram_h == 0.0 && !ending { x.max(ml.x + 12.0 * z + half) } else { x };
                    self.text(nx, name_y, Anchor::CENTER_BOTTOM, &c.name, 11.0, pal.ink);
                }
                if m.diagram_h > 0.0 && c.strings.iter().any(Option::is_some) {
                    let barres = crate::chord_diagram::barres(c);
                    crate::chord_diagram::draw(self.canvas, self.p(x, name_y + 1.0 * z), c, track.strings.len(), &barres, z, pal.ink);
                }
            }
            if b.stroke.direction != StrokeDirection::None && m.show_tab {
                let (a, bb) = (y + m.tab_top, y + m.tab_bottom());
                let sx = x - 11.0 * z;
                self.line((sx, a), (sx, bb), 1.2, pal.ink);
                let (tip, d) = if b.stroke.direction == StrokeDirection::Up { (a, 1.0) } else { (bb, -1.0) };
                self.line((sx, tip), (sx - 3.0 * z, tip + d * 5.0 * z), 1.2, pal.ink);
                self.line((sx, tip), (sx + 3.0 * z, tip + d * 5.0 * z), 1.2, pal.ink);
            }
        }
        self.lyrics(ml, y);
    }

    /// Lyric syllables of one measure, centred under their beats, with a
    /// hyphen between the syllables of a word.
    fn lyrics(&self, ml: &MeasureLayout, y: f32) {
        let m = self.m;
        if !m.lyrics {
            return;
        }
        let z = self.z();
        let size = tg_layout::LYRICS_SIZE * z;
        let ly = y + m.lyrics_y + 8.0 * z;
        let staff = &ml.staves[self.staff];
        let beat_x = &staff.beat_x;
        for (k, syl) in staff.lyrics.iter().enumerate() {
            let Some(&x) = beat_x.get(syl.beat) else { continue };
            self.canvas.text(self.p(x, ly), Anchor::CENTER_CENTER, &syl.text, Font::Text, size, self.pal.lyrics);
            if syl.hyphen {
                let half = self.canvas.text_width(&syl.text, Font::Text, size) / 2.0;
                let end = x + half;
                // up to the next syllable in this measure, else towards the barline
                let next = staff.lyrics.get(k + 1).and_then(|n| {
                    let nx = *beat_x.get(n.beat)?;
                    Some(nx - self.canvas.text_width(&n.text, Font::Text, size) / 2.0)
                });
                let to = next.unwrap_or(ml.right());
                if to - end > 4.0 * z {
                    self.canvas.text(self.p((end + to) / 2.0, ly), Anchor::CENTER_CENTER, "-", Font::Text, size, self.pal.lyrics);
                }
            }
        }
    }

    /// Measure number, marker, tempo and alternate-ending bracket (drawn
    /// once per system, above the first staff).
    fn measure_header(&self, ml: &MeasureLayout, y: f32) {
        let m = self.m;
        let z = self.z();
        let pal = self.pal;
        let song = self.song;
        let h = &song.headers[ml.index];
        let top = m.content_range().0;
        self.text(ml.x + 2.0 * z, y + top - m.number_up, Anchor::LEFT_BOTTOM, &(ml.index + 1).to_string(), 9.0, pal.number);

        // marker / tempo / text above
        let mut top_x = ml.x + 18.0 * z;
        if let Some(marker) = &h.marker {
            let c = Color::rgb(marker.color.r, marker.color.g, marker.color.b);
            self.text(top_x, y + 4.0 * z, Anchor::LEFT_TOP, &marker.title, 11.0, c);
            top_x += 10.0 * z + self.canvas.text_width(&marker.title, Font::Text, 11.0 * z);
        }
        let prev_tempo = ml.index.checked_sub(1).map(|i| song.headers[i].tempo);
        if prev_tempo != Some(h.tempo) {
            let bpm = h.tempo.quarter_bpm();
            let s = if (bpm - bpm.round()).abs() < 0.05 { format!("♩ = {}", bpm.round()) } else { format!("♩ = {bpm:.1}") };
            self.text(top_x, y + 4.0 * z, Anchor::LEFT_TOP, &s, 11.0, pal.ink);
        }
        if h.repeat_alternative != 0 {
            let endings: Vec<String> = (0..16).filter(|b| h.repeat_alternative & (1 << b) != 0).map(|b| format!("{}.", b + 1)).collect();
            let by = y + top - m.ending_up;
            self.line((ml.x + 2.0 * z, by), (ml.right() - 4.0 * z, by), 1.0, pal.ink);
            self.line((ml.x + 2.0 * z, by), (ml.x + 2.0 * z, by + 8.0 * z), 1.0, pal.ink);
            self.text(ml.x + 16.0 * z, by + 1.0 * z, Anchor::LEFT_TOP, &endings.join(" "), 9.0, pal.ink);
        }
    }

    fn repeat_dots(&self, x: f32, y: f32) {
        let m = self.m;
        let r = 1.8 * self.z();
        if m.show_notation {
            for k in [1.5, 2.5] {
                self.dot(x, y + m.notation_top + k * m.staff_gap, r, self.pal.ink);
            }
        }
        if m.show_tab {
            let mid = (m.tab_top + m.tab_bottom()) / 2.0;
            for d in [-0.5, 0.5] {
                self.dot(x, y + mid + d * m.tab_gap * 1.5, r, self.pal.ink);
            }
        }
    }

    /// Draw a music symbol by its ink: scaled to `height` (staff spaces) and
    /// placed so the point `frac` of the way up its ink lands on `line_y`,
    /// centred on `cx`. Positioning by the font's text box (as plain text is)
    /// puts symbols like the G clef too low; this uses the glyph's real
    /// shape, measured from the same font file the screen draws with.
    /// Returns false when the font isn't available (callers fall back).
    fn glyph_on(&self, s: &str, cx: f32, line_y: f32, frac: f32, height: f32, color: Color) -> bool {
        let Some(fonts) = crate::fonts::FontSet::system() else { return false };
        let face = &fonts.faces[fonts.chain(Font::Music)[0]].font;
        if !s.chars().all(|c| face.has_char(c)) {
            return false;
        }
        const S0: f32 = 100.0;
        let Some(ink) = face.ink_bounds(s, S0) else { return false };
        let ink_h = ink.max.y - ink.min.y;
        if ink_h <= 0.0 {
            return false;
        }
        let size = S0 * height * self.m.staff_gap / ink_h;
        let k = size / S0;
        // ink bottom so that `frac` of the ink sits below the line
        let bottom = line_y + frac * ink_h * k;
        let baseline = bottom - ink.max.y * k;
        let left = cx - (ink.min.x + ink.max.x) / 2.0 * k;
        let top = baseline - face.metrics().ascent * size;
        self.canvas.text(self.p(left, top), Anchor::LEFT_TOP, s, Font::Music, size, color);
        true
    }

    /// The neutral clef of a drum staff: two thick bars over the middle
    /// three lines.
    fn percussion_clef(&self, x: f32, y: f32) {
        let m = self.m;
        let z = self.z();
        let (top, h) = (y + m.notation_top + m.staff_gap, 2.0 * m.staff_gap);
        for dx in [6.0, 12.0] {
            self.canvas.fill_rect(Rect::from_min_size(self.p(x + dx * z, top), 3.0 * z, h), 0.0, self.pal.ink);
        }
    }

    fn clef(&self, x: f32, y: f32, clef: Clef) {
        let m = self.m;
        let ink = self.pal.ink;
        let z = self.z();
        let cx = x + 10.0 * z;
        // staff lines from the top: 0..=4
        let line = |i: f32| y + m.notation_top + i * m.staff_gap;
        if self.music_font {
            // the spiral of the G clef on the G line, the F clef's dots around
            // the F line, the C clef's point on its C line (proportions of
            // standard engraving)
            let placed = match clef {
                Clef::Treble => self.glyph_on("𝄞", cx, line(3.0), 0.37, 7.0, ink),
                Clef::Bass => self.glyph_on("𝄢", cx, line(1.0), 0.55, 2.9, ink),
                Clef::Alto => self.glyph_on("𝄡", cx, line(2.0), 0.5, 4.0, ink),
                Clef::Tenor => self.glyph_on("𝄡", cx, line(1.0), 0.5, 4.0, ink),
            };
            if placed {
                return;
            }
            match clef {
                Clef::Treble => self.glyph(cx, line(3.0) + 1.0, Anchor::CENTER_CENTER, "𝄞", 40.0, ink),
                Clef::Bass => self.glyph(cx, line(1.4), Anchor::CENTER_CENTER, "𝄢", 30.0, ink),
                Clef::Alto | Clef::Tenor => {
                    let l = if clef == Clef::Alto { 2.0 } else { 1.0 };
                    self.glyph(cx, line(l), Anchor::CENTER_CENTER, "𝄡", 30.0, ink)
                }
            }
        } else {
            let label = match clef {
                Clef::Treble => "G",
                Clef::Bass => "F",
                _ => "C",
            };
            self.text(cx, line(2.0), Anchor::CENTER_CENTER, label, 22.0, ink);
        }
    }

    fn key_signature(&self, mut x: f32, y: f32, key: i8, clef: Clef) -> f32 {
        let m = self.m;
        let bottom = notation::bottom_line_step(clef);
        let sharps = key > 0;
        let (order, sym) = if sharps { (notation::SHARP_ORDER, Accidental::Sharp) } else { (notation::FLAT_ORDER, Accidental::Flat) };
        // Each accidental goes in the octave that keeps it inside a 7-step
        // window ending at `top` (diatonic steps, C0 = 0): the standard
        // engraving positions, e.g. treble sharps F5 C5 G5 D5 A4 E5 B4.
        let top = match (clef, sharps) {
            (Clef::Treble, true) => 39,  // G5
            (Clef::Treble, false) => 37, // E5
            (Clef::Bass, true) => 25,    // G3
            (Clef::Bass, false) => 23,   // E3
            (Clef::Alto, true) => 32,    // G4
            (Clef::Alto, false) => 30,   // E4
            (Clef::Tenor, _) => 30,      // E4 (tenor sharps start low: F3 C4 G3 …)
        };
        for &letter in order.iter().take(key.unsigned_abs() as usize) {
            let mut step = top / 7 * 7 + letter;
            while step > top {
                step -= 7;
            }
            while step < top - 6 {
                step += 7;
            }
            let sy = y + m.staff_step_y(step - bottom);
            self.accidental(x + 4.0 * self.z(), sy, sym, self.pal.ink);
            x += 8.0 * self.z();
        }
        x + 4.0 * self.z()
    }

    /// An accidental centred on its line or space (the flat by its bowl).
    fn accidental(&self, x: f32, y: f32, a: Accidental, color: Color) {
        let (s, frac, height) = match a {
            Accidental::Sharp => ("♯", 0.5, 2.6),
            Accidental::Flat => ("♭", 0.25, 2.3),
            Accidental::Natural => ("♮", 0.5, 2.6),
        };
        if self.music_font && self.glyph_on(s, x, y, frac, height, color) {
            return;
        }
        let dy = if a == Accidental::Flat { -2.0 * self.z() } else { 0.0 };
        self.glyph(x, y + dy, Anchor::CENTER_CENTER, s, 15.0, color);
    }

    // ----- standard notation -----

    #[allow(clippy::too_many_arguments)]
    fn notation_voice(
        &self,
        y: f32,
        entries: &[Entry],
        measure: &Measure,
        track: &Track,
        h: &MeasureHeader,
        v: usize,
        two_voices: bool,
        percussion: bool,
        color: Color,
        measure_index: usize,
        moving: &[MovingNote],
    ) {
        let m = self.m;
        let z = self.z();
        let bottom = notation::bottom_line_step(measure.clef);
        // Guitar-family parts are written an octave above sounding pitch.
        let written_shift = notation::written_shift(track.strings.iter().map(|s| s.value).min().unwrap_or(60));
        let mut acc = AccidentalState::new(measure.key_signature);
        let rx = m.staff_gap * 0.62;
        let ry = m.staff_gap * 0.45;

        struct Head {
            x: f32,
            ys: Vec<f32>,
            value: NoteValue,
            rest: bool,
            offset: Tick,
            division: Division,
        }
        let mut heads: Vec<Head> = Vec::with_capacity(entries.len());

        for e in entries {
            let d = e.voice.duration;
            let mut ys = Vec::new();
            if !e.voice.is_rest() {
                let mut pitches: Vec<(i32, bool, u8, u8)> = e
                    .voice
                    .notes
                    .iter()
                    .map(|n| {
                        let p = if percussion { tg_model::drums::piece(n.fret).staff_pitch } else { track.note_pitch(n) + written_shift };
                        (p, n.tied, n.fret, n.string)
                    })
                    .collect();
                pitches.sort();
                for (pitch, tied, drum_key, string) in pitches {
                    let sp = notation::spell(pitch, if percussion { 0 } else { measure.key_signature });
                    let rel = sp.step - bottom;
                    let ny = y + m.staff_step_y(rel);
                    // ledger lines
                    let lx = (e.x - rx * 1.7, e.x + rx * 1.7);
                    let mut s = -2;
                    while s >= rel {
                        let ly = y + m.staff_step_y(s);
                        self.line((lx.0, ly), (lx.1, ly), 1.0, color);
                        s -= 2;
                    }
                    let mut s = 10;
                    while s <= rel {
                        let ly = y + m.staff_step_y(s);
                        self.line((lx.0, ly), (lx.1, ly), 1.0, color);
                        s += 2;
                    }
                    let head = moving_ink(
                        color,
                        self.pal.moving,
                        moving,
                        MovingNote { track: self.track, measure: measure_index, beat: e.beat, voice: v, string },
                    );
                    if !percussion
                        && !tied
                        && let Some(a) = acc.print(sp)
                    {
                        self.accidental(e.x - rx * 2.4, ny, a, head);
                    }
                    let hollow = matches!(d.value, NoteValue::Whole | NoteValue::Half);
                    if percussion {
                        self.drum_notehead(e.x, ny, rx, ry, hollow, tg_model::drums::piece(drum_key).notehead, head);
                    } else {
                        self.notehead(e.x, ny, rx, ry, hollow, head);
                    }
                    if d.dotted || d.double_dotted {
                        let dy = if rel % 2 == 0 { -m.staff_gap / 2.0 } else { 0.0 };
                        self.dot(e.x + rx * 2.0, ny + dy, 1.6 * z, head);
                        if d.double_dotted {
                            self.dot(e.x + rx * 2.8, ny + dy, 1.6 * z, head);
                        }
                    }
                    ys.push(ny);
                }
            } else {
                self.rest(e.x, y, d.value, color, two_voices, v);
            }
            heads.push(Head { x: e.x, ys, value: d.value, rest: e.voice.is_rest(), offset: e.offset, division: d.division });
        }

        // stems, flags, beams
        let middle = y + m.staff_step_y(4);
        let group_len = beam_group_length(h.time_signature);
        let mut i = 0;
        while i < heads.len() {
            let hd = &heads[i];
            if hd.rest || hd.value == NoteValue::Whole {
                i += 1;
                continue;
            }
            // collect a beam group
            let mut j = i + 1;
            if hd.value >= NoteValue::Eighth {
                let g = hd.offset / group_len;
                while j < heads.len()
                    && !heads[j].rest
                    && heads[j].value >= NoteValue::Eighth
                    && heads[j].offset / group_len == g
                    && heads[j].division == hd.division
                {
                    j += 1;
                }
            }
            let group = &heads[i..j];
            // Drum parts in one voice are written with every stem up.
            let up = if two_voices {
                v == 0
            } else if percussion {
                true
            } else {
                let avg: f32 =
                    group.iter().flat_map(|h| h.ys.iter()).sum::<f32>() / group.iter().map(|h| h.ys.len()).sum::<usize>().max(1) as f32;
                avg >= middle
            };
            let stem_len = 3.4 * m.staff_gap;
            let beam_y = if up {
                group.iter().flat_map(|h| h.ys.iter()).cloned().fold(f32::MAX, f32::min) - stem_len
            } else {
                group.iter().flat_map(|h| h.ys.iter()).cloned().fold(f32::MIN, f32::max) + stem_len
            };
            let stem_x = |h: &Head| if up { h.x + rx * 0.92 } else { h.x - rx * 0.92 };
            for hh in group {
                let (lo, hi) = (hh.ys.iter().cloned().fold(f32::MAX, f32::min), hh.ys.iter().cloned().fold(f32::MIN, f32::max));
                let from = if up { hi } else { lo };
                let to = if group.len() > 1 {
                    beam_y
                } else if up {
                    lo - stem_len
                } else {
                    hi + stem_len
                };
                self.line((stem_x(hh), from), (stem_x(hh), to), 1.1, color);
            }
            let thick = 3.2 * z;
            let gap = 5.0 * z * if up { 1.0 } else { -1.0 };
            if group.len() == 1 {
                let hh = &group[0];
                let flags = flag_count(hh.value);
                let lo = hh.ys.iter().cloned().fold(f32::MAX, f32::min);
                let hi = hh.ys.iter().cloned().fold(f32::MIN, f32::max);
                let tip = if up { lo - stem_len } else { hi + stem_len };
                for k in 0..flags {
                    let fy = tip + k as f32 * gap;
                    let sx = stem_x(hh);
                    let dir = if up { 1.0 } else { -1.0 };
                    self.polyline(
                        &[
                            (sx, fy),
                            (sx + 4.0 * z, fy + dir * 4.0 * z),
                            (sx + 7.0 * z, fy + dir * 9.0 * z),
                            (sx + 5.0 * z, fy + dir * 13.0 * z),
                        ],
                        1.4,
                        color,
                    );
                }
            } else {
                let x0 = stem_x(&group[0]);
                let x1 = stem_x(group.last().expect("len>1"));
                self.beam(x0, x1, beam_y, thick, up, color);
                // secondary beams
                for level in 1..4 {
                    let by = beam_y + level as f32 * gap;
                    let mut k = 0;
                    while k < group.len() {
                        if flag_count(group[k].value) > level {
                            let mut l = k;
                            while l + 1 < group.len() && flag_count(group[l + 1].value) > level {
                                l += 1;
                            }
                            let (a, b) = if l > k {
                                (stem_x(&group[k]), stem_x(&group[l]))
                            } else if k + 1 < group.len() {
                                (stem_x(&group[k]), stem_x(&group[k]) + 7.0 * z)
                            } else {
                                (stem_x(&group[k]) - 7.0 * z, stem_x(&group[k]))
                            };
                            self.beam(a, b, by, thick, up, color);
                            k = l + 1;
                        } else {
                            k += 1;
                        }
                    }
                }
            }
            // tuplet number
            if !group[0].division.is_normal() {
                let cx = (group[0].x + group.last().expect("non-empty").x) / 2.0;
                let ty = if up { beam_y - 7.0 * z } else { beam_y + 7.0 * z };
                self.text(cx, ty, Anchor::CENTER_CENTER, &group[0].division.enters.to_string(), 9.0, color);
            }
            i = j;
        }
    }

    fn beam(&self, x0: f32, x1: f32, y: f32, thick: f32, up: bool, color: Color) {
        let (a, b) = if up { (y, y + thick) } else { (y - thick, y) };
        self.canvas.fill_rect(Rect::from_min_max(self.p(x0 - 0.5, a), self.p(x1 + 0.5, b)), 0.0, color);
    }

    fn notehead(&self, x: f32, y: f32, rx: f32, ry: f32, hollow: bool, color: Color) {
        let c = self.p(x, y);
        let angle: f32 = -0.35;
        let (s, co) = angle.sin_cos();
        let pts: Vec<Point> = (0..20)
            .map(|i| {
                let t = i as f32 / 20.0 * std::f32::consts::TAU;
                let (px, py) = (rx * t.cos(), ry * t.sin());
                c.offset(px * co - py * s, px * s + py * co)
            })
            .collect();
        if hollow {
            self.canvas.closed_polyline(&pts, 1.6, color);
        } else {
            self.canvas.fill_polygon(&pts, color);
        }
    }

    /// A drum notehead in the shape the kit table gives the piece.
    #[allow(clippy::too_many_arguments)]
    fn drum_notehead(&self, x: f32, y: f32, rx: f32, ry: f32, hollow: bool, shape: tg_model::drums::Notehead, color: Color) {
        use tg_model::drums::Notehead;
        let cross = |r: f32| {
            self.line((x - r, y - ry), (x + r, y + ry), 1.5, color);
            self.line((x - r, y + ry), (x + r, y - ry), 1.5, color);
        };
        match shape {
            Notehead::Normal => self.notehead(x, y, rx, ry, hollow, color),
            Notehead::X => cross(rx),
            Notehead::CircleX => {
                cross(rx * 0.75);
                let c = self.p(x, y);
                let r = rx * 1.05;
                let pts: Vec<Point> = (0..24)
                    .map(|i| {
                        let t = i as f32 / 24.0 * std::f32::consts::TAU;
                        c.offset(r * t.cos(), r * t.sin())
                    })
                    .collect();
                self.canvas.closed_polyline(&pts, 1.2, color);
            }
            Notehead::Diamond => {
                let pts = [self.p(x - rx, y), self.p(x, y - ry * 1.2), self.p(x + rx, y), self.p(x, y + ry * 1.2)];
                if hollow {
                    self.canvas.closed_polyline(&pts, 1.4, color);
                } else {
                    self.canvas.fill_polygon(&pts, color);
                }
            }
            Notehead::Triangle => {
                let pts = [self.p(x - rx, y + ry), self.p(x, y - ry * 1.2), self.p(x + rx, y + ry)];
                if hollow {
                    self.canvas.closed_polyline(&pts, 1.4, color);
                } else {
                    self.canvas.fill_polygon(&pts, color);
                }
            }
        }
    }

    fn rest(&self, x: f32, y: f32, value: NoteValue, color: Color, two_voices: bool, v: usize) {
        let m = self.m;
        let z = self.z();
        let shift = if two_voices { if v == 0 { -1.5 } else { 1.5 } } else { 0.0 } * m.staff_gap;
        let mid = y + m.notation_top + 2.0 * m.staff_gap + shift;
        match value {
            NoteValue::Whole => {
                self.canvas.fill_rect(Rect::from_min_size(self.p(x - 5.0 * z, mid - m.staff_gap), 10.0 * z, m.staff_gap * 0.5), 0.0, color);
            }
            NoteValue::Half => {
                self.canvas.fill_rect(
                    Rect::from_min_size(self.p(x - 5.0 * z, mid - m.staff_gap * 0.5), 10.0 * z, m.staff_gap * 0.5),
                    0.0,
                    color,
                );
            }
            _ if self.music_font => {
                let g = match value {
                    NoteValue::Quarter => "𝄽",
                    NoteValue::Eighth => "𝄾",
                    NoteValue::Sixteenth => "𝄿",
                    NoteValue::ThirtySecond => "𝅀",
                    _ => "𝅁",
                };
                self.glyph(x, mid, Anchor::CENTER_CENTER, g, 26.0, color);
            }
            _ => {
                // simple vector fallback
                self.polyline(
                    &[
                        (x - 2.0 * z, mid - 10.0 * z),
                        (x + 3.0 * z, mid - 4.0 * z),
                        (x - 2.0 * z, mid + 2.0 * z),
                        (x + 3.0 * z, mid + 9.0 * z),
                    ],
                    2.0,
                    color,
                );
            }
        }
    }

    // ----- tablature -----

    fn tab_rhythm(&self, y: f32, entries: &[Entry], h: &MeasureHeader, color: Color) {
        let m = self.m;
        let z = self.z();
        let top = y + m.tab_bottom() + m.tab_gap * 0.7;
        let base = y + m.rhythm_y + 12.0 * z;
        let group_len = beam_group_length(h.time_signature);
        let mut i = 0;
        while i < entries.len() {
            let e = &entries[i];
            let value = e.voice.duration.value;
            if e.voice.is_rest() || value <= NoteValue::Half {
                if value == NoteValue::Half && !e.voice.is_rest() {
                    self.line((e.x, top + 8.0 * z), (e.x, base), 1.0, color);
                }
                i += 1;
                continue;
            }
            let mut j = i + 1;
            if value >= NoteValue::Eighth {
                while j < entries.len()
                    && !entries[j].voice.is_rest()
                    && entries[j].voice.duration.value >= NoteValue::Eighth
                    && entries[j].offset / group_len == e.offset / group_len
                {
                    j += 1;
                }
            }
            for e in &entries[i..j] {
                self.line((e.x, top), (e.x, base), 1.0, color);
            }
            if j - i > 1 {
                self.beam(entries[i].x, entries[j - 1].x, base, 2.5 * z, false, color);
                for k in i..j {
                    if flag_count(entries[k].voice.duration.value) > 1 {
                        let x = entries[k].x;
                        let (a, b) = if k + 1 < j { (x, entries[k + 1].x.min(x + 8.0 * z)) } else { (x - 6.0 * z, x) };
                        self.beam(a, b, base - 4.5 * z, 2.5 * z, false, color);
                    }
                }
            } else {
                for f in 0..flag_count(value) {
                    let fy = base - f as f32 * 4.5 * z;
                    self.line((e.x, fy), (e.x + 6.0 * z, fy - 6.0 * z), 1.3, color);
                }
            }
            if e.voice.duration.dotted {
                self.dot(e.x + 4.0 * z, base - 2.0 * z, 1.5 * z, color);
            }
            i = j;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tab_voice(
        &self,
        y: f32,
        entries: &[Entry],
        v: usize,
        color: Color,
        play_at: Option<Tick>,
        lines: LineRuns,
        measure_index: usize,
        moving: &[MovingNote],
    ) {
        let m = self.m;
        let z = self.z();
        let pal = self.pal;
        let font = 11.0;
        let mut points: Vec<(f32, String)> = Vec::with_capacity(entries.len());
        for (ei, e) in entries.iter().enumerate() {
            let mut labels: Vec<&str> = Vec::new();
            // sounding now: playback is between this entry's start and end
            let sounding = play_at.is_some_and(|at| e.offset <= at && at < e.offset + e.voice.duration.ticks());
            for n in &e.voice.notes {
                let sy = y + m.string_y(n.string);
                let ef = &n.effect;
                let s = if ef.dead_note {
                    "x".to_string()
                } else if n.tied || ef.ghost_note {
                    format!("({})", n.fret)
                } else if ef.harmonic.is_some() {
                    format!("<{}>", n.fret)
                } else {
                    n.fret.to_string()
                };
                let w = (s.len() as f32 * 6.2 + 3.0) * z;
                // paper behind the number hides the string line
                self.canvas.fill_rect(Rect::from_center_size(self.p(e.x, sy), w, m.tab_gap * 0.9), 0.0, pal.paper);
                if sounding {
                    let hi = Rect::from_center_size(self.p(e.x, sy), w + 7.0 * z, m.tab_gap * 1.15);
                    self.canvas.fill_rect(hi, 4.0 * z, pal.sounding);
                    self.canvas.stroke_rect(hi.shrink(0.75), 4.0 * z, 1.5, pal.play);
                }
                let c = if sounding {
                    pal.ink
                } else if n.tied {
                    pal.faint
                } else {
                    moving_ink(
                        color,
                        pal.moving,
                        moving,
                        MovingNote { track: self.track, measure: measure_index, beat: e.beat, voice: v, string: n.string },
                    )
                };
                self.text(e.x, sy, Anchor::CENTER_CENTER, &s, font, c);
                if let Some(g) = ef.grace {
                    let gs = if g.dead { "x".to_string() } else { g.fret.to_string() };
                    self.text(e.x - 11.0 * z, sy - 1.0 * z, Anchor::RIGHT_CENTER, &gs, 8.0, c);
                }
                // links to the next note on this string
                if (ef.hammer || ef.slide.is_some_and(|sl| sl.targets_next_note()))
                    && let Some(nx) = next_on_string(entries, ei, n.string)
                {
                    let (x0, x1) = (e.x + w * 0.5, nx.0 - 6.0 * z);
                    if ef.hammer {
                        let mid = (e.x + nx.0) / 2.0;
                        let pts = arc(self.p(e.x, sy - m.tab_gap * 0.45), self.p(nx.0, sy - m.tab_gap * 0.45), 5.0 * z);
                        self.canvas.polyline(&pts, 1.0, c);
                        let label = if nx.1 >= n.fret { "H" } else { "P" };
                        self.text(mid, sy - m.tab_gap * 0.8, Anchor::CENTER_BOTTOM, label, 8.0, c);
                    } else if x1 > x0 {
                        let up = nx.1 >= n.fret;
                        let d = m.tab_gap * 0.25 * if up { 1.0 } else { -1.0 };
                        self.line((x0, sy + d), (x1, sy - d), 1.1, c);
                    }
                }
                match ef.slide {
                    Some(Slide::InFromBelow) => self.line((e.x - 14.0 * z, sy + 3.0 * z), (e.x - 6.0 * z, sy - 1.0 * z), 1.1, c),
                    Some(Slide::InFromAbove) => self.line((e.x - 14.0 * z, sy - 3.0 * z), (e.x - 6.0 * z, sy + 1.0 * z), 1.1, c),
                    Some(Slide::OutDownward) => self.line((e.x + 6.0 * z, sy - 1.0 * z), (e.x + 14.0 * z, sy + 3.0 * z), 1.1, c),
                    Some(Slide::OutUpward) => self.line((e.x + 6.0 * z, sy + 1.0 * z), (e.x + 14.0 * z, sy - 3.0 * z), 1.1, c),
                    _ => {}
                }
                if let Some(b) = &ef.bend {
                    self.bend_arrow(e.x + w * 0.5, sy, y + m.effects_y, b.max_quarter_tones(), c);
                }
                if ef.tapping {
                    labels.push("T");
                }
                if ef.slapping {
                    labels.push("S");
                }
                if ef.popping {
                    labels.push("P");
                }
                if ef.trill.is_some() {
                    labels.push("tr");
                }
                if ef.tremolo_picking.is_some() {
                    labels.push("≡");
                }
                if ef.fade_in {
                    labels.push("<");
                }
                if ef.accentuated {
                    labels.push(">");
                }
                if ef.heavy_accentuated {
                    labels.push("^");
                }
                if ef.staccato {
                    labels.push("·");
                }
                if matches!(ef.harmonic, Some(Harmonic { kind: HarmonicKind::Artificial, .. })) {
                    labels.push("A.H.");
                }
                if matches!(ef.harmonic, Some(Harmonic { kind: HarmonicKind::Pinch, .. })) {
                    labels.push("P.H.");
                }
            }
            labels.dedup();
            points.push((e.x, labels.join(" ")));
        }
        self.effect_lane(y, entries, &points, lines, v, color);
    }

    /// The effect lane above the tab. Line effects (P.M., let ring, vibrato,
    /// whammy) are drawn once per run: the label where it starts, then a
    /// dashed (or wavy) line to where it ends, continuing across barlines
    /// without repeating the label. One-note marks take the first row where
    /// they don't touch anything else, so nothing is drawn over anything.
    fn effect_lane(&self, y: f32, entries: &[Entry], points: &[(f32, String)], lines: LineRuns, v: usize, color: Color) {
        let m = self.m;
        let z = self.z();
        let size = 8.5;
        // rows grow away from the tab: down between the staves, up above a tab-only staff
        let dir = if m.show_notation { 1.0 } else { -1.0 };
        let row_y = |row: usize| y + m.effects_y + dir * (row + 2 * v) as f32 * 9.0 * z;
        let mut taken: [Vec<(f32, f32)>; 3] = Default::default();
        let ml_x = lines.measure_x;
        let ml_right = lines.measure_right;
        for (kind, row) in [(LineKind::PalmMute, 0usize), (LineKind::Vibrato, 0), (LineKind::LetRing, 1), (LineKind::Bar, 1)] {
            let flags: Vec<bool> = entries.iter().map(|e| line_flag(e.voice, kind)).collect();
            let mut i = 0;
            while i < flags.len() {
                if !flags[i] {
                    i += 1;
                    continue;
                }
                let start = i;
                while i + 1 < flags.len() && flags[i + 1] {
                    i += 1;
                }
                let end = i;
                i += 1;
                let from_prev = start == 0 && lines.continues_from.contains(&kind);
                let into_next = end + 1 == flags.len() && lines.continues_into.contains(&kind);
                let x0 = if from_prev { ml_x + 2.0 * z } else { entries[start].x - 5.0 * z };
                let x1 = if into_next { ml_right } else { entries[end].x + 7.0 * z };
                let ry = row_y(row);
                if kind == LineKind::Vibrato {
                    let x1 = x1.max(x0 + 14.0 * z);
                    let n = ((x1 - x0) / (1.5 * z)).max(2.0) as usize;
                    let pts: Vec<(f32, f32)> = (0..=n)
                        .map(|k| {
                            let x = x0 + (x1 - x0) * k as f32 / n as f32;
                            (x, ry + (((x - ml_x) / (6.0 * z)) * std::f32::consts::TAU).sin() * 1.8 * z)
                        })
                        .collect();
                    self.polyline(&pts, 1.1, color);
                    taken[row].push((x0, x1));
                    continue;
                }
                let mut dash_from = x0;
                if !from_prev {
                    let label = kind.label();
                    self.text(x0, ry, Anchor::LEFT_CENTER, label, size, color);
                    dash_from = x0 + self.canvas.text_width(label, Font::Text, size * z) + 2.0 * z;
                }
                if x1 > dash_from + 2.0 * z && (end > start || from_prev || into_next) {
                    let mut x = dash_from;
                    while x < x1 {
                        let to = (x + 3.0 * z).min(x1);
                        self.line((x, ry), (to, ry), 0.9, color);
                        x += 5.0 * z;
                    }
                    if !into_next {
                        // the run ends here
                        self.line((x1, ry - 3.0 * z), (x1, ry + 3.0 * z), 0.9, color);
                    }
                }
                taken[row].push((x0, x1.max(dash_from)));
            }
        }
        for (x, text) in points {
            if text.is_empty() {
                continue;
            }
            let half = self.canvas.text_width(text, Font::Text, size * z) / 2.0 + 1.5 * z;
            let (a, b) = (x - half, x + half);
            let row = (0..3).find(|&r| taken[r].iter().all(|&(p, q)| b <= p || a >= q)).unwrap_or(2);
            taken[row].push((a, b));
            self.text(*x, row_y(row), Anchor::CENTER_CENTER, text, size, color);
        }
    }

    fn bend_arrow(&self, x: f32, from_y: f32, top_y: f32, quarter_tones: i8, c: Color) {
        let z = self.z();
        let (tx, ty) = (x + 8.0 * z, top_y + 6.0 * z);
        let tip = self.p(tx, ty);
        let start = self.p(x, from_y);
        let ctrl = self.p(tx, from_y);
        let pts: Vec<Point> = (0..=10)
            .map(|i| {
                let t = i as f32 / 10.0;
                start.lerp(ctrl, t).lerp(ctrl.lerp(tip, t), t)
            })
            .collect();
        self.canvas.polyline(&pts, 1.1, c);
        self.canvas.fill_polygon(&[tip, tip.offset(-3.0 * z, 5.0 * z), tip.offset(3.0 * z, 5.0 * z)], c);
        let label = match quarter_tones {
            1 => "¼".to_string(),
            2 => "½".to_string(),
            4 => "full".to_string(),
            q if q % 4 == 0 => format!("{}", q / 4),
            q => format!("{:.1}", q as f32 / 4.0),
        };
        self.text(tx, ty - 1.0, Anchor::CENTER_BOTTOM, &label, 8.0, c);
    }
}

/// Effects drawn as a line over the notes they last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LineKind {
    PalmMute,
    LetRing,
    Vibrato,
    Bar,
}

impl LineKind {
    const ALL: [LineKind; 4] = [LineKind::PalmMute, LineKind::LetRing, LineKind::Vibrato, LineKind::Bar];

    fn label(self) -> &'static str {
        match self {
            LineKind::PalmMute => "P.M.",
            LineKind::LetRing => "let ring",
            LineKind::Vibrato => "~",
            LineKind::Bar => "w/bar",
        }
    }
}

fn line_flag(voice: &Voice, kind: LineKind) -> bool {
    voice.notes.iter().any(|n| match kind {
        LineKind::PalmMute => n.effect.palm_mute,
        LineKind::LetRing => n.effect.let_ring,
        LineKind::Vibrato => n.effect.vibrato,
        LineKind::Bar => n.effect.tremolo_bar.is_some(),
    })
}

/// Where a measure's line effects connect to its neighbours.
struct LineRuns {
    measure_x: f32,
    measure_right: f32,
    /// Runs going on from the previous measure (its last note has them).
    continues_from: Vec<LineKind>,
    /// Runs going on into the next measure (its first note has them).
    continues_into: Vec<LineKind>,
}

/// Line effects on the last (`last`) or first note of voice `v` in measure `index`.
fn edge_kinds(track: &Track, index: Option<usize>, v: usize, last: bool) -> Vec<LineKind> {
    let Some(m) = index.and_then(|i| track.measures.get(i)) else { return Vec::new() };
    let mut voices = m.beats.iter().map(|b| &b.voices[v]).filter(|x| !x.empty);
    let edge = if last { voices.next_back() } else { voices.next() };
    edge.map(|e| LineKind::ALL.into_iter().filter(|&k| line_flag(e, k)).collect()).unwrap_or_default()
}

fn next_on_string(entries: &[Entry], i: usize, string: u8) -> Option<(f32, u8)> {
    let e = entries.get(i + 1)?;
    e.voice.note_on_string(string).map(|n| (e.x, n.fret))
}

fn arc(a: Point, b: Point, height: f32) -> Vec<Point> {
    (0..=12)
        .map(|i| {
            let t = i as f32 / 12.0;
            let p = a.lerp(b, t);
            p.offset(0.0, -(t * std::f32::consts::PI).sin() * height)
        })
        .collect()
}

fn flag_count(v: NoteValue) -> usize {
    match v {
        NoteValue::Eighth => 1,
        NoteValue::Sixteenth => 2,
        NoteValue::ThirtySecond => 3,
        NoteValue::SixtyFourth => 4,
        _ => 0,
    }
}

/// Length of a beaming group: quarter in simple meters, dotted quarter in
/// compound meters (6/8, 9/8, 12/8).
fn beam_group_length(ts: TimeSignature) -> Tick {
    if ts.denominator == NoteValue::Eighth && ts.numerator.is_multiple_of(3) && ts.numerator > 3 {
        3 * NoteValue::Eighth.ticks()
    } else if ts.denominator >= NoteValue::Eighth {
        ts.denominator.ticks() * 2
    } else {
        QUARTER
    }
}
