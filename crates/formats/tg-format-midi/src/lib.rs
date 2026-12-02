//! Standard MIDI File (`.mid`, `.rmi`) importer.
//!
//! A port of TuxGuitar's `MidiFileReader` (see [`smf`]) and `MidiSongReader`
//! (see `convert.rs`): MIDI events become a [`tg_model::Song`] with one track
//! per used (MIDI track, channel) pair, quantized rhythms, measures built
//! from the file's time signatures and tempos, and notes laid out on strings.
//!
//! MIDI *export* lives in another crate.

mod convert;
pub mod smf;

use tg_model::NoteValue;

/// Errors returned by [`read`] / [`read_with`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MidiImportError {
    #[error("not a standard MIDI file")]
    NotMidi,
    #[error("MIDI file is truncated")]
    Truncated,
    #[error("corrupt MIDI file: {0}")]
    Corrupt(&'static str),
    #[error("unsupported MIDI file format {0}")]
    UnsupportedFormat(u16),
    #[error("invalid MIDI time division")]
    InvalidDivision,
    #[error("MIDI file contains no tracks")]
    NoTracks,
    #[error("MIDI file contains no notes")]
    Empty,
}

/// Import options (TuxGuitar's `MidiSettings`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportSettings {
    /// Semitones added to every non-percussion note.
    pub transpose: i8,
    /// Quantization grid: the shortest straight note value. Clamped to
    /// `Half..=SixtyFourth`. Default: sixteenth.
    pub grid: NoteValue,
    /// Also consider triplet positions of `grid` (e.g. sixteenth triplets).
    /// Each window of two `grid` notes uses the triplet grid only when that
    /// halves the snapping error of the note onsets in it. Default: true.
    pub triplets: bool,
}

impl Default for ImportSettings {
    fn default() -> Self {
        ImportSettings { transpose: 0, grid: NoteValue::Sixteenth, triplets: true }
    }
}

/// Import a Standard MIDI File with default settings.
pub fn read(bytes: &[u8]) -> Result<tg_model::Song, MidiImportError> {
    read_with(bytes, &ImportSettings::default())
}

/// Import a Standard MIDI File. Never panics, whatever the input.
pub fn read_with(bytes: &[u8], settings: &ImportSettings) -> Result<tg_model::Song, MidiImportError> {
    let smf = smf::parse(bytes)?;
    convert::convert(&smf, settings)
}

/// Cheap signature check (plain SMF or RIFF/RMID-wrapped).
pub fn is_midi(bytes: &[u8]) -> bool {
    smf::is_smf(bytes)
}

#[cfg(test)]
mod tests;
