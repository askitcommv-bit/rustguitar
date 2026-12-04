//! MSB-first bit writer for FLAC frames.

pub struct BitWriter {
    pub bytes: Vec<u8>,
    acc: u64,
    /// Bits in `acc` not yet flushed (0..8 after each write).
    n: u32,
}

impl BitWriter {
    pub fn new() -> Self {
        BitWriter { bytes: Vec::with_capacity(1 << 15), acc: 0, n: 0 }
    }

    pub fn clear(&mut self) {
        self.bytes.clear();
        self.acc = 0;
        self.n = 0;
    }

    /// Write the low `bits` bits of `v` (bits <= 32).
    #[inline]
    pub fn put(&mut self, v: u64, bits: u32) {
        debug_assert!(bits <= 32);
        if bits == 0 {
            return;
        }
        self.acc = (self.acc << bits) | (v & ((1u64 << bits) - 1));
        self.n += bits;
        while self.n >= 8 {
            self.n -= 8;
            self.bytes.push((self.acc >> self.n) as u8);
        }
    }

    /// A signed value in two's complement.
    #[inline]
    pub fn put_signed(&mut self, v: i64, bits: u32) {
        self.put(v as u64, bits);
    }

    /// `q` zeros then a one.
    #[inline]
    pub fn unary(&mut self, mut q: u64) {
        while q >= 32 {
            self.put(0, 32);
            q -= 32;
        }
        self.put(1, q as u32 + 1);
    }

    /// Pad with zeros to a byte boundary.
    pub fn align(&mut self) {
        if self.n > 0 {
            let pad = 8 - self.n;
            self.put(0, pad);
        }
    }
}
