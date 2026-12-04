//! Audio file writers with no dependencies, for exporting rendered songs:
//! WAV (16-bit, 24-bit, 32-bit float) and FLAC (16-bit, 24-bit, lossless,
//! about half the size). Both stream: samples go in block by block and
//! the headers are completed by [`AudioWriter::finish`], so a five-minute
//! export never sits in memory.
//!
//! Input is interleaved `f32` in -1..1. Integer formats are reached with
//! TPDF dither (deterministic, so the same render gives the same file).

mod bits;
mod flac;
mod md5;
pub mod read;
mod wav;

pub use flac::FlacWriter;
pub use wav::WavWriter;

use std::io::{self, Seek, Write};

/// Sample format of the written file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SampleFormat {
    Int16,
    Int24,
    /// WAV only (FLAC has no float format).
    Float32,
}

impl SampleFormat {
    pub fn bits(self) -> u32 {
        match self {
            SampleFormat::Int16 => 16,
            SampleFormat::Int24 => 24,
            SampleFormat::Float32 => 32,
        }
    }
}

/// A streaming audio file.
pub trait AudioWriter {
    /// Append interleaved frames (`samples.len()` a multiple of the channel count).
    fn write(&mut self, samples: &[f32]) -> io::Result<()>;
    /// Complete the headers and flush.
    fn finish(self: Box<Self>) -> io::Result<()>;
}

/// File container.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Container {
    Wav,
    Flac,
}

impl Container {
    pub fn extension(self) -> &'static str {
        match self {
            Container::Wav => "wav",
            Container::Flac => "flac",
        }
    }
}

/// Open a writer for `container` (FLAC turns 32-bit float into 24-bit).
pub fn create<W: Write + Seek + 'static>(
    out: W,
    container: Container,
    format: SampleFormat,
    sample_rate: u32,
    channels: u16,
) -> io::Result<Box<dyn AudioWriter>> {
    Ok(match container {
        Container::Wav => Box::new(WavWriter::new(out, format, sample_rate, channels)?),
        Container::Flac => {
            let format = if format == SampleFormat::Float32 { SampleFormat::Int24 } else { format };
            Box::new(FlacWriter::new(out, format, sample_rate, channels)?)
        }
    })
}

/// TPDF dither and quantisation of `-1..1` to `bits`-bit integers. The noise
/// generator is a fixed-seed xorshift, so renders are reproducible.
pub(crate) struct Quantizer {
    scale: f32,
    max: i32,
    min: i32,
    state: u32,
}

impl Quantizer {
    pub fn new(bits: u32) -> Quantizer {
        let max = (1i32 << (bits - 1)) - 1;
        Quantizer { scale: max as f32 + 1.0, max, min: -max - 1, state: 0x9E37_79B9 }
    }

    fn rand(&mut self) -> f32 {
        // xorshift32, uniform in [0, 1)
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    pub fn sample(&mut self, v: f32) -> i32 {
        // digital silence stays silent (no dither noise where nothing plays)
        if v == 0.0 {
            return 0;
        }
        // triangular noise of one LSB peak
        let dither = self.rand() - self.rand();
        let x = (v * self.scale + dither).round();
        (x as i64).clamp(self.min as i64, self.max as i64) as i32
    }
}

#[cfg(test)]
mod tests;
