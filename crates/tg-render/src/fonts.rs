//! The system fonts the score is drawn with, for the backends that place
//! glyphs themselves (PDF, the Windows printer). The screen uses the same
//! files through egui (the app's `fonts.rs` takes its paths from here).
//!
//! Text is split into runs by face the way egui falls back: a character the
//! first face lacks comes from the next face of the chain. Text is placed
//! with egui's rule (a box one row tall, the baseline `ascent` below its top,
//! both from the chain's first face), so print matches the screen.

use crate::canvas::{Anchor, Font, Point, pt};
use std::ops::Range;
use std::sync::OnceLock;

/// A font file: path, the face name GDI knows it by, and whether it is bold.
pub type FontFile = (&'static str, &'static str, bool);

/// Interface and score text, first readable file wins.
pub const SANS: &[FontFile] = &[
    ("C:/Windows/Fonts/segoeui.ttf", "Segoe UI", false),
    ("C:/Windows/Fonts/tahoma.ttf", "Tahoma", false),
    ("C:/Windows/Fonts/arial.ttf", "Arial", false),
    ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "DejaVu Sans", false),
];
pub const BOLD: &[FontFile] = &[
    ("C:/Windows/Fonts/segoeuib.ttf", "Segoe UI", true),
    ("C:/Windows/Fonts/tahomabd.ttf", "Tahoma", true),
    ("C:/Windows/Fonts/arialbd.ttf", "Arial", true),
    ("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", "DejaVu Sans", true),
];
/// Music symbols (clefs, rests, accidentals).
pub const MUSIC: &[FontFile] = &[
    ("C:/Windows/Fonts/seguisym.ttf", "Segoe UI Symbol", false),
    ("/System/Library/Fonts/Apple Symbols.ttf", "Apple Symbols", false),
    ("/usr/share/fonts/truetype/freefont/FreeSerif.ttf", "FreeSerif", false),
    ("/usr/share/fonts/gnu-free/FreeSerif.otf", "FreeSerif", false),
    ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "DejaVu Sans", false),
];

/// One loaded face.
pub struct Face {
    pub font: tg_pdf::Font,
    /// Name to ask GDI for (with `bold`).
    pub gdi_name: &'static str,
    pub bold: bool,
}

/// The loaded faces and the fallback chain of each [`Font`].
pub struct FontSet {
    pub faces: Vec<Face>,
    text: Vec<usize>,
    bold: Vec<usize>,
    music: Vec<usize>,
}

fn load(files: &[FontFile]) -> Option<Face> {
    files.iter().find_map(|&(path, gdi_name, bold)| {
        let bytes = std::fs::read(path).ok()?;
        tg_pdf::Font::new(bytes).ok().map(|font| Face { font, gdi_name, bold })
    })
}

impl FontSet {
    /// The system fonts, loaded on first use (a few milliseconds) and kept.
    /// `None` when no text font can be read at all.
    pub fn system() -> Option<&'static FontSet> {
        static SET: OnceLock<Option<FontSet>> = OnceLock::new();
        SET.get_or_init(FontSet::load).as_ref()
    }

    fn load() -> Option<FontSet> {
        let mut faces = Vec::new();
        let sans = load(SANS).map(|f| {
            faces.push(f);
            faces.len() - 1
        })?;
        let mut idx = |f: Option<Face>| {
            f.map(|f| {
                faces.push(f);
                faces.len() - 1
            })
        };
        let bold = idx(load(BOLD));
        let music = idx(load(MUSIC));
        let text: Vec<usize> = std::iter::once(sans).chain(music).collect();
        let bold_chain: Vec<usize> = bold.into_iter().chain([sans]).chain(music).collect();
        let music_chain: Vec<usize> = music.into_iter().chain([sans]).collect();
        Some(FontSet { faces, text, bold: bold_chain, music: music_chain })
    }

    pub fn chain(&self, font: Font) -> &[usize] {
        match font {
            Font::Text => &self.text,
            Font::Bold => &self.bold,
            Font::Music => &self.music,
        }
    }

    /// Split `text` into runs of one face each.
    pub fn runs(&self, font: Font, text: &str) -> Vec<(usize, Range<usize>)> {
        let chain = self.chain(font);
        let mut out: Vec<(usize, Range<usize>)> = Vec::new();
        for (i, c) in text.char_indices() {
            let face = chain.iter().copied().find(|&f| self.faces[f].font.has_char(c)).unwrap_or(chain[0]);
            let end = i + c.len_utf8();
            match out.last_mut() {
                Some((f, r)) if *f == face => r.end = end,
                _ => out.push((face, i..end)),
            }
        }
        out
    }

    pub fn width(&self, font: Font, text: &str, size: f32) -> f32 {
        self.runs(font, text).into_iter().map(|(f, r)| self.faces[f].font.measure(&text[r], size)).sum()
    }

    /// The left end of the baseline for `text` anchored at `pos`.
    pub fn baseline(&self, font: Font, pos: Point, anchor: Anchor, text: &str, size: f32) -> Point {
        let m = self.faces[self.chain(font)[0]].font.metrics();
        let ascent = m.ascent * size;
        let row = (m.ascent - m.descent + m.leading) * size;
        let width = self.width(font, text, size);
        let left = pos.x - width * anchor.h.factor();
        let top = pos.y - row * anchor.v.factor();
        pt(left, top + ascent)
    }
}
