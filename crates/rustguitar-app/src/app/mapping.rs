//! The layout while it is being mapped. Drawn in the instrument panel, not
//! a dialog: a dialog would swallow the note the highlight is waiting for.

use super::App;
use crate::midi_map::{self, LayoutItem, LayoutKind};
use crate::panels::{self, PanelAction};
use egui::Ui;
use tg_model::Track;

impl App {
    /// Show `kind` and highlight its first unmapped item.
    pub(super) fn begin_mapping(&mut self, kind: LayoutKind) {
        self.settings.input_layout = Some(kind);
        self.settings.show_fretboard = true;
        self.mapping = Some(kind);
        self.arm_from_click = false;
        self.armed = self.settings.layout_maps.next_unmapped(kind, None);
    }

    /// Forget every key in the selected layout and start the highlight over.
    pub(super) fn clear_input_layout(&mut self) {
        let kind = self.mapping.or(self.settings.input_layout);
        if let Some(kind) = kind {
            self.settings.layout_maps.clear(kind);
        }
        self.arm_from_click = false;
        if let Some(kind) = self.mapping {
            self.armed = self.settings.layout_maps.next_unmapped(kind, None);
        }
    }

    pub(super) fn mapping_panel_height(&self) -> f32 {
        match self.mapping {
            Some(LayoutKind::Keyboard) => 148.0,
            Some(LayoutKind::Guitar) => midi_map::GUITAR_STRINGS as f32 * 15.0 + 68.0,
            Some(LayoutKind::Drums) => 164.0,
            None => 0.0,
        }
    }

    /// The picture for the layout being mapped. A click chooses an item;
    /// Done leaves the layout selected for playing.
    pub(super) fn mapping_panel(&self, ui: &mut Ui, out: &mut Vec<PanelAction>) {
        let Some(kind) = self.mapping else { return };
        let armed = self.armed;
        let hint = if self.arm_from_click {
            match armed {
                Some(item) => match self.settings.layout_maps.incoming_of(item) {
                    Some(note) => format!("{} is {} — tap a key to change it", item.label(), midi_map::incoming_label(note)),
                    None => format!("Tap a key for {}", item.label()),
                },
                None => "Click a key, fret or pad, then tap it on your controller.".to_string(),
            }
        } else {
            match armed {
                Some(item) => format!("Tap your controller for {}. Keys already mapped will play.", item.label()),
                None => "Everything here is mapped. Click one to change it. Mapped keys play.".to_string(),
            }
        };
        ui.horizontal(|ui| {
            ui.label(hint);
            if ui.button("Clear").on_hover_text("Forget every key in this layout").clicked() {
                out.push(PanelAction::MappingClear);
            }
            if ui.button("Done").clicked() {
                out.push(PanelAction::MappingDone);
            }
        });
        match kind {
            LayoutKind::Keyboard => {
                let mapped: Vec<i32> = self.settings.layout_maps.keyboard.iter().map(|(_, p)| *p as i32).collect();
                let armed = match armed {
                    Some(LayoutItem::Pitch(p)) => Some(p as i32),
                    _ => None,
                };
                let marks = panels::KeyMarks { measure: &[], lit: &[], playing: false, mapped: &mapped, armed };
                panels::keyboard(ui, crate::instrument_view::PIANO, &marks, out);
            }
            LayoutKind::Guitar => {
                let mut neck = Track::new("", 0, &tg_model::tuning::GUITAR_STANDARD);
                neck.max_fret = midi_map::GUITAR_FRETS;
                let mapped: Vec<(u8, u8)> = self.settings.layout_maps.guitar.iter().map(|(_, s, f)| (*s, *f)).collect();
                let armed = match armed {
                    Some(LayoutItem::Fret { string, fret }) => Some((string, fret)),
                    _ => None,
                };
                let marks = panels::FretMarks { measure: &[], lit: &[], playing: false, mapped: &mapped, armed };
                panels::fretboard(ui, &neck, &marks, armed.map(|(s, _)| s).unwrap_or(0), out);
            }
            LayoutKind::Drums => {
                let mapped: Vec<u8> = self.settings.layout_maps.drums.iter().map(|(_, k)| *k).collect();
                let armed = match armed {
                    Some(LayoutItem::Drum(k)) => Some(k),
                    _ => None,
                };
                egui::ScrollArea::horizontal().show(ui, |ui| {
                    panels::drum_pads(ui, &[], &[], armed, &mapped, out);
                });
            }
        }
    }
}
