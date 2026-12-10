//! Guitar Pro 6/7/8 reader (`.gpx`, `.gp`): a port of TuxGuitar's
//! `TuxGuitar-gpx` plugin onto the RustGuitar model.
//!
//! Pipeline: container ([`container`]) -> `score.gpif` XML ([`xml`]) ->
//! loosely typed GPIF document ([`parser`] / [`document`]) -> `Song`
//! ([`convert`]). Each stage tolerates malformed content; only unreadable
//! containers or XML produce a [`GpifError`].

mod container;
mod convert;
mod document;
mod drums;
mod error;
mod parser;
mod writer;
mod xml;

#[cfg(test)]
mod tests;

pub use error::GpifError;
use tg_model::Song;
pub use writer::{write_gp, write_gpif_xml};

/// Read a Guitar Pro 6 `.gpx` file (BCFZ/BCFS container).
pub fn read_gpx(bytes: &[u8]) -> Result<Song, GpifError> {
    read_gpif_bytes(&container::gpx_score(bytes)?)
}

/// Read a Guitar Pro 7/8 `.gp` file (zip with `Content/score.gpif`).
pub fn read_gp(bytes: &[u8]) -> Result<Song, GpifError> {
    read_gpif_bytes(&container::gp_score(bytes)?)
}

/// Sniff the container type (GPX, zip, or bare GPIF XML) and read it.
pub fn read(bytes: &[u8]) -> Result<Song, GpifError> {
    if container::is_gpx(bytes) {
        read_gpx(bytes)
    } else if container::is_zip(bytes) {
        read_gp(bytes)
    } else if looks_like_xml(bytes) {
        read_gpif_bytes(bytes)
    } else {
        Err(GpifError::UnknownFormat)
    }
}

/// Read a bare `score.gpif` document.
pub fn read_gpif_xml(xml: &str) -> Result<Song, GpifError> {
    let root = xml::parse(xml)?;
    if root.name != "GPIF" {
        return Err(GpifError::Xml(format!("root element is <{}>, expected <GPIF>", root.name)));
    }
    Ok(convert::to_song(&parser::parse_document(&root)))
}

fn read_gpif_bytes(bytes: &[u8]) -> Result<Song, GpifError> {
    read_gpif_xml(&String::from_utf8_lossy(bytes))
}

fn looks_like_xml(bytes: &[u8]) -> bool {
    let b = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    b.iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'<')
}
