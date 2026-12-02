//! File containers that wrap `score.gpif`.
//!
//! * Guitar Pro 6 (`.gpx`): a `BCFZ` bit-packed LZ77 stream that inflates to
//!   a `BCFS` sector file system, or a bare `BCFS` image.
//! * Guitar Pro 7/8 (`.gp`): a zip archive with `Content/score.gpif`.
//!
//! Port of TuxGuitar's `v6/GPXFileSystem`, `v6/GPXByteBuffer` and
//! `v7/GPXFileSystem`, with every read bounds-checked. Fixes vs TuxGuitar:
//! * The BCFZ loop compared the *compressed* read offset with the expected
//!   *decompressed* length; it now stops once the output reaches that length.
//! * A back-reference before the start of the output threw
//!   `ArrayIndexOutOfBounds`; it is now a [`GpifError::Container`].
//! * Reading a BCFS file entry overwrote the sector scan offset with the
//!   file's last data block, so scanning could skip entries or loop forever
//!   when data blocks precede their entry. The scan offset is now independent.
//! * Entry names and block lists past the end of the image crashed; the block
//!   chain is now bounded by the image size and the declared file size.
//! * Nested BCFZ-in-BCFZ recursion is rejected instead of recursing.

use std::io::{Cursor, Read};

use crate::error::GpifError;

/// Upper bound for any decompressed or extracted payload.
pub const MAX_DECOMPRESSED: usize = 256 * 1024 * 1024;

const MAGIC_BCFS: &[u8; 4] = b"BCFS";
const MAGIC_BCFZ: &[u8; 4] = b"BCFZ";
const ZIP_MAGIC: &[u8; 4] = b"PK\x03\x04";
const SECTOR: usize = 0x1000;
const ENTRY_FILE: u32 = 2;
const ENTRY_NAME: usize = 0x04;
const ENTRY_NAME_LEN: usize = 127;
const ENTRY_SIZE: usize = 0x8C;
const ENTRY_BLOCKS: usize = 0x94;

pub const SCORE_FILE: &str = "score.gpif";
pub const GP7_SCORE_PATH: &str = "Content/score.gpif";

pub fn is_gpx(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC_BCFS) || bytes.starts_with(MAGIC_BCFZ)
}

pub fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(ZIP_MAGIC)
}

/// One file stored in a BCFS image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpxFile {
    pub name: String,
    pub contents: Vec<u8>,
}

/// List the files of a `.gpx` container (BCFZ or BCFS).
pub fn gpx_files(bytes: &[u8]) -> Result<Vec<GpxFile>, GpifError> {
    if let Some(body) = bytes.strip_prefix(MAGIC_BCFS) {
        Ok(parse_bcfs(body))
    } else if let Some(body) = bytes.strip_prefix(MAGIC_BCFZ) {
        let inflated = decompress_bcfz(body)?;
        match inflated.strip_prefix(MAGIC_BCFS) {
            Some(fs) => Ok(parse_bcfs(fs)),
            None => Err(GpifError::Container("BCFZ payload is not a BCFS image")),
        }
    } else {
        Err(GpifError::UnknownFormat)
    }
}

/// Extract `score.gpif` from a `.gpx` container.
pub fn gpx_score(bytes: &[u8]) -> Result<Vec<u8>, GpifError> {
    gpx_files(bytes)?.into_iter().find(|f| f.name == SCORE_FILE).map(|f| f.contents).ok_or(GpifError::MissingScore)
}

/// Extract `Content/score.gpif` from a `.gp` zip archive.
pub fn gp_score(bytes: &[u8]) -> Result<Vec<u8>, GpifError> {
    let zip_err = |e: zip::result::ZipError| GpifError::Zip(e.to_string());
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(zip_err)?;
    let index = archive
        .index_for_name(GP7_SCORE_PATH)
        .or_else(|| {
            // Be lenient about case / folder name of hand-made archives.
            (0..archive.len())
                .find(|&i| archive.name_for_index(i).and_then(Result::ok).is_some_and(|n| n.to_ascii_lowercase().ends_with(SCORE_FILE)))
        })
        .ok_or(GpifError::MissingScore)?;
    let file = archive.by_index(index).map_err(zip_err)?;
    if file.size() > MAX_DECOMPRESSED as u64 {
        return Err(GpifError::TooLarge { limit: MAX_DECOMPRESSED });
    }
    let mut out = Vec::new();
    file.take(MAX_DECOMPRESSED as u64 + 1).read_to_end(&mut out).map_err(|e| GpifError::Zip(e.to_string()))?;
    if out.len() > MAX_DECOMPRESSED {
        return Err(GpifError::TooLarge { limit: MAX_DECOMPRESSED });
    }
    Ok(out)
}

/// MSB-first bit reader over a byte slice (TuxGuitar `GPXByteBuffer`).
/// Returns `None` at end of input instead of TuxGuitar's `-1` bits, which
/// silently corrupted the decoded value.
struct BitReader<'a> {
    data: &'a [u8],
    bit: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        BitReader { data, bit: 0 }
    }

    fn read_bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.bit / 8)?;
        let shift = 7 - (self.bit % 8);
        self.bit += 1;
        Some(((byte >> shift) & 1) as u32)
    }

    /// `count` bits, first bit read is the most significant.
    fn read_bits(&mut self, count: u32) -> Option<u32> {
        let mut v = 0;
        for i in (0..count).rev() {
            v |= self.read_bit()? << i;
        }
        Some(v)
    }

    /// `count` bits, first bit read is the least significant.
    fn read_bits_reversed(&mut self, count: u32) -> Option<u32> {
        let mut v = 0;
        for i in 0..count {
            v |= self.read_bit()? << i;
        }
        Some(v)
    }
}

/// Inflate a BCFZ body (everything after the `BCFZ` magic).
pub fn decompress_bcfz(body: &[u8]) -> Result<Vec<u8>, GpifError> {
    let header: [u8; 4] = body.get(..4).and_then(|h| h.try_into().ok()).ok_or(GpifError::Container("truncated BCFZ header"))?;
    let expected = u32::from_le_bytes(header) as usize;
    if expected > MAX_DECOMPRESSED {
        return Err(GpifError::TooLarge { limit: MAX_DECOMPRESSED });
    }
    // Don't trust the header for the allocation size.
    let mut out: Vec<u8> = Vec::with_capacity(expected.min(body.len().saturating_mul(8)));
    let mut src = BitReader::new(&body[4..]);
    // End of input mid-token simply stops decoding (like alphaTab); the
    // BCFS layer then decides whether enough data survived.
    'decode: while out.len() < expected {
        let Some(flag) = src.read_bit() else { break };
        if flag == 1 {
            let Some(word) = src.read_bits(4) else { break };
            let Some(offset) = src.read_bits_reversed(word) else { break };
            let Some(size) = src.read_bits_reversed(word) else { break };
            let (offset, size) = (offset as usize, size as usize);
            if offset > out.len() {
                return Err(GpifError::Container("BCFZ back-reference before start of data"));
            }
            let from = out.len() - offset;
            out.extend_from_within(from..from + size.min(offset));
        } else {
            let Some(size) = src.read_bits_reversed(2) else { break };
            for _ in 0..size {
                let Some(b) = src.read_bits(8) else { break 'decode };
                out.push(b as u8);
            }
        }
    }
    out.truncate(expected);
    Ok(out)
}

fn read_u32(data: &[u8], at: usize) -> Option<u32> {
    let b = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_name(data: &[u8], at: usize) -> String {
    let end = at.saturating_add(ENTRY_NAME_LEN).min(data.len());
    let raw = data.get(at..end).unwrap_or(&[]);
    // Latin-1, NUL terminated (same as TuxGuitar's byte -> char cast).
    raw.iter().take_while(|&&b| b != 0).map(|&b| b as char).collect()
}

/// Parse a BCFS image (everything after the `BCFS` magic). Broken entries
/// are skipped; Sector 0 is the header and never holds an entry.
pub fn parse_bcfs(data: &[u8]) -> Vec<GpxFile> {
    let mut files = Vec::new();
    let max_blocks = data.len() / SECTOR + 1;
    let mut entry = SECTOR;
    while entry + 4 <= data.len() {
        if read_u32(data, entry) == Some(ENTRY_FILE)
            && let Some(file) = read_bcfs_entry(data, entry, max_blocks)
        {
            files.push(file);
        }
        entry += SECTOR;
    }
    files
}

fn read_bcfs_entry(data: &[u8], entry: usize, max_blocks: usize) -> Option<GpxFile> {
    let name = read_name(data, entry + ENTRY_NAME);
    let size = read_u32(data, entry + ENTRY_SIZE)? as usize;
    if size > MAX_DECOMPRESSED {
        return None;
    }
    let mut contents = Vec::with_capacity(size.min(data.len()));
    let mut slot = entry + ENTRY_BLOCKS;
    for _ in 0..max_blocks {
        if contents.len() >= size {
            break;
        }
        let block = read_u32(data, slot)? as usize;
        if block == 0 {
            break;
        }
        slot += 4;
        let start = block.checked_mul(SECTOR)?;
        if start >= data.len() {
            return None; // points outside the image: truncated or corrupt
        }
        let end = (start + SECTOR).min(data.len());
        contents.extend_from_slice(&data[start..end]);
        // A short final sector is zero-padded, as TuxGuitar did.
        contents.resize(contents.len() + (SECTOR - (end - start)), 0);
    }
    if contents.len() < size {
        return None;
    }
    contents.truncate(size);
    Some(GpxFile { name, contents })
}
