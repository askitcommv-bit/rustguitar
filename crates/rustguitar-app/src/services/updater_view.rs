//! The "Software update" window: version and repository, the current state in one card, and
//! the buttons that move it along. Same layout and states as OpenRig's updater. Builds that
//! can't update themselves (from source, on Linux) show how to rebuild instead of a download.

use super::{badge, card, primary_button};
use crate::ui_kit::Tokens;
use egui::{Align, Color32, Id, Layout, ProgressBar, RichText, ScrollArea, Vec2};
use rg_services::store;
use rg_services::updater::{UpdateStatus, Updater};
use std::time::Duration;

const WIDTH: f32 = 460.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    CheckNow,
    DownloadAndRestart,
    RestartNow,
    Close,
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

pub fn show(ctx: &egui::Context, updater: &Updater) -> Option<Action> {
    let status = updater.status();
    if matches!(status, UpdateStatus::Checking | UpdateStatus::Downloading { .. }) {
        // the spinner and progress bar animate; the worker also wakes us on each change
        ctx.request_repaint_after(Duration::from_millis(33));
    }
    let t = Tokens::for_dark(ctx.theme() == egui::Theme::Dark);
    let cfg = updater.config();
    let current = cfg.current_version.tag();
    let repo = cfg.repo();
    let releases = cfg.releases_page_url();
    let page = match &status {
        UpdateStatus::Available(info) | UpdateStatus::Downloading { info, .. } => info.html_url.clone(),
        _ => releases.clone(),
    };
    let (badge_text, badge_color) = match &status {
        UpdateStatus::Idle => ("READY".to_string(), t.text_muted),
        UpdateStatus::Checking => ("CHECKING…".to_string(), t.play),
        UpdateStatus::UpToDate { .. } => ("UP TO DATE".to_string(), t.success),
        UpdateStatus::Available(info) => (format!("UPDATE AVAILABLE: {}", info.version.tag()), t.accent),
        UpdateStatus::Downloading { .. } => ("DOWNLOADING…".to_string(), t.play),
        UpdateStatus::ReadyToRestart { .. } => ("READY TO INSTALL".to_string(), t.success),
        UpdateStatus::Error(_) => ("FAILED".to_string(), t.danger),
    };
    let tinted = |c: Color32| t.surface.lerp_to_gamma(c, if t.dark { 0.08 } else { 0.06 });
    let mut action = None;

    let frame = egui::Frame::window(&ctx.global_style()).inner_margin(18);
    let modal = egui::Modal::new(Id::unique("rg_updater")).frame(frame).show(ctx, |ui| {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.label(RichText::new("Software update").size(16.0).strong().color(t.text));

        card(ui, WIDTH, t.control.gamma_multiply(0.6), badge_color.gamma_multiply(0.45), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{} {current}", cfg.product_name)).strong().size(13.5).color(t.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| badge(ui, &badge_text, badge_color));
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("GitHub repository:").size(11.5).color(t.text_muted));
                ui.hyperlink_to(RichText::new(&repo).size(11.5), &releases).on_hover_text("Open the releases page in your browser");
            });
        });

        match &status {
            UpdateStatus::Idle => {
                card(ui, WIDTH, t.surface, t.border, |ui| {
                    ui.label(RichText::new("Click Check now to look for a newer release on GitHub.").size(12.0).color(t.text_muted));
                });
            }
            UpdateStatus::Checking => {
                card(ui, WIDTH, tinted(t.play), t.play.gamma_multiply(0.45), |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Asking GitHub for the latest release…").size(12.5).color(t.text));
                    });
                });
            }
            UpdateStatus::UpToDate { checked_at_ms, note } => {
                card(ui, WIDTH, tinted(t.success), t.success.gamma_multiply(0.45), |ui| {
                    ui.label(RichText::new(format!("You're running the latest version ({current}).")).strong().size(12.5).color(t.success));
                    if let Some(n) = note {
                        ui.label(RichText::new(n).size(11.5).color(t.text_muted));
                    }
                    let age = store::format_age(*checked_at_ms, store::now_ms());
                    ui.label(RichText::new(format!("Checked {age}")).size(11.0).color(t.text_muted));
                });
            }
            UpdateStatus::Available(info) => {
                card(ui, WIDTH, tinted(t.accent), t.accent.gamma_multiply(0.55), |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{} {} is available", cfg.product_name, info.version.tag()))
                                .strong()
                                .size(13.5)
                                .color(t.text),
                        );
                        if cfg.self_update && info.sha256_url.is_some() {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| badge(ui, "SHA-256", t.success))
                                .response
                                .on_hover_text("The download is checked against the release's SHA-256 checksum");
                        }
                    });
                    if cfg.self_update {
                        let size = if info.asset_size > 0 { format!(" · {}", megabytes(info.asset_size)) } else { String::new() };
                        ui.label(RichText::new(format!("Download: {}{size}", info.asset_name)).size(11.5).color(t.text_muted));
                    } else {
                        rebuild_hint(ui, t);
                    }
                    ui.add_space(4.0);
                    ui.label(RichText::new("What's new").strong().size(11.5).color(t.text));
                    egui::Frame::NONE
                        .fill(ui.visuals().extreme_bg_color)
                        .stroke(egui::Stroke::new(1.0, t.border))
                        .corner_radius(6)
                        .inner_margin(8)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ScrollArea::vertical().max_height(190.0).auto_shrink([false, true]).show(ui, |ui| {
                                let notes = if info.notes.is_empty() { "No release notes." } else { info.notes.as_str() };
                                ui.add(egui::Label::new(RichText::new(notes).size(11.5).color(t.text)).wrap().selectable(true));
                            });
                        });
                });
            }
            UpdateStatus::Downloading { info, downloaded, total, phase } => {
                card(ui, WIDTH, tinted(t.play), t.play.gamma_multiply(0.55), |ui| {
                    ui.label(
                        RichText::new(format!("Updating to {} ({})", info.version.tag(), info.asset_name))
                            .strong()
                            .size(12.5)
                            .color(t.text),
                    );
                    let frac = if *total > 0 { (*downloaded as f32 / *total as f32).clamp(0.0, 1.0) } else { 0.0 };
                    let text = if *total > 0 {
                        format!("{}% · {} / {}", (frac * 100.0).round() as u32, megabytes(*downloaded), megabytes(*total))
                    } else {
                        megabytes(*downloaded)
                    };
                    ui.add(ProgressBar::new(frac).text(text).fill(t.play).animate(true));
                    ui.label(RichText::new(phase.label()).size(11.5).color(t.play));
                });
            }
            UpdateStatus::ReadyToRestart { tag } => {
                card(ui, WIDTH, tinted(t.success), t.success.gamma_multiply(0.55), |ui| {
                    ui.label(RichText::new(format!("Update {tag} is downloaded and verified.")).strong().size(12.5).color(t.success));
                    ui.label(
                        RichText::new(format!("It's installed when {} closes, and then starts again.", cfg.product_name))
                            .size(11.5)
                            .color(t.text_muted),
                    );
                });
            }
            UpdateStatus::Error(e) => {
                card(ui, WIDTH, tinted(t.danger), t.danger.gamma_multiply(0.55), |ui| {
                    ui.label(RichText::new("The update didn't work").strong().size(12.5).color(t.danger));
                    ui.add(egui::Label::new(RichText::new(e).size(11.5).color(t.text)).wrap().selectable(true));
                });
            }
        }

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.set_min_width(WIDTH);
            if ui.add(egui::Button::new("View on GitHub").min_size(Vec2::new(112.0, 28.0))).on_hover_text(&page).clicked() {
                ctx.open_url(egui::OpenUrl::new_tab(&page));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new("Close").min_size(Vec2::new(72.0, 28.0))).clicked() {
                    action = Some(Action::Close);
                }
                if !cfg.self_update && matches!(status, UpdateStatus::Available(_)) {
                    if ui.add(primary_button(t, "Open release page").min_size(Vec2::new(136.0, 28.0))).on_hover_text(&page).clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(&page));
                    }
                    return;
                }
                let primary = match &status {
                    UpdateStatus::Available(_) => Some(("Download & restart", Action::DownloadAndRestart, 148.0)),
                    UpdateStatus::ReadyToRestart { .. } => Some(("Restart now", Action::RestartNow, 112.0)),
                    UpdateStatus::Idle | UpdateStatus::UpToDate { .. } | UpdateStatus::Error(_) => {
                        Some(("Check now", Action::CheckNow, 96.0))
                    }
                    UpdateStatus::Checking | UpdateStatus::Downloading { .. } => None,
                };
                if let Some((label, a, w)) = primary
                    && ui.add(primary_button(t, label).min_size(Vec2::new(w, 28.0))).clicked()
                {
                    action = Some(a);
                }
            });
        });
    });
    if action.is_none() && modal.should_close() {
        action = Some(Action::Close);
    }
    action
}

/// How a build that cannot self-update updates: on macOS (outside a `.app` bundle) point to the
/// GitHub download; elsewhere (Linux source builds) show the rebuild command ready to copy.
fn rebuild_hint(ui: &mut egui::Ui, t: Tokens) {
    #[cfg(target_os = "macos")]
    {
        ui.label(
            RichText::new(
                "Download the latest macOS release from GitHub and drag RustGuitar.app into Applications to enable in-app updates.",
            )
            .size(11.5)
            .color(t.text_muted),
        );
    }
    #[cfg(not(target_os = "macos"))]
    {
        ui.label(
            RichText::new("This copy was built from source. To update, get the new source and build it again:")
                .size(11.5)
                .color(t.text_muted),
        );
        ui.horizontal(|ui| {
            let cmd = crate::product::REBUILD_COMMAND;
            egui::Frame::NONE.fill(ui.visuals().extreme_bg_color).corner_radius(4).inner_margin(egui::Margin::symmetric(6, 3)).show(
                ui,
                |ui| {
                    ui.add(egui::Label::new(RichText::new(cmd).monospace().size(11.5).color(t.text)).selectable(true));
                },
            );
            if ui.small_button("Copy").on_hover_text("Copy the command").clicked() {
                ui.ctx().copy_text(cmd.to_string());
            }
        });
    }
}
