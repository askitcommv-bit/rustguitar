//! MIDI input: a keyboard or a drum kit.
//!
//! One device at a time, chosen in the Player menu. Note-on messages
//! (status `0x90`, velocity above zero) are queued and drained once a
//! frame by the app. Note-off is ignored: a key or a pad adds a note, and
//! the on-screen pads are what toggle it back off.

#[cfg(not(target_os = "android"))]
mod imp {
    use std::sync::{Arc, Mutex, mpsc};

    /// An open input port, or none.
    pub struct MidiIn {
        conn: Option<midir::MidiInputConnection<()>>,
        rx: mpsc::Receiver<u8>,
        tx: mpsc::Sender<u8>,
        /// Wakes the UI when a note arrives between frames.
        wake: Arc<Mutex<Option<egui::Context>>>,
    }

    impl MidiIn {
        pub fn new() -> Self {
            let (tx, rx) = mpsc::channel();
            MidiIn { conn: None, rx, tx, wake: Arc::new(Mutex::new(None)) }
        }

        /// Names of the input ports currently plugged in.
        pub fn ports() -> Vec<String> {
            let Ok(midi) = midir::MidiInput::new("RustGuitar") else { return Vec::new() };
            midi.ports().iter().filter_map(|p| midi.port_name(p).ok()).collect()
        }

        /// So a note that arrives while the window is idle still gets drawn.
        pub fn set_wake(&self, ctx: &egui::Context) {
            if let Ok(mut slot) = self.wake.lock() {
                *slot = Some(ctx.clone());
            }
        }

        /// Close the current port and open `name`. `None` just closes it.
        pub fn open(&mut self, name: Option<&str>) -> Result<(), String> {
            self.conn = None;
            let Some(name) = name else { return Ok(()) };
            let mut midi = midir::MidiInput::new("RustGuitar").map_err(|e| e.to_string())?;
            midi.ignore(midir::Ignore::SysexAndTime);
            let port = midi
                .ports()
                .into_iter()
                .find(|p| midi.port_name(p).ok().as_deref() == Some(name))
                .ok_or_else(|| format!("MIDI input \"{name}\" is not connected"))?;
            let tx = self.tx.clone();
            let wake = Arc::clone(&self.wake);
            self.conn = Some(
                midi.connect(
                    &port,
                    "rustguitar-in",
                    move |_stamp, message, _| {
                        if message.len() >= 3 && message[0] & 0xF0 == 0x90 && message[2] > 0 {
                            let _ = tx.send(message[1]);
                            if let Ok(slot) = wake.lock()
                                && let Some(ctx) = slot.as_ref()
                            {
                                ctx.request_repaint();
                            }
                        }
                    },
                    (),
                )
                .map_err(|e| e.to_string())?,
            );
            Ok(())
        }

        /// Note numbers that arrived since the last call.
        pub fn poll(&mut self) -> Vec<u8> {
            let mut notes = Vec::new();
            while let Ok(n) = self.rx.try_recv() {
                notes.push(n);
            }
            notes
        }
    }
}

#[cfg(target_os = "android")]
mod imp {
    pub struct MidiIn;

    impl MidiIn {
        pub fn new() -> Self {
            MidiIn
        }

        pub fn ports() -> Vec<String> {
            Vec::new()
        }

        pub fn set_wake(&self, _ctx: &egui::Context) {}

        pub fn open(&mut self, name: Option<&str>) -> Result<(), String> {
            if name.is_some() {
                return Err("MIDI input ports are not supported on Android yet".into());
            }
            Ok(())
        }

        pub fn poll(&mut self) -> Vec<u8> {
            Vec::new()
        }
    }
}

pub use imp::MidiIn;
