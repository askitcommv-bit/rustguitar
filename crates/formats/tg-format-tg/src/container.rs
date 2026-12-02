//! The zip container: `version.txt` + `content.xml` (TuxGuitar `TGStream`).

use std::io::{Cursor, Read, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::TgError;

pub(crate) const VERSION_FILE_NAME: &str = "version.txt";
pub(crate) const CONTENT_FILE_NAME: &str = "content.xml";
const VERSION_PREFIX: &str = "TuxGuitar_file_format";

/// Version this crate reads and writes.
pub const FORMAT_MAJOR: u32 = 2;
pub const FORMAT_MINOR: u32 = 0;

/// Safety limits (decompressed sizes).
const MAX_VERSION_BYTES: u64 = 1024;
pub(crate) const MAX_CONTENT_BYTES: u64 = 64 * 1024 * 1024;

/// A `major.minor.revision` file format version read from `version.txt`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FormatVersion {
    pub major: u32,
    pub minor: u32,
    pub revision: u32,
}

/// Parse the first line of `version.txt`: `TuxGuitar_file_format <major>.<minor>[.<revision>]`.
pub(crate) fn parse_version(bytes: &[u8]) -> Option<FormatVersion> {
    let text = std::str::from_utf8(bytes).ok()?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let line = text.lines().next()?;
    let mut parts = line.split(' ');
    let (prefix, version) = (parts.next()?, parts.next()?);
    if prefix != VERSION_PREFIX || parts.next().is_some() {
        return None;
    }
    let nums: Vec<&str> = version.split('.').collect();
    if !(2..=3).contains(&nums.len()) {
        return None;
    }
    let num = |s: &str| s.parse::<u32>().ok();
    Some(FormatVersion { major: num(nums[0])?, minor: num(nums[1])?, revision: if nums.len() == 3 { num(nums[2])? } else { 0 } })
}

/// Binary TuxGuitar 1.x files start with a length-prefixed
/// "TuxGuitar File Format - 1.x" string.
pub(crate) fn legacy_header(bytes: &[u8]) -> Option<String> {
    const NAME: &[u8] = b"TuxGuitar File Format";
    let len = *bytes.first()? as usize;
    let header = bytes.get(1..1 + len)?;
    header.starts_with(NAME).then(|| String::from_utf8_lossy(header).into_owned())
}

fn open(bytes: &[u8]) -> Result<ZipArchive<Cursor<&[u8]>>, TgError> {
    Ok(ZipArchive::new(Cursor::new(bytes))?)
}

fn read_entry(archive: &mut ZipArchive<Cursor<&[u8]>>, name: &'static str, limit: u64) -> Result<Vec<u8>, TgError> {
    let entry = archive.by_name(name).map_err(|_| TgError::ArchiveContent(format!("missing {name}")))?;
    if entry.size() > limit {
        return Err(TgError::TooLarge(name));
    }
    let mut out = Vec::with_capacity(entry.size() as usize);
    // Never trust the declared size: bound the actual decompressed stream.
    entry.take(limit + 1).read_to_end(&mut out).map_err(|e| TgError::Zip(e.to_string()))?;
    if out.len() as u64 > limit {
        return Err(TgError::TooLarge(name));
    }
    Ok(out)
}

/// Read only `version.txt` (format detection).
pub(crate) fn read_version(bytes: &[u8]) -> Result<FormatVersion, TgError> {
    let mut archive = open(bytes)?;
    let raw = read_entry(&mut archive, VERSION_FILE_NAME, MAX_VERSION_BYTES)?;
    parse_version(&raw).ok_or(TgError::InvalidVersion)
}

/// Unpack and validate the archive; returns the checked version and the XML bytes.
/// Like TuxGuitar, the archive must contain exactly the two expected entries.
pub(crate) fn unpack(bytes: &[u8]) -> Result<(FormatVersion, Vec<u8>), TgError> {
    let mut archive = open(bytes)?;
    if archive.len() != 2 {
        return Err(TgError::ArchiveContent(format!("expected 2 entries, found {}", archive.len())));
    }
    let raw = read_entry(&mut archive, VERSION_FILE_NAME, MAX_VERSION_BYTES)?;
    let version = parse_version(&raw).ok_or(TgError::InvalidVersion)?;
    if version.major < FORMAT_MAJOR {
        return Err(TgError::UnsupportedVersion { major: version.major, minor: version.minor });
    }
    if version.major > FORMAT_MAJOR {
        return Err(TgError::NewerMajorVersion { major: version.major, minor: version.minor });
    }
    let content = read_entry(&mut archive, CONTENT_FILE_NAME, MAX_CONTENT_BYTES)?;
    Ok((version, content))
}

/// Pack the XML document into a `.tg` archive.
pub(crate) fn pack(content_xml: &str) -> Result<Vec<u8>, TgError> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let io = |e: std::io::Error| TgError::Zip(e.to_string());
    zip.start_file(VERSION_FILE_NAME, options)?;
    zip.write_all(format!("{VERSION_PREFIX} {FORMAT_MAJOR}.{FORMAT_MINOR}").as_bytes()).map_err(io)?;
    zip.start_file(CONTENT_FILE_NAME, options)?;
    zip.write_all(content_xml.as_bytes()).map_err(io)?;
    Ok(zip.finish()?.into_inner())
}
