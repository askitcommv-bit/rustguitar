//! Modal-ish property windows. Each dialog edits a draft copy and returns a
//! closure-free result that the app applies as one undo step.

use egui::{Context, Window};
use tg_model::*;

pub enum Dialog {
    SongInfo(SongInfo),
    Track { index: usize, props: TrackProps, channel: Channel, retuning: Retuning },
    Tempo { measure: usize, bpm: f32, to_end: bool },
    TimeSignature { measure: usize, numerator: u8, denominator: NoteValue, to_end: bool },
    KeySignature { measure: usize, key: i8, clef: Clef, to_end: bool },
    Repeat { measure: usize, open: bool, close: u8, alternatives: u16 },
    Marker { measure: usize, title: String, color: [u8; 3] },
    BeatText { text: String },
    PasteSpecial(PasteOptions),
    Shortcuts,
    About,
}

/// The editable properties of a track (everything except its music), so the
/// track dialog never copies or compares the measures.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackProps {
    pub name: String,
    pub color: Color,
    pub offset: i8,
    pub max_fret: u8,
    pub strings: Vec<GuitarString>,
}

impl TrackProps {
    pub fn of(t: &Track) -> Self {
        TrackProps { name: t.name.clone(), color: t.color, offset: t.offset, max_fret: t.max_fret, strings: t.strings.clone() }
    }

    /// Write into track `index` of `song`, whose channel is already set.
    /// `opened` is that track as the dialog opened it (and whether it was a
    /// kit). Once the tuning is involved the notes are rebuilt from it, so
    /// the score previews exactly what OK keeps (`retune`), and going back to
    /// the old tuning brings every note back, even those on a string removed
    /// in between.
    pub fn write(&self, song: &mut Song, index: usize, opened: Option<(&Track, bool)>, retune: Retune) {
        let Some(t) = song.tracks.get_mut(index) else { return };
        let retuned = opened.filter(|(o, _)| o.strings != self.strings || t.strings != o.strings);
        if let Some((o, _)) = retuned {
            t.measures = o.measures.clone();
            t.strings = o.strings.clone();
        }
        self.apply_to(t);
        if retune == Retune::KeepPitch
            && let Some((o, was_kit)) = retuned
            && o.strings != self.strings
            && !was_kit
            && !song.track_is_percussion(index)
        {
            // compensate the tuning only: a Transpose (offset) change made in
            // the same dialog still changes how the track sounds
            let from = Track { offset: self.offset, ..o.clone() };
            song.transpose_to_tuning(index, &from);
        }
    }

    /// Write back; notes on strings that no longer exist are dropped.
    fn apply_to(&self, t: &mut Track) {
        t.name = self.name.clone();
        t.color = self.color;
        t.offset = self.offset;
        t.max_fret = self.max_fret;
        if t.strings != self.strings {
            t.strings = self.strings.clone();
            let n = self.strings.len() as u8;
            for m in &mut t.measures {
                for b in &mut m.beats {
                    for v in &mut b.voices {
                        v.notes.retain(|note| note.string <= n);
                    }
                }
            }
        }
    }
}

/// What a tuning change does to the notes already written on the track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retune {
    /// Move each note to the fret that keeps its pitch on the new tuning.
    KeepPitch,
    /// Keep the tab as written: the notes sound in the new tuning.
    KeepFrets,
}

/// The track dialog's answer to "the tuning changed: what about the notes?",
/// asked inline as soon as the strings differ from the ones it opened with.
#[derive(Clone, Debug)]
pub struct Retuning {
    /// The open strings when the dialog opened.
    pub from: Vec<GuitarString>,
    /// Only a track with notes has anything to keep.
    pub has_notes: bool,
    pub mode: Retune,
}

impl Retuning {
    pub fn new(from: &[GuitarString], has_notes: bool) -> Self {
        Retuning { from: from.to_vec(), has_notes, mode: Retune::KeepPitch }
    }

    /// Whether the choice matters for these strings.
    pub fn applies(&self, strings: &[GuitarString]) -> bool {
        self.has_notes && self.from != strings
    }
}

pub enum DialogResult {
    SongInfo(SongInfo),
    /// Applied as the user edits (`commit` = false) and once more on OK (`commit` = true).
    Track {
        index: usize,
        props: TrackProps,
        channel: Channel,
        retune: Retune,
        commit: bool,
    },
    Tempo {
        measure: usize,
        bpm: f32,
        to_end: bool,
    },
    TimeSignature {
        measure: usize,
        ts: TimeSignature,
        to_end: bool,
    },
    KeySignature {
        measure: usize,
        key: i8,
        clef: Clef,
        to_end: bool,
    },
    Repeat {
        measure: usize,
        open: bool,
        close: u8,
        alternatives: u16,
    },
    Marker {
        measure: usize,
        marker: Option<Marker>,
    },
    BeatText(String),
    PasteSpecial(PasteOptions),
}

/// Show the dialog; returns Some(result) when confirmed, and sets `close`
/// when the dialog should go away.
/// `tunings`: the user's saved tuning presets (the track dialog can add and
/// remove them).
pub fn show(ctx: &Context, dialog: &mut Dialog, close: &mut bool, tunings: &mut Vec<crate::tunings::CustomTuning>) -> Option<DialogResult> {
    let mut result = None;
    let mut open = true;
    let title = match dialog {
        Dialog::SongInfo(_) => "Song properties",
        Dialog::Track { .. } => "Track properties",
        Dialog::Tempo { .. } => "Tempo",
        Dialog::TimeSignature { .. } => "Time signature",
        Dialog::KeySignature { .. } => "Key signature / clef",
        Dialog::Repeat { .. } => "Repeats",
        Dialog::Marker { .. } => "Marker",
        Dialog::BeatText { .. } => "Beat text",
        Dialog::PasteSpecial(_) => "Paste special",
        Dialog::Shortcuts => "Keyboard shortcuts",
        Dialog::About => "About RustGuitar",
    };
    Window::new(title).collapsible(false).resizable(false).open(&mut open).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(
        ctx,
        |ui| {
            let mut ok = false;
            match dialog {
                Dialog::SongInfo(info) => {
                    egui::Grid::new("info").num_columns(2).show(ui, |ui| {
                        for (label, field) in [
                            ("Title", &mut info.name),
                            ("Artist", &mut info.artist),
                            ("Album", &mut info.album),
                            ("Author", &mut info.author),
                            ("Date", &mut info.date),
                            ("Copyright", &mut info.copyright),
                            ("Writer", &mut info.writer),
                            ("Transcriber", &mut info.transcriber),
                        ] {
                            ui.label(label);
                            ui.text_edit_singleline(field);
                            ui.end_row();
                        }
                        ui.label("Comments");
                        ui.text_edit_multiline(&mut info.comments);
                        ui.end_row();
                    });
                    ok = buttons(ui, close);
                    if ok {
                        result = Some(DialogResult::SongInfo(info.clone()));
                    }
                }
                Dialog::Track { index, props, channel, retuning } => {
                    let before = (props.clone(), channel.clone(), retuning.mode);
                    track_form(ui, props, channel, retuning, tunings);
                    let track = |commit| DialogResult::Track {
                        index: *index,
                        props: props.clone(),
                        channel: channel.clone(),
                        retune: retuning.mode,
                        commit,
                    };
                    if (props.clone(), channel.clone(), retuning.mode) != before {
                        result = Some(track(false));
                    }
                    ok = track_buttons(ui, close);
                    if ok {
                        result = Some(track(true));
                    }
                }
                Dialog::Tempo { measure, bpm, to_end } => {
                    ui.add(egui::Slider::new(bpm, 20.0..=400.0).text("BPM (quarter note)"));
                    ui.checkbox(to_end, "Apply to the following measures with the same tempo");
                    ok = buttons(ui, close);
                    if ok {
                        result = Some(DialogResult::Tempo { measure: *measure, bpm: *bpm, to_end: *to_end });
                    }
                }
                Dialog::TimeSignature { measure, numerator, denominator, to_end } => {
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(numerator).range(1..=32));
                        ui.label("/");
                        egui::ComboBox::from_id_salt("den").selected_text(format!("{}", *denominator as u8)).show_ui(ui, |ui| {
                            for v in [
                                NoteValue::Whole,
                                NoteValue::Half,
                                NoteValue::Quarter,
                                NoteValue::Eighth,
                                NoteValue::Sixteenth,
                                NoteValue::ThirtySecond,
                            ] {
                                ui.selectable_value(denominator, v, format!("{}", v as u8));
                            }
                        });
                    });
                    ui.checkbox(to_end, "Apply until the next time signature change");
                    ok = buttons(ui, close);
                    if ok {
                        result = Some(DialogResult::TimeSignature {
                            measure: *measure,
                            ts: TimeSignature::new(*numerator, *denominator),
                            to_end: *to_end,
                        });
                    }
                }
                Dialog::KeySignature { measure, key, clef, to_end } => {
                    const NAMES: [&str; 15] = ["Cb", "Gb", "Db", "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#"];
                    egui::ComboBox::from_label("Key").selected_text(NAMES[(*key + 7) as usize]).show_ui(ui, |ui| {
                        for k in -7i8..=7 {
                            let label = format!("{} ({}{})", NAMES[(k + 7) as usize], k.unsigned_abs(), if k < 0 { "♭" } else { "♯" });
                            ui.selectable_value(key, k, label);
                        }
                    });
                    egui::ComboBox::from_label("Clef").selected_text(format!("{clef:?}")).show_ui(ui, |ui| {
                        for c in [Clef::Treble, Clef::Bass, Clef::Alto, Clef::Tenor] {
                            ui.selectable_value(clef, c, format!("{c:?}"));
                        }
                    });
                    ui.checkbox(to_end, "Apply to the end of the song");
                    ok = buttons(ui, close);
                    if ok {
                        result = Some(DialogResult::KeySignature { measure: *measure, key: *key, clef: *clef, to_end: *to_end });
                    }
                }
                Dialog::Repeat { measure, open, close: count, alternatives } => {
                    ui.checkbox(open, "Repeat starts at this measure");
                    ui.horizontal(|ui| {
                        ui.label("Repeat ends here, extra passes:");
                        ui.add(egui::DragValue::new(count).range(0..=16));
                    });
                    ui.label("Alternate endings this measure belongs to:");
                    ui.horizontal_wrapped(|ui| {
                        for b in 0..8 {
                            let mut on = *alternatives & (1 << b) != 0;
                            if ui.checkbox(&mut on, format!("{}", b + 1)).changed() {
                                *alternatives ^= 1 << b;
                            }
                        }
                    });
                    ok = buttons(ui, close);
                    if ok {
                        result = Some(DialogResult::Repeat { measure: *measure, open: *open, close: *count, alternatives: *alternatives });
                    }
                }
                Dialog::Marker { measure, title, color } => {
                    ui.horizontal(|ui| {
                        ui.label("Title");
                        ui.text_edit_singleline(title);
                        ui.color_edit_button_srgb(color);
                    });
                    ui.weak("Leave the title empty to remove the marker.");
                    ok = buttons(ui, close);
                    if ok {
                        let marker = (!title.trim().is_empty())
                            .then(|| Marker { title: title.clone(), color: Color::rgb(color[0], color[1], color[2]) });
                        result = Some(DialogResult::Marker { measure: *measure, marker });
                    }
                }
                Dialog::BeatText { text } => {
                    ui.text_edit_singleline(text).request_focus();
                    ok = buttons(ui, close) || ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ok {
                        result = Some(DialogResult::BeatText(text.clone()));
                    }
                }
                Dialog::PasteSpecial(opts) => {
                    ui.label("Measures:");
                    ui.radio_value(&mut opts.mode, PasteMode::Replace, "Replace existing measures");
                    ui.radio_value(&mut opts.mode, PasteMode::Insert, "Insert new measures before caret (all tracks)");
                    ui.add_space(4.0);
                    ui.checkbox(&mut opts.copy_headers, "Copy measure headers (tempo, time signature, repeats, markers)");
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Repeat count");
                        ui.add(egui::DragValue::new(&mut opts.repeat_count).range(1..=64));
                    });
                    ok = buttons(ui, close);
                    if ok {
                        result = Some(DialogResult::PasteSpecial(*opts));
                    }
                }
                Dialog::Shortcuts => {
                    egui::Grid::new("keys").num_columns(2).striped(true).show(ui, |ui| {
                        for (k, d) in SHORTCUTS {
                            let label = if *k == "Ctrl+M" {
                                std::borrow::Cow::Borrowed(crate::app::metronome_shortcut())
                            } else {
                                crate::app::shortcut_label(k)
                            };
                            ui.monospace(label);
                            ui.label(*d);
                            ui.end_row();
                        }
                    });
                }
                Dialog::About => {
                    ui.strong(crate::build_info::label());
                    ui.hyperlink_to("by askit.fun", "https://askit.fun");
                    ui.add_space(6.0);
                    ui.label("RustGuitar — a Rust rewrite of TuxGuitar.");
                    ui.label("Tablature editor and player for Guitar Pro 3-8, TuxGuitar and MIDI files.");
                    ui.hyperlink_to("TuxGuitar project", "https://github.com/helge17/tuxguitar");
                    ui.label("License: LGPL-2.1-or-later (same as TuxGuitar).");
                }
            }
            if ok {
                *close = true;
            }
        },
    );
    if !open {
        *close = true;
    }
    result
}

fn buttons(ui: &mut egui::Ui, close: &mut bool) -> bool {
    ui.separator();
    let mut ok = false;
    ui.horizontal(|ui| {
        if ui.button("OK").clicked() {
            ok = true;
        }
        if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            *close = true;
        }
    });
    ok
}

/// OK / Cancel for the track window: changes already show live, so the
/// hint sits with the buttons.
fn track_buttons(ui: &mut egui::Ui, close: &mut bool) -> bool {
    let t = crate::ui_kit::Tokens::of(ui);
    let mut ok = false;
    ui.add_space(10.0);
    ui.separator();
    egui::Sides::new().show(
        ui,
        |ui| {
            ui.label(egui::RichText::new("Changes show as you make them").size(11.0).color(t.text_muted));
        },
        |ui| {
            let b = egui::Button::new(egui::RichText::new("OK").color(egui::Color32::WHITE).strong())
                .fill(t.accent)
                .min_size(egui::vec2(72.0, 26.0));
            if ui.add(b).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) && !ui.ctx().egui_wants_keyboard_input() {
                ok = true;
            }
            if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                *close = true;
            }
        },
    );
    ok
}

/// Track properties: name and colour, the sound, the neck, the tuning.
fn track_form(
    ui: &mut egui::Ui,
    t: &mut TrackProps,
    ch: &mut Channel,
    retuning: &mut Retuning,
    tunings: &mut Vec<crate::tunings::CustomTuning>,
) {
    use crate::ui_kit::widgets;
    let tk = crate::ui_kit::Tokens::of(ui);
    ui.set_width(380.0);

    // name with its colour swatch
    ui.horizontal(|ui| {
        let mut c = [t.color.r, t.color.g, t.color.b];
        if ui.color_edit_button_srgb(&mut c).on_hover_text("Track colour").changed() {
            t.color = Color::rgb(c[0], c[1], c[2]);
        }
        ui.add(egui::TextEdit::singleline(&mut t.name).font(egui::FontId::proportional(17.0)).desired_width(330.0).hint_text("Track name"));
    });

    widgets::section(ui, "Sound");
    let mut drums = ch.is_percussion();
    ui.horizontal(|ui| {
        if widgets::chip(ui, "Instrument", None, !drums, true, "A pitched instrument").clicked() && drums {
            drums = false;
            ch.bank = 0;
        }
        if widgets::chip(ui, "Drum kit", None, drums, true, "Drums and percussion (General MIDI channel 10)").clicked() && !drums {
            drums = true;
            ch.bank = Channel::PERCUSSION_BANK;
        }
        if !drums {
            egui::ComboBox::from_id_salt("program")
                .width(200.0)
                .selected_text(tg_model::gm::instrument_name(ch.program))
                .height(400.0)
                .show_ui(ui, |ui| {
                    for p in 0..128u8 {
                        ui.selectable_value(&mut ch.program, p, format!("{:3}  {}", p + 1, tg_model::gm::instrument_name(p)));
                    }
                });
        }
    });

    widgets::section(ui, "Neck");
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Frets").color(tk.text_muted));
        ui.add(egui::DragValue::new(&mut t.max_fret).range(12..=36));
        ui.add_space(16.0);
        ui.label(egui::RichText::new("Transpose").color(tk.text_muted));
        ui.add(egui::DragValue::new(&mut t.offset).range(-24..=24).custom_formatter(|v, _| match v as i32 {
            0 => "none".to_string(),
            v => format!("{v:+} semitones"),
        }))
        .on_hover_text("Shifts how the track sounds, like a capo (positive) or tuning the whole instrument down (negative)");
    });

    if drums {
        return;
    }
    widgets::section(ui, "Tuning");
    tuning_presets(ui, t, tunings);
    retune_choice(ui, retuning, &t.strings, &tk);
    ui.add_space(4.0);
    string_list(ui, t, &tk);
}

/// Keep the notes' pitch or their frets when the tuning changes. Always
/// shown on a track with notes (greyed until the tuning differs), so the
/// window does not grow and move under the pointer mid-edit.
fn retune_choice(ui: &mut egui::Ui, r: &mut Retuning, strings: &[GuitarString], tk: &crate::ui_kit::Tokens) {
    use crate::ui_kit::widgets;
    if !r.has_notes {
        return;
    }
    let on = r.applies(strings);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if !on {
            ui.multiply_opacity(0.55);
        }
        ui.label(egui::RichText::new("Notes").color(tk.text_muted));
        ui.add_space(8.0);
        let options = [
            (Retune::KeepPitch, "Keep pitch, move frets", "Each note moves to the fret that sounds the same pitch on the new tuning"),
            (Retune::KeepFrets, "Keep fret numbers", "The tab stays as written; the notes sound in the new tuning"),
        ];
        for (mode, label, tip) in options {
            let tip = if on { tip } else { "Applies once you change the tuning" };
            if widgets::chip(ui, label, None, r.mode == mode, on, tip).clicked() {
                r.mode = mode;
            }
        }
    });
}

/// The strings, highest first as in the tab: number, note with − / +
/// semitone steps (or drag the note), and a remove button.
fn string_list(ui: &mut egui::Ui, t: &mut TrackProps, tk: &crate::ui_kit::Tokens) {
    let mut remove = None;
    let n = t.strings.len();
    egui::Frame::new().fill(tk.control.gamma_multiply(0.5)).corner_radius(6.0).inner_margin(egui::Margin::symmetric(10, 6)).show(
        ui,
        |ui| {
            ui.set_width(356.0);
            for (i, s) in t.strings.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    // string number in a round badge
                    let (r, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
                    ui.painter().circle_stroke(r.center(), 9.0, egui::Stroke::new(1.0, tk.text_muted));
                    ui.painter().text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        (i + 1).to_string(),
                        egui::FontId::proportional(11.0),
                        tk.text_muted,
                    );
                    ui.add_space(4.0);
                    if ui.small_button("−").on_hover_text("A semitone lower").clicked() && s.value > 0 {
                        s.value -= 1;
                    }
                    let mut v = s.value as i32;
                    let note = ui.add_sized(
                        egui::vec2(52.0, 22.0),
                        egui::DragValue::new(&mut v).range(0..=127).speed(0.15).custom_formatter(|v, _| tg_model::gm::note_name(v as i32)),
                    );
                    if note.on_hover_text("Drag to change").changed() {
                        s.value = v as u8;
                    }
                    if ui.small_button("+").on_hover_text("A semitone higher").clicked() && s.value < 127 {
                        s.value += 1;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if n > 1 && ui.small_button("✖").on_hover_text("Remove this string").clicked() {
                            remove = Some(i);
                        }
                    });
                });
            }
        },
    );
    if let Some(i) = remove {
        t.strings.remove(i);
    }
    if t.strings.len() < Track::MAX_STRINGS {
        ui.horizontal(|ui| {
            if ui.button("+ Lower string").on_hover_text("Add a string below the lowest (a fourth lower)").clicked() {
                let low = t.strings.last().map(|s| s.value.saturating_sub(5)).unwrap_or(40);
                t.strings.push(GuitarString { value: low });
            }
            if ui.button("+ Higher string").on_hover_text("Add a string above the highest (a fourth higher)").clicked() {
                let high = t.strings.first().map(|s| s.value.saturating_add(5).min(127)).unwrap_or(64);
                t.strings.insert(0, GuitarString { value: high });
            }
        });
    }
}

/// The preset picker: built-in tunings, the user's own ("My tunings", each
/// with a delete button), and "Save as preset…" when the strings match none.
fn tuning_presets(ui: &mut egui::Ui, t: &mut TrackProps, tunings: &mut Vec<crate::tunings::CustomTuning>) {
    use crate::tunings;
    let current = tunings::matching_name(&t.strings, tunings).map(str::to_string);
    // the name being typed for a new preset (None = not saving)
    let save_id = egui::Id::unique("tuning_save_name");
    let mut saving: Option<String> = ui.data(|d| d.get_temp(save_id));
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            let shown = current.clone().unwrap_or_else(|| "Custom (not saved)".to_string());
            let mut delete = None;
            egui::ComboBox::from_id_salt("tuning").selected_text(shown).width(220.0).height(420.0).show_ui(ui, |ui| {
                for p in tg_model::tuning::PRESETS {
                    if ui.selectable_label(current.as_deref() == Some(p.name), p.name).clicked() {
                        t.strings = p.strings.iter().map(|&value| GuitarString { value }).collect();
                    }
                }
                if !tunings.is_empty() {
                    ui.separator();
                    ui.weak("My tunings");
                    for (i, c) in tunings.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui.selectable_label(current.as_deref() == Some(c.name.as_str()), &c.name).clicked() {
                                t.strings = c.strings.iter().map(|&value| GuitarString { value }).collect();
                            }
                            if ui.small_button("✖").on_hover_text("Delete this preset").clicked() {
                                delete = Some(i);
                            }
                        });
                    }
                }
            });
            if let Some(i) = delete {
                tunings.remove(i);
            }
            if current.is_none() && saving.is_none() && ui.button("Save as preset…").clicked() {
                saving = Some(tunings::suggested_name(&t.strings));
            }
        });
        if let Some(mut name) = saving.take() {
            let mut keep = true;
            ui.horizontal(|ui| {
                let resp = ui.add(egui::TextEdit::singleline(&mut name).desired_width(160.0).hint_text("Preset name"));
                resp.request_focus();
                let exists = tunings.iter().any(|c| c.name.eq_ignore_ascii_case(name.trim()));
                let label = if exists { "Replace" } else { "Save" };
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let saved = (ui.button(label).clicked() || enter) && tunings::save(tunings, &name, &t.strings);
                if saved || ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
            if keep {
                saving = Some(name);
            }
        }
    });
    match saving {
        Some(name) => ui.data_mut(|d| {
            d.insert_temp(save_id, name);
        }),
        None => ui.data_mut(|d| d.remove::<String>(save_id)),
    }
}

pub const SHORTCUTS: &[(&str, &str)] = &[
    ("Space", "Play / pause from the caret"),
    ("Esc", "Stop"),
    ("0-9", "Enter fret (type two digits quickly for 10+)"),
    ("← →", "Previous / next beat (→ at the end adds a measure)"),
    ("↑ ↓", "Previous / next string"),
    ("Ctrl+← →", "Previous / next measure"),
    ("Home / End", "First / last measure"),
    ("+ / -", "Shorter / longer duration"),
    (".", "Toggle dotted"),
    ("Insert", "Insert a rest before the caret"),
    ("Delete", "Delete note (or the beat if the string is empty)"),
    ("Ctrl+1 / Ctrl+2", "Edit voice 1 / voice 2"),
    ("L", "Tie"),
    ("H S B V", "Hammer, slide, bend, vibrato"),
    ("P X G N I A W", "Palm mute, dead, ghost, harmonic, let ring, accent, whammy"),
    ("C", "Chord at the caret (chord editor)"),
    ("Y", "Type lyrics: Space or - goes to the next note, Shift+Tab back"),
    ("Shift+Y", "Lyrics panel"),
    ("Ctrl+L", "Loop the selection"),
    ("Ctrl+Z / Ctrl+Y", "Undo / redo"),
    ("Ctrl+N / O / S", "New / open / save"),
    ("Ctrl+P", "Print / export PDF"),
    ("Ctrl+T", "Tuner"),
    ("Ctrl+M", "Toggle metronome"),
    ("Ctrl+wheel", "Zoom"),
    ("Wheel / Shift+wheel", "Scroll sideways in horizontal view"),
];

#[cfg(test)]
mod tests {
    use super::*;

    const AT: BeatRef = BeatRef { track: 0, measure: 0, beat: 0 };
    const DROP_D: [u8; 6] = [64, 59, 55, 50, 45, 38];

    /// A guitar with the open low E and the open high E in one beat.
    fn song() -> Song {
        let mut song = Song::new_default();
        let m = &mut song.tracks[0].measures[0];
        m.beats.clear();
        m.beats.push(Beat::rest(0, Duration::new(NoteValue::Quarter)));
        song.set_note(AT, 0, 6, 0);
        song.set_note(AT, 0, 1, 0);
        song
    }

    fn strings(values: &[u8]) -> Vec<GuitarString> {
        values.iter().map(|&value| GuitarString { value }).collect()
    }

    /// Track 0 as the dialog would leave it, starting from `opened`.
    fn preview(opened: &Song, edit: impl Fn(&mut TrackProps), retune: Retune) -> Song {
        let mut props = TrackProps::of(&opened.tracks[0]);
        edit(&mut props);
        let mut live = opened.clone();
        props.write(&mut live, 0, Some((&opened.tracks[0], false)), retune);
        live
    }

    fn fret(song: &Song, string: u8) -> Option<u8> {
        song.note(AT, 0, string).map(|n| n.fret)
    }

    #[test]
    fn keep_pitch_moves_the_frets_to_drop_d() {
        let opened = song();
        let live = preview(&opened, |p| p.strings = strings(&DROP_D), Retune::KeepPitch);
        assert_eq!(fret(&live, 6), Some(2), "low E is now the 2nd fret of the D string");
        assert_eq!(fret(&live, 1), Some(0));
    }

    #[test]
    fn keep_frets_leaves_the_tab_as_written() {
        let opened = song();
        let live = preview(&opened, |p| p.strings = strings(&DROP_D), Retune::KeepFrets);
        assert_eq!(fret(&live, 6), Some(0));
        assert_eq!(live.tracks[0].strings, strings(&DROP_D));
    }

    #[test]
    fn switching_the_choice_and_back_restores_the_notes() {
        let opened = song();
        let mut props = TrackProps::of(&opened.tracks[0]);
        let mut live = opened.clone();
        let from = Some((&opened.tracks[0], false));
        props.strings = strings(&DROP_D);
        props.write(&mut live, 0, from, Retune::KeepPitch);
        props.write(&mut live, 0, from, Retune::KeepFrets);
        assert_eq!(fret(&live, 6), Some(0), "keep frets after keep pitch starts again from the opened notes");
        props.strings = opened.tracks[0].strings.clone();
        props.write(&mut live, 0, from, Retune::KeepPitch);
        assert_eq!(live.tracks[0], opened.tracks[0], "back to the old tuning, back to the old track");
    }

    #[test]
    fn a_removed_string_brings_its_notes_back() {
        let opened = song();
        let mut props = TrackProps::of(&opened.tracks[0]);
        let mut live = opened.clone();
        let from = Some((&opened.tracks[0], false));
        props.strings.pop();
        props.write(&mut live, 0, from, Retune::KeepFrets);
        assert_eq!(fret(&live, 6), None, "no 6th string");
        props.strings = opened.tracks[0].strings.clone();
        props.write(&mut live, 0, from, Retune::KeepFrets);
        assert_eq!(fret(&live, 6), Some(0));
    }

    #[test]
    fn a_transpose_change_is_not_compensated() {
        let opened = song();
        let live = preview(
            &opened,
            |p| {
                p.strings = strings(&DROP_D);
                p.offset = -2;
            },
            Retune::KeepPitch,
        );
        assert_eq!(fret(&live, 6), Some(2), "only the tuning is compensated, the offset still sounds");
    }

    #[test]
    fn a_kit_keeps_its_notes() {
        let mut opened = song();
        opened.channels[0].bank = Channel::PERCUSSION_BANK;
        let mut props = TrackProps::of(&opened.tracks[0]);
        props.strings = strings(&DROP_D);
        let mut live = opened.clone();
        props.write(&mut live, 0, Some((&opened.tracks[0], true)), Retune::KeepPitch);
        assert_eq!(fret(&live, 6), Some(0));
    }

    #[test]
    fn the_choice_matters_only_for_a_changed_tuning_with_notes() {
        let opened = song();
        let r = Retuning::new(&opened.tracks[0].strings, true);
        assert!(!r.applies(&opened.tracks[0].strings));
        assert!(r.applies(&strings(&DROP_D)));
        assert!(!Retuning::new(&opened.tracks[0].strings, false).applies(&strings(&DROP_D)));
        assert_eq!(r.mode, Retune::KeepPitch, "keep pitch is the default");
    }
}
