//! Error type of the GPIF reader.

/// Everything that can make a Guitar Pro 6/7/8 file unreadable.
///
/// Malformed *content* inside a readable score (dangling ids, odd values)
/// never produces an error: it is skipped or replaced by a sensible default.
#[derive(Debug, thiserror::Error)]
pub enum GpifError {
    #[error("not a Guitar Pro 6/7/8 file")]
    UnknownFormat,
    #[error("corrupt GPX container: {0}")]
    Container(&'static str),
    #[error("corrupt GP zip container: {0}")]
    Zip(String),
    #[error("score.gpif not found in container")]
    MissingScore,
    #[error("decompressed data exceeds the {limit} byte limit")]
    TooLarge { limit: usize },
    #[error("invalid GPIF XML: {0}")]
    Xml(String),
}
