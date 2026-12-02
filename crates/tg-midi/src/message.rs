//! Channel voice messages.

/// A MIDI channel message. Pitch bend is 14-bit (0..=16383, 8192 = centre);
/// TuxGuitar only ever sent the 7-bit MSB, so bends moved in audible steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MidiMessage {
    NoteOn { channel: u8, key: u8, velocity: u8 },
    NoteOff { channel: u8, key: u8 },
    ControlChange { channel: u8, controller: u8, value: u8 },
    ProgramChange { channel: u8, program: u8 },
    PitchBend { channel: u8, value: u16 },
}

impl MidiMessage {
    pub fn channel(&self) -> u8 {
        match *self {
            MidiMessage::NoteOn { channel, .. }
            | MidiMessage::NoteOff { channel, .. }
            | MidiMessage::ControlChange { channel, .. }
            | MidiMessage::ProgramChange { channel, .. }
            | MidiMessage::PitchBend { channel, .. } => channel,
        }
    }

    /// Raw bytes (status + data). Returns the number of valid bytes.
    pub fn to_bytes(&self) -> ([u8; 3], usize) {
        match *self {
            MidiMessage::NoteOn { channel, key, velocity } => ([0x90 | (channel & 15), key & 127, velocity & 127], 3),
            MidiMessage::NoteOff { channel, key } => ([0x80 | (channel & 15), key & 127, 0], 3),
            MidiMessage::ControlChange { channel, controller, value } => ([0xB0 | (channel & 15), controller & 127, value & 127], 3),
            MidiMessage::ProgramChange { channel, program } => ([0xC0 | (channel & 15), program & 127, 0], 2),
            MidiMessage::PitchBend { channel, value } => {
                let v = value.min(16383);
                ([0xE0 | (channel & 15), (v & 127) as u8, (v >> 7) as u8], 3)
            }
        }
    }

    /// Sort priority for events at the same instant: releases first, then
    /// state changes, then new notes (so a note never starts with a stale
    /// bend or gets cut by its own predecessor's note-off).
    pub fn priority(&self) -> u8 {
        match self {
            MidiMessage::NoteOff { .. } => 0,
            MidiMessage::ProgramChange { .. } => 1,
            MidiMessage::ControlChange { .. } => 2,
            MidiMessage::PitchBend { .. } => 3,
            MidiMessage::NoteOn { .. } => 4,
        }
    }
}

/// Controller numbers used by the player.
pub mod cc {
    pub const BANK_SELECT: u8 = 0;
    pub const MODULATION: u8 = 1;
    pub const DATA_ENTRY_MSB: u8 = 6;
    pub const VOLUME: u8 = 7;
    pub const BALANCE: u8 = 10;
    pub const EXPRESSION: u8 = 11;
    pub const DATA_ENTRY_LSB: u8 = 38;
    pub const REVERB: u8 = 91;
    pub const TREMOLO: u8 = 92;
    pub const CHORUS: u8 = 93;
    pub const PHASER: u8 = 95;
    pub const RPN_LSB: u8 = 100;
    pub const RPN_MSB: u8 = 101;
    pub const ALL_SOUND_OFF: u8 = 120;
    pub const RESET_ALL_CONTROLLERS: u8 = 121;
    pub const ALL_NOTES_OFF: u8 = 123;
}

pub const PITCH_BEND_CENTER: u16 = 8192;
/// Pitch-bend range programmed on every channel (semitones). TuxGuitar only
/// programmed it in exported files, not during playback, so live bends
/// depended on whatever range the synthesizer defaulted to.
pub const PITCH_BEND_RANGE: f64 = 12.0;
pub const PERCUSSION_CHANNEL: u8 = 9;

/// Convert a pitch offset in semitones to a 14-bit bend value.
pub fn bend_value(semitones: f64) -> u16 {
    let v = PITCH_BEND_CENTER as f64 + semitones / PITCH_BEND_RANGE * 8192.0;
    v.round().clamp(0.0, 16383.0) as u16
}

/// Messages that program the pitch-bend range on a channel.
pub fn bend_range_setup(channel: u8) -> [MidiMessage; 6] {
    let c = |controller, value| MidiMessage::ControlChange { channel, controller, value };
    [
        c(cc::RPN_MSB, 0),
        c(cc::RPN_LSB, 0),
        c(cc::DATA_ENTRY_MSB, PITCH_BEND_RANGE as u8),
        c(cc::DATA_ENTRY_LSB, 0),
        // close the RPN so later data-entry messages can't change it
        c(cc::RPN_MSB, 127),
        c(cc::RPN_LSB, 127),
    ]
}
