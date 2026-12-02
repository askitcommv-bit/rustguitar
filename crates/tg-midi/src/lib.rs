//! Song -> MIDI performance.
//!
//! [`build`] expands repeats, applies every note effect and produces a
//! [`Sequence`] of time-stamped events with an exact [`TempoMap`]. The
//! real-time player and the MIDI file exporter both consume it.

pub mod builder;
pub mod message;
pub mod router;
pub mod sequence;
pub mod smf;
pub mod tempo_map;

pub use builder::{BuildOptions, build, note_key};
pub use message::MidiMessage;
pub use sequence::{GLOBAL_TRACK, METRONOME_TRACK, NoteSpan, SeqEvent, Sequence};
pub use tempo_map::TempoMap;

#[cfg(test)]
mod tests;
