//! Fonts: loading, metrics, shaping and outlines.
//!
//! A [`Font`] works on its own, without a [`Document`](crate::Document): the
//! layout can measure text, and the Windows printer backend can fill the very
//! same glyph outlines through GDI. Text is shaped with harfrust exactly the
//! way egui shapes it (GPOS kerning, ligatures), and metrics come from the
//! same skrifa call egui uses, so widths and line metrics match the screen.

mod sfnt;
pub(crate) mod subset;

pub(crate) use sfnt::standalone as sfnt_standalone;

use std::cell::RefCell;
use std::ops::Range;
use std::sync::Arc;

use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlineGlyphCollection, OutlinePen};
use skrifa::raw::TableProvider;
use skrifa::string::StringId;
use skrifa::{FontRef, GlyphId, MetadataProvider, Tag};

use crate::error::FontError;
use crate::geom::{Point, Rect};
use crate::path::{Path, PathSink};

/// How a font may go into a PDF, decided by its OS/2 `fsType` licensing bits
/// and its outline format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Embedding {
    /// Embed only the glyphs used (the normal case; small files).
    Subset,
    /// The font forbids subsetting (`fsType` bit 8): embed the whole font.
    Full,
    /// The font may not be embedded (restricted licence, bitmap-only
    /// embedding) or is CFF-flavoured: glyphs are drawn as vector outlines,
    /// one reusable Form XObject per glyph, with ActualText so text can still
    /// be copied in viewers that support it.
    Outlines,
}

/// Font-wide metrics for a 1 pt font size: multiply by the size in points.
///
/// `ascent`, `descent` and `leading` are exactly what egui uses (skrifa's
/// `Metrics`: OS/2 typo metrics when `USE_TYPO_METRICS` is set, else `hhea`),
/// so a backend can reproduce egui's text anchoring: row height is
/// `ascent - descent + leading` and the baseline sits `ascent` below the top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    pub units_per_em: u16,
    /// Above the baseline, positive.
    pub ascent: f32,
    /// Below the baseline, negative (font convention, as in egui/skrifa).
    pub descent: f32,
    /// Extra gap between rows.
    pub leading: f32,
    /// Height of flat capitals (OS/2, else measured from 'H', else 70% of ascent).
    pub cap_height: f32,
    /// Height of lowercase x (OS/2, else measured from 'x', else 50% of ascent).
    pub x_height: f32,
}

/// One glyph of shaped text, relative to the text's baseline origin.
#[derive(Clone, Debug, PartialEq)]
pub struct PositionedGlyph {
    /// Glyph id in the font.
    pub glyph: u16,
    /// Offset from the origin, in points (y down; non-zero only for marks).
    pub x: f32,
    pub y: f32,
    /// Horizontal advance in points, kerning included.
    pub advance: f32,
    /// Byte range of the source text this glyph stands for (used for the
    /// PDF's ToUnicode map). Empty for a glyph that adds no character of its
    /// own, e.g. a third glyph drawing a two-character cluster.
    pub text: Range<usize>,
    /// Byte offset where this glyph's cluster starts; glyphs drawing one
    /// cluster together (a base with marks, a decomposed note) share it.
    pub cluster: usize,
}

/// Outline format, decided once at load time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flavor {
    TrueType,
    Cff,
}

/// A parsed font. Cheap to clone (shared), `Send + Sync`.
#[derive(Clone)]
pub struct Font {
    inner: Arc<Inner>,
}

pub(crate) struct Inner {
    data: Arc<[u8]>,
    index: u32,
    shaper: harfrust::Font,
    metrics: FontMetrics,
    embedding: Embedding,
    flavor: Flavor,
    postscript_name: String,
    /// Values for the PDF font descriptor, in font units.
    pub(crate) bbox: [i16; 4],
    pub(crate) italic_angle: f32,
    pub(crate) weight: u16,
    pub(crate) fixed_pitch: bool,
}

impl std::fmt::Debug for Font {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Font")
            .field("postscript_name", &self.inner.postscript_name)
            .field("embedding", &self.inner.embedding)
            .finish_non_exhaustive()
    }
}

thread_local! {
    /// One shaping buffer per thread, reused so measuring a string allocates nothing.
    static SHAPE_BUFFER: RefCell<Option<harfrust::Buffer>> = const { RefCell::new(None) };
}

impl Font {
    /// Loads a TrueType/OpenType font (the first font of a `.ttc` collection).
    pub fn new(data: impl Into<Arc<[u8]>>) -> Result<Font, FontError> {
        Self::from_collection(data, 0)
    }

    /// Loads font number `index` of a collection (`.ttc`); `0` for plain fonts.
    pub fn from_collection(data: impl Into<Arc<[u8]>>, index: u32) -> Result<Font, FontError> {
        let data: Arc<[u8]> = data.into();
        let fr = FontRef::from_index(&data, index).map_err(|e| FontError::Parse(e.to_string()))?;
        let head = fr.head().map_err(|_| FontError::MissingTable("head"))?;
        fr.hhea().map_err(|_| FontError::MissingTable("hhea"))?;
        fr.hmtx().map_err(|_| FontError::MissingTable("hmtx"))?;
        fr.maxp().map_err(|_| FontError::MissingTable("maxp"))?;
        let upem = head.units_per_em();
        if !(16..=16384).contains(&upem) {
            return Err(FontError::Malformed("head"));
        }

        let has = |t: &[u8; 4]| fr.table_data(Tag::new(t)).is_some();
        let flavor = if has(b"glyf") && has(b"loca") {
            Flavor::TrueType
        } else if has(b"CFF ") || has(b"CFF2") {
            Flavor::Cff
        } else {
            return Err(FontError::NoOutlines);
        };

        let os2 = fr.os2().ok();
        let fs_type = os2.as_ref().map_or(0, |o| o.fs_type());
        let mut embedding = embedding_for(fs_type, flavor);
        // A font whose tables cannot be subset is still usable: draw outlines.
        if embedding == Embedding::Subset && subset::subset(&fr, &[]).is_err() {
            embedding = Embedding::Outlines;
        }

        let sm = skrifa::metrics::Metrics::new(&fr, Size::unscaled(), LocationRef::default());
        let per_pt = 1.0 / upem as f32;
        let mut metrics = FontMetrics {
            units_per_em: upem,
            ascent: sm.ascent * per_pt,
            descent: sm.descent * per_pt,
            leading: sm.leading * per_pt,
            cap_height: sm.cap_height.filter(|v| *v > 0.0).map_or(0.0, |v| v * per_pt),
            x_height: sm.x_height.filter(|v| *v > 0.0).map_or(0.0, |v| v * per_pt),
        };

        let postscript_name = fr.localized_strings(StringId::POSTSCRIPT_NAME).english_or_first().map(|s| s.to_string()).unwrap_or_default();

        let blob: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(data.clone());
        let shaper = harfrust::Font::new(harfrust::font::Blob::from(blob), index)
            .ok_or_else(|| FontError::Parse("harfrust could not open the font".into()))?;

        let post = fr.post().ok();
        let font = Font {
            inner: Arc::new(Inner {
                data: data.clone(),
                index,
                shaper,
                metrics,
                embedding,
                flavor,
                postscript_name,
                bbox: [head.x_min(), head.y_min(), head.x_max(), head.y_max()],
                italic_angle: post.as_ref().map_or(0.0, |p| p.italic_angle().to_f64() as f32),
                weight: os2.as_ref().map_or(400, |o| o.us_weight_class()),
                fixed_pitch: post.as_ref().is_some_and(|p| p.is_fixed_pitch() != 0),
            }),
        };

        // Fill in missing cap/x heights from real glyphs, so callers always get a number.
        if metrics.cap_height <= 0.0 {
            metrics.cap_height = font.ink_bounds("H", 1.0).map_or(metrics.ascent * 0.7, |r| -r.min.y);
        }
        if metrics.x_height <= 0.0 {
            metrics.x_height = font.ink_bounds("x", 1.0).map_or(metrics.ascent * 0.5, |r| -r.min.y);
        }
        let mut font = font;
        if let Some(inner) = Arc::get_mut(&mut font.inner) {
            inner.metrics = metrics;
        }
        Ok(font)
    }

    /// The font's PostScript name (`name` table id 6); may be empty.
    pub fn postscript_name(&self) -> &str {
        &self.inner.postscript_name
    }

    /// How this font goes into a PDF (see [`Embedding`]).
    pub fn embedding(&self) -> Embedding {
        self.inner.embedding
    }

    /// Font-wide metrics per 1 pt of font size.
    pub fn metrics(&self) -> FontMetrics {
        self.inner.metrics
    }

    /// Whether the font maps `c` to a real glyph (not `.notdef`). Backends use
    /// this to fall back to another font, like egui does.
    pub fn has_char(&self, c: char) -> bool {
        self.font_ref().is_some_and(|fr| fr.charmap().map(c).is_some_and(|g| g != GlyphId::NOTDEF))
    }

    /// Advance width of a single-line `text` at `size` points, kerning included.
    pub fn measure(&self, text: &str, size: f32) -> f32 {
        self.shape(text, size).iter().map(|g| g.advance).sum()
    }

    /// Shapes a single line of text into positioned glyphs.
    pub fn layout(&self, text: &str, size: f32) -> Vec<PositionedGlyph> {
        self.shape(text, size)
    }

    /// Tight ink bounds of `text` at `size`, relative to its baseline origin
    /// (y down, so the top of a capital is negative). `None` when nothing is
    /// drawn (empty text, spaces). Useful to centre symbols like clefs on
    /// their ink rather than on the font's row box.
    pub fn ink_bounds(&self, text: &str, size: f32) -> Option<Rect> {
        let mut path = Path::new();
        self.outline(text, size, Point::ZERO, &mut path);
        path.bounds()
    }

    /// Emits the outlines of `text` at `size`, with the baseline starting at
    /// `baseline`, in page space (y down). These are the exact shapes the PDF
    /// shows; the printer backend fills them through GDI paths.
    pub fn outline(&self, text: &str, size: f32, baseline: Point, sink: &mut impl PathSink) {
        let Some(fr) = self.font_ref() else { return };
        let outlines = OutlineGlyphCollection::new(&fr);
        for g in self.layout(text, size) {
            draw_glyph(&outlines, g.glyph, size, Point::new(baseline.x + g.x, baseline.y + g.y), sink);
        }
    }

    /// Emits one glyph's outline at `size` with its origin at `origin`
    /// (page space, y down). Pair with [`Font::layout`].
    pub fn glyph_outline(&self, glyph: u16, size: f32, origin: Point, sink: &mut impl PathSink) {
        let Some(fr) = self.font_ref() else { return };
        draw_glyph(&OutlineGlyphCollection::new(&fr), glyph, size, origin, sink);
    }

    // ----- crate internals -----

    pub(crate) fn same_as(&self, other: &Font) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    pub(crate) fn font_ref(&self) -> Option<FontRef<'_>> {
        FontRef::from_index(&self.inner.data, self.inner.index).ok()
    }

    pub(crate) fn inner(&self) -> &Inner {
        &self.inner
    }

    pub(crate) fn flavor(&self) -> Flavor {
        self.inner.flavor
    }

    /// Unscaled advance widths (font units) for glyph ids.
    pub(crate) fn advances_units(&self, glyphs: &[u16]) -> Vec<f32> {
        let Some(fr) = self.font_ref() else { return vec![0.0; glyphs.len()] };
        let gm = fr.glyph_metrics(Size::unscaled(), LocationRef::default());
        glyphs.iter().map(|g| gm.advance_width(GlyphId::new(*g as u32)).unwrap_or(0.0)).collect()
    }

    /// The glyph outline in font units, y up (for Form XObjects).
    pub(crate) fn glyph_outline_units(&self, glyph: u16) -> Path {
        let mut p = Path::new();
        if let Some(fr) = self.font_ref() {
            let outlines = OutlineGlyphCollection::new(&fr);
            if let Some(g) = outlines.get(GlyphId::new(glyph as u32)) {
                let mut pen = Pen { sink: &mut p, ox: 0.0, oy: 0.0, flip: 1.0 };
                let _ = g.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), &mut pen);
            }
        }
        p
    }

    pub(crate) fn data(&self) -> &[u8] {
        &self.inner.data
    }

    /// Shapes one line of `text` with harfrust, exactly as egui does.
    fn shape(&self, text: &str, size: f32) -> Vec<PositionedGlyph> {
        if text.is_empty() {
            return Vec::new();
        }
        let size = if size.is_finite() { size } else { 0.0 };
        let scale = size / self.inner.metrics.units_per_em as f32;
        SHAPE_BUFFER.with(|cell| {
            let mut slot = cell.borrow_mut();
            let mut buffer = slot.take().unwrap_or_default();
            buffer.clear();
            buffer.set_flags(harfrust::BufferFlags::BEGINNING_OF_TEXT | harfrust::BufferFlags::END_OF_TEXT);
            buffer.push_str(text);
            buffer.guess_segment_properties();
            let shaper = harfrust::ShaperFont::new(&self.inner.shaper);
            let out = if harfrust::shape(&shaper, &mut buffer, harfrust::ShapeOptions::new()).is_ok() {
                let infos = buffer.glyph_infos();
                let positions = buffer.glyph_positions();
                let ranges = cluster_ranges(infos.iter().map(|i| i.cluster as usize), text);
                let mut pen_x = 0.0f32;
                let mut out = Vec::with_capacity(infos.len());
                for ((info, pos), range) in infos.iter().zip(positions).zip(ranges) {
                    let glyph = u16::try_from(info.glyph_id).unwrap_or(0);
                    let x = pen_x + pos.x_offset as f32 * scale;
                    let y = -(pos.y_offset as f32) * scale;
                    let adv = pos.x_advance as f32 * scale;
                    out.push(PositionedGlyph { glyph, x, y, advance: adv, text: range, cluster: (info.cluster as usize).min(text.len()) });
                    pen_x += adv;
                }
                out
            } else {
                self.shape_fallback(text, scale)
            };
            buffer.clear();
            *slot = Some(buffer);
            out
        })
    }

    /// Plain cmap + hmtx layout, used only if harfrust refuses the text.
    fn shape_fallback(&self, text: &str, scale: f32) -> Vec<PositionedGlyph> {
        let Some(fr) = self.font_ref() else { return Vec::new() };
        let cmap = fr.charmap();
        let gm = fr.glyph_metrics(Size::unscaled(), LocationRef::default());
        let mut x = 0.0;
        text.char_indices()
            .map(|(i, c)| {
                let g = cmap.map(c).unwrap_or(GlyphId::NOTDEF);
                let adv = gm.advance_width(g).unwrap_or(0.0) * scale;
                let out = PositionedGlyph {
                    glyph: u16::try_from(g.to_u32()).unwrap_or(0),
                    x,
                    y: 0.0,
                    advance: adv,
                    text: i..i + c.len_utf8(),
                    cluster: i,
                };
                x += adv;
                out
            })
            .collect()
    }
}

/// Licensing bits of OS/2 `fsType` to an embedding mode.
///
/// Bits 0-3 are the usage permissions; when an old font sets several, the
/// least restrictive one wins (OpenType spec). Restricted (only bit 1) and
/// bitmap-only (bit 9) fonts must not have their outlines embedded.
fn embedding_for(fs_type: u16, flavor: Flavor) -> Embedding {
    let restricted = fs_type & 0x0002 != 0 && fs_type & 0x000C == 0;
    let bitmap_only = fs_type & 0x0200 != 0;
    let no_subset = fs_type & 0x0100 != 0;
    if flavor == Flavor::Cff || restricted || bitmap_only {
        Embedding::Outlines
    } else if no_subset {
        Embedding::Full
    } else {
        Embedding::Subset
    }
}

/// The text byte range each glyph stands for, so copied text is right even
/// when a cluster has several glyphs (a note drawn as head + stem) or several
/// characters (an "fi" ligature). Within a cluster of `n` characters drawn by
/// `m` glyphs, glyph `k` gets character `k` and the last glyph also gets any
/// characters left over; glyphs beyond the characters get an empty range.
/// Clusters may come in either direction (left-to-right or right-to-left).
fn cluster_ranges(clusters: impl Iterator<Item = usize> + Clone, text: &str) -> Vec<Range<usize>> {
    let len = text.len();
    let clusters: Vec<usize> = clusters.map(|c| c.min(len)).collect();
    let mut starts = clusters.clone();
    starts.sort_unstable();
    starts.dedup();
    let mut glyphs_in = vec![0usize; starts.len()];
    for c in &clusters {
        glyphs_in[starts.partition_point(|s| s < c)] += 1;
    }
    let mut seen = vec![0usize; starts.len()];
    clusters
        .iter()
        .map(|&c| {
            let i = starts.partition_point(|s| *s < c);
            let end = starts.get(i + 1).copied().unwrap_or(len);
            let k = seen[i];
            seen[i] += 1;
            // Byte offsets of the cluster's characters (text is UTF-8, c..end on char boundaries).
            let chars: Vec<usize> = text.get(c..end).map_or(Vec::new(), |t| t.char_indices().map(|(o, _)| c + o).collect());
            let Some(&from) = chars.get(k) else { return c..c };
            let to = if k + 1 == glyphs_in[i] { end } else { chars.get(k + 1).copied().unwrap_or(end) };
            from..to
        })
        .collect()
}

fn draw_glyph(outlines: &OutlineGlyphCollection, glyph: u16, size: f32, origin: Point, sink: &mut impl PathSink) {
    let Some(g) = outlines.get(GlyphId::new(glyph as u32)) else { return };
    let mut pen = Pen { sink, ox: origin.x, oy: origin.y, flip: -1.0 };
    let _ = g.draw(DrawSettings::unhinted(Size::new(size), LocationRef::default()), &mut pen);
}

/// Adapts skrifa's y-up pen to a [`PathSink`], moving to `origin` and
/// flipping y when `flip` is -1.
struct Pen<'a, S: PathSink> {
    sink: &'a mut S,
    ox: f32,
    oy: f32,
    flip: f32,
}

impl<S: PathSink> Pen<'_, S> {
    fn p(&self, x: f32, y: f32) -> Point {
        Point::new(self.ox + x, self.oy + self.flip * y)
    }
}

impl<S: PathSink> OutlinePen for Pen<'_, S> {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.p(x, y);
        self.sink.move_to(p);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.p(x, y);
        self.sink.line_to(p);
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let (c, p) = (self.p(cx0, cy0), self.p(x, y));
        self.sink.quad_to(c, p);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (c1, c2, p) = (self.p(cx0, cy0), self.p(cx1, cy1), self.p(x, y));
        self.sink.cubic_to(c1, c2, p);
    }
    fn close(&mut self) {
        self.sink.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_is_send_sync() {
        fn check<T: Send + Sync + Clone>() {}
        check::<Font>();
    }

    #[test]
    fn fs_type_rules() {
        assert_eq!(embedding_for(0, Flavor::TrueType), Embedding::Subset);
        assert_eq!(embedding_for(8, Flavor::TrueType), Embedding::Subset);
        assert_eq!(embedding_for(2, Flavor::TrueType), Embedding::Outlines);
        assert_eq!(embedding_for(2 | 4, Flavor::TrueType), Embedding::Subset);
        assert_eq!(embedding_for(0x0100, Flavor::TrueType), Embedding::Full);
        assert_eq!(embedding_for(0x0200 | 8, Flavor::TrueType), Embedding::Outlines);
        assert_eq!(embedding_for(0, Flavor::Cff), Embedding::Outlines);
    }

    #[test]
    fn clusters_ltr_rtl_and_multi_glyph() {
        // ligature "fi": one glyph, two characters
        assert_eq!(cluster_ranges([0, 2].into_iter(), "fix"), vec![0..2, 2..3]);
        // right-to-left
        assert_eq!(cluster_ranges([2, 1, 0].into_iter(), "abc"), vec![2..3, 1..2, 0..1]);
        // two glyphs for two characters in one cluster: one each
        assert_eq!(cluster_ranges([0, 0, 2].into_iter(), "abc"), vec![0..1, 1..2, 2..3]);
        // three glyphs for one 4-byte character: the first carries it
        assert_eq!(cluster_ranges([0, 0, 0].into_iter(), "𝄞"), vec![0..4, 0..0, 0..0]);
        // two glyphs, three characters: the last glyph takes the rest
        assert_eq!(cluster_ranges([0, 0].into_iter(), "abc"), vec![0..1, 1..3]);
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        assert!(Font::new(Vec::new()).is_err());
        assert!(Font::new(vec![0u8; 64]).is_err());
        assert!(Font::new(b"\x00\x01\x00\x00\x00\x05garbage".to_vec()).is_err());
    }
}
