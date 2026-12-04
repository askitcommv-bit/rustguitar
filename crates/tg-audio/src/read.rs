//! Reading audio files for audio tracks: WAV natively (it is only PCM),
//! everything else (MP3, FLAC, AAC/M4A, OGG, Opus…) through an FFmpeg the
//! user chose to download, so the app itself carries no codecs.
//!
//! Tracks are kept as interleaved stereo 16-bit at the output sample rate
//! (half the memory of floats; a five-minute track is about 55 MB), with a
//! small table of peaks for drawing the waveform.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

/// A decoded audio file.
#[derive(Clone, Debug)]
pub struct AudioData {
    pub sample_rate: u32,
    /// Interleaved stereo.
    pub samples: Arc<[i16]>,
    /// (min, max) per [`PEAK_FRAMES`] frames, for the waveform.
    pub peaks: Arc<[(i16, i16)]>,
}

/// Frames per waveform peak (about 10 ms at 48 kHz).
pub const PEAK_FRAMES: usize = 480;

impl AudioData {
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / self.sample_rate.max(1) as f64
    }

    fn new(sample_rate: u32, samples: Vec<i16>) -> AudioData {
        let peaks: Vec<(i16, i16)> = samples
            .chunks(PEAK_FRAMES * 2)
            .map(|c| c.iter().fold((i16::MAX, i16::MIN), |(lo, hi), &s| (lo.min(s), hi.max(s))))
            .map(|(lo, hi)| if lo > hi { (0, 0) } else { (lo, hi) })
            .collect();
        AudioData { sample_rate, samples: samples.into(), peaks: peaks.into() }
    }
}

/// Whether a file can be read without FFmpeg.
pub fn is_native(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav") || e.eq_ignore_ascii_case("wave"))
}

/// Extensions offered in the import dialog.
pub const IMPORT_EXTENSIONS: &[&str] = &["wav", "mp3", "flac", "m4a", "aac", "ogg", "opus", "wma", "aiff", "aif"];

/// Read a file at `sample_rate`: WAV natively, else through `ffmpeg`.
pub fn read(path: &Path, sample_rate: u32, ffmpeg: Option<&Path>) -> Result<AudioData, String> {
    if is_native(path) {
        match read_wav(path, sample_rate) {
            Ok(d) => return Ok(d),
            // an unusual WAV (ADPCM, …) still opens through FFmpeg
            Err(e) if ffmpeg.is_none() => return Err(e),
            Err(_) => {}
        }
    }
    let ffmpeg = ffmpeg.ok_or("This format needs FFmpeg")?;
    decode_ffmpeg(ffmpeg, path, sample_rate)
}

/// Decode with FFmpeg to stereo 16-bit at `sample_rate`.
pub fn decode_ffmpeg(ffmpeg: &Path, path: &Path, sample_rate: u32) -> Result<AudioData, String> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-vn", "-f", "s16le", "-acodec", "pcm_s16le", "-ac", "2", "-ar"])
        .arg(sample_rate.to_string())
        .arg("-");
    hide_window(&mut cmd);
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not start FFmpeg: {e}"))?;
    let mut bytes = Vec::new();
    child.stdout.take().ok_or("no FFmpeg output")?.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    let mut err = String::new();
    if let Some(mut s) = child.stderr.take() {
        let _ = s.read_to_string(&mut err);
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() || bytes.is_empty() {
        let msg = err.lines().last().unwrap_or("FFmpeg could not read the file").to_string();
        return Err(msg);
    }
    let samples: Vec<i16> = bytes.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
    Ok(AudioData::new(sample_rate, samples))
}

/// Encode a WAV file into another format with FFmpeg (`args` are the codec
/// options, e.g. `["-c:a", "libmp3lame", "-b:a", "320k"]`).
pub fn encode_ffmpeg(ffmpeg: &Path, wav: &Path, out: &Path, args: &[&str]) -> Result<(), String> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-v", "error", "-nostdin", "-y", "-i"]).arg(wav).args(args).arg(out);
    hide_window(&mut cmd);
    let output = cmd.stdin(Stdio::null()).output().map_err(|e| format!("could not start FFmpeg: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).lines().last().unwrap_or("FFmpeg failed").to_string())
    }
}

#[cfg(windows)]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_: &mut Command) {}

/// Read a PCM or float WAV, mixed to stereo and resampled to `sample_rate`.
pub fn read_wav(path: &Path, sample_rate: u32) -> Result<AudioData, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_wav(&data, sample_rate)
}

fn u16_at(d: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(i..i + 2)?.try_into().ok()?))
}

fn u32_at(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(i..i + 4)?.try_into().ok()?))
}

pub(crate) fn parse_wav(d: &[u8], sample_rate: u32) -> Result<AudioData, String> {
    if d.len() < 12 || &d[0..4] != b"RIFF" || &d[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let (mut fmt, mut data) = (None, None);
    let mut i = 12;
    while i + 8 <= d.len() {
        let id = &d[i..i + 4];
        let len = u32_at(d, i + 4).unwrap_or(0) as usize;
        let body = i + 8..(i + 8 + len).min(d.len());
        match id {
            b"fmt " => fmt = Some(body.clone()),
            b"data" => data = Some(body.clone()),
            _ => {}
        }
        i = body.end + (len & 1);
    }
    let fmt = fmt.ok_or("WAV without a format chunk")?;
    let data = &d[data.ok_or("WAV without audio data")?];
    let f = &d[fmt];
    let mut tag = u16_at(f, 0).ok_or("short format chunk")?;
    let channels = u16_at(f, 2).unwrap_or(0) as usize;
    let rate = u32_at(f, 4).unwrap_or(0);
    let bits = u16_at(f, 14).unwrap_or(0) as usize;
    if tag == 0xFFFE {
        // WAVE_FORMAT_EXTENSIBLE: the real format is the sub-format's first two bytes
        tag = u16_at(f, 24).unwrap_or(0);
    }
    if channels == 0 || rate == 0 || !matches!((tag, bits), (1, 8 | 16 | 24 | 32) | (3, 32 | 64)) {
        return Err(format!("unsupported WAV encoding (format {tag}, {bits}-bit)"));
    }
    let bytes = bits / 8;
    let frame = bytes * channels;
    let read = |s: &[u8]| -> f32 {
        match (tag, bits) {
            (1, 8) => (s[0] as f32 - 128.0) / 128.0,
            (1, 16) => i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0,
            (1, 24) => (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f32 / 8_388_608.0,
            (1, _) => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2_147_483_648.0,
            (_, 32) => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
            _ => f64::from_le_bytes(s[..8].try_into().unwrap_or([0; 8])) as f32,
        }
    };
    // stereo: mono doubles, more channels keep the first two
    let mut stereo: Vec<f32> = Vec::with_capacity(data.len() / frame * 2);
    for fr in data.chunks_exact(frame) {
        let l = read(&fr[..bytes]);
        let r = if channels > 1 { read(&fr[bytes..2 * bytes]) } else { l };
        stereo.push(l);
        stereo.push(r);
    }
    let stereo = if rate == sample_rate { stereo } else { resample(&stereo, rate, sample_rate) };
    let samples = stereo.iter().map(|&s| (s * 32767.0).round().clamp(-32768.0, 32767.0) as i16).collect();
    Ok(AudioData::new(sample_rate, samples))
}

/// Windowed-sinc resampling of interleaved stereo (good enough for a
/// backing track at another rate; FFmpeg is not needed for WAV).
pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    let frames = input.len() / 2;
    if frames == 0 || from == 0 || to == 0 {
        return Vec::new();
    }
    let ratio = to as f64 / from as f64;
    let out_frames = (frames as f64 * ratio).round() as usize;
    // lowpass at the lower Nyquist
    let cutoff = ratio.min(1.0) * 0.95;
    const HALF: isize = 16;
    let mut out = Vec::with_capacity(out_frames * 2);
    for n in 0..out_frames {
        let pos = n as f64 / ratio;
        let center = pos.floor() as isize;
        let (mut l, mut r, mut norm) = (0.0f64, 0.0f64, 0.0f64);
        for k in center - HALF + 1..=center + HALF {
            if k < 0 || k as usize >= frames {
                continue;
            }
            let x = pos - k as f64;
            let sinc = if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * x * cutoff).sin() / (std::f64::consts::PI * x * cutoff) };
            let w = 0.5 + 0.5 * (std::f64::consts::PI * x / HALF as f64).cos();
            let c = sinc * w;
            l += input[k as usize * 2] as f64 * c;
            r += input[k as usize * 2 + 1] as f64 * c;
            norm += c;
        }
        let norm = if norm.abs() < 1e-9 { 1.0 } else { norm };
        out.push((l / norm) as f32);
        out.push((r / norm) as f32);
    }
    out
}
