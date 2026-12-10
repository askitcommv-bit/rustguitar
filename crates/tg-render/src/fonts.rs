//! The system fonts the score is drawn with, for the backends that place
//! glyphs themselves (PDF, the Windows printer). The screen uses the same
//! files through egui (the app's `fonts.rs` takes them from [`pick`]), so the
//! screen, print and PDF look alike.
//!
//! Each [`Role`] takes the first known file that is there; elsewhere than
//! Windows fontconfig (`fc-match`, no crate) finds one at any other place.
//! A music face must really have the clefs and rests: fontconfig answers
//! with its closest font even when none has them.
//!
//! Text is split into runs by face the way egui falls back: a character the
//! first face lacks comes from the next face of the chain. Text is placed
//! with egui's rule (a box one row tall, the baseline `ascent` below its top,
//! both from the chain's first face), so print matches the screen.

use crate::canvas::{Anchor, Font, Point, pt};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

/// A font file: path, the face name GDI knows it by, and whether it is bold.
pub type FontFile = (&'static str, &'static str, bool);

/// Interface and score text, first readable file wins.
pub const SANS: &[FontFile] = &[
    ("C:/Windows/Fonts/segoeui.ttf", "Segoe UI", false),
    ("C:/Windows/Fonts/tahoma.ttf", "Tahoma", false),
    ("C:/Windows/Fonts/arial.ttf", "Arial", false),
    // Debian/Ubuntu, Fedora, Arch, openSUSE
    ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "DejaVu Sans", false),
    ("/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf", "DejaVu Sans", false),
    ("/usr/share/fonts/TTF/DejaVuSans.ttf", "DejaVu Sans", false),
    ("/usr/share/fonts/truetype/DejaVuSans.ttf", "DejaVu Sans", false),
    // Android system fonts
    ("/system/fonts/Roboto-Regular.ttf", "Roboto", false),
    ("/system/fonts/RobotoStatic-Regular.ttf", "Roboto", false),
    ("/system/fonts/DroidSans.ttf", "Droid Sans", false),
];
pub const BOLD: &[FontFile] = &[
    ("C:/Windows/Fonts/segoeuib.ttf", "Segoe UI", true),
    ("C:/Windows/Fonts/tahomabd.ttf", "Tahoma", true),
    ("C:/Windows/Fonts/arialbd.ttf", "Arial", true),
    ("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", "DejaVu Sans", true),
    ("/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf", "DejaVu Sans", true),
    ("/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", "DejaVu Sans", true),
    ("/usr/share/fonts/truetype/DejaVuSans-Bold.ttf", "DejaVu Sans", true),
    ("/system/fonts/Roboto-Bold.ttf", "Roboto", true),
    ("/system/fonts/DroidSans-Bold.ttf", "Droid Sans", true),
];
/// Music symbols (clefs, rests, note parts, accidentals): fonts with the whole Musical
/// Symbols block, U+1D100–U+1D1FF.
pub const MUSIC: &[FontFile] = &[
    ("C:/Windows/Fonts/seguisym.ttf", "Segoe UI Symbol", false),
    ("/System/Library/Fonts/Apple Symbols.ttf", "Apple Symbols", false),
    // Noto Music: Debian/Ubuntu (fonts-noto-core), Arch (noto-fonts), Fedora, Android
    ("/usr/share/fonts/truetype/noto/NotoMusic-Regular.ttf", "Noto Music", false),
    ("/usr/share/fonts/noto/NotoMusic-Regular.ttf", "Noto Music", false),
    ("/usr/share/fonts/google-noto-music-fonts/NotoMusic-Regular.ttf", "Noto Music", false),
    ("/usr/share/fonts/google-noto/NotoMusic-Regular.ttf", "Noto Music", false),
    ("/system/fonts/NotoMusic-Regular.ttf", "Noto Music", false),
    ("/system/fonts/NotoSansSymbols-Regular-Subsetted2.ttf", "Noto Sans Symbols", false),
    ("/system/fonts/NotoSansSymbols-Regular-Subsetted.ttf", "Noto Sans Symbols", false),
    // GNU FreeSerif: Debian/Ubuntu (fonts-freefont-ttf), Fedora and Arch (gnu-free-*)
    ("/usr/share/fonts/truetype/freefont/FreeSerif.ttf", "FreeSerif", false),
    ("/usr/share/fonts/gnu-free/FreeSerif.otf", "FreeSerif", false),
    ("/usr/share/fonts/gnu-free/FreeSerif.ttf", "FreeSerif", false),
    ("/usr/share/fonts/truetype/ancient-scripts/Symbola_hint.ttf", "Symbola", false),
];
/// Without a music font, a text font's accidentals and notes (♯ ♭ ♮ ♩) still serve; clefs and
/// rests are then drawn as shapes.
const MUSIC_PARTIAL: &[FontFile] = &[
    ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "DejaVu Sans", false),
    ("/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf", "DejaVu Sans", false),
    ("/usr/share/fonts/TTF/DejaVuSans.ttf", "DejaVu Sans", false),
    ("/usr/share/fonts/truetype/DejaVuSans.ttf", "DejaVu Sans", false),
    ("/system/fonts/NotoSansSymbols-Regular-Subsetted.ttf", "Noto Sans Symbols", false),
    ("/system/fonts/NotoSansSymbols-Regular-Subsetted2.ttf", "Noto Sans Symbols", false),
    ("/system/fonts/Roboto-Regular.ttf", "Roboto", false),
];

/// The treble clef: a font that has it has the rest of the Musical Symbols block too.
const CLEF: char = '\u{1D11E}';

/// What a face is used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Text,
    Bold,
    Music,
}

/// The font file chosen for a [`Role`], read once and shared: egui draws from the same bytes
/// the PDF writer and the printer measure.
pub struct Pick {
    pub path: PathBuf,
    /// Face number in a collection (`.ttc`); 0 for plain fonts.
    pub index: u32,
    pub bytes: Arc<[u8]>,
    /// Name to ask GDI for (with `bold`); empty for a face fontconfig found.
    pub gdi_name: &'static str,
    pub bold: bool,
    /// For [`Role::Music`]: it has the clefs and rests (not just a text font's ♯ ♭ ♮).
    pub complete: bool,
}

/// The font for `role` on this system, found on first use (a few milliseconds) and kept.
pub fn pick(role: Role) -> Option<&'static Pick> {
    static PICKS: OnceLock<[Option<Pick>; 3]> = OnceLock::new();
    let picks = PICKS.get_or_init(|| [find(Role::Text), find(Role::Bold), find(Role::Music)]);
    picks[role as usize].as_ref()
}

fn find(role: Role) -> Option<Pick> {
    let (known, pattern): (&[FontFile], &str) = match role {
        Role::Text => (SANS, "sans-serif"),
        Role::Bold => (BOLD, "sans-serif:bold"),
        Role::Music => (MUSIC, ":charset=1d11e"),
    };
    let wanted = |p: &Pick| role != Role::Music || p.complete;
    known
        .iter()
        .find_map(|f| from_file(f, role).filter(wanted))
        .or_else(|| fontconfig(pattern, role).filter(wanted))
        .or_else(|| if role == Role::Music { MUSIC_PARTIAL.iter().find_map(|f| from_file(f, role)) } else { None })
}

fn from_file(&(path, gdi_name, bold): &FontFile, role: Role) -> Option<Pick> {
    load(PathBuf::from(path), 0, gdi_name, bold, role)
}

fn load(path: PathBuf, index: u32, gdi_name: &'static str, bold: bool, role: Role) -> Option<Pick> {
    let bytes: Arc<[u8]> = std::fs::read(&path).ok()?.into();
    let font = tg_pdf::Font::from_collection(Arc::clone(&bytes), index).ok()?;
    let complete = role == Role::Music && font.has_char(CLEF);
    Some(Pick { path, index, bytes, gdi_name, bold, complete })
}

/// Asks fontconfig for the best font matching `pattern`. Not on Windows, and nothing when
/// `fc-match` isn't installed.
fn fontconfig(pattern: &str, role: Role) -> Option<Pick> {
    if cfg!(any(windows, target_os = "android")) {
        return None;
    }
    let out = std::process::Command::new("fc-match").args(["--format", "%{file}\n%{index}", pattern]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let mut lines = text.lines();
    let path = PathBuf::from(lines.next()?.trim());
    let index = lines.next().and_then(|i| i.trim().parse().ok()).unwrap_or(0);
    load(path, index, "", role == Role::Bold, role)
}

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

fn face(role: Role) -> Option<Face> {
    let p = pick(role)?;
    let font = tg_pdf::Font::from_collection(Arc::clone(&p.bytes), p.index).ok()?;
    Some(Face { font, gdi_name: p.gdi_name, bold: p.bold })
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
        let sans = face(Role::Text).map(|f| {
            faces.push(f);
            faces.len() - 1
        })?;
        let mut idx = |f: Option<Face>| {
            f.map(|f| {
                faces.push(f);
                faces.len() - 1
            })
        };
        let bold = idx(face(Role::Bold));
        let music = idx(face(Role::Music));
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
