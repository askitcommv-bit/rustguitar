//! A one-time tip on systems without a music font (most Linux installs): clefs are then drawn
//! as letters and rests as simple shapes, and a font package fixes that. It names the package for
//! this distribution with the command ready to copy, sits in the score's corner like the
//! welcome card (after it, never with it), and is never shown again once closed.

use super::App;
use crate::ui_kit::Tokens;
use egui::{Align, Align2, Id, Layout, Rect, RichText, vec2};
use rg_services::system::Distro;

const CARD_WIDTH: f32 = 330.0;

/// The command that installs a font with the whole Musical Symbols block (Noto Music).
fn install_command() -> Option<String> {
    let distro = Distro::detect()?;
    let package = match distro {
        Distro::Debian => "fonts-noto-core",
        Distro::Fedora => "google-noto-music-fonts",
        Distro::Arch => "noto-fonts",
        _ => return None,
    };
    Some(distro.install(package))
}

impl App {
    pub(super) fn font_tip(&mut self, ctx: &egui::Context, score: Rect) {
        if cfg!(any(windows, target_os = "android"))
            || self.settings.music_font_tip_seen
            || !self.score.show_notation
            || crate::fonts::music_complete()
            || self.sound_offer
            || self.services.welcome_pending()
            || self.services.is_modal_open()
        {
            return;
        }
        let t = Tokens::for_dark(self.settings.dark);
        let mut close = false;
        egui::Area::new(Id::unique("rg_font_tip"))
            .order(egui::Order::Middle)
            .pivot(Align2::RIGHT_BOTTOM)
            .fixed_pos(score.right_bottom() - vec2(16.0, 16.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).corner_radius(10).inner_margin(12).show(ui, |ui| {
                    ui.set_width(CARD_WIDTH);
                    ui.spacing_mut().item_spacing.y = 5.0;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Music symbols").strong().size(13.5).color(t.text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let x = egui::Button::new(RichText::new("×").size(15.0).color(t.text_muted)).frame(false).min_size(vec2(18.0, 18.0));
                            if ui.add(x).on_hover_text("Close").clicked() {
                                close = true;
                            }
                        });
                    });
                    ui.label(
                        RichText::new("No music font is installed, so clefs are drawn as letters and rests as simple shapes. A music font draws real notation, on screen and in print.")
                            .size(12.0)
                            .color(t.text),
                    );
                    match install_command() {
                        Some(cmd) => {
                            ui.horizontal(|ui| {
                                egui::Frame::NONE
                                    .fill(ui.visuals().extreme_bg_color)
                                    .corner_radius(4)
                                    .inner_margin(egui::Margin::symmetric(6, 3))
                                    .show(ui, |ui| ui.add(egui::Label::new(RichText::new(&cmd).monospace().size(11.5)).selectable(true)));
                                if ui.small_button("Copy").on_hover_text("Copy the command").clicked() {
                                    ui.ctx().copy_text(cmd.clone());
                                }
                            });
                        }
                        None => {
                            ui.label(RichText::new("Install Noto Music (or FreeSerif) with your system's package manager.").size(12.0).color(t.text));
                        }
                    }
                    ui.label(RichText::new("Then restart RustGuitar. This tip is shown only once.").size(11.0).italics().color(t.text_muted));
                    if ui.button("Got it").clicked() {
                        close = true;
                    }
                });
            });
        if close {
            self.settings.music_font_tip_seen = true;
        }
    }
}
