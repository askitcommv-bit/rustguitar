//! Real-time playback.
//!
//! [`Player`] is the UI-side controller. It talks to the real-time side over
//! a lock-free ring buffer and reads position/state from atomics, so the UI
//! never blocks the audio thread and vice versa.

mod command;
mod engine;
pub mod export;
mod midiport;
mod mixer;
pub mod offline;
mod shared;
mod synth;
mod trainer;

pub use command::{Command, CountIn};
pub use engine::Engine;
pub use midiport::{is_loopback, is_system_synth, list_ports, system_synth_port};
pub use mixer::{AudioClip, AudioSet};
pub use shared::Shared;
pub use trainer::{Amount, SpeedRamp, Trainer};

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use synth::{AmpBus, AmpRack, Link, SynthBackend, SynthCommand};
use tg_midi::{MidiMessage, Sequence};

/// One amp bus specification: the MIDI channels routed into it, its tone
/// settings, and an optional custom cabinet impulse response (mono at output rate).
#[derive(Clone, Debug)]
pub struct ChannelAmpSpec {
    pub channels: Vec<u8>,
    pub settings: tg_amp::AmpSettings,
    pub cab_ir: Option<Arc<[f32]>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    /// Built-in SoundFont synthesizer on the default audio device.
    Synth { soundfont: PathBuf },
    /// A system MIDI output port (`None` = first available).
    MidiPort(Option<String>),
}

enum Backend {
    Synth(SynthBackend),
    // Held so the port thread lives as long as the backend is selected.
    Port(#[allow(dead_code)] midiport::MidiPortBackend),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Loading(String),
    Ready(String),
    Error(String),
}

type LoadedSynth = (Arc<rustysynth::SoundFont>, Box<rustysynth::Synthesizer>);

pub struct Player {
    backend: Option<Backend>,
    /// Loaded SoundFont kept on the UI thread to build amp-bus synths without reloading.
    soundfont: Option<Arc<rustysynth::SoundFont>>,
    /// Per-bus amp specs, re-applied when the SoundFont or output changes.
    amp_specs: Vec<ChannelAmpSpec>,
    /// Audio tracks and their origin, re-sent when the output changes.
    audio: (std::sync::Arc<[AudioClip]>, f64),
    link: Option<Link>,
    shared: Arc<Shared>,
    seq: Arc<Sequence>,
    speed: f64,
    loading: Option<mpsc::Receiver<Result<LoadedSynth, String>>>,
    status: Status,
    last_finished: u32,
}

impl Default for Player {
    fn default() -> Self {
        Self::new()
    }
}

impl Player {
    /// A player with no output yet; call [`Player::open`].
    pub fn new() -> Self {
        Player {
            backend: None,
            soundfont: None,
            amp_specs: Vec::new(),
            audio: (std::sync::Arc::from(Vec::new()), 0.0),
            link: None,
            shared: Arc::new(Shared::new()),
            seq: Arc::new(Sequence::default()),
            speed: 1.0,
            loading: None,
            status: Status::Loading("No output".into()),
            last_finished: 0,
        }
    }

    /// Open an output. For the synth, the audio stream starts at once and the
    /// SoundFont loads on a background thread; playback requested meanwhile
    /// starts as soon as it is ready.
    pub fn open(&mut self, output: &Output) {
        let pos = self.position();
        self.backend = None;
        self.soundfont = None;
        self.link = None;
        self.loading = None;
        self.shared = Arc::new(Shared::new());
        match output {
            Output::Synth { soundfont } => match SynthBackend::start(self.shared.clone()) {
                Ok((backend, link)) => {
                    let (tx, rx) = mpsc::channel();
                    let path = soundfont.clone();
                    let sr = backend.sample_rate;
                    std::thread::Builder::new()
                        .name("soundfont-loader".into())
                        .spawn(move || {
                            let _ = tx.send(SynthBackend::load_soundfont(&path, sr));
                        })
                        .ok();
                    self.status = Status::Loading(format!(
                        "Loading {} ...",
                        soundfont.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
                    ));
                    self.loading = Some(rx);
                    self.backend = Some(Backend::Synth(backend));
                    self.link = Some(link);
                }
                Err(e) => self.status = Status::Error(format!("Audio output: {e}")),
            },
            Output::MidiPort(name) => match midiport::MidiPortBackend::start(self.shared.clone(), name.as_deref()) {
                Ok((backend, link)) => {
                    self.status = Status::Ready(format!("MIDI: {}", backend.port_name));
                    self.backend = Some(Backend::Port(backend));
                    self.link = Some(link);
                }
                // with no port asked for, the message says what to do instead (get a SoundFont)
                Err(e) if name.is_none() => self.status = Status::Error(e),
                Err(e) => self.status = Status::Error(format!("MIDI output: {e}")),
            },
        }
        // Re-send the current performance to the new backend.
        let seq = self.seq.clone();
        self.send(Command::SetSequence { seq, position: Some(pos) });
        self.send(Command::SetSpeed(self.speed));
        self.resend_audio();
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// Call once per UI frame: finishes background loading and frees
    /// memory retired by the real-time thread. Returns true if playback
    /// reached the end since the last call.
    pub fn poll(&mut self) -> bool {
        if let Some(rx) = &self.loading
            && let Ok(result) = rx.try_recv()
        {
            self.loading = None;
            match result {
                Ok((sf, synth)) => {
                    self.soundfont = Some(sf);
                    if let Some(Backend::Synth(b)) = &mut self.backend {
                        let _ = b.synth_tx.push(SynthCommand::Install(synth));
                        self.status = Status::Ready(format!("Synth: {}", b.device_name));
                    }
                    self.resend_amps();
                }
                Err(e) => self.status = Status::Error(format!("SoundFont: {e}")),
            }
        }
        if let Some(link) = &mut self.link {
            while let Ok(g) = link.garbage_rx.pop() {
                drop(g);
            }
        }
        let f = self.shared.finished.load(Ordering::Acquire);
        let ended = f != self.last_finished;
        self.last_finished = f;
        ended
    }

    /// Configure per-channel guitar/bass amp buses on the built-in synth.
    pub fn set_channel_amps(&mut self, specs: Vec<ChannelAmpSpec>) {
        self.amp_specs = specs;
        self.resend_amps();
    }

    fn resend_amps(&mut self) {
        let (Some(sf), Some(Backend::Synth(b))) = (&self.soundfont, &mut self.backend) else { return };
        let sr = b.sample_rate;
        let mut buses = Vec::new();
        let mut channel_bus = [None; 16];
        for spec in &self.amp_specs {
            if !spec.settings.is_active() || spec.channels.is_empty() {
                continue;
            }
            // Disable SoundFont built-in reverb on amp buses so distortion stays crisp before our amp reverb.
            let Ok(synth) = SynthBackend::make_synth(sf, sr, false) else { continue };
            let amp = Box::new(tg_amp::AmpProcessor::new(spec.settings.clone(), sr, spec.cab_ir.clone()));
            let idx = buses.len();
            buses.push(AmpBus::new(synth, amp));
            for &ch in &spec.channels {
                if (ch as usize) < 16 {
                    channel_bus[ch as usize] = Some(idx);
                }
            }
        }
        let _ = b.synth_tx.push(SynthCommand::SetAmps(Box::new(AmpRack { buses, channel_bus })));
    }

    /// The audio tracks to play with the song (see [`Command::SetAudio`]).
    pub fn set_audio(&mut self, clips: Vec<AudioClip>, origin: f64) {
        self.audio = (clips.into(), origin);
        self.resend_audio();
    }

    /// Hand the audio tracks to the backend (with fresh stretchers built here,
    /// off the audio thread).
    fn resend_audio(&mut self) {
        let set = AudioSet::new(self.audio.0.to_vec());
        let origin = self.audio.1;
        self.send(Command::SetAudio { set: Box::new(set), origin });
    }

    /// The output's sample rate (audio tracks are decoded at it).
    pub fn sample_rate(&self) -> Option<u32> {
        match &self.backend {
            Some(Backend::Synth(b)) => Some(b.sample_rate),
            _ => None,
        }
    }

    /// Whether audio tracks can be heard (only the built-in synth mixes them).
    pub fn plays_audio(&self) -> bool {
        matches!(self.backend, Some(Backend::Synth(_)))
    }

    fn send(&mut self, cmd: Command) {
        if let Some(link) = &mut self.link
            && link.cmd_tx.push(cmd).is_err()
        {
            log::warn!("player command queue full; command dropped");
        }
    }

    pub fn sequence(&self) -> &Arc<Sequence> {
        &self.seq
    }

    /// Install a new performance, continuing at `position` (seconds in the new sequence).
    pub fn set_sequence(&mut self, seq: Arc<Sequence>, position: Option<f64>) {
        self.seq = seq.clone();
        self.send(Command::SetSequence { seq, position });
    }

    pub fn play(&mut self, from: Option<f64>, count_in: Option<CountIn>) {
        self.send(Command::Play { from, count_in });
    }

    pub fn pause(&mut self) {
        self.send(Command::Pause);
    }

    pub fn stop(&mut self) {
        self.send(Command::Stop);
    }

    pub fn seek(&mut self, seconds: f64) {
        self.send(Command::Seek(seconds));
    }

    pub fn set_speed(&mut self, speed: f64) {
        self.speed = speed;
        self.send(Command::SetSpeed(speed));
    }

    pub fn speed(&self) -> f64 {
        self.speed
    }

    pub fn set_metronome(&mut self, on: bool) {
        self.send(Command::SetMetronome(on));
    }

    /// Click loudness, 0.0 (silent) ..= 1.5, 1.0 = default. Applies at once.
    pub fn set_metronome_volume(&mut self, gain: f32) {
        self.send(Command::SetMetronomeVolume(gain));
    }

    pub fn set_loop(&mut self, range: Option<(f64, f64)>) {
        self.send(Command::SetLoop(range));
    }

    pub fn set_tracks(&mut self, enabled: Vec<bool>) {
        self.send(Command::SetTracks(Arc::from(enabled)));
    }

    /// Send a message right away (note preview, live mixer changes).
    pub fn send_now(&mut self, msg: MidiMessage) {
        self.send(Command::Immediate(msg));
    }

    pub fn panic(&mut self) {
        self.send(Command::Panic);
    }

    pub fn set_master_volume(&mut self, v: f32) {
        if let Some(Backend::Synth(b)) = &mut self.backend {
            let _ = b.synth_tx.push(SynthCommand::MasterVolume(v));
        }
    }

    pub fn is_playing(&self) -> bool {
        self.shared.is_playing()
    }

    /// Raw count of loop wraps since the output was opened. It restarts at 0
    /// when the output is reopened; [`Trainer`] copes with that.
    pub fn loop_passes(&self) -> u32 {
        self.shared.loop_passes.load(Ordering::Acquire)
    }

    pub fn is_counting_in(&self) -> bool {
        self.shared.is_counting_in()
    }

    pub fn is_ready(&self) -> bool {
        self.shared.ready.load(Ordering::Acquire)
    }

    /// Smoothed, latency-corrected position in seconds.
    pub fn position(&self) -> f64 {
        self.shared.heard_position()
    }
}
