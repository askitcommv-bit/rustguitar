//! Fonts. On Windows the interface uses the system's own faces (Segoe UI,
//! Consolas), so the exe does not embed egui's default fonts (~0.7 MB of the
//! download). Elsewhere egui's embedded fonts are the base, under DejaVu Sans
//! or the desktop's sans-serif face. On top of that a system font with musical
//! symbols (clefs, rests, accidentals) is used when one is installed.
//!
//! The faces are the ones `tg_render::fonts` picks for print and PDF, drawn
//! from the same bytes (read once, shared).

use egui::{FontData, FontDefinitions, FontFamily};
use std::sync::Arc;
use tg_render::fonts::Role;

pub const MUSIC: &str = "music";
/// Bold text (titles of printed pages and their preview).
pub const BOLD: &str = "bold";

/// Monospace interface text (Windows only).
const UI_MONO: &[&str] = &["C:/Windows/Fonts/consola.ttf", "C:/Windows/Fonts/cour.ttf"];

/// Add the face `tg_render::fonts` picked for `role` as `name`: the screen uses the same
/// files as print and PDF, so all three look alike.
fn shared(defs: &mut FontDefinitions, name: &str, role: Role) -> bool {
    match tg_render::fonts::pick(role) {
        Some(p) => {
            // the pick lives for the whole run, so egui borrows its bytes instead of copying them
            let bytes: &'static [u8] = &p.bytes;
            let mut data = FontData::from_static(bytes);
            data.index = p.index;
            defs.font_data.insert(name.into(), Arc::new(data));
            true
        }
        None => false,
    }
}

/// Load the first readable font of `paths` as `name`.
fn load(defs: &mut FontDefinitions, name: &str, paths: &[&str]) -> bool {
    match paths.iter().find_map(|p| std::fs::read(p).ok()) {
        Some(bytes) => {
            defs.font_data.insert(name.into(), Arc::new(FontData::from_owned(bytes)));
            true
        }
        None => false,
    }
}

fn family(defs: &mut FontDefinitions, f: FontFamily) -> &mut Vec<String> {
    defs.families.entry(f).or_default()
}

/// Install fonts; returns true when a music font with the clefs and rests was found (the
/// score then draws them as glyphs; otherwise as letters and shapes). A text font's ♯ ♭ ♮ ♩ ♪
/// still serve the interface either way.
pub fn install(ctx: &egui::Context) -> bool {
    for (what, role) in [("text", Role::Text), ("bold", Role::Bold), ("music", Role::Music)] {
        match tg_render::fonts::pick(role) {
            Some(p) if role == Role::Music && !p.complete => log::info!("{what} font: {} (no clefs or rests)", p.path.display()),
            Some(p) => log::info!("{what} font: {}", p.path.display()),
            None => log::info!("{what} font: none found"),
        }
    }
    let mut defs = FontDefinitions::default();
    // system faces go first; embedded defaults (if compiled in) stay as fallback
    if shared(&mut defs, "ui-sans", Role::Text) {
        family(&mut defs, FontFamily::Proportional).insert(0, "ui-sans".into());
    }
    if load(&mut defs, "ui-mono", UI_MONO) {
        family(&mut defs, FontFamily::Monospace).insert(0, "ui-mono".into());
    }
    let found = shared(&mut defs, MUSIC, Role::Music);
    if found {
        // also a fallback for interface text (arrows, ♩ in the toolbar)
        family(&mut defs, FontFamily::Proportional).push(MUSIC.into());
        family(&mut defs, FontFamily::Monospace).push(MUSIC.into());
    }
    let mut music = if found { vec![MUSIC.to_string()] } else { Vec::new() };
    music.extend(family(&mut defs, FontFamily::Proportional).iter().filter(|n| n.as_str() != MUSIC).cloned());
    defs.families.insert(FontFamily::Name(MUSIC.into()), music);
    // bold falls back to the regular faces where no bold file exists
    let mut bold = if shared(&mut defs, "ui-bold", Role::Bold) { vec!["ui-bold".to_string()] } else { Vec::new() };
    bold.extend(family(&mut defs, FontFamily::Proportional).iter().cloned());
    defs.families.insert(FontFamily::Name(BOLD.into()), bold);
    // a monospace family with nothing in it would break text layout
    if family(&mut defs, FontFamily::Monospace).is_empty() {
        let sans = family(&mut defs, FontFamily::Proportional).clone();
        *family(&mut defs, FontFamily::Monospace) = sans;
    }
    ctx.set_fonts(defs);
    found && music_complete()
}

/// Whether the music font has the clefs and rests, not just a text font's ♯ ♭ ♮ (on Linux
/// that takes a font package such as Noto Music; see `app/font_tip.rs`).
pub fn music_complete() -> bool {
    tg_render::fonts::pick(Role::Music).is_some_and(|p| p.complete)
}

pub fn music(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name(MUSIC.into()))
}
