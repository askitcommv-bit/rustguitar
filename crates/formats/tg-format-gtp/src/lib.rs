//! Guitar Pro 3/4/5 (`.gp3` `.gp4` `.gp5`) reader and GP5 writer for the
//! RustGuitar song model, ported from TuxGuitar's `TuxGuitar-gtp` plugin.
//!
//! * [`read`] detects GP3, GP4 (4.00, 4.06, L4.06) and GP5 (5.00, 5.10)
//!   from the version header and returns a normalised [`tg_model::Song`].
//!   GP1/GP2 files are recognised but rejected as unsupported.
//! * [`write_gp5`] writes a GP 5.00 file.
//!
//! Module layout: `cursor` (bounds-checked input), `cp1252` (text
//! codec), `codec` (value conversions shared by both directions),
//! `reader` (one parser for all three generations, branching only where
//! the layout differs) and `writer` (GP5 output and channel routing).
//!
//! The reader never panics: malformed or truncated input yields a
//! [`GtpError`], and every length or count is validated against sanity
//! limits and the remaining input before anything is allocated.

mod codec;
mod cp1252;
mod cursor;
mod error;
mod reader;
mod version;
mod writer;

pub use error::GtpError;
pub use version::GtpVersion;

/// Read a Guitar Pro 3, 4 or 5 file.
pub fn read(bytes: &[u8]) -> Result<tg_model::Song, GtpError> {
    reader::read_song(bytes)
}

/// Write a song as a Guitar Pro 5.00 file.
pub fn write_gp5(song: &tg_model::Song) -> Result<Vec<u8>, GtpError> {
    writer::write_gp5(song)
}

/// Identify the Guitar Pro version of a file from its header, `None` when
/// it is not a GP3/4/5 file this crate can read.
pub fn detect(bytes: &[u8]) -> Option<GtpVersion> {
    version::read_version(&mut cursor::Cursor::new(bytes)).ok()
}
