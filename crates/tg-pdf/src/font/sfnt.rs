//! Byte-level helpers for reading and writing SFNT (TrueType) font files.
//! Every read is bounds-checked: malformed fonts give errors, never panics.

use skrifa::FontRef;

use crate::error::FontError;

/// Big-endian reads that fail softly.
pub(crate) trait ReadBe {
    fn u16_at(&self, off: usize) -> Option<u16>;
    fn i16_at(&self, off: usize) -> Option<i16> {
        self.u16_at(off).map(|v| v as i16)
    }
    fn u32_at(&self, off: usize) -> Option<u32>;
}

impl ReadBe for [u8] {
    fn u16_at(&self, off: usize) -> Option<u16> {
        let b = self.get(off..off.checked_add(2)?)?;
        Some(u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32_at(&self, off: usize) -> Option<u32> {
        let b = self.get(off..off.checked_add(4)?)?;
        Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
}

pub(crate) fn put_u16(buf: &mut [u8], off: usize, v: u16) -> Option<()> {
    buf.get_mut(off..off + 2)?.copy_from_slice(&v.to_be_bytes());
    Some(())
}

pub(crate) fn put_u32(buf: &mut [u8], off: usize, v: u32) -> Option<()> {
    buf.get_mut(off..off + 4)?.copy_from_slice(&v.to_be_bytes());
    Some(())
}

fn checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    for chunk in data.chunks(4) {
        let mut b = [0u8; 4];
        b[..chunk.len()].copy_from_slice(chunk);
        sum = sum.wrapping_add(u32::from_be_bytes(b));
    }
    sum
}

/// Assembles a TrueType font file from tables: sorted directory, 4-byte
/// aligned tables, correct checksums and `head.checkSumAdjustment`.
pub(crate) fn build(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|t| t.0);
    let n = tables.len() as u16;
    let mut pow = 1u16;
    let mut log = 0u16;
    while pow * 2 <= n {
        pow *= 2;
        log += 1;
    }
    let search_range = pow * 16;
    let mut out = Vec::new();
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&n.to_be_bytes());
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&log.to_be_bytes());
    out.extend_from_slice(&(n * 16 - search_range).to_be_bytes());
    let mut offset = 12 + 16 * tables.len();
    let mut head_offset = None;
    for (tag, data) in &mut tables {
        if tag == b"head" {
            // checkSumAdjustment must be zero while checksums are computed
            put_u32(data, 8, 0);
            head_offset = Some(offset);
        }
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum(data).to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        offset += data.len().div_ceil(4) * 4;
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(4) * 4, 0);
    }
    if let Some(h) = head_offset {
        let adj = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        put_u32(&mut out, h + 8, adj);
    }
    out
}

/// The whole font as a standalone file: the font itself when it already is
/// one, or its tables copied out of a `.ttc` collection.
pub(crate) fn standalone(data: &[u8], fr: &FontRef) -> Result<Vec<u8>, FontError> {
    if data.get(0..4) != Some(b"ttcf") {
        return Ok(data.to_vec());
    }
    let mut tables = Vec::new();
    for rec in fr.table_directory().table_records() {
        let tag = rec.tag().to_be_bytes();
        let bytes = fr.table_data(rec.tag()).ok_or(FontError::Malformed("table directory"))?;
        tables.push((tag, bytes.as_bytes().to_vec()));
    }
    Ok(build(tables))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_font_checksums_to_magic() {
        let mut head = vec![0u8; 54];
        put_u16(&mut head, 18, 1000);
        let font = build(vec![(*b"head", head), (*b"abcd", vec![1, 2, 3])]);
        assert_eq!(checksum(&font), 0xB1B0_AFBA);
        assert_eq!(&font[12..16], b"abcd", "tables are sorted by tag");
    }

    #[test]
    fn reads_are_bounds_checked() {
        let b: &[u8] = &[1, 2, 3];
        assert_eq!(b.u16_at(1), Some(0x0203));
        assert_eq!(b.u16_at(2), None);
        assert_eq!(b.u32_at(usize::MAX - 1), None);
    }
}
