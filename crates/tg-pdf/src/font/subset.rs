//! TrueType subsetter for PDF embedding.
//!
//! Keeps only the glyphs a document uses (plus the components of composite
//! glyphs), renumbered compactly so the PDF's CIDs are the new glyph ids
//! (`CIDToGIDMap /Identity`). Only the tables a PDF renderer needs are kept:
//! `head`, `hhea`, `maxp`, `hmtx`, `loca`, `glyf`, plus `OS/2`, a format-3
//! `post` and an empty `cmap` for picky consumers. Hinting is dropped
//! (`fpgm`, `prep`, `cvt `, and every glyph's instructions): PDF viewers
//! render unhinted, outlines are unchanged, and the subset gets much smaller.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use skrifa::{FontRef, Tag};

use super::sfnt::{self, ReadBe, put_u16, put_u32};
use crate::error::FontError;

/// A built subset.
pub(crate) struct Subset {
    /// The font file (FontFile2).
    pub bytes: Vec<u8>,
    /// Original glyph id of every new glyph id (index = new id). Longer than
    /// the input when composite components were pulled in.
    #[cfg_attr(not(test), allow(dead_code))]
    pub glyphs: Vec<u16>,
}

// composite glyph flags
const ARG_1_AND_2_ARE_WORDS: u16 = 0x0001;
const WE_HAVE_A_SCALE: u16 = 0x0008;
const MORE_COMPONENTS: u16 = 0x0020;
const WE_HAVE_AN_X_AND_Y_SCALE: u16 = 0x0040;
const WE_HAVE_A_TWO_BY_TWO: u16 = 0x0080;
const WE_HAVE_INSTRUCTIONS: u16 = 0x0100;

fn table<'a>(fr: &FontRef<'a>, tag: &'static [u8; 4], name: &'static str) -> Result<&'a [u8], FontError> {
    fr.table_data(Tag::new(tag)).map(|d| d.as_bytes()).ok_or(FontError::MissingTable(name))
}

struct Glyf<'a> {
    glyf: &'a [u8],
    loca: &'a [u8],
    long: bool,
    num_glyphs: u16,
}

impl<'a> Glyf<'a> {
    /// Raw bytes of one glyph; empty for empty or out-of-range glyphs.
    fn glyph(&self, gid: u16) -> &'a [u8] {
        if gid >= self.num_glyphs {
            return &[];
        }
        let i = gid as usize;
        let (start, end) = if self.long {
            (self.loca.u32_at(i * 4).map(|v| v as usize), self.loca.u32_at(i * 4 + 4).map(|v| v as usize))
        } else {
            (self.loca.u16_at(i * 2).map(|v| v as usize * 2), self.loca.u16_at(i * 2 + 2).map(|v| v as usize * 2))
        };
        match (start, end) {
            (Some(s), Some(e)) if s <= e => self.glyf.get(s..e).unwrap_or(&[]),
            _ => &[],
        }
    }
}

/// Walks a composite glyph's component records, giving the byte offset of
/// each component's glyph index and its flags. Stops at malformed data.
fn components(data: &[u8]) -> Vec<(usize, u16)> {
    let mut out = Vec::new();
    let mut off = 10;
    while let (Some(flags), Some(_)) = (data.u16_at(off), data.u16_at(off + 2)) {
        out.push((off, flags));
        let mut len = 4 + if flags & ARG_1_AND_2_ARE_WORDS != 0 { 4 } else { 2 };
        if flags & WE_HAVE_A_SCALE != 0 {
            len += 2;
        } else if flags & WE_HAVE_AN_X_AND_Y_SCALE != 0 {
            len += 4;
        } else if flags & WE_HAVE_A_TWO_BY_TWO != 0 {
            len += 8;
        }
        off += len;
        if flags & MORE_COMPONENTS == 0 || off > data.len() {
            break;
        }
    }
    out
}

/// Byte length of a composite glyph's component records (without trailing
/// instructions), given its component list.
fn components_end(data: &[u8], comps: &[(usize, u16)]) -> usize {
    let Some(&(off, flags)) = comps.last() else { return data.len().min(10) };
    let mut len = 4 + if flags & ARG_1_AND_2_ARE_WORDS != 0 { 4 } else { 2 };
    if flags & WE_HAVE_A_SCALE != 0 {
        len += 2;
    } else if flags & WE_HAVE_AN_X_AND_Y_SCALE != 0 {
        len += 4;
    } else if flags & WE_HAVE_A_TWO_BY_TWO != 0 {
        len += 8;
    }
    (off + len).min(data.len())
}

/// Copies a glyph with its hinting instructions removed and composite
/// component ids remapped.
fn rewrite_glyph(data: &[u8], remap: &HashMap<u16, u16>) -> Vec<u8> {
    let Some(contours) = data.i16_at(0) else { return Vec::new() };
    if contours == 0 {
        return Vec::new();
    }
    if contours > 0 {
        let ilen_off = 10 + 2 * contours as usize;
        let Some(ilen) = data.u16_at(ilen_off) else { return Vec::new() };
        let rest = ilen_off + 2 + ilen as usize;
        if rest > data.len() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(data.len() - ilen as usize);
        out.extend_from_slice(&data[..ilen_off]);
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&data[rest..]);
        return out;
    }
    let comps = components(data);
    let end = components_end(data, &comps);
    let mut out = data[..end].to_vec();
    for (off, flags) in comps {
        let old = data.u16_at(off + 2).unwrap_or(0);
        put_u16(&mut out, off, flags & !WE_HAVE_INSTRUCTIONS);
        put_u16(&mut out, off + 2, remap.get(&old).copied().unwrap_or(0));
    }
    out
}

/// Builds a subset containing `used` (original glyph ids, in the order that
/// becomes the new numbering). `.notdef` (glyph 0) is always new id 0.
pub(crate) fn subset(fr: &FontRef, used: &[u16]) -> Result<Subset, FontError> {
    let head = table(fr, b"head", "head")?;
    let hhea = table(fr, b"hhea", "hhea")?;
    let maxp = table(fr, b"maxp", "maxp")?;
    let hmtx = table(fr, b"hmtx", "hmtx")?;
    let glyf = Glyf {
        glyf: table(fr, b"glyf", "glyf")?,
        loca: table(fr, b"loca", "loca")?,
        long: head.i16_at(50).ok_or(FontError::Malformed("head"))? != 0,
        num_glyphs: maxp.u16_at(4).ok_or(FontError::Malformed("maxp"))?,
    };
    if head.len() < 54 {
        return Err(FontError::Malformed("head"));
    }
    if hhea.len() < 36 {
        return Err(FontError::Malformed("hhea"));
    }

    // Glyph closure: composite components join the end of the list.
    let mut glyphs: Vec<u16> = Vec::with_capacity(used.len() + 8);
    let mut remap: HashMap<u16, u16> = HashMap::with_capacity(used.len() + 8);
    for &g in std::iter::once(&0).chain(used) {
        if let Entry::Vacant(e) = remap.entry(g) {
            e.insert(glyphs.len() as u16);
            glyphs.push(g);
        }
    }
    let mut i = 0;
    while i < glyphs.len() {
        let data = glyf.glyph(glyphs[i]);
        if data.i16_at(0).is_some_and(|c| c < 0) {
            for (off, _) in components(data) {
                let comp = data.u16_at(off + 2).unwrap_or(0);
                if let Entry::Vacant(e) = remap.entry(comp) {
                    if glyphs.len() >= u16::MAX as usize {
                        return Err(FontError::Malformed("glyf"));
                    }
                    e.insert(glyphs.len() as u16);
                    glyphs.push(comp);
                }
            }
        }
        i += 1;
    }

    // glyf + loca (long offsets, 4-byte aligned glyphs)
    let mut new_glyf = Vec::new();
    let mut new_loca = Vec::with_capacity((glyphs.len() + 1) * 4);
    for &g in &glyphs {
        new_loca.extend_from_slice(&(new_glyf.len() as u32).to_be_bytes());
        new_glyf.extend_from_slice(&rewrite_glyph(glyf.glyph(g), &remap));
        new_glyf.resize(new_glyf.len().div_ceil(4) * 4, 0);
    }
    new_loca.extend_from_slice(&(new_glyf.len() as u32).to_be_bytes());

    // hmtx: one full metric per glyph
    let n_hm = hhea.u16_at(34).unwrap_or(0) as usize;
    let mut new_hmtx = Vec::with_capacity(glyphs.len() * 4);
    for &g in &glyphs {
        let g = g as usize;
        let (adv, lsb) = if n_hm == 0 {
            (0, 0)
        } else if g < n_hm {
            (hmtx.u16_at(g * 4).unwrap_or(0), hmtx.u16_at(g * 4 + 2).unwrap_or(0))
        } else {
            (hmtx.u16_at((n_hm - 1) * 4).unwrap_or(0), hmtx.u16_at(n_hm * 4 + (g - n_hm) * 2).unwrap_or(0))
        };
        new_hmtx.extend_from_slice(&adv.to_be_bytes());
        new_hmtx.extend_from_slice(&lsb.to_be_bytes());
    }

    let n = glyphs.len() as u16;
    let mut new_head = head[..54].to_vec();
    put_u16(&mut new_head, 50, 1); // indexToLocFormat: long
    let mut new_hhea = hhea[..36].to_vec();
    put_u16(&mut new_hhea, 34, n);
    let mut new_maxp = maxp.get(..32.min(maxp.len())).ok_or(FontError::Malformed("maxp"))?.to_vec();
    if new_maxp.len() < 6 {
        return Err(FontError::Malformed("maxp"));
    }
    put_u16(&mut new_maxp, 4, n);
    if new_maxp.len() >= 32 {
        // no hinting left: no twilight zone, functions or instructions
        for off in [14, 16, 18, 20, 22, 24, 26] {
            put_u16(&mut new_maxp, off, if off == 14 { 1 } else { 0 });
        }
    }

    // post format 3: keeps italic angle, underline and fixed pitch, no names
    let mut post = vec![0u8; 32];
    put_u32(&mut post, 0, 0x0003_0000);
    if let Some(src) = fr.table_data(Tag::new(b"post")).map(|d| d.as_bytes()).and_then(|p| p.get(4..16)) {
        post[4..16].copy_from_slice(src);
    }

    let mut tables = vec![
        (*b"head", new_head),
        (*b"hhea", new_hhea),
        (*b"maxp", new_maxp),
        (*b"hmtx", new_hmtx),
        (*b"loca", new_loca),
        (*b"glyf", new_glyf),
        (*b"post", post),
        (*b"cmap", empty_cmap()),
    ];
    if let Some(os2) = fr.table_data(Tag::new(b"OS/2")) {
        tables.push((*b"OS/2", os2.as_bytes().to_vec()));
    }
    Ok(Subset { bytes: sfnt::build(tables), glyphs })
}

/// A valid (3,1) format-4 cmap that maps nothing. Glyphs are addressed by
/// CID = glyph id in the PDF, but some consumers refuse fonts without a cmap.
fn empty_cmap() -> Vec<u8> {
    let mut c = Vec::with_capacity(36);
    for v in [0u16, 1, 3, 1] {
        c.extend_from_slice(&v.to_be_bytes());
    }
    c.extend_from_slice(&12u32.to_be_bytes());
    // format, length, language, segCountX2, searchRange, entrySelector, rangeShift,
    // endCode[0], reservedPad, startCode[0], idDelta[0], idRangeOffset[0]
    for v in [4u16, 24, 0, 2, 2, 0, 0, 0xFFFF, 0, 0xFFFF, 1, 0] {
        c.extend_from_slice(&v.to_be_bytes());
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_glyph_loses_its_instructions() {
        // 1 contour, bbox, endPts=[0], 3 instruction bytes, 1 flag, 1 x byte, 1 y byte
        let mut g = vec![0, 1, 0, 0, 0, 0, 0, 10, 0, 10, 0, 0, 0, 3, 0xAA, 0xBB, 0xCC, 0x37, 5, 5];
        let out = rewrite_glyph(&g, &HashMap::new());
        assert_eq!(out, vec![0, 1, 0, 0, 0, 0, 0, 10, 0, 10, 0, 0, 0, 0, 0x37, 5, 5]);
        g.truncate(15); // instructions run past the end: dropped, no panic
        assert!(rewrite_glyph(&g, &HashMap::new()).is_empty());
    }

    #[test]
    fn composite_components_are_remapped_and_instructions_dropped() {
        let mut g = vec![0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0];
        // component 1: MORE_COMPONENTS, byte args, glyph 7
        g.extend_from_slice(&[0, 0x20, 0, 7, 1, 2]);
        // component 2: WE_HAVE_INSTRUCTIONS | words, glyph 9
        g.extend_from_slice(&[0x01, 0x01, 0, 9, 0, 1, 0, 2]);
        g.extend_from_slice(&[0, 2, 0xAA, 0xBB]); // instructions
        let remap = HashMap::from([(7, 1), (9, 2)]);
        let out = rewrite_glyph(&g, &remap);
        assert_eq!(out.len(), g.len() - 4);
        assert_eq!(out.u16_at(12), Some(1));
        assert_eq!(out.u16_at(16), Some(0x0001), "instruction flag cleared");
        assert_eq!(out.u16_at(18), Some(2));
    }

    #[test]
    fn truncated_composite_does_not_panic() {
        let g = [0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x20, 0];
        let _ = rewrite_glyph(&g, &HashMap::new());
        assert!(components(&g).is_empty());
    }
}
