//! FLAC encoder: fixed-size blocks of 4096 frames, each channel coded as a
//! constant (silence costs a few bytes per block, which stems are full of),
//! with the best fixed polynomial predictor (orders 0-4) and partitioned Rice
//! residuals, or verbatim when that is smaller. Stereo picks the cheapest of
//! left/right, left/side, right/side and mid/side per block. That reaches
//! roughly `flac -5` on rendered music without LPC, in a few hundred lines.
//!
//! The STREAMINFO block (frame sizes, sample count, MD5 of the audio) is
//! rewritten when the stream finishes.

use crate::bits::BitWriter;
use crate::md5::Md5;
use crate::{AudioWriter, Quantizer, SampleFormat};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};

const BLOCK: usize = 4096;
const MAX_PARTITION_ORDER: u32 = 8;

pub struct FlacWriter<W: Write + Seek> {
    out: BufWriter<W>,
    bits: u32,
    channels: usize,
    sample_rate: u32,
    quant: Quantizer,
    /// Interleaved samples waiting for a full block.
    pending: Vec<i32>,
    frame_no: u64,
    total_frames: u64,
    md5: Md5,
    min_frame: u32,
    max_frame: u32,
    bw: BitWriter,
    // per-block scratch
    chan: Vec<Vec<i64>>,
    residual: Vec<i64>,
    md5_buf: Vec<u8>,
}

impl<W: Write + Seek> FlacWriter<W> {
    pub fn new(out: W, format: SampleFormat, sample_rate: u32, channels: u16) -> io::Result<Self> {
        if format == SampleFormat::Float32 {
            return Err(io::Error::other("FLAC stores 16- or 24-bit samples"));
        }
        if !(1..=8).contains(&channels) || sample_rate == 0 || sample_rate >= 1 << 20 {
            return Err(io::Error::other("unsupported FLAC channel count or sample rate"));
        }
        let bits = format.bits();
        let mut w = FlacWriter {
            out: BufWriter::with_capacity(1 << 16, out),
            bits,
            channels: channels as usize,
            sample_rate,
            quant: Quantizer::new(bits),
            pending: Vec::with_capacity(BLOCK * channels as usize * 2),
            frame_no: 0,
            total_frames: 0,
            md5: Md5::new(),
            min_frame: u32::MAX,
            max_frame: 0,
            bw: BitWriter::new(),
            chan: vec![Vec::with_capacity(BLOCK); channels as usize],
            residual: Vec::with_capacity(BLOCK),
            md5_buf: Vec::new(),
        };
        w.out.write_all(b"fLaC")?;
        let info = w.streaminfo([0; 16]);
        w.out.write_all(&info)?;
        Ok(w)
    }

    /// The metadata block header plus STREAMINFO (marked as the last block).
    fn streaminfo(&self, md5: [u8; 16]) -> Vec<u8> {
        let mut b = BitWriter::new();
        b.put(1, 1); // last metadata block
        b.put(0, 7); // STREAMINFO
        b.put(34, 24);
        let block = if self.total_frames >= BLOCK as u64 || self.frame_no > 1 { BLOCK as u64 } else { self.total_frames.max(16) };
        b.put(block, 16);
        b.put(block, 16);
        b.put(if self.min_frame == u32::MAX { 0 } else { self.min_frame as u64 }, 24);
        b.put(self.max_frame as u64, 24);
        b.put(self.sample_rate as u64, 20);
        b.put(self.channels as u64 - 1, 3);
        b.put(self.bits as u64 - 1, 5);
        b.put(self.total_frames >> 32, 4);
        b.put(self.total_frames & 0xFFFF_FFFF, 32);
        let mut out = b.bytes;
        out.extend_from_slice(&md5);
        out
    }

    fn encode_block(&mut self, frames: usize) -> io::Result<()> {
        let ch = self.channels;
        let bytes = (self.bits / 8) as usize;
        // MD5 over the little-endian interleaved samples
        self.md5_buf.clear();
        for &s in &self.pending[..frames * ch] {
            self.md5_buf.extend_from_slice(&s.to_le_bytes()[..bytes]);
        }
        self.md5.update(&self.md5_buf);
        for (c, v) in self.chan.iter_mut().enumerate() {
            v.clear();
            v.extend(self.pending[..frames * ch].iter().skip(c).step_by(ch).map(|&s| s as i64));
        }

        // stereo decorrelation: pick the cheapest pair
        let mut assignment = (ch - 1) as u64;
        let mut signals: Vec<(Vec<i64>, u32)> = Vec::with_capacity(ch);
        if ch == 2 {
            let (l, r) = (&self.chan[0], &self.chan[1]);
            let side: Vec<i64> = l.iter().zip(r).map(|(a, b)| a - b).collect();
            let mid: Vec<i64> = l.iter().zip(r).map(|(a, b)| (a + b) >> 1).collect();
            let (cl, cr, cs, cm) = (estimate(l), estimate(r), estimate(&side), estimate(&mid));
            let options = [(cl + cr, 1u64), (cl + cs, 8), (cr + cs, 9), (cm + cs, 10)];
            let best = options.iter().min_by_key(|o| o.0).expect("four options").1;
            assignment = best;
            let b = self.bits;
            signals = match best {
                8 => vec![(l.clone(), b), (side, b + 1)],
                9 => vec![(side, b + 1), (r.clone(), b)],
                10 => vec![(mid, b), (side, b + 1)],
                _ => vec![(l.clone(), b), (r.clone(), b)],
            };
        } else {
            for v in &self.chan {
                signals.push((v.clone(), self.bits));
            }
        }

        // frame header
        let bw = &mut self.bw;
        bw.clear();
        bw.put(0x3FFE, 14);
        bw.put(0, 1); // reserved
        bw.put(0, 1); // fixed block size
        let size_code = if frames == BLOCK { 12 } else { 7 };
        bw.put(size_code, 4);
        bw.put(0, 4); // sample rate: from STREAMINFO
        bw.put(assignment, 4);
        bw.put(if self.bits == 16 { 4 } else { 6 }, 3);
        bw.put(0, 1);
        put_utf8(bw, self.frame_no);
        if size_code == 7 {
            bw.put(frames as u64 - 1, 16);
        }
        let crc = crc8(&bw.bytes);
        bw.put(crc as u64, 8);

        for (signal, bits) in &signals {
            encode_subframe(bw, signal, *bits, &mut self.residual);
        }
        bw.align();
        let crc = crc16(&bw.bytes);
        bw.put(crc as u64, 16);

        let len = bw.bytes.len() as u32;
        self.min_frame = self.min_frame.min(len);
        self.max_frame = self.max_frame.max(len);
        self.out.write_all(&bw.bytes)?;
        self.frame_no += 1;
        self.total_frames += frames as u64;
        self.pending.drain(..frames * ch);
        Ok(())
    }
}

impl<W: Write + Seek> AudioWriter for FlacWriter<W> {
    fn write(&mut self, samples: &[f32]) -> io::Result<()> {
        for &s in samples {
            let q = self.quant.sample(s);
            self.pending.push(q);
        }
        while self.pending.len() >= BLOCK * self.channels {
            self.encode_block(BLOCK)?;
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> io::Result<()> {
        let rest = self.pending.len() / self.channels;
        if rest > 0 {
            self.encode_block(rest)?;
        }
        let md5 = std::mem::replace(&mut self.md5, Md5::new()).finish();
        let info = self.streaminfo(md5);
        self.out.seek(SeekFrom::Start(4))?;
        self.out.write_all(&info)?;
        self.out.flush()
    }
}

/// Fixed-predictor residual of `order` at sample `i` (i >= order).
#[inline]
fn residual(x: &[i64], i: usize, order: usize) -> i64 {
    match order {
        0 => x[i],
        1 => x[i] - x[i - 1],
        2 => x[i] - 2 * x[i - 1] + x[i - 2],
        3 => x[i] - 3 * x[i - 1] + 3 * x[i - 2] - x[i - 3],
        _ => x[i] - 4 * x[i - 1] + 6 * x[i - 2] - 4 * x[i - 3] + x[i - 4],
    }
}

/// Rough cost of a signal (best fixed order's absolute residual sum), to
/// choose the stereo mode.
fn estimate(x: &[i64]) -> u64 {
    (0..=4usize.min(x.len().saturating_sub(1)))
        .map(|o| (o..x.len()).map(|i| residual(x, i, o).unsigned_abs()).sum::<u64>())
        .min()
        .unwrap_or(0)
}

#[inline]
fn zigzag(r: i64) -> u64 {
    ((r << 1) ^ (r >> 63)) as u64
}

/// Bits to Rice-code `values` with parameter `k`.
fn rice_bits(values: &[u64], k: u32) -> u64 {
    values.iter().map(|&u| (u >> k) + 1 + k as u64).sum()
}

/// Best Rice parameter for `values` and its cost.
fn best_param(values: &[u64]) -> (u32, u64) {
    if values.is_empty() {
        return (0, 0);
    }
    let mean = values.iter().sum::<u64>() / values.len() as u64;
    let guess = if mean == 0 { 0 } else { 63 - mean.leading_zeros() };
    let mut best = (guess, rice_bits(values, guess));
    for k in [guess.saturating_sub(1), guess + 1, guess + 2] {
        if k <= 30 {
            let c = rice_bits(values, k);
            if c < best.1 {
                best = (k, c);
            }
        }
    }
    best
}

/// The partition order and per-partition parameters with the lowest cost.
fn plan_partitions(u: &[u64], n: usize, order: usize) -> (u32, Vec<u32>, u64) {
    let mut best: Option<(u32, Vec<u32>, u64)> = None;
    for po in 0..=MAX_PARTITION_ORDER {
        let parts = 1usize << po;
        if !n.is_multiple_of(parts) || n / parts <= order {
            break;
        }
        let plen = n / parts;
        let mut params = Vec::with_capacity(parts);
        let mut cost = 0u64;
        let mut start = 0;
        for p in 0..parts {
            let len = if p == 0 { plen - order } else { plen };
            let (k, c) = best_param(&u[start..start + len]);
            params.push(k);
            cost += c + 5;
            start += len;
        }
        if best.as_ref().is_none_or(|b| cost < b.2) {
            best = Some((po, params, cost));
        }
    }
    best.unwrap_or_else(|| {
        let (k, c) = best_param(u);
        (0, vec![k], c + 5)
    })
}

fn encode_subframe(bw: &mut BitWriter, x: &[i64], bits: u32, scratch: &mut Vec<i64>) {
    let n = x.len();
    // constant: digital silence and held DC
    if x.iter().all(|&v| v == x[0]) {
        bw.put(0, 1);
        bw.put(0, 6);
        bw.put(0, 1);
        bw.put_signed(x[0], bits);
        return;
    }
    // best fixed order by residual size
    let max_order = 4.min(n.saturating_sub(1));
    let order = (0..=max_order).min_by_key(|&o| (o..n).map(|i| residual(x, i, o).unsigned_abs()).sum::<u64>()).unwrap_or(0);
    scratch.clear();
    scratch.extend((order..n).map(|i| residual(x, i, order)));
    let u: Vec<u64> = scratch.iter().map(|&r| zigzag(r)).collect();
    let (po, params, cost) = plan_partitions(&u, n, order);
    let fixed_bits = 8 + order as u64 * bits as u64 + 6 + cost;
    let verbatim_bits = 8 + n as u64 * bits as u64;
    if verbatim_bits <= fixed_bits {
        bw.put(0, 1);
        bw.put(1, 6);
        bw.put(0, 1);
        for &v in x {
            bw.put_signed(v, bits);
        }
        return;
    }
    bw.put(0, 1);
    bw.put(0b001000 | order as u64, 6);
    bw.put(0, 1);
    for &v in &x[..order] {
        bw.put_signed(v, bits);
    }
    bw.put(1, 2); // Rice with 5-bit parameters
    bw.put(po as u64, 4);
    let plen = n >> po;
    let mut start = 0;
    for (p, &k) in params.iter().enumerate() {
        let len = if p == 0 { plen - order } else { plen };
        bw.put(k as u64, 5);
        for &v in &u[start..start + len] {
            bw.unary(v >> k);
            bw.put(v & ((1u64 << k) - 1), k);
        }
        start += len;
    }
}

/// Frame numbers are coded like UTF-8, extended to 36 bits.
fn put_utf8(bw: &mut BitWriter, v: u64) {
    if v < 0x80 {
        bw.put(v, 8);
        return;
    }
    let (len, first) = match v {
        _ if v < 0x800 => (2, 0xC0),
        _ if v < 0x1_0000 => (3, 0xE0),
        _ if v < 0x20_0000 => (4, 0xF0),
        _ if v < 0x400_0000 => (5, 0xF8),
        _ if v < 0x8000_0000 => (6, 0xFC),
        _ => (7, 0xFE),
    };
    let shift = 6 * (len - 1);
    bw.put(first | (v >> shift), 8);
    for i in (0..len - 1).rev() {
        bw.put(0x80 | ((v >> (6 * i)) & 0x3F), 8);
    }
}

fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 { (crc << 1) ^ 0x07 } else { crc << 1 };
        }
    }
    crc
}

fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x8005 } else { crc << 1 };
        }
    }
    crc
}
