//! Edge-to-edge safe-area insets: narrows egui's `screen_rect` to the area left free
//! by Android's status bar, navigation bar, display cutout, and soft keyboard (IME).

use super::AndroidApp;
use jni::JNIEnv;
use jni::objects::JClass;
use jni::sys::jint;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

static APP: Mutex<Option<AndroidApp>> = Mutex::new(None);
static KNOWN: AtomicBool = AtomicBool::new(false);
static INSETS: [AtomicI32; 4] = [AtomicI32::new(0), AtomicI32::new(0), AtomicI32::new(0), AtomicI32::new(0)];

pub fn set_app(app: &AndroidApp) {
    *APP.lock().unwrap_or_else(|e| e.into_inner()) = Some(app.clone());
}

/// `RustGuitarWindow.nativeInsets(left, top, right, bottom)` in physical pixels.
pub extern "system" fn native_insets<'l>(_env: JNIEnv<'l>, _class: JClass<'l>, l: jint, t: jint, r: jint, b: jint) {
    let _ = std::panic::catch_unwind(|| {
        for (slot, v) in INSETS.iter().zip([l, t, r, b]) {
            slot.store(v.max(0), Ordering::Relaxed);
        }
        KNOWN.store(true, Ordering::Release);
        super::wake::wake();
    });
}

/// Called from `eframe::App::raw_input_hook`: clamps `raw.screen_rect` inside safe insets.
pub fn apply(ctx: &egui::Context, raw: &mut egui::RawInput) {
    let Some(screen) = raw.screen_rect else { return };
    let native = raw.viewport().native_pixels_per_point.unwrap_or(1.0);
    let ppp = (native * ctx.zoom_factor()).max(0.5);
    let [left_px, top_px, right_px, bottom_px] = if KNOWN.load(Ordering::Acquire) {
        let [l, t, r, b] = INSETS.each_ref().map(|a| a.load(Ordering::Relaxed));
        let w = (screen.max.x * ppp).round() as i32;
        let h = (screen.max.y * ppp).round() as i32;
        [l, t, (w - r).max(l), (h - b).max(t)]
    } else {
        let app = APP.lock().unwrap_or_else(|e| e.into_inner());
        let Some(app) = app.as_ref() else { return };
        let r = app.content_rect();
        if r.right <= r.left || r.bottom <= r.top {
            return;
        }
        [r.left, r.top, r.right, r.bottom]
    };

    let min_x = (left_px as f32 / ppp).clamp(screen.min.x, screen.max.x);
    let min_y = (top_px as f32 / ppp).clamp(screen.min.y, screen.max.y);
    let max_x = (right_px as f32 / ppp).clamp(min_x, screen.max.x);
    let max_y = (bottom_px as f32 / ppp).clamp(min_y, screen.max.y);
    if max_x - min_x >= 100.0 && max_y - min_y >= 100.0 {
        raw.screen_rect = Some(egui::Rect::from_min_max(egui::pos2(min_x, min_y), egui::pos2(max_x, max_y)));
    }
}
