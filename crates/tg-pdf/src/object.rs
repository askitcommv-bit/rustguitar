//! Low-level PDF syntax: numbers, names, strings, streams and the object
//! table with its cross-reference section.

use std::io::{self, Write};

use flate2::Compression;
use flate2::write::ZlibEncoder;

/// Appends a number with at most 3 decimals and no trailing zeros, which is
/// 1/1000 pt precision: invisible, and it keeps content streams small.
pub(crate) fn num(out: &mut Vec<u8>, v: f32) {
    let v = if v.is_finite() { v.clamp(-32_000_000.0, 32_000_000.0) } else { 0.0 };
    let milli = (v as f64 * 1000.0).round() as i64;
    if milli == 0 {
        out.push(b'0');
        return;
    }
    if milli < 0 {
        out.push(b'-');
    }
    let m = milli.unsigned_abs();
    let (int, frac) = (m / 1000, m % 1000);
    let _ = write!(out, "{int}");
    if frac != 0 {
        let mut f = format!("{frac:03}");
        while f.ends_with('0') {
            f.pop();
        }
        out.push(b'.');
        out.extend_from_slice(f.as_bytes());
    }
}

/// Appends space-separated numbers followed by an operator and a newline.
pub(crate) fn op(out: &mut Vec<u8>, nums: &[f32], operator: &str) {
    for v in nums {
        num(out, *v);
        out.push(b' ');
    }
    out.extend_from_slice(operator.as_bytes());
    out.push(b'\n');
}

/// Appends `/Name`, escaping bytes that are not allowed in names as `#xx`.
pub(crate) fn name(out: &mut Vec<u8>, s: &str) {
    out.push(b'/');
    for &b in s.as_bytes() {
        let regular = b.is_ascii_graphic() && !b"()<>[]{}/%#".contains(&b);
        if regular {
            out.push(b);
        } else {
            let _ = write!(out, "#{b:02X}");
        }
    }
}

/// Appends a literal string `(...)` holding raw bytes.
pub(crate) fn literal(out: &mut Vec<u8>, bytes: &[u8]) {
    out.push(b'(');
    for &b in bytes {
        match b {
            b'(' | b')' | b'\\' => {
                out.push(b'\\');
                out.push(b);
            }
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            0x20..=0x7E => out.push(b),
            _ => {
                let _ = write!(out, "\\{b:03o}");
            }
        }
    }
    out.push(b')');
}

/// Appends a text string (Info entries, bookmark titles, ActualText):
/// a literal when it is plain ASCII, else UTF-16BE with a byte-order mark.
pub(crate) fn text(out: &mut Vec<u8>, s: &str) {
    if s.bytes().all(|b| (0x20..0x7F).contains(&b)) {
        literal(out, s.as_bytes());
    } else {
        out.extend_from_slice(b"<FEFF");
        for u in s.encode_utf16() {
            let _ = write!(out, "{u:04X}");
        }
        out.push(b'>');
    }
}

/// Deflates with zlib framing (what `/FlateDecode` expects), best compression:
/// PDFs are written once and read many times.
pub(crate) fn deflate(data: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::with_capacity(data.len() / 3 + 64), Compression::best());
    // Writing into a Vec cannot fail.
    let _ = enc.write_all(data);
    enc.finish().unwrap_or_default()
}

/// A complete stream object body: `<< dict /Length n /Filter /FlateDecode >> stream ... endstream`.
/// `dict` holds the entries other than Length/Filter, without `<< >>`.
pub(crate) fn stream(dict: &[u8], data: &[u8]) -> Vec<u8> {
    let packed = deflate(data);
    let mut out = Vec::with_capacity(packed.len() + dict.len() + 64);
    out.extend_from_slice(b"<<");
    out.extend_from_slice(dict);
    let _ = write!(out, " /Length {} /Filter /FlateDecode>>\nstream\n", packed.len());
    out.extend_from_slice(&packed);
    out.extend_from_slice(b"\nendstream");
    out
}

/// An indirect reference `n 0 R`.
pub(crate) fn reference(out: &mut Vec<u8>, id: u32) {
    let _ = write!(out, "{id} 0 R");
}

/// The table of indirect objects. Ids are handed out first and filled in
/// later, so objects can refer to each other in any order.
#[derive(Default)]
pub(crate) struct Objects {
    bodies: Vec<Option<Vec<u8>>>,
}

impl Objects {
    /// Reserves a new object id (ids start at 1).
    pub fn reserve(&mut self) -> u32 {
        self.bodies.push(None);
        self.bodies.len() as u32
    }

    pub fn set(&mut self, id: u32, body: Vec<u8>) {
        if let Some(slot) = self.bodies.get_mut(id as usize - 1) {
            *slot = Some(body);
        }
    }

    /// Reserves and fills in one step.
    pub fn add(&mut self, body: Vec<u8>) -> u32 {
        let id = self.reserve();
        self.set(id, body);
        id
    }

    /// Writes the whole file: header, objects, xref table and trailer.
    /// `trailer` holds the trailer entries other than `/Size`.
    pub fn write(&self, w: &mut impl Write, trailer: &[u8]) -> io::Result<()> {
        let mut pos: u64 = 0;
        let put = |w: &mut dyn Write, bytes: &[u8], pos: &mut u64| -> io::Result<()> {
            w.write_all(bytes)?;
            *pos += bytes.len() as u64;
            Ok(())
        };
        // The binary comment tells transfer tools the file is not text.
        put(w, b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n", &mut pos)?;
        let mut offsets = Vec::with_capacity(self.bodies.len());
        for (i, body) in self.bodies.iter().enumerate() {
            offsets.push(pos);
            let body = body.as_deref().unwrap_or(b"null");
            put(w, format!("{} 0 obj\n", i + 1).as_bytes(), &mut pos)?;
            put(w, body, &mut pos)?;
            put(w, b"\nendobj\n", &mut pos)?;
        }
        let xref_at = pos;
        let mut xref = Vec::with_capacity(20 * (offsets.len() + 1) + 32);
        let _ = write!(xref, "xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1);
        for off in &offsets {
            // xref lines are exactly 20 bytes: "nnnnnnnnnn ggggg n" + space + LF
            let _ = writeln!(xref, "{off:010} 00000 n ");
        }
        let _ = write!(xref, "trailer\n<</Size {}", offsets.len() + 1);
        xref.extend_from_slice(trailer);
        let _ = write!(xref, ">>\nstartxref\n{xref_at}\n%%EOF\n");
        put(w, &xref, &mut pos)?;
        w.flush()
    }

    /// All object bodies, for hashing into the file `/ID`.
    pub fn bodies(&self) -> impl Iterator<Item = &[u8]> {
        self.bodies.iter().filter_map(|b| b.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(f: impl FnOnce(&mut Vec<u8>)) -> String {
        let mut v = Vec::new();
        f(&mut v);
        String::from_utf8(v).unwrap()
    }

    #[test]
    fn numbers_are_compact() {
        assert_eq!(s(|o| num(o, 0.0)), "0");
        assert_eq!(s(|o| num(o, -0.0001)), "0");
        assert_eq!(s(|o| num(o, 12.5)), "12.5");
        assert_eq!(s(|o| num(o, -4.56789)), "-4.568");
        assert_eq!(s(|o| num(o, 595.0)), "595");
        assert_eq!(s(|o| num(o, 0.05)), "0.05");
        assert_eq!(s(|o| num(o, f32::NAN)), "0");
    }

    #[test]
    fn names_and_strings_are_escaped() {
        assert_eq!(s(|o| name(o, "A B#")), "/A#20B#23");
        assert_eq!(s(|o| literal(o, b"a(b)\\")), "(a\\(b\\)\\\\)");
        assert_eq!(s(|o| text(o, "Hi")), "(Hi)");
        assert_eq!(s(|o| text(o, "é𝄞")), "<FEFF00E9D834DD1E>");
    }
}
