//! "Support RustGuitar": the one-time welcome card and the support window with the supporters'
//! shout-outs and the credits. Layout, copy and states follow the askit.fun support design
//! (the same as OpenRig and Kennel). The wording is always "support", never anything else.

use super::{card, primary_button};
use crate::product;
use crate::ui_kit::{Icon, Tokens, icons};
use egui::{Align, Align2, Color32, CornerRadius, Id, Layout, Margin, Rect, RichText, ScrollArea, Sense, Stroke, Ui, Vec2, pos2, vec2};
use rg_services::store;
use rg_services::support::{self, Shoutout, Support};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WelcomeAction {
    OpenSupportPage,
    Dismiss,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    OpenSupportPage,
    Close,
}

const CARD_WIDTH: f32 = 300.0;

fn tokens(ctx: &egui::Context) -> Tokens {
    Tokens::for_dark(ctx.theme() == egui::Theme::Dark)
}

fn heart(ui: &mut Ui, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    icons::paint(ui.painter(), rect, Icon::Heart, color);
}

/// The small card shown in the corner of the score until it is closed once, in any way.
pub fn show_welcome_card(ctx: &egui::Context, score: Rect) -> Option<WelcomeAction> {
    let t = tokens(ctx);
    let mut action = None;
    egui::Area::new(Id::unique("rg_support_welcome"))
        .order(egui::Order::Middle)
        .pivot(Align2::RIGHT_BOTTOM)
        .fixed_pos(score.right_bottom() - vec2(16.0, 16.0))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).corner_radius(10).inner_margin(12).show(ui, |ui| {
                ui.set_width(CARD_WIDTH);
                ui.spacing_mut().item_spacing.y = 5.0;
                ui.horizontal(|ui| {
                    heart(ui, 15.0, t.accent);
                    ui.label(RichText::new(format!("{} is free", crate::build_info::NAME)).strong().size(13.5).color(t.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let x =
                            egui::Button::new(RichText::new("×").size(15.0).color(t.text_muted)).frame(false).min_size(vec2(18.0, 18.0));
                        if ui.add(x).on_hover_text("Close").clicked() {
                            action = Some(WelcomeAction::Dismiss);
                        }
                    });
                });
                ui.label(
                    RichText::new("No ads, no tracking, nothing to pay. If it's useful to you, you can support its development.")
                        .size(12.0)
                        .color(t.text),
                );
                ui.label(
                    RichText::new("RustGuitar only asks this once. The heart at the top shows the supporters' shout-outs any time.")
                        .size(11.0)
                        .italics()
                        .color(t.text_muted),
                );
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    if ui.add(primary_button(t, "Support RustGuitar").min_size(vec2(0.0, 26.0))).clicked() {
                        action = Some(WelcomeAction::OpenSupportPage);
                    }
                    if ui.add(egui::Button::new(RichText::new("Not now").color(t.text_muted)).min_size(vec2(0.0, 26.0))).clicked() {
                        action = Some(WelcomeAction::Dismiss);
                    }
                });
            });
        });
    action
}

/// The support window: why, the support button, the shout-outs wall and the credits.
/// Esc, a click outside and Close all close it; the primary button has focus when it opens.
pub fn show_modal(ctx: &egui::Context, support: &Support, focus_primary: bool) -> Option<Action> {
    let t = tokens(ctx);
    let snap = support.snapshot();
    if snap.loading {
        ctx.request_repaint_after(Duration::from_millis(50));
    }
    let screen = ctx.content_rect();
    let width = 540.0_f32.min((screen.width() - 32.0).max(320.0));
    let wall_height = (screen.height() * 0.34).clamp(130.0, 280.0);
    let host = support.config().page_host().to_string();
    let mut action = None;

    let frame = egui::Frame::window(&ctx.global_style()).inner_margin(18);
    let modal = egui::Modal::new(Id::unique("rg_support")).frame(frame).show(ctx, |ui| {
        ui.set_width(width - 36.0);
        ui.set_max_height(screen.height() * 0.88);
        ui.spacing_mut().item_spacing.y = 9.0;

        ui.horizontal(|ui| {
            heart(ui, 20.0, t.accent);
            ui.label(RichText::new(format!("Support {}", crate::build_info::NAME)).strong().size(17.5).color(t.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("v{} · {} · askit.fun", crate::build_info::VERSION, product::LICENSE_SHORT))
                        .size(11.0)
                        .color(t.text_muted),
                );
            });
        });
        ui.label(
            RichText::new(
                "RustGuitar is free, with no ads and no tracking. Support from the people who use it keeps it that way and pays for the time that goes into it.",
            )
            .size(12.5)
            .color(t.text),
        );

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let primary = ui.add(primary_button(t, "Support RustGuitar").min_size(vec2(150.0, 30.0)));
            if focus_primary {
                primary.request_focus();
            }
            if primary.clicked() {
                action = Some(Action::OpenSupportPage);
            }
            if underlined_link(ui, &host, t).on_hover_text(product::SUPPORT_URL).clicked() {
                action = Some(Action::OpenSupportPage);
            }
        });

        ui.add_space(2.0);
        let shoutouts = snap.wall.as_ref().map(|w| w.shoutouts.as_slice()).unwrap_or(&[]);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Supporters' shout-outs").strong().size(13.0).color(t.text));
            if let Some(w) = snap.wall.as_ref().filter(|w| !w.shoutouts.is_empty()) {
                ui.label(RichText::new(format!("({})", w.count())).size(12.0).color(t.text_muted));
            }
        });

        let well = ui.visuals().extreme_bg_color;
        egui::Frame::NONE.fill(well).stroke(Stroke::new(1.0, t.border)).corner_radius(8).inner_margin(Margin::symmetric(0, 2)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical().id_salt("rg_shoutouts").max_height(wall_height).auto_shrink([false, true]).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if shoutouts.is_empty() {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| {
                        if snap.loading {
                            ui.horizontal(|ui| {
                                ui.add_space((ui.available_width() * 0.34).max(8.0));
                                ui.spinner();
                                ui.label(RichText::new("Loading shout-outs…").size(12.0).color(t.text_muted));
                            });
                        } else {
                            ui.label(RichText::new("No shout-outs yet. Be among the first to support RustGuitar.").size(12.0).color(t.text_muted));
                        }
                    });
                    ui.add_space(20.0);
                    return;
                }
                for (i, s) in shoutouts.iter().enumerate() {
                    if i > 0 {
                        divider(ui, t);
                    }
                    shoutout_row(ui, s, t);
                }
                if !snap.loading
                    && !snap.live
                    && let Some(at) = snap.wall.as_ref().map(|w| w.fetched_at).filter(|&at| at > 0)
                {
                    divider(ui, t);
                    egui::Frame::NONE.inner_margin(Margin::symmetric(12, 7)).show(ui, |ui| {
                        ui.label(RichText::new(support::stale_notice(at, store::now_ms())).size(11.0).color(t.text_muted));
                    });
                }
            });
        });

        let inner = width - 36.0;
        card(ui, inner, well, t.border, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.spacing_mut().interact_size.y = 16.0; // text rows, not button-height rows
            ui.label(RichText::new("About & credits").strong().size(12.5).color(t.text));
            for (name, url, what) in product::CREDITS {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(RichText::new("•").size(11.5).color(t.text_muted));
                    ui.hyperlink_to(RichText::new(*name).strong().size(11.5), *url).on_hover_text(*url);
                    ui.label(RichText::new(format!("— {what}")).size(11.5).color(t.text));
                });
            }
            ui.label(RichText::new(product::CREDITS_FOOTER).size(10.5).color(t.text_muted));
        });

        // a horizontal row first, so the right-aligned layout takes one row, not the rest of the window
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new("Close").min_size(vec2(76.0, 28.0))).clicked() {
                    action = Some(Action::Close);
                }
            });
        });
    });
    if action.is_none() && modal.should_close() {
        action = Some(Action::Close);
    }
    action
}

/// Muted underlined text that lights up on hover (the page address next to the button).
fn underlined_link(ui: &mut Ui, text: &str, t: Tokens) -> egui::Response {
    let font = egui::FontId::proportional(12.0);
    let size = ui.painter().layout_no_wrap(text.to_string(), font.clone(), t.text_muted).size();
    let (rect, r) = ui.allocate_exact_size(size + vec2(4.0, 4.0), Sense::click());
    let color = if r.hovered() { t.text } else { t.text_muted };
    let p = ui.painter();
    p.text(pos2(rect.left() + 2.0, rect.center().y), Align2::LEFT_CENTER, text, font, color);
    let y = rect.bottom() - 2.0;
    p.hline(rect.left() + 2.0..=rect.right() - 2.0, y, Stroke::new(1.0, color.gamma_multiply(0.8)));
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn divider(ui: &mut Ui, t: Tokens) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, t.border));
}

fn shoutout_row(ui: &mut Ui, s: &Shoutout, t: Tokens) {
    egui::Frame::NONE.inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new(s.name.trim()).strong().size(12.5).color(t.text));
            let (fg, fill, stroke) = if s.is_recurring() {
                (t.accent, t.accent.gamma_multiply(0.12), t.accent.gamma_multiply(0.45))
            } else {
                (t.text_muted, Color32::TRANSPARENT, t.border)
            };
            egui::Frame::NONE
                .fill(fill)
                .stroke(Stroke::new(1.0, stroke))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(7, 1))
                .show(ui, |ui| ui.label(RichText::new(s.badge()).size(10.5).color(fg)));
            let meta = s.meta();
            if !meta.is_empty() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(meta).size(11.5).color(t.text_muted)));
            }
        });
        let msg = s.message.trim();
        if !msg.is_empty() {
            ui.add(egui::Label::new(RichText::new(format!("“{msg}”")).size(12.0).color(t.text)).wrap().selectable(true));
        }
    });
}
