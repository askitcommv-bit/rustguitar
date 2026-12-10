//! Open and save songs in every supported format.
//!
//! Formats are detected from the file *content* first and the extension
//! second, so a mis-named file still opens (TuxGuitar trusted the extension
//! and failed with an unhelpful error on e.g. a `.gp5` that was really GP4).

pub mod ascii;
pub mod lilypond;

use std::path::Path;
use tg_model::Song;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    TuxGuitar,
    Gp3To5,
    Gpx,
    Gp7,
    Midi,
    /// Power Tab 1.7 (`.ptb`).
    PowerTab,
    /// TablEdit v2/v3 (`.tef`).
    TablEdit,
    /// MusicXML, uncompressed or a `.mxl` zip.
    MusicXml,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::TuxGuitar => "TuxGuitar (.tg)",
            Format::Gp3To5 => "Guitar Pro 3-5 (.gp3 .gp4 .gp5)",
            Format::Gpx => "Guitar Pro 6 (.gpx)",
            Format::Gp7 => "Guitar Pro 7/8 (.gp)",
            Format::Midi => "MIDI (.mid)",
            Format::PowerTab => "Power Tab 1.7 (.ptb)",
            Format::TablEdit => "TablEdit (.tef)",
            Format::MusicXml => "MusicXML (.musicxml .mxl)",
        }
    }
}

/// Extensions accepted by the open dialog.
pub const OPEN_EXTENSIONS: &[&str] = &["tg", "gp", "gpx", "gp5", "gp4", "gp3", "mid", "midi", "ptb", "tef", "musicxml", "mxl"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveFormat {
    TuxGuitar,
    Gp5,
    Gp7,
    Midi,
    /// Export only: opening a MusicXML file uses [`Format::MusicXml`].
    MusicXml,
    /// Plain-text ASCII tablature export.
    Ascii,
    /// LilyPond score export.
    LilyPond,
}

impl SaveFormat {
    pub fn extension(self) -> &'static str {
        match self {
            SaveFormat::TuxGuitar => "tg",
            SaveFormat::Gp5 => "gp5",
            SaveFormat::Gp7 => "gp",
            SaveFormat::Midi => "mid",
            SaveFormat::MusicXml => tg_format_musicxml::EXTENSION,
            SaveFormat::Ascii => "txt",
            SaveFormat::LilyPond => "ly",
        }
    }

    pub fn from_path(path: &Path) -> Option<SaveFormat> {
        match ext(path).as_str() {
            "tg" => Some(SaveFormat::TuxGuitar),
            "gp5" => Some(SaveFormat::Gp5),
            "gp" => Some(SaveFormat::Gp7),
            "mid" | "midi" => Some(SaveFormat::Midi),
            "musicxml" | "xml" => Some(SaveFormat::MusicXml),
            "txt" => Some(SaveFormat::Ascii),
            "ly" => Some(SaveFormat::LilyPond),
            _ => None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum IoError {
    #[error("cannot read {0}: {1}")]
    Fs(String, std::io::Error),
    #[error("unrecognised file format")]
    Unknown,
    #[error(transparent)]
    Tg(#[from] tg_format_tg::TgError),
    #[error(transparent)]
    Gtp(#[from] tg_format_gtp::GtpError),
    #[error(transparent)]
    Gpif(#[from] tg_format_gpif::GpifError),
    #[error(transparent)]
    Midi(#[from] tg_format_midi::MidiImportError),
    #[error(transparent)]
    MusicXml(#[from] tg_format_musicxml::ImportError),
    #[error(transparent)]
    Ptb(#[from] tg_format_ptb::PtbError),
    #[error(transparent)]
    Tef(#[from] tg_format_tef::TefError),
    #[error("saving as .{0} is not supported (use .tg, .gp, .gp5, .mid or .musicxml)")]
    UnsupportedSave(String),
}

fn ext(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// Detect a format from content, falling back to the extension.
pub fn detect(bytes: &[u8], path: Option<&Path>) -> Option<Format> {
    if tg_format_tg::is_tg(bytes) {
        return Some(Format::TuxGuitar);
    }
    if tg_format_gtp::detect(bytes).is_some() {
        return Some(Format::Gp3To5);
    }
    if tg_format_midi::is_midi(bytes) {
        return Some(Format::Midi);
    }
    if tg_format_ptb::is_ptb(bytes) {
        return Some(Format::PowerTab);
    }
    if tg_format_tef::is_tef3(bytes) {
        return Some(Format::TablEdit);
    }
    if tg_format_musicxml::is_musicxml(bytes) {
        return Some(Format::MusicXml);
    }
    if bytes.starts_with(b"BCF") {
        return Some(Format::Gpx);
    }
    if bytes.starts_with(b"PK") {
        // .mxl and .gp are both zips. A MusicXML package carries container.xml;
        // a Guitar Pro file does not.
        if tg_format_musicxml::is_mxl(bytes) {
            return Some(Format::MusicXml);
        }
        return Some(Format::Gp7);
    }
    match path.map(ext).as_deref() {
        Some("gpx") => Some(Format::Gpx),
        Some("gp") => Some(Format::Gp7),
        Some("tef") => Some(Format::TablEdit),
        _ => None,
    }
}

pub fn read_bytes(bytes: &[u8], path: Option<&Path>) -> Result<Song, IoError> {
    let mut song = match detect(bytes, path).ok_or(IoError::Unknown)? {
        Format::TuxGuitar => tg_format_tg::read(bytes)?,
        Format::Gp3To5 => tg_format_gtp::read(bytes)?,
        Format::Gpx | Format::Gp7 => tg_format_gpif::read(bytes)?,
        Format::Midi => tg_format_midi::read(bytes)?,
        Format::PowerTab => tg_format_ptb::read(bytes)?,
        Format::TablEdit => tg_format_tef::read(bytes)?,
        Format::MusicXml => tg_format_musicxml::import(bytes)?,
    };
    // Defensive: whatever a reader produced, the editor and player get a
    // consistent song.
    song.normalize();
    Ok(song)
}

pub fn open(path: &Path) -> Result<Song, IoError> {
    let bytes = std::fs::read(path).map_err(|e| IoError::Fs(path.display().to_string(), e))?;
    read_bytes(&bytes, Some(path))
}

pub fn write_bytes(song: &Song, format: SaveFormat) -> Result<Vec<u8>, IoError> {
    Ok(match format {
        SaveFormat::TuxGuitar => tg_format_tg::write(song)?,
        SaveFormat::Gp5 => tg_format_gtp::write_gp5(song)?,
        SaveFormat::Gp7 => tg_format_gpif::write_gp(song)?,
        SaveFormat::Midi => tg_midi::smf::export(song, &tg_midi::BuildOptions::default()),
        SaveFormat::MusicXml => tg_format_musicxml::export(song, &musicxml_options()).into_bytes(),
        SaveFormat::Ascii => ascii::export_ascii(song).into_bytes(),
        SaveFormat::LilyPond => lilypond::export_lilypond(song).into_bytes(),
    })
}

/// Every track, notation and tab, stamped with the program and today's date.
fn musicxml_options() -> tg_format_musicxml::ExportOptions {
    tg_format_musicxml::ExportOptions {
        software: Some(format!("RustGuitar {}", env!("CARGO_PKG_VERSION"))),
        encoding_date: Some(today()),
        ..Default::default()
    }
}

/// Today's date (UTC) as YYYY-MM-DD, from the system clock.
fn today() -> String {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 86_400).unwrap_or(0) as i64;
    // civil-from-days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Save atomically: write to a temporary file next to the target, then
/// rename, so a crash or full disk never destroys the previous version
/// (TuxGuitar wrote in place).
pub fn save(song: &Song, path: &Path) -> Result<(), IoError> {
    let format = SaveFormat::from_path(path).ok_or_else(|| IoError::UnsupportedSave(ext(path)))?;
    let bytes = write_bytes(song, format)?;
    let tmp = path.with_extension(format!("{}.tmp", format.extension()));
    let io = |e| IoError::Fs(path.display().to_string(), e);
    std::fs::write(&tmp, &bytes).map_err(io)?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io(e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn musicxml_exports_by_extension() {
        let song = Song::new_default();
        assert_eq!(SaveFormat::from_path(Path::new("a.musicxml")), Some(SaveFormat::MusicXml));
        let xml = String::from_utf8(write_bytes(&song, SaveFormat::MusicXml).unwrap()).unwrap();
        assert!(xml.contains("<score-partwise"));
        let d = today();
        assert!(d.len() == 10 && d.starts_with("20"), "{d}");
    }

    #[test]
    fn round_trip_through_every_writer() {
        let mut song = Song::new_default();
        song.set_note(tg_model::BeatRef { track: 0, measure: 0, beat: 0 }, 0, 1, 3);
        for f in [SaveFormat::TuxGuitar, SaveFormat::Gp5, SaveFormat::Gp7, SaveFormat::Midi] {
            let bytes = write_bytes(&song, f).unwrap();
            let back = read_bytes(&bytes, None).unwrap_or_else(|e| panic!("{f:?}: {e}"));
            assert_eq!(back.tracks.len(), 1, "{f:?}");
            let fret = back.tracks[0].measures[0].beats.iter().flat_map(|b| b.notes()).next().map(|n| n.fret);
            assert!(fret.is_some(), "{f:?} lost the note");
        }
    }

    #[test]
    fn garbage_is_rejected() {
        assert!(matches!(read_bytes(b"hello world", None), Err(IoError::Unknown)));
    }
}
