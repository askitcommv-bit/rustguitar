//! The app's side of the online services in `rg-services`: the update and support windows,
//! the one-time welcome card, the heart and "Update" pill in the top bar, and when things run.
//!
//! Startup never waits on the network: the quiet update check starts a few seconds after the
//! window is up (and reuses a cached answer for 12 hours), and the shout-outs are fetched only
//! when the support window opens.

mod support_view;
mod updater_view;

use crate::product;
use crate::ui_kit::{Icon, Tokens, icons};
use egui::{Color32, CornerRadius, Margin, Rect, RichText, Sense, Stroke, Ui, vec2};
use rg_services::support::Support;
use rg_services::updater::{CheckMode, UpdateStatus, Updater};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The quiet update check waits this long after startup, so it never competes with the first
/// frames, the audio device or the SoundFont load.
const STARTUP_CHECK_DELAY: Duration = Duration::from_secs(5);

pub struct Services {
    updater: Updater,
    support: Support,
    updater_open: bool,
    support_open: bool,
    /// Focus the support window's primary button on its first frame.
    support_just_opened: bool,
    started: Instant,
    startup_check_pending: bool,
}

impl Services {
    pub fn new(ctx: &egui::Context) -> Self {
        let repaint = |ctx: &egui::Context| {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint()) as rg_services::Waker
        };
        Services {
            updater: Updater::new(product::updater_config(), repaint(ctx)),
            support: Support::new(product::support_config(), repaint(ctx)),
            updater_open: false,
            support_open: false,
            support_just_opened: false,
            started: Instant::now(),
            startup_check_pending: true,
        }
    }

    /// Housekeeping each frame: the delayed startup check and the restart after an update.
    pub fn tick(&mut self, ctx: &egui::Context) {
        if self.startup_check_pending {
            let waited = self.started.elapsed();
            if waited >= STARTUP_CHECK_DELAY {
                self.startup_check_pending = false;
                self.updater.check(CheckMode::Background);
            } else {
                ctx.request_repaint_after(STARTUP_CHECK_DELAY - waited);
            }
        }
        if self.updater.take_restart_request() {
            // goes through the usual "save your changes?" guard
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// The one-time welcome card is still to be closed (other corner cards wait for it).
    pub fn welcome_pending(&self) -> bool {
        !self.support.prompt_seen()
    }

    /// While one of these windows is open, the editor's keyboard shortcuts stay off.
    pub fn is_modal_open(&self) -> bool {
        self.updater_open || self.support_open
    }

    /// Help → Check for updates: always asks GitHub, unless an update is already on its way.
    pub fn open_updater(&mut self) {
        self.updater_open = true;
        let status = self.updater.status();
        let in_flight =
            matches!(status, UpdateStatus::Available(_) | UpdateStatus::Downloading { .. } | UpdateStatus::ReadyToRestart { .. });
        if !in_flight {
            self.updater.check(CheckMode::Manual);
        }
    }

    /// Help → Support RustGuitar (and the heart): shows the cached wall and refreshes it.
    pub fn open_support(&mut self) {
        self.support.dismiss_prompt();
        if !self.support_open {
            self.support_open = true;
            self.support_just_opened = true;
        }
        self.support.refresh();
    }

    /// The heart and, when there is one, the update pill. Called in the top bar's right-to-left
    /// layout, so the heart ends up rightmost.
    pub fn top_bar(&mut self, ui: &mut Ui) {
        if heart_button(ui, self.support_open) {
            self.open_support();
        }
        let t = Tokens::of(ui);
        let pill = match self.updater.status() {
            UpdateStatus::Available(info) => Some((
                format!("Update {}", info.version.tag()),
                format!("RustGuitar {} is out: see what's new and update", info.version.tag()),
            )),
            UpdateStatus::Downloading { .. } | UpdateStatus::ReadyToRestart { .. } => {
                Some(("Updating…".to_string(), "Show the update's progress".to_string()))
            }
            _ => None,
        };
        if let Some((label, tip)) = pill {
            let b =
                egui::Button::new(RichText::new(label).size(12.5).strong().color(Color32::WHITE)).fill(t.success).min_size(vec2(0.0, 24.0));
            if ui.add(b).on_hover_text(tip).clicked() {
                self.open_updater();
            }
        }
    }

    /// Right end of the status bar, as in every askit.fun app: "by askit.fun | Updates".
    /// Called in the status bar's right-to-left layout, so the credit ends up rightmost.
    pub fn footer(&mut self, ui: &mut Ui) {
        let t = Tokens::of(ui);
        ui.hyperlink_to(RichText::new("by askit.fun").size(11.5).strong().color(t.accent), "https://askit.fun")
            .on_hover_text("Visit askit.fun");
        ui.separator();
        let (label, color) = match self.updater.status() {
            UpdateStatus::Available(info) => (format!("Update {}", info.version.tag()), t.success),
            UpdateStatus::Checking => ("Checking…".to_string(), t.accent),
            UpdateStatus::Downloading { .. } | UpdateStatus::ReadyToRestart { .. } => ("Updating…".to_string(), t.accent),
            _ => ("Updates".to_string(), t.text_muted),
        };
        if ui
            .add(egui::Button::new(RichText::new(label).size(11.5).color(color)).frame(false))
            .on_hover_text("Check for RustGuitar updates on GitHub")
            .clicked()
        {
            self.open_updater();
        }
    }

    /// The windows and the welcome card. `score` is the area the welcome card sits in.
    pub fn show(&mut self, ctx: &egui::Context, score: Rect) {
        if self.updater_open {
            match updater_view::show(ctx, &self.updater) {
                Some(updater_view::Action::CheckNow) => self.updater.check(CheckMode::Manual),
                Some(updater_view::Action::DownloadAndRestart) => self.updater.download_and_stage(),
                Some(updater_view::Action::RestartNow) => self.updater.request_restart(),
                Some(updater_view::Action::Close) => self.updater_open = false,
                None => {}
            }
        }
        if self.support_open {
            let focus = std::mem::take(&mut self.support_just_opened);
            match support_view::show_modal(ctx, &self.support, focus) {
                Some(support_view::Action::OpenSupportPage) => ctx.open_url(egui::OpenUrl::new_tab(product::SUPPORT_URL)),
                Some(support_view::Action::Close) => self.support_open = false,
                None => {}
            }
        } else if !self.support.prompt_seen() && !self.updater_open {
            match support_view::show_welcome_card(ctx, score) {
                Some(support_view::WelcomeAction::OpenSupportPage) => {
                    ctx.open_url(egui::OpenUrl::new_tab(product::SUPPORT_URL));
                    self.support.dismiss_prompt();
                }
                Some(support_view::WelcomeAction::Dismiss) => self.support.dismiss_prompt(),
                None => {}
            }
        }
    }

    /// Installs a downloaded update as the app exits.
    pub fn on_exit(&self) {
        self.updater.apply_on_exit();
    }
}

/// The quiet heart in the top bar: muted, accent on hover or while the window is open.
fn heart_button(ui: &mut Ui, open: bool) -> bool {
    let t = Tokens::of(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    let lit = open || r.hovered();
    if ui.is_rect_visible(rect) {
        if lit {
            ui.painter().rect_filled(rect, 6.0, t.control);
        }
        let color = if lit { t.accent } else { t.text_muted.lerp_to_gamma(t.text, 0.45) };
        icons::paint(ui.painter(), rect.shrink(6.5), Icon::Heart, color);
    }
    r.on_hover_text("Support RustGuitar: it's free. See the supporters' shout-outs, or support it yourself.").clicked()
}

/// A rounded card with a thin border, `width` wide including its padding.
fn card<R>(ui: &mut Ui, width: f32, fill: Color32, border: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let pad = 12.0;
    egui::Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(pad as i8))
        .show(ui, |ui| {
            let inner = (width - 2.0 * pad).max(40.0);
            ui.set_min_width(inner);
            ui.set_max_width(inner);
            add(ui)
        })
        .inner
}

/// A small pill label ("UP TO DATE", "SHA-256").
fn badge(ui: &mut Ui, label: &str, color: Color32) {
    egui::Frame::NONE
        .fill(color.gamma_multiply(0.14))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(label).strong().size(10.5).color(color));
        });
}

/// The accent-filled main button of a window.
fn primary_button(t: Tokens, text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).strong().color(Color32::WHITE)).fill(t.accent)
}
