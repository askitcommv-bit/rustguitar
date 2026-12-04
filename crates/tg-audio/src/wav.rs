//! RIFF/WAVE writer: PCM 16/24-bit or IEEE float 32-bit, sizes patched on
//! finish. Files over 4 GB are not supported (a 4-hour stereo 48 kHz
//! 24-bit file is 4.1 GB; songs are minutes).

use crate::{AudioWriter, Quantizer, SampleFormat};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};

pub struct WavWriter<W: Write + Seek> {
    out: BufWriter<W>,
    format: SampleFormat,
    quant: Quantizer,
    data_bytes: u64,
    channels: u16,
    buf: Vec<u8>,
}

impl<W: Write + Seek> WavWriter<W> {
    pub fn new(out: W, format: SampleFormat, sample_rate: u32, channels: u16) -> io::Result<Self> {
        let mut out = BufWriter::with_capacity(1 << 16, out);
        let bits = format.bits() as u16;
        let block_align = channels * bits / 8;
        let float = format == SampleFormat::Float32;
        // header with placeholder sizes
        out.write_all(b"RIFF")?;
        out.write_all(&0u32.to_le_bytes())?;
        out.write_all(b"WAVE")?;
        out.write_all(b"fmt ")?;
        if float {
            // float files carry the cbSize field and a fact chunk
            out.write_all(&18u32.to_le_bytes())?;
            out.write_all(&3u16.to_le_bytes())?;
        } else {
            out.write_all(&16u32.to_le_bytes())?;
            out.write_all(&1u16.to_le_bytes())?;
        }
        out.write_all(&channels.to_le_bytes())?;
        out.write_all(&sample_rate.to_le_bytes())?;
        out.write_all(&(sample_rate * block_align as u32).to_le_bytes())?;
        out.write_all(&block_align.to_le_bytes())?;
        out.write_all(&bits.to_le_bytes())?;
        if float {
            out.write_all(&0u16.to_le_bytes())?;
            out.write_all(b"fact")?;
            out.write_all(&4u32.to_le_bytes())?;
            out.write_all(&0u32.to_le_bytes())?; // frames, patched
        }
        out.write_all(b"data")?;
        out.write_all(&0u32.to_le_bytes())?;
        Ok(WavWriter {
            out,
            format,
            quant: Quantizer::new(format.bits().min(24)),
            data_bytes: 0,
            channels: channels.max(1),
            buf: Vec::new(),
        })
    }

    fn header_len(&self) -> u64 {
        if self.format == SampleFormat::Float32 { 58 } else { 44 }
    }
}

impl<W: Write + Seek> AudioWriter for WavWriter<W> {
    fn write(&mut self, samples: &[f32]) -> io::Result<()> {
        self.buf.clear();
        match self.format {
            SampleFormat::Float32 => {
                for &s in samples {
                    self.buf.extend_from_slice(&s.to_le_bytes());
                }
            }
            SampleFormat::Int16 => {
                for &s in samples {
                    self.buf.extend_from_slice(&(self.quant.sample(s) as i16).to_le_bytes());
                }
            }
            SampleFormat::Int24 => {
                for &s in samples {
                    self.buf.extend_from_slice(&self.quant.sample(s).to_le_bytes()[..3]);
                }
            }
        }
        self.data_bytes += self.buf.len() as u64;
        self.out.write_all(&self.buf)
    }

    fn finish(mut self: Box<Self>) -> io::Result<()> {
        let data = u32::try_from(self.data_bytes).map_err(|_| io::Error::other("WAV files are limited to 4 GB"))?;
        // a data chunk of odd length gets a pad byte
        if data % 2 == 1 {
            self.out.write_all(&[0])?;
        }
        let riff = (self.header_len() - 8) as u32 + data + data % 2;
        let header_len = self.header_len();
        let float = self.format == SampleFormat::Float32;
        let channels = self.channels as u32;
        let out = &mut self.out;
        out.seek(SeekFrom::Start(4))?;
        out.write_all(&riff.to_le_bytes())?;
        if float {
            // fact chunk: the number of frames
            out.seek(SeekFrom::Start(46))?;
            out.write_all(&(data / (4 * channels)).to_le_bytes())?;
        }
        out.seek(SeekFrom::Start(header_len - 4))?;
        out.write_all(&data.to_le_bytes())?;
        out.flush()
    }
}
