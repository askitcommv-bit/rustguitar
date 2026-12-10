//! Wakes egui whenever a Java callback arrives (insets change, file dialog result, Back).

use std::sync::Mutex;

static CTX: Mutex<Option<egui::Context>> = Mutex::new(None);

pub fn register(ctx: &egui::Context) {
    let mut slot = CTX.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some(ctx.clone());
    }
}

pub fn wake() {
    if let Some(ctx) = CTX.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        ctx.request_repaint();
    }
}
