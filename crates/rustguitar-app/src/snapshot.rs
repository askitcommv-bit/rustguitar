//! Developer tool (cargo feature `snapshot`, never in release builds):
//! `RUSTGUITAR_SNAPSHOT=out.png rustguitar song.gp5` saves the app's own
//! rendered frame once it has settled, then quits. Screen grabbing does not
//! work reliably on an OpenGL window, so this asks egui for the frame.
//! `RUSTGUITAR_SNAPSHOT_ACTION` names something to open first (see
//! [`crate::app::App::snapshot_action`]).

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

fn save(path: &std::path::Path, image: &egui::ColorImage) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), image.resolution()[0] as u32, image.resolution()[1] as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    let bytes: Vec<u8> = image.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
    w.write_image_data(&bytes).map_err(|e| e.to_string())
}
