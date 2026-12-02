//! Error type shared by the reader and the writer.

/// Everything that can go wrong while reading or writing a Guitar Pro file.
///
/// The reader never panics on malformed input; every problem surfaces as one
/// of these variants.
#[derive(Debug, thiserror::Error)]
pub enum GtpError {
    /// The file does not start with a Guitar Pro 3/4/5 version string.
    /// Carries the version text found (empty when none could be read).
    #[error("unsupported or unrecognised Guitar Pro version {0:?}")]
    UnsupportedVersion(String),

    /// The data ended before a complete song could be read.
    #[error("unexpected end of file at byte {offset} (needed {needed} more bytes)")]
    UnexpectedEof { offset: usize, needed: usize },

    /// A value that cannot be valid (negative length, absurd count, ...).
    #[error("invalid Guitar Pro data at byte {offset}: {reason}")]
    Invalid { offset: usize, reason: String },

    /// The song cannot be represented in the target format.
    #[error("cannot write Guitar Pro file: {0}")]
    Unwritable(String),
}

pub type Result<T> = std::result::Result<T, GtpError>;
