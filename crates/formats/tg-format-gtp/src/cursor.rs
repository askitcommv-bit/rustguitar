//! Bounds-checked little-endian byte cursor with the Guitar Pro string
//! encodings.
//!
//! TuxGuitar read through `InputStream.read(byte[])` and ignored short
//! reads, so a truncated file silently produced zeros (or garbage from a
//! reused buffer), and length prefixes were trusted: a corrupt 2 GB string
//! length allocated 2 GB before failing. Here every read is checked against
//! the remaining input and every length is validated before anything is
//! allocated.

use crate::cp1252;
use crate::error::{GtpError, Result};

/// Upper bound for any single integer-prefixed string (lyrics are the
/// longest legitimate strings and stay far below this).
const MAX_STRING_LEN: usize = 1 << 20;

pub struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Cursor { data, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    pub fn invalid(&self, reason: impl Into<String>) -> GtpError {
        GtpError::Invalid { offset: self.pos, reason: reason.into() }
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.remaining() {
            return Err(GtpError::UnexpectedEof { offset: self.pos, needed: n - self.remaining() });
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    pub fn skip(&mut self, n: usize) -> Result<()> {
        self.take(n).map(|_| ())
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub fn i8(&mut self) -> Result<i8> {
        Ok(self.u8()? as i8)
    }

    pub fn i32(&mut self) -> Result<i32> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Read an `i32` element count and validate it: it must be
    /// non-negative, at most `max`, and the remaining input must be able to
    /// hold `count * min_item_size` bytes. This bounds every allocation by
    /// the input size.
    pub fn count(&mut self, max: usize, min_item_size: usize, what: &str) -> Result<usize> {
        let at = self.pos;
        let n = self.i32()?;
        self.check_count(n as i64, max, min_item_size, what).map_err(|e| match e {
            GtpError::Invalid { reason, .. } => GtpError::Invalid { offset: at, reason },
            other => other,
        })
    }

    /// Validate an already-read count (see [`Cursor::count`]).
    pub fn check_count(&self, n: i64, max: usize, min_item_size: usize, what: &str) -> Result<usize> {
        if n < 0 {
            return Err(self.invalid(format!("negative {what} count {n}")));
        }
        let n = n as usize;
        if n > max {
            return Err(self.invalid(format!("{what} count {n} exceeds limit {max}")));
        }
        if n.saturating_mul(min_item_size) > self.remaining() {
            return Err(GtpError::UnexpectedEof { offset: self.pos, needed: n.saturating_mul(min_item_size) - self.remaining() });
        }
        Ok(n)
    }

    /// TuxGuitar's `readString(size, len)`: reserve `size` bytes (or `len`
    /// when `size <= 0`) and keep the first `len` of them.
    fn string_sized(&mut self, size: i32, len: i32) -> Result<String> {
        let reserve = if size > 0 { size } else { len };
        if reserve < 0 {
            return Err(self.invalid(format!("negative string length {reserve}")));
        }
        let reserve = reserve as usize;
        if reserve > MAX_STRING_LEN {
            return Err(self.invalid(format!("string length {reserve} exceeds limit")));
        }
        let bytes = self.take(reserve)?;
        let keep = if len >= 0 && (len as usize) <= reserve { len as usize } else { reserve };
        Ok(cp1252::decode(&bytes[..keep]))
    }

    /// Byte length followed by a fixed-size `size` field (`size == 0`: the
    /// field is exactly as long as the length byte says).
    pub fn string_byte(&mut self, size: i32) -> Result<String> {
        let len = self.u8()? as i32;
        self.string_sized(size, len)
    }

    /// `i32` field size (including the length byte) followed by a
    /// [`Cursor::string_byte`].
    pub fn string_byte_size_of_int(&mut self) -> Result<String> {
        let size = self.i32()?;
        self.string_byte(size.saturating_sub(1))
    }

    /// `i32` length followed by that many bytes.
    pub fn string_int(&mut self) -> Result<String> {
        let len = self.i32()?;
        self.string_sized(len, len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncated_reads_fail() {
        let mut c = Cursor::new(&[1, 2, 3]);
        assert!(c.i32().is_err());
        let mut c = Cursor::new(&[0xff, 0xff, 0xff, 0x7f]);
        assert!(c.string_int().is_err());
    }

    #[test]
    fn counts_are_bounded() {
        let mut c = Cursor::new(&[0x00, 0x00, 0x01, 0x00]);
        assert!(c.count(1_000_000, 1, "x").is_err());
        let mut c = Cursor::new(&[0xff, 0xff, 0xff, 0xff]);
        assert!(c.count(10, 1, "x").is_err());
    }

    #[test]
    fn fixed_size_strings() {
        let mut c = Cursor::new(&[2, b'h', b'i', 0, 0, 9]);
        assert_eq!(c.string_byte(4).unwrap(), "hi");
        assert_eq!(c.u8().unwrap(), 9);
    }
}
