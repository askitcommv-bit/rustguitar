//! Tuner status and errors, as plain values the UI can match on.

use std::fmt;

/// Windows settings page where the user can allow microphone access.
pub const MIC_PRIVACY_SETTINGS_URI: &str = "ms-settings:privacy-microphone";
/// Windows settings page for choosing and testing input devices.
pub const SOUND_INPUT_SETTINGS_URI: &str = "ms-settings:sound";

/// What the tuner is doing right now.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// The worker is opening the input (normally a few tens of ms).
    Opening,
    /// Capturing and analysing.
    Listening,
    /// The running input stopped (unplugged, driver reset); reopening.
    Reconnecting,
    /// The input cannot be used. The worker keeps retrying about once per
    /// second, so the tuner starts on its own once the cause is fixed
    /// (device plugged in, privacy switch turned on, other app closed).
    Error(TunerError),
}

/// Why the input cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TunerError {
    /// The system has no audio input device at all.
    NoInputDevice,
    /// The selected device (by id or name) is not present.
    DeviceNotFound(String),
    /// Windows blocks microphone access (Settings > Privacy & security >
    /// Microphone; either the global switch or "Let desktop apps access your
    /// microphone").
    AccessDenied,
    /// The device was unplugged or disabled while the tuner was running.
    Disconnected,
    /// Another application holds the device exclusively.
    DeviceBusy,
    /// The device offers no usable format.
    Unsupported(String),
    /// Anything else the audio system reported.
    Other(String),
}

impl TunerError {
    /// A settings page that helps fix this error, for a button next to the
    /// message ("Open settings"). Windows only: elsewhere there is no one
    /// settings app to point to.
    pub fn settings_uri(&self) -> Option<&'static str> {
        if !cfg!(windows) {
            return None;
        }
        match self {
            TunerError::AccessDenied => Some(MIC_PRIVACY_SETTINGS_URI),
            TunerError::NoInputDevice | TunerError::DeviceNotFound(_) | TunerError::Disconnected | TunerError::DeviceBusy => {
                Some(SOUND_INPUT_SETTINGS_URI)
            }
            TunerError::Unsupported(_) | TunerError::Other(_) => None,
        }
    }
}

impl fmt::Display for TunerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TunerError::NoInputDevice => f.write_str("No microphone or line input found. Connect one to use the tuner."),
            TunerError::DeviceNotFound(name) => {
                write!(f, "The input \"{name}\" is not connected. Plug it in or choose another input.")
            }
            TunerError::AccessDenied => f.write_str(
                "Windows is blocking microphone access. Turn on \"Microphone access\" and \"Let desktop apps access your microphone\" in Privacy settings.",
            ),
            TunerError::Disconnected => f.write_str("The input was disconnected. Waiting for it to come back..."),
            TunerError::DeviceBusy => {
                f.write_str("The input is in use by another application in exclusive mode. Close it or choose another input.")
            }
            TunerError::Unsupported(msg) => write!(f, "The input's audio format is not supported ({msg})."),
            TunerError::Other(msg) => write!(f, "The input could not be opened: {msg}"),
        }
    }
}

impl std::error::Error for TunerError {}
