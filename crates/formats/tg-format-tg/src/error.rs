//! Error type of the `.tg` reader and writer.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum TgError {
    /// The bytes are not a zip archive, or the archive is corrupt.
    #[error("not a valid zip archive: {0}")]
    Zip(String),
    /// The archive does not contain exactly `version.txt` and `content.xml`.
    #[error("unsupported archive content: {0}")]
    ArchiveContent(String),
    /// `version.txt` is missing or not a TuxGuitar version line.
    #[error("not a TuxGuitar file (invalid version.txt)")]
    InvalidVersion,
    /// A binary TuxGuitar 1.x file (only the 2.x zip+xml format is supported).
    #[error("legacy binary TuxGuitar format ({0}) is not supported")]
    LegacyFormat(String),
    /// The file was written by a newer, incompatible TuxGuitar version.
    #[error("file format version {major}.{minor} is newer than the supported 2.x")]
    NewerMajorVersion { major: u32, minor: u32 },
    /// The file declares an older 2.0-incompatible version (e.g. 1.x inside a zip).
    #[error("file format version {major}.{minor} is not supported")]
    UnsupportedVersion { major: u32, minor: u32 },
    /// An archive entry or the document is larger than the safety limits.
    #[error("{0} exceeds the size limit")]
    TooLarge(&'static str),
    /// `content.xml` is not well-formed XML (or uses a forbidden DOCTYPE).
    #[error("invalid XML: {0}")]
    Xml(String),
    /// Well-formed XML that does not describe a TuxGuitar song.
    #[error("invalid TuxGuitar content: {0}")]
    Content(String),
}

impl From<zip::result::ZipError> for TgError {
    fn from(e: zip::result::ZipError) -> Self {
        TgError::Zip(e.to_string())
    }
}
