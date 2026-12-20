//! Practice tools: looping the selection and the speed trainer (play a loop
//! slowly, then faster every few passes). The ramp itself is
//! `tg_player::Trainer`; this is the UI and the glue.

use super::App;
use crate::playback::LoopRegion;
use crate::ui_kit::{Icon, Tokens, widgets};
use egui::{RichText, Ui, vec2};
use tg_model::{Song, Span, Tick};

impl App {
    /// What "Loop selection" loops: the selected measures or beats, else the
    /// caret's measure.
    pub(super) fn selection_loop_region(&self) -> LoopRegion {
        let song = &self.doc.song;
        let c = self.editor.caret;
        let this_measure = LoopRegion::measures(c.measure, c.measure);
        match self.editor.span(song) {
            Some(Span::Measures { first, last }) => LoopRegion::measures(first, last),
            Some(Span::Beats { voice, from, to }) => {
                LoopRegion::ticks(song, from, beat_end(song, c.track, voice, to)).unwrap_or(this_measure)
            }
            None => this_measure,
        }
    }

    /// Loop the selection (Ctrl+L). Asking again for the same region turns
    /// looping off.
    pub(super) fn toggle_loop_selection(&mut self) {
        let region = self.selection_loop_region();
        self.playback.loop_region = if self.playback.loop_region == Some(region) { None } else { Some(region) };
        self.loop_seen_span = self.editor.span(&self.doc.song);
    }

    /// While a loop is on, making a new selection moves the loop to it, once
    /// the mouse button is released (not on every step of a drag). Clicking
    /// without selecting, or editing the range by hand, leaves the loop alone.
    pub(super) fn loop_follows_selection(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.pointer.primary_down()) {
            return;
        }
        let span = self.editor.span(&self.doc.song);
        if span == self.loop_seen_span {
            return;
        }
        self.loop_seen_span = span;
        if span.is_some() && self.playback.loop_region.is_some() {
            self.playback.loop_region = Some(self.selection_loop_region());
        }
    }

    /// A choice from the score's right-click menu.
    pub(super) fn score_command(&mut self, ctx: &egui::Context, cmd: crate::score_view::ScoreCommand) {
        use crate::score_view::ScoreCommand as C;
        match cmd {
            C::LoopSelection => self.toggle_loop_selection(),
            C::Cut => self.copy(ctx, true),
            C::Copy => self.copy(ctx, false),
            C::Paste => self.paste(),
            C::Delete => {
                self.editor.delete_selection(&mut self.doc);
            }
        }
    }

    /// Hand the trainer settings to the player (cheap; called every frame).
    pub(super) fn sync_trainer(&mut self) {
        let ramp = self.settings.trainer.enabled.then(|| self.settings.trainer.ramp());
        self.playback.set_trainer(ramp);
    }

    /// Written tempo where the loop (or the caret) starts.
    fn practice_base_bpm(&self) -> f64 {
        let m = self.playback.loop_region.map(|l| l.first).unwrap_or(self.editor.caret.measure);
        self.doc.song.headers.get(m).map(|h| h.tempo.quarter_bpm()).unwrap_or(120.0)
    }

    /// Transport section: loop toggle and range, trainer, and the speed
    /// slider (or the trainer's progress while it runs).
    pub(super) fn loop_controls(&mut self, ui: &mut Ui, compact: bool) {
        let t = Tokens::of(ui);
        let mut looping = self.playback.loop_region.is_some();
        let tip = if self.editor.span(&self.doc.song).is_some() {
            super::menu_model::shortcut_label("Loop the selection (Ctrl+L)")
        } else {
            super::menu_model::shortcut_label("Loop this measure (Ctrl+L). Select beats or measures to loop them.")
        };
        if widgets::icon_toggle(ui, &mut looping, Icon::Loop, &tip).changed() {
            self.playback.loop_region = looping.then(|| self.selection_loop_region());
        }
        if let Some(region) = self.playback.loop_region {
            self.loop_range_editor(ui, region);
        }

        let trainer_button = widgets::icon_state_button(ui, Icon::Trainer, self.settings.trainer.enabled, "Speed trainer");
        egui::Popup::from_toggle_button_response(&trainer_button)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| self.trainer_panel(ui));

        if let Some(tr) = self.playback.trainer() {
            let text = format!("Loop {} · {:.0} BPM · {:.0}%", tr.passes() + 1, tr.bpm(), tr.speed() * 100.0);
            let tip = if tr.done() {
                "Speed trainer: target speed reached".to_string()
            } else {
                format!(
                    "Speed trainer: {:.0}% now, going to {:.0}%",
                    tr.speed() * 100.0,
                    tr.ramp().target_speed(self.practice_base_bpm()) * 100.0
                )
            };
            ui.add_space(4.0);
            widgets::readout(ui, &text, "Loop 99 · 888 BPM · 888%").on_hover_text(tip);
            return;
        }
        if compact {
            return;
        }
        ui.add_space(8.0);
        let mut speed = (self.playback.player.speed() * 100.0) as f32;
        widgets::compact_slider_style(ui, 80.0);
        let r = ui
            .add(egui::Slider::new(&mut speed, 25.0..=200.0).show_value(false))
            .on_hover_text("Playback speed (applies instantly; double-click for 100%)");
        #[cfg(feature = "snapshot")]
        if let Some(s) = &mut self.snapshot {
            s.mark("speed", r.rect);
        }
        if r.double_clicked() {
            self.playback.set_manual_speed(1.0);
            ui.ctx().request_repaint(); // the tempo pill was drawn with the old speed
        } else if r.changed() {
            self.playback.set_manual_speed((speed.round() / 100.0) as f64);
            ui.ctx().request_repaint();
        }
        let label = RichText::new(format!("{:.0}%", self.playback.player.speed() * 100.0)).color(t.text_muted);
        ui.add_sized(vec2(40.0, 20.0), egui::Label::new(label));
    }

    /// Whole-measure loops get editable bar numbers; a beat span shows where it runs.
    fn loop_range_editor(&mut self, ui: &mut Ui, region: LoopRegion) {
        let t = Tokens::of(ui);
        let song = &self.doc.song;
        match region.span {
            None => {
                let n = song.headers.len();
                let (mut a, mut b) = (region.first, region.last);
                let fmt = |v: f64, _| format!("{}", v as usize + 1);
                let ra = ui.add(egui::DragValue::new(&mut a).range(0..=n - 1).custom_formatter(fmt)).on_hover_text("Loop from measure");
                ui.label(RichText::new("–").color(t.text_muted));
                let rb = ui.add(egui::DragValue::new(&mut b).range(a..=n - 1).custom_formatter(fmt)).on_hover_text("Loop to measure");
                if ra.changed() || rb.changed() {
                    self.playback.loop_region = Some(LoopRegion::measures(a, b.max(a)));
                }
            }
            Some((a, b)) => {
                let track = self.editor.caret.track;
                let text = format!("{} – {}", position(song, track, a), position(song, track, b - 1));
                ui.label(RichText::new(text).size(12.5).color(t.text_muted)).on_hover_text("Looping the selected beats (bar.beat)");
            }
        }
    }

    fn trainer_panel(&mut self, ui: &mut Ui) {
        let t = Tokens::of(ui);
        ui.set_width(270.0);
        let base = self.practice_base_bpm();
        let mut ts = self.settings.trainer.clone();
        ui.label(RichText::new("Speed trainer").strong().size(15.0).color(t.text));
        ui.label(RichText::new("Plays the loop slowly, then a little faster every few loops.").size(12.0).color(t.text_muted));
        ui.add_space(6.0);
        ui.checkbox(&mut ts.enabled, "Speed up while looping");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Values in");
            let mut bpm = ts.bpm;
            ui.selectable_value(&mut bpm, false, "% of tempo");
            ui.selectable_value(&mut bpm, true, "BPM");
            ts.set_bpm(bpm, base as f32);
        });
        let unit = if ts.bpm { " BPM" } else { " %" };
        egui::Grid::new("trainer_grid").num_columns(2).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
            ui.label("Start at");
            ui.add(egui::DragValue::new(&mut ts.start).range(5.0..=400.0).speed(0.5).suffix(unit));
            ui.end_row();
            ui.label("Up to");
            ui.add(egui::DragValue::new(&mut ts.target).range(5.0..=400.0).speed(0.5).suffix(unit));
            ui.end_row();
            ui.label("Step");
            ui.add(egui::DragValue::new(&mut ts.step).range(1.0..=50.0).speed(0.2).prefix("+").suffix(unit));
            ui.end_row();
            ui.label("Every");
            let loops = if ts.every == 1 { " loop" } else { " loops" };
            ui.add(egui::DragValue::new(&mut ts.every).range(1..=50).suffix(loops));
            ui.end_row();
        });
        let ramp = ts.ramp();
        let (from, to) = (ramp.speed_at(0, base) * base, ramp.target_speed(base) * base);
        let summary = match ramp.passes_to_target(base) {
            Some(p) => format!("{from:.0} → {to:.0} BPM, reached on loop {}", p + 1),
            None => format!("Stays at {from:.0} BPM"),
        };
        ui.add_space(4.0);
        ui.label(RichText::new(summary).size(12.0).color(t.text_muted));
        if self.playback.loop_region.is_none() && ts.enabled {
            ui.label(RichText::new("Starts the loop on the selection (or this measure).").size(12.0).color(t.text_muted));
        }
        ui.add_space(6.0);
        let restart = ui.add_enabled(ts.enabled, egui::Button::new("Restart from the start speed")).clicked();

        if ts != self.settings.trainer || restart {
            if ts.enabled && self.playback.loop_region.is_none() {
                self.playback.loop_region = Some(self.selection_loop_region());
            }
            self.settings.trainer = ts;
            self.sync_trainer();
            let song = self.doc.song.clone();
            self.playback.restart_trainer(&song);
        }
    }
}

/// End (exclusive) of the entry starting at `tick` in `voice` of `track`.
fn beat_end(song: &Song, track: usize, voice: usize, tick: Tick) -> Tick {
    let Some(mi) = song.header_index_at(tick) else { return tick };
    let m = &song.tracks[track].measures[mi];
    m.beat_index_at(tick)
        .map(|bi| {
            let b = &m.beats[bi];
            let v = &b.voices[voice.min(1)];
            tick + if v.empty { b.length() } else { v.duration.ticks() }
        })
        .unwrap_or(song.headers[mi].end())
}

/// "bar.beat" (1-based) of a score tick in a track.
fn position(song: &Song, track: usize, tick: Tick) -> String {
    let Some(mi) = song.header_index_at(tick) else { return "?".into() };
    let beat = song.tracks[track].measures[mi].beat_index_covering(tick).unwrap_or(0);
    format!("{}.{}", mi + 1, beat + 1)
}
