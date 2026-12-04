//! Modal-ish property windows. Each dialog edits a draft copy and returns a
//! closure-free result that the app applies as one undo step.

use egui::{Context, Window};
use tg_model::*;

pub enum Dialog {
    SongInfo(SongInfo),
    Track { index: usize, props: TrackProps, channel: Channel },
    Tempo { measure: usize, bpm: f32, to_end: bool },
    TimeSignature { measure: usize, numerator: u8, denominator: NoteValue, to_end: bool },
    KeySignature { measure: usize, key: i8, clef: Clef, to_end: bool },
    Repeat { measure: usize, open: bool, close: u8, alternatives: u16 },
    Marker { measure: usize, title: String, color: [u8; 3] },
    BeatText { text: String },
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

    /// Write back; notes on strings that no longer exist are dropped.
    pub fn apply_to(&self, t: &mut Track) {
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

pub enum DialogResult {
    SongInfo(SongInfo),
    /// Applied as the user edits (`commit` = false) and once more on OK (`commit` = true).
    Track {
        index: usize,
        props: TrackProps,
        channel: Channel,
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
}

/// Show the dialog; returns Some(result) when confirmed, and sets `close`
/// when the dialog should go away.
pub fn show(ctx: &Context, dialog: &mut Dialog, close: &mut bool) -> Option<DialogResult> {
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
                Dialog::Track { index, props, channel } => {
                    let before = (props.clone(), channel.clone());
                    track_form(ui, props, channel);
                    if (props.clone(), channel.clone()) != before {
                        result = Some(DialogResult::Track { index: *index, props: props.clone(), channel: channel.clone(), commit: false });
                    }
                    ui.weak("Changes apply as you make them; Cancel puts them back.");
                    ok = buttons(ui, close);
                    if ok {
                        result = Some(DialogResult::Track { index: *index, props: props.clone(), channel: channel.clone(), commit: true });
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
                Dialog::Shortcuts => {
                    egui::Grid::new("keys").num_columns(2).striped(true).show(ui, |ui| {
                        for (k, d) in SHORTCUTS {
                            ui.monospace(*k);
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

fn track_form(ui: &mut egui::Ui, t: &mut TrackProps, ch: &mut Channel) {
    egui::Grid::new("track").num_columns(2).show(ui, |ui| {
        ui.label("Name");
        ui.text_edit_singleline(&mut t.name);
        ui.end_row();
        ui.label("Color");
        let mut c = [t.color.r, t.color.g, t.color.b];
        if ui.color_edit_button_srgb(&mut c).changed() {
            t.color = Color::rgb(c[0], c[1], c[2]);
        }
        ui.end_row();
        ui.label("Instrument");
        let mut drums = ch.is_percussion();
        ui.horizontal(|ui| {
            if ui.checkbox(&mut drums, "Drum kit").changed() {
                ch.bank = if drums { Channel::PERCUSSION_BANK } else { 0 };
            }
            if !drums {
                egui::ComboBox::from_id_salt("program").selected_text(tg_model::gm::instrument_name(ch.program)).height(400.0).show_ui(
                    ui,
                    |ui| {
                        for p in 0..128u8 {
                            ui.selectable_value(&mut ch.program, p, format!("{:3} {}", p + 1, tg_model::gm::instrument_name(p)));
                        }
                    },
                );
            }
        });
        ui.end_row();
        ui.label("Transpose (offset)");
        ui.add(egui::DragValue::new(&mut t.offset).range(-24..=24).suffix(" semitones"));
        ui.end_row();
        ui.label("Frets");
        ui.add(egui::DragValue::new(&mut t.max_fret).range(12..=36));
        ui.end_row();
        ui.label("Tuning preset");
        egui::ComboBox::from_id_salt("tuning").selected_text("Choose…").show_ui(ui, |ui| {
            for p in tg_model::tuning::PRESETS {
                if ui.selectable_label(false, p.name).clicked() {
                    t.strings = p.strings.iter().map(|&value| GuitarString { value }).collect();
                }
            }
        });
        ui.end_row();
        ui.label("Strings");
        ui.vertical(|ui| {
            let mut remove = None;
            let n = t.strings.len();
            for (i, s) in t.strings.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(format!("{}:", i + 1));
                    let mut v = s.value as i32;
                    if ui
                        .add(egui::DragValue::new(&mut v).range(0..=127).custom_formatter(|v, _| tg_model::gm::note_name(v as i32)))
                        .changed()
                    {
                        s.value = v as u8;
                    }
                    if n > 1 && ui.small_button("✖").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                t.strings.remove(i);
            }
            if t.strings.len() < Track::MAX_STRINGS && ui.small_button("Add string").clicked() {
                let low = t.strings.last().map(|s| s.value.saturating_sub(5)).unwrap_or(40);
                t.strings.push(GuitarString { value: low });
            }
        });
        ui.end_row();
    });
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
