//! The window chrome: one slim top bar (menus · transport · view toggles)
//! and a quiet status bar. Panels and the score live in `app.rs`.

use super::menu_model::shortcut_label;
use super::{App, clock};
use crate::ui_kit::{Icon, Tokens, icons, widgets};
use egui::{Align, Layout, Rect, RichText, Sense, Ui, UiBuilder, pos2, vec2};
use tg_player::Status;

pub(super) const TOP_BAR_HEIGHT: f32 = 46.0;
pub(super) const STATUS_BAR_HEIGHT: f32 = 26.0;

/// Fixed parts of the top bar that are not measured (logical points).
const BRAND_W: f32 = 32.0;
const UNDO_W: f32 = 72.0;
#[cfg(not(target_os = "macos"))]
const MENU_BUTTON_W: f32 = 30.0;
const GAP: f32 = 16.0;

/// Layout memory of the top bar: widths measured last frame decide this
/// frame's arrangement (0 = not measured yet).
pub(super) struct ChromeState {
    #[cfg(not(target_os = "macos"))]
    menus_w: f32,
    /// Transport as last drawn, to centre it.
    transport_w: f32,
    /// Transport with every control, to decide when to drop some.
    transport_full_w: f32,
    right_w: f32,
    /// Where the transport was drawn last frame. It is not re-centred while a
    /// mouse button is held or on the frame it is released (a slider still
    /// reads the pointer then): a width change anywhere in the transport would
    /// otherwise shift the speed slider under the pointer that sets it. Items
    /// left of the slider must keep a steady width as well, which is why the
    /// readouts reserve room for their widest value.
    transport_x: Option<f32>,
    /// Tempo popover state: whether edits propagate to the end of the song.
    tempo_to_end: bool,
    /// In-flight BPM while dragging the tempo slider (committed once on release).
    tempo_drag: Option<f32>,
    /// Recent tap timestamps for Tap Tempo.
    tap_times: Vec<std::time::Instant>,
}

impl Default for ChromeState {
    fn default() -> Self {
        ChromeState {
            #[cfg(not(target_os = "macos"))]
            menus_w: 0.0,
            transport_w: 0.0,
            transport_full_w: 0.0,
            right_w: 0.0,
            transport_x: None,
            tempo_to_end: true,
            tempo_drag: None,
            tap_times: Vec::new(),
        }
    }
}

impl App {
    /// Menus · undo/redo on the left, transport centred, view toggles on the
    /// right. When the window gets narrow the menus fold into ☰ first, then
    /// the transport drops its tempo readout and speed slider.
    pub(super) fn top_bar(&mut self, ui: &mut Ui) {
        let full = ui.available_rect_before_wrap();
        let row = |r: Rect, layout: Layout| UiBuilder::new().max_rect(r).layout(layout);
        let est = |measured: f32, guess: f32| if measured > 0.0 { measured } else { guess };
        let fixed = BRAND_W + UNDO_W + est(self.chrome.right_w, 230.0) + 2.0 * GAP;
        let transport_full = est(self.chrome.transport_full_w, 600.0);
        #[cfg(not(target_os = "macos"))]
        let inline_menus = fixed + est(self.chrome.menus_w, 520.0) + transport_full <= full.width();
        #[cfg(not(target_os = "macos"))]
        let compact = !inline_menus && fixed + MENU_BUTTON_W + transport_full > full.width();
        #[cfg(target_os = "macos")]
        let compact = fixed + transport_full > full.width();

        // left: brand, menus (non-macOS), undo/redo
        let left = ui
            .scope_builder(row(full, Layout::left_to_right(Align::Center)), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.spacing_mut().button_padding = vec2(9.0, 4.0);
                // menu titles are plain text until hovered or open
                ui.visuals_mut().widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
                let t = Tokens::of(ui);
                let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                icons::paint(ui.painter(), r.shrink(3.0), Icon::Pick, t.accent);
                #[cfg(not(target_os = "macos"))]
                {
                    ui.add_space(4.0);
                    if inline_menus {
                        let x0 = ui.cursor().min.x;
                        self.menus(ui);
                        self.chrome.menus_w = ui.cursor().min.x - x0;
                    } else {
                        let r = widgets::icon_button(ui, Icon::Menu, "Menu");
                        egui::Popup::menu(&r).show(|ui| self.menus(ui));
                    }
                }
                widgets::divider(ui);
                if widgets::icon_button_enabled(ui, self.doc.can_undo(), Icon::Undo, &shortcut_label("Undo (Ctrl+Z)")).clicked() {
                    self.doc.undo();
                    self.after_edit();
                }
                if widgets::icon_button_enabled(ui, self.doc.can_redo(), Icon::Redo, &shortcut_label("Redo (Ctrl+Y)")).clicked() {
                    self.doc.redo();
                    self.after_edit();
                }
            })
            .response
            .rect;

        // right: view toggles (laid out right to left)
        let right = ui
            .scope_builder(row(full, Layout::right_to_left(Align::Center)), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                self.view_toggles(ui);
            })
            .response
            .rect;
        self.chrome.right_w = right.width();

        // centre: transport, centred on the window when there is room
        let w = self.chrome.transport_w.max(1.0);
        let min_x = left.max.x + GAP;
        let max_x = (right.min.x - GAP - w).max(min_x);
        let x = match self.chrome.transport_x {
            Some(x) if ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) => x,
            _ => (full.center().x - w / 2.0).clamp(min_x, max_x),
        };
        self.chrome.transport_x = Some(x);
        let center = Rect::from_min_max(pos2(x, full.min.y), pos2(right.min.x.max(x), full.max.y));
        let used = ui.scope_builder(row(center, Layout::left_to_right(Align::Center)), |ui| self.transport(ui, compact)).response.rect;
        self.chrome.transport_w = used.width();
        #[cfg(feature = "snapshot")]
        if let Some(s) = &mut self.snapshot {
            s.mark("transport", used);
        }
        if !compact {
            self.chrome.transport_full_w = used.width();
        }
        ui.allocate_rect(full, Sense::hover());
    }

    fn transport(&mut self, ui: &mut Ui, compact: bool) {
        ui.spacing_mut().item_spacing.x = 2.0;
        if widgets::icon_button(ui, Icon::ToStart, "Back to the start").clicked() {
            self.editor.goto(&self.doc.song, self.editor.caret.track, 0, 0);
            if self.playback.is_playing() {
                let rev = self.doc.revision;
                self.playback.play_from(&self.doc.song, rev, 0, 0);
            }
        }
        if widgets::icon_button(ui, Icon::PrevBar, &shortcut_label("Previous measure (Ctrl+←)")).clicked() {
            let song = self.doc.song.clone();
            self.editor.move_measure(&song, -1);
        }
        ui.add_space(2.0);
        let playing = self.playback.is_playing() || self.playback.player.is_counting_in();
        if widgets::play_button(ui, playing, "Play / pause (Space)").clicked() {
            self.toggle_play();
        }
        ui.add_space(2.0);
        if widgets::icon_button(ui, Icon::Stop, "Stop (Esc)").clicked() {
            self.stop();
        }
        if widgets::icon_button(ui, Icon::NextBar, &shortcut_label("Next measure (Ctrl+→)")).clicked() {
            let song = self.doc.song.clone();
            self.editor.move_measure(&song, 1);
        }
        ui.add_space(8.0);
        widgets::readout(ui, &format!("{} / {}", clock(self.playback.elapsed()), clock(self.playback.length())), "8:88.8 / 8:88.8");
        ui.add_space(6.0);
        self.tempo_button(ui);
        ui.add_space(4.0);
        self.metronome_button(ui);
        widgets::icon_toggle(ui, &mut self.playback.count_in, Icon::CountIn, "Count-in before playing");
        self.loop_controls(ui, compact);
    }

    /// Clickable tempo pill (`♩ 120`). Opens a popover to edit the song's written
    /// tempo (BPM slider, nudge buttons, Tap Tempo) or adjust playback speed.
    fn tempo_button(&mut self, ui: &mut Ui) {
        let t = Tokens::of(ui);
        let m = self.playback.score_position(&self.doc.song).map(|(m, _)| m).unwrap_or(self.editor.caret.measure);
        let written_bpm = self.doc.song.headers.get(m).map(|h| h.tempo.quarter_bpm()).unwrap_or(120.0);
        let speed = self.playback.player.speed();
        let effective_bpm = written_bpm * speed;
        let label = format!("♩ {effective_bpm:.0}");
        let tip = if (speed - 1.0).abs() > 0.005 {
            format!("Tempo: {effective_bpm:.0} BPM ({written_bpm:.0} BPM at {:.0}% speed) - click to change", speed * 100.0)
        } else {
            format!("Tempo: {written_bpm:.0} BPM - click to change")
        };

        let font = egui::FontId::proportional(13.0);
        let galley = ui.painter().layout_no_wrap(label, font.clone(), t.text);
        // Room for three digits at any tempo: a pill that shrank from "♩ 100" to
        // "♩ 99" shifted the centred transport, and the speed slider with it.
        let widest = widgets::text_width(ui, "♩ 888", font);
        let size = vec2((galley.size().x.max(widest) + 16.0).max(58.0), 28.0);
        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
        let popup_open = egui::Popup::is_id_open(ui.ctx(), r.id.with("tempo_popup"));
        if ui.is_rect_visible(rect) {
            let p = ui.painter();
            let pressed = r.is_pointer_button_down_on();
            let bg = if popup_open {
                t.accent_soft
            } else if pressed {
                t.control_hover
            } else if r.hovered() {
                t.control
            } else {
                egui::Color32::TRANSPARENT
            };
            if bg != egui::Color32::TRANSPARENT {
                p.rect_filled(rect, 6.0, bg);
            }
            let fg = if popup_open {
                t.accent
            } else if r.hovered() {
                t.text
            } else {
                t.text_muted.lerp_to_gamma(t.text, 0.55)
            };
            p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, fg);
        }
        let r = r.on_hover_text(tip);

        egui::Popup::from_toggle_button_response(&r)
            .id(r.id.with("tempo_popup"))
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_min_width(240.0);
                let caret_m = self.editor.caret.measure.min(self.doc.song.headers.len().saturating_sub(1));
                let cur_bpm = self.doc.song.headers.get(caret_m).map(|h| h.tempo.quarter_bpm() as f32).unwrap_or(120.0);
                let to_end = self.chrome.tempo_to_end;

                widgets::section(ui, &format!("Song tempo (bar {})", caret_m + 1));
                let mut bpm = self.chrome.tempo_drag.unwrap_or(cur_bpm);
                let slider = ui.add(egui::Slider::new(&mut bpm, 30.0..=300.0).step_by(1.0).suffix(" BPM"));
                if slider.dragged() {
                    self.chrome.tempo_drag = Some(bpm);
                } else if slider.drag_stopped() || slider.changed() {
                    self.chrome.tempo_drag = None;
                    self.set_song_tempo(caret_m, bpm.round(), to_end);
                } else if !slider.has_focus() {
                    self.chrome.tempo_drag = None;
                }

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for delta in [-10i32, -5, -1, 1, 5, 10] {
                        let text = if delta > 0 { format!("+{delta}") } else { format!("{delta}") };
                        if ui.add(egui::Button::new(text).min_size(vec2(30.0, 24.0))).clicked() {
                            let next = (cur_bpm.round() + delta as f32).clamp(20.0, 360.0);
                            self.set_song_tempo(caret_m, next, to_end);
                        }
                    }
                });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(egui::Button::new("Tap tempo").min_size(vec2(84.0, 26.0)))
                        .on_hover_text("Tap repeatedly on the beat to set the song tempo")
                        .clicked()
                    {
                        let now = std::time::Instant::now();
                        if self.chrome.tap_times.last().is_some_and(|prev| now.duration_since(*prev).as_secs_f64() > 2.0) {
                            self.chrome.tap_times.clear();
                        }
                        self.chrome.tap_times.push(now);
                        if self.chrome.tap_times.len() > 8 {
                            self.chrome.tap_times.remove(0);
                        }
                        if self.chrome.tap_times.len() >= 2 {
                            let span = now.duration_since(self.chrome.tap_times[0]).as_secs_f64();
                            let beats = (self.chrome.tap_times.len() - 1) as f64;
                            if span > 0.05 {
                                let tapped = (60.0 * beats / span).round().clamp(30.0, 300.0) as f32;
                                self.set_song_tempo(caret_m, tapped, to_end);
                            }
                        }
                    }
                    ui.checkbox(&mut self.chrome.tempo_to_end, "To end of song");
                });

                ui.separator();
                widgets::section(ui, "Playback speed");
                let trainer_active = self.playback.trainer().is_some();
                ui.add_enabled_ui(!trainer_active, |ui| {
                    let mut pct = (self.playback.player.speed() * 100.0) as f32;
                    if ui.add(egui::Slider::new(&mut pct, 25.0..=200.0).step_by(5.0).suffix("%")).changed() {
                        self.playback.player.set_speed(pct as f64 / 100.0);
                        ui.ctx().request_repaint(); // the tempo pill was drawn with the old speed
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for preset in [50u32, 75, 100, 125] {
                            let active = ((self.playback.player.speed() * 100.0).round() as u32) == preset;
                            if ui.selectable_label(active, format!("{preset}%")).clicked() {
                                self.playback.player.set_speed(preset as f64 / 100.0);
                                ui.ctx().request_repaint();
                            }
                        }
                    });
                });
                if trainer_active {
                    ui.weak("Controlled by Speed trainer while looping.");
                }
            });
    }

    /// Metronome toggle. Right-click sets the click volume; while playing,
    /// the button pulses on every beat (stronger on the downbeat).
    fn metronome_button(&mut self, ui: &mut Ui) {
        let mut met = self.playback.metronome;
        let tip = format!(
            "Metronome ({}), volume {:.0}%. Right-click for volume.",
            super::menu_model::metronome_shortcut(),
            self.playback.metronome_volume * 100.0
        );
        let r = widgets::icon_toggle(ui, &mut met, Icon::Metronome, &tip);
        if r.changed() {
            self.playback.set_metronome(met);
        }
        if let Some((beat, frac)) = self.playback.beat_phase(&self.doc.song) {
            widgets::beat_pulse(ui, r.rect, beat == 0, frac);
        }
        r.context_menu(|ui| {
            ui.set_min_width(190.0);
            let mut on = self.playback.metronome;
            if ui.checkbox(&mut on, "Metronome").changed() {
                self.playback.set_metronome(on);
            }
            let mut pct = self.playback.metronome_volume * 100.0;
            let slider = egui::Slider::new(&mut pct, 0.0..=150.0).step_by(5.0).suffix("%").text("Volume");
            if ui.add(slider).changed() {
                self.playback.set_metronome_volume(pct / 100.0);
            }
            if ui.button("Reset to 100%").clicked() {
                self.playback.set_metronome_volume(1.0);
            }
        });
    }

    /// Right side of the top bar. Called in a right-to-left layout, so the
    /// first item added is the rightmost.
    fn view_toggles(&mut self, ui: &mut Ui) {
        self.services.top_bar(ui);
        widgets::divider(ui);
        let mut dark = self.settings.dark;
        let (icon, tip) = if dark { (Icon::Sun, "Light mode") } else { (Icon::Moon, "Dark mode") };
        if widgets::icon_button(ui, icon, tip).clicked() {
            dark = !dark;
            self.settings.dark = dark;
            crate::ui_kit::set_dark(ui.ctx(), dark);
        }
        widgets::divider(ui);
        self.volume_button(ui);
        self.panels_button(ui);
        widgets::divider(ui);
        let one_line = "One line: scroll sideways instead of wrapping (View menu: how playback follows)";
        let _r = widgets::icon_toggle(ui, &mut self.score.horizontal, Icon::OneLine, one_line);
        #[cfg(feature = "snapshot")]
        if let Some(s) = &mut self.snapshot {
            s.mark("one-line", _r.rect);
        }
        widgets::icon_toggle(ui, &mut self.score.multi_track, Icon::Tracks, "All tracks (multi-track view)");
        widgets::icon_toggle(ui, &mut self.score.show_tab, Icon::Tab, "Tablature");
        widgets::icon_toggle(ui, &mut self.score.show_notation, Icon::Notation, "Standard notation");
    }

    /// Consolidated panels & on-screen tools menu.
    fn panels_button(&mut self, ui: &mut Ui) {
        let any_panel = self.settings.show_inspector
            || self.settings.show_fretboard
            || self.settings.show_tracks
            || self.amp.open
            || self.tuner.open
            || self.lyrics_panel.open;
        let r = widgets::icon_state_button(ui, Icon::Panels, any_panel, "Panels (choose what is shown on screen)");
        egui::Popup::menu(&r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_min_width(215.0);
            widgets::section(ui, "Panels");
            ui.checkbox(&mut self.settings.show_inspector, "Edit panel");
            ui.checkbox(&mut self.settings.show_fretboard, "Instrument panel (neck / keys)");
            ui.checkbox(&mut self.settings.show_tracks, "Tracks panel");

            ui.separator();
            widgets::section(ui, "Tools");
            let mut amp_open = self.amp.open;
            if ui.checkbox(&mut amp_open, "Amp & tone").changed() {
                if amp_open {
                    self.open_amp_window();
                } else {
                    self.amp.open = false;
                }
            }
            let mut tuner_open = self.tuner.open;
            if ui.checkbox(&mut tuner_open, shortcut_label("Tuner (Ctrl+T)")).changed() {
                self.toggle_tuner();
            }
            let mut lyrics_open = self.lyrics_panel.open;
            if ui.checkbox(&mut lyrics_open, "Lyrics panel (Shift+Y)").changed() {
                if lyrics_open {
                    self.open_lyrics_panel();
                } else {
                    self.lyrics_panel.open = false;
                }
            }

            ui.separator();
            widgets::section(ui, "Score");
            ui.checkbox(&mut self.score.show_notation, "Standard notation");
            ui.checkbox(&mut self.score.show_tab, "Tablature");
            ui.checkbox(&mut self.score.show_lyrics, "Lyrics in score");
            ui.checkbox(&mut self.score.chord_diagrams, "Chord diagrams");
            ui.checkbox(&mut self.score.multi_track, "All tracks (multi-track)");
            ui.checkbox(&mut self.score.horizontal, "Horizontal scrolling (one line)");

            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Focus score").on_hover_text("Hide Edit, Instrument and Tracks panels").clicked() {
                    self.settings.show_inspector = false;
                    self.settings.show_fretboard = false;
                    self.settings.show_tracks = false;
                }
                if ui.button("Show default").on_hover_text("Show Edit, Instrument and Tracks panels").clicked() {
                    self.settings.show_inspector = true;
                    self.settings.show_fretboard = true;
                    self.settings.show_tracks = true;
                }
            });
        });
    }

    /// Global master volume & mute control. Left-click opens the volume slider and mute toggle;
    /// right-click (or middle-click) toggles mute immediately.
    fn volume_button(&mut self, ui: &mut Ui) {
        let muted = self.settings.master_muted || self.settings.master_volume <= 0.001;
        let icon = if muted { Icon::SpeakerMuted } else { Icon::Speaker };
        let tip = if self.settings.master_muted {
            "App muted — click for volume, right-click to unmute".to_string()
        } else {
            format!("Master volume {:.0}% — click for volume, right-click to mute", self.settings.master_volume * 100.0)
        };
        let r = widgets::icon_state_button(ui, icon, self.settings.master_muted, &tip);
        if r.secondary_clicked() || r.middle_clicked() {
            self.settings.master_muted = !self.settings.master_muted;
            self.apply_master_volume();
        }
        egui::Popup::menu(&r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_min_width(210.0);
            widgets::section(ui, "Master volume");
            let mut pct = self.settings.master_volume * 100.0;
            if ui.add(egui::Slider::new(&mut pct, 0.0..=100.0).step_by(1.0).suffix("%")).changed() {
                self.settings.master_volume = (pct / 100.0).clamp(0.0, 1.0);
                if self.settings.master_muted && self.settings.master_volume > 0.0 {
                    self.settings.master_muted = false;
                }
                self.apply_master_volume();
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let mute_label = if self.settings.master_muted { "Unmute app" } else { "Mute app" };
                if ui.selectable_label(self.settings.master_muted, mute_label).clicked() {
                    self.settings.master_muted = !self.settings.master_muted;
                    self.apply_master_volume();
                }
                if ui.button("Reset (60%)").clicked() {
                    self.settings.master_volume = 0.6;
                    self.settings.master_muted = false;
                    self.apply_master_volume();
                }
            });
        });
    }

    pub(super) fn status_bar(&mut self, ui: &mut Ui) {
        let t = Tokens::of(ui);
        let muted = |s: String| RichText::new(s).size(12.0).color(t.text_muted);
        ui.horizontal_centered(|ui| {
            let c = self.editor.caret;
            let song = &self.doc.song;
            let track = &song.tracks[c.track];
            let mut s = format!(
                "{} · Bar {} / {} · Beat {} · String {} · Voice {}",
                track.name,
                c.measure + 1,
                song.headers.len(),
                c.beat + 1,
                c.string,
                c.voice + 1
            );
            if let Some(n) = song.note(c.beat_ref(), c.voice, c.string) {
                let name = if song.track_is_percussion(c.track) {
                    tg_model::gm::drum_name(n.fret).to_string()
                } else {
                    tg_model::gm::note_name(track.note_pitch(n))
                };
                s.push_str(&format!(" · {name}"));
            }
            if let Some(span) = self.editor.span(song) {
                let what = match span {
                    tg_model::Span::Measures { first, last } => format!("{} measures selected", last - first + 1),
                    tg_model::Span::Beats { .. } => "beats selected".to_string(),
                };
                s.push_str(&format!("   ·   {what}"));
            }
            ui.label(muted(s.to_string()));

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.services.footer(ui);
                ui.separator();
                ui.label(muted(format!("UI {:.1} ms", self.ui_ms)))
                    .on_hover_text(format!("Average UI frame time; last sequence build {:.1} ms", self.playback.last_build_ms));
                match self.playback.status() {
                    Status::Loading(s) => {
                        ui.label(muted(s.to_string()));
                        ui.add(egui::Spinner::new().size(12.0));
                    }
                    Status::Ready(s) => {
                        let label = if self.settings.master_muted { format!("{s} (Muted)") } else { s.to_string() };
                        ui.label(muted(label));
                        let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                        let icon = if self.settings.master_muted { Icon::SpeakerMuted } else { Icon::Speaker };
                        icons::paint(ui.painter(), r, icon, if self.settings.master_muted { t.accent } else { t.text_muted });
                    }
                    Status::Error(s) => {
                        ui.label(RichText::new(s).size(12.0).color(t.danger));
                    }
                }
            });
        });
    }
}
