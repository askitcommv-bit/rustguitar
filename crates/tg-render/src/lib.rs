//! Score drawing independent of any output.
//!
//! The painter in [`score`] walks a [`tg_layout::Layout`] and draws through
//! the small [`Canvas`] trait, so the screen (egui), PDF files and the
//! printer all render the same notation from the same code.

pub mod canvas;
pub mod chord_diagram;
pub mod fonts;
pub mod notation;
pub mod page;
pub mod palette;
pub mod pdf;
pub mod score;
pub mod svg;

pub use canvas::{Align, Anchor, Canvas, Color, Font, Point, Rect, Scaled, pt};
pub use palette::Palette;
pub use score::{CaretMark, Marks, MovingNote, ScorePainter, Style};
