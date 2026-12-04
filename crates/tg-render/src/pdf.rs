//! Printed pages as a PDF: [`Pages`] drawn through a [`Canvas`] that writes
//! PDF operators. Text is real text (subset-embedded, selectable and
//! searchable), placed exactly as on the screen.

use crate::canvas::{Anchor, Canvas, Color, Font, Point, Rect};
use crate::fonts::FontSet;
use crate::page::Pages;
use std::cell::RefCell;
use tg_model::Song;
use tg_pdf::{Document, FillRule, FontId, LineCap, LineJoin, Path, Stroke};

/// Document properties shown by PDF viewers.
#[derive(Clone, Debug, Default)]
pub struct PdfInfo {
    pub title: String,
    pub author: String,
    /// The program that made it, e.g. "RustGuitar 0.1.7".
    pub creator: String,
}

/// Write every page of `pages` as one PDF.
pub fn write_pdf(pages: &Pages, song: &Song, music_font: bool, info: &PdfInfo) -> Result<Vec<u8>, String> {
    let fonts = FontSet::system().ok_or("No usable system font found to embed in the PDF")?;
    let mut doc = Document::new();
    doc.set_info(tg_pdf::Info {
        title: Some(info.title.clone()).filter(|s| !s.is_empty()),
        author: Some(info.author.clone()).filter(|s| !s.is_empty()),
        creator: Some(info.creator.clone()).filter(|s| !s.is_empty()),
        producer: Some(info.creator.clone()).filter(|s| !s.is_empty()),
        creation_date: Some(tg_pdf::PdfDate::now()),
        ..Default::default()
    });
    let ids: Vec<FontId> = fonts.faces.iter().map(|f| doc.add_font(&f.font)).collect();
    let (w, h) = pages.page_size();
    for i in 0..pages.len() {
        let page = doc.page(w, h);
        let canvas = PdfCanvas { page: RefCell::new(page), fonts, ids: &ids };
        pages.draw(&canvas, song, i, music_font);
    }
    Ok(doc.finish())
}

struct PdfCanvas<'a> {
    page: RefCell<tg_pdf::Page<'a>>,
    fonts: &'static FontSet,
    ids: &'a [FontId],
}

fn color(c: Color) -> tg_pdf::Color {
    tg_pdf::Color::rgba(c.r, c.g, c.b, c.a)
}

fn p(p: Point) -> tg_pdf::Point {
    tg_pdf::pt(p.x, p.y)
}

fn rect(r: Rect) -> tg_pdf::Rect {
    tg_pdf::Rect::from_min_max(p(r.min), p(r.max))
}

fn stroke(width: f32, c: Color) -> Stroke {
    Stroke::new(width, color(c)).cap(LineCap::Butt).join(LineJoin::Round)
}

fn polyline(points: &[Point], closed: bool) -> Path {
    let pts: Vec<tg_pdf::Point> = points.iter().copied().map(p).collect();
    Path::polyline(&pts, closed)
}

impl Canvas for PdfCanvas<'_> {
    fn line(&self, a: Point, b: Point, width: f32, c: Color) {
        self.page.borrow_mut().stroke(&Path::line(p(a), p(b)), &stroke(width, c));
    }

    fn polyline(&self, points: &[Point], width: f32, c: Color) {
        self.page.borrow_mut().stroke(&polyline(points, false), &stroke(width, c));
    }

    fn closed_polyline(&self, points: &[Point], width: f32, c: Color) {
        self.page.borrow_mut().stroke(&polyline(points, true), &stroke(width, c));
    }

    fn fill_polygon(&self, points: &[Point], c: Color) {
        self.page.borrow_mut().fill(&polyline(points, true), color(c), FillRule::NonZero);
    }

    fn fill_rect(&self, r: Rect, radius: f32, c: Color) {
        let path = if radius > 0.0 { Path::rounded_rect(rect(r), radius) } else { Path::rect(rect(r)) };
        self.page.borrow_mut().fill(&path, color(c), FillRule::NonZero);
    }

    fn stroke_rect(&self, r: Rect, radius: f32, width: f32, c: Color) {
        let path = if radius > 0.0 { Path::rounded_rect(rect(r), radius) } else { Path::rect(rect(r)) };
        self.page.borrow_mut().stroke(&path, &stroke(width, c));
    }

    fn fill_circle(&self, center: Point, radius: f32, c: Color) {
        self.page.borrow_mut().fill(&Path::circle(p(center), radius), color(c), FillRule::NonZero);
    }

    fn stroke_circle(&self, center: Point, radius: f32, width: f32, c: Color) {
        self.page.borrow_mut().stroke(&Path::circle(p(center), radius), &stroke(width, c));
    }

    fn text(&self, pos: Point, anchor: Anchor, text: &str, font: Font, size: f32, c: Color) {
        if text.is_empty() || c.is_transparent() {
            return;
        }
        let base = self.fonts.baseline(font, pos, anchor, text, size);
        let mut x = base.x;
        let mut page = self.page.borrow_mut();
        for (face, range) in self.fonts.runs(font, text) {
            let run = &text[range];
            page.text(self.ids[face], size, tg_pdf::pt(x, base.y), run, color(c));
            x += self.fonts.faces[face].font.measure(run, size);
        }
    }

    fn text_width(&self, text: &str, font: Font, size: f32) -> f32 {
        self.fonts.width(font, text, size)
    }

    fn text_clipped(&self, clip: Rect, pos: Point, anchor: Anchor, text: &str, font: Font, size: f32, c: Color) {
        {
            let mut page = self.page.borrow_mut();
            page.save();
            page.clip_rect(rect(clip));
        }
        self.text(pos, anchor, text, font, size, c);
        self.page.borrow_mut().restore();
    }

    fn link(&self, r: Rect, url: &str) {
        self.page.borrow_mut().link(rect(r), url);
    }
}
