//! System MIDI output backend (Windows GS Wavetable / external synths /
//! loopMIDI etc.) through midir.
//!
//! A dedicated thread drives the engine against the wall clock. It sleeps
//! until ~1.5 ms before the next event and then yields until the exact
//! instant, so events go out within a fraction of a millisecond instead of
//! TuxGuitar's fixed 10 ms polling grid.

use crate::command::Command;
use crate::engine::Engine;
use crate::shared::Shared;
use crate::synth::{Garbage, Link, rings};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub struct MidiPortBackend {
    quit: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pub port_name: String,
}

/// Names of the available MIDI output ports.
pub fn list_ports() -> Vec<String> {
    let Ok(out) = midir::MidiOutput::new("RustGuitar") else { return Vec::new() };
    out.ports().iter().filter_map(|p| out.port_name(p).ok()).collect()
}

/// Whether a MIDI port is the operating system's own software synthesizer
/// (Windows: Microsoft GS Wavetable Synth), i.e. sound without a SoundFont.
pub fn is_system_synth(port: &str) -> bool {
    port.contains("Microsoft GS Wavetable")
}

/// The system synthesizer's port name, if there is one.
pub fn system_synth_port() -> Option<String> {
    list_ports().into_iter().find(|p| is_system_synth(p))
}

impl MidiPortBackend {
    pub(crate) fn start(shared: Arc<Shared>, port: Option<&str>) -> Result<(MidiPortBackend, Link), String> {
        let out = midir::MidiOutput::new("RustGuitar").map_err(|e| e.to_string())?;
        let ports = out.ports();
        let chosen = match port {
            Some(name) => ports.iter().find(|p| out.port_name(p).ok().as_deref() == Some(name)),
            None => ports.first(),
        }
        .ok_or("no MIDI output port")?
        .clone();
        let port_name = out.port_name(&chosen).unwrap_or_default();
        let mut conn = out.connect(&chosen, "RustGuitar playback").map_err(|e| e.to_string())?;
        let (link, mut cmd_rx, mut garbage_tx) = rings();
        let quit = Arc::new(AtomicBool::new(false));
        let q = quit.clone();
        shared.ready.store(true, Ordering::Release);
        let thread = std::thread::Builder::new()
            .name("midi-out".into())
            .spawn(move || {
                let mut engine = Engine::new(shared);
                let mut send = |_: f64, m: tg_midi::MidiMessage| {
                    let (b, n) = m.to_bytes();
                    let _ = conn.send(&b[..n]);
                };
                let mut last = Instant::now();
                while !q.load(Ordering::Acquire) {
                    while let Ok(cmd) = cmd_rx.pop() {
                        engine.apply(cmd, &mut send);
                    }
                    let now = Instant::now();
                    engine.advance((now - last).as_secs_f64(), &mut send);
                    last = now;
                    if !engine.garbage.is_empty() {
                        let seqs = std::mem::take(&mut engine.garbage);
                        if let Err(rtrb::PushError::Full(g)) = garbage_tx.push(Garbage { seqs, synth: None, audio: None }) {
                            drop(g); // this is not an audio thread; dropping here is fine
                        }
                    }
                    let wait = engine.time_to_next_event().unwrap_or(0.005).min(0.005);
                    precise_wait(Duration::from_secs_f64(wait));
                }
                engine.apply(Command::Panic, &mut send);
            })
            .map_err(|e| e.to_string())?;
        Ok((MidiPortBackend { quit, thread: Some(thread), port_name }, link))
    }
}

fn precise_wait(d: Duration) {
    let target = Instant::now() + d;
    if d > Duration::from_micros(1500) {
        std::thread::sleep(d - Duration::from_micros(1500));
    }
    while Instant::now() < target {
        std::thread::yield_now();
    }
}

impl Drop for MidiPortBackend {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
