//! Real-time guitar & bass amplifier, cabinet emulation / IR convolution and
//! stereo reverb DSP chain. Zero external dependencies and zero allocations on
//! the audio thread.

mod biquad;
mod reverb;

use std::sync::Arc;

use biquad::Biquad;
use reverb::StereoReverb;

/// Maximum taps kept for a loaded cabinet impulse response (~11.6 ms at 44.1 kHz,
/// covering the full body of standard guitar speaker IRs with zero latency).
pub const MAX_IR_SAMPLES: usize = 512;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AmpPreset {
    #[default]
    Off,
    Clean,
    Crunch,
    HighGain,
    Lead,
    Acoustic,
    Bass,
}

impl AmpPreset {
    pub const ALL: [AmpPreset; 7] =
        [AmpPreset::Off, AmpPreset::Clean, AmpPreset::Crunch, AmpPreset::HighGain, AmpPreset::Lead, AmpPreset::Acoustic, AmpPreset::Bass];

    pub fn label(self) -> &'static str {
        match self {
            AmpPreset::Off => "Off (SoundFont dry)",
            AmpPreset::Clean => "Clean combo",
            AmpPreset::Crunch => "British crunch",
            AmpPreset::HighGain => "Modern high-gain",
            AmpPreset::Lead => "Singing lead",
            AmpPreset::Acoustic => "Acoustic body",
            AmpPreset::Bass => "Bass amp",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            AmpPreset::Off => "Dry",
            AmpPreset::Clean => "Clean",
            AmpPreset::Crunch => "Crunch",
            AmpPreset::HighGain => "Hi-Gain",
            AmpPreset::Lead => "Lead",
            AmpPreset::Acoustic => "Acoustic",
            AmpPreset::Bass => "Bass",
        }
    }
}

/// Complete tone settings for one track's amp bus.
#[derive(Clone, Debug, PartialEq)]
pub struct AmpSettings {
    pub preset: AmpPreset,
    /// Preamp saturation amount (`0.0..=1.0`).
    pub drive: f32,
    /// Low shelf EQ (`-1.0..=1.0`, ±10 dB).
    pub bass: f32,
    /// Midrange EQ (`-1.0..=1.0`, ±10 dB).
    pub mid: f32,
    /// Treble shelf EQ (`-1.0..=1.0`, ±10 dB).
    pub treble: f32,
    /// Upper-mid presence (`-1.0..=1.0`, ±6 dB).
    pub presence: f32,
    /// Speaker cabinet filter (or custom IR when attached).
    pub cab_enabled: bool,
    /// Stereo room/spring reverb wet mix (`0.0..=1.0`).
    pub reverb: f32,
    /// Output level trim (`0.0..=2.0`, default `1.0`).
    pub level: f32,
}

impl Default for AmpSettings {
    fn default() -> Self {
        Self::from_preset(AmpPreset::Off)
    }
}

impl AmpSettings {
    pub fn from_preset(preset: AmpPreset) -> Self {
        match preset {
            AmpPreset::Off => AmpSettings {
                preset,
                drive: 0.0,
                bass: 0.0,
                mid: 0.0,
                treble: 0.0,
                presence: 0.0,
                cab_enabled: false,
                reverb: 0.0,
                level: 1.0,
            },
            AmpPreset::Clean => AmpSettings {
                preset,
                drive: 0.14,
                bass: 0.15,
                mid: -0.05,
                treble: 0.25,
                presence: 0.15,
                cab_enabled: true,
                reverb: 0.18,
                level: 1.05,
            },
            AmpPreset::Crunch => AmpSettings {
                preset,
                drive: 0.52,
                bass: 0.10,
                mid: 0.30,
                treble: 0.20,
                presence: 0.25,
                cab_enabled: true,
                reverb: 0.12,
                level: 0.92,
            },
            AmpPreset::HighGain => AmpSettings {
                preset,
                drive: 0.85,
                bass: 0.20,
                mid: -0.15,
                treble: 0.35,
                presence: 0.35,
                cab_enabled: true,
                reverb: 0.08,
                level: 0.85,
            },
            AmpPreset::Lead => AmpSettings {
                preset,
                drive: 0.78,
                bass: 0.05,
                mid: 0.35,
                treble: 0.25,
                presence: 0.30,
                cab_enabled: true,
                reverb: 0.26,
                level: 0.90,
            },
            AmpPreset::Acoustic => AmpSettings {
                preset,
                drive: 0.0,
                bass: 0.20,
                mid: -0.10,
                treble: 0.30,
                presence: 0.20,
                cab_enabled: false,
                reverb: 0.22,
                level: 1.0,
            },
            AmpPreset::Bass => AmpSettings {
                preset,
                drive: 0.25,
                bass: 0.35,
                mid: 0.15,
                treble: -0.10,
                presence: 0.05,
                cab_enabled: true,
                reverb: 0.0,
                level: 1.05,
            },
        }
    }

    pub fn is_active(&self) -> bool {
        self.preset != AmpPreset::Off
    }
}

/// A mono cabinet impulse response, resampled to the target sample rate and
/// energy-normalized so switching IRs keeps a consistent output level.
#[derive(Clone, Debug)]
pub struct CabIr {
    pub name: String,
    pub samples: Arc<[f32]>,
}

impl CabIr {
    /// Build a normalized cabinet IR from mono samples at `src_rate`, resampled
    /// linearly to `dst_rate` and truncated to [`MAX_IR_SAMPLES`].
    pub fn from_mono(name: impl Into<String>, mono: &[f32], src_rate: u32, dst_rate: u32) -> Option<Self> {
        if mono.is_empty() || src_rate == 0 || dst_rate == 0 {
            return None;
        }
        let ratio = src_rate as f64 / dst_rate as f64;
        let out_len = ((mono.len() as f64 / ratio).ceil() as usize).clamp(1, MAX_IR_SAMPLES);
        let mut ir = Vec::with_capacity(out_len);
        for i in 0..out_len {
            let pos = i as f64 * ratio;
            let idx = pos as usize;
            let frac = (pos - idx as f64) as f32;
            let a = mono.get(idx).copied().unwrap_or(0.0);
            let b = mono.get(idx + 1).copied().unwrap_or(a);
            ir.push(a + (b - a) * frac);
        }
        let energy: f32 = ir.iter().map(|s| s * s).sum::<f32>().sqrt();
        if energy > 1e-6 {
            // Normalize to unity RMS gain (~0.5 scale to leave headroom for guitar chords).
            let norm = 0.65 / energy;
            for s in &mut ir {
                *s *= norm;
            }
        }
        Some(CabIr { name: name.into(), samples: ir.into() })
    }
}

struct IrConvolver {
    ir: Arc<[f32]>,
    ring: Vec<f32>,
    pos: usize,
}

impl IrConvolver {
    fn new(ir: Arc<[f32]>) -> Self {
        let len = ir.len().max(1);
        IrConvolver { ir, ring: vec![0.0; len], pos: 0 }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let n = self.ring.len();
        self.ring[self.pos] = x;
        let mut acc = 0.0f32;
        let mut idx = self.pos;
        for &h in self.ir.iter() {
            acc += self.ring[idx] * h;
            if idx == 0 {
                idx = n - 1;
            } else {
                idx -= 1;
            }
        }
        self.pos += 1;
        if self.pos >= n {
            self.pos = 0;
        }
        acc
    }

    fn reset(&mut self) {
        self.ring.fill(0.0);
        self.pos = 0;
    }
}

struct MonoChannel {
    pre_hpf: Biquad,
    pre_mid_boost: Biquad,
    dc_prev_x: f32,
    dc_prev_y: f32,
    prev_in: f32,
    bass: Biquad,
    mid: Biquad,
    treble: Biquad,
    presence: Biquad,
    cab_hpf: Biquad,
    cab_thump: Biquad,
    cab_mid: Biquad,
    cab_lpf1: Biquad,
    cab_lpf2: Biquad,
    ir: Option<IrConvolver>,
}

impl MonoChannel {
    fn new(s: &AmpSettings, sr: f32, ir: Option<Arc<[f32]>>) -> Self {
        let is_bass = s.preset == AmpPreset::Bass;
        let is_high_gain = matches!(s.preset, AmpPreset::HighGain | AmpPreset::Lead);

        // Tight pre-HPF before distortion keeps palm mutes punchy instead of flubby.
        let pre_hpf = if is_high_gain {
            Biquad::highpass(sr, 115.0, 0.707)
        } else if s.preset == AmpPreset::Crunch {
            Biquad::highpass(sr, 85.0, 0.707)
        } else if is_bass {
            Biquad::highpass(sr, 35.0, 0.707)
        } else {
            Biquad::highpass(sr, 60.0, 0.707)
        };
        let pre_mid_boost = if is_high_gain {
            Biquad::peaking(sr, 950.0, 0.9, 4.5)
        } else if s.preset == AmpPreset::Crunch {
            Biquad::peaking(sr, 850.0, 0.8, 2.5)
        } else {
            Biquad::bypass()
        };

        let bass = Biquad::low_shelf(sr, if is_bass { 85.0 } else { 120.0 }, s.bass.clamp(-1.0, 1.0) * 10.0);
        let mid = Biquad::peaking(sr, if is_bass { 550.0 } else { 780.0 }, 0.85, s.mid.clamp(-1.0, 1.0) * 10.0);
        let treble = Biquad::high_shelf(sr, if is_bass { 2200.0 } else { 2800.0 }, s.treble.clamp(-1.0, 1.0) * 10.0);
        let presence = Biquad::peaking(sr, 4200.0, 1.1, s.presence.clamp(-1.0, 1.0) * 6.0);

        // Built-in cabinet voicing (4th-order lowpass around 4.8-5.4 kHz eliminates harsh aliasing/fizz).
        let (cab_hpf, cab_thump, cab_mid, cab_lpf1, cab_lpf2) = if is_bass {
            (
                Biquad::highpass(sr, 42.0, 0.8),
                Biquad::peaking(sr, 80.0, 1.2, 3.0),
                Biquad::peaking(sr, 900.0, 1.0, -2.0),
                Biquad::lowpass(sr, 3400.0, 0.75),
                Biquad::lowpass(sr, 3800.0, 0.707),
            )
        } else if s.preset == AmpPreset::Clean {
            (
                Biquad::highpass(sr, 75.0, 0.75),
                Biquad::peaking(sr, 130.0, 1.1, 2.0),
                Biquad::peaking(sr, 2400.0, 1.4, 2.5),
                Biquad::lowpass(sr, 5600.0, 0.75),
                Biquad::lowpass(sr, 6000.0, 0.707),
            )
        } else {
            // Classic 4x12 closed-back guitar cabinet voicing.
            (
                Biquad::highpass(sr, 82.0, 0.85),
                Biquad::peaking(sr, 115.0, 1.3, 3.2),
                Biquad::peaking(sr, 2100.0, 1.3, 2.8),
                Biquad::lowpass(sr, 4700.0, 0.8),
                Biquad::lowpass(sr, 5200.0, 0.707),
            )
        };

        MonoChannel {
            pre_hpf,
            pre_mid_boost,
            dc_prev_x: 0.0,
            dc_prev_y: 0.0,
            prev_in: 0.0,
            bass,
            mid,
            treble,
            presence,
            cab_hpf,
            cab_thump,
            cab_mid,
            cab_lpf1,
            cab_lpf2,
            ir: ir.map(IrConvolver::new),
        }
    }

    #[inline]
    fn shape_tube(x: f32, pre_gain: f32, asym: f32) -> f32 {
        // Stage 1: asymmetric triode soft clip
        let s1 = x * pre_gain + asym;
        let y1 = s1.tanh() - asym.tanh();
        // Stage 2: smoother power-amp saturation
        let s2 = y1 * (1.0 + pre_gain * 0.18);
        s2.tanh()
    }

    #[inline]
    fn process_sample(&mut self, x: f32, pre_gain: f32, asym: f32, drive_on: bool, cab_on: bool, level: f32) -> f32 {
        let mut v = self.pre_hpf.process(x);
        v = self.pre_mid_boost.process(v);

        if drive_on {
            // 2x oversampled waveshaping suppresses high-frequency foldover aliasing.
            let mid_x = 0.5 * (self.prev_in + v);
            self.prev_in = v;
            let o1 = Self::shape_tube(mid_x, pre_gain, asym);
            let o2 = Self::shape_tube(v, pre_gain, asym);
            v = 0.5 * (o1 + o2);
            // DC blocker removes offset introduced by asymmetric clipping.
            let dc_y = v - self.dc_prev_x + 0.995 * self.dc_prev_y;
            self.dc_prev_x = v;
            self.dc_prev_y = dc_y;
            v = dc_y;
        }

        // Tone stack
        v = self.bass.process(v);
        v = self.mid.process(v);
        v = self.treble.process(v);
        v = self.presence.process(v);

        // Cabinet emulation or custom IR
        if cab_on {
            if let Some(ir) = self.ir.as_mut() {
                v = ir.process(v);
            } else {
                v = self.cab_hpf.process(v);
                v = self.cab_thump.process(v);
                v = self.cab_mid.process(v);
                v = self.cab_lpf1.process(v);
                v = self.cab_lpf2.process(v);
            }
        }

        // Output trim + gentle safety soft clip
        let out = v * level;
        if out.abs() > 0.95 { out.tanh() } else { out }
    }

    fn reset(&mut self) {
        self.pre_hpf.reset();
        self.pre_mid_boost.reset();
        self.dc_prev_x = 0.0;
        self.dc_prev_y = 0.0;
        self.prev_in = 0.0;
        self.bass.reset();
        self.mid.reset();
        self.treble.reset();
        self.presence.reset();
        self.cab_hpf.reset();
        self.cab_thump.reset();
        self.cab_mid.reset();
        self.cab_lpf1.reset();
        self.cab_lpf2.reset();
        if let Some(ir) = self.ir.as_mut() {
            ir.reset();
        }
    }
}

/// Real-time stereo guitar/bass amp processor.
pub struct AmpProcessor {
    settings: AmpSettings,
    left: MonoChannel,
    right: MonoChannel,
    reverb: StereoReverb,
    pre_gain: f32,
    asym: f32,
}

impl AmpProcessor {
    pub fn new(settings: AmpSettings, sample_rate: u32, custom_ir: Option<Arc<[f32]>>) -> Self {
        let sr = (sample_rate.max(8000)) as f32;
        let drive = settings.drive.clamp(0.0, 1.0);
        // Exponential drive curve: 1x at 0.0 up to ~28x at 1.0
        let pre_gain = if drive > 0.005 { 1.0 + 27.0 * drive * drive } else { 1.0 };
        let asym = drive * 0.22;
        AmpProcessor {
            left: MonoChannel::new(&settings, sr, custom_ir.clone()),
            right: MonoChannel::new(&settings, sr, custom_ir),
            reverb: StereoReverb::new(sample_rate.max(8000)),
            settings,
            pre_gain,
            asym,
        }
    }

    pub fn settings(&self) -> &AmpSettings {
        &self.settings
    }

    pub fn is_active(&self) -> bool {
        self.settings.is_active()
    }

    /// Process stereo buffers in place. Zero allocations; safe for real-time audio callbacks.
    pub fn process_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        if !self.settings.is_active() {
            return;
        }
        let n = left.len().min(right.len());
        let drive_on = self.settings.drive > 0.005;
        let cab_on = self.settings.cab_enabled;
        let level = self.settings.level.clamp(0.0, 2.0);
        let rev = self.settings.reverb.clamp(0.0, 1.0);

        for i in 0..n {
            let l = self.left.process_sample(left[i], self.pre_gain, self.asym, drive_on, cab_on, level);
            let r = self.right.process_sample(right[i], self.pre_gain, self.asym, drive_on, cab_on, level);
            if rev > 0.005 {
                let (rl, rr) = self.reverb.process(l, r, rev);
                left[i] = rl;
                right[i] = rr;
            } else {
                left[i] = l;
                right[i] = r;
            }
        }
    }

    pub fn reset(&mut self) {
        self.left.reset();
        self.right.reset();
        self.reverb.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    #[test]
    fn off_preset_is_bit_exact_bypass() {
        let mut amp = AmpProcessor::new(AmpSettings::from_preset(AmpPreset::Off), 44_100, None);
        let orig = [0.1, -0.25, 0.5, -0.75];
        let mut l = orig;
        let mut r = orig;
        amp.process_stereo(&mut l, &mut r);
        assert_eq!(l, orig);
        assert_eq!(r, orig);
    }

    #[test]
    fn all_presets_stay_finite_and_bounded() {
        for preset in AmpPreset::ALL {
            let mut amp = AmpProcessor::new(AmpSettings::from_preset(preset), 48_000, None);
            let mut l: Vec<f32> = (0..4096).map(|i| (TAU * 220.0 * i as f32 / 48_000.0).sin() * 0.5).collect();
            let mut r = l.clone();
            amp.process_stereo(&mut l, &mut r);
            assert!(l.iter().chain(r.iter()).all(|v| v.is_finite() && v.abs() <= 2.0), "{preset:?} unstable");
        }
    }

    #[test]
    fn cabinet_attenuates_high_frequency_fizz() {
        let mut s = AmpSettings::from_preset(AmpPreset::HighGain);
        s.drive = 0.0;
        s.reverb = 0.0;
        s.bass = 0.0;
        s.mid = 0.0;
        s.treble = 0.0;
        s.presence = 0.0;
        let sr = 44_100;
        let measure = |freq: f32| {
            let mut amp = AmpProcessor::new(s.clone(), sr, None);
            let mut l: Vec<f32> = (0..2048).map(|i| (TAU * freq * i as f32 / sr as f32).sin() * 0.3).collect();
            let mut r = l.clone();
            amp.process_stereo(&mut l, &mut r);
            l[1024..].iter().map(|v| v * v).sum::<f32>().sqrt()
        };
        let rms_mid = measure(440.0);
        let rms_fizz = measure(12_000.0);
        assert!(rms_mid > rms_fizz * 10.0, "cab must roll off 12 kHz fizz: mid={rms_mid}, fizz={rms_fizz}");
    }

    #[test]
    fn custom_cab_ir_convolves_impulse() {
        let ir = CabIr::from_mono("test", &[1.0, 0.5, 0.25], 44_100, 44_100).unwrap();
        let mut s = AmpSettings::from_preset(AmpPreset::Clean);
        s.drive = 0.0;
        s.reverb = 0.0;
        s.bass = 0.0;
        s.mid = 0.0;
        s.treble = 0.0;
        s.presence = 0.0;
        s.level = 1.0;
        let mut amp = AmpProcessor::new(s, 44_100, Some(ir.samples));
        let mut l = vec![0.0; 16];
        l[0] = 0.5;
        let mut r = l.clone();
        amp.process_stereo(&mut l, &mut r);
        assert!(l[0].abs() > 0.1 && l[1].abs() > 0.05 && l[2].abs() > 0.02);
    }
}
