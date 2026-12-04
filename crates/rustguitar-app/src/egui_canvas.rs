//! [`tg_render::Canvas`] on an egui painter: the score painter's screen
//! backend.

use crate::fonts;
use egui::{Align2, Color32, FontFamily, FontId, Painter, Pos2, Shape, Stroke, StrokeKind};
use tg_render::{Align, Anchor, Canvas, Color, Font, Point, Rect};

pub struct EguiCanvas<'a> {
    pub painter: &'a Painter,
}

impl<'a> EguiCanvas<'a> {
    pub fn new(painter: &'a Painter) -> Self {
        EguiCanvas { painter }
    }
}

pub fn color(c: Color) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

pub fn from_color32(c: Color32) -> Color {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    Color::rgba(r, g, b, a)
}

fn pos(p: Point) -> Pos2 {
    Pos2::new(p.x, p.y)
}

pub fn rect(r: Rect) -> egui::Rect {
    egui::Rect::from_min_max(pos(r.min), pos(r.max))
}

fn align(a: Align) -> egui::Align {
    match a {
        Align::Min => egui::Align::Min,
        Align::Center => egui::Align::Center,
        Align::Max => egui::Align::Max,
    }
}

fn anchor(a: Anchor) -> Align2 {
    Align2([align(a.h), align(a.v)])
}

pub fn font_id(font: Font, size: f32) -> FontId {
    match font {
        Font::Text => FontId::proportional(size),
        Font::Bold => FontId::new(size, FontFamily::Name(fonts::BOLD.into())),
        Font::Music => fonts::music(size),
    }
}

impl Canvas for EguiCanvas<'_> {
    fn line(&self, a: Point, b: Point, width: f32, c: Color) {
        self.painter.line_segment([pos(a), pos(b)], Stroke::new(width, color(c)));
    }

    fn polyline(&self, points: &[Point], width: f32, c: Color) {
        self.painter.add(Shape::line(points.iter().copied().map(pos).collect(), Stroke::new(width, color(c))));
    }

    fn closed_polyline(&self, points: &[Point], width: f32, c: Color) {
        self.painter.add(Shape::closed_line(points.iter().copied().map(pos).collect(), Stroke::new(width, color(c))));
    }

    fn fill_polygon(&self, points: &[Point], c: Color) {
        self.painter.add(Shape::convex_polygon(points.iter().copied().map(pos).collect(), color(c), Stroke::NONE));
    }

    fn fill_rect(&self, r: Rect, radius: f32, c: Color) {
        if !c.is_transparent() {
            self.painter.rect_filled(rect(r), radius, color(c));
        }
    }

    fn stroke_rect(&self, r: Rect, radius: f32, width: f32, c: Color) {
        if !c.is_transparent() {
            self.painter.rect_stroke(rect(r), radius, Stroke::new(width, color(c)), StrokeKind::Middle);
        }
    }

    fn fill_circle(&self, center: Point, radius: f32, c: Color) {
        self.painter.circle_filled(pos(center), radius, color(c));
    }

    fn stroke_circle(&self, center: Point, radius: f32, width: f32, c: Color) {
        self.painter.circle_stroke(pos(center), radius, Stroke::new(width, color(c)));
    }

    fn text(&self, p: Point, a: Anchor, text: &str, font: Font, size: f32, c: Color) {
        self.painter.text(pos(p), anchor(a), text, font_id(font, size), color(c));
    }

    fn text_width(&self, text: &str, font: Font, size: f32) -> f32 {
        self.painter.layout_no_wrap(text.to_owned(), font_id(font, size), Color32::WHITE).size().x
    }

    fn text_clipped(&self, clip: Rect, p: Point, a: Anchor, text: &str, font: Font, size: f32, c: Color) {
        self.painter.with_clip_rect(rect(clip)).text(pos(p), anchor(a), text, font_id(font, size), color(c));
    }
}
