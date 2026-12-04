//! Minimal PDF writer: vector pages with TrueType text.
//!
//! Built for printing scores: the same drawing code that paints the screen
//! renders to a [`Page`] through a backend-neutral canvas (in `tg-render`).
//!
//! - **Page space** is y-down with the origin at the top-left, in points,
//!   like the screen. The writer flips to PDF's y-up space once per page, and
//!   text is counter-flipped so it never comes out mirrored.
//! - **Text** is shaped with harfrust and measured with skrifa exactly as
//!   egui does, so widths and line metrics match the editor. Fonts are
//!   embedded as small subsets (CIDFontType2, Identity-H) with a ToUnicode
//!   map, so text stays selectable and searchable; the font's licence bits
//!   are respected (see [`Embedding`]).
//! - **Output** is PDF 1.7 with Flate-compressed streams, byte-for-byte
//!   deterministic for the same input.
//!
//! ```no_run
//! use tg_pdf::{Color, Document, Font, Info, PageSize, Path, Stroke, pt};
//!
//! let font = Font::new(std::fs::read("C:/Windows/Fonts/segoeui.ttf").unwrap()).unwrap();
//! let mut doc = Document::new();
//! doc.set_info(Info { title: Some("Song".into()), ..Info::default() });
//! let f = doc.add_font(&font);
//! {
//!     let mut page = doc.page(PageSize::A4.0, PageSize::A4.1);
//!     page.text(f, 24.0, pt(72.0, 96.0), "Hello", Color::BLACK);
//!     page.stroke(&Path::line(pt(72.0, 100.0), pt(300.0, 100.0)), &Stroke::new(0.5, Color::BLACK));
//! } // the page is added when dropped
//! std::fs::write("song.pdf", doc.finish()).unwrap();
//! ```

mod content;
mod document;
mod embed;
mod error;
mod font;
mod geom;
mod object;
mod paint;
mod path;

pub use document::{Document, FontId, Info, Page, PageSize, PdfDate};
pub use error::FontError;
pub use font::{Embedding, Font, FontMetrics, PositionedGlyph};
pub use geom::{Color, Point, Rect, Transform, pt};
pub use paint::{Dash, FillRule, LineCap, LineJoin, Stroke};
pub use path::{Path, PathCmd, PathSink};

#[cfg(test)]
mod tests;
