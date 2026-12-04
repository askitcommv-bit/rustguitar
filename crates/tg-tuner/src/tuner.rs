//! The live tuner: a UI-side handle and a worker thread.
//!
//! The UI thread only ever does constant-time, non-blocking work: draining a
//! lock-free ring of readings and a channel of rare status events, and
//! pushing settings into a command ring. Everything that can take time
//! (enumerating devices, opening WASAPI, tearing a stream down, reconnecting,
//! the DSP) happens on the worker, which owns the cpal stream.

use crate::analyzer::Analyzer;
use crate::capture::{self, Capture, DeviceInfo, ERR_DENIED, ERR_DISCONNECTED, ERR_NONE, Input, InputDevice, channel_code};
use crate::privacy::microphone_access_blocked;
use crate::reading::Reading;
use crate::settings::{Channel, Settings, clamp_reference};
use crate::status::{Status, TunerError};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How often the worker drains the capture ring.
const POLL_INTERVAL: Duration = Duration::from_millis(5);
/// Pause between attempts to open an unavailable input.
const RETRY_INTERVAL: Duration = Duration::from_millis(1000);
/// No audio at all for this long means the driver stalled silently.
const STALL_TIMEOUT: Duration = Duration::from_millis(2000);

enum Command {
    Settings(Settings),
    Targets(Vec<u8>),
}

enum Event {
    Status(Status),
    Device(Option<DeviceInfo>),
    Devices(Vec<InputDevice>),
}

/// A running tuner. Create it when the tuner window opens, call
/// [`Tuner::poll`] every frame, drop it when the window closes.
///
/// Starting and stopping never block: [`Tuner::start`] returns at once and
/// the device opens in the background ([`Status::Opening`] meanwhile);
/// dropping signals the worker, which releases the microphone within about
/// 10 ms.
pub struct Tuner {
    quit: Arc<AtomicBool>,
    cmd_tx: rtrb::Producer<Command>,
    readings: rtrb::Consumer<Reading>,
    events: mpsc::Receiver<Event>,
    settings: Settings,
    reading: Reading,
    status: Status,
    device: Option<DeviceInfo>,
    devices: Vec<InputDevice>,
}

impl Tuner {
    /// Start listening on `input`. Returns immediately.
    pub fn start(input: Input, settings: Settings) -> Tuner {
        let settings = settings.sanitized();
        let quit = Arc::new(AtomicBool::new(false));
        let (cmd_tx, cmd_rx) = rtrb::RingBuffer::new(64);
        let (reading_tx, readings) = rtrb::RingBuffer::new(256);
        let (event_tx, events) = mpsc::channel();
        let worker = Worker { input, settings, targets: Vec::new(), quit: quit.clone(), cmd_rx, reading_tx, events: event_tx };
        let spawned = std::thread::Builder::new().name("tuner".into()).spawn(move || worker.run());
        let status = match spawned {
            Ok(_) => Status::Opening,
            Err(e) => Status::Error(TunerError::Other(format!("cannot start the tuner thread: {e}"))),
        };
        Tuner {
            quit,
            cmd_tx,
            readings,
            events,
            settings,
            reading: Reading { reference_a4: settings.reference_a4, ..Default::default() },
            status,
            device: None,
            devices: Vec::new(),
        }
    }

    /// Fetch the newest reading and any status change. Call once per UI
    /// frame; costs a few atomic operations and never blocks.
    pub fn poll(&mut self) -> &Reading {
        while let Ok(r) = self.readings.pop() {
            self.reading = r;
        }
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                Event::Status(s) => self.status = s,
                Event::Device(d) => self.device = d,
                Event::Devices(d) => self.devices = d,
            }
        }
        &self.reading
    }

    /// The reading fetched by the last [`Tuner::poll`].
    pub fn reading(&self) -> &Reading {
        &self.reading
    }

    /// Status as of the last [`Tuner::poll`].
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// The device in use (name, sample rate, channel count), once opened.
    pub fn device(&self) -> Option<&DeviceInfo> {
        self.device.as_ref()
    }

    /// Input devices, enumerated by the worker when the tuner started
    /// (empty until then).
    pub fn devices(&self) -> &[InputDevice] {
        &self.devices
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    /// Apply new settings (takes effect within one frame).
    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings.sanitized();
        self.send(Command::Settings(self.settings));
    }

    /// Set A4 (clamped to 415..=466 Hz).
    pub fn set_reference(&mut self, a4: f32) {
        self.set_settings(Settings { reference_a4: clamp_reference(a4), ..self.settings });
    }

    /// Choose the analysed channel without reopening the device.
    pub fn set_channel(&mut self, channel: Channel) {
        self.set_settings(Settings { channel, ..self.settings });
    }

    /// Open-string notes of the current track (string 1 first). Enables the
    /// octave guard, which resolves ambiguous octave readings (thin mics,
    /// bass strings) toward these strings. An empty slice turns it off.
    pub fn set_targets(&mut self, open_strings: &[u8]) {
        self.send(Command::Targets(open_strings.to_vec()));
    }

    fn send(&mut self, cmd: Command) {
        if self.cmd_tx.push(cmd).is_err() {
            log::warn!("tuner command queue full; command dropped");
        }
    }
}

impl Drop for Tuner {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Release);
    }
}

struct Worker {
    input: Input,
    settings: Settings,
    targets: Vec<u8>,
    quit: Arc<AtomicBool>,
    cmd_rx: rtrb::Consumer<Command>,
    reading_tx: rtrb::Producer<Reading>,
    events: mpsc::Sender<Event>,
}

/// Why a capture session ended.
enum End {
    Quit,
    Lost,
    Denied,
}

impl Worker {
    fn quitting(&self) -> bool {
        self.quit.load(Ordering::Acquire)
    }

    fn emit(&self, ev: Event) {
        let _ = self.events.send(ev);
    }

    fn run(mut self) {
        match capture::list_input_devices() {
            Ok(list) => self.emit(Event::Devices(list)),
            Err(e) => log::warn!("tuner: listing input devices failed: {e}"),
        }
        let mut was_running = false;
        let mut last_status: Option<Status> = None;
        let mut set_status = |w: &Worker, s: Status| {
            if last_status.as_ref() != Some(&s) {
                log::info!("tuner: {s:?}");
                last_status = Some(s.clone());
                w.emit(Event::Status(s));
            }
        };
        while !self.quitting() {
            self.apply_commands(None);
            if microphone_access_blocked() {
                set_status(&self, Status::Error(TunerError::AccessDenied));
                self.publish_silence();
                self.wait(RETRY_INTERVAL);
                continue;
            }
            match capture::open(&self.input, self.settings.channel) {
                Err(e) => {
                    // After an unplug, "not found" means "still unplugged".
                    let e = match e {
                        TunerError::NoInputDevice | TunerError::DeviceNotFound(_) if was_running => TunerError::Disconnected,
                        e => e,
                    };
                    set_status(&self, Status::Error(e));
                    self.emit(Event::Device(None));
                    self.wait(RETRY_INTERVAL);
                }
                Ok(cap) => {
                    log::info!(
                        "tuner: opened {} ({} Hz, {} ch, {})",
                        cap.info.name,
                        cap.info.sample_rate,
                        cap.info.channels,
                        cap.info.sample_format
                    );
                    self.emit(Event::Device(Some(cap.info.clone())));
                    set_status(&self, Status::Listening);
                    was_running = true;
                    let end = self.capture_session(cap);
                    match end {
                        End::Quit => break,
                        End::Lost => {
                            set_status(&self, Status::Reconnecting);
                            self.publish_silence();
                            self.wait(Duration::from_millis(250));
                        }
                        End::Denied => {
                            set_status(&self, Status::Error(TunerError::AccessDenied));
                            self.publish_silence();
                            self.wait(RETRY_INTERVAL);
                        }
                    }
                }
            }
        }
    }

    /// Analyse one open stream until it fails or the tuner is dropped. The
    /// stream (and with it the microphone) is released when `cap` drops at
    /// the end of this function.
    fn capture_session(&mut self, mut cap: Capture) -> End {
        let mut analyzer = Analyzer::new(cap.info.sample_rate, self.settings);
        analyzer.set_targets(&self.targets);
        let mut last_frames = 0u64;
        let mut last_audio = Instant::now();
        let mut silence_checked = false;
        let mut last_overruns = 0u64;
        loop {
            if self.quitting() {
                return End::Quit;
            }
            self.apply_commands(Some((&mut analyzer, &cap)));
            let n = cap.consumer.slots();
            if n > 0
                && let Ok(chunk) = cap.consumer.read_chunk(n)
            {
                let (a, b) = chunk.as_slices();
                let tx = &mut self.reading_tx;
                let mut publish = |r: &Reading| {
                    // UI not polling (window hidden): drop, it only wants the newest.
                    let _ = tx.push(*r);
                };
                analyzer.push(a, &mut publish);
                analyzer.push(b, &mut publish);
                chunk.commit_all();
            }
            match cap.shared.error.load(Ordering::Acquire) {
                ERR_NONE => {}
                ERR_DENIED => return End::Denied,
                ERR_DISCONNECTED => return End::Lost,
                _ => return End::Lost,
            }
            let frames = cap.shared.frames.load(Ordering::Acquire);
            if frames != last_frames {
                last_frames = frames;
                last_audio = Instant::now();
            } else if last_audio.elapsed() > STALL_TIMEOUT {
                log::warn!("tuner: no audio from the device for {STALL_TIMEOUT:?}; reopening");
                return End::Lost;
            }
            // Pure digital zeros: maybe the privacy switch was turned off
            // while we were running (some Windows versions keep the stream
            // alive and send silence).
            if analyzer.reading().digital_silence {
                if !silence_checked {
                    silence_checked = true;
                    if microphone_access_blocked() {
                        return End::Denied;
                    }
                }
            } else {
                silence_checked = false;
            }
            let overruns = cap.shared.overruns.load(Ordering::Relaxed);
            if overruns != last_overruns {
                log::debug!("tuner: dropped {} samples (analysis fell behind)", overruns - last_overruns);
                last_overruns = overruns;
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    }

    fn apply_commands(&mut self, mut live: Option<(&mut Analyzer, &Capture)>) {
        while let Ok(cmd) = self.cmd_rx.pop() {
            match cmd {
                Command::Settings(s) => {
                    self.settings = s;
                    if let Some((analyzer, cap)) = live.as_mut() {
                        analyzer.set_settings(s);
                        cap.shared.channel.store(channel_code(s.channel), Ordering::Relaxed);
                    }
                }
                Command::Targets(t) => {
                    if let Some((analyzer, _)) = live.as_mut() {
                        analyzer.set_targets(&t);
                    }
                    self.targets = t;
                }
            }
        }
    }

    /// Tell the UI the input is gone: silent reading, meter at the bottom.
    fn publish_silence(&mut self) {
        let r = Reading { reference_a4: self.settings.reference_a4, ..Default::default() };
        let _ = self.reading_tx.push(r);
    }

    /// Sleep up to `d`, waking early when the tuner is dropped.
    fn wait(&mut self, d: Duration) {
        let until = Instant::now() + d;
        while !self.quitting() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
