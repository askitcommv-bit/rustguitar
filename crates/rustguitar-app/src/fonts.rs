//! Fonts: egui's defaults plus a system font with musical symbols
//! (clefs, rests, accidentals) when one is installed.

use egui::{FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

pub const MUSIC: &str = "music";

const CANDIDATES: &[&str] = &[
    "C:/Windows/Fonts/seguisym.ttf",
    "/System/Library/Fonts/Apple Symbols.ttf",
    "/usr/share/fonts/truetype/freefont/FreeSerif.ttf",
    "/usr/share/fonts/gnu-free/FreeSerif.otf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];

/// Install fonts; returns true when a music symbol font was found.
pub fn install(ctx: &egui::Context) -> bool {
    let mut defs = FontDefinitions::default();
    let mut found = false;
    for path in CANDIDATES {
        if let Ok(bytes) = std::fs::read(path) {
            defs.font_data.insert(MUSIC.into(), Arc::new(FontData::from_owned(bytes)));
            let mut fam = vec![MUSIC.to_string()];
            fam.extend(defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
            defs.families.insert(FontFamily::Name(MUSIC.into()), fam);
            // also as a fallback for UI text (arrows, ♩ in the toolbar)
            if let Some(p) = defs.families.get_mut(&FontFamily::Proportional) {
                p.push(MUSIC.into());
            }
            found = true;
            break;
        }
    }
    if !found {
        let fam = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        defs.families.insert(FontFamily::Name(MUSIC.into()), fam);
    }
    ctx.set_fonts(defs);
    found
}

pub fn music(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name(MUSIC.into()))
}
