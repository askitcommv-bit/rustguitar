//! Built-in synthesizer backend: rustysynth (SoundFont 2) rendered inside
//! the cpal audio callback. The engine runs *in* the callback, so every event
//! is applied at its exact sample position; there is no timer thread at all.

use crate::command::Command;
use crate::engine::Engine;
use crate::shared::Shared;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tg_midi::{MidiMessage, Sequence};

/// One amp-processed synth bus (one or more MIDI channels routed through one
/// shared-SoundFont synthesizer and one [`tg_amp::AmpProcessor`]).
pub(crate) struct AmpBus {
    pub synth: Box<Synthesizer>,
    pub amp: Box<tg_amp::AmpProcessor>,
    left: Vec<f32>,
    right: Vec<f32>,
}

impl AmpBus {
    pub fn new(synth: Box<Synthesizer>, amp: Box<tg_amp::AmpProcessor>) -> Self {
        AmpBus { synth, amp, left: vec![0.0; 8192], right: vec![0.0; 8192] }
    }
}

/// Complete channel-to-amp-bus routing table, built on the UI thread and
/// swapped atomically into the audio callback.
pub(crate) struct AmpRack {
    pub buses: Vec<AmpBus>,
    pub channel_bus: [Option<usize>; 16],
}

pub(crate) enum SynthCommand {
    Install(Box<Synthesizer>),
    SetAmps(Box<AmpRack>),
    MasterVolume(f32),
}

/// Allocations retired by the real-time thread; they are only carried
/// back so that freeing them happens on the UI thread.
#[allow(dead_code)]
pub(crate) struct Garbage {
    pub seqs: Vec<Arc<Sequence>>,
    pub synth: Option<Box<Synthesizer>>,
    pub amps: Option<Box<AmpRack>>,
    pub audio: Option<crate::AudioSet>,
}

pub struct SynthBackend {
    _stream: cpal::Stream,
    pub(crate) synth_tx: rtrb::Producer<SynthCommand>,
    pub sample_rate: u32,
    pub device_name: String,
}

const MAX_EVENTS_PER_BLOCK: usize = 8192;

/// Endpoints the controller keeps to talk to a running backend.
pub(crate) struct Link {
    pub cmd_tx: rtrb::Producer<Command>,
    pub garbage_rx: rtrb::Consumer<Garbage>,
}

pub(crate) fn rings() -> (Link, rtrb::Consumer<Command>, rtrb::Producer<Garbage>) {
    let (cmd_tx, cmd_rx) = rtrb::RingBuffer::new(512);
    let (garbage_tx, garbage_rx) = rtrb::RingBuffer::new(64);
    (Link { cmd_tx, garbage_rx }, cmd_rx, garbage_tx)
}

impl SynthBackend {
    pub(crate) fn start(shared: Arc<Shared>) -> Result<(SynthBackend, Link), String> {
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or("no audio output device")?;
        let device_name = device.description().map(|d| d.to_string()).unwrap_or_else(|_| "Default output".into());
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.config();
        let sample_rate = config.sample_rate;
        // Ask for a short buffer (~5 ms) for low input-to-sound latency;
        // fall back to the device default if the driver refuses.
        let fixed = cpal::StreamConfig { buffer_size: cpal::BufferSize::Fixed((sample_rate / 200).max(64)), ..config };
        let mut last_err = String::new();
        for cfg in [fixed, config] {
            let (link, cmd_rx, garbage_tx) = rings();
            let (synth_tx, synth_rx) = rtrb::RingBuffer::<SynthCommand>::new(16);
            let state = AudioState::new(shared.clone(), cmd_rx, synth_rx, garbage_tx, cfg.channels as usize, sample_rate);
            match build_stream(&device, cfg, format, state).and_then(|s| s.play().map(|_| s).map_err(|e| e.to_string())) {
                Ok(stream) => return Ok((SynthBackend { _stream: stream, synth_tx, sample_rate, device_name }, link)),
                Err(e) => {
                    log::warn!("audio stream config refused: {e}");
                    last_err = e;
                }
            }
        }
        Err(last_err)
    }

    /// Parse a SoundFont and build a synthesizer for this output (call off
    /// the UI thread: a large SoundFont takes a moment).
    pub fn load_soundfont(path: &Path, sample_rate: u32) -> Result<(Arc<SoundFont>, Box<Synthesizer>), String> {
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut reader = std::io::BufReader::with_capacity(1 << 20, file);
        let sf = Arc::new(SoundFont::new(&mut reader).map_err(|e| format!("{e:?}"))?);
        let synth = Self::make_synth(&sf, sample_rate, true)?;
        Ok((sf, synth))
    }

    pub fn make_synth(sf: &Arc<SoundFont>, sample_rate: u32, reverb_and_chorus: bool) -> Result<Box<Synthesizer>, String> {
        let mut settings = SynthesizerSettings::new(sample_rate as i32);
        settings.maximum_polyphony = 128;
        settings.enable_reverb_and_chorus = reverb_and_chorus;
        let synth = Synthesizer::new(sf, &settings).map_err(|e| format!("{e:?}"))?;
        Ok(Box::new(synth))
    }
}

fn build_stream(
    device: &cpal::Device,
    cfg: cpal::StreamConfig,
    format: cpal::SampleFormat,
    mut state: AudioState,
) -> Result<cpal::Stream, String> {
    let err_fn = |e| log::error!("audio stream error: {e}");
    macro_rules! build {
        ($t:ty, $conv:expr) => {
            device.build_output_stream::<$t, _, _>(
                cfg,
                move |data: &mut [$t], info: &cpal::OutputCallbackInfo| {
                    let ts = info.timestamp();
                    state.shared.set_latency(ts.playback.duration_since(ts.callback).as_secs_f64());
                    state.render(data.len(), |i, v| data[i] = $conv(v));
                },
                err_fn,
                None,
            )
        };
    }
    let r = match format {
        cpal::SampleFormat::F32 => build!(f32, |v: f32| v),
        cpal::SampleFormat::I16 => build!(i16, |v: f32| (v.clamp(-1.0, 1.0) * i16::MAX as f32) as i16),
        cpal::SampleFormat::U16 => build!(u16, |v: f32| ((v.clamp(-1.0, 1.0) * 0.5 + 0.5) * u16::MAX as f32) as u16),
        cpal::SampleFormat::I32 => build!(i32, |v: f32| (v.clamp(-1.0, 1.0) as f64 * i32::MAX as f64) as i32),
        other => return Err(format!("unsupported sample format {other:?}")),
    };
    r.map_err(|e| e.to_string())
}

struct AudioState {
    shared: Arc<Shared>,
    engine: Engine,
    synth: Option<Box<Synthesizer>>,
    amps: Option<Box<AmpRack>>,
    cmd_rx: rtrb::Consumer<Command>,
    synth_rx: rtrb::Consumer<SynthCommand>,
    garbage_tx: rtrb::Producer<Garbage>,
    channels: usize,
    sample_rate: f64,
    left: Vec<f32>,
    right: Vec<f32>,
    pending: Vec<(usize, MidiMessage)>,
    master_volume: f32,
    mixer: crate::mixer::Mixer,
}

impl AudioState {
    fn new(
        shared: Arc<Shared>,
        cmd_rx: rtrb::Consumer<Command>,
        synth_rx: rtrb::Consumer<SynthCommand>,
        garbage_tx: rtrb::Producer<Garbage>,
        channels: usize,
        sample_rate: u32,
    ) -> Self {
        AudioState {
            engine: Engine::new(shared.clone()),
            shared,
            synth: None,
            amps: None,
            cmd_rx,
            synth_rx,
            garbage_tx,
            channels: channels.max(1),
            sample_rate: sample_rate as f64,
            left: vec![0.0; 8192],
            right: vec![0.0; 8192],
            pending: Vec::with_capacity(MAX_EVENTS_PER_BLOCK),
            master_volume: 0.6,
            mixer: crate::mixer::Mixer::new(),
        }
    }

    fn send(synth: &mut Synthesizer, m: &MidiMessage) {
        let (b, _) = m.to_bytes();
        let channel = (b[0] & 0x0F) as i32;
        let command = (b[0] & 0xF0) as i32;
        synth.process_midi_message(channel, command, b[1] as i32, b[2] as i32);
    }

    fn render(&mut self, samples: usize, mut write: impl FnMut(usize, f32)) {
        let frames = samples / self.channels;
        // Backend commands (new synth / amps / volume).
        let mut chased_msgs: Vec<MidiMessage> = Vec::new();
        while let Ok(c) = self.synth_rx.pop() {
            match c {
                SynthCommand::Install(mut s) => {
                    s.set_master_volume(self.master_volume);
                    let old = self.synth.replace(s);
                    self.shared.ready.store(true, Ordering::Release);
                    let _ = self.garbage_tx.push(Garbage { seqs: Vec::new(), synth: old, amps: None, audio: None });
                    let pos = self.engine.position();
                    self.engine.apply(crate::command::Command::Seek(pos), &mut |_, m| chased_msgs.push(m));
                }
                SynthCommand::SetAmps(mut rack) => {
                    for bus in &mut rack.buses {
                        bus.synth.set_master_volume(self.master_volume);
                    }
                    let old = self.amps.replace(rack);
                    let _ = self.garbage_tx.push(Garbage { seqs: Vec::new(), synth: None, amps: old, audio: None });
                    let pos = self.engine.position();
                    self.engine.apply(crate::command::Command::Seek(pos), &mut |_, m| chased_msgs.push(m));
                }
                SynthCommand::MasterVolume(v) => {
                    self.master_volume = v;
                    if let Some(s) = self.synth.as_mut() {
                        s.set_master_volume(v);
                    }
                    if let Some(rack) = self.amps.as_mut() {
                        for bus in &mut rack.buses {
                            bus.synth.set_master_volume(v);
                        }
                    }
                }
            }
        }

        let sr = self.sample_rate;
        let pending = &mut self.pending;
        pending.clear();
        for m in chased_msgs {
            if pending.len() < MAX_EVENTS_PER_BLOCK {
                pending.push((0, m));
            }
        }
        let mut push = |off: f64, m: MidiMessage| {
            let frame = ((off * sr).round() as usize).min(frames.saturating_sub(1));
            if pending.len() < MAX_EVENTS_PER_BLOCK {
                pending.push((frame, m));
            }
        };
        while let Ok(cmd) = self.cmd_rx.pop() {
            match cmd {
                Command::SetAudio { set, origin } => {
                    let old = self.mixer.set(*set, origin);
                    let _ = self.garbage_tx.push(Garbage { seqs: Vec::new(), synth: None, amps: None, audio: Some(old) });
                }
                cmd => self.engine.apply(cmd, &mut push),
            }
        }
        // where the score is at the start of this block (the audio tracks follow it)
        let block_pos = self.engine.position();
        let audible = self.engine.is_playing() && !self.shared.is_counting_in();
        let speed = self.engine.speed();
        // Without a synthesizer we don't advance: pressing play before the
        // SoundFont finished loading starts as soon as it is ready instead of
        // silently running the song.
        if self.synth.is_some() {
            self.engine.advance(frames as f64 / sr, &mut push);
        }
        if !self.engine.garbage.is_empty() {
            let seqs = std::mem::take(&mut self.engine.garbage);
            if let Err(rtrb::PushError::Full(g)) = self.garbage_tx.push(Garbage { seqs, synth: None, amps: None, audio: None }) {
                self.engine.garbage = g.seqs; // try again next block
            }
        }

        let Some(synth) = self.synth.as_mut() else {
            for i in 0..samples {
                write(i, 0.0);
            }
            return;
        };
        if self.left.len() < frames {
            self.left.resize(frames, 0.0);
            self.right.resize(frames, 0.0);
        }
        // events are produced in time order; stable sort keeps same-frame order
        if pending.windows(2).any(|w| w[0].0 > w[1].0) {
            pending.sort_by_key(|p| p.0);
        }

        let has_amps = self.amps.as_ref().is_some_and(|r| !r.buses.is_empty());
        if !has_amps {
            let mut cursor = 0;
            for (frame, m) in pending.iter() {
                if *frame > cursor {
                    synth.render(&mut self.left[cursor..*frame], &mut self.right[cursor..*frame]);
                    cursor = *frame;
                }
                Self::send(synth, m);
            }
            if cursor < frames {
                synth.render(&mut self.left[cursor..frames], &mut self.right[cursor..frames]);
            }
        } else {
            let rack = self.amps.as_mut().expect("checked");
            for bus in &mut rack.buses {
                if bus.left.len() < frames {
                    bus.left.resize(frames, 0.0);
                    bus.right.resize(frames, 0.0);
                }
            }
            let mut cursor = 0;
            for (frame, m) in pending.iter() {
                if *frame > cursor {
                    synth.render(&mut self.left[cursor..*frame], &mut self.right[cursor..*frame]);
                    for bus in &mut rack.buses {
                        bus.synth.render(&mut bus.left[cursor..*frame], &mut bus.right[cursor..*frame]);
                    }
                    cursor = *frame;
                }
                let (b, _) = m.to_bytes();
                let ch = (b[0] & 0x0F) as usize;
                if let Some(bi) = rack.channel_bus[ch] {
                    Self::send(&mut rack.buses[bi].synth, m);
                } else {
                    Self::send(synth, m);
                }
            }
            if cursor < frames {
                synth.render(&mut self.left[cursor..frames], &mut self.right[cursor..frames]);
                for bus in &mut rack.buses {
                    bus.synth.render(&mut bus.left[cursor..frames], &mut bus.right[cursor..frames]);
                }
            }
            for bus in &mut rack.buses {
                bus.amp.process_stereo(&mut bus.left[..frames], &mut bus.right[..frames]);
                for f in 0..frames {
                    self.left[f] += bus.left[f];
                    self.right[f] += bus.right[f];
                }
            }
        }
        if !self.mixer.is_empty() {
            self.mixer.mix(&mut self.left[..frames], &mut self.right[..frames], sr, block_pos, speed, audible);
        }
        let ch = self.channels;
        for f in 0..frames {
            let (l, r) = (self.left[f], self.right[f]);
            let base = f * ch;
            if ch == 1 {
                write(base, (l + r) * 0.5);
            } else {
                write(base, l);
                write(base + 1, r);
                for extra in 2..ch {
                    write(base + extra, 0.0);
                }
            }
        }
    }
}
