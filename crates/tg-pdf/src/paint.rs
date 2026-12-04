//! How paths are filled and stroked.

use crate::geom::Color;

/// Which regions of a self-intersecting path count as inside.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// A simple on/off dash pattern, in points. `phase` shifts where the pattern
/// starts along the path. Enough for "let ring" or "P.M." extension lines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dash {
    pub on: f32,
    pub off: f32,
    pub phase: f32,
}

impl Dash {
    pub const fn new(on: f32, off: f32) -> Self {
        Self { on, off, phase: 0.0 }
    }
}

/// Stroke style. `width` is in points (scaled by any active transform).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub color: Color,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f32,
    pub dash: Option<Dash>,
}

impl Stroke {
    /// A solid stroke with butt caps and miter joins (PDF's defaults).
    pub const fn new(width: f32, color: Color) -> Self {
        Self { width, color, cap: LineCap::Butt, join: LineJoin::Miter, miter_limit: 10.0, dash: None }
    }

    pub const fn cap(mut self, cap: LineCap) -> Self {
        self.cap = cap;
        self
    }

    pub const fn join(mut self, join: LineJoin) -> Self {
        self.join = join;
        self
    }

    pub const fn dash(mut self, dash: Dash) -> Self {
        self.dash = Some(dash);
        self
    }
}
