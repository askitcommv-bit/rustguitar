//! Chord recognition, naming and voicing generation for fretted instruments.
//!
//! The engine behind the chord editor:
//! - **Naming**: frets (or any MIDI pitches) to ranked chord names, with
//!   slash chords, omitted 5ths, doubled notes and open strings
//!   ([`name_frets`], [`name_pitches`], [`name_beat`]).
//! - **Spelling and parsing**: [`ChordSpec`] writes "C#m7b5", "Bbmaj7",
//!   "D/F#" (or "C♯ø7" in [`Style::Unicode`]) and reads them back, with
//!   the usual variants ("min", "-", "M7", "Δ", "°", "ø", "+").
//! - **Voicings**: playable shapes for a chord on any tuning, the classic
//!   open and barre shapes first ([`voicings`]).
//! - **Diagrams**: fingering with barres and finger numbers, and the fret
//!   window of a diagram ([`fingering()`], [`base_fret`]).
//! - **Picker**: every chord type with its display name ([`ChordKind::ALL`]).
//!
//! Frets are absolute, as in `tg_model::Chord::strings`: index 0 is string 1
//! (the highest), `None` is a muted string, `Some(0)` an open one.
//!
//! ```
//! use tg_chords::*;
//! use tg_model::tuning::GUITAR_STANDARD;
//!
//! // x32010, written string 1 first.
//! let c = [Some(0), Some(1), Some(0), Some(2), Some(3), None];
//! let names = name_frets(&c, &GUITAR_STANDARD, &NamingOptions::for_key(0));
//! assert_eq!(names[0].spec.to_string(), "C");
//!
//! let spec: ChordSpec = "D/F#".parse().unwrap();
//! let shapes = voicings(&spec, &GUITAR_STANDARD, &VoicingOptions::default());
//! assert_eq!(shapes[0].frets, [Some(2), Some(3), Some(2), Some(0), None, Some(2)]); // 2x0232
//! assert_eq!(shapes[0].to_chord(&spec.to_string()).first_fret, 1);
//! ```

pub mod fingering;
pub mod kind;
pub mod model;
pub mod pitch;
pub mod recognize;
pub mod spec;
pub mod voicing;

#[cfg(test)]
mod tests;

pub use fingering::{Barre, Finger, Fingering, FingeringOptions, base_fret, fingering, fingering_with, to_chord};
pub use kind::{Category, ChordKind, ChordTone, Interval};
pub use model::{BeatChord, beat_frets, name_beat, track_tuning};
pub use pitch::{Accidentals, Letter, NoteName, Style};
pub use recognize::{Candidate, NamingOptions, is_reentrant, name_frets, name_pitches};
pub use spec::{ChordSpec, ParseError};
pub use voicing::{Voicing, VoicingOptions, voicings};
