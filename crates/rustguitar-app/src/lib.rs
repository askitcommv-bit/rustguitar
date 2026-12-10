//! RustGuitar application library.
//!
//! The desktop binary (`main.rs`) calls [`run_desktop`]; on Android,
//! `scripts/package-android.ps1` links this crate as `librustguitar.so`
//! (`--crate-type cdylib`) and NativeActivity enters at [`android_main`].

#[cfg(target_os = "android")]
pub mod android;
mod app;
mod build_info;
mod dialogs;
mod document;
mod editor;
mod egui_canvas;
mod file_dialog;
mod fonts;
mod fret_notes;
mod instrument_view;
mod links;
mod midi_in;
mod midi_map;
mod notifications;
mod panels;
mod pitch;
mod playback;
mod print_window;
#[cfg(windows)]
mod printer;
mod product;
mod score_view;
mod services;
mod settings;
#[cfg(feature = "snapshot")]
mod snapshot;
mod soundfont_window;
mod tunings;
mod ui_kit;

/// Desktop entry point (Windows, macOS, Linux).
#[cfg(not(target_os = "android"))]
pub fn run_desktop() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let open = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    #[cfg_attr(windows, allow(unused_mut))]
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(build_info::window_title(None))
            .with_icon(build_info::window_icon())
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([720.0, 480.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    // Elsewhere than Windows the app id names the window for the desktop (Wayland app_id, X11
    // WM_CLASS), so docks and launchers match it to fun.askit.RustGuitar.desktop and its icon.
    // eframe would also keep the settings under that id: they stay in the data folder the rest
    // of the app uses (~/.local/share/rustguitar).
    #[cfg(not(windows))]
    {
        options.viewport = options.viewport.with_app_id(product::APP_ID);
        options.persistence_path = Some(product::data_dir().join("app.ron"));
    }
    eframe::run_native("RustGuitar", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, open)))))
}

/// Android NativeActivity entry point (`android-activity` invokes this on the native app thread).
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub fn android_main(app: android::AndroidApp) {
    if let Err(e) = android::run(app) {
        log::error!("RustGuitar Android runner exited with error: {e}");
    }
}
