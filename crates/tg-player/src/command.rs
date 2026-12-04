use std::sync::Arc;
use tg_midi::{MidiMessage, Sequence};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CountIn {
    pub beats: u8,
    /// Length of one click at 100% speed.
    pub beat_seconds: f64,
}

/// Messages from the UI thread to the real-time thread.
pub enum Command {
    /// Replace the performance (after an edit or a new file). `position`
    /// is where to continue, in seconds of the new sequence.
    SetSequence {
        seq: Arc<Sequence>,
        position: Option<f64>,
    },
    Play {
        from: Option<f64>,
        count_in: Option<CountIn>,
    },
    Pause,
    Stop,
    Seek(f64),
    SetSpeed(f64),
    SetMetronome(bool),
    /// Click loudness as a gain on the click velocities (1.0 = default, 0..=1.5).
    SetMetronomeVolume(f32),
    /// Loop between two positions (seconds), or play through.
    SetLoop(Option<(f64, f64)>),
    /// Per-track audibility (mute/solo already resolved).
    SetTracks(Arc<[bool]>),
    /// Send now (note preview while editing, live mixer changes).
    Immediate(MidiMessage),
    /// Release everything and reset pitch wheels.
    Panic,
    /// The audio tracks to play with the song. `origin` is the song time
    /// (seconds of the full song) where the current sequence starts: 0, or
    /// the loop's start when a loop has its own sequence. Only the built-in
    /// synth plays audio tracks.
    SetAudio {
        set: Box<crate::AudioSet>,
        origin: f64,
    },
}
