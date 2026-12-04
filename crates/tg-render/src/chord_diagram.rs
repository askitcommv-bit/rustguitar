//! Chord diagrams: a small fretboard grid with the fingered dots, open (o)
//! and muted (x) marks and the base fret. The score draws them above beats,
//! printed pages list every chord of the song, and the chord editor draws a
//! large interactive one: all through this one function.

use crate::canvas::{Anchor, Canvas, Color, Font, Point, Rect, pt};
use tg_model::Chord;

/// Fret rows a diagram shows.
pub const ROWS: u8 = 5;

/// A barre: one finger across strings `from..=to` (model indices, 0 =
/// string 1) at an absolute fret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Barre {
    pub fret: u8,
    pub from: usize,
    pub to: usize,
}

/// Geometry of one diagram, so callers can hit-test it (the editor).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// Top-left of the grid (the nut line).
    pub grid: Point,
    pub col_gap: f32,
    pub row_gap: f32,
    pub strings: usize,
    /// Fret of the first row (1 = the nut is shown).
    pub base_fret: u8,
}

impl Geometry {
    /// Size of the whole diagram (marks above, grid) for `strings` at `scale`.
    pub fn new(top_center: Point, strings: usize, base_fret: u8, scale: f32) -> Geometry {
        let strings = strings.max(1);
        let col_gap = 5.0 * scale;
        let row_gap = 6.4 * scale;
        let width = col_gap * (strings - 1) as f32;
        Geometry {
            grid: pt(top_center.x - width / 2.0, top_center.y + 7.0 * scale),
            col_gap,
            row_gap,
            strings,
            base_fret: base_fret.max(1),
        }
    }

    /// Total height (marks + grid) at `scale`.
    pub fn height(scale: f32) -> f32 {
        7.0 * scale + 6.4 * scale * ROWS as f32 + 2.0 * scale
    }

    /// x of a string (model index 0 = string 1, drawn rightmost).
    pub fn string_x(&self, index: usize) -> f32 {
        self.grid.x + self.col_gap * (self.strings - 1 - index.min(self.strings - 1)) as f32
    }

    /// Centre y of the row holding absolute `fret` (fret >= base).
    pub fn fret_y(&self, fret: u8) -> f32 {
        self.grid.y + self.row_gap * (fret.saturating_sub(self.base_fret) as f32 + 0.5)
    }

    pub fn width(&self) -> f32 {
        self.col_gap * (self.strings - 1) as f32
    }

    /// The grid's rectangle.
    pub fn grid_rect(&self) -> Rect {
        Rect::from_min_size(self.grid, self.width(), self.row_gap * ROWS as f32)
    }

    /// (string index, fret) under a point: fret 0 above the grid (open), None
    /// outside. Used by the editor to toggle dots.
    pub fn hit(&self, p: Point) -> Option<(usize, u8)> {
        let col = ((p.x - self.grid.x) / self.col_gap).round();
        if col < -0.5 || col > (self.strings - 1) as f32 + 0.5 || (p.x - self.grid.x - col * self.col_gap).abs() > self.col_gap * 0.6 {
            return None;
        }
        let index = self.strings - 1 - col.clamp(0.0, (self.strings - 1) as f32) as usize;
        let row = (p.y - self.grid.y) / self.row_gap;
        if row < -1.4 || row >= ROWS as f32 {
            return None;
        }
        let fret = if row < 0.0 { 0 } else { self.base_fret + row as u8 };
        Some((index, fret))
    }
}

/// The base fret a diagram shows for a chord: its own first fret, or the
/// nut when every fretted note fits in the first rows.
pub fn base_fret(chord: &Chord) -> u8 {
    let frets = chord.strings.iter().flatten().copied().filter(|&f| f > 0);
    let (lo, hi) = frets.fold((u8::MAX, 0), |(lo, hi), f| (lo.min(f), hi.max(f)));
    if lo == u8::MAX || hi <= ROWS {
        1
    } else if chord.first_fret > 0 && chord.first_fret <= lo {
        chord.first_fret
    } else {
        lo
    }
}

/// Draw a chord diagram with its top centred at `top_center`. `scale` is 1
/// for the small score size. `barres` come from the chord engine.
pub fn draw(canvas: &dyn Canvas, top_center: Point, chord: &Chord, strings: usize, barres: &[Barre], scale: f32, ink: Color) -> Geometry {
    draw_from(canvas, top_center, chord, strings, barres, scale, ink, base_fret(chord))
}

/// [`draw`] with the fret of the first row chosen by the caller (the chord
/// editor scrolls its window up and down the neck).
#[allow(clippy::too_many_arguments)]
pub fn draw_from(
    canvas: &dyn Canvas,
    top_center: Point,
    chord: &Chord,
    strings: usize,
    barres: &[Barre],
    scale: f32,
    ink: Color,
    base: u8,
) -> Geometry {
    let g = Geometry::new(top_center, strings, base, scale);
    let w = g.width();
    let line = (0.8 * scale).max(0.6);
    // frets
    for r in 0..=ROWS {
        let y = g.grid.y + r as f32 * g.row_gap;
        let width = if r == 0 && g.base_fret == 1 { 2.4 * scale } else { line };
        canvas.line(pt(g.grid.x, y), pt(g.grid.x + w, y), width, ink);
    }
    // strings
    for s in 0..g.strings {
        let x = g.string_x(s);
        canvas.line(pt(x, g.grid.y), pt(x, g.grid.y + g.row_gap * ROWS as f32), line, ink);
    }
    if g.base_fret > 1 {
        canvas.text(
            pt(g.grid.x - 2.5 * scale, g.fret_y(g.base_fret)),
            Anchor::RIGHT_CENTER,
            &format!("{}fr", g.base_fret),
            Font::Text,
            6.5 * scale,
            ink,
        );
    }
    let dot_r = (g.col_gap * 0.42).min(g.row_gap * 0.42);
    for b in barres {
        if b.fret < g.base_fret || b.fret >= g.base_fret + ROWS || b.from == b.to {
            continue;
        }
        let (x0, x1) = (g.string_x(b.to.min(g.strings - 1)), g.string_x(b.from.min(g.strings - 1)));
        let y = g.fret_y(b.fret);
        let r = Rect::from_min_max(pt(x0.min(x1) - dot_r, y - dot_r), pt(x0.max(x1) + dot_r, y + dot_r));
        canvas.fill_rect(r, dot_r, ink);
    }
    for (s, fret) in chord.strings.iter().enumerate().take(g.strings) {
        let x = g.string_x(s);
        let mark_y = g.grid.y - 3.6 * scale;
        match *fret {
            None => {
                let d = 1.6 * scale;
                canvas.line(pt(x - d, mark_y - d), pt(x + d, mark_y + d), line, ink);
                canvas.line(pt(x - d, mark_y + d), pt(x + d, mark_y - d), line, ink);
            }
            Some(0) => canvas.stroke_circle(pt(x, mark_y), 1.8 * scale, line, ink),
            Some(f) if f >= g.base_fret && f < g.base_fret + ROWS => canvas.fill_circle(pt(x, g.fret_y(f)), dot_r, ink),
            Some(_) => {}
        }
    }
    g
}

/// Barres of a chord shape, from the chord engine's fingering (the index
/// finger across F and Bm shapes, mini-barres where a shape needs them).
pub fn barres(chord: &Chord) -> Vec<Barre> {
    tg_chords::fingering(&chord.strings)
        .map(|f| f.barres.iter().map(|b| Barre { fret: b.fret, from: b.strings.0, to: b.strings.1 }).collect())
        .unwrap_or_default()
}

/// Finger numbers (or "T" for the thumb) inside the dots of a diagram
/// drawn by [`draw`], for the chord editor's large diagram.
pub fn draw_fingers(canvas: &dyn Canvas, g: &Geometry, chord: &Chord, size: f32, color: Color) {
    let Some(f) = tg_chords::fingering(&chord.strings) else { return };
    for (s, (fret, finger)) in chord.strings.iter().zip(&f.fingers).enumerate().take(g.strings) {
        let (Some(fret), Some(finger)) = (fret, finger) else { continue };
        if *fret < g.base_fret || *fret >= g.base_fret + ROWS {
            continue;
        }
        // on a barre only the lowest string shows the number
        if f.barres.iter().any(|b| b.fret == *fret && b.finger == *finger && s != b.strings.1) {
            continue;
        }
        canvas.text(pt(g.string_x(s), g.fret_y(*fret)), Anchor::CENTER_CENTER, finger.label(), Font::Bold, size, color);
    }
}
