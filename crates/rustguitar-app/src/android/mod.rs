//! Android NativeActivity integration for RustGuitar.
//!
//! Sets up app-specific storage, logcat + crash logging, JNI bridge to the
//! Java helpers in `android/java/fun/askit/rustguitar/`, native HTTPS transport
//! for `rg-services`, edge-to-edge safe-area insets, and launches `eframe`.

pub mod dirs;
pub mod files;
pub mod http;
pub mod insets;
pub mod jvm;
pub mod platform;
pub mod wake;

pub use winit::platform::android::activity::AndroidApp;

use std::path::Path;

/// Bundled demo tab (10 KB) extracted once into `<data_dir>/Songs/demo.gp5`
/// on first Android launch so users have an instant playable song on their tablet.
const DEMO_GP5: &[u8] = include_bytes!("../../../../samples/demo.gp5");

pub fn run(app: AndroidApp) -> eframe::Result {
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("RustGuitar"));

    let java = jvm::get();
    let d = dirs::set_up(&app);
    install_panic_hook(&d.data_dir);
    log::info!(
        "RustGuitar v{} starting on Android (data={}, cache={})",
        crate::build_info::VERSION,
        d.data_dir.display(),
        d.cache_dir.display()
    );
    if let Err(e) = &java {
        log::error!("Android Java helpers unavailable: {e}");
    }

    let activity = app.activity_as_ptr();
    // SAFETY: android-activity keeps the activity JNI reference alive for the run.
    match unsafe { jvm::set_activity(activity) } {
        Ok(true) => {}
        Ok(false) => log::warn!("Activity is not {}; file dialogs and Back will be disabled", jvm::ACTIVITY_CLASS),
        Err(e) => log::warn!("Failed to register activity: {e}"),
    }

    // Keep the screen awake while reading/playing tabs on a tablet.
    app.set_window_flags(
        winit::platform::android::activity::WindowManagerFlags::KEEP_SCREEN_ON,
        winit::platform::android::activity::WindowManagerFlags::empty(),
    );
    insets::set_app(&app);
    files::set_cache(&d.cache_dir);
    rg_services::http::set_custom_stream(http::stream);
    seed_demo_song(&d.data_dir);

    let persistence = d.data_dir.join("app.ron");
    let options = eframe::NativeOptions {
        android_app: Some(app),
        renderer: eframe::Renderer::Glow,
        persistence_path: Some(persistence),
        ..Default::default()
    };

    eframe::run_native("RustGuitar", options, Box::new(|cc| Ok(Box::new(crate::app::App::new(cc, None)))))
}

fn seed_demo_song(data_dir: &Path) {
    let songs_dir = data_dir.join("Songs");
    let demo = songs_dir.join("demo.gp5");
    if !demo.exists() {
        let _ = std::fs::create_dir_all(&songs_dir);
        let _ = std::fs::write(&demo, DEMO_GP5);
    }
}

fn install_panic_hook(data_dir: &Path) {
    let crash_path = data_dir.join("crash.log");
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = format!("RustGuitar v{} panic: {info}\n", crate::build_info::VERSION);
        log::error!("{msg}");
        let _ = std::fs::write(&crash_path, &msg);
        prev(info);
    }));
}
