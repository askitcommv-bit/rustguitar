//! Windows-1252 text codec.
//!
//! Guitar Pro 3/4/5 store text as single-byte Windows-1252 (a superset of
//! Latin-1 in 0x80..=0x9F). TuxGuitar decoded these bytes as UTF-8 by
//! default, which turned every accented title or lyric into U+FFFD
//! replacement characters. Here they are decoded with the real table.
//!
//! The five bytes that are unassigned in Windows-1252 (0x81, 0x8D, 0x8F,
//! 0x90, 0x9D) map to the C1 control code points of the same value (as the
//! WHATWG encoding standard does), so decoding followed by encoding is
//! lossless for every byte string.

/// Code points for 0x80..=0x9F.
const HIGH: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}',
    '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}', '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}',
    '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

pub fn decode(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9F => HIGH[(b - 0x80) as usize],
            _ => b as char,
        })
        .collect()
}

/// Encode one character, `None` when it has no Windows-1252 representation.
pub fn encode_char(c: char) -> Option<u8> {
    let cp = c as u32;
    if cp < 0x80 || (0xA0..=0xFF).contains(&cp) {
        return Some(cp as u8);
    }
    HIGH.iter().position(|&h| h == c).map(|i| 0x80 + i as u8)
}

/// Encode a string; characters outside Windows-1252 become `?`.
pub fn encode(s: &str) -> Vec<u8> {
    s.chars().map(|c| encode_char(c).unwrap_or(b'?')).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_round_trips() {
        let all: Vec<u8> = (0..=255u8).collect();
        assert_eq!(encode(&decode(&all)), all);
    }

    #[test]
    fn decodes_specials() {
        assert_eq!(decode(&[0x80, b'a', 0xE9, 0x99]), "\u{20AC}a\u{e9}\u{2122}");
        assert_eq!(encode("caf\u{e9} \u{2013} \u{4e2d}"), b"caf\xe9 \x96 ?");
    }
}
