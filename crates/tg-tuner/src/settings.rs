//! User-adjustable tuner settings.

/// Lowest and highest accepted reference pitch for A4 (Hz). Covers baroque
/// (415) through the sharpest orchestral and "A = 444/446" pop tunings.
pub const REFERENCE_RANGE: (f32, f32) = (415.0, 466.0);

/// Which input channel(s) to analyse.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Channel {
    /// Average of all channels. Right for mics and stereo line signals.
    #[default]
    Mix,
    /// One channel, 0-based. Audio interfaces usually expose "Input 1" and
    /// "Input 2" as one stereo device; picking the guitar's channel avoids
    /// mixing in the noise of the unused input. An index past the device's
    /// channel count falls back to [`Channel::Mix`].
    Index(u16),
}

/// Tuner settings. All fields are sanitised on use, so any value is safe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Frequency of A4 in Hz, clamped to [`REFERENCE_RANGE`]. Default 440.
    pub reference_a4: f32,
    /// Lowest detectable pitch (Hz). It sets the analysis window (three
    /// periods of this frequency), so raising it makes high notes respond a
    /// little faster. Default 27 Hz, below a 5-string bass's low B (30.87 Hz).
    pub min_hz: f32,
    /// Highest detectable pitch (Hz). Default 1400 Hz.
    pub max_hz: f32,
    /// Absolute noise gate in dBFS (RMS). An adaptive gate on top of it
    /// follows the room's noise floor. Default -65 dBFS.
    pub gate_db: f32,
    /// How long the last note stays on screen after the string stops
    /// (milliseconds) before the reading turns silent. Default 1200.
    pub hold_ms: u32,
    /// Input channel selection. Default [`Channel::Mix`].
    pub channel: Channel,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { reference_a4: 440.0, min_hz: 27.0, max_hz: 1400.0, gate_db: -65.0, hold_ms: 1200, channel: Channel::Mix }
    }
}

impl Settings {
    /// The same settings with every field forced into its valid range.
    pub fn sanitized(self) -> Settings {
        let d = Settings::default();
        let fin = |v: f32, def: f32| if v.is_finite() { v } else { def };
        let min_hz = fin(self.min_hz, d.min_hz).clamp(20.0, 500.0);
        let max_hz = fin(self.max_hz, d.max_hz).clamp(min_hz * 2.0, 4000.0);
        Settings {
            reference_a4: clamp_reference(self.reference_a4),
            min_hz,
            max_hz,
            gate_db: fin(self.gate_db, d.gate_db).clamp(-100.0, -10.0),
            hold_ms: self.hold_ms.min(10_000),
            channel: self.channel,
        }
    }
}

/// `a4` forced into [`REFERENCE_RANGE`] (440 if it is not a number).
pub fn clamp_reference(a4: f32) -> f32 {
    if a4.is_finite() { a4.clamp(REFERENCE_RANGE.0, REFERENCE_RANGE.1) } else { 440.0 }
}
