//! Errors. Font loading is the only fallible input: drawing never fails, and
//! writing fails only when the output `Write` does.

use std::fmt;

/// Why a font could not be loaded or embedded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontError {
    /// The bytes are not a font that skrifa/read-fonts can parse (or the
    /// collection index does not exist).
    Parse(String),
    /// A table needed for text layout is missing or broken.
    MissingTable(&'static str),
    /// The font has neither TrueType (`glyf`) nor CFF outlines, so its glyphs
    /// cannot be drawn as vectors.
    NoOutlines,
    /// A table needed to build the embedded subset is truncated or malformed.
    Malformed(&'static str),
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FontError::Parse(e) => write!(f, "not a usable font: {e}"),
            FontError::MissingTable(t) => write!(f, "font has no usable '{t}' table"),
            FontError::NoOutlines => f.write_str("font has no vector outlines (glyf or CFF)"),
            FontError::Malformed(t) => write!(f, "font table '{t}' is malformed"),
        }
    }
}

impl std::error::Error for FontError {}
