#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(not(target_os = "android"))]
fn main() -> eframe::Result {
    rustguitar::run_desktop()
}

#[cfg(target_os = "android")]
fn main() {}
