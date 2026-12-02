//! What a downloaded file must hash to, and a streaming verifier that hashes it while it is
//! written (so a 200 MB SoundFont is never read twice).

use crate::sha1::Sha1;
use crate::sha256::Sha256;
use std::fmt;

/// An expected digest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checksum {
    /// SHA-256 of the file: what we pin, and what Musical Artifacts publishes.
    Sha256([u8; 32]),
    /// Git's blob hash, `sha1("blob <len>\0" + file)`: what GitHub publishes for repository files.
    GitBlobSha1([u8; 20]),
}

impl Checksum {
    pub fn parse_sha256(hex: &str) -> Option<Checksum> {
        parse_hex::<32>(hex).map(Checksum::Sha256)
    }

    pub fn parse_git_blob(hex: &str) -> Option<Checksum> {
        parse_hex::<20>(hex).map(Checksum::GitBlobSha1)
    }

    /// Parses the `Display` form (`sha256:<hex>` or `git-sha1:<hex>`).
    pub fn parse(s: &str) -> Option<Checksum> {
        let (kind, hex) = s.trim().split_once(':')?;
        match kind {
            "sha256" => Self::parse_sha256(hex),
            "git-sha1" => Self::parse_git_blob(hex),
            _ => None,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Checksum::Sha256(_) => "SHA-256",
            Checksum::GitBlobSha1(_) => "git SHA-1",
        }
    }

    /// The first 12 hex digits, for messages.
    pub fn short(&self) -> String {
        let hex = self.hex();
        hex[..12.min(hex.len())].to_string()
    }

    pub fn hex(&self) -> String {
        let bytes: &[u8] = match self {
            Checksum::Sha256(d) => d,
            Checksum::GitBlobSha1(d) => d,
        };
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// A hasher that produces this kind of digest for a file of `len` bytes.
    pub fn verifier(&self, len: u64) -> Verifier {
        match self {
            Checksum::Sha256(_) => Verifier::Sha256(Sha256::new()),
            Checksum::GitBlobSha1(_) => Verifier::GitBlob(Sha1::git_blob(len)),
        }
    }
}

impl fmt::Display for Checksum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self {
            Checksum::Sha256(_) => "sha256",
            Checksum::GitBlobSha1(_) => "git-sha1",
        };
        write!(f, "{kind}:{}", self.hex())
    }
}

/// Hashes a file chunk by chunk; [`Verifier::finish`] gives the digest of the same kind.
pub enum Verifier {
    Sha256(Sha256),
    GitBlob(Sha1),
}

impl Verifier {
    pub fn update(&mut self, data: &[u8]) {
        match self {
            Verifier::Sha256(h) => h.update(data),
            Verifier::GitBlob(h) => h.update(data),
        }
    }

    pub fn finish(self) -> Checksum {
        match self {
            Verifier::Sha256(h) => Checksum::Sha256(h.finish()),
            Verifier::GitBlob(h) => Checksum::GitBlobSha1(h.finish()),
        }
    }
}

/// Checks a whole in-memory buffer (tests and small files).
pub fn matches(expected: &Checksum, data: &[u8]) -> bool {
    let mut v = expected.verifier(data.len() as u64);
    v.update(data);
    v.finish() == *expected
}

fn parse_hex<const N: usize>(hex: &str) -> Option<[u8; N]> {
    let hex = hex.trim();
    if hex.len() != N * 2 || !hex.is_ascii() {
        return None;
    }
    let mut out = [0u8; N];
    for (i, pair) in hex.as_bytes().chunks(2).enumerate() {
        out[i] = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// True when `head` starts like a SoundFont 2 file: a RIFF container of form `sfbk`.
/// Catches HTML error pages and bot-check pages before a long download is wasted.
pub fn looks_like_sf2(head: &[u8]) -> bool {
    head.len() >= 12 && &head[0..4] == b"RIFF" && head[8..12].eq_ignore_ascii_case(b"sfbk")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn parses_and_prints() {
        let c = Checksum::parse_sha256(ABC_SHA256).unwrap();
        assert_eq!(c.to_string(), format!("sha256:{ABC_SHA256}"));
        assert_eq!(Checksum::parse(&c.to_string()), Some(c));
        assert_eq!(c.short(), "ba7816bf8f01");
        assert_eq!(Checksum::parse_sha256(&ABC_SHA256.to_uppercase()), Some(c));
        let g = Checksum::parse_git_blob("ce013625030ba8dba906f756967f9e9ca394464a").unwrap();
        assert_eq!(Checksum::parse(&g.to_string()), Some(g));
        // wrong length, non-hex, wrong kind
        assert_eq!(Checksum::parse_sha256(&ABC_SHA256[1..]), None);
        assert_eq!(Checksum::parse_sha256(&"zz".repeat(32)), None);
        assert_eq!(Checksum::parse_sha256("é".repeat(32).as_str()), None);
        assert_eq!(Checksum::parse("md5:00"), None);
        assert_eq!(Checksum::parse(ABC_SHA256), None);
    }

    #[test]
    fn verifies_and_refuses_mismatches() {
        let sha = Checksum::parse_sha256(ABC_SHA256).unwrap();
        assert!(matches(&sha, b"abc"));
        assert!(!matches(&sha, b"abd"));
        assert!(!matches(&sha, b"abc "));
        let blob = Checksum::parse_git_blob("ce013625030ba8dba906f756967f9e9ca394464a").unwrap();
        assert!(matches(&blob, b"hello\n"));
        assert!(!matches(&blob, b"hello"));
        // chunked == whole
        let mut v = sha.verifier(3);
        for b in b"abc" {
            v.update(&[*b]);
        }
        assert_eq!(v.finish(), sha);
    }

    #[test]
    fn recognises_soundfont_headers() {
        assert!(looks_like_sf2(b"RIFF\x9c\x27\xed\x01sfbkLIST"));
        assert!(!looks_like_sf2(b"<!DOCTYPE html><html>"));
        assert!(!looks_like_sf2(b"RIFF\0\0\0\0WAVEfmt "));
        assert!(!looks_like_sf2(b"RIFF"));
    }
}
