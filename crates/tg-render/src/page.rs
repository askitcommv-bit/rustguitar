//! Printed pages: the score laid out for paper, split into pages, with an
//! optional title block, list of chord diagrams and footer.
//!
//! Everything here is in points (1/72 inch) with the origin at the page's
//! top-left. The score is laid out with `zoom` = the print size, so the
//! layout's units already are points. [`Pages::draw`] paints one page on any
//! [`Canvas`]; the preview wraps the screen canvas in a [`Scaled`] view, the
//! PDF and printer backends draw 1:1.

use crate::canvas::{Anchor, Canvas, Color, Font, Rect, Scaled, pt};
use crate::chord_diagram;
use crate::palette::Palette;
use crate::score::{Marks, ScorePainter, Style};
use tg_layout::{Layout, LayoutOptions, layout_tracks};
use tg_model::{Chord, Song};

/// Paper sizes, portrait, in points.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Paper {
    #[default]
    A4,
    Letter,
}

impl Paper {
    pub const ALL: [Paper; 2] = [Paper::A4, Paper::Letter];

    pub fn size(self) -> (f32, f32) {
        match self {
            Paper::A4 => (595.28, 841.89),
            Paper::Letter => (612.0, 792.0),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Paper::A4 => "A4",
            Paper::Letter => "Letter",
        }
    }
}

/// The print size called 100%: a staff space of about 1.75 mm, the usual
/// size of printed guitar music.
pub const ZOOM_100: f32 = 0.62;

/// What goes on the pages.
#[derive(Clone, Debug, PartialEq)]
pub struct PrintOptions {
    /// Tracks, stacked in each system in this order.
    pub tracks: Vec<usize>,
    pub notation: bool,
    pub tab: bool,
    pub lyrics: bool,
    /// Chord diagrams above the staff.
    pub diagrams_in_score: bool,
    /// Title, artist, album, authors, tuning and tempo on page 1.
    pub title_block: bool,
    /// Diagrams of every chord used, under the title on page 1.
    pub chord_list: bool,
    /// Song title and page numbers at the bottom of every page.
    pub footer: bool,
    /// "Made with RustGuitar · askit.fun" in the footer.
    pub credit: bool,
    pub paper: Paper,
    /// Print size, 1.0 = 100% ([`ZOOM_100`]).
    pub size: f32,
    /// Page margins in points.
    pub margin: f32,
}

impl PrintOptions {
    pub fn new(tracks: Vec<usize>) -> PrintOptions {
        PrintOptions {
            tracks,
            notation: true,
            tab: true,
            lyrics: true,
            diagrams_in_score: false,
            title_block: true,
            chord_list: true,
            footer: true,
            credit: true,
            paper: Paper::A4,
            size: 1.0,
            margin: 40.0,
        }
    }

    fn zoom(&self) -> f32 {
        (ZOOM_100 * self.size).clamp(0.3, 1.2)
    }
}

/// The systems of one page and where the first one starts.
#[derive(Clone, Debug, PartialEq)]
pub struct PageSlice {
    pub systems: std::ops::Range<usize>,
    /// y of the first system's top on the page.
    pub top: f32,
}

/// A chord shown in the list: its shape and the string count to draw.
#[derive(Clone, Debug, PartialEq)]
struct ListedChord {
    chord: Chord,
    strings: usize,
}

const FOOTER_H: f32 = 22.0;
const DIAGRAM_SCALE: f32 = 1.25;
const DIAGRAM_CELL_W: f32 = 54.0;

/// A song laid out on pages.
#[derive(Clone, Debug)]
pub struct Pages {
    pub options: PrintOptions,
    pub layout: Layout,
    pub pages: Vec<PageSlice>,
    title_h: f32,
    chords: Vec<ListedChord>,
    chord_rows: usize,
}

impl Pages {
    /// Lay out `song` for printing. Never empty: a song without measures
    /// still gets one page (title only).
    pub fn new(song: &Song, options: &PrintOptions) -> Pages {
        let options = options.clone();
        let (w, h) = options.paper.size();
        let m = options.margin;
        let content_w = w - 2.0 * m;
        let zoom = options.zoom();
        let tracks: Vec<usize> = options.tracks.iter().copied().filter(|&t| t < song.tracks.len()).collect();
        let lopts = LayoutOptions {
            // the layout keeps its own side margin: give it the paper margin back
            width: content_w + 2.0 * 16.0 * zoom,
            zoom,
            show_notation: options.notation || !options.tab,
            show_tab: options.tab,
            show_lyrics: options.lyrics,
            chord_diagrams: options.diagrams_in_score,
            single_line: false,
        };
        let layout = layout_tracks(song, &tracks, lopts);

        let title_h = if options.title_block { title_height(song, &tracks) } else { 0.0 };
        let chords = if options.chord_list { listed_chords(song, &tracks) } else { Vec::new() };
        let per_row = ((content_w / DIAGRAM_CELL_W).floor() as usize).max(1);
        let chord_rows = chords.len().div_ceil(per_row);
        let chords_h = if chord_rows > 0 { chord_rows as f32 * chord_row_h() + 8.0 } else { 0.0 };

        // systems flow onto pages
        let footer = if options.footer { FOOTER_H } else { 0.0 };
        let bottom = h - m - footer;
        let sys_h = layout.system_height.max(1.0);
        let mut pages = Vec::new();
        let mut first = 0;
        let n = layout.systems.len();
        let mut top = m + title_h + chords_h;
        loop {
            let fits = (((bottom - top) / sys_h).floor() as usize).max(1);
            let end = (first + fits).min(n);
            pages.push(PageSlice { systems: first..end, top });
            first = end;
            if first >= n {
                break;
            }
            top = m;
        }
        Pages { options, layout, pages, title_h, chords, chord_rows }
    }

    pub fn len(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    pub fn page_size(&self) -> (f32, f32) {
        self.options.paper.size()
    }

    /// Paint page `index` (0-based) with its top-left at the canvas origin.
    /// The canvas is in points; paper is drawn white.
    pub fn draw(&self, canvas: &dyn Canvas, song: &Song, index: usize, music_font: bool) {
        let Some(page) = self.pages.get(index) else { return };
        let (w, h) = self.page_size();
        let m = self.options.margin;
        canvas.fill_rect(Rect::from_min_size(pt(0.0, 0.0), w, h), 0.0, Color::WHITE);
        let ink = Color::BLACK;
        if index == 0 {
            let mut y = m;
            if self.options.title_block {
                self.title(canvas, song, y);
                y += self.title_h;
            }
            if self.chord_rows > 0 {
                self.chord_list(canvas, y);
            }
        }
        // the score: line widths follow the print size
        let zoom = self.layout.zoom;
        let style = Style { palette: Palette::print(), music_font };
        let marks = Marks::default();
        let score_canvas =
            Scaled { inner: canvas, offset: pt(m - self.layout.margin_x, 0.0), scale: 1.0, stroke: (zoom * 1.25).clamp(0.4, 1.4) };
        for (k, si) in page.systems.clone().enumerate() {
            let Some(sys) = self.layout.systems.get(si) else { continue };
            let origin = pt(0.0, page.top + k as f32 * self.layout.system_height - sys.y);
            ScorePainter { canvas: &score_canvas, layout: &self.layout, song, style, origin }.system(sys, &marks);
        }
        if self.options.footer {
            self.footer(canvas, song, index, ink);
        }
    }

    fn title(&self, canvas: &dyn Canvas, song: &Song, top: f32) {
        let (w, _) = self.page_size();
        let m = self.options.margin;
        let info = &song.info;
        let ink = Color::BLACK;
        let soft = Color::gray(70);
        let cx = w / 2.0;
        let mut y = top;
        let title = if info.name.trim().is_empty() { "Untitled" } else { info.name.trim() };
        canvas.text(pt(cx, y), Anchor::CENTER_TOP, title, Font::Bold, 22.0, ink);
        y += 30.0;
        if !info.artist.trim().is_empty() {
            canvas.text(pt(cx, y), Anchor::CENTER_TOP, info.artist.trim(), Font::Text, 13.0, ink);
            y += 18.0;
        }
        if !info.album.trim().is_empty() {
            canvas.text(pt(cx, y), Anchor::CENTER_TOP, info.album.trim(), Font::Text, 10.5, soft);
            y += 15.0;
        }
        // authors left and right, tuning and tempo under them
        let row = y + 6.0;
        let mut left = Vec::new();
        let mut right = Vec::new();
        if !info.writer.trim().is_empty() {
            left.push(format!("Words: {}", info.writer.trim()));
        }
        if !info.author.trim().is_empty() {
            right.push(format!("Music: {}", info.author.trim()));
        }
        if !info.transcriber.trim().is_empty() {
            right.push(format!("Tab: {}", info.transcriber.trim()));
        }
        if let Some(t) = tuning_line(song, &self.options.tracks) {
            left.push(t);
        }
        if let Some(h) = song.headers.first() {
            let bpm = h.tempo.quarter_bpm();
            left.push(format!("♩ = {}", if (bpm - bpm.round()).abs() < 0.05 { format!("{}", bpm.round()) } else { format!("{bpm:.1}") }));
        }
        for (i, s) in left.iter().enumerate() {
            canvas.text(pt(m, row + i as f32 * 13.0), Anchor::LEFT_TOP, s, Font::Text, 9.5, soft);
        }
        for (i, s) in right.iter().enumerate() {
            canvas.text(pt(w - m, row + i as f32 * 13.0), Anchor::RIGHT_TOP, s, Font::Text, 9.5, soft);
        }
    }

    fn chord_list(&self, canvas: &dyn Canvas, top: f32) {
        let (w, _) = self.page_size();
        let m = self.options.margin;
        let content_w = w - 2.0 * m;
        let per_row = ((content_w / DIAGRAM_CELL_W).floor() as usize).max(1);
        let ink = Color::BLACK;
        for (i, c) in self.chords.iter().enumerate() {
            let (row, col) = (i / per_row, i % per_row);
            let in_row = (self.chords.len() - row * per_row).min(per_row);
            // centre each row
            let row_w = in_row as f32 * DIAGRAM_CELL_W;
            let x = m + (content_w - row_w) / 2.0 + (col as f32 + 0.5) * DIAGRAM_CELL_W;
            let y = top + row as f32 * chord_row_h();
            canvas.text(pt(x, y), Anchor::CENTER_TOP, &c.chord.name, Font::Text, 10.0, ink);
            let barres = chord_diagram::barres(&c.chord);
            chord_diagram::draw(canvas, pt(x, y + 13.0), &c.chord, c.strings, &barres, DIAGRAM_SCALE, ink);
        }
    }

    fn footer(&self, canvas: &dyn Canvas, song: &Song, index: usize, ink: Color) {
        let (w, h) = self.page_size();
        let m = self.options.margin;
        let y = h - m + 4.0;
        let soft = Color::gray(90);
        canvas.line(pt(m, y - 8.0), pt(w - m, y - 8.0), 0.4, Color::gray(170));
        let title = song.info.name.trim();
        if !title.is_empty() {
            canvas.text(pt(m, y), Anchor::LEFT_TOP, title, Font::Text, 8.0, soft);
        }
        canvas.text(pt(w / 2.0, y), Anchor::CENTER_TOP, &format!("{} / {}", index + 1, self.len()), Font::Text, 8.0, ink);
        if self.options.credit {
            let credit = "Made with RustGuitar · askit.fun";
            let tw = canvas.text_width(credit, Font::Text, 8.0);
            canvas.text(pt(w - m, y), Anchor::RIGHT_TOP, credit, Font::Text, 8.0, soft);
            canvas.link(Rect::from_min_size(pt(w - m - tw, y - 1.0), tw, 11.0), "https://askit.fun/rustguitar/");
        }
    }
}

fn chord_row_h() -> f32 {
    13.0 + chord_diagram::Geometry::height(DIAGRAM_SCALE) + 10.0
}

fn title_height(song: &Song, tracks: &[usize]) -> f32 {
    let info = &song.info;
    let mut h = 30.0;
    if !info.artist.trim().is_empty() {
        h += 18.0;
    }
    if !info.album.trim().is_empty() {
        h += 15.0;
    }
    let left = usize::from(!info.writer.trim().is_empty())
        + usize::from(tuning_line(song, tracks).is_some())
        + usize::from(!song.headers.is_empty());
    let right = usize::from(!info.author.trim().is_empty()) + usize::from(!info.transcriber.trim().is_empty());
    h + 6.0 + left.max(right) as f32 * 13.0 + 14.0
}

/// "Tuning: E A D G B E" for the first fretted track printed, when it is
/// not standard tuning for its string count.
fn tuning_line(song: &Song, tracks: &[usize]) -> Option<String> {
    let t = tracks.iter().copied().find(|&t| t < song.tracks.len() && !song.track_is_percussion(t))?;
    let track = &song.tracks[t];
    let values: Vec<u8> = track.strings.iter().map(|s| s.value).collect();
    let standard: &[&[u8]] = &[&tg_model::tuning::GUITAR_STANDARD, &tg_model::tuning::BASS_4_STANDARD];
    let mut line = None;
    if !standard.contains(&values.as_slice()) {
        // lowest string first, as guitarists say it
        let names: Vec<String> =
            values.iter().rev().map(|&v| tg_model::gm::note_name(v as i32).trim_end_matches(char::is_numeric).to_string()).collect();
        line = Some(format!("Tuning: {}", names.join(" ")));
    }
    if track.offset > 0 {
        let capo = format!("Capo {}", track.offset);
        line = Some(match line {
            Some(l) => format!("{l} · {capo}"),
            None => capo,
        });
    }
    line
}

/// Every distinct chord shape of the printed tracks, in order of first use.
fn listed_chords(song: &Song, tracks: &[usize]) -> Vec<ListedChord> {
    let mut out: Vec<ListedChord> = Vec::new();
    for &t in tracks {
        let Some(track) = song.tracks.get(t) else { continue };
        if song.track_is_percussion(t) {
            continue;
        }
        for m in &track.measures {
            for b in &m.beats {
                let Some(c) = &b.chord else { continue };
                if !c.strings.iter().any(Option::is_some) || out.iter().any(|o| o.chord.name == c.name && o.chord.strings == c.strings) {
                    continue;
                }
                out.push(ListedChord { chord: c.clone(), strings: track.strings.len() });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(measures: usize) -> Song {
        let mut s = Song::new_default();
        for _ in 1..measures {
            s.push_measure();
        }
        s.info.name = "Test".into();
        s
    }

    #[test]
    fn every_system_lands_on_exactly_one_page() {
        let s = song(200);
        let p = Pages::new(&s, &PrintOptions::new(vec![0]));
        assert!(p.len() > 1);
        let mut next = 0;
        for page in &p.pages {
            assert_eq!(page.systems.start, next, "pages continue where the last one stopped");
            next = page.systems.end;
            // systems stay above the footer
            let (_, h) = p.page_size();
            let bottom = page.top + page.systems.len() as f32 * p.layout.system_height;
            assert!(bottom <= h - p.options.margin - FOOTER_H + 0.01, "page overflows: {bottom}");
        }
        assert_eq!(next, p.layout.systems.len());
        // page 1 starts below the title, the others at the margin
        assert!(p.pages[0].top > p.options.margin);
        assert_eq!(p.pages[1].top, p.options.margin);
    }

    #[test]
    fn options_change_the_page_count() {
        let s = song(120);
        let base = PrintOptions::new(vec![0]);
        let n = Pages::new(&s, &base).len();
        let bigger = Pages::new(&s, &PrintOptions { size: 1.4, ..base.clone() }).len();
        assert!(bigger > n, "larger print needs more pages ({bigger} vs {n})");
        let tab_only = Pages::new(&s, &PrintOptions { notation: false, ..base.clone() }).len();
        assert!(tab_only < n);
        let letter = Pages::new(&s, &PrintOptions { paper: Paper::Letter, ..base }).page_size();
        assert_eq!(letter, (612.0, 792.0));
    }

    #[test]
    fn empty_and_odd_inputs_still_make_a_page() {
        let mut s = song(1);
        s.headers.clear();
        s.tracks.iter_mut().for_each(|t| t.measures.clear());
        assert_eq!(Pages::new(&s, &PrintOptions::new(vec![0])).len(), 1);
        assert_eq!(Pages::new(&song(4), &PrintOptions::new(vec![7])).len(), 1, "unknown track");
    }

    #[test]
    fn chords_are_listed_once_in_order() {
        let mut s = song(4);
        let em = Chord { name: "Em".into(), first_fret: 1, strings: vec![Some(0), Some(0), Some(0), Some(2), Some(2), Some(0)] };
        let g = Chord { name: "G".into(), first_fret: 1, strings: vec![Some(3), Some(0), Some(0), Some(0), Some(2), Some(3)] };
        for (m, c) in [(0, &em), (1, &g), (2, &em)] {
            s.tracks[0].measures[m].beats[0].chord = Some(c.clone());
        }
        let names: Vec<String> = listed_chords(&s, &[0]).into_iter().map(|c| c.chord.name).collect();
        assert_eq!(names, ["Em", "G"]);
    }
}
