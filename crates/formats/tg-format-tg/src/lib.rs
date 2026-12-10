//! TuxGuitar native file format (`.tg`, versions 1.0–1.5 binary and 2.x zip+XML).
//!
//! A `.tg` 2.x file is a zip archive with exactly two entries:
//! `version.txt` (`TuxGuitar_file_format 2.0`) and `content.xml`.
//! Legacy TuxGuitar 1.0–1.5 files are big-endian binary streams with a
//! UTF-16BE version header (`"TuxGuitar File Format - 1.x"`); those are read
//! directly and saved as 2.0.
//!
//! Time positions: the XML `preciseStart` uses the model's tick unit, but
//! TuxGuitar's first measure starts one quarter note in, whereas the model
//! starts at 0. The reader subtracts [`tg_model::QUARTER`] and the writer
//! adds it back.

mod container;
mod dom;
mod error;
mod legacy;
mod reader;
mod tags;
mod writer;

pub use container::{FORMAT_MAJOR, FORMAT_MINOR, FormatVersion};
pub use error::TgError;

use tg_model::Song;

/// Read a `.tg` file (1.0–1.5 binary or 2.x zip+XML). Files with a newer 2.x
/// minor version are accepted (unknown elements are ignored); use
/// [`file_version`] to warn about them.
pub fn read(bytes: &[u8]) -> Result<Song, TgError> {
    if legacy::is_supported_legacy(bytes) {
        return legacy::read_legacy(bytes);
    }
    if let Some((header, _)) = legacy::probe_utf16_header(bytes) {
        return Err(TgError::LegacyFormat(header));
    }
    if let Some(header) = container::legacy_header(bytes) {
        return Err(TgError::LegacyFormat(header));
    }
    let (_version, content) = container::unpack(bytes)?;
    let xml = std::str::from_utf8(&content).map_err(|e| TgError::Xml(format!("content.xml is not UTF-8: {e}")))?;
    read_xml(xml)
}

/// Write a `.tg` 2.0 file.
pub fn write(song: &Song) -> Result<Vec<u8>, TgError> {
    container::pack(&write_xml(song))
}

/// True if the bytes look like a TuxGuitar file (2.x zip with a valid
/// `version.txt` of major version 2, or a supported 1.0–1.5 binary stream).
pub fn is_tg(bytes: &[u8]) -> bool {
    legacy::is_supported_legacy(bytes) || (bytes.starts_with(b"PK") && file_version(bytes).is_some_and(|v| v.major == FORMAT_MAJOR))
}

/// The format version declared in `version.txt`, if readable.
pub fn file_version(bytes: &[u8]) -> Option<FormatVersion> {
    container::read_version(bytes).ok()
}

/// Read a bare `content.xml` document (TuxGuitar `readContent`).
pub fn read_xml(xml: &str) -> Result<Song, TgError> {
    if xml.len() as u64 > container::MAX_CONTENT_BYTES {
        return Err(TgError::TooLarge("content.xml"));
    }
    let xml = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    reader::read_document(&dom::parse(xml)?)
}

/// Write a bare `content.xml` document (TuxGuitar `writeContent`).
pub fn write_xml(song: &Song) -> String {
    writer::write_document(song)
}
