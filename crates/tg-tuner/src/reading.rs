//! What the tuner tells the UI, once per analysis frame (~50 per second).

use crate::notes::{midi_to_hz, note_name, note_octave};

/// Whether there is a note to show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PitchState {
    /// Nothing pitched: no signal, noise, or the hold time ran out.
    #[default]
    Silent,
    /// A note is sounding and the values are live.
    Active,
    /// The string just stopped (or the signal became unclear, like a reverb
    /// tail). The last stable values are frozen on screen for
    /// [`crate::Settings::hold_ms`], then the state turns [`PitchState::Silent`].
    Held,
}

/// One tuner reading. Cheap to copy; the UI gets the newest one from
/// [`crate::Tuner::poll`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub state: PitchState,
    /// Smoothed frequency in Hz (0 when silent).
    pub frequency: f32,
    /// Smoothed fractional MIDI note against `reference_a4` (69.0 = A4;
    /// 0 when silent).
    pub midi: f32,
    /// Nearest note (MIDI number), with hysteresis: it only changes once the
    /// pitch is clearly past the midpoint between two notes, so the name
    /// never flickers between neighbours.
    pub note: u8,
    /// Smoothed offset from `note` in cents (about -62..+62 because of the
    /// hysteresis).
    pub cents: f32,
    /// Unsmoothed offset from `note` in cents for this frame alone, `None`
    /// when this frame produced no accepted pitch. Meant for strobe-style
    /// displays and for interpolating the needle between readings.
    pub cents_raw: Option<f32>,
    /// How periodic the signal is, 0..1 (the NSDF peak). Above ~0.9 is a
    /// clean note.
    pub clarity: f32,
    /// True when the frequency was refined from the fundamental's phase
    /// (steady note for ~0.5 s): strobe-grade accuracy, free of the
    /// inharmonicity bias of wound strings.
    pub refined: bool,
    /// RMS input level of the last 20 ms in dBFS (always valid, also when
    /// silent; -120 for digital silence). For a level meter.
    pub level_db: f32,
    /// Peak input level of the last 20 ms in dBFS.
    pub peak_db: f32,
    /// The input has delivered exact digital zeros for 2 s or more. Real
    /// microphones always have some noise, so this means the input is muted,
    /// blocked (Windows microphone privacy setting), or gated: interfaces
    /// with an amp sim and noise gate (e.g. a ToneX) send zeros between notes.
    pub digital_silence: bool,
    /// At least one non-zero sample has arrived since the input opened. With
    /// `digital_silence` and `!signal_seen`, the input has never delivered
    /// anything: the case for a "muted or blocked by privacy settings?" hint.
    pub signal_seen: bool,
    /// A4 reference the MIDI values are relative to.
    pub reference_a4: f32,
    /// Increments with every analysis frame, so the UI can tell a new
    /// reading from a repeated one.
    pub seq: u32,
}

impl Default for Reading {
    fn default() -> Self {
        Reading {
            state: PitchState::Silent,
            frequency: 0.0,
            midi: 0.0,
            note: 0,
            cents: 0.0,
            cents_raw: None,
            clarity: 0.0,
            refined: false,
            level_db: -120.0,
            peak_db: -120.0,
            digital_silence: false,
            signal_seen: false,
            reference_a4: 440.0,
            seq: 0,
        }
    }
}

impl Reading {
    /// Whether there is a note on screen (live or held).
    pub fn has_note(&self) -> bool {
        self.state != PitchState::Silent
    }

    /// Note name without octave, sharps ("C#").
    pub fn note_name(&self) -> &'static str {
        note_name(self.note)
    }

    /// Scientific octave number of `note` (C4 = MIDI 60).
    pub fn octave(&self) -> i8 {
        note_octave(self.note)
    }

    /// Exact frequency of `note` at the current reference.
    pub fn target_hz(&self) -> f32 {
        midi_to_hz(self.note as f32, self.reference_a4)
    }
}
