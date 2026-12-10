//! Printed pages as standalone SVG: [`Pages`] drawn through a [`Canvas`]
//! that writes clean, resolution-independent vector elements and selectable text.

use std::cell::RefCell;
use std::fmt::Write as _;

use tg_model::Song;

use crate::canvas::{Anchor, Canvas, Color, Font, Point, Rect};
use crate::fonts::FontSet;
use crate::page::Pages;

const PAGE_GAP: f32 = 16.0;

/// Render every page of `pages` stacked vertically into one standalone SVG document.
pub fn write_svg(pages: &Pages, song: &Song, music_font: bool) -> String {
    let (w, h) = pages.page_size();
    let count = pages.len().max(1);
    let total_h = h * count as f32 + PAGE_GAP * (count.saturating_sub(1) as f32);
    let fonts = FontSet::system();

    let mut out = String::with_capacity(16 * 1024);
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.2}\" height=\"{total_h:.2}\" viewBox=\"0 0 {w:.2} {total_h:.2}\">"
    );
    let mut state = SvgState { body: String::with_capacity(16 * 1024), defs: String::new(), next_clip: 0 };
    for i in 0..pages.len() {
        let y_off = i as f32 * (h + PAGE_GAP);
        let _ = writeln!(state.body, "  <g transform=\"translate(0,{y_off:.2})\">");
        let _ = writeln!(state.body, "    <rect x=\"0\" y=\"0\" width=\"{w:.2}\" height=\"{h:.2}\" fill=\"#ffffff\"/>");
        {
            let canvas = SvgCanvas { state: RefCell::new(&mut state), fonts };
            pages.draw(&canvas, song, i, music_font);
        }
        state.body.push_str("  </g>\n");
    }
    if !state.defs.is_empty() {
        out.push_str("  <defs>\n");
        out.push_str(&state.defs);
        out.push_str("  </defs>\n");
    }
    out.push_str(&state.body);
    out.push_str("</svg>\n");
    out
}

/// Render a single page of `pages` as a standalone SVG document.
pub fn write_svg_page(pages: &Pages, song: &Song, page: usize, music_font: bool) -> String {
    let (w, h) = pages.page_size();
    let fonts = FontSet::system();
    let mut out = String::with_capacity(8 * 1024);
    let _ = writeln!(out, "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.2}\" height=\"{h:.2}\" viewBox=\"0 0 {w:.2} {h:.2}\">");
    let mut state = SvgState { body: String::with_capacity(8 * 1024), defs: String::new(), next_clip: 0 };
    let _ = writeln!(state.body, "  <rect x=\"0\" y=\"0\" width=\"{w:.2}\" height=\"{h:.2}\" fill=\"#ffffff\"/>");
    if page < pages.len() {
        let canvas = SvgCanvas { state: RefCell::new(&mut state), fonts };
        pages.draw(&canvas, song, page, music_font);
    }
    if !state.defs.is_empty() {
        out.push_str("  <defs>\n");
        out.push_str(&state.defs);
        out.push_str("  </defs>\n");
    }
    out.push_str(&state.body);
    out.push_str("</svg>\n");
    out
}

struct SvgState {
    body: String,
    defs: String,
    next_clip: usize,
}

struct SvgCanvas<'a> {
    state: RefCell<&'a mut SvgState>,
    fonts: Option<&'static FontSet>,
}

fn hex_color(c: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

fn opacity_attr(kind: &str, c: Color) -> String {
    if c.a == 255 { String::new() } else { format!(" {kind}-opacity=\"{:.3}\"", f32::from(c.a) / 255.0) }
}

fn svg_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

fn font_style(font: Font) -> (&'static str, &'static str) {
    match font {
        Font::Text => ("sans-serif", "normal"),
        Font::Bold => ("sans-serif", "bold"),
        Font::Music => ("'Segoe UI Symbol','Noto Music','FreeSerif',serif", "normal"),
    }
}

fn points_str(points: &[Point]) -> String {
    let mut s = String::with_capacity(points.len() * 14);
    for (i, p) in points.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        let _ = write!(s, "{:.2},{:.2}", p.x, p.y);
    }
    s
}

impl Canvas for SvgCanvas<'_> {
    fn line(&self, a: Point, b: Point, width: f32, c: Color) {
        if c.is_transparent() {
            return;
        }
        let _ = writeln!(
            self.state.borrow_mut().body,
            "    <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"{width:.2}\"{}/>",
            a.x,
            a.y,
            b.x,
            b.y,
            hex_color(c),
            opacity_attr("stroke", c)
        );
    }

    fn polyline(&self, points: &[Point], width: f32, c: Color) {
        if points.len() < 2 || c.is_transparent() {
            return;
        }
        let _ = writeln!(
            self.state.borrow_mut().body,
            "    <polyline points=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{width:.2}\" stroke-linejoin=\"round\"{}/>",
            points_str(points),
            hex_color(c),
            opacity_attr("stroke", c)
        );
    }

    fn closed_polyline(&self, points: &[Point], width: f32, c: Color) {
        if points.len() < 2 || c.is_transparent() {
            return;
        }
        let _ = writeln!(
            self.state.borrow_mut().body,
            "    <polygon points=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{width:.2}\" stroke-linejoin=\"round\"{}/>",
            points_str(points),
            hex_color(c),
            opacity_attr("stroke", c)
        );
    }

    fn fill_polygon(&self, points: &[Point], c: Color) {
        if points.len() < 3 || c.is_transparent() {
            return;
        }
        let _ = writeln!(
            self.state.borrow_mut().body,
            "    <polygon points=\"{}\" fill=\"{}\"{}/>",
            points_str(points),
            hex_color(c),
            opacity_attr("fill", c)
        );
    }

    fn fill_rect(&self, r: Rect, radius: f32, c: Color) {
        if c.is_transparent() {
            return;
        }
        let rx = if radius > 0.0 { format!(" rx=\"{radius:.2}\" ry=\"{radius:.2}\"") } else { String::new() };
        let _ = writeln!(
            self.state.borrow_mut().body,
            "    <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\"{rx} fill=\"{}\"{}/>",
            r.min.x,
            r.min.y,
            r.width().max(0.0),
            r.height().max(0.0),
            hex_color(c),
            opacity_attr("fill", c)
        );
    }

    fn stroke_rect(&self, r: Rect, radius: f32, width: f32, c: Color) {
        if c.is_transparent() {
            return;
        }
        let rx = if radius > 0.0 { format!(" rx=\"{radius:.2}\" ry=\"{radius:.2}\"") } else { String::new() };
        let _ = writeln!(
            self.state.borrow_mut().body,
            "    <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\"{rx} fill=\"none\" stroke=\"{}\" stroke-width=\"{width:.2}\"{}/>",
            r.min.x,
            r.min.y,
            r.width().max(0.0),
            r.height().max(0.0),
            hex_color(c),
            opacity_attr("stroke", c)
        );
    }

    fn fill_circle(&self, center: Point, radius: f32, c: Color) {
        if c.is_transparent() {
            return;
        }
        let _ = writeln!(
            self.state.borrow_mut().body,
            "    <circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"{radius:.2}\" fill=\"{}\"{}/>",
            center.x,
            center.y,
            hex_color(c),
            opacity_attr("fill", c)
        );
    }

    fn stroke_circle(&self, center: Point, radius: f32, width: f32, c: Color) {
        if c.is_transparent() {
            return;
        }
        let _ = writeln!(
            self.state.borrow_mut().body,
            "    <circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"{radius:.2}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{width:.2}\"{}/>",
            center.x,
            center.y,
            hex_color(c),
            opacity_attr("stroke", c)
        );
    }

    fn text(&self, pos: Point, anchor: Anchor, text: &str, font: Font, size: f32, c: Color) {
        if text.is_empty() || c.is_transparent() {
            return;
        }
        let base = match self.fonts {
            Some(fs) => fs.baseline(font, pos, anchor, text, size),
            None => {
                let w = self.text_width(text, font, size);
                let h = size * 1.2;
                let x = pos.x - w * anchor.h.factor();
                let y = pos.y - h * anchor.v.factor() + size * 0.85;
                Point { x, y }
            }
        };
        let (family, weight) = font_style(font);
        let weight_attr = if weight == "bold" { " font-weight=\"bold\"" } else { "" };
        let _ = writeln!(
            self.state.borrow_mut().body,
            "    <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"{family}\" font-size=\"{size:.2}\"{weight_attr} fill=\"{}\"{}>{}</text>",
            base.x,
            base.y,
            hex_color(c),
            opacity_attr("fill", c),
            svg_escape(text)
        );
    }

    fn text_width(&self, text: &str, font: Font, size: f32) -> f32 {
        match self.fonts {
            Some(fs) => fs.width(font, text, size),
            None => text.chars().count() as f32 * size * 0.55,
        }
    }

    fn text_clipped(&self, clip: Rect, pos: Point, anchor: Anchor, text: &str, font: Font, size: f32, c: Color) {
        if text.is_empty() || c.is_transparent() {
            return;
        }
        let clip_id = {
            let mut st = self.state.borrow_mut();
            let id = st.next_clip;
            st.next_clip += 1;
            let _ = writeln!(
                st.defs,
                "    <clipPath id=\"c{id}\"><rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\"/></clipPath>",
                clip.min.x,
                clip.min.y,
                clip.width().max(0.0),
                clip.height().max(0.0)
            );
            let _ = writeln!(st.body, "    <g clip-path=\"url(#c{id})\">");
            id
        };
        let _ = clip_id;
        self.text(pos, anchor, text, font, size, c);
        self.state.borrow_mut().body.push_str("    </g>\n");
    }

    fn link(&self, r: Rect, url: &str) {
        let _ = writeln!(
            self.state.borrow_mut().body,
            "    <a href=\"{}\"><rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"transparent\"/></a>",
            svg_escape(url),
            r.min.x,
            r.min.y,
            r.width().max(0.0),
            r.height().max(0.0)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::PrintOptions;

    #[test]
    fn svg_export_produces_valid_vector_document() {
        let mut song = Song::new_default();
        song.info.name = "SVG Test & <Demo>".into();
        song.set_note(tg_model::BeatRef { track: 0, measure: 0, beat: 0 }, 0, 1, 5);
        let pages = Pages::new(&song, &PrintOptions::new(vec![0]));
        let svg = write_svg(&pages, &song, true);
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(svg.ends_with("</svg>\n"));
        assert!(svg.contains("SVG Test &amp; &lt;Demo&gt;"));
        assert!(svg.contains("<line"));
        let page0 = write_svg_page(&pages, &song, 0, true);
        assert!(page0.contains("<svg "));
    }
}
