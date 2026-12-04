//! Instrument tuner: microphone / line capture and pitch detection.
//!
//! ```no_run
//! use tg_tuner::{Input, Settings, Tuner, match_string};
//!
//! let mut tuner = Tuner::start(Input::Default, Settings::default());
//! tuner.set_targets(&[64, 59, 55, 50, 45, 40]); // the track's open strings
//! // every UI frame:
//! let r = *tuner.poll();
//! if r.has_note() {
//!     println!("{}{} {:+.1} cents", r.note_name(), r.octave(), r.cents);
//!     if let Some(m) = match_string(&r, &[64, 59, 55, 50, 45, 40], None) {
//!         println!("string {} is {:+.1} cents off", m.string, m.cents);
//!     }
//! }
//! ```
//!
//! Architecture (three threads, no locks on the hot paths):
//! * **audio callback** (cpal): sample format → `f32`, channel pick/mix →
//!   lock-free ring. No allocation, no locks.
//! * **worker** (`tuner` thread): opens/reopens the device, drains the ring,
//!   runs the [`Analyzer`] (NSDF pitch detection, octave check, phase
//!   refinement, tracking), publishes [`Reading`]s through a second ring.
//! * **UI**: [`Tuner::poll`] drains to the newest reading; constant time.

mod analyzer;
mod capture;
mod detector;
mod fft;
mod filters;
mod notes;
mod privacy;
mod reading;
mod refine;
mod settings;
mod status;
mod tracker;
mod tuner;

pub use analyzer::{Analyzer, HOP_SECONDS};
pub use capture::{DeviceInfo, Input, InputDevice, list_input_devices};
pub use notes::{StringMatch, hz_to_midi, match_string, midi_to_hz, note_name, note_octave};
pub use privacy::microphone_access_blocked;
pub use reading::{PitchState, Reading};
pub use settings::{Channel, REFERENCE_RANGE, Settings, clamp_reference};
pub use status::{MIC_PRIVACY_SETTINGS_URI, SOUND_INPUT_SETTINGS_URI, Status, TunerError};
pub use tuner::Tuner;
