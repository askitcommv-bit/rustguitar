//! User-facing messages. Errors open a modal the user must acknowledge
//! (several queue up); everything else is a short toast that fades out.

use crate::ui_kit::{Icon, Tokens, icons};
use egui::{Align2, Id, Key, RichText, vec2};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const TOAST_FOR: Duration = Duration::from_millis(3500);
const FADE: f32 = 0.4;

pub struct Problem {
    pub title: String,
    pub detail: String,
}

#[derive(Default)]
pub struct Notifications {
    toast: Option<(String, Instant)>,
    errors: VecDeque<Problem>,
}

impl Notifications {
    pub fn info(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }

    pub fn error(&mut self, title: impl Into<String>, detail: impl Into<String>) {
        let p = Problem { title: title.into(), detail: detail.into() };
        log::error!("{}: {}", p.title, p.detail);
        self.errors.push_back(p);
    }

    pub fn has_modal(&self) -> bool {
        !self.errors.is_empty()
    }

    /// Draw the toast (centred, `top_inset` below the window top) and the
    /// error modal.
    pub fn show(&mut self, ctx: &egui::Context, top_inset: f32) {
        self.show_toast(ctx, top_inset);
        self.show_error(ctx);
    }

    fn show_toast(&mut self, ctx: &egui::Context, top_inset: f32) {
        let Some((text, at)) = &self.toast else { return };
        let age = at.elapsed();
        if age >= TOAST_FOR {
            self.toast = None;
            return;
        }
        let left = (TOAST_FOR - age).as_secs_f32();
        let opacity = (left / FADE).min(1.0);
        ctx.request_repaint_after(Duration::from_secs_f32(if left < FADE { 0.016 } else { left - FADE }));
        let t = Tokens::for_dark(ctx.theme() == egui::Theme::Dark);
        egui::Area::new(Id::unique("toast"))
            .anchor(Align2::CENTER_TOP, vec2(0.0, top_inset + 10.0))
            .interactable(false)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.set_opacity(opacity);
                egui::Frame::popup(ui.style()).corner_radius(8.0).inner_margin(vec2(14.0, 9.0)).show(ui, |ui| {
                    ui.set_max_width(460.0);
                    ui.label(RichText::new(text.as_str()).color(t.text));
                });
            });
    }

    fn show_error(&mut self, ctx: &egui::Context) {
        let Some(p) = self.errors.front() else { return };
        let t = Tokens::for_dark(ctx.theme() == egui::Theme::Dark);
        let mut close = false;
        let modal = egui::Modal::new(Id::unique("error_modal")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), egui::Sense::hover());
                icons::paint(ui.painter(), rect, Icon::Alert, t.danger);
                ui.label(RichText::new(&p.title).size(16.0).strong().color(t.text));
            });
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(&p.detail).color(t.text_muted)).wrap().selectable(true));
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ok = egui::Button::new(RichText::new("OK").color(egui::Color32::WHITE)).fill(t.accent).min_size(vec2(72.0, 28.0));
                if ui.add(ok).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                    close = true;
                }
                if self.errors.len() > 1 {
                    ui.label(RichText::new(format!("{} more", self.errors.len() - 1)).color(t.text_muted));
                }
            });
        });
        if close || modal.should_close() {
            self.errors.pop_front();
        }
    }
}
