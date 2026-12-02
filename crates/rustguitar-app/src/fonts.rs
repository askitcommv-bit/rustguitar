//! Fonts. On Windows the interface uses the system's own faces (Segoe UI,
//! Consolas), so the exe does not embed egui's default fonts (~0.7 MB of the
//! download). Elsewhere egui's embedded fonts are the base. On top of that a
//! system font with musical symbols (clefs, rests, accidentals) is used when
//! one is installed.

use egui::{FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

pub const MUSIC: &str = "music";

/// Interface text, first readable file wins (Windows only; other platforms
/// keep egui's embedded fonts, see Cargo.toml).
const UI_SANS: &[&str] = &["C:/Windows/Fonts/segoeui.ttf", "C:/Windows/Fonts/tahoma.ttf", "C:/Windows/Fonts/arial.ttf"];
const UI_MONO: &[&str] = &["C:/Windows/Fonts/consola.ttf", "C:/Windows/Fonts/cour.ttf"];

const MUSIC_CANDIDATES: &[&str] = &[
    "C:/Windows/Fonts/seguisym.ttf",
    "/System/Library/Fonts/Apple Symbols.ttf",
    "/usr/share/fonts/truetype/freefont/FreeSerif.ttf",
    "/usr/share/fonts/gnu-free/FreeSerif.otf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];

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

/// Install fonts; returns true when a music symbol font was found.
pub fn install(ctx: &egui::Context) -> bool {
    let mut defs = FontDefinitions::default();
    // system faces go first; embedded defaults (if compiled in) stay as fallback
    if load(&mut defs, "ui-sans", UI_SANS) {
        family(&mut defs, FontFamily::Proportional).insert(0, "ui-sans".into());
    }
    if load(&mut defs, "ui-mono", UI_MONO) {
        family(&mut defs, FontFamily::Monospace).insert(0, "ui-mono".into());
    }
    let found = load(&mut defs, MUSIC, MUSIC_CANDIDATES);
    if found {
        // also a fallback for interface text (arrows, ♩ in the toolbar)
        family(&mut defs, FontFamily::Proportional).push(MUSIC.into());
        family(&mut defs, FontFamily::Monospace).push(MUSIC.into());
    }
    let mut music = if found { vec![MUSIC.to_string()] } else { Vec::new() };
    music.extend(family(&mut defs, FontFamily::Proportional).iter().filter(|n| n.as_str() != MUSIC).cloned());
    defs.families.insert(FontFamily::Name(MUSIC.into()), music);
    // a monospace family with nothing in it would break text layout
    if family(&mut defs, FontFamily::Monospace).is_empty() {
        let sans = family(&mut defs, FontFamily::Proportional).clone();
        *family(&mut defs, FontFamily::Monospace) = sans;
    }
    ctx.set_fonts(defs);
    found
}

pub fn music(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name(MUSIC.into()))
}
