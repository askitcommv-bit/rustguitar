//! Side and bottom panels: edit palette, track table/mixer, fretboard.

use crate::editor::{Editor, Toggle};
use egui::{Color32, RichText, Sense, Stroke, Ui, vec2};
use tg_model::*;

/// Something a panel asks the app to do.
pub enum PanelAction {
    Duration(Duration),
    Toggle(Toggle),
    Velocity(u8),
    Stroke(StrokeDirection),
    Voice(usize),
    SelectTrack(usize),
    SelectMeasure(usize),
    Fret { string: u8, fret: u8 },
    TrackMute(usize, bool),
    TrackSolo(usize, bool),
    ChannelVolume(u16, u8),
    ChannelBalance(u16, u8),
    TrackProperties(usize),
    AddTrack,
    InsertBeat,
    DeleteNote,
}

fn tool(ui: &mut Ui, label: &str, selected: bool, tip: &str) -> bool {
    ui.add(egui::Button::selectable(selected, RichText::new(label).size(14.0)).min_size(vec2(30.0, 24.0))).on_hover_text(tip).clicked()
}

pub fn palette(ui: &mut Ui, song: &Song, editor: &Editor, out: &mut Vec<PanelAction>) {
    let c = editor.caret;
    let voice = song.beat(c.beat_ref()).map(|b| &b.voices[c.voice]);
    let d = voice.filter(|v| !v.empty).map(|v| v.duration).unwrap_or(editor.duration);
    let note = song.note(c.beat_ref(), c.voice, c.string);

    ui.heading("Duration");
    ui.horizontal_wrapped(|ui| {
        for (v, label, key) in [
            (NoteValue::Whole, "𝅝", "1"),
            (NoteValue::Half, "𝅗𝅥", "2"),
            (NoteValue::Quarter, "♩", "4"),
            (NoteValue::Eighth, "♪", "8"),
            (NoteValue::Sixteenth, "𝅘𝅥𝅯", "16"),
            (NoteValue::ThirtySecond, "𝅘𝅥𝅰", "32"),
            (NoteValue::SixtyFourth, "𝅘𝅥𝅱", "64"),
        ] {
            if tool(ui, label, d.value == v, &format!("1/{key} note  (+/- to change)")) {
                out.push(PanelAction::Duration(Duration { value: v, ..d }));
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        if tool(ui, "•", d.dotted, "Dotted (.)") {
            out.push(PanelAction::Duration(d.with_dots(!d.dotted, false)));
        }
        if tool(ui, "••", d.double_dotted, "Double dotted") {
            out.push(PanelAction::Duration(d.with_dots(false, !d.double_dotted)));
        }
        for div in [Division::TRIPLET, Division { enters: 5, times: 4 }, Division { enters: 6, times: 4 }, Division { enters: 7, times: 4 }]
        {
            let on = d.division == div;
            if tool(ui, &format!("{}", div.enters), on, &format!("{}:{} tuplet", div.enters, div.times)) {
                out.push(PanelAction::Duration(d.with_division(if on { Division::NORMAL } else { div })));
            }
        }
    });

    ui.separator();
    ui.heading("Voice");
    ui.horizontal(|ui| {
        for v in 0..2 {
            if tool(ui, &format!("{}", v + 1), c.voice == v, "Edit voice (Ctrl+1 / Ctrl+2)") {
                out.push(PanelAction::Voice(v));
            }
        }
        if tool(ui, "+", false, "Insert beat (Insert)") {
            out.push(PanelAction::InsertBeat);
        }
        if tool(ui, "−", false, "Delete note / beat (Delete)") {
            out.push(PanelAction::DeleteNote);
        }
    });

    ui.separator();
    ui.heading("Dynamics");
    let vel = voice.and_then(|v| v.notes.first()).map(|n| n.velocity);
    ui.horizontal_wrapped(|ui| {
        for (name, v) in velocity::NAMES {
            let on = vel.map(|x| velocity::name(x) == name).unwrap_or(false);
            if tool(ui, name, on, "Velocity of the notes in this beat") {
                out.push(PanelAction::Velocity(v));
            }
        }
    });

    ui.separator();
    ui.heading("Effects");
    ui.add_enabled_ui(note.is_some(), |ui| {
        ui.horizontal_wrapped(|ui| {
            for (t, label, tip) in Toggle::ALL {
                let on = note.map(|n| t.is_on(n)).unwrap_or(false);
                if tool(ui, label, on, tip) {
                    out.push(PanelAction::Toggle(t));
                }
            }
        });
    });
    if note.is_none() {
        ui.weak("Select a note to apply effects");
    }

    ui.separator();
    ui.heading("Beat");
    let stroke = song.beat(c.beat_ref()).map(|b| b.stroke.direction).unwrap_or_default();
    ui.horizontal(|ui| {
        if tool(ui, "↑", stroke == StrokeDirection::Up, "Strum up") {
            out.push(PanelAction::Stroke(StrokeDirection::Up));
        }
        if tool(ui, "↓", stroke == StrokeDirection::Down, "Strum down") {
            out.push(PanelAction::Stroke(StrokeDirection::Down));
        }
    });
}

/// Track table (name, mute/solo, volume, pan) plus a measure overview grid.
pub fn tracks(ui: &mut Ui, song: &Song, selected: usize, caret_measure: usize, playing_measure: Option<usize>, out: &mut Vec<PanelAction>) {
    let row_h = 22.0;
    egui::ScrollArea::both().id_salt("tracks").auto_shrink([false, false]).show(ui, |ui| {
        egui::Grid::new("track_grid").striped(true).spacing(vec2(8.0, 2.0)).show(ui, |ui| {
            ui.strong("#");
            ui.strong("Track");
            ui.strong("M");
            ui.strong("S");
            ui.strong("Volume");
            ui.strong("Pan");
            ui.strong("Instrument");
            ui.strong("Measures");
            ui.end_row();
            for (ti, t) in song.tracks.iter().enumerate() {
                let ch = song.channel(t.channel_id);
                ui.label(format!("{}", ti + 1));
                let name = RichText::new(&t.name).color(Color32::from_rgb(t.color.r, t.color.g, t.color.b).gamma_multiply(0.9));
                let r = ui.selectable_label(ti == selected, name);
                if r.clicked() {
                    out.push(PanelAction::SelectTrack(ti));
                }
                if r.double_clicked() {
                    out.push(PanelAction::TrackProperties(ti));
                }
                let mut mute = t.mute;
                if ui.checkbox(&mut mute, "").on_hover_text("Mute").changed() {
                    out.push(PanelAction::TrackMute(ti, mute));
                }
                let mut solo = t.solo;
                if ui.checkbox(&mut solo, "").on_hover_text("Solo").changed() {
                    out.push(PanelAction::TrackSolo(ti, solo));
                }
                if let Some(ch) = ch {
                    let mut vol = ch.volume as f32;
                    if ui.add(egui::Slider::new(&mut vol, 0.0..=127.0).show_value(false)).changed() {
                        out.push(PanelAction::ChannelVolume(ch.id, vol as u8));
                    }
                    let mut pan = ch.balance as f32;
                    if ui.add(egui::Slider::new(&mut pan, 0.0..=127.0).show_value(false)).double_clicked() {
                        out.push(PanelAction::ChannelBalance(ch.id, 64));
                    } else if (pan - ch.balance as f32).abs() > 0.5 {
                        out.push(PanelAction::ChannelBalance(ch.id, pan as u8));
                    }
                    ui.label(if ch.is_percussion() { "Drum kit" } else { tg_model::gm::instrument_name(ch.program) });
                } else {
                    ui.label("");
                    ui.label("");
                    ui.label("?");
                }
                // measure overview: filled cells have notes
                let n = song.headers.len();
                let cell = 9.0;
                let (resp, painter) = ui.allocate_painter(vec2(n as f32 * cell, row_h - 6.0), Sense::click());
                let col = Color32::from_rgb(t.color.r, t.color.g, t.color.b);
                // only the cells inside the visible clip rect are painted
                let clip = painter.clip_rect();
                let first = (((clip.min.x - resp.rect.min.x) / cell).floor().max(0.0)) as usize;
                let last = (((clip.max.x - resp.rect.min.x) / cell).ceil().max(0.0) as usize).min(n);
                for (mi, m) in t.measures.iter().enumerate().take(last).skip(first) {
                    let r = egui::Rect::from_min_size(resp.rect.min + vec2(mi as f32 * cell, 0.0), vec2(cell - 1.0, row_h - 6.0));
                    let has = m.beats.iter().any(|b| b.notes().next().is_some());
                    let fill = if has { col.gamma_multiply(0.85) } else { ui.visuals().faint_bg_color };
                    painter.rect_filled(r, 1.0, fill);
                    if Some(mi) == playing_measure {
                        painter.rect_stroke(r, 1.0, Stroke::new(2.0, Color32::from_rgb(30, 110, 230)), egui::StrokeKind::Inside);
                    } else if ti == selected && mi == caret_measure {
                        painter.rect_stroke(r, 1.0, Stroke::new(1.5, ui.visuals().strong_text_color()), egui::StrokeKind::Inside);
                    }
                }
                if let Some(p) = resp.interact_pointer_pos()
                    && resp.clicked()
                {
                    let mi = ((p.x - resp.rect.min.x) / cell) as usize;
                    out.push(PanelAction::SelectTrack(ti));
                    out.push(PanelAction::SelectMeasure(mi.min(n.saturating_sub(1))));
                }
                ui.end_row();
            }
        });
        if ui.button("➕ Add track").clicked() {
            out.push(PanelAction::AddTrack);
        }
    });
}

/// Fretboard: shows the caret beat (or sounding notes while playing) and
/// lets you click a fret to enter a note.
pub fn fretboard(ui: &mut Ui, track: &Track, current: &[(u8, u8)], sounding: &[(u8, u8)], caret_string: u8, out: &mut Vec<PanelAction>) {
    let strings = track.strings.len().max(1);
    let frets = 24usize.min(track.max_fret as usize);
    let h = ui.available_height().max(strings as f32 * 12.0);
    let w = ui.available_width();
    let (resp, painter) = ui.allocate_painter(vec2(w, h), Sense::click());
    let r = resp.rect;
    let dark = ui.visuals().dark_mode;
    painter.rect_filled(r, 4.0, if dark { Color32::from_rgb(52, 38, 28) } else { Color32::from_rgb(222, 196, 160) });
    let nut_x = r.min.x + 34.0;
    let fw = (r.width() - 44.0) / frets as f32;
    let sy = |s: usize| r.min.y + 9.0 + s as f32 * ((h - 18.0) / (strings.max(2) - 1) as f32);
    let fret_x = |f: usize| nut_x + f as f32 * fw;
    // inlays
    for f in [3, 5, 7, 9, 15, 17, 19, 21] {
        if f <= frets {
            painter.circle_filled(egui::pos2(fret_x(f) - fw / 2.0, r.center().y), 3.5, Color32::from_black_alpha(60));
        }
    }
    for f in [12, 24] {
        if f <= frets {
            for d in [-1.0, 1.0] {
                painter.circle_filled(egui::pos2(fret_x(f) - fw / 2.0, r.center().y + d * h * 0.18), 3.5, Color32::from_black_alpha(60));
            }
        }
    }
    painter.line_segment([egui::pos2(nut_x, r.min.y + 4.0), egui::pos2(nut_x, r.max.y - 4.0)], Stroke::new(4.0, Color32::from_gray(235)));
    for f in 1..=frets {
        painter.line_segment(
            [egui::pos2(fret_x(f), r.min.y + 4.0), egui::pos2(fret_x(f), r.max.y - 4.0)],
            Stroke::new(1.5, Color32::from_gray(170)),
        );
    }
    for s in 0..strings {
        let thick = 0.8 + s as f32 * 0.25;
        let y = sy(s);
        let c = if s as u8 + 1 == caret_string { Color32::from_rgb(255, 230, 150) } else { Color32::from_gray(210) };
        painter.line_segment([egui::pos2(nut_x, y), egui::pos2(r.max.x - 6.0, y)], Stroke::new(thick, c));
        let name = tg_model::gm::pitch_class(track.strings[s].value as i32);
        painter.text(
            egui::pos2(r.min.x + 14.0, y),
            egui::Align2::CENTER_CENTER,
            name,
            egui::FontId::proportional(11.0),
            Color32::from_gray(40),
        );
    }
    let dot = |s: u8, f: u8, color: Color32| {
        let y = sy(s as usize - 1);
        let x = if f == 0 { nut_x - 10.0 } else { fret_x(f as usize) - fw / 2.0 };
        painter.circle_filled(egui::pos2(x, y), 6.5, color);
        painter.text(egui::pos2(x, y), egui::Align2::CENTER_CENTER, f.to_string(), egui::FontId::proportional(9.0), Color32::WHITE);
    };
    for &(s, f) in current {
        if (s as usize) <= strings && (f as usize) <= frets {
            dot(s, f, Color32::from_rgb(200, 40, 40));
        }
    }
    for &(s, f) in sounding {
        if (s as usize) <= strings && (f as usize) <= frets {
            dot(s, f, Color32::from_rgb(30, 110, 230));
        }
    }
    if let Some(p) = resp.interact_pointer_pos()
        && resp.clicked()
    {
        let s = (0..strings).min_by(|a, b| (sy(*a) - p.y).abs().total_cmp(&(sy(*b) - p.y).abs())).unwrap_or(0);
        let f = if p.x < nut_x { 0 } else { (((p.x - nut_x) / fw).floor() as usize + 1).min(frets) };
        out.push(PanelAction::Fret { string: s as u8 + 1, fret: f as u8 });
    }
}
