//! State published by the real-time thread for the UI (lock-free).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

pub struct Shared {
    pos_bits: AtomicU64,
    stamp_ns: AtomicU64,
    speed_bits: AtomicU64,
    /// Extra delay between "computed" and "heard" (output buffer latency).
    latency_ns: AtomicU64,
    playing: AtomicBool,
    counting_in: AtomicBool,
    /// Incremented each time playback reaches the end.
    pub finished: AtomicU32,
    /// Incremented each time a loop wraps back to its start (one pass done).
    pub loop_passes: AtomicU32,
    /// Backend is able to make sound (e.g. SoundFont loaded).
    pub ready: AtomicBool,
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

impl Shared {
    pub fn new() -> Self {
        let _ = epoch();
        Shared {
            pos_bits: AtomicU64::new(0f64.to_bits()),
            stamp_ns: AtomicU64::new(0),
            speed_bits: AtomicU64::new(1f64.to_bits()),
            latency_ns: AtomicU64::new(0),
            playing: AtomicBool::new(false),
            counting_in: AtomicBool::new(false),
            finished: AtomicU32::new(0),
            loop_passes: AtomicU32::new(0),
            ready: AtomicBool::new(false),
        }
    }

    pub(crate) fn publish(&self, pos: f64, playing: bool, speed: f64, counting_in: bool) {
        let now = epoch().elapsed().as_nanos() as u64;
        self.pos_bits.store(pos.to_bits(), Ordering::Relaxed);
        self.speed_bits.store(speed.to_bits(), Ordering::Relaxed);
        self.playing.store(playing, Ordering::Relaxed);
        self.counting_in.store(counting_in, Ordering::Relaxed);
        self.stamp_ns.store(now, Ordering::Release);
    }

    pub(crate) fn set_latency(&self, seconds: f64) {
        self.latency_ns.store((seconds.max(0.0) * 1e9) as u64, Ordering::Relaxed);
    }

    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }

    pub fn is_counting_in(&self) -> bool {
        self.counting_in.load(Ordering::Relaxed)
    }

    /// Position the listener is hearing *now*: the last published position,
    /// extrapolated by elapsed time and corrected for output latency, so the
    /// UI cursor moves smoothly at display rate and stays in sync with sound.
    pub fn heard_position(&self) -> f64 {
        let stamp = self.stamp_ns.load(Ordering::Acquire);
        let pos = f64::from_bits(self.pos_bits.load(Ordering::Relaxed));
        if !self.is_playing() || self.is_counting_in() {
            return pos;
        }
        let speed = f64::from_bits(self.speed_bits.load(Ordering::Relaxed));
        let now = epoch().elapsed().as_nanos() as u64;
        let latency = self.latency_ns.load(Ordering::Relaxed);
        let dt = (now as f64 - stamp as f64 - latency as f64) / 1e9;
        // never extrapolate further than a reasonable block length
        (pos + dt.clamp(-0.5, 0.1) * speed).max(0.0)
    }
}
