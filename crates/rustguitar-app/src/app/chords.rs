//! The chord editor (C, or Beat > Chord…): the chord symbol of the caret's
//! beat, the name above the staff and its diagram.
//!
//! * Click the large diagram to place fingers (click a dot again to lift it;
//!   above the grid toggles open / muted). The chord is named as you go.
//! * Or build it from a name: root, type and bass, then pick one of the
//!   playable voicings for this track's tuning.
//! * "From the beat" names what is already played on the neck at the caret.
//! * "Also write the notes" puts the shape onto the beat as notes.
//!
//! The engine is `tg_chords`; the diagram is drawn by the same code as the
//! score and the printed chord list.

use super::App;
use crate::egui_canvas::{EguiCanvas, from_color32};
use crate::ui_kit::{Tokens, widgets};
use egui::{Color32, RichText, Sense, vec2};
use tg_chords::{Accidentals, ChordKind, ChordSpec, NamingOptions, NoteName, Style, VoicingOptions};
use tg_model::{BeatRef, Chord, Note, Voice};
use tg_render::chord_diagram::{self, Geometry};

pub(super) struct ChordEditor {
    target: BeatRef,
    /// Fret per string (index 0 = string 1); None = muted.
    frets: Vec<Option<u8>>,
    /// Fret of the diagram's first row (1 = the nut).
    base: u8,
    name: String,
    /// The user typed or picked the name: stop renaming as frets change.
    name_locked: bool,
    candidates: Vec<String>,
    // "build from a name"
    root: u8,
    kind: usize,
    bass: Option<u8>,
    voicings: Vec<tg_chords::Voicing>,
    write_notes: bool,
    had_chord: bool,
    /// Key signature hint for sharps or flats.
    key: i8,
    tuning: Vec<u8>,
    max_fret: u8,
}

impl ChordEditor {
    fn opts(&self) -> NamingOptions {
        NamingOptions::for_key(self.key)
    }

    fn accidentals(&self) -> Accidentals {
        Accidentals::from_key(self.key)
    }

    fn chord(&self) -> Chord {
        tg_chords::to_chord(self.name.trim(), &self.frets)
    }

    /// Re-name after the frets changed.
    fn renamed(&mut self) {
        let candidates = tg_chords::name_frets(&self.frets, &self.tuning, &self.opts());
        self.candidates = candidates.iter().map(|c| c.name(Style::Ascii)).collect();
        if !self.name_locked {
            self.name = self.candidates.first().cloned().unwrap_or_default();
        }
        self.base = tg_chords::base_fret(&self.frets, chord_diagram::ROWS);
    }

    fn spec(&self) -> ChordSpec {
        let acc = self.accidentals();
        let spec = ChordSpec::new(NoteName::spell(self.root, acc), ChordKind::ALL[self.kind.min(ChordKind::ALL.len() - 1)]);
        match self.bass {
            Some(b) => spec.with_bass(NoteName::spell(b, acc)),
            None => spec,
        }
    }

    fn rebuild_voicings(&mut self) {
        let opts = VoicingOptions { max_fret: self.max_fret.clamp(5, 24), limit: 24, ..Default::default() };
        self.voicings = tg_chords::voicings(&self.spec(), &self.tuning, &opts);
    }

    /// Point the "build" pickers at a parsed name.
    fn sync_pickers(&mut self) {
        if let Ok(spec) = ChordSpec::parse(self.name.trim()) {
            self.root = spec.root.pitch_class();
            self.kind = ChordKind::ALL.iter().position(|k| *k == spec.kind).unwrap_or(0);
            self.bass = spec.bass.map(|b| b.pitch_class());
            self.rebuild_voicings();
        }
    }
}

impl App {
    /// Open the chord editor on the caret's beat.
    pub(super) fn open_chord_editor(&mut self) {
        let c = self.editor.caret;
        let song = &self.doc.song;
        if song.track_is_percussion(c.track) {
            self.notes.info("Chords go on pitched tracks, not drums");
            return;
        }
        let Some(track) = song.tracks.get(c.track) else { return };
        let Some(beat) = track.measures.get(c.measure).and_then(|m| m.beats.get(c.beat)) else { return };
        let tuning = tg_chords::track_tuning(track, false);
        let key = track.measures[c.measure].key_signature;
        let strings = tuning.len();
        let mut ed = ChordEditor {
            target: c.beat_ref(),
            frets: vec![None; strings],
            base: 1,
            name: String::new(),
            name_locked: false,
            candidates: Vec::new(),
            root: 0,
            kind: 0,
            bass: None,
            voicings: Vec::new(),
            write_notes: false,
            had_chord: beat.chord.is_some(),
            key,
            tuning,
            max_fret: track.max_fret,
        };
        if let Some(ch) = &beat.chord {
            ed.frets = (0..strings).map(|i| ch.strings.get(i).copied().flatten()).collect();
            ed.name = ch.name.clone();
            ed.name_locked = !ch.name.is_empty();
            ed.renamed();
        } else if beat.notes().next().is_some() {
            // what is played on the neck
            let b = tg_chords::name_beat(beat, &ed.tuning, &ed.opts());
            ed.frets = b.frets;
            ed.renamed();
        } else {
            ed.renamed();
        }
        ed.sync_pickers();
        if ed.voicings.is_empty() {
            ed.rebuild_voicings();
        }
        self.chord_editor = Some(ed);
    }

    pub(super) fn chord_editor_window(&mut self, ctx: &egui::Context) {
        let Some(mut ed) = self.chord_editor.take() else { return };
        let tk = Tokens::for_dark(self.settings.dark);
        let mut open = true;
        let mut apply = false;
        let mut remove = false;
        let mut cancel = false;
        let mut play = false;
        let mut from_beat = false;
        egui::Window::new("Chord")
            .id(egui::Id::unique("chord_editor"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(660.0)
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    // ---- the large diagram
                    ui.vertical(|ui| {
                        ui.set_width(230.0);
                        diagram_editor(ui, &mut ed, &tk);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Fret").color(tk.text_muted));
                            if ui.small_button("▲").on_hover_text("Show lower frets").clicked() && ed.base > 1 {
                                ed.base -= 1;
                            }
                            ui.label(format!("{}", ed.base));
                            if ui.small_button("▼").on_hover_text("Show higher frets").clicked()
                                && ed.base + chord_diagram::ROWS <= ed.max_fret
                            {
                                ed.base += 1;
                            }
                            ui.add_space(6.0);
                            if ui.button("Clear").clicked() {
                                ed.frets.iter_mut().for_each(|f| *f = None);
                                ed.name_locked = false;
                                ed.renamed();
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui.button("▶ Play").clicked() {
                                play = true;
                            }
                            if ui.button("From the beat").on_hover_text("Name the notes played at the caret").clicked() {
                                from_beat = true;
                            }
                        });
                    });
                    ui.add_space(14.0);
                    // ---- name and building
                    ui.vertical(|ui| {
                        widgets::section(ui, "NAME");
                        let resp = ui.add(egui::TextEdit::singleline(&mut ed.name).desired_width(220.0).hint_text("e.g. Am7, D/F#"));
                        if resp.changed() {
                            ed.name_locked = !ed.name.trim().is_empty();
                        }
                        if resp.lost_focus() {
                            ed.sync_pickers();
                        }
                        if !ed.candidates.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("Names:").size(11.0).color(tk.text_muted));
                                for c in ed.candidates.clone() {
                                    if widgets::chip(ui, &c, None, ed.name.trim() == c, true, "Use this name").clicked() {
                                        ed.name = c;
                                        ed.name_locked = true;
                                        ed.sync_pickers();
                                    }
                                }
                            });
                        } else if ed.frets.iter().any(Option::is_some) {
                            ui.label(RichText::new("Not a chord this editor knows: type a name.").size(11.0).color(tk.text_muted));
                        }

                        widgets::section(ui, "BUILD FROM A NAME");
                        let acc = ed.accidentals();
                        let note = |pc: u8| NoteName::spell(pc, acc).name(Style::Unicode);
                        let mut changed = false;
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt("chord_root").width(54.0).selected_text(note(ed.root)).show_ui(ui, |ui| {
                                for pc in 0..12u8 {
                                    changed |= ui.selectable_value(&mut ed.root, pc, note(pc)).changed();
                                }
                            });
                            let kind = ChordKind::ALL[ed.kind];
                            egui::ComboBox::from_id_salt("chord_kind")
                                .width(150.0)
                                .selected_text(kind.display_name())
                                .height(420.0)
                                .show_ui(ui, |ui| {
                                    let mut category = None;
                                    for (i, k) in ChordKind::ALL.iter().enumerate() {
                                        if category != Some(k.category()) {
                                            category = Some(k.category());
                                            ui.label(RichText::new(k.category().label()).size(10.5).color(tk.text_muted));
                                        }
                                        let label = if k.suffix().is_empty() {
                                            k.display_name().to_string()
                                        } else {
                                            format!("{}  ({})", k.display_name(), k.suffix())
                                        };
                                        changed |= ui.selectable_value(&mut ed.kind, i, label).changed();
                                    }
                                });
                            ui.label("/");
                            let bass_text = ed.bass.map_or("bass".to_string(), note);
                            egui::ComboBox::from_id_salt("chord_bass").width(54.0).selected_text(bass_text).show_ui(ui, |ui| {
                                changed |= ui.selectable_value(&mut ed.bass, None, "—").changed();
                                for pc in 0..12u8 {
                                    changed |= ui.selectable_value(&mut ed.bass, Some(pc), note(pc)).changed();
                                }
                            });
                        });
                        if changed {
                            ed.rebuild_voicings();
                            ed.name = ed.spec().name(Style::Ascii);
                            ed.name_locked = true;
                            if let Some(v) = ed.voicings.first() {
                                ed.frets = v.frets.clone();
                                ed.renamed();
                            }
                        }
                        voicing_picker(ui, &mut ed, &tk);
                    });
                });
                ui.separator();
                egui::Sides::new().show(
                    ui,
                    |ui| {
                        ui.checkbox(&mut ed.write_notes, "Also write the notes on the beat");
                    },
                    |ui| {
                        let ok = egui::Button::new(RichText::new("Apply").color(Color32::WHITE).strong())
                            .fill(tk.accent)
                            .min_size(vec2(80.0, 26.0));
                        if ui.add(ok).clicked() {
                            apply = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                        if ed.had_chord && ui.button("Remove chord").clicked() {
                            remove = true;
                        }
                    },
                );
            });

        let song = self.doc.song.clone();
        if play {
            let notes: Vec<(u8, u8)> = ed.frets.iter().enumerate().filter_map(|(i, f)| f.map(|f| (i as u8 + 1, f))).collect();
            self.playback.preview_notes(&song, ed.target.track, &notes, std::time::Duration::from_millis(1600));
        }
        if from_beat && let Some(beat) = song.beat(ed.target) {
            let b = tg_chords::name_beat(beat, &ed.tuning, &ed.opts());
            ed.frets = b.frets;
            ed.name_locked = false;
            ed.renamed();
            ed.sync_pickers();
        }
        if apply {
            self.apply_chord(&ed);
            return;
        }
        if remove {
            let r = ed.target;
            self.doc.edit_track("Remove chord", r.track, |s| s.beat_mut(r).is_some_and(|b| b.chord.take().is_some()));
            return;
        }
        if open && !cancel {
            self.chord_editor = Some(ed);
        }
    }

    fn apply_chord(&mut self, ed: &ChordEditor) {
        let r = ed.target;
        let chord = ed.chord();
        let notes: Vec<Note> = ed.frets.iter().enumerate().filter_map(|(i, f)| f.map(|f| Note::new(i as u8 + 1, f))).collect();
        let write = ed.write_notes && !notes.is_empty();
        self.doc.edit_track("Chord", r.track, |s| {
            let Some(b) = s.beat_mut(r) else { return false };
            b.chord = Some(chord);
            if write {
                let v = &mut b.voices[0];
                let duration = v.duration;
                *v = Voice { duration, notes, empty: false, ..Default::default() };
            }
            true
        });
        if write {
            self.after_edit();
        }
    }
}

/// The interactive diagram: click to place or lift fingers.
fn diagram_editor(ui: &mut egui::Ui, ed: &mut ChordEditor, tk: &Tokens) {
    let scale = 5.2;
    let strings = ed.frets.len().max(1);
    let width = (5.0 * scale * (strings as f32 - 1.0)).max(60.0) + 70.0;
    let height = 22.0 + Geometry::height(scale) + 8.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width.max(220.0), height), Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, tk.surface);
    let canvas = EguiCanvas::new(&painter);
    let ink = from_color32(tk.text);
    let shown = Chord { name: String::new(), first_fret: ed.base, strings: ed.frets.clone() };
    let top = tg_render::pt(rect.center().x, rect.min.y + 22.0);
    let g = chord_diagram::draw_from(&canvas, top, &shown, strings, &chord_diagram::barres(&shown), scale, ink, ed.base);
    chord_diagram::draw_fingers(&canvas, &g, &shown, 9.0, from_color32(tk.surface));
    if !ed.name.trim().is_empty() {
        painter.text(
            egui::pos2(rect.center().x, rect.min.y + 4.0),
            egui::Align2::CENTER_TOP,
            ed.name.trim(),
            egui::FontId::proportional(15.0),
            tk.text,
        );
    }
    if resp.clicked()
        && let Some(p) = resp.interact_pointer_pos()
        && let Some((s, fret)) = g.hit(tg_render::pt(p.x, p.y))
        && s < ed.frets.len()
    {
        ed.frets[s] = match (ed.frets[s], fret) {
            // above the grid: open → muted → open
            (Some(0), 0) => None,
            (_, 0) => Some(0),
            // the same dot again lifts it (the string rings open)
            (Some(f), f2) if f == f2 => Some(0),
            (_, f) => Some(f),
        };
        let base = ed.base;
        ed.renamed();
        // keep the window where the user is working while the shape fits it
        if ed.frets.iter().flatten().all(|&f| f == 0 || (base..base + chord_diagram::ROWS).contains(&f)) {
            ed.base = base;
        }
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

/// Playable voicings for the chosen name, as small diagrams to click.
fn voicing_picker(ui: &mut egui::Ui, ed: &mut ChordEditor, tk: &Tokens) {
    if ed.voicings.is_empty() {
        ui.label(RichText::new("No playable shape on this tuning.").size(11.0).color(tk.text_muted));
        return;
    }
    ui.label(RichText::new("Shapes (click one):").size(11.0).color(tk.text_muted));
    let strings = ed.frets.len().max(1);
    let scale = 1.6;
    let cell = vec2((5.0 * scale * (strings as f32 - 1.0)).max(30.0) + 24.0, Geometry::height(scale) + 12.0);
    egui::ScrollArea::vertical().max_height(250.0).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for v in ed.voicings.clone() {
                let (rect, resp) = ui.allocate_exact_size(cell, Sense::click());
                let selected = v.frets == ed.frets;
                let fill = if selected {
                    tk.accent_soft
                } else if resp.hovered() {
                    tk.control_hover
                } else {
                    tk.control
                };
                ui.painter().rect_filled(rect, 4.0, fill);
                let painter = ui.painter_at(rect);
                let canvas = EguiCanvas::new(&painter);
                let chord = v.to_chord("");
                let top = tg_render::pt(rect.center().x + 4.0, rect.min.y + 3.0);
                chord_diagram::draw(&canvas, top, &chord, strings, &chord_diagram::barres(&chord), scale, from_color32(tk.text));
                if resp.on_hover_text(frets_text(&v.frets)).clicked() {
                    ed.frets = v.frets.clone();
                    ed.renamed();
                }
            }
        });
    });
}

/// "x32010", lowest string first, as chord books write shapes.
fn frets_text(frets: &[Option<u8>]) -> String {
    frets.iter().rev().map(|f| f.map_or("x".to_string(), |f| if f > 9 { format!("({f})") } else { f.to_string() })).collect()
}
