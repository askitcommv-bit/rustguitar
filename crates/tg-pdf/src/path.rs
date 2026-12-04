//! Vector paths in page space (points, y down).
//!
//! Paths keep quadratic segments as they are (TrueType outlines are made of
//! them), so the printer backend can decide how to draw them; the PDF writer
//! turns each one into the exactly equivalent cubic, because PDF has no
//! quadratic operator.

use crate::geom::{Point, Rect};

/// One path segment. Coordinates are absolute.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCmd {
    MoveTo(Point),
    LineTo(Point),
    /// Quadratic Bézier: control point, end point.
    QuadTo(Point, Point),
    /// Cubic Bézier: two control points, end point.
    CubicTo(Point, Point, Point),
    /// Closes the current subpath with a straight line to its start.
    Close,
}

/// Something that receives path segments: a [`Path`], or a backend's own
/// path builder (e.g. GDI `BeginPath`/`PolyBezierTo` in the printer backend).
pub trait PathSink {
    fn move_to(&mut self, p: Point);
    fn line_to(&mut self, p: Point);
    fn quad_to(&mut self, c: Point, p: Point);
    fn cubic_to(&mut self, c1: Point, c2: Point, p: Point);
    fn close(&mut self);
}

/// A sequence of subpaths.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    cmds: Vec<PathCmd>,
}

/// The control-point distance that makes four cubic arcs approximate a circle
/// (max radial error 0.027%).
const KAPPA: f32 = 0.552_284_8;

impl Path {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(n: usize) -> Self {
        Self { cmds: Vec::with_capacity(n) }
    }

    pub fn cmds(&self) -> &[PathCmd] {
        &self.cmds
    }

    pub fn is_empty(&self) -> bool {
        self.cmds.is_empty()
    }

    pub fn clear(&mut self) {
        self.cmds.clear();
    }

    /// Replays the path into another sink.
    pub fn replay(&self, sink: &mut impl PathSink) {
        for c in &self.cmds {
            match *c {
                PathCmd::MoveTo(p) => sink.move_to(p),
                PathCmd::LineTo(p) => sink.line_to(p),
                PathCmd::QuadTo(c, p) => sink.quad_to(c, p),
                PathCmd::CubicTo(c1, c2, p) => sink.cubic_to(c1, c2, p),
                PathCmd::Close => sink.close(),
            }
        }
    }

    /// An axis-aligned rectangle.
    pub fn rect(r: Rect) -> Self {
        let mut p = Path::with_capacity(5);
        p.push_rect(r);
        p
    }

    /// A rectangle with circular corners of `radius` (clamped to half the
    /// shorter side, so a large radius gives a pill shape).
    pub fn rounded_rect(r: Rect, radius: f32) -> Self {
        let mut p = Path::with_capacity(10);
        p.push_rounded_rect(r, radius);
        p
    }

    pub fn circle(center: Point, radius: f32) -> Self {
        Self::ellipse(center, radius, radius)
    }

    pub fn ellipse(center: Point, rx: f32, ry: f32) -> Self {
        let mut p = Path::with_capacity(6);
        p.push_ellipse(center, rx, ry);
        p
    }

    /// Straight segments through `points`; `closed` joins the last to the first.
    pub fn polyline(points: &[Point], closed: bool) -> Self {
        let mut p = Path::with_capacity(points.len() + 1);
        p.push_polyline(points, closed);
        p
    }

    /// A single straight segment.
    pub fn line(a: Point, b: Point) -> Self {
        Path { cmds: vec![PathCmd::MoveTo(a), PathCmd::LineTo(b)] }
    }

    pub fn push_rect(&mut self, r: Rect) {
        let r = r.normalized();
        self.move_to(r.min);
        self.line_to(Point::new(r.max.x, r.min.y));
        self.line_to(r.max);
        self.line_to(Point::new(r.min.x, r.max.y));
        self.close();
    }

    pub fn push_rounded_rect(&mut self, r: Rect, radius: f32) {
        let r = r.normalized();
        let rad = radius.min(r.width() * 0.5).min(r.height() * 0.5);
        if rad.is_nan() || rad <= 0.0 {
            self.push_rect(r);
            return;
        }
        let k = rad * (1.0 - KAPPA);
        let (x0, y0, x1, y1) = (r.min.x, r.min.y, r.max.x, r.max.y);
        self.move_to(Point::new(x0 + rad, y0));
        self.line_to(Point::new(x1 - rad, y0));
        self.cubic_to(Point::new(x1 - k, y0), Point::new(x1, y0 + k), Point::new(x1, y0 + rad));
        self.line_to(Point::new(x1, y1 - rad));
        self.cubic_to(Point::new(x1, y1 - k), Point::new(x1 - k, y1), Point::new(x1 - rad, y1));
        self.line_to(Point::new(x0 + rad, y1));
        self.cubic_to(Point::new(x0 + k, y1), Point::new(x0, y1 - k), Point::new(x0, y1 - rad));
        self.line_to(Point::new(x0, y0 + rad));
        self.cubic_to(Point::new(x0, y0 + k), Point::new(x0 + k, y0), Point::new(x0 + rad, y0));
        self.close();
    }

    pub fn push_ellipse(&mut self, c: Point, rx: f32, ry: f32) {
        let (kx, ky) = (rx * KAPPA, ry * KAPPA);
        self.move_to(Point::new(c.x + rx, c.y));
        self.cubic_to(Point::new(c.x + rx, c.y + ky), Point::new(c.x + kx, c.y + ry), Point::new(c.x, c.y + ry));
        self.cubic_to(Point::new(c.x - kx, c.y + ry), Point::new(c.x - rx, c.y + ky), Point::new(c.x - rx, c.y));
        self.cubic_to(Point::new(c.x - rx, c.y - ky), Point::new(c.x - kx, c.y - ry), Point::new(c.x, c.y - ry));
        self.cubic_to(Point::new(c.x + kx, c.y - ry), Point::new(c.x + rx, c.y - ky), Point::new(c.x + rx, c.y));
        self.close();
    }

    pub fn push_polyline(&mut self, points: &[Point], closed: bool) {
        let Some((first, rest)) = points.split_first() else { return };
        self.move_to(*first);
        for p in rest {
            self.line_to(*p);
        }
        if closed {
            self.close();
        }
    }

    /// The tight bounding box of the path, including the true extent of its
    /// curves (not just their control points). `None` for an empty path.
    pub fn bounds(&self) -> Option<Rect> {
        let mut b = Bounds::default();
        let mut cur = Point::ZERO;
        let mut start = Point::ZERO;
        for c in &self.cmds {
            match *c {
                PathCmd::MoveTo(p) => {
                    b.add(p);
                    cur = p;
                    start = p;
                }
                PathCmd::LineTo(p) => {
                    b.add(p);
                    cur = p;
                }
                PathCmd::QuadTo(c1, p) => {
                    b.add(p);
                    for t in quad_extrema(cur.x, c1.x, p.x).into_iter().chain(quad_extrema(cur.y, c1.y, p.y)).flatten() {
                        b.add(eval_quad(cur, c1, p, t));
                    }
                    cur = p;
                }
                PathCmd::CubicTo(c1, c2, p) => {
                    b.add(p);
                    let tx = cubic_extrema(cur.x, c1.x, c2.x, p.x);
                    let ty = cubic_extrema(cur.y, c1.y, c2.y, p.y);
                    for t in tx.into_iter().chain(ty).flatten() {
                        b.add(eval_cubic(cur, c1, c2, p, t));
                    }
                    cur = p;
                }
                PathCmd::Close => cur = start,
            }
        }
        b.rect()
    }
}

impl PathSink for Path {
    fn move_to(&mut self, p: Point) {
        self.cmds.push(PathCmd::MoveTo(p));
    }
    fn line_to(&mut self, p: Point) {
        self.cmds.push(PathCmd::LineTo(p));
    }
    fn quad_to(&mut self, c: Point, p: Point) {
        self.cmds.push(PathCmd::QuadTo(c, p));
    }
    fn cubic_to(&mut self, c1: Point, c2: Point, p: Point) {
        self.cmds.push(PathCmd::CubicTo(c1, c2, p));
    }
    fn close(&mut self) {
        self.cmds.push(PathCmd::Close);
    }
}

#[derive(Default)]
struct Bounds {
    r: Option<Rect>,
}

impl Bounds {
    fn add(&mut self, p: Point) {
        let pr = Rect::from_min_max(p, p);
        self.r = Some(match self.r {
            Some(r) => r.union(&pr),
            None => pr,
        });
    }
    fn rect(self) -> Option<Rect> {
        self.r
    }
}

fn eval_quad(p0: Point, p1: Point, p2: Point, t: f32) -> Point {
    let u = 1.0 - t;
    Point::new(u * u * p0.x + 2.0 * u * t * p1.x + t * t * p2.x, u * u * p0.y + 2.0 * u * t * p1.y + t * t * p2.y)
}

fn eval_cubic(p0: Point, p1: Point, p2: Point, p3: Point, t: f32) -> Point {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    Point::new(a * p0.x + b * p1.x + c * p2.x + d * p3.x, a * p0.y + b * p1.y + c * p2.y + d * p3.y)
}

fn in_unit(t: f32) -> Option<f32> {
    (t > 0.0 && t < 1.0).then_some(t)
}

/// Parameter of the extremum of a 1D quadratic, if inside (0, 1).
fn quad_extrema(a: f32, b: f32, c: f32) -> [Option<f32>; 1] {
    let den = a - 2.0 * b + c;
    if den.abs() < 1e-12 {
        return [None];
    }
    [in_unit((a - b) / den)]
}

/// Parameters of the extrema of a 1D cubic, if inside (0, 1).
fn cubic_extrema(p0: f32, p1: f32, p2: f32, p3: f32) -> [Option<f32>; 2] {
    // derivative / 3 = a t² + b t + c
    let a = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
    let b = 2.0 * (p0 - 2.0 * p1 + p2);
    let c = p1 - p0;
    if a.abs() < 1e-12 {
        if b.abs() < 1e-12 {
            return [None, None];
        }
        return [in_unit(-c / b), None];
    }
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return [None, None];
    }
    let s = disc.sqrt();
    [in_unit((-b + s) / (2.0 * a)), in_unit((-b - s) / (2.0 * a))]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::pt;

    #[test]
    fn circle_bounds_are_tight() {
        let b = Path::circle(pt(10.0, 20.0), 5.0).bounds().unwrap();
        assert!((b.min.x - 5.0).abs() < 1e-3 && (b.max.x - 15.0).abs() < 1e-3);
        assert!((b.min.y - 15.0).abs() < 1e-3 && (b.max.y - 25.0).abs() < 1e-3);
    }

    #[test]
    fn quad_bounds_use_the_curve_not_the_control_point() {
        let mut p = Path::new();
        p.move_to(pt(0.0, 0.0));
        p.quad_to(pt(5.0, 10.0), pt(10.0, 0.0));
        let b = p.bounds().unwrap();
        assert!((b.max.y - 5.0).abs() < 1e-4, "{b:?}");
    }

    #[test]
    fn rounded_rect_radius_is_clamped() {
        let p = Path::rounded_rect(Rect::from_min_size(pt(0.0, 0.0), 10.0, 4.0), 100.0);
        let b = p.bounds().unwrap();
        assert!((b.width() - 10.0).abs() < 1e-4 && (b.height() - 4.0).abs() < 1e-4);
    }
}
