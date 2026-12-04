//! The drawing surface the score painter talks to.
//!
//! The painter only needs a handful of primitives, so the same drawing code
//! renders to the screen (egui), into a PDF and onto a printer page. Each
//! backend implements [`Canvas`]; coordinates are y-down from the top-left,
//! in the backend's own units (screen points, or layout units that the
//! backend scales to paper).
//!
//! Text is anchored to a box one text line tall: `text_width` wide and
//! `ascent - descent + line gap` of the font high, with the baseline
//! `ascent` below its top. That is how egui lays out a line, so every
//! backend places text exactly where the screen shows it.

/// A colour with straight (not premultiplied) alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    pub const WHITE: Color = Color::rgb(255, 255, 255);
    pub const TRANSPARENT: Color = Color { r: 0, g: 0, b: 0, a: 0 };

    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
        Color { r, g, b, a }
    }

    pub const fn gray(v: u8) -> Color {
        Color::rgb(v, v, v)
    }

    pub const fn with_alpha(self, a: u8) -> Color {
        Color { a, ..self }
    }

    /// Scale the opacity (0..=1).
    pub fn faded(self, f: f32) -> Color {
        Color { a: (self.a as f32 * f.clamp(0.0, 1.0)).round() as u8, ..self }
    }

    pub fn is_transparent(self) -> bool {
        self.a == 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

pub const fn pt(x: f32, y: f32) -> Point {
    Point { x, y }
}

impl Point {
    pub fn lerp(self, to: Point, t: f32) -> Point {
        pt(self.x + (to.x - self.x) * t, self.y + (to.y - self.y) * t)
    }

    pub fn offset(self, dx: f32, dy: f32) -> Point {
        pt(self.x + dx, self.y + dy)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub min: Point,
    pub max: Point,
}

impl Rect {
    pub fn from_min_max(min: Point, max: Point) -> Rect {
        Rect { min, max }
    }

    pub fn from_min_size(min: Point, w: f32, h: f32) -> Rect {
        Rect { min, max: pt(min.x + w, min.y + h) }
    }

    pub fn from_center_size(c: Point, w: f32, h: f32) -> Rect {
        Rect { min: pt(c.x - w / 2.0, c.y - h / 2.0), max: pt(c.x + w / 2.0, c.y + h / 2.0) }
    }

    pub fn width(&self) -> f32 {
        self.max.x - self.min.x
    }

    pub fn height(&self) -> f32 {
        self.max.y - self.min.y
    }

    pub fn center(&self) -> Point {
        pt((self.min.x + self.max.x) / 2.0, (self.min.y + self.max.y) / 2.0)
    }

    pub fn shrink(&self, d: f32) -> Rect {
        Rect { min: self.min.offset(d, d), max: self.max.offset(-d, -d) }
    }

    pub fn translate(&self, dx: f32, dy: f32) -> Rect {
        Rect { min: self.min.offset(dx, dy), max: self.max.offset(dx, dy) }
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        self.min.x < o.max.x && o.min.x < self.max.x && self.min.y < o.max.y && o.min.y < self.max.y
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Min,
    Center,
    Max,
}

impl Align {
    /// 0, 0.5 or 1: how much of the size lies before the anchor point.
    pub fn factor(self) -> f32 {
        match self {
            Align::Min => 0.0,
            Align::Center => 0.5,
            Align::Max => 1.0,
        }
    }
}

/// Where the anchor point sits on the text box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub h: Align,
    pub v: Align,
}

impl Anchor {
    pub const LEFT_TOP: Anchor = Anchor { h: Align::Min, v: Align::Min };
    pub const LEFT_CENTER: Anchor = Anchor { h: Align::Min, v: Align::Center };
    pub const LEFT_BOTTOM: Anchor = Anchor { h: Align::Min, v: Align::Max };
    pub const CENTER_TOP: Anchor = Anchor { h: Align::Center, v: Align::Min };
    pub const CENTER_CENTER: Anchor = Anchor { h: Align::Center, v: Align::Center };
    pub const CENTER_BOTTOM: Anchor = Anchor { h: Align::Center, v: Align::Max };
    pub const RIGHT_TOP: Anchor = Anchor { h: Align::Max, v: Align::Min };
    pub const RIGHT_CENTER: Anchor = Anchor { h: Align::Max, v: Align::Center };
    pub const RIGHT_BOTTOM: Anchor = Anchor { h: Align::Max, v: Align::Max };
}

/// The three faces the score uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Font {
    /// Interface/score text (Segoe UI on Windows).
    Text,
    /// Bold text: titles on printed pages.
    Bold,
    /// Music symbols (clefs, rests, accidentals), with text as fallback.
    Music,
}

/// A drawing surface. Methods take `&self` (like egui's painter): backends
/// that accumulate output keep it behind interior mutability.
pub trait Canvas {
    fn line(&self, a: Point, b: Point, width: f32, color: Color);
    fn polyline(&self, points: &[Point], width: f32, color: Color);
    fn closed_polyline(&self, points: &[Point], width: f32, color: Color);
    /// A convex polygon.
    fn fill_polygon(&self, points: &[Point], color: Color);
    fn fill_rect(&self, rect: Rect, radius: f32, color: Color);
    /// The stroke is centred on the rectangle's edge.
    fn stroke_rect(&self, rect: Rect, radius: f32, width: f32, color: Color);
    fn fill_circle(&self, center: Point, radius: f32, color: Color);
    fn stroke_circle(&self, center: Point, radius: f32, width: f32, color: Color);
    /// One line of text (see the module docs for how it is anchored).
    fn text(&self, pos: Point, anchor: Anchor, text: &str, font: Font, size: f32, color: Color);
    fn text_width(&self, text: &str, font: Font, size: f32) -> f32;
    /// Text cut off at `clip` (track names in the narrow left gutter).
    #[allow(clippy::too_many_arguments)]
    fn text_clipped(&self, clip: Rect, pos: Point, anchor: Anchor, text: &str, font: Font, size: f32, color: Color) {
        let _ = clip;
        self.text(pos, anchor, text, font, size, color);
    }
    /// A clickable link over `rect` (PDF only; other backends ignore it).
    fn link(&self, rect: Rect, url: &str) {
        let _ = (rect, url);
    }
}

/// A canvas seen through a scale and an offset: `p` lands at
/// `offset + p * scale` on `inner`, and stroke widths are multiplied by
/// `stroke`. Pages are composed in points and shown at any size this way,
/// and the score's hairline widths (meant for screen pixels) are scaled with
/// the print zoom so lines keep their weight relative to the notes.
pub struct Scaled<'a> {
    pub inner: &'a dyn Canvas,
    pub offset: Point,
    pub scale: f32,
    pub stroke: f32,
}

impl Scaled<'_> {
    fn p(&self, p: Point) -> Point {
        pt(self.offset.x + p.x * self.scale, self.offset.y + p.y * self.scale)
    }

    fn r(&self, r: Rect) -> Rect {
        Rect { min: self.p(r.min), max: self.p(r.max) }
    }

    fn pts(&self, points: &[Point]) -> Vec<Point> {
        points.iter().map(|&p| self.p(p)).collect()
    }
}

impl Canvas for Scaled<'_> {
    fn line(&self, a: Point, b: Point, width: f32, color: Color) {
        self.inner.line(self.p(a), self.p(b), width * self.stroke, color);
    }
    fn polyline(&self, points: &[Point], width: f32, color: Color) {
        self.inner.polyline(&self.pts(points), width * self.stroke, color);
    }
    fn closed_polyline(&self, points: &[Point], width: f32, color: Color) {
        self.inner.closed_polyline(&self.pts(points), width * self.stroke, color);
    }
    fn fill_polygon(&self, points: &[Point], color: Color) {
        self.inner.fill_polygon(&self.pts(points), color);
    }
    fn fill_rect(&self, rect: Rect, radius: f32, color: Color) {
        self.inner.fill_rect(self.r(rect), radius * self.scale, color);
    }
    fn stroke_rect(&self, rect: Rect, radius: f32, width: f32, color: Color) {
        self.inner.stroke_rect(self.r(rect), radius * self.scale, width * self.stroke, color);
    }
    fn fill_circle(&self, center: Point, radius: f32, color: Color) {
        self.inner.fill_circle(self.p(center), radius * self.scale, color);
    }
    fn stroke_circle(&self, center: Point, radius: f32, width: f32, color: Color) {
        self.inner.stroke_circle(self.p(center), radius * self.scale, width * self.stroke, color);
    }
    fn text(&self, pos: Point, anchor: Anchor, text: &str, font: Font, size: f32, color: Color) {
        self.inner.text(self.p(pos), anchor, text, font, size * self.scale, color);
    }
    fn text_width(&self, text: &str, font: Font, size: f32) -> f32 {
        self.inner.text_width(text, font, size * self.scale) / self.scale.max(1e-6)
    }
    fn text_clipped(&self, clip: Rect, pos: Point, anchor: Anchor, text: &str, font: Font, size: f32, color: Color) {
        self.inner.text_clipped(self.r(clip), self.p(pos), anchor, text, font, size * self.scale, color);
    }
    fn link(&self, rect: Rect, url: &str) {
        self.inner.link(self.r(rect), url);
    }
}
