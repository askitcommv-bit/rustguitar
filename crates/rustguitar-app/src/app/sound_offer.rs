//! First launch when nothing can play: no SoundFont, and no operating-system
//! synthesizer. Windows has Microsoft GS Wavetable; macOS and Linux do not,
//! so the status bar used to be the only place that said so.

use super::App;
use crate::ui_kit::Tokens;
use egui::{Key, ProgressBar, RichText, vec2};
use rg_services::soundfonts::{self, Phase};

impl App {
    pub(super) fn sound_offer(&mut self, ctx: &egui::Context, t: Tokens) {
        if !self.sound_offer {
            return;
        }
        let entry = soundfonts::CATALOGUE.iter().find(|e| e.id == "generaluser-gs");
        let size = entry.map(|e| soundfonts::format_size(e.pinned.size)).unwrap_or_default();
        let font_name = entry.map(|e| e.name).unwrap_or("GeneralUser GS");
        let progress = self.soundfonts.download_progress();
        let mut dismiss = false;
        let mut download = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("rg_sound_offer")).show(ctx, |ui| {
            ui.set_width(460.0_f32.min(ctx.content_rect().width() - 32.0).max(240.0));
            ui.label(RichText::new("No instrument sounds yet").size(16.0).strong().color(t.text));
            ui.add_space(4.0);
            ui.label(
                RichText::new(if cfg!(target_os = "android") {
                    "Android has no built-in MIDI synthesizer. Download a free SoundFont below to hear your tabs play with real instruments."
                } else {
                    "This computer has no built-in MIDI synthesizer. Windows plays through Microsoft GS Wavetable; here a SoundFont is needed before a song can be heard."
                })
                .color(t.text_muted),
            );
            ui.add_space(8.0);
            if let Some((label, p)) = &progress {
                let text = match (p.phase, p.total) {
                    (Phase::Downloading, total) if total > 0 => {
                        format!("Downloading {label}… {} of {}", soundfonts::format_size(p.done), soundfonts::format_size(total))
                    }
                    (Phase::Verifying, _) => format!("Checking {label}…"),
                    (phase, _) => format!("{label}: {}", phase.label()),
                };
                let shown = RichText::new(text).color(t.text);
                let bar = match p.fraction() {
                    Some(f) => ProgressBar::new(f).text(shown),
                    None => ProgressBar::new(0.0).animate(true).text(shown),
                };
                ui.add(bar.fill(t.accent.gamma_multiply(0.55)).desired_height(22.0));
                ui.add_space(10.0);
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            } else {
                ui.label(
                    RichText::new(format!(
                        "Download {font_name} ({size}), a free General MIDI set. It is checked against its published checksum, then used for playback. Another one can be chosen later in Player → Get SoundFonts."
                    ))
                    .color(t.text),
                );
                ui.add_space(14.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let go = egui::Button::new(RichText::new("Download a SoundFont").color(egui::Color32::WHITE))
                        .fill(t.accent)
                        .min_size(vec2(180.0, 28.0));
                    if ui.add(go).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                        download = true;
                    }
                    if ui.add(egui::Button::new("Not now").min_size(vec2(88.0, 28.0))).clicked() {
                        dismiss = true;
                    }
                });
            }
        });
        if download {
            self.soundfonts.download_general_user();
        }
        if cancel || (progress.is_some() && modal.should_close()) {
            self.soundfonts.cancel_download();
        }
        // Clicking outside, or Escape, declines the offer. Closing the
        // window during a download only stops that download.
        if dismiss || (progress.is_none() && modal.should_close()) {
            self.sound_offer = false;
            self.settings.sound_offer_seen = true;
        }
    }
}
