//! Documents and pages.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{self, Write};

use crate::content::{Content, PaintOp};
use crate::embed;
use crate::font::{Embedding, Font};
use crate::geom::{Color, Point, Rect, Transform};
use crate::object::{self, Objects, literal, name, num, reference};
use crate::paint::{FillRule, Stroke};
use crate::path::Path;

/// Common page sizes in points, as (width, height), portrait.
pub struct PageSize;

impl PageSize {
    pub const A4: (f32, f32) = (595.276, 841.89);
    pub const LETTER: (f32, f32) = (612.0, 792.0);
}

/// A date for the document info, in UTC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PdfDate {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl PdfDate {
    /// The current time (UTC), from the system clock.
    pub fn now() -> PdfDate {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
        let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
        // Howard Hinnant's civil-from-days algorithm.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
        let year = (yoe + era * 400 + i64::from(month <= 2)) as u16;
        PdfDate { year, month, day, hour: (rem / 3600) as u8, minute: (rem / 60 % 60) as u8, second: (rem % 60) as u8 }
    }

    fn to_pdf(self) -> String {
        format!("D:{:04}{:02}{:02}{:02}{:02}{:02}Z", self.year, self.month, self.day, self.hour, self.minute, self.second)
    }
}

/// Document information shown in a viewer's properties dialog.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    /// `None` keeps the output byte-for-byte deterministic; pass
    /// `Some(PdfDate::now())` for a real document.
    pub creation_date: Option<PdfDate>,
}

/// A font registered with a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontId(pub(crate) usize);

/// Per-document state of one font: which glyphs are used and how they map
/// to the PDF's character ids.
pub(crate) struct FontEntry {
    pub font: Font,
    /// The Type0 font object, reserved when a page first uses the font.
    pub obj: Option<u32>,
    /// Subset mode: original glyph id of each CID (index), starting with .notdef.
    pub order: Vec<u16>,
    /// Glyph id -> CID (subset: compact numbering; full: identity).
    pub cid_of: HashMap<u16, u16>,
    /// CID -> text, for ToUnicode. The first text seen for a glyph wins.
    pub unicode: BTreeMap<u16, String>,
    /// Outline mode: glyph id -> (Form XObject id, resource name); `None` for empty glyphs.
    pub forms: HashMap<u16, Option<(u32, String)>>,
}

impl FontEntry {
    fn cid(&mut self, glyph: u16) -> u16 {
        if let Some(c) = self.cid_of.get(&glyph) {
            return *c;
        }
        let cid = match self.font.embedding() {
            Embedding::Full => glyph,
            _ => {
                if self.order.len() >= u16::MAX as usize {
                    return 0; // more glyphs than a CID font can hold: show .notdef
                }
                self.order.push(glyph);
                (self.order.len() - 1) as u16
            }
        };
        self.cid_of.insert(glyph, cid);
        cid
    }
}

/// A PDF document under construction.
///
/// Pages are written (and compressed) as soon as they are dropped, so memory
/// stays flat for long scores; fonts are subset and written by
/// [`finish`](Document::finish) once every page is known.
pub struct Document {
    pub(crate) objects: Objects,
    pages_id: u32,
    page_ids: Vec<u32>,
    pub(crate) fonts: Vec<FontEntry>,
    /// ((fill alpha, stroke alpha), object id), indexed by resource number.
    alphas: Vec<((u8, u8), u32)>,
    /// (title, page object id, page height)
    bookmarks: Vec<(String, u32, f32)>,
    info: Info,
    language: String,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        let mut objects = Objects::default();
        let pages_id = objects.reserve();
        Self {
            objects,
            pages_id,
            page_ids: Vec::new(),
            fonts: Vec::new(),
            alphas: Vec::new(),
            bookmarks: Vec::new(),
            info: Info::default(),
            language: "en".into(),
        }
    }

    pub fn set_info(&mut self, info: Info) {
        self.info = info;
    }

    /// The document language (BCP 47, e.g. "en", "de-CH"), used by screen
    /// readers and text extraction. Defaults to "en".
    pub fn set_language(&mut self, lang: &str) {
        self.language = lang.to_string();
    }

    /// Registers a font for drawing text. Adding the same `Font` (or a clone
    /// of it) again returns the same id.
    pub fn add_font(&mut self, font: &Font) -> FontId {
        if let Some(i) = self.fonts.iter().position(|e| e.font.same_as(font)) {
            return FontId(i);
        }
        self.fonts.push(FontEntry {
            font: font.clone(),
            obj: None,
            order: vec![0],
            cid_of: HashMap::from([(0, 0)]),
            unicode: BTreeMap::new(),
            forms: HashMap::new(),
        });
        FontId(self.fonts.len() - 1)
    }

    /// The font behind an id, for measuring.
    ///
    /// # Panics
    /// If `id` came from another document.
    pub fn font(&self, id: FontId) -> &Font {
        &self.fonts[id.0].font
    }

    /// Starts a page of `width` × `height` points. Draw on it, then drop it
    /// (or let it go out of scope): that adds it to the document.
    pub fn page(&mut self, width: f32, height: f32) -> Page<'_> {
        let width = if width.is_finite() && width > 0.0 { width } else { PageSize::A4.0 };
        let height = if height.is_finite() && height > 0.0 { height } else { PageSize::A4.1 };
        let id = self.objects.reserve();
        Page {
            doc: self,
            id,
            width,
            height,
            content: Content::new(height),
            fonts: BTreeSet::new(),
            alphas: BTreeSet::new(),
            forms: BTreeMap::new(),
            annots: Vec::new(),
        }
    }

    /// Number of pages added so far.
    pub fn page_count(&self) -> usize {
        self.page_ids.len()
    }

    /// The resource number of the ExtGState for these alphas, created on first use.
    fn alpha_state(&mut self, alpha: (u8, u8)) -> usize {
        if let Some(i) = self.alphas.iter().position(|(a, _)| *a == alpha) {
            return i;
        }
        let mut body = b"<</Type /ExtGState /ca ".to_vec();
        num(&mut body, alpha.0 as f32 / 255.0);
        body.extend_from_slice(b" /CA ");
        num(&mut body, alpha.1 as f32 / 255.0);
        body.extend_from_slice(b">>");
        let id = self.objects.add(body);
        self.alphas.push((alpha, id));
        self.alphas.len() - 1
    }

    /// Writes the finished PDF.
    pub fn write_to(self, mut w: impl Write) -> io::Result<()> {
        let (objects, trailer) = self.assemble();
        objects.write(&mut w, &trailer)
    }

    /// The finished PDF as bytes.
    pub fn finish(self) -> Vec<u8> {
        let mut out = Vec::new();
        // Writing into a Vec cannot fail.
        let _ = self.write_to(&mut out);
        out
    }

    /// Writes fonts, the page tree, bookmarks, info and catalog; returns the
    /// objects and the trailer entries.
    fn assemble(mut self) -> (Objects, Vec<u8>) {
        if self.page_ids.is_empty() {
            // A PDF without pages is not valid for most readers.
            drop(self.page(PageSize::A4.0, PageSize::A4.1));
        }
        for i in 0..self.fonts.len() {
            embed::write_font(&mut self.objects, &self.fonts[i]);
        }

        let mut pages = b"<</Type /Pages /Kids [".to_vec();
        for (i, id) in self.page_ids.iter().enumerate() {
            if i > 0 {
                pages.push(b' ');
            }
            reference(&mut pages, *id);
        }
        pages.extend_from_slice(format!("] /Count {}>>", self.page_ids.len()).as_bytes());
        self.objects.set(self.pages_id, pages);

        let outlines = self.write_outlines();

        let mut info = b"<<".to_vec();
        let mut entry = |key: &str, val: &Option<String>| {
            if let Some(v) = val {
                info.extend_from_slice(format!("/{key} ").as_bytes());
                object::text(&mut info, v);
                info.push(b' ');
            }
        };
        entry("Title", &self.info.title);
        entry("Author", &self.info.author);
        entry("Subject", &self.info.subject);
        entry("Keywords", &self.info.keywords);
        entry("Creator", &self.info.creator);
        entry("Producer", &self.info.producer);
        if let Some(d) = self.info.creation_date {
            let d = d.to_pdf();
            for key in ["CreationDate", "ModDate"] {
                info.extend_from_slice(format!("/{key} ").as_bytes());
                literal(&mut info, d.as_bytes());
                info.push(b' ');
            }
        }
        info.extend_from_slice(b">>");
        let info_id = self.objects.add(info);

        let mut catalog = b"<</Type /Catalog /Pages ".to_vec();
        reference(&mut catalog, self.pages_id);
        catalog.extend_from_slice(b" /Lang ");
        object::text(&mut catalog, &self.language);
        if let Some(o) = outlines {
            catalog.extend_from_slice(b" /Outlines ");
            reference(&mut catalog, o);
            catalog.extend_from_slice(b" /PageMode /UseOutlines");
        }
        if self.info.title.is_some() {
            catalog.extend_from_slice(b" /ViewerPreferences <</DisplayDocTitle true>>");
        }
        catalog.extend_from_slice(b">>");
        let root = self.objects.add(catalog);

        let id = file_id(&self.objects);
        let trailer = format!(" /Root {root} 0 R /Info {info_id} 0 R /ID [<{id}> <{id}>]").into_bytes();
        (self.objects, trailer)
    }

    /// A flat outline (bookmark) tree, one entry per bookmark.
    fn write_outlines(&mut self) -> Option<u32> {
        if self.bookmarks.is_empty() {
            return None;
        }
        let root = self.objects.reserve();
        let ids: Vec<u32> = self.bookmarks.iter().map(|_| self.objects.reserve()).collect();
        for (i, (title, page, height)) in self.bookmarks.iter().enumerate() {
            let mut b = b"<</Title ".to_vec();
            object::text(&mut b, title);
            b.extend_from_slice(b" /Parent ");
            reference(&mut b, root);
            if i > 0 {
                b.extend_from_slice(b" /Prev ");
                reference(&mut b, ids[i - 1]);
            }
            if let Some(next) = ids.get(i + 1) {
                b.extend_from_slice(b" /Next ");
                reference(&mut b, *next);
            }
            b.extend_from_slice(b" /Dest [");
            reference(&mut b, *page);
            b.extend_from_slice(b" /XYZ 0 ");
            num(&mut b, *height);
            b.extend_from_slice(b" null]>>");
            self.objects.set(ids[i], b);
        }
        let mut r = b"<</Type /Outlines /First ".to_vec();
        reference(&mut r, ids[0]);
        r.extend_from_slice(b" /Last ");
        reference(&mut r, ids[ids.len() - 1]);
        r.extend_from_slice(format!(" /Count {}>>", ids.len()).as_bytes());
        self.objects.set(root, r);
        Some(root)
    }
}

/// A 16-byte file identifier derived from the content (deterministic).
fn file_id(objects: &Objects) -> String {
    let mut a: u64 = 0xcbf2_9ce4_8422_2325;
    let mut b: u64 = 0x6c62_272e_07bb_0142;
    for body in objects.bodies() {
        for &x in body {
            a = (a ^ x as u64).wrapping_mul(0x0000_0100_0000_01b3);
            b = (b ^ x as u64).wrapping_mul(0x0000_0100_0000_01b3).rotate_left(5);
        }
    }
    format!("{a:016X}{b:016X}")
}

/// One page being drawn. Coordinates are points, origin top-left, y down.
/// The page is added to its document when dropped.
pub struct Page<'a> {
    doc: &'a mut Document,
    id: u32,
    width: f32,
    height: f32,
    content: Content,
    fonts: BTreeSet<usize>,
    alphas: BTreeSet<usize>,
    /// resource name -> Form XObject id (glyph outlines)
    forms: BTreeMap<String, u32>,
    annots: Vec<u32>,
}

impl Page<'_> {
    /// (width, height) in points.
    pub fn size(&self) -> (f32, f32) {
        (self.width, self.height)
    }

    /// The document's font behind an id, for measuring while drawing.
    pub fn font(&self, id: FontId) -> &Font {
        self.doc.font(id)
    }

    /// Saves the graphics state (transform, clip, colours, stroke style).
    pub fn save(&mut self) {
        self.content.save();
    }

    /// Restores the last saved state. Extra restores are ignored; saves left
    /// open are closed when the page ends.
    pub fn restore(&mut self) {
        self.content.restore();
    }

    /// Applies a transform to everything drawn after it (until `restore`).
    /// Stroke widths and text sizes scale with it.
    pub fn transform(&mut self, t: Transform) {
        self.content.transform(&t);
    }

    /// Restricts drawing to `r` (intersected with any current clip) until `restore`.
    pub fn clip_rect(&mut self, r: Rect) {
        self.content.clip_rect(r);
    }

    pub fn fill(&mut self, path: &Path, color: Color, rule: FillRule) {
        if path.is_empty() || color.a == 0 {
            return;
        }
        self.use_fill(color);
        self.content.path(path, PaintOp::Fill(rule));
    }

    pub fn stroke(&mut self, path: &Path, stroke: &Stroke) {
        if path.is_empty() || stroke.color.a == 0 || stroke.width.is_nan() || stroke.width < 0.0 {
            return;
        }
        self.use_stroke(stroke);
        self.content.path(path, PaintOp::Stroke);
    }

    pub fn fill_and_stroke(&mut self, path: &Path, color: Color, rule: FillRule, stroke: &Stroke) {
        if path.is_empty() {
            return;
        }
        if color.a == 0 {
            return self.stroke(path, stroke);
        }
        if stroke.color.a == 0 || stroke.width.is_nan() || stroke.width < 0.0 {
            return self.fill(path, color, rule);
        }
        self.content.fill_color(color);
        self.content.stroke_color(stroke.color);
        self.content.stroke_style(stroke);
        self.use_alpha((color.a, stroke.color.a));
        self.content.path(path, PaintOp::FillStroke(rule));
    }

    /// Draws one line of text with its baseline starting at `baseline`.
    ///
    /// The text is shaped exactly as [`Font::layout`] does (so it lines up
    /// with [`Font::measure`]), stays selectable and searchable through a
    /// ToUnicode map, and comes out upright despite the y-down page space.
    pub fn text(&mut self, font: FontId, size: f32, baseline: Point, text: &str, color: Color) {
        if text.is_empty() || !size.is_finite() || size <= 0.0 || color.a == 0 || font.0 >= self.doc.fonts.len() {
            return;
        }
        let glyphs = self.doc.fonts[font.0].font.layout(text, size);
        if glyphs.is_empty() {
            return;
        }
        self.use_fill(color);
        if self.doc.fonts[font.0].font.embedding() == Embedding::Outlines {
            self.text_as_outlines(font, size, baseline, text, &glyphs);
            return;
        }

        let doc = &mut *self.doc;
        let entry = &mut doc.fonts[font.0];
        if entry.obj.is_none() {
            entry.obj = Some(doc.objects.reserve());
        }
        self.fonts.insert(font.0);
        let ids: Vec<u16> = glyphs.iter().map(|g| g.glyph).collect();
        let upem = entry.font.metrics().units_per_em as f32;
        let widths = entry.font.advances_units(&ids);

        // CIDs and ToUnicode entries first. ToUnicode maps each glyph to one
        // text for the whole document; when this run needs something else (a
        // glyph without characters of its own, a glyph seen before with other
        // text, a multi-glyph cluster), the run also carries ActualText, which
        // extractors that support it (Acrobat, MuPDF, poppler) prefer.
        // Several glyphs drawing one cluster can only be mapped piecewise, so
        // they also get ActualText.
        let mut needs_actual_text = glyphs.windows(2).any(|w| w[0].cluster == w[1].cluster);
        let cids: Vec<u16> = glyphs
            .iter()
            .map(|g| {
                let cid = entry.cid(g.glyph);
                match text.get(g.text.clone()).filter(|t| !t.is_empty()) {
                    Some(t) => {
                        let mapped = entry.unicode.entry(cid).or_insert_with(|| t.to_string());
                        needs_actual_text |= mapped != t;
                    }
                    None => needs_actual_text = true,
                }
                cid
            })
            .collect();

        let b = &mut self.content.buf;
        if needs_actual_text {
            b.extend_from_slice(b"/Span <</ActualText ");
            object::text(b, text);
            b.extend_from_slice(b">> BDC\n");
        }
        b.extend_from_slice(b"BT\n");
        name(b, &format!("F{}", font.0 + 1));
        b.push(b' ');
        object::op(b, &[size], "Tf");
        let mut line_y = f32::NAN;
        let mut pen = 0.0f32;
        let mut in_array = false;
        for ((g, w), cid) in glyphs.iter().zip(widths).zip(cids) {
            if g.y != line_y {
                // New text line (start, or a mark positioned off the baseline).
                if in_array {
                    b.extend_from_slice(b"] TJ\n");
                    in_array = false;
                }
                object::op(b, &[1.0, 0.0, 0.0, -1.0, baseline.x + g.x, baseline.y + g.y], "Tm");
                line_y = g.y;
                pen = g.x;
            }
            if !in_array {
                b.push(b'[');
                in_array = true;
            }
            let gap = g.x - pen;
            if gap.abs() > 0.0005 {
                // TJ numbers are thousandths of an em, positive moves left.
                b.push(b' ');
                num(b, -gap * 1000.0 / size);
                b.push(b' ');
            }
            b.extend_from_slice(format!("<{cid:04X}>").as_bytes());
            pen = g.x + w / upem * size;
        }
        if in_array {
            b.extend_from_slice(b"] TJ\n");
        }
        b.extend_from_slice(b"ET\n");
        if needs_actual_text {
            b.extend_from_slice(b"EMC\n");
        }
    }

    /// Text in a font that may not be embedded: each glyph is a reusable Form
    /// XObject, and the run is marked with ActualText so it can be copied.
    fn text_as_outlines(&mut self, font: FontId, size: f32, baseline: Point, text: &str, glyphs: &[crate::font::PositionedGlyph]) {
        let doc = &mut *self.doc;
        let upem = doc.fonts[font.0].font.metrics().units_per_em as f32;
        let s = size / upem;
        let b = &mut self.content.buf;
        b.extend_from_slice(b"/Span <</ActualText ");
        object::text(b, text);
        b.extend_from_slice(b">> BDC\n");
        for g in glyphs {
            let entry = &mut doc.fonts[font.0];
            let form = match entry.forms.get(&g.glyph) {
                Some(f) => f.clone(),
                None => {
                    let f =
                        embed::glyph_form(&mut doc.objects, &entry.font, g.glyph).map(|id| (id, format!("G{}_{}", font.0 + 1, g.glyph)));
                    entry.forms.insert(g.glyph, f.clone());
                    f
                }
            };
            let Some((id, res)) = form else { continue };
            b.extend_from_slice(b"q ");
            object::op(b, &[s, 0.0, 0.0, -s, baseline.x + g.x, baseline.y + g.y], "cm");
            name(b, &res);
            b.extend_from_slice(b" Do Q\n");
            self.forms.insert(res, id);
        }
        b.extend_from_slice(b"EMC\n");
    }

    /// Makes `r` a clickable link to `uri` (e.g. the footer credit to
    /// https://askit.fun). The rectangle follows the current transform.
    pub fn link(&mut self, r: Rect, uri: &str) {
        let ctm = self.content.ctm();
        let r = r.normalized();
        let corners = [r.min, Point::new(r.max.x, r.min.y), r.max, Point::new(r.min.x, r.max.y)];
        let mut bb: Option<Rect> = None;
        for c in corners {
            let p = ctm.apply(c);
            let q = Point::new(p.x, self.height - p.y); // to PDF's y-up space
            let pr = Rect::from_min_max(q, q);
            bb = Some(bb.map_or(pr, |b| b.union(&pr)));
        }
        let Some(bb) = bb else { return };
        let mut body = b"<</Type /Annot /Subtype /Link /Rect [".to_vec();
        for (i, v) in [bb.min.x, bb.min.y, bb.max.x, bb.max.y].into_iter().enumerate() {
            if i > 0 {
                body.push(b' ');
            }
            num(&mut body, v);
        }
        body.extend_from_slice(b"] /Border [0 0 0] /F 4 /A <</Type /Action /S /URI /URI ");
        literal(&mut body, uri.as_bytes());
        body.extend_from_slice(b">>>>");
        let id = self.doc.objects.add(body);
        self.annots.push(id);
    }

    /// Adds a bookmark (outline entry) titled `title` that jumps to the top
    /// of this page. Bookmarks appear in the order they are added.
    pub fn bookmark(&mut self, title: &str) {
        self.doc.bookmarks.push((title.to_string(), self.id, self.height));
    }

    fn use_fill(&mut self, color: Color) {
        self.content.fill_color(color);
        let stroke_a = self.content.alpha().1;
        self.use_alpha((color.a, stroke_a));
    }

    fn use_stroke(&mut self, s: &Stroke) {
        self.content.stroke_color(s.color);
        self.content.stroke_style(s);
        let fill_a = self.content.alpha().0;
        self.use_alpha((fill_a, s.color.a));
    }

    fn use_alpha(&mut self, alpha: (u8, u8)) {
        if self.content.alpha() == alpha {
            return;
        }
        let i = self.doc.alpha_state(alpha);
        self.alphas.insert(i);
        self.content.set_alpha(alpha, &format!("A{i}"));
    }
}

impl Drop for Page<'_> {
    fn drop(&mut self) {
        let content = std::mem::replace(&mut self.content, Content::new(0.0)).finish();
        let doc = &mut *self.doc;
        let contents = doc.objects.add(object::stream(b"", &content));

        let mut p = b"<</Type /Page /Parent ".to_vec();
        reference(&mut p, doc.pages_id);
        p.extend_from_slice(b" /MediaBox [0 0 ");
        num(&mut p, self.width);
        p.push(b' ');
        num(&mut p, self.height);
        p.extend_from_slice(b"] /Resources <<");
        if !self.fonts.is_empty() {
            p.extend_from_slice(b"/Font <<");
            for f in &self.fonts {
                name(&mut p, &format!("F{}", f + 1));
                p.push(b' ');
                reference(&mut p, doc.fonts[*f].obj.unwrap_or(0));
                p.push(b' ');
            }
            p.extend_from_slice(b">> ");
        }
        if !self.alphas.is_empty() {
            p.extend_from_slice(b"/ExtGState <<");
            for a in &self.alphas {
                name(&mut p, &format!("A{a}"));
                p.push(b' ');
                reference(&mut p, doc.alphas[*a].1);
                p.push(b' ');
            }
            p.extend_from_slice(b">> ");
        }
        if !self.forms.is_empty() {
            p.extend_from_slice(b"/XObject <<");
            for (res, id) in &self.forms {
                name(&mut p, res);
                p.push(b' ');
                reference(&mut p, *id);
                p.push(b' ');
            }
            p.extend_from_slice(b">> ");
        }
        p.extend_from_slice(b">> /Contents ");
        reference(&mut p, contents);
        if !self.annots.is_empty() {
            p.extend_from_slice(b" /Annots [");
            for (i, a) in self.annots.iter().enumerate() {
                if i > 0 {
                    p.push(b' ');
                }
                reference(&mut p, *a);
            }
            p.push(b']');
        }
        p.extend_from_slice(b">>");
        doc.objects.set(self.id, p);
        doc.page_ids.push(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_now_is_sane_and_formats() {
        let d = PdfDate::now();
        assert!(d.year >= 2024 && (1..=12).contains(&d.month) && (1..=31).contains(&d.day));
        let fixed = PdfDate { year: 2026, month: 12, day: 4, hour: 9, minute: 5, second: 3 };
        assert_eq!(fixed.to_pdf(), "D:20261204090503Z");
    }
}
