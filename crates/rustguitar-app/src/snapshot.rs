//! Developer tool (cargo feature `snapshot`, never in release builds):
//! `RUSTGUITAR_SNAPSHOT=out.png rustguitar song.gp5` saves the app's own
//! rendered frame once it has settled, then quits. Screen grabbing does not
//! work reliably on an OpenGL window, so this asks egui for the frame.
//! `RUSTGUITAR_SNAPSHOT_ACTION` names something to open first (see
//! [`crate::app::App::snapshot_action`]). `RUSTGUITAR_SNAPSHOT_DRAG` plays a
//! scripted mouse drag on a widget (see [`DragScript`]).

use egui::{Pos2, Rect, pos2};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Snapshot {
    path: PathBuf,
    pub action: Option<String>,
    /// A second action, 150 frames later (after imports have loaded).
    pub action2: Option<String>,
    frames: u32,
    /// Frame to capture (`RUSTGUITAR_SNAPSHOT_FRAMES`, default 40).
    at: u32,
    requested: bool,
    saved: Arc<AtomicBool>,
    /// Widget rects the app reports each frame, by name (targets and probes
    /// for the drag script).
    marks: HashMap<&'static str, Rect>,
    drag: Option<DragScript>,
}

impl Snapshot {
    pub fn from_env() -> Option<Snapshot> {
        let path = std::env::var_os("RUSTGUITAR_SNAPSHOT")?;
        Some(Snapshot {
            path: path.into(),
            action: std::env::var("RUSTGUITAR_SNAPSHOT_ACTION").ok(),
            action2: std::env::var("RUSTGUITAR_SNAPSHOT_ACTION2").ok(),
            frames: 0,
            at: std::env::var("RUSTGUITAR_SNAPSHOT_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(40).max(12),
            requested: false,
            saved: Arc::default(),
            marks: HashMap::new(),
            drag: std::env::var("RUSTGUITAR_SNAPSHOT_DRAG").ok().and_then(|v| DragScript::parse(&v)),
        })
    }

    /// Whether this is the frame for the second action.
    pub fn second(&self) -> bool {
        self.frames == 160
    }

    /// Call once per frame. Returns true on the frame the action should run.
    pub fn tick(&mut self, ctx: &egui::Context) -> bool {
        self.frames += 1;
        ctx.request_repaint();
        if self.saved.load(Ordering::Acquire) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if self.frames >= self.at && !self.requested {
            self.requested = true;
            let (path, saved) = (self.path.clone(), self.saved.clone());
            let callback = egui::ScreenshotCallback::new(move |image| {
                if let Err(e) = save(&path, &image) {
                    eprintln!("snapshot: {e}");
                }
                saved.store(true, Ordering::Release);
            });
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(callback));
        }
        self.frames == 10
    }
}

impl Snapshot {
    /// Where the app drew a widget this frame.
    pub fn mark(&mut self, name: &'static str, rect: Rect) {
        self.marks.insert(name, rect);
    }

    /// Before each frame: log what the last frame did with the scripted
    /// pointer (`value` is the app state under test), then feed the next
    /// scripted events into the frame's input.
    pub fn inject(&mut self, raw: &mut egui::RawInput, value: f64) {
        let Some(d) = &mut self.drag else { return };
        if let Some((pos, phase)) = d.last.take() {
            let transport = self.marks.get("transport").map_or(f32::NAN, |r| r.left());
            eprintln!("drag {phase:7} pointer_x={:7.1} transport_x={transport:7.1} value={value:.3}", pos.x);
        }
        if self.frames < DragScript::START {
            return;
        }
        let Some(target) = self.marks.get(d.target.as_str()).copied() else { return };
        if let Some((pos, phase, events)) = d.next(target) {
            raw.events.extend(events);
            d.last = Some((pos, phase));
        }
    }
}

/// A mouse drag fed in through the app's `raw_input_hook`, so the real mouse
/// is never touched: `RUSTGUITAR_SNAPSHOT_DRAG=<widget>:<from>:<to>`, in
/// logical points from the left edge of a widget the app marks. It presses at
/// `from`, moves one point at a time to `to` holding each spot for a few
/// frames, then releases. Positions are fixed on screen from the press on, so
/// a widget that moves under the pointer shows up in the log.
struct DragScript {
    target: String,
    from: f32,
    to: f32,
    /// Frames played so far.
    step: u32,
    /// Where the target was at the press.
    origin: Option<Pos2>,
    /// Pointer and phase of the last frame, logged once its result is known.
    last: Option<(Pos2, &'static str)>,
}

impl DragScript {
    /// The app has loaded and settled by then.
    const START: u32 = 60;
    /// Frames the pointer rests on each spot.
    const HOLD: u32 = 4;
    /// Frames logged after the release.
    const AFTER: u32 = 8;

    fn parse(spec: &str) -> Option<DragScript> {
        let mut parts = spec.split(':');
        let target = parts.next()?.to_owned();
        let from = parts.next()?.parse().ok()?;
        let to = parts.next()?.parse().ok()?;
        Some(DragScript { target, from, to, step: 0, origin: None, last: None })
    }

    /// This frame's pointer, phase and events; `None` once the script is over.
    fn next(&mut self, target: Rect) -> Option<(Pos2, &'static str, Vec<egui::Event>)> {
        let origin = *self.origin.get_or_insert(pos2(target.left(), target.center().y));
        let spots = (self.to - self.from).abs().ceil() as u32;
        let dir = (self.to - self.from).signum();
        let at = |i: u32| origin + egui::vec2(self.from + dir * i as f32, 0.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        let k = self.step;
        self.step += 1;
        let drag_end = spots * Self::HOLD;
        Some(if k == 0 {
            (at(0), "press", vec![egui::Event::PointerMoved(at(0)), button(at(0), true)])
        } else if k <= drag_end {
            let pos = at((k - 1) / Self::HOLD + 1);
            // move once, then rest: a still pointer must leave the value alone
            let moved = (k - 1).is_multiple_of(Self::HOLD);
            (pos, if moved { "move" } else { "hold" }, if moved { vec![egui::Event::PointerMoved(pos)] } else { Vec::new() })
        } else if k == drag_end + 1 {
            (at(spots), "release", vec![button(at(spots), false)])
        } else if k <= drag_end + 1 + Self::AFTER {
            (at(spots), "after", Vec::new())
        } else {
            return None;
        })
    }
}

fn save(path: &std::path::Path, image: &egui::ColorImage) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), image.resolution()[0] as u32, image.resolution()[1] as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    let bytes: Vec<u8> = image.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
    w.write_image_data(&bytes).map_err(|e| e.to_string())
}
