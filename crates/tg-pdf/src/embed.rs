//! Writes fonts into the PDF: a Type0 / CIDFontType2 font with Identity-H
//! encoding, the embedded (subset) TrueType program, and a ToUnicode CMap so
//! text can be selected, searched and copied. Fonts that may not be embedded
//! become one Form XObject per glyph instead.

use std::io::Write as _;

use crate::document::FontEntry;
use crate::font::{Embedding, Flavor, Font, subset};
use crate::object::{self, Objects, name, num, reference};
use crate::path::PathCmd;

/// Writes the font objects of one document font, if any page used it.
pub(crate) fn write_font(objects: &mut Objects, entry: &FontEntry) {
    let Some(type0_id) = entry.obj else { return };
    let font = &entry.font;
    let inner = font.inner();
    let upem = font.metrics().units_per_em as f32;
    let k = 1000.0 / upem;

    // CID -> original glyph id, for the CIDs the content streams use.
    let (cid_glyphs, program): (Vec<(u16, u16)>, Option<Vec<u8>>) = match font.embedding() {
        Embedding::Full => {
            let mut used: Vec<(u16, u16)> = entry.cid_of.iter().map(|(g, c)| (*c, *g)).collect();
            used.sort_unstable();
            let program = font.font_ref().and_then(|fr| crate::font::sfnt_standalone(font.data(), &fr).ok());
            (used, program)
        }
        _ => {
            let used: Vec<(u16, u16)> = entry.order.iter().enumerate().map(|(c, g)| (c as u16, *g)).collect();
            let program = if font.flavor() == Flavor::TrueType {
                font.font_ref().and_then(|fr| subset::subset(&fr, &entry.order).ok()).map(|s| s.bytes)
            } else {
                None
            };
            (used, program)
        }
    };

    let base_name = {
        let ps: String = font.postscript_name().chars().filter(|c| c.is_ascii_graphic() && !"()<>[]{}/%#".contains(*c)).collect();
        let ps = if ps.is_empty() { "Font".to_string() } else { ps };
        if font.embedding() == Embedding::Subset { format!("{}+{ps}", subset_tag(&entry.order)) } else { ps }
    };

    // FontFile2
    let file_id = program.map(|data| {
        let mut dict = Vec::new();
        let _ = write!(dict, "/Length1 {}", data.len());
        objects.add(object::stream(&dict, &data))
    });

    // FontDescriptor
    let m = font.metrics();
    let mut flags = 4u32; // symbolic: glyphs are addressed by id, not a standard encoding
    if inner.fixed_pitch {
        flags |= 1;
    }
    if inner.italic_angle != 0.0 {
        flags |= 64;
    }
    let stem_v = 10.0 + 220.0 * (inner.weight.clamp(100, 900) as f32 - 50.0) / 900.0;
    let mut fd = b"<</Type /FontDescriptor /FontName ".to_vec();
    name(&mut fd, &base_name);
    let _ = write!(fd, " /Flags {flags} /FontBBox [");
    for (i, v) in inner.bbox.iter().enumerate() {
        if i > 0 {
            fd.push(b' ');
        }
        num(&mut fd, *v as f32 * k);
    }
    fd.extend_from_slice(b"] /ItalicAngle ");
    num(&mut fd, inner.italic_angle);
    for (key, v) in [("Ascent", m.ascent), ("Descent", m.descent), ("CapHeight", m.cap_height), ("XHeight", m.x_height)] {
        let _ = write!(fd, " /{key} ");
        num(&mut fd, v * 1000.0);
    }
    fd.extend_from_slice(b" /StemV ");
    num(&mut fd, stem_v);
    if let Some(id) = file_id {
        fd.extend_from_slice(b" /FontFile2 ");
        reference(&mut fd, id);
    }
    fd.extend_from_slice(b">>");
    let fd_id = objects.add(fd);

    // CIDFontType2 with exact (fractional) widths, so viewers place glyphs
    // exactly where `Font::measure` says.
    let glyph_ids: Vec<u16> = cid_glyphs.iter().map(|(_, g)| *g).collect();
    let widths = font.advances_units(&glyph_ids);
    let mut cid = b"<</Type /Font /Subtype /CIDFontType2 /BaseFont ".to_vec();
    name(&mut cid, &base_name);
    cid.extend_from_slice(b" /CIDSystemInfo <</Registry (Adobe) /Ordering (Identity) /Supplement 0>> /FontDescriptor ");
    reference(&mut cid, fd_id);
    cid.extend_from_slice(b" /W [");
    let mut prev: Option<u16> = None;
    for ((c, _), w) in cid_glyphs.iter().zip(&widths) {
        if prev.is_none_or(|p| p.checked_add(1) != Some(*c)) {
            if prev.is_some() {
                cid.extend_from_slice(b"] ");
            }
            let _ = write!(cid, "{c} [");
        } else {
            cid.push(b' ');
        }
        num(&mut cid, w * k);
        prev = Some(*c);
    }
    if prev.is_some() {
        cid.push(b']');
    }
    cid.extend_from_slice(b"] /CIDToGIDMap /Identity>>");
    let cid_id = objects.add(cid);

    let tu_id = objects.add(object::stream(b"", &to_unicode(entry)));

    let mut t0 = b"<</Type /Font /Subtype /Type0 /BaseFont ".to_vec();
    name(&mut t0, &base_name);
    t0.extend_from_slice(b" /Encoding /Identity-H /DescendantFonts [");
    reference(&mut t0, cid_id);
    t0.extend_from_slice(b"] /ToUnicode ");
    reference(&mut t0, tu_id);
    t0.extend_from_slice(b">>");
    objects.set(type0_id, t0);
}

/// The ToUnicode CMap: CID -> UTF-16BE text (surrogate pairs for
/// supplementary characters such as U+1D11E, the G clef).
fn to_unicode(entry: &FontEntry) -> Vec<u8> {
    let mut s = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo <</Registry (Adobe) /Ordering (UCS) /Supplement 0>> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let entries: Vec<(&u16, &String)> = entry.unicode.iter().collect();
    for chunk in entries.chunks(100) {
        s.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (cid, text) in chunk {
            s.push_str(&format!("<{cid:04X}> <"));
            for u in text.encode_utf16() {
                s.push_str(&format!("{u:04X}"));
            }
            s.push_str(">\n");
        }
        s.push_str("endbfchar\n");
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s.into_bytes()
}

/// Six capital letters that name this subset (PDF 9.6.4), derived from the
/// glyph set so the same subset always gets the same tag.
fn subset_tag(glyphs: &[u16]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for g in glyphs {
        for b in g.to_be_bytes() {
            h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    (0..6)
        .map(|_| {
            let c = (b'A' + (h % 26) as u8) as char;
            h /= 26;
            c
        })
        .collect()
}

/// Writes one glyph as a Form XObject in font units (y up). Returns `None`
/// for glyphs without ink (spaces), which need no object.
pub(crate) fn glyph_form(objects: &mut Objects, font: &Font, glyph: u16) -> Option<u32> {
    let path = font.glyph_outline_units(glyph);
    let bounds = path.bounds()?;
    let mut content = Vec::with_capacity(path.cmds().len() * 16);
    let mut cur = crate::geom::Point::ZERO;
    for c in path.cmds() {
        match *c {
            PathCmd::MoveTo(p) => {
                object::op(&mut content, &[p.x, p.y], "m");
                cur = p;
            }
            PathCmd::LineTo(p) => {
                object::op(&mut content, &[p.x, p.y], "l");
                cur = p;
            }
            PathCmd::QuadTo(q, p) => {
                let c1 = (cur.x + 2.0 / 3.0 * (q.x - cur.x), cur.y + 2.0 / 3.0 * (q.y - cur.y));
                let c2 = (p.x + 2.0 / 3.0 * (q.x - p.x), p.y + 2.0 / 3.0 * (q.y - p.y));
                object::op(&mut content, &[c1.0, c1.1, c2.0, c2.1, p.x, p.y], "c");
                cur = p;
            }
            PathCmd::CubicTo(c1, c2, p) => {
                object::op(&mut content, &[c1.x, c1.y, c2.x, c2.y, p.x, p.y], "c");
                cur = p;
            }
            PathCmd::Close => content.extend_from_slice(b"h\n"),
        }
    }
    content.extend_from_slice(b"f\n");
    let mut dict = b"/Type /XObject /Subtype /Form /BBox [".to_vec();
    for (i, v) in [bounds.min.x, bounds.min.y, bounds.max.x, bounds.max.y].into_iter().enumerate() {
        if i > 0 {
            dict.push(b' ');
        }
        num(&mut dict, v.floor() + if i >= 2 { 1.0 } else { 0.0 });
    }
    dict.extend_from_slice(b"] /Resources <<>>");
    Some(objects.add(object::stream(&dict, &content)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subset_tags_are_six_capitals_and_stable() {
        let t = subset_tag(&[0, 5, 9]);
        assert_eq!(t.len(), 6);
        assert!(t.chars().all(|c| c.is_ascii_uppercase()));
        assert_eq!(t, subset_tag(&[0, 5, 9]));
        assert_ne!(t, subset_tag(&[0, 5, 10]));
    }
}
