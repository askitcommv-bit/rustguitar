//! Content stream writer with graphics-state tracking.
//!
//! A score repeats the same colour and line width thousands of times; the
//! writer remembers what the PDF graphics state already holds (across
//! `q`/`Q`) and only emits operators that change something, which keeps
//! pages small and fast to render.

use crate::geom::{Color, Point, Rect, Transform};
use crate::object::{name, num, op};
use crate::paint::{Dash, FillRule, LineCap, LineJoin, Stroke};
use crate::path::{Path, PathCmd};

#[derive(Clone, Copy, PartialEq)]
struct GState {
    fill: [u8; 3],
    stroke: [u8; 3],
    /// (fill alpha, stroke alpha)
    alpha: (u8, u8),
    width: f32,
    cap: LineCap,
    join: LineJoin,
    miter: f32,
    dash: Option<Dash>,
    /// Transform from user space to page space (y down), without the page flip.
    ctm: Transform,
}

impl Default for GState {
    /// PDF's initial graphics state.
    fn default() -> Self {
        Self {
            fill: [0; 3],
            stroke: [0; 3],
            alpha: (255, 255),
            width: 1.0,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter: 10.0,
            dash: None,
            ctm: Transform::IDENTITY,
        }
    }
}

/// How a path is painted.
#[derive(Clone, Copy)]
pub(crate) enum PaintOp {
    Fill(FillRule),
    Stroke,
    FillStroke(FillRule),
}

pub(crate) struct Content {
    pub buf: Vec<u8>,
    state: GState,
    stack: Vec<GState>,
}

impl Content {
    /// Starts a page's stream with the flip to y-down page space.
    pub fn new(page_height: f32) -> Self {
        let mut buf = Vec::with_capacity(4096);
        op(&mut buf, &[1.0, 0.0, 0.0, -1.0, 0.0, page_height], "cm");
        Self { buf, state: GState::default(), stack: Vec::new() }
    }

    pub fn ctm(&self) -> Transform {
        self.state.ctm
    }

    pub fn save(&mut self) {
        self.stack.push(self.state);
        self.buf.extend_from_slice(b"q\n");
    }

    /// Restores the last saved state; does nothing when nothing is saved.
    pub fn restore(&mut self) {
        if let Some(s) = self.stack.pop() {
            self.state = s;
            self.buf.extend_from_slice(b"Q\n");
        }
    }

    pub fn transform(&mut self, t: &Transform) {
        if t.is_identity() {
            return;
        }
        op(&mut self.buf, &[t.a, t.b, t.c, t.d, t.e, t.f], "cm");
        self.state.ctm = t.then(&self.state.ctm);
    }

    pub fn clip_rect(&mut self, r: Rect) {
        let r = r.normalized();
        op(&mut self.buf, &[r.min.x, r.min.y, r.width(), r.height()], "re");
        self.buf.extend_from_slice(b"W n\n");
    }

    pub fn fill_color(&mut self, c: Color) {
        let rgb = [c.r, c.g, c.b];
        if self.state.fill != rgb {
            self.state.fill = rgb;
            color_op(&mut self.buf, rgb, "g", "rg");
        }
    }

    pub fn stroke_color(&mut self, c: Color) {
        let rgb = [c.r, c.g, c.b];
        if self.state.stroke != rgb {
            self.state.stroke = rgb;
            color_op(&mut self.buf, rgb, "G", "RG");
        }
    }

    /// Current (fill, stroke) alpha, so the page can pick an ExtGState.
    pub fn alpha(&self) -> (u8, u8) {
        self.state.alpha
    }

    /// Records that the ExtGState `res` (setting both alphas) is now active.
    pub fn set_alpha(&mut self, alpha: (u8, u8), res: &str) {
        name(&mut self.buf, res);
        self.buf.extend_from_slice(b" gs\n");
        self.state.alpha = alpha;
    }

    pub fn stroke_style(&mut self, s: &Stroke) {
        if self.state.width != s.width {
            self.state.width = s.width;
            op(&mut self.buf, &[s.width], "w");
        }
        if self.state.cap != s.cap {
            self.state.cap = s.cap;
            let v = match s.cap {
                LineCap::Butt => 0.0,
                LineCap::Round => 1.0,
                LineCap::Square => 2.0,
            };
            op(&mut self.buf, &[v], "J");
        }
        if self.state.join != s.join {
            self.state.join = s.join;
            let v = match s.join {
                LineJoin::Miter => 0.0,
                LineJoin::Round => 1.0,
                LineJoin::Bevel => 2.0,
            };
            op(&mut self.buf, &[v], "j");
        }
        if s.join == LineJoin::Miter && self.state.miter != s.miter_limit && s.miter_limit >= 1.0 {
            self.state.miter = s.miter_limit;
            op(&mut self.buf, &[s.miter_limit], "M");
        }
        if self.state.dash != s.dash {
            self.state.dash = s.dash;
            match s.dash {
                Some(d) if d.on > 0.0 || d.off > 0.0 => {
                    self.buf.push(b'[');
                    num(&mut self.buf, d.on.max(0.0));
                    self.buf.push(b' ');
                    num(&mut self.buf, d.off.max(0.0));
                    self.buf.extend_from_slice(b"] ");
                    op(&mut self.buf, &[d.phase], "d");
                }
                _ => self.buf.extend_from_slice(b"[] 0 d\n"),
            }
        }
    }

    /// Writes the path's construction operators and the paint operator.
    /// Quadratic segments become the equivalent cubic. Empty paths write nothing.
    pub fn path(&mut self, path: &Path, paint: PaintOp) {
        if path.is_empty() {
            return;
        }
        let b = &mut self.buf;
        let mut cur: Option<Point> = None;
        let mut start = Point::ZERO;
        let mut closed = false;
        // Starts a subpath when a segment arrives without a move first.
        let ensure = |b: &mut Vec<u8>, cur: &mut Option<Point>, start: &mut Point, closed: &mut bool| -> Point {
            match *cur {
                Some(p) if !*closed => p,
                _ => {
                    let p = cur.unwrap_or(Point::ZERO);
                    op(b, &[p.x, p.y], "m");
                    *start = p;
                    *closed = false;
                    p
                }
            }
        };
        for c in path.cmds() {
            match *c {
                PathCmd::MoveTo(p) => {
                    op(b, &[p.x, p.y], "m");
                    cur = Some(p);
                    start = p;
                    closed = false;
                }
                PathCmd::LineTo(p) => {
                    ensure(b, &mut cur, &mut start, &mut closed);
                    op(b, &[p.x, p.y], "l");
                    cur = Some(p);
                }
                PathCmd::QuadTo(q, p) => {
                    let p0 = ensure(b, &mut cur, &mut start, &mut closed);
                    let c1 = Point::new(p0.x + 2.0 / 3.0 * (q.x - p0.x), p0.y + 2.0 / 3.0 * (q.y - p0.y));
                    let c2 = Point::new(p.x + 2.0 / 3.0 * (q.x - p.x), p.y + 2.0 / 3.0 * (q.y - p.y));
                    op(b, &[c1.x, c1.y, c2.x, c2.y, p.x, p.y], "c");
                    cur = Some(p);
                }
                PathCmd::CubicTo(c1, c2, p) => {
                    ensure(b, &mut cur, &mut start, &mut closed);
                    op(b, &[c1.x, c1.y, c2.x, c2.y, p.x, p.y], "c");
                    cur = Some(p);
                }
                PathCmd::Close => {
                    if cur.is_some() && !closed {
                        b.extend_from_slice(b"h\n");
                        cur = Some(start);
                        closed = true;
                    }
                }
            }
        }
        let paint_op: &[u8] = match paint {
            PaintOp::Fill(FillRule::NonZero) => b"f\n",
            PaintOp::Fill(FillRule::EvenOdd) => b"f*\n",
            PaintOp::Stroke => b"S\n",
            PaintOp::FillStroke(FillRule::NonZero) => b"B\n",
            PaintOp::FillStroke(FillRule::EvenOdd) => b"B*\n",
        };
        b.extend_from_slice(paint_op);
    }

    /// Ends the stream: closes any `q` the caller left open.
    pub fn finish(mut self) -> Vec<u8> {
        while !self.stack.is_empty() {
            self.restore();
        }
        self.buf
    }
}

fn color_op(buf: &mut Vec<u8>, [r, g, b]: [u8; 3], grey: &str, rgb: &str) {
    let f = |v: u8| v as f32 / 255.0;
    if r == g && g == b {
        op(buf, &[f(r)], grey);
    } else {
        op(buf, &[f(r), f(g), f(b)], rgb);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::pt;

    fn text(c: &Content) -> &str {
        std::str::from_utf8(&c.buf).unwrap()
    }

    #[test]
    fn redundant_state_is_not_repeated() {
        let mut c = Content::new(100.0);
        let s = Stroke::new(2.0, Color::rgb(255, 0, 0));
        for _ in 0..3 {
            c.stroke_color(s.color);
            c.stroke_style(&s);
        }
        assert_eq!(text(&c).matches("RG").count(), 1);
        assert_eq!(text(&c).matches(" w\n").count(), 1);
    }

    #[test]
    fn state_is_restored_with_q() {
        let mut c = Content::new(100.0);
        c.fill_color(Color::rgb(10, 20, 30));
        c.save();
        c.fill_color(Color::rgb(1, 2, 3));
        c.restore();
        c.fill_color(Color::rgb(10, 20, 30)); // already current after Q
        assert_eq!(text(&c).matches("rg").count(), 2);
    }

    #[test]
    fn quad_becomes_cubic_and_orphan_line_gets_a_move() {
        let mut c = Content::new(100.0);
        let mut p = Path::new();
        crate::path::PathSink::line_to(&mut p, pt(3.0, 0.0));
        crate::path::PathSink::quad_to(&mut p, pt(6.0, 3.0), pt(9.0, 0.0));
        c.path(&p, PaintOp::Stroke);
        assert_eq!(text(&c), "1 0 0 -1 0 100 cm\n0 0 m\n3 0 l\n5 2 7 2 9 0 c\nS\n");
    }

    #[test]
    fn unbalanced_saves_are_closed() {
        let mut c = Content::new(10.0);
        c.save();
        c.save();
        c.restore();
        c.restore();
        c.restore(); // extra: ignored
        c.save();
        let out = String::from_utf8(c.finish()).unwrap();
        assert_eq!(out.matches('q').count(), out.matches('Q').count());
    }
}
