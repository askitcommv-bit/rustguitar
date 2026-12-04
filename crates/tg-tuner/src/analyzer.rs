//! The complete analysis pipeline, independent of any audio device.
//!
//! mono samples → level meter / digital-silence check → decimation (above
//! 50 kHz) → 18 Hz high-pass → history → every 20 ms: gate and onset → NSDF
//! detector with octave check → octave guard → phase refinement → tracker →
//! [`Reading`].
//!
//! The live tuner runs exactly this on its worker thread; tests and offline
//! tools can feed it recorded or synthetic audio at any speed.

use crate::detector::Detector;
use crate::filters::{Decimator, HighPass};
use crate::reading::{PitchState, Reading};
use crate::refine::{MAX_SPAN_SECONDS, Refiner};
use crate::settings::Settings;
use crate::tracker::{Candidate, Frame, Tracker};

/// Time between readings. 50 per second feels instant and gives the UI a
/// fresh value for most 60 Hz frames.
pub const HOP_SECONDS: f64 = 0.02;
/// High-pass corner: below the lowest supported string (27 Hz) but high
/// enough to kill DC and handling rumble.
const HIGH_PASS_HZ: f64 = 18.0;
/// The adaptive gate opens this far above the measured noise floor...
const GATE_ABOVE_FLOOR_DB: f64 = 14.0;
/// ...but never demands more than this (a loud room must not lock out a
/// normally played string).
const GATE_CEILING_DB: f64 = -40.0;
/// Gate closes this much below where it opened (no chatter on decays).
const GATE_HYSTERESIS_DB: f64 = 4.0;
/// How fast the noise-floor estimate may rise while a note shows (dB/s),
/// and while nothing does. It falls instantly.
const FLOOR_RISE_DB_PER_S: f64 = 1.0;
const FLOOR_RISE_IDLE_DB_PER_S: f64 = 6.0;
/// Level jump over the last 3 frames that counts as a new pluck.
const ONSET_DB: f64 = 6.0;
/// Frames after an onset during which no new onset is reported (60 ms).
const ONSET_REFRACTORY_FRAMES: u32 = 3;
/// Refinement must agree with the NSDF within this many cents, otherwise the
/// pitch moved during the span (peg turning) and the NSDF value is fresher.
/// Generous enough for the NSDF's inharmonicity bias on very stiff strings
/// (~5.5 cents on a low B with B = 4e-4, ~8 cents on some sampled steel
/// strings).
const REFINE_AGREE_CENTS: f64 = 15.0;
/// How fast the per-note NSDF bias estimate follows new measurements.
const BIAS_LEARN_RATE: f64 = 0.3;
const DIGITAL_SILENCE_SECONDS: f64 = 2.0;
/// Release of the decay envelope (dB/s); slower than any string's natural
/// decay rate that matters while tuning, faster than room/effect tails.
const ENVELOPE_RELEASE_DB_PER_S: f64 = 6.0;
/// Frames this far below the decay envelope are a tail, not a note.
const TAIL_DB: f64 = 30.0;

pub struct Analyzer {
    settings: Settings,
    fs_in: f64,
    fs: f64,
    decim: Decimator,
    hp: HighPass,
    hist: Vec<f64>,
    hist_pos: usize,
    hist_filled: usize,
    hop: usize,
    hop_count: usize,
    detector: Detector,
    refiner: Refiner,
    tracker: Tracker,
    frame: Vec<f64>,
    span_buf: Vec<f64>,
    lvl_sum: f64,
    lvl_peak: f64,
    lvl_n: usize,
    zero_run: u64,
    noise_floor: f64,
    gate_open: bool,
    recent_levels: [f64; 3],
    stable_samples: usize,
    refined: bool,
    /// Phase-refined minus NSDF pitch of the current note (cents): the
    /// string's inharmonicity bias, learned while both are available.
    nsdf_bias: Option<f64>,
    /// Analysis samples since the last onset, while shorter than the window.
    onset_age: Option<usize>,
    since_onset: u32,
    peak_env: f64,
    reading: Reading,
}

impl Analyzer {
    /// An analyzer for mono input at `sample_rate` Hz.
    pub fn new(sample_rate: u32, settings: Settings) -> Self {
        let settings = settings.sanitized();
        let fs_in = sample_rate.max(1000) as f64;
        let factor = Decimator::factor_for(fs_in);
        let fs = fs_in / factor as f64;
        let hop = (fs * HOP_SECONDS).round() as usize;
        let detector = Detector::new(fs, settings.min_hz as f64, settings.max_hz as f64);
        let mut a = Analyzer {
            settings,
            fs_in,
            fs,
            decim: Decimator::new(factor),
            hp: HighPass::new(fs, HIGH_PASS_HZ),
            hist: Vec::new(),
            hist_pos: 0,
            hist_filled: 0,
            hop,
            hop_count: 0,
            frame: Vec::new(),
            span_buf: Vec::new(),
            detector,
            refiner: Refiner::new(fs),
            tracker: Tracker::new(hop as f64 / fs, settings.hold_ms),
            lvl_sum: 0.0,
            lvl_peak: 0.0,
            lvl_n: 0,
            zero_run: 0,
            // Starts high: the first real frame pulls it down to the room level.
            noise_floor: 0.0,
            gate_open: false,
            recent_levels: [-120.0; 3],
            stable_samples: 0,
            refined: false,
            nsdf_bias: None,
            onset_age: None,
            since_onset: u32::MAX,
            peak_env: -120.0,
            reading: Reading { reference_a4: settings.reference_a4, ..Default::default() },
        };
        a.size_buffers();
        a
    }

    fn size_buffers(&mut self) {
        let w = self.detector.window_len();
        let span = (MAX_SPAN_SECONDS * self.fs).ceil() as usize + 1;
        self.hist = vec![0.0; w.max(span) + self.hop];
        self.hist_pos = 0;
        self.hist_filled = 0;
        self.onset_age = None;
        self.frame = vec![0.0; w];
        self.span_buf = Vec::with_capacity(span);
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    /// Apply new settings. Changing the frequency range rebuilds the window
    /// (a short gap of ~0.1 s); everything else applies on the next frame.
    pub fn set_settings(&mut self, settings: Settings) {
        let s = settings.sanitized();
        let old = self.settings;
        self.settings = s;
        if s.reference_a4 != old.reference_a4 {
            self.tracker.shift(12.0 * (old.reference_a4 as f64 / s.reference_a4 as f64).log2());
            self.reading.reference_a4 = s.reference_a4;
        }
        if s.hold_ms != old.hold_ms {
            self.tracker.set_hold(s.hold_ms);
        }
        if s.min_hz != old.min_hz || s.max_hz != old.max_hz {
            self.detector = Detector::new(self.fs, s.min_hz as f64, s.max_hz as f64);
            self.size_buffers();
        }
    }

    /// Open-string notes of the instrument being tuned (string 1 first), for
    /// the octave guard. Empty slice = purely chromatic.
    pub fn set_targets(&mut self, open_strings: &[u8]) {
        self.tracker.set_targets(open_strings);
    }

    /// The newest reading.
    pub fn reading(&self) -> &Reading {
        &self.reading
    }

    /// Feed mono samples; `on_reading` is called for every completed
    /// analysis frame (every 20 ms of audio).
    pub fn push(&mut self, samples: &[f32], mut on_reading: impl FnMut(&Reading)) {
        for &s in samples {
            let x = if s.is_finite() { s as f64 } else { 0.0 };
            self.lvl_sum += x * x;
            self.lvl_peak = self.lvl_peak.max(x.abs());
            self.lvl_n += 1;
            if x == 0.0 {
                self.zero_run += 1;
            } else {
                self.zero_run = 0;
                self.reading.signal_seen = true;
            }
            let Some(d) = self.decim.push(x) else { continue };
            let y = self.hp.process(d);
            let cap = self.hist.len();
            self.hist[self.hist_pos] = y;
            self.hist_pos = (self.hist_pos + 1) % cap;
            self.hist_filled = (self.hist_filled + 1).min(cap);
            self.hop_count += 1;
            if self.hop_count >= self.hop {
                self.hop_count = 0;
                self.analyze();
                on_reading(&self.reading);
            }
        }
    }

    fn copy_last(hist: &[f64], pos: usize, out: &mut [f64]) {
        let cap = hist.len();
        let n = out.len();
        let start = (pos + cap - n) % cap;
        if start + n <= cap {
            out.copy_from_slice(&hist[start..start + n]);
        } else {
            let first = cap - start;
            out[..first].copy_from_slice(&hist[start..]);
            out[first..].copy_from_slice(&hist[..n - first]);
        }
    }

    fn analyze(&mut self) {
        let level_db = if self.lvl_n > 0 { to_db(self.lvl_sum / self.lvl_n as f64) } else { -120.0 };
        let peak_db = to_db(self.lvl_peak * self.lvl_peak);
        (self.lvl_sum, self.lvl_peak, self.lvl_n) = (0.0, 0.0, 0);
        let dt = self.hop as f64 / self.fs;

        // Adaptive gate. Exact digital silence (drivers often deliver a few
        // zero buffers at stream start) says nothing about the room. The
        // floor falls instantly; it rises slowly under a note (so a long
        // sustain keeps the gate open) and quickly when nothing is showing
        // (so a fan or hum stops holding the gate open within seconds).
        if level_db > -119.0 {
            if level_db < self.noise_floor {
                self.noise_floor = level_db;
            } else {
                let rise = if self.tracker.state() == PitchState::Silent { FLOOR_RISE_IDLE_DB_PER_S } else { FLOOR_RISE_DB_PER_S };
                self.noise_floor = (self.noise_floor + rise * dt).min(level_db);
            }
        }
        let thr = (self.settings.gate_db as f64).max((self.noise_floor + GATE_ABOVE_FLOOR_DB).min(GATE_CEILING_DB));
        self.gate_open = if self.gate_open { level_db > thr - GATE_HYSTERESIS_DB } else { level_db > thr };
        let quietest = self.recent_levels.iter().copied().fold(f64::INFINITY, f64::min);
        // The refractory period stops one attack from counting again on the
        // next hops (which are still far above the pre-pluck level).
        self.since_onset = self.since_onset.saturating_add(1);
        let onset = self.gate_open && level_db - quietest >= ONSET_DB && self.since_onset > ONSET_REFRACTORY_FRAMES;
        if onset {
            self.since_onset = 0;
        }
        self.recent_levels.rotate_left(1);
        self.recent_levels[2] = level_db;

        let a4 = self.settings.reference_a4 as f64;
        let mut frame = None;
        let mut frame_refined = false;
        // Samples of the window that belong to the current pluck: from the
        // start of the hop in which the onset was detected.
        let w = self.frame.len();
        if onset {
            self.onset_age = Some(self.hop);
        } else if let Some(age) = &mut self.onset_age {
            *age += self.hop;
        }
        if self.onset_age.is_some_and(|age| age >= w) {
            self.onset_age = None;
        }
        let valid = self.onset_age.unwrap_or(w).min(self.hist_filled);
        // Decay envelope: instant attack, slow release. A string fades slower
        // than the release and stays live; a reverb/delay/chorus tail or a
        // released note falls much faster and is cut off once it is far below
        // the envelope, before its weak, smeared pitch can drag the needle.
        self.peak_env = if level_db > self.peak_env { level_db } else { self.peak_env - ENVELOPE_RELEASE_DB_PER_S * dt };
        let dying = level_db < self.peak_env - TAIL_DB;
        if self.gate_open && valid > 0 && !dying {
            Self::copy_last(&self.hist, self.hist_pos, &mut self.frame);
            if let Some(p) = self.detector.detect(&self.frame, valid) {
                let cand = Candidate {
                    midi: hz_to_midi(p.freq, a4),
                    sub_support: p.sub_support,
                    sup_support: p.sup_support,
                    unfolded: p.folded_from.map(|(f, ratio)| (hz_to_midi(f, a4), ratio)),
                };
                let midi = self.tracker.resolve_octave(&cand, onset);
                let nsdf_hz = midi_to_hz(midi, a4);
                let mut hz = nsdf_hz;
                let mut rebase = false;
                // The bias belongs to the note on screen; frames of another
                // (not yet confirmed) pitch neither learn nor use it.
                let same_note = self.tracker.state() != PitchState::Silent && (midi - self.tracker.midi()).abs() <= 0.5;
                if let Some(span) = self.refiner.span(nsdf_hz, self.stable_samples)
                    && self.hist_filled >= span
                {
                    self.span_buf.resize(span, 0.0);
                    Self::copy_last(&self.hist, self.hist_pos, &mut self.span_buf);
                    if let Some(r) = self.refiner.refine(&self.span_buf, nsdf_hz, self.stable_samples) {
                        let bias = 1200.0 * (r / nsdf_hz).log2();
                        if bias.abs() <= REFINE_AGREE_CENTS {
                            hz = r;
                            frame_refined = true;
                            if same_note {
                                rebase = self.nsdf_bias.is_none();
                                self.nsdf_bias = Some(match self.nsdf_bias {
                                    Some(b) => b + BIAS_LEARN_RATE * (bias - b),
                                    None => bias,
                                });
                            }
                        }
                    }
                }
                // Not refined this frame, but the note's bias is known: apply
                // it so the display does not step back and forth between the
                // NSDF and the phase measurement.
                if !frame_refined
                    && same_note
                    && let Some(b) = self.nsdf_bias
                {
                    hz = nsdf_hz * 2f64.powf(b / 1200.0);
                }
                frame = Some(Frame { midi: hz_to_midi(hz, a4), clarity: p.clarity, rebase });
            }
        }
        let upd = self.tracker.update(self.gate_open, onset, frame);
        if upd.new_note {
            self.nsdf_bias = None;
        }
        if onset || upd.new_note {
            self.stable_samples = 0;
        } else {
            self.stable_samples += self.hop;
        }
        if upd.accepted {
            self.refined = frame_refined;
        }

        let r = &mut self.reading;
        r.state = self.tracker.state();
        if r.state == PitchState::Silent {
            r.frequency = 0.0;
            r.midi = 0.0;
            r.note = 0;
            r.cents = 0.0;
            r.clarity = 0.0;
            r.refined = false;
            self.refined = false;
        } else {
            let y = self.tracker.midi();
            let note = self.tracker.note().clamp(0, 127);
            r.midi = y as f32;
            r.note = note as u8;
            r.cents = ((y - note as f64) * 100.0) as f32;
            r.frequency = midi_to_hz(y, a4) as f32;
            r.clarity = self.tracker.clarity() as f32;
            r.refined = self.refined;
        }
        r.cents_raw = match (upd.accepted, frame) {
            (true, Some(f)) => Some(((f.midi - r.note as f64) * 100.0) as f32),
            _ => None,
        };
        r.level_db = level_db as f32;
        r.peak_db = peak_db as f32;
        r.digital_silence = self.zero_run as f64 >= DIGITAL_SILENCE_SECONDS * self.fs_in;
        r.reference_a4 = self.settings.reference_a4;
        r.seq = r.seq.wrapping_add(1);
    }
}

fn to_db(power: f64) -> f64 {
    if power > 1e-12 { (10.0 * power.log10()).max(-120.0) } else { -120.0 }
}

fn hz_to_midi(hz: f64, a4: f64) -> f64 {
    69.0 + 12.0 * (hz / a4).log2()
}

fn midi_to_hz(midi: f64, a4: f64) -> f64 {
    a4 * 2f64.powf((midi - 69.0) / 12.0)
}
