//! Fonts. On Windows the interface uses the system's own faces (Segoe UI,
//! Consolas), so the exe does not embed egui's default fonts (~0.7 MB of the
//! download). Elsewhere egui's embedded fonts are the base. On top of that a
//! system font with musical symbols (clefs, rests, accidentals) is used when
//! one is installed.

use egui::{FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

pub const MUSIC: &str = "music";
/// Bold text (titles of printed pages and their preview).
pub const BOLD: &str = "bold";

/// Monospace interface text (Windows only).
const UI_MONO: &[&str] = &["C:/Windows/Fonts/consola.ttf", "C:/Windows/Fonts/cour.ttf"];

/// Paths of a `tg_render::fonts` list: the screen uses the same files as
/// print and PDF, so all three look alike.
fn paths(files: &[tg_render::fonts::FontFile]) -> Vec<&'static str> {
    files.iter().map(|f| f.0).collect()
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

/// Install fonts; returns true when a music symbol font was found.
pub fn install(ctx: &egui::Context) -> bool {
    let mut defs = FontDefinitions::default();
    // system faces go first; embedded defaults (if compiled in) stay as fallback
    if load(&mut defs, "ui-sans", &paths(tg_render::fonts::SANS)) {
        family(&mut defs, FontFamily::Proportional).insert(0, "ui-sans".into());
    }
    if load(&mut defs, "ui-mono", UI_MONO) {
        family(&mut defs, FontFamily::Monospace).insert(0, "ui-mono".into());
    }
    let found = load(&mut defs, MUSIC, &paths(tg_render::fonts::MUSIC));
    if found {
        // also a fallback for interface text (arrows, ♩ in the toolbar)
        family(&mut defs, FontFamily::Proportional).push(MUSIC.into());
        family(&mut defs, FontFamily::Monospace).push(MUSIC.into());
    }
    let mut music = if found { vec![MUSIC.to_string()] } else { Vec::new() };
    music.extend(family(&mut defs, FontFamily::Proportional).iter().filter(|n| n.as_str() != MUSIC).cloned());
    defs.families.insert(FontFamily::Name(MUSIC.into()), music);
    // bold falls back to the regular faces where no bold file exists
    let mut bold = if load(&mut defs, "ui-bold", &paths(tg_render::fonts::BOLD)) { vec!["ui-bold".to_string()] } else { Vec::new() };
    bold.extend(family(&mut defs, FontFamily::Proportional).iter().cloned());
    defs.families.insert(FontFamily::Name(BOLD.into()), bold);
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
