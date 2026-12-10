//! The tuner (Tools > Tuner, Ctrl+T): a small floating window with a
//! needle, the note and how many cents it is off, the current track's
//! strings as targets, and each string's reference pitch on a click.
//!
//! The microphone is opened only while the window is open (the engine,
//! `tg_tuner`, opens it on its own thread, so the window appears at once),
//! and released when it closes. The needle glides between the engine's
//! readings (about 50 a second) at the screen's frame rate.

use super::App;
use crate::ui_kit::{Tokens, widgets};
use egui::{Color32, FontId, RichText, Sense, Stroke, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tg_tuner::{Channel, Input, PitchState, Settings, Status, Tuner};

/// Tuner choices remembered between sessions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TunerPrefs {
    /// Input device id (`None` = the system default).
    pub device: Option<String>,
    /// 0-based input channel (`None` = mix all).
    pub channel: Option<u16>,
    pub reference_a4: f32,
    /// Show the nearest note instead of the track's strings.
    pub chromatic: bool,
}

impl Default for TunerPrefs {
    fn default() -> Self {
        TunerPrefs { device: None, channel: None, reference_a4: 440.0, chromatic: false }
    }
}

impl TunerPrefs {
    fn settings(&self) -> Settings {
        Settings {
            reference_a4: tg_tuner::clamp_reference(self.reference_a4),
            channel: self.channel.map_or(Channel::Mix, Channel::Index),
            ..Settings::default()
        }
    }

    fn input(&self) -> Input {
        self.device.clone().map_or(Input::Default, Input::Device)
    }
}

#[derive(Default)]
pub(super) struct TunerWindow {
    pub open: bool,
    tuner: Option<Tuner>,
    /// The needle as drawn (cents), easing towards the reading.
    needle: f32,
    last_frame: Option<Instant>,
    /// String (1-based) the reading matched last, for stickiness.
    string: Option<usize>,
    /// Since when the matched string has been in tune.
    in_tune_since: Option<(usize, Instant)>,
    /// Strings (1-based) that were held in tune, shown with a check.
    tuned: Vec<usize>,
    /// The track whose strings are the targets.
    track: Option<usize>,
}

/// Cents within which a string counts as in tune.
const IN_TUNE: f32 = 3.0;

impl App {
    pub(super) fn toggle_tuner(&mut self) {
        if self.tuner.open {
            self.close_tuner();
        } else {
            #[cfg(target_os = "android")]
            crate::android::platform::request_mic_permission();
            self.tuner.open = true;
        }
    }

    pub(super) fn close_tuner(&mut self) {
        // dropping the engine releases the microphone
        self.tuner = TunerWindow::default();
        self.playback.stop_preview();
    }

    pub(super) fn tuner_window(&mut self, ctx: &egui::Context) {
        if !self.tuner.open {
            return;
        }
        let prefs = self.settings.tuner.clone();
        let track_index = self.editor.caret.track.min(self.doc.song.tracks.len().saturating_sub(1));
        let song = self.doc.song.clone();
        let percussion = song.track_is_percussion(track_index);
        // open strings, lowest first as guitarists read them
        let tuning: Vec<u8> = if percussion { Vec::new() } else { song.tracks[track_index].strings.iter().map(|s| s.value).collect() };
        let w = &mut self.tuner;
        let tuner = w.tuner.get_or_insert_with(|| Tuner::start(prefs.input(), prefs.settings()));
        if w.track != Some(track_index) {
            w.track = Some(track_index);
            w.tuned.clear();
            w.string = None;
            tuner.set_targets(if prefs.chromatic { &[] } else { &tuning });
        }
        let reading = *tuner.poll();
        let status = tuner.status().clone();
        let devices = tuner.devices().to_vec();
        let device_channels = tuner.device().map(|d| d.channels).unwrap_or(1);

        // what the needle measures against
        let matched = if prefs.chromatic || tuning.is_empty() { None } else { tg_tuner::match_string(&reading, &tuning, w.string) };
        let target_cents = match (&matched, reading.has_note()) {
            (Some(m), true) => m.cents.clamp(-50.0, 50.0),
            (None, true) => reading.cents,
            _ => 0.0,
        };
        if reading.state == PitchState::Active {
            w.string = matched.as_ref().map(|m| m.string);
        }
        // ease the needle at the frame rate
        let now = Instant::now();
        let dt = w.last_frame.map_or(0.016, |t| (now - t).as_secs_f32()).min(0.1);
        w.last_frame = Some(now);
        let k = 1.0 - (-dt / 0.06).exp();
        w.needle += (target_cents - w.needle) * k;
        // a string held in tune for half a second gets its check
        if let (Some(m), PitchState::Active) = (&matched, reading.state) {
            if m.cents.abs() <= IN_TUNE {
                match w.in_tune_since {
                    Some((s, since)) if s == m.string => {
                        if now - since > Duration::from_millis(500) && !w.tuned.contains(&m.string) {
                            w.tuned.push(m.string);
                        }
                    }
                    _ => w.in_tune_since = Some((m.string, now)),
                }
            } else {
                w.in_tune_since = None;
                w.tuned.retain(|&s| s != m.string);
            }
        }

        let tk = Tokens::for_dark(self.settings.dark);
        let mut open = true;
        let mut play: Option<u8> = None;
        let mut new_prefs = prefs.clone();
        let needle = w.needle;
        let string_now = w.string.filter(|_| reading.has_note());
        let tuned = w.tuned.clone();
        egui::Window::new("Tuner")
            .id(egui::Id::unique("tuner_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(400.0)
            .show(ctx, |ui| {
                ui.set_width(400.0);
                // ---- note and cents
                let (note, octave, cents) = match (&matched, reading.has_note()) {
                    (Some(m), true) => (tg_tuner::note_name(m.target_midi), tg_tuner::note_octave(m.target_midi), Some(m.cents)),
                    (None, true) => (reading.note_name(), reading.octave(), Some(reading.cents)),
                    _ => ("–", 0, None),
                };
                let held = reading.state == PitchState::Held;
                let color = cents.map_or(tk.text_muted, |c| tune_color(c, &tk));
                let color = if held { color.gamma_multiply(0.55) } else { color };
                ui.vertical_centered(|ui| {
                    // the note, with its octave small beside it
                    let mut job = egui::text::LayoutJob::default();
                    job.append(note, 0.0, egui::TextFormat { font_id: FontId::proportional(56.0), color, ..Default::default() });
                    if cents.is_some() {
                        let small = egui::TextFormat {
                            font_id: FontId::proportional(20.0),
                            color: tk.text_muted,
                            valign: egui::Align::BOTTOM,
                            ..Default::default()
                        };
                        job.append(&octave.to_string(), 2.0, small);
                    }
                    ui.label(job);
                    let detail = match cents {
                        Some(c) => format!("{:+.1} cents · {:.2} Hz", c, reading.frequency),
                        None => "Play a string".to_string(),
                    };
                    ui.label(RichText::new(detail).size(13.0).color(tk.text_muted));
                });
                ui.add_space(6.0);
                gauge(ui, needle, cents.is_some(), &tk);
                ui.add_space(8.0);

                // ---- strings
                if !tuning.is_empty() && !prefs.chromatic {
                    ui.horizontal(|ui| {
                        let n = tuning.len();
                        let w = ((400.0 - 6.0 * (n as f32 - 1.0)) / n as f32).min(62.0);
                        ui.add_space((400.0 - (w * n as f32 + 6.0 * (n as f32 - 1.0))) / 2.0);
                        for s in (1..=n).rev() {
                            let midi = tuning[s - 1];
                            let label = format!("{}{}", tg_tuner::note_name(midi), tg_tuner::note_octave(midi));
                            let is_now = string_now == Some(s);
                            let done = tuned.contains(&s);
                            let fill = if is_now {
                                color.gamma_multiply(0.25)
                            } else if done {
                                tk.success.gamma_multiply(0.18)
                            } else {
                                tk.control
                            };
                            let text = if done { format!("{label} ✓") } else { label };
                            let b = egui::Button::new(RichText::new(text).size(13.0)).fill(fill).min_size(vec2(w, 30.0));
                            if ui.add(b).on_hover_text("Play this string's pitch").clicked() {
                                play = Some(midi);
                            }
                        }
                    });
                } else if percussion {
                    ui.label(RichText::new("Drum tracks have no strings: showing the nearest note.").size(11.0).color(tk.text_muted));
                }
                ui.add_space(6.0);

                // ---- status
                match &status {
                    Status::Opening => {
                        ui.label(RichText::new("Opening the input…").color(tk.text_muted));
                    }
                    Status::Reconnecting => {
                        ui.label(RichText::new("The input stopped. Reconnecting…").color(tk.text_muted));
                    }
                    Status::Error(e) => {
                        ui.label(RichText::new(e.to_string()).color(tk.danger));
                        if let Some(uri) = e.settings_uri()
                            && ui.button("Open Windows settings").clicked()
                        {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(uri));
                        }
                    }
                    Status::Listening => {
                        if reading.digital_silence && !reading.signal_seen {
                            let why = if cfg!(windows) {
                                "No sound arrives. The microphone may be muted or blocked for apps."
                            } else {
                                "No sound arrives. The input may be muted in your sound settings."
                            };
                            ui.label(RichText::new(why).color(tk.danger));
                            if cfg!(windows) && ui.button("Open microphone settings").clicked() {
                                ui.ctx().open_url(egui::OpenUrl::new_tab(tg_tuner::MIC_PRIVACY_SETTINGS_URI));
                            }
                        }
                    }
                }

                widgets::section(ui, "INPUT");
                ui.horizontal(|ui| {
                    let current = prefs
                        .device
                        .as_ref()
                        .and_then(|id| devices.iter().find(|d| &d.id == id || &d.name == id))
                        .map_or("System default".to_string(), |d| d.name.clone());
                    egui::ComboBox::from_id_salt("tuner_device").width(230.0).selected_text(current).show_ui(ui, |ui| {
                        ui.selectable_value(&mut new_prefs.device, None, "System default");
                        for d in &devices {
                            ui.selectable_value(&mut new_prefs.device, Some(d.id.clone()), &d.name);
                        }
                    });
                    level_meter(ui, reading.level_db, &tk);
                });
                ui.horizontal(|ui| {
                    if device_channels > 1 {
                        ui.label("Channel");
                        ui.selectable_value(&mut new_prefs.channel, None, "Mix");
                        for c in 0..device_channels.min(4) {
                            ui.selectable_value(&mut new_prefs.channel, Some(c), format!("{}", c + 1));
                        }
                        ui.add_space(8.0);
                    }
                    ui.label("A4");
                    ui.add(egui::DragValue::new(&mut new_prefs.reference_a4).range(415.0..=466.0).speed(0.2).suffix(" Hz"));
                    ui.add_space(8.0);
                    ui.checkbox(&mut new_prefs.chromatic, "Any note");
                });
            });

        if let Some(midi) = play {
            self.playback.preview_keys(&song, track_index, &[midi as i32], Duration::from_millis(2500));
        }
        if new_prefs != prefs {
            let w = &mut self.tuner;
            if new_prefs.device != prefs.device {
                // another input: restart the engine on it
                w.tuner = Some(Tuner::start(new_prefs.input(), new_prefs.settings()));
                w.track = None;
            } else if let Some(t) = &mut w.tuner {
                t.set_settings(new_prefs.settings());
                if new_prefs.chromatic != prefs.chromatic {
                    w.track = None;
                }
            }
            self.settings.tuner = new_prefs;
        }
        if !open {
            self.close_tuner();
        } else {
            ctx.request_repaint();
        }
    }
}

/// Green when in tune, amber when close, red when far off.
fn tune_color(cents: f32, tk: &Tokens) -> Color32 {
    let c = cents.abs();
    if c <= IN_TUNE {
        tk.success
    } else if c <= 15.0 {
        Color32::from_rgb(230, 160, 40)
    } else {
        tk.danger
    }
}

/// The needle on an arc from -50 to +50 cents.
fn gauge(ui: &mut egui::Ui, cents: f32, active: bool, tk: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(vec2(400.0, 176.0), Sense::hover());
    let p = ui.painter_at(rect);
    let center = pos2(rect.center().x, rect.max.y - 10.0);
    let radius = 150.0;
    let span = 1.1_f32; // radians either side of vertical
    let at = |c: f32, r: f32| {
        let a = (c / 50.0).clamp(-1.0, 1.0) * span;
        pos2(center.x + r * a.sin(), center.y - r * a.cos())
    };
    // the in-tune band
    let band: Vec<egui::Pos2> = (0..=10).map(|i| at(-IN_TUNE + 2.0 * IN_TUNE * i as f32 / 10.0, radius + 6.0)).collect();
    p.add(egui::Shape::line(band, Stroke::new(10.0, tk.success.gamma_multiply(0.35))));
    // ticks every 5 cents, labels every 25
    for i in -10..=10 {
        let c = i as f32 * 5.0;
        let long = i % 5 == 0;
        let (a, b) = (at(c, radius - if long { 14.0 } else { 7.0 }), at(c, radius));
        p.line_segment([a, b], Stroke::new(if long { 1.6 } else { 1.0 }, tk.text_muted));
        if long {
            let label = if i == 0 { "0".to_string() } else { format!("{:+}", c as i32) };
            p.text(at(c, radius - 26.0), egui::Align2::CENTER_CENTER, label, FontId::proportional(10.5), tk.text_muted);
        }
    }
    // the needle
    let color = if active { tune_color(cents, tk) } else { tk.text_muted.gamma_multiply(0.5) };
    p.line_segment([center, at(cents, radius - 4.0)], Stroke::new(3.0, color));
    p.circle_filled(center, 6.0, color);
}

/// A small input level bar (-60..0 dBFS).
fn level_meter(ui: &mut egui::Ui, level_db: f32, tk: &Tokens) {
    let (rect, resp) = ui.allocate_exact_size(vec2(110.0, 10.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 3.0, tk.control);
    let f = ((level_db + 60.0) / 60.0).clamp(0.0, 1.0);
    let mut fill = rect;
    fill.set_width(rect.width() * f);
    let color = if level_db > -3.0 { tk.danger } else { tk.success };
    p.rect_filled(fill, 3.0, color);
    resp.on_hover_text(format!("Input level {level_db:.0} dBFS"));
}
