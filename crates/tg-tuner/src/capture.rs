//! Audio input through cpal.
//!
//! The audio callback does the minimum: convert whatever sample format the
//! driver delivers to `f32`, pick or mix the channel(s) down to mono, and
//! copy into a lock-free single-producer ring (`rtrb`) read by the worker.
//! It never allocates, locks, logs or blocks; a full ring (worker stalled)
//! drops the newest samples and counts them. Errors reported by the driver
//! are stored in an atomic for the worker to act on.

use crate::settings::Channel;
use crate::status::TunerError;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering};

/// Which input to open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Input {
    /// The system's default input; follows it after an unplug.
    #[default]
    Default,
    /// A specific device, by [`InputDevice::id`] (preferred, stable across
    /// runs) or by its display name.
    Device(String),
}

/// An input device the user can choose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputDevice {
    /// Stable identifier to save in settings.
    pub id: String,
    /// Human-readable name ("Microphone (Shure MV7)").
    pub name: String,
    /// Channel count of its default format (for "Input 1 / Input 2 / Mix").
    pub channels: u16,
    pub is_default: bool,
}

/// The device a running tuner actually opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub sample_rate: u32,
    pub channels: u16,
    /// Sample format delivered by the driver ("f32", "i16", ...).
    pub sample_format: String,
}

/// List the available input devices. Blocks for roughly 10-50 ms while the
/// audio system enumerates; the running [`crate::Tuner`] does this on its
/// worker and offers the result through [`crate::Tuner::devices`].
pub fn list_input_devices() -> Result<Vec<InputDevice>, TunerError> {
    let host = cpal::default_host();
    let default_id = host.default_input_device().and_then(|d| d.id().ok()).map(|id| id.to_string());
    let devices = host.input_devices().map_err(|e| map_error(&e))?;
    Ok(devices
        .filter_map(|d| {
            let id = d.id().ok()?.to_string();
            let channels = d.default_input_config().map(|c| c.channels()).unwrap_or(0);
            Some(InputDevice { is_default: Some(&id) == default_id.as_ref(), name: d.to_string(), channels, id })
        })
        .collect())
}

/// Error codes stored by the error callback.
pub(crate) const ERR_NONE: u8 = 0;
pub(crate) const ERR_DISCONNECTED: u8 = 1;
pub(crate) const ERR_DENIED: u8 = 2;
pub(crate) const ERR_OTHER: u8 = 3;

/// State shared between the audio callback, the error callback and the
/// worker. All atomics: the callback must never wait.
pub(crate) struct StreamShared {
    pub error: AtomicU8,
    pub overruns: AtomicU64,
    /// Selected channel index, or `usize::MAX` for the mix.
    pub channel: AtomicUsize,
    /// Frames delivered so far (lets the worker notice a stalled driver).
    pub frames: AtomicU64,
}

pub(crate) fn channel_code(ch: Channel) -> usize {
    match ch {
        Channel::Mix => usize::MAX,
        Channel::Index(i) => i as usize,
    }
}

/// A running input stream. Dropping it stops capture and releases the
/// device.
pub(crate) struct Capture {
    _stream: cpal::Stream,
    pub consumer: rtrb::Consumer<f32>,
    pub info: DeviceInfo,
    pub shared: Arc<StreamShared>,
}

pub(crate) fn open(input: &Input, channel: Channel) -> Result<Capture, TunerError> {
    let host = cpal::default_host();
    let device = match input {
        Input::Default => host.default_input_device().ok_or(TunerError::NoInputDevice)?,
        Input::Device(key) => find_device(&host, key)?,
    };
    let id = device.id().map(|i| i.to_string()).unwrap_or_default();
    let name = device.to_string();
    let supported = device.default_input_config().map_err(|e| map_error(&e))?;
    let format = supported.sample_format();
    let config = supported.config();
    let channels = config.channels.max(1);
    let sample_rate = config.sample_rate;
    // One second of audio: the worker drains every ~5 ms, so this only
    // fills if the worker is starved for a long time.
    let (producer, consumer) = rtrb::RingBuffer::<f32>::new(sample_rate.max(8000) as usize);
    let shared = Arc::new(StreamShared {
        error: AtomicU8::new(ERR_NONE),
        overruns: AtomicU64::new(0),
        channel: AtomicUsize::new(channel_code(channel)),
        frames: AtomicU64::new(0),
    });
    use cpal::SampleFormat as F;
    let stream = match format {
        F::F32 => build::<f32>(&device, config, producer, shared.clone()),
        F::I16 => build::<i16>(&device, config, producer, shared.clone()),
        F::I32 => build::<i32>(&device, config, producer, shared.clone()),
        F::U16 => build::<u16>(&device, config, producer, shared.clone()),
        F::U8 => build::<u8>(&device, config, producer, shared.clone()),
        F::I8 => build::<i8>(&device, config, producer, shared.clone()),
        F::F64 => build::<f64>(&device, config, producer, shared.clone()),
        F::I24 => build::<cpal::I24>(&device, config, producer, shared.clone()),
        F::U32 => build::<u32>(&device, config, producer, shared.clone()),
        F::I64 => build::<i64>(&device, config, producer, shared.clone()),
        other => return Err(TunerError::Unsupported(format!("{other:?}"))),
    }
    .map_err(|e| map_error(&e))?;
    stream.play().map_err(|e| map_error(&e))?;
    Ok(Capture {
        _stream: stream,
        consumer,
        info: DeviceInfo { id, name, sample_rate, channels, sample_format: format!("{format}") },
        shared,
    })
}

fn find_device(host: &cpal::Host, key: &str) -> Result<cpal::Device, TunerError> {
    let devices: Vec<cpal::Device> = host.input_devices().map_err(|e| map_error(&e))?.collect();
    if devices.is_empty() {
        return Err(TunerError::NoInputDevice);
    }
    let by_id = devices.iter().position(|d| d.id().is_ok_and(|i| i.to_string() == key));
    let by_name = || devices.iter().position(|d| d.to_string() == key);
    match by_id.or_else(by_name) {
        Some(i) => Ok(devices.into_iter().nth(i).expect("index from position")),
        None => Err(TunerError::DeviceNotFound(key.to_string())),
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut producer: rtrb::Producer<f32>,
    shared: Arc<StreamShared>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let channels = config.channels.max(1) as usize;
    let cb = shared.clone();
    device.build_input_stream::<T, _, _>(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let sel = cb.channel.load(Ordering::Relaxed);
            let frames = data.len() / channels;
            let room = producer.slots();
            let n = frames.min(room);
            if n < frames {
                cb.overruns.fetch_add((frames - n) as u64, Ordering::Relaxed);
            }
            if let Ok(chunk) = producer.write_chunk_uninit(n) {
                chunk.fill_from_iter(data.chunks_exact(channels).map(|f| mono(f, sel)));
            }
            cb.frames.fetch_add(frames as u64, Ordering::Release);
        },
        move |e| {
            let code = match e.kind() {
                cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated | cpal::ErrorKind::HostUnavailable => {
                    ERR_DISCONNECTED
                }
                cpal::ErrorKind::PermissionDenied => ERR_DENIED,
                // Rerouted to the new default device, or a glitch: keep going.
                cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied => return,
                _ if is_access_denied(&e) => ERR_DENIED,
                _ => ERR_OTHER,
            };
            shared.error.store(code, Ordering::Release);
        },
        None,
    )
}

/// One mono sample from an interleaved frame: the selected channel, or the
/// average of all channels.
#[inline]
pub(crate) fn mono<T>(frame: &[T], sel: usize) -> f32
where
    T: Sample,
    f32: FromSample<T>,
{
    if let Some(s) = frame.get(sel) {
        return s.to_sample::<f32>();
    }
    let sum: f32 = frame.iter().map(|s| s.to_sample::<f32>()).sum();
    sum / frame.len().max(1) as f32
}

/// cpal reports WASAPI's E_ACCESSDENIED (0x80070005) as a generic backend
/// error whose message carries the HRESULT as a signed decimal. That number
/// is locale independent, unlike the message text.
fn is_access_denied(e: &cpal::Error) -> bool {
    e.kind() == cpal::ErrorKind::PermissionDenied || {
        let msg = e.to_string();
        msg.contains("-2147024891") || msg.to_ascii_lowercase().contains("0x80070005")
    }
}

pub(crate) fn map_error(e: &cpal::Error) -> TunerError {
    use cpal::ErrorKind as K;
    if is_access_denied(e) {
        return TunerError::AccessDenied;
    }
    match e.kind() {
        K::DeviceNotAvailable => TunerError::Disconnected,
        K::DeviceBusy => TunerError::DeviceBusy,
        K::UnsupportedConfig | K::UnsupportedOperation => TunerError::Unsupported(e.to_string()),
        _ => TunerError::Other(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_selects_or_mixes_any_format() {
        let frame_f32 = [0.5f32, -0.25];
        assert_eq!(mono(&frame_f32, 0), 0.5);
        assert_eq!(mono(&frame_f32, 1), -0.25);
        assert_eq!(mono(&frame_f32, usize::MAX), 0.125);
        assert_eq!(mono(&frame_f32, 7), 0.125, "out-of-range channel falls back to the mix");
        let frame_i16 = [i16::MAX, 0];
        assert!((mono(&frame_i16, usize::MAX) - 0.5).abs() < 1e-3);
        let frame_u16 = [u16::MAX / 2 + 1];
        assert!(mono(&frame_u16, usize::MAX).abs() < 1e-3, "u16 midpoint is silence");
        let frame_i24 = [cpal::I24::new(1 << 22).unwrap()];
        assert!((mono(&frame_i24, 0) - 0.5).abs() < 1e-3);
    }

    #[test]
    fn access_denied_is_recognised_from_the_hresult() {
        let e = cpal::Error::with_message(cpal::ErrorKind::BackendError, "Access is denied. (os error -2147024891)");
        assert_eq!(map_error(&e), TunerError::AccessDenied);
        let e = cpal::Error::new(cpal::ErrorKind::PermissionDenied);
        assert_eq!(map_error(&e), TunerError::AccessDenied);
        let e = cpal::Error::new(cpal::ErrorKind::DeviceBusy);
        assert_eq!(map_error(&e), TunerError::DeviceBusy);
        let e = cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable);
        assert_eq!(map_error(&e), TunerError::Disconnected);
    }
}
