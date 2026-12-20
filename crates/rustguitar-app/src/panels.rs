//! Side and bottom panels: edit palette, track list/mixer, fretboard.
//! They report what the user did as `PanelAction`s; the app applies them.

use crate::editor::{Editor, Toggle};
use crate::fonts;
use crate::ui_kit::{Icon, Tokens, widgets};
use egui::{Align, Align2, Color32, CornerRadius, FontId, Layout, Rect, RichText, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use tg_model::drums;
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
    Fret {
        string: u8,
        fret: u8,
    },
    /// A piano key was clicked: enter this (sounding) pitch at the caret.
    Key(i32),
    /// A drum pad was clicked (GM key). While a drum layout is being mapped,
    /// this chooses the pad instead of entering the note.
    Drum(u8),
    /// The pointer dragged onto this fret: sound it, don't write it.
    AuditionFret {
        string: u8,
        fret: u8,
    },
    /// The pointer dragged onto this piano key.
    AuditionKey(i32),
    /// The pointer dragged onto this drum pad.
    AuditionDrum(u8),
    /// Leave MIDI mapping. The layout stays selected for playing.
    MappingDone,
    /// Forget every key in the layout being mapped.
    MappingClear,
    /// Show the track as a neck or as keys.
    InstrumentView(crate::instrument_view::ViewKind),
    TrackMute(usize, bool),
    TrackSolo(usize, bool),
    ChannelVolume(u16, u8),
    ChannelBalance(u16, u8),
    TrackProperties(usize),
    AddTrack,
    DuplicateTrack(usize),
    MoveTrack {
        from: usize,
        to: usize,
    },
    RemoveTrack(usize),
    /// Show or hide the track in the all-tracks (multi-track) view.
    ShowInMultiTrack(usize, bool),
    AddAudioTrack,
    AudioVolume(usize, f32),
    AudioMute(usize, bool),
    AudioSolo(usize, bool),
    /// Open the audio track window.
    AudioEdit(usize),
    AudioRemove(usize),
    InsertBeat,
    DeleteNote,
}

pub fn palette(ui: &mut Ui, song: &Song, editor: &Editor, out: &mut Vec<PanelAction>) {
    let t = Tokens::of(ui);
    let c = editor.caret;
    let voice = song.beat(c.beat_ref()).map(|b| &b.voices[c.voice]);
    let d = voice.filter(|v| !v.empty).map(|v| v.duration).unwrap_or(editor.duration);
    let note = song.note(c.beat_ref(), c.voice, c.string);
    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);

    widgets::section(ui, "Duration");
    // without a music font (some Linux installs) the note symbols become fractions
    let symbols = fonts::music_complete();
    ui.horizontal_wrapped(|ui| {
        for (v, glyph, fraction, name) in [
            (NoteValue::Whole, "𝅝", "1", "Whole"),
            (NoteValue::Half, "𝅗𝅥", "½", "Half"),
            (NoteValue::Quarter, "♩", "♩", "Quarter"),
            (NoteValue::Eighth, "♪", "♪", "Eighth"),
            (NoteValue::Sixteenth, "𝅘𝅥𝅯", "16", "Sixteenth"),
            (NoteValue::ThirtySecond, "𝅘𝅥𝅰", "32", "32nd"),
            (NoteValue::SixtyFourth, "𝅘𝅥𝅱", "64", "64th"),
        ] {
            let (label, font) = if symbols { (glyph, fonts::music(17.0)) } else { (fraction, egui::FontId::proportional(14.0)) };
            if widgets::glyph_chip(ui, label, font, d.value == v, &format!("{name} note  (+ / − to change)")).clicked() {
                out.push(PanelAction::Duration(Duration { value: v, ..d }));
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        if widgets::chip(ui, "•", None, d.dotted, true, "Dotted (.)").clicked() {
            out.push(PanelAction::Duration(d.with_dots(!d.dotted, false)));
        }
        if widgets::chip(ui, "••", None, d.double_dotted, true, "Double dotted").clicked() {
            out.push(PanelAction::Duration(d.with_dots(false, !d.double_dotted)));
        }
        for div in [Division::TRIPLET, Division { enters: 5, times: 4 }, Division { enters: 6, times: 4 }, Division { enters: 7, times: 4 }]
        {
            let on = d.division == div;
            if widgets::chip(ui, &div.enters.to_string(), None, on, true, &format!("{}:{} tuplet", div.enters, div.times)).clicked() {
                out.push(PanelAction::Duration(d.with_division(if on { Division::NORMAL } else { div })));
            }
        }
    });

    widgets::section(ui, "Voice");
    ui.horizontal(|ui| {
        for v in 0..2 {
            if widgets::chip(
                ui,
                &format!("Voice {}", v + 1),
                None,
                c.voice == v,
                true,
                &crate::app::shortcut_label("Edit voice (Ctrl+1 / Ctrl+2)"),
            )
            .clicked()
            {
                out.push(PanelAction::Voice(v));
            }
        }
    });
    ui.horizontal(|ui| {
        if widgets::icon_chip(ui, Icon::Plus, false, "Insert a rest before the caret (Insert)").clicked() {
            out.push(PanelAction::InsertBeat);
        }
        if widgets::icon_chip(ui, Icon::Minus, false, "Delete note / beat (Delete)").clicked() {
            out.push(PanelAction::DeleteNote);
        }
    });

    widgets::section(ui, "Dynamics");
    let vel = voice.and_then(|v| v.notes.first()).map(|n| n.velocity);
    ui.horizontal_wrapped(|ui| {
        for (name, v) in velocity::NAMES {
            let on = vel.map(|x| velocity::name(x) == name).unwrap_or(false);
            let font = FontId::new(13.0, egui::FontFamily::Proportional);
            if widgets::chip(ui, name, Some(font), on, vel.is_some(), "Velocity of the notes in this beat").clicked() {
                out.push(PanelAction::Velocity(v));
            }
        }
    });

    widgets::section(ui, "Effects");
    ui.horizontal_wrapped(|ui| {
        for (tg, label, tip) in Toggle::ALL {
            let on = note.map(|n| tg.is_on(n)).unwrap_or(false);
            if widgets::chip(ui, label, None, on, note.is_some(), tip).clicked() && note.is_some() {
                out.push(PanelAction::Toggle(tg));
            }
        }
    });
    if note.is_none() {
        ui.label(RichText::new("Put the caret on a note to add effects").size(11.5).color(t.text_muted));
    }

    widgets::section(ui, "Strum");
    let stroke = song.beat(c.beat_ref()).map(|b| b.stroke.direction).unwrap_or_default();
    ui.horizontal(|ui| {
        if widgets::icon_chip(ui, Icon::StrumUp, stroke == StrokeDirection::Up, "Strum up").clicked() {
            out.push(PanelAction::Stroke(StrokeDirection::Up));
        }
        if widgets::icon_chip(ui, Icon::StrumDown, stroke == StrokeDirection::Down, "Strum down").clicked() {
            out.push(PanelAction::Stroke(StrokeDirection::Down));
        }
    });
}

/// Column layout of the track list (x offsets from the row's left edge).
mod col {
    pub const NAME: f32 = 14.0;
    pub const INSTRUMENT: f32 = 170.0;
    pub const MUTE: f32 = 320.0;
    pub const VOLUME: f32 = 378.0;
    pub const PAN: f32 = 490.0;
    pub const MEASURES: f32 = 576.0;
}
const ROW_H: f32 = 30.0;
const CELL: f32 = 10.0;
const HEADER_H: f32 = 18.0;
const ROW_GAP: f32 = 2.0;
const LEFT_CORNERS: CornerRadius = CornerRadius { nw: 6, ne: 0, sw: 6, se: 0 };
const RIGHT_CORNERS: CornerRadius = CornerRadius { nw: 0, ne: 6, sw: 0, se: 6 };

/// Track list: name, instrument, mute/solo, volume, pan (frozen horizontally)
/// and an overview of which measures have notes (scrolls horizontally).
/// Returns the hovered overview cell as (track, measure, its screen rect), for
/// the measure preview.
pub fn tracks(ui: &mut Ui, song: &Song, view: &TrackListView, out: &mut Vec<PanelAction>) -> Option<(usize, usize, Rect)> {
    let TrackListView { selected, caret_measure, playing_measure, hidden, audio } = view;
    let (selected, caret_measure, playing_measure) = (*selected, *caret_measure, *playing_measure);
    let t = Tokens::of(ui);
    let n = song.headers.len();
    let total_w = ui.available_width().max(0.0);
    let left_w = col::MEASURES.min(total_w);
    let right_w = (total_w - left_w).max(0.0);
    let has_right = right_w > 0.0;
    ui.spacing_mut().item_spacing.y = ROW_GAP;

    // Pinned header row: stays put while scrolling vertically or horizontally.
    let (hr, _) = ui.allocate_exact_size(vec2(total_w, HEADER_H), Sense::hover());
    let head = |p: &egui::Painter, x: f32, s: &str| {
        p.text(pos2(x, hr.center().y), Align2::LEFT_CENTER, s, FontId::proportional(10.5), t.text_muted);
    };
    let left_header_clip = Rect::from_min_max(hr.min, pos2(hr.min.x + left_w, hr.max.y)).intersect(ui.clip_rect());
    let left_hp = ui.painter().with_clip_rect(left_header_clip);
    head(&left_hp, hr.min.x + col::NAME, "TRACK");
    head(&left_hp, hr.min.x + col::INSTRUMENT, "INSTRUMENT");
    head(&left_hp, hr.min.x + col::VOLUME, "VOLUME");
    head(&left_hp, hr.min.x + col::PAN, "PAN");
    if has_right {
        let right_header_clip = Rect::from_min_max(pos2(hr.min.x + left_w, hr.min.y), hr.max).intersect(ui.clip_rect());
        let right_hp = ui.painter().with_clip_rect(right_header_clip);
        head(&right_hp, hr.min.x + left_w, "MEASURES");
    }

    let mut hovered = None;
    egui::ScrollArea::vertical().id_salt("tracks").min_scrolled_height(0.0).auto_shrink([false, false]).show(ui, |ui| {
        let v_clip = ui.clip_rect();
        let row_clip = Rect::from_x_y_ranges(hr.x_range(), v_clip.y_range()).intersect(v_clip);
        ui.spacing_mut().item_spacing = vec2(0.0, ROW_GAP);
        ui.horizontal_top(|ui| {
            // Left pane: frozen horizontally, scrolls vertically with the outer ScrollArea.
            let left_resp = ui.allocate_ui_with_layout(vec2(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, ROW_GAP);
                let left_x = ui.cursor().min.x;
                let h_clip = Rect::from_x_y_ranges(left_x..=left_x + left_w, f32::NEG_INFINITY..=f32::INFINITY);
                ui.set_clip_rect(ui.clip_rect().intersect(h_clip));
                for (ti, track) in song.tracks.iter().enumerate() {
                    let row = Row { selected: ti == selected, hidden: hidden.contains(&ti), caret_measure, playing_measure };
                    track_left_row(ui, song, ti, track, row, left_w, has_right, row_clip, out);
                }
                for (ai, a) in audio.tracks.iter().enumerate() {
                    audio_left_row(ui, ai, a, audio, left_w, has_right, row_clip, out);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    if widgets::icon_button(ui, Icon::Plus, "Add a track").clicked() {
                        out.push(PanelAction::AddTrack);
                    }
                    ui.label(RichText::new("Add track").color(t.text_muted));
                    ui.add_space(12.0);
                    if widgets::icon_button(ui, Icon::Plus, "Import an audio file (backing track or recording) to play along").clicked() {
                        out.push(PanelAction::AddAudioTrack);
                    }
                    ui.label(RichText::new("Audio track").color(t.text_muted));
                });
            });
            let left_h = left_resp.response.rect.height();

            // Right pane: MEASURES overview, scrolls horizontally independently.
            if has_right {
                let measures_w = if n == 0 { right_w } else { right_w.max(n as f32 * CELL + 8.0) };
                let has_v_overflow = left_h > v_clip.height().ceil();
                let has_h_overflow = measures_w > right_w;
                let measures_viewport =
                    Rect::from_min_max(pos2(hr.min.x + left_w, v_clip.min.y), pos2(hr.max.x, v_clip.max.y)).intersect(v_clip);
                if !has_v_overflow && has_h_overflow && ui.ctx().rect_contains_pointer(ui.layer_id(), measures_viewport) {
                    ui.input_mut(|i| {
                        if i.smooth_scroll_delta.x == 0.0 && i.smooth_scroll_delta.y != 0.0 {
                            i.smooth_scroll_delta = vec2(i.smooth_scroll_delta.y, 0.0);
                        }
                    });
                }
                let right_h = left_h.max(v_clip.height());
                ui.allocate_ui_with_layout(vec2(right_w, right_h), Layout::top_down(Align::Min), |ui| {
                    egui::ScrollArea::horizontal()
                        .id_salt("tracks_measures")
                        .min_scrolled_width(0.0)
                        .max_width(right_w)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = ROW_GAP;
                            for (ti, track) in song.tracks.iter().enumerate() {
                                let row = Row { selected: ti == selected, hidden: hidden.contains(&ti), caret_measure, playing_measure };
                                hovered = hovered.or(track_measures_row(ui, song, ti, track, row, measures_w, row_clip, out));
                            }
                            for (ai, a) in audio.tracks.iter().enumerate() {
                                audio_measures_row(ui, song, ai, a, audio, measures_w, row_clip, out);
                            }
                            ui.set_min_height(left_h);
                        });
                });
            }
        });
    });
    hovered
}

/// What the track list shows besides the song.
pub struct TrackListView {
    /// The caret's track and measure.
    pub selected: usize,
    pub caret_measure: usize,
    pub playing_measure: Option<usize>,
    /// Tracks left out of the all-tracks view.
    pub hidden: Vec<usize>,
    pub audio: AudioRows,
}

/// Waveform peaks (see `tg_audio::read::PEAK_FRAMES`) and their sample rate.
pub type Waveform = (std::sync::Arc<[(i16, i16)]>, u32);

/// One audio track for the track list.
pub struct AudioRow {
    pub name: String,
    pub volume: f32,
    pub mute: bool,
    pub solo: bool,
    /// What to show instead of the waveform ("Loading…", an error).
    pub status: Option<String>,
    /// Waveform peaks (see `tg_audio::read::PEAK_FRAMES`) and their rate.
    pub peaks: Option<Waveform>,
    /// Song time where the file starts.
    pub offset: f64,
}

/// The audio tracks and where each measure plays (seconds, first time
/// through) to draw the waveform under the measure grid.
#[derive(Default)]
pub struct AudioRows {
    pub tracks: Vec<AudioRow>,
    pub measure_times: Vec<(f64, f64)>,
    /// Scroll the list to the last audio track (just added).
    pub reveal_last: bool,
}

/// True when the pointer is over any visible part of a split row.
fn row_is_hovered(ui: &Ui, row_clip: Rect, row: Rect) -> bool {
    let full = Rect::from_x_y_ranges(row_clip.x_range(), row.y_range()).intersect(row_clip);
    full.is_positive() && ui.ctx().rect_contains_pointer(ui.layer_id(), full)
}

/// Right-click menu of an audio track row.
fn audio_menu(resp: &egui::Response, ai: usize, a: &AudioRow, out: &mut Vec<PanelAction>) {
    resp.context_menu(|ui| {
        ui.set_min_width(170.0);
        if ui.button("Line up / volume…").clicked() {
            out.push(PanelAction::AudioEdit(ai));
            ui.close();
        }
        let mut mute = a.mute;
        if ui.checkbox(&mut mute, "Mute").changed() {
            out.push(PanelAction::AudioMute(ai, mute));
        }
        let mut solo = a.solo;
        if ui.checkbox(&mut solo, "Solo").changed() {
            out.push(PanelAction::AudioSolo(ai, solo));
        }
        ui.separator();
        if ui.button("Remove audio track").clicked() {
            out.push(PanelAction::AudioRemove(ai));
            ui.close();
        }
    });
}

/// Left half of an audio track row: name, status/kind, mute/solo, volume.
#[allow(clippy::too_many_arguments)]
fn audio_left_row(
    ui: &mut Ui,
    ai: usize,
    a: &AudioRow,
    rows: &AudioRows,
    width: f32,
    has_right: bool,
    v_clip: Rect,
    out: &mut Vec<PanelAction>,
) {
    let t = Tokens::of(ui);
    let color = Color32::from_rgb(0x8A, 0x8F, 0x98);
    let (row, resp) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
    if rows.reveal_last && ai + 1 == rows.tracks.len() {
        ui.scroll_to_rect(row, None);
    }
    if !ui.is_rect_visible(row) {
        return;
    }
    let p = ui.painter().clone();
    let corners = if has_right { LEFT_CORNERS } else { CornerRadius::same(6) };
    if row_is_hovered(ui, v_clip, row) {
        p.rect_filled(row, corners, t.control.gamma_multiply(0.5));
    }
    p.rect_filled(Rect::from_min_size(row.min + vec2(4.0, 7.0), vec2(3.0, ROW_H - 14.0)), 1.5, color);
    if resp.double_clicked() {
        out.push(PanelAction::AudioEdit(ai));
    }
    audio_menu(&resp, ai, a, out);
    let x = |dx: f32| row.min.x + dx;
    let cy = row.center().y;
    let clip_span = |dx0: f32, dx1: f32| {
        let x0 = x(dx0);
        let x1 = x(dx1).min(row.max.x);
        (x0 < x1).then(|| Rect::from_min_max(pos2(x0, row.min.y), pos2(x1, row.max.y)))
    };
    if let Some(name_rect) = clip_span(col::NAME, col::INSTRUMENT - 10.0) {
        p.with_clip_rect(name_rect).text(
            pos2(name_rect.min.x, cy),
            Align2::LEFT_CENTER,
            &a.name,
            FontId::proportional(13.5),
            t.text.gamma_multiply(0.85),
        );
    }
    if let Some(inst_rect) = clip_span(col::INSTRUMENT, col::MUTE - 10.0) {
        let kind = a.status.clone().unwrap_or_else(|| "Audio".into());
        let kind_color = if a.status.as_deref().is_some_and(|s| !s.starts_with("Loading")) { t.danger } else { t.text_muted };
        p.with_clip_rect(inst_rect).text(pos2(inst_rect.min.x, cy), Align2::LEFT_CENTER, kind, FontId::proportional(12.0), kind_color);
    }
    let cell = |dx0: f32, dx1: f32| clip_span(dx0, dx1).map(|r| UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center)));
    if let Some(builder) = cell(col::MUTE, col::VOLUME - 8.0) {
        ui.scope_builder(builder, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if widgets::pill(ui, "M", a.mute, Color32::from_rgb(0xD9, 0x9A, 0x22), "Mute").clicked() {
                out.push(PanelAction::AudioMute(ai, !a.mute));
            }
            if widgets::pill(ui, "S", a.solo, t.accent, "Solo").clicked() {
                out.push(PanelAction::AudioSolo(ai, !a.solo));
            }
        });
    }
    if let Some(builder) = cell(col::VOLUME, col::PAN - 10.0) {
        ui.scope_builder(builder, |ui| {
            widgets::compact_slider_style(ui, col::PAN - col::VOLUME - 14.0);
            let mut v = a.volume;
            if ui.add(egui::Slider::new(&mut v, 0.0..=1.5).show_value(false)).on_hover_text(format!("Volume {:.0}%", v * 100.0)).changed() {
                out.push(PanelAction::AudioVolume(ai, v));
            }
        });
    }
}

/// Right half of an audio track row: waveform laid under the measure grid.
#[allow(clippy::too_many_arguments)]
fn audio_measures_row(
    ui: &mut Ui,
    song: &Song,
    ai: usize,
    a: &AudioRow,
    rows: &AudioRows,
    width: f32,
    v_clip: Rect,
    out: &mut Vec<PanelAction>,
) {
    let t = Tokens::of(ui);
    let color = Color32::from_rgb(0x8A, 0x8F, 0x98);
    let (row, resp) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
    if !ui.is_rect_visible(row) {
        return;
    }
    let p = ui.painter().clone();
    if row_is_hovered(ui, v_clip, row) {
        p.rect_filled(row, RIGHT_CORNERS, t.control.gamma_multiply(0.5));
    }
    if resp.double_clicked() {
        out.push(PanelAction::AudioEdit(ai));
    }
    audio_menu(&resp, ai, a, out);
    // the waveform under the measure grid: each cell shows the audio heard with that measure
    let Some((peaks, rate)) = &a.peaks else { return };
    let n = song.headers.len().min(rows.measure_times.len());
    if n == 0 {
        return;
    }
    let cy = row.center().y;
    let ov = Rect::from_min_size(pos2(row.min.x, cy - 9.0), vec2(n as f32 * CELL, 18.0));
    let clip = p.clip_rect();
    let first = (((clip.min.x - ov.min.x) / CELL).floor().max(0.0)) as usize;
    let last = (((clip.max.x - ov.min.x) / CELL).ceil().max(0.0) as usize).min(n);
    let per_peak = tg_audio::read::PEAK_FRAMES as f64 / *rate as f64;
    let wave = color.gamma_multiply(0.9);
    for (mi, &(t0, t1)) in rows.measure_times.iter().enumerate().take(last).skip(first) {
        let cell_x = ov.min.x + mi as f32 * CELL;
        p.rect_filled(Rect::from_min_size(pos2(cell_x, ov.min.y), vec2(CELL - 2.0, 18.0)), 2.0, t.control_hover.gamma_multiply(0.35));
        // three columns per cell
        for c in 0..3 {
            let a0 = t0 + (t1 - t0) * c as f64 / 3.0 - a.offset;
            let a1 = t0 + (t1 - t0) * (c + 1) as f64 / 3.0 - a.offset;
            if a1 <= 0.0 {
                continue;
            }
            let (i0, i1) = ((a0.max(0.0) / per_peak) as usize, ((a1 / per_peak) as usize).max((a0.max(0.0) / per_peak) as usize + 1));
            let Some(slice) = peaks.get(i0.min(peaks.len())..i1.min(peaks.len())) else { continue };
            let amp = slice.iter().map(|&(lo, hi)| (hi as i32).max(-(lo as i32))).max().unwrap_or(0) as f32 / 32768.0;
            if amp <= 0.0 {
                continue;
            }
            let h = (amp.sqrt() * 9.0).max(0.5);
            let xx = cell_x + 1.0 + c as f32 * 2.7;
            p.line_segment([pos2(xx, cy - h), pos2(xx, cy + h)], Stroke::new(1.6, wave));
        }
    }
}

/// How one track row is shown.
#[derive(Clone, Copy)]
struct Row {
    selected: bool,
    /// Left out of the all-tracks view.
    hidden: bool,
    caret_measure: usize,
    playing_measure: Option<usize>,
}

/// Left half of a track row: name, instrument, mute/solo, volume, pan.
#[allow(clippy::too_many_arguments)]
fn track_left_row(
    ui: &mut Ui,
    song: &Song,
    ti: usize,
    track: &Track,
    row_info: Row,
    width: f32,
    has_right: bool,
    v_clip: Rect,
    out: &mut Vec<PanelAction>,
) {
    let Row { selected, hidden, .. } = row_info;
    let t = Tokens::of(ui);
    let color = Color32::from_rgb(track.color.r, track.color.g, track.color.b);
    let (row, resp) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
    if !ui.is_rect_visible(row) {
        return;
    }
    let p = ui.painter().clone();
    let corners = if has_right { LEFT_CORNERS } else { CornerRadius::same(6) };
    if selected {
        p.rect_filled(row, corners, t.control);
    } else if row_is_hovered(ui, v_clip, row) {
        p.rect_filled(row, corners, t.control.gamma_multiply(0.5));
    }
    p.rect_filled(Rect::from_min_size(row.min + vec2(4.0, 7.0), vec2(3.0, ROW_H - 14.0)), 1.5, color);
    if resp.clicked() {
        out.push(PanelAction::SelectTrack(ti));
    }
    if resp.double_clicked() {
        out.push(PanelAction::TrackProperties(ti));
    }
    track_menu(&resp, song, track, ti, hidden, out);
    let x = |dx: f32| row.min.x + dx;
    let cy = row.center().y;
    let clip_span = |dx0: f32, dx1: f32| {
        let x0 = x(dx0);
        let x1 = x(dx1).min(row.max.x);
        (x0 < x1).then(|| Rect::from_min_max(pos2(x0, row.min.y), pos2(x1, row.max.y)))
    };
    if let Some(name_rect) = clip_span(col::NAME, col::INSTRUMENT - 10.0) {
        let name_color = if hidden {
            t.text_muted.gamma_multiply(0.7)
        } else if selected {
            t.text
        } else {
            t.text.gamma_multiply(0.85)
        };
        let name = p.with_clip_rect(name_rect).text(
            pos2(name_rect.min.x, cy),
            Align2::LEFT_CENTER,
            &track.name,
            FontId::proportional(13.5),
            name_color,
        );
        if hidden {
            p.with_clip_rect(name_rect).text(
                pos2(name.max.x + 6.0, cy),
                Align2::LEFT_CENTER,
                "hidden",
                FontId::proportional(10.0),
                t.text_muted,
            );
        }
    }
    let ch = song.channel(track.channel_id);
    if let Some(inst_rect) = clip_span(col::INSTRUMENT, col::MUTE - 10.0) {
        let instrument = match ch {
            Some(c) if c.is_percussion() => "Drum kit",
            Some(c) => tg_model::gm::instrument_name(c.program),
            None => "",
        };
        p.with_clip_rect(inst_rect).text(
            pos2(inst_rect.min.x, cy),
            Align2::LEFT_CENTER,
            instrument,
            FontId::proportional(12.0),
            t.text_muted,
        );
    }

    let cell = |dx0: f32, dx1: f32| clip_span(dx0, dx1).map(|r| UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center)));
    if let Some(builder) = cell(col::MUTE, col::VOLUME - 8.0) {
        ui.scope_builder(builder, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if widgets::pill(ui, "M", track.mute, Color32::from_rgb(0xD9, 0x9A, 0x22), "Mute").clicked() {
                out.push(PanelAction::TrackMute(ti, !track.mute));
            }
            if widgets::pill(ui, "S", track.solo, t.accent, "Solo").clicked() {
                out.push(PanelAction::TrackSolo(ti, !track.solo));
            }
        });
    }
    if let Some(ch) = ch {
        if let Some(builder) = cell(col::VOLUME, col::PAN - 10.0) {
            ui.scope_builder(builder, |ui| {
                widgets::compact_slider_style(ui, col::PAN - col::VOLUME - 14.0);
                let mut vol = ch.volume as f32;
                if ui
                    .add(egui::Slider::new(&mut vol, 0.0..=127.0).show_value(false))
                    .on_hover_text(format!("Volume {}", ch.volume))
                    .changed()
                {
                    out.push(PanelAction::ChannelVolume(ch.id, vol as u8));
                }
            });
        }
        if let Some(builder) = cell(col::PAN, col::MEASURES - 12.0) {
            ui.scope_builder(builder, |ui| {
                widgets::compact_slider_style(ui, col::MEASURES - col::PAN - 18.0);
                let mut pan = ch.balance as f32;
                let r = ui.add(egui::Slider::new(&mut pan, 0.0..=127.0).show_value(false).trailing_fill(false));
                let r = r.on_hover_text("Pan (double-click to centre)");
                if r.double_clicked() {
                    out.push(PanelAction::ChannelBalance(ch.id, 64));
                } else if r.changed() {
                    out.push(PanelAction::ChannelBalance(ch.id, pan as u8));
                }
            });
        }
    }
}

/// Right half of a track row: measure overview cells. Returns the hovered cell, if any.
#[allow(clippy::too_many_arguments)]
fn track_measures_row(
    ui: &mut Ui,
    song: &Song,
    ti: usize,
    track: &Track,
    row_info: Row,
    width: f32,
    v_clip: Rect,
    out: &mut Vec<PanelAction>,
) -> Option<(usize, usize, Rect)> {
    let Row { selected, hidden, caret_measure, playing_measure } = row_info;
    let t = Tokens::of(ui);
    let color = Color32::from_rgb(track.color.r, track.color.g, track.color.b);
    let (row, resp) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
    if !ui.is_rect_visible(row) {
        return None;
    }
    let p = ui.painter().clone();
    if selected {
        p.rect_filled(row, RIGHT_CORNERS, t.control);
    } else if row_is_hovered(ui, v_clip, row) {
        p.rect_filled(row, RIGHT_CORNERS, t.control.gamma_multiply(0.5));
    }
    if resp.clicked() {
        out.push(PanelAction::SelectTrack(ti));
    }
    if resp.double_clicked() {
        out.push(PanelAction::TrackProperties(ti));
    }
    track_menu(&resp, song, track, ti, hidden, out);

    // measure overview: filled cells have notes; only visible cells are painted
    let n = song.headers.len();
    if n == 0 {
        return None;
    }
    let cy = row.center().y;
    let ov = Rect::from_min_size(pos2(row.min.x, cy - 7.0), vec2(n as f32 * CELL, 14.0));
    let ov_resp = ui.interact(ov, ui.scope_id().with(("overview", ti)), Sense::click());
    let clip = p.clip_rect();
    let first = (((clip.min.x - ov.min.x) / CELL).floor().max(0.0)) as usize;
    let last = (((clip.max.x - ov.min.x) / CELL).ceil().max(0.0) as usize).min(n);
    for (mi, m) in track.measures.iter().enumerate().take(last).skip(first) {
        let r = Rect::from_min_size(ov.min + vec2(mi as f32 * CELL, 0.0), vec2(CELL - 2.0, 14.0));
        let has = m.beats.iter().any(|b| b.notes().next().is_some());
        let fill = if has { color.gamma_multiply(0.8) } else { t.control_hover.gamma_multiply(0.7) };
        p.rect_filled(r, 2.0, fill);
        if Some(mi) == playing_measure {
            p.rect_stroke(r.expand(1.0), 3.0, Stroke::new(2.0, t.play), egui::StrokeKind::Inside);
        } else if selected && mi == caret_measure {
            p.rect_stroke(r.expand(1.0), 3.0, Stroke::new(1.5, t.text), egui::StrokeKind::Inside);
        }
    }
    let cell_at = |x: f32| (((x - ov.min.x) / CELL) as usize).min(n.saturating_sub(1));
    if let Some(pp) = ov_resp.interact_pointer_pos()
        && ov_resp.clicked()
    {
        out.push(PanelAction::SelectTrack(ti));
        out.push(PanelAction::SelectMeasure(cell_at(pp.x)));
    }
    // the hovered cell (the app shows a preview of it after a short rest)
    let hp = ov_resp.hover_pos()?;
    let mi = cell_at(hp.x);
    let r = Rect::from_min_size(ov.min + vec2(mi as f32 * CELL, 0.0), vec2(CELL - 2.0, 14.0));
    p.rect_stroke(r.expand(1.5), 3.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
    Some((ti, mi, r))
}

/// What the fretboard marks, as (string, fret) positions.
pub struct FretMarks<'a> {
    /// Every position of the current measure, with how often it is played (dimmed).
    pub measure: &'a [((u8, u8), u16)],
    /// Lit on top: the caret's beat when stopped, the sounding notes when playing.
    pub lit: &'a [(u8, u8)],
    /// Lit marks use the playback colour (else the accent).
    pub playing: bool,
    /// Positions already bound to a controller key.
    pub mapped: &'a [(u8, u8)],
    /// The position waiting for the next controller key.
    pub armed: Option<(u8, u8)>,
}

/// Fretboard: the measure's notes dimmed, the caret beat (or the sounding
/// notes while playing) lit. A click enters a fret. Dragging sounds each
/// fret the pointer crosses.
pub fn fretboard(ui: &mut Ui, track: &Track, marks: &FretMarks, caret_string: u8, out: &mut Vec<PanelAction>) {
    let t = Tokens::of(ui);
    let strings = track.strings.len().max(1);
    let lit_fret = marks.lit.iter().map(|(_, f)| *f as usize).max().unwrap_or(0);
    let frets = 24.max(lit_fret).min(track.max_fret as usize).max(1);
    let h = ui.available_height().max(strings as f32 * 12.0);
    let w = ui.available_width();
    let (resp, painter) = ui.allocate_painter(vec2(w, h), Sense::click_and_drag());
    let r = resp.rect;
    let board_fill = if t.dark { Color32::from_rgb(0x22, 0x23, 0x28) } else { Color32::from_rgb(0xE6, 0xE4, 0xE0) };
    let label_w = 28.0;
    let board = Rect::from_min_max(pos2(r.min.x + label_w, r.min.y), r.max);
    painter.rect_filled(board, 8.0, board_fill);
    let nut_x = board.min.x + 22.0;
    let fw = (board.width() - 30.0) / frets as f32;
    let top = board.min.y + 9.0;
    let span = board.height() - 18.0;
    let sy = |s: usize| top + s as f32 * (span / (strings.max(2) - 1) as f32);
    let fret_x = |f: usize| nut_x + f as f32 * fw;
    let inlay = if t.dark { Color32::from_white_alpha(28) } else { Color32::from_black_alpha(30) };
    for f in [3, 5, 7, 9, 15, 17, 19, 21] {
        if f <= frets {
            painter.circle_filled(pos2(fret_x(f) - fw / 2.0, board.center().y), 4.0, inlay);
        }
    }
    for f in [12, 24] {
        if f <= frets {
            for dy in [-1.0, 1.0] {
                painter.circle_filled(pos2(fret_x(f) - fw / 2.0, board.center().y + dy * span * 0.25), 4.0, inlay);
            }
        }
    }
    let fret_color = if t.dark { Color32::from_gray(78) } else { Color32::from_gray(185) };
    painter.line_segment([pos2(nut_x, board.min.y + 5.0), pos2(nut_x, board.max.y - 5.0)], Stroke::new(3.0, t.text_muted));
    for f in 1..=frets {
        painter.line_segment([pos2(fret_x(f), board.min.y + 5.0), pos2(fret_x(f), board.max.y - 5.0)], Stroke::new(1.0, fret_color));
    }
    for (s, string) in track.strings.iter().enumerate() {
        let y = sy(s);
        let caret = s as u8 + 1 == caret_string;
        let thick = 0.8 + s as f32 * 0.22;
        let base = if t.dark { Color32::from_gray(150) } else { Color32::from_gray(120) };
        painter.line_segment([pos2(nut_x - 14.0, y), pos2(board.max.x - 6.0, y)], Stroke::new(thick, if caret { t.accent } else { base }));
        let name = tg_model::gm::pitch_class(string.value as i32);
        painter.text(
            pos2(r.min.x + label_w / 2.0, y),
            Align2::CENTER_CENTER,
            name,
            FontId::proportional(11.0),
            if caret { t.accent } else { t.text_muted },
        );
    }
    let on_board = |s: u8, f: u8| s >= 1 && (s as usize) <= strings && (f as usize) <= frets;
    let center = |s: u8, f: u8| {
        let y = sy(s as usize - 1);
        let x = if f == 0 { nut_x - 9.0 } else { fret_x(f as usize) - fw / 2.0 };
        pos2(x, y)
    };
    // the whole measure, dimmed (a position played several times is drawn once)
    let (dim_fill, dim_text) =
        if t.dark { (Color32::from_gray(70), Color32::from_gray(200)) } else { (Color32::from_gray(190), Color32::from_gray(60)) };
    for &((s, f), count) in marks.measure {
        if on_board(s, f) {
            let c = center(s, f);
            painter.circle_filled(c, 7.0, dim_fill);
            painter.text(c, Align2::CENTER_CENTER, f.to_string(), FontId::proportional(9.0), dim_text);
            if count > 1 {
                painter.text(c + vec2(7.5, -6.5), Align2::LEFT_CENTER, format!("×{count}"), FontId::proportional(8.0), t.text_muted);
            }
        }
    }
    // lit on top: a ring around the bright dot so it stands out from the dimmed ones
    let lit_color = if marks.playing { t.play } else { t.accent };
    for &(s, f) in marks.mapped {
        if on_board(s, f) && !marks.lit.contains(&(s, f)) && marks.armed != Some((s, f)) {
            painter.circle_stroke(center(s, f), 7.0, Stroke::new(1.5, t.accent.gamma_multiply(0.75)));
        }
    }
    for &(s, f) in marks.lit {
        if on_board(s, f) {
            let c = center(s, f);
            painter.circle_filled(c, 8.5, lit_color);
            painter.circle_stroke(c, 10.5, Stroke::new(1.5, lit_color.gamma_multiply(0.5)));
            painter.text(c, Align2::CENTER_CENTER, f.to_string(), FontId::proportional(9.5), Color32::WHITE);
        }
    }
    if let Some((s, f)) = marks.armed
        && on_board(s, f)
    {
        let c = center(s, f);
        painter.circle_filled(c, 8.5, t.accent);
        painter.circle_stroke(c, 12.0, Stroke::new(2.0, t.accent));
        painter.text(c, Align2::CENTER_CENTER, f.to_string(), FontId::proportional(9.5), Color32::WHITE);
    }
    let fret_at = |p: egui::Pos2| {
        let s = (0..strings).min_by(|a, b| (sy(*a) - p.y).abs().total_cmp(&(sy(*b) - p.y).abs())).unwrap_or(0);
        let f = if p.x < nut_x { 0 } else { (((p.x - nut_x) / fw).floor() as usize + 1).min(frets) };
        (s as u8 + 1, f as u8)
    };
    if let Some((string, fret)) = drag_value(ui, resp.id, &resp, resp.interact_pointer_pos().map(fret_at)) {
        out.push(PanelAction::AuditionFret { string, fret });
    }
    if let Some(p) = resp.interact_pointer_pos()
        && resp.clicked()
    {
        let (string, fret) = fret_at(p);
        out.push(PanelAction::Fret { string, fret });
    }
}

/// What the keyboard marks, as sounding MIDI pitches.
pub struct KeyMarks<'a> {
    /// Every pitch of the current measure with how often it is played (dimmed).
    pub measure: &'a [(i32, u16)],
    /// Lit on top: the caret's beat when stopped, the sounding notes when playing.
    pub lit: &'a [i32],
    pub playing: bool,
    /// Keys already bound to a controller note.
    pub mapped: &'a [i32],
    /// The key waiting for the next controller note. The window follows it.
    pub armed: Option<i32>,
}

/// Real piano proportions: a white key is about 5.5 times as long as it is
/// wide; a black key is ~58% as wide and ~63% as long as a white key.
const WHITE_ASPECT: f32 = 5.5;
const BLACK_WIDTH: f32 = 0.58;
const BLACK_LENGTH: f32 = 0.63;

/// How far each black key sits from the gap between its white keys, in white
/// key widths (C#/D# and F#/A# lean outwards, as on a real keyboard).
fn black_offset(pitch: i32) -> f32 {
    match pitch.rem_euclid(12) {
        1 => -0.12,
        3 => 0.12,
        6 => -0.15,
        10 => 0.15,
        _ => 0.0,
    }
}

/// Piano keyboard at real proportions: the key size follows the panel's
/// height, and a wider window shows more keys (the whole 88 when they fit),
/// centred on `track_range` or on `focus` (the bar's notes). The bar's notes
/// are tinted, the lit ones in full colour. A click enters that note.
/// Dragging sounds each key the pointer crosses. Lit notes stay on screen.
pub fn keyboard(ui: &mut Ui, track_range: (i32, i32), marks: &KeyMarks, out: &mut Vec<PanelAction>) {
    use crate::instrument_view::{is_black, visible_range};
    let t = Tokens::of(ui);
    let w = ui.available_width();
    let h = ui.available_height().max(40.0);
    let (resp, painter) = ui.allocate_painter(vec2(w, h), Sense::click_and_drag());
    let r = resp.rect;
    let ww = (r.height() / WHITE_ASPECT).clamp(10.0, 32.0);
    let span = |notes: &[i32]| {
        notes.iter().copied().fold(None, |acc: Option<(i32, i32)>, p| Some(acc.map_or((p, p), |(a, b)| (a.min(p), b.max(p)))))
    };
    let lit_focus = span(marks.lit);
    let note_focus = span(&marks.measure.iter().map(|(p, _)| *p).chain(marks.lit.iter().copied()).collect::<Vec<_>>());
    // The notes being entered win over the whole part, so a MIDI key shows up.
    let focus = marks.armed.map(|p| (p, p)).or(lit_focus).or(note_focus);
    let whites_fit = (r.width() / ww).floor() as usize;
    let mut range = track_range;
    if let Some((a, b)) = lit_focus {
        range.0 = range.0.min(a);
        range.1 = range.1.max(b);
    }
    let (lo, hi) = visible_range(whites_fit, range, focus);
    let whites: Vec<i32> = (lo..=hi).filter(|&p| !is_black(p)).collect();
    let x0 = r.min.x + (r.width() - whites.len() as f32 * ww) / 2.0;
    let bw = ww * BLACK_WIDTH;
    let bh = r.height() * BLACK_LENGTH;
    let white_index = |p: i32| whites.iter().position(|&q| q == p);
    let key_rect = |p: i32| -> Option<Rect> {
        if is_black(p) {
            let left = white_index(p - 1)?;
            let cx = x0 + (left + 1) as f32 * ww + black_offset(p) * ww;
            Some(Rect::from_min_size(pos2(cx - bw / 2.0, r.min.y), vec2(bw, bh)))
        } else {
            let k = white_index(p)?;
            Some(Rect::from_min_size(pos2(x0 + k as f32 * ww, r.min.y), vec2(ww, r.height())))
        }
    };
    let count_of = |p: i32| marks.measure.iter().find(|(q, _)| *q == p).map(|(_, n)| *n);
    let lit_color = if marks.playing { t.play } else { t.accent };
    let border = if t.dark { Color32::from_gray(60) } else { Color32::from_gray(160) };
    let (white_fill, black_fill) =
        if t.dark { (Color32::from_gray(225), Color32::from_gray(22)) } else { (Color32::WHITE, Color32::from_gray(30)) };
    let small = ww < 15.0;

    let draw_key = |p: i32| {
        let Some(k) = key_rect(p) else { return };
        let black = is_black(p);
        let armed = marks.armed == Some(p);
        let lit = marks.lit.contains(&p) || armed;
        let mapped = marks.mapped.contains(&p);
        let count = count_of(p);
        let base = if black { black_fill } else { white_fill };
        let fill = if lit {
            lit_color
        } else if count.is_some() {
            // the bar's notes, dimmed
            base.lerp_to_gamma(lit_color, if black { 0.45 } else { 0.28 })
        } else if mapped {
            base.lerp_to_gamma(lit_color, if black { 0.4 } else { 0.22 })
        } else {
            base
        };
        let rounding = egui::CornerRadius { nw: 0, ne: 0, sw: 2, se: 2 };
        painter.rect_filled(k, rounding, fill);
        painter.rect_stroke(
            k,
            rounding,
            Stroke::new(if armed { 2.0 } else { 1.0 }, if armed { t.accent } else { border }),
            egui::StrokeKind::Inside,
        );
        let text_on = |fill: Color32| {
            if fill.r() as u32 + fill.g() as u32 + fill.b() as u32 > 380 { Color32::from_gray(40) } else { Color32::WHITE }
        };
        let label_y = k.max.y - 8.0;
        if (lit || count.is_some()) && !small {
            let size = if black { 7.5 } else { 9.0 };
            painter.text(
                pos2(k.center().x, label_y),
                Align2::CENTER_CENTER,
                tg_model::gm::pitch_class(p),
                FontId::proportional(size),
                text_on(fill),
            );
            if let Some(n) = count.filter(|&n| n > 1) {
                painter.text(
                    pos2(k.center().x, label_y - 11.0),
                    Align2::CENTER_CENTER,
                    format!("×{n}"),
                    FontId::proportional(7.5),
                    text_on(fill),
                );
            }
        } else if p % 12 == 0 && !black {
            // octave labels on every C
            painter.text(
                pos2(k.center().x, label_y),
                Align2::CENTER_CENTER,
                tg_model::gm::note_name(p),
                FontId::proportional(8.0),
                t.text_muted,
            );
        }
    };
    for &p in &whites {
        draw_key(p);
    }
    for p in (lo..=hi).filter(|&p| is_black(p)) {
        draw_key(p);
    }

    let key_at = |pos: egui::Pos2| {
        // black keys sit on top, so test them first
        (lo..=hi)
            .filter(|&p| is_black(p))
            .find(|&p| key_rect(p).is_some_and(|k| k.contains(pos)))
            .or_else(|| whites.iter().copied().find(|&p| key_rect(p).is_some_and(|k| k.contains(pos))))
    };
    if let Some(p) = drag_value(ui, resp.id, &resp, resp.interact_pointer_pos().and_then(key_at)) {
        out.push(PanelAction::AuditionKey(p));
    }
    if let Some(pos) = resp.interact_pointer_pos()
        && resp.clicked()
        && let Some(p) = key_at(pos)
    {
        out.push(PanelAction::Key(p));
    }
}

/// A value the pointer dragged onto, once per change. A click (no drag)
/// returns nothing; the caller enters the note from `clicked` instead.
fn drag_value<T: Copy + PartialEq + Send + Sync + 'static>(ui: &Ui, id: egui::Id, resp: &egui::Response, hit: Option<T>) -> Option<T> {
    let down = ui.input(|i| i.pointer.primary_down());
    if !down {
        ui.data_mut(|d| d.remove::<T>(id));
        return None;
    }
    if !resp.dragged() {
        return None;
    }
    let hit = hit?;
    let prev = ui.data(|d| d.get_temp::<T>(id));
    if prev == Some(hit) {
        return None;
    }
    ui.data_mut(|d| d.insert_temp(id, hit));
    Some(hit)
}

/// Neck / Keys switch at the left edge of the instrument panel.
pub fn instrument_switch(ui: &mut Ui, kind: crate::instrument_view::ViewKind, out: &mut Vec<PanelAction>) {
    use crate::instrument_view::ViewKind;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 4.0);
        for (k, icon, tip) in
            [(ViewKind::Neck, Icon::Fretboard, "Show as a guitar neck"), (ViewKind::Keys, Icon::Keys, "Show as a piano keyboard")]
        {
            if widgets::icon_state_button(ui, icon, kind == k, tip).clicked() && kind != k {
                out.push(PanelAction::InstrumentView(k));
            }
        }
    });
}

/// Right-click menu of a track row.
fn track_menu(resp: &egui::Response, song: &Song, track: &Track, ti: usize, hidden: bool, out: &mut Vec<PanelAction>) {
    resp.context_menu(|ui| {
        ui.set_min_width(170.0);
        if ui.button("Properties / tuning…").clicked() {
            out.push(PanelAction::SelectTrack(ti));
            out.push(PanelAction::TrackProperties(ti));
            ui.close();
        }
        let mut mute = track.mute;
        if ui.checkbox(&mut mute, "Mute").changed() {
            out.push(PanelAction::TrackMute(ti, mute));
        }
        let mut solo = track.solo;
        if ui.checkbox(&mut solo, "Solo").changed() {
            out.push(PanelAction::TrackSolo(ti, solo));
        }
        let mut shown = !hidden;
        if ui
            .checkbox(&mut shown, "Show in all-tracks view")
            .on_hover_text("Leave this track out of View > All tracks (it still plays)")
            .changed()
        {
            out.push(PanelAction::ShowInMultiTrack(ti, shown));
        }
        ui.separator();
        if ui.button("Add track").clicked() {
            out.push(PanelAction::AddTrack);
            ui.close();
        }
        if ui.button("Duplicate track").clicked() {
            out.push(PanelAction::DuplicateTrack(ti));
            ui.close();
        }
        let n = song.tracks.len();
        if ui.add_enabled(ti > 0, egui::Button::new("Move up")).clicked() {
            out.push(PanelAction::MoveTrack { from: ti, to: ti - 1 });
            ui.close();
        }
        if ui.add_enabled(ti + 1 < n, egui::Button::new("Move down")).clicked() {
            out.push(PanelAction::MoveTrack { from: ti, to: ti + 1 });
            ui.close();
        }
        ui.separator();
        if ui.add_enabled(n > 1, egui::Button::new("Remove track")).clicked() {
            out.push(PanelAction::RemoveTrack(ti));
            ui.close();
        }
    });
}

/// Drum pads, in the space the fretboard takes on a pitched track.
/// `present` is every kit piece in the current measure (drawn as the
/// in-bar hint); `lit` is what the caret beat holds, or what is sounding.
/// `armed` is the pad waiting for a controller key. `mapped` pads already
/// have one.
pub fn drum_pads(ui: &mut Ui, present: &[u8], lit: &[u8], armed: Option<u8>, mapped: &[u8], out: &mut Vec<PanelAction>) {
    let glide_id = ui.scope_id().with("drum-glide");
    let moved = ui.data(|d| d.get_temp::<bool>(glide_id.with("moved"))).unwrap_or(false);
    let mut rects: Vec<(u8, Rect)> = Vec::new();
    let pressed = ui.input(|i| i.pointer.primary_pressed());
    let mut press_on_pad = false;
    ui.horizontal_top(|ui| {
        for (title, group) in [
            ("Feet", drums::Group::Feet),
            ("Drums", drums::Group::Drums),
            ("Hi-hat", drums::Group::HiHat),
            ("Cymbals", drums::Group::Cymbals),
            ("Percussion", drums::Group::Percussion),
        ] {
            ui.vertical(|ui| {
                ui.label(RichText::new(title).small().weak());
                ui.set_max_width(220.0);
                ui.horizontal_wrapped(|ui| {
                    for piece in drums::KIT.iter().filter(|p| p.group == group) {
                        let on = lit.contains(&piece.key) || armed == Some(piece.key);
                        let is_mapped = mapped.contains(&piece.key);
                        let in_bar = present.contains(&piece.key);
                        let name = if is_mapped && !on { format!("{} ·", piece.short) } else { piece.short.to_string() };
                        let tip = match piece.shortcut {
                            Some(c) if in_bar => format!("{} ({c}) · in this bar", piece.short),
                            Some(c) => format!("{} ({c})", piece.short),
                            None if in_bar => format!("{} · in this bar", piece.short),
                            None => piece.short.to_string(),
                        };
                        let resp = widgets::chip(ui, &name, None, on, true, &tip);
                        rects.push((piece.key, resp.rect));
                        if pressed && resp.hovered() {
                            press_on_pad = true;
                        }
                        // A drag sounds each pad. A click still toggles.
                        if resp.clicked() && !moved {
                            out.push(PanelAction::Drum(piece.key));
                        }
                    }
                });
            });
        }
    });
    let down = ui.input(|i| i.pointer.primary_down());
    let from_pad = press_on_pad || ui.data(|d| d.get_temp::<bool>(glide_id).unwrap_or(false));
    if !down {
        ui.data_mut(|d| {
            d.remove::<bool>(glide_id);
            d.remove::<bool>(glide_id.with("moved"));
            d.remove::<u8>(glide_id.with("last"));
        });
        return;
    }
    if press_on_pad {
        ui.data_mut(|d| d.insert_temp(glide_id, true));
    }
    let dragging = ui.input(|i| i.pointer.press_origin().zip(i.pointer.latest_pos()).is_some_and(|(a, b)| a.distance(b) > 6.0));
    if from_pad
        && dragging
        && let Some(pos) = ui.input(|i| i.pointer.latest_pos())
        && let Some(key) = rects.iter().find(|(_, r)| r.contains(pos)).map(|(k, _)| *k)
    {
        let prev = ui.data(|d| d.get_temp::<u8>(glide_id.with("last")));
        if prev != Some(key) {
            ui.data_mut(|d| {
                d.insert_temp(glide_id.with("last"), key);
                d.insert_temp(glide_id.with("moved"), true);
            });
            out.push(PanelAction::AuditionDrum(key));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, RawInput, TouchPhase};

    const MARGIN_X: i8 = 12;
    const MARGIN_Y: i8 = 8;

    fn make_song(num_tracks: usize, num_measures: usize) -> Song {
        let mut song = Song::new_default();
        for ti in 1..num_tracks {
            let ch = (ti + 1) as u16;
            song.channels.push(Channel::new(ch, 25));
            let mut track = Track::new(format!("Track {}", ti + 1), ch, &tg_model::tuning::GUITAR_STANDARD);
            track.measures.push(song.tracks[0].measures[0].clone());
            song.tracks.push(track);
        }
        while song.headers.len() < num_measures {
            song.push_measure();
        }
        song
    }

    fn default_view() -> TrackListView {
        TrackListView { selected: 0, caret_measure: 0, playing_measure: None, hidden: Vec::new(), audio: AudioRows::default() }
    }

    fn wheel(delta: egui::Vec2) -> Event {
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta,
            phase: TouchPhase::Move,
            source: MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        }
    }

    fn click(pos: egui::Pos2) -> Vec<Event> {
        vec![
            Event::PointerMoved(pos),
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
        ]
    }

    fn row_x(dx: f32) -> f32 {
        MARGIN_X as f32 + dx
    }

    fn row_center_y(row_index: usize) -> f32 {
        MARGIN_Y as f32 + HEADER_H + ROW_GAP + row_index as f32 * (ROW_H + ROW_GAP) + ROW_H * 0.5
    }

    struct FrameOut {
        hovered: Option<(usize, usize, Rect)>,
        actions: Vec<PanelAction>,
        shapes: Vec<egui::epaint::ClippedShape>,
    }

    fn run_frame(ctx: &egui::Context, time: f64, size: egui::Vec2, events: Vec<Event>, song: &Song, view: &TrackListView) -> FrameOut {
        let input =
            RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)), time: Some(time), events, ..Default::default() };
        let mut hovered = None;
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(input, |ui| {
            // Match app.rs:1649 inner margin so margin/clip-rect mismatches are caught.
            egui::Frame::new().inner_margin(egui::Margin::symmetric(MARGIN_X, MARGIN_Y)).show(ui, |ui| {
                hovered = tracks(ui, song, view, &mut actions);
            });
        });
        output.textures_delta.clear();
        FrameOut { hovered, actions, shapes: output.shapes }
    }

    fn has_hover_fill(shapes: &[egui::epaint::ClippedShape], x: f32, y: f32) -> bool {
        let t = Tokens::for_dark(true);
        let target = t.control.gamma_multiply(0.5);
        let pt = pos2(x, y);
        shapes.iter().any(|cs| {
            cs.clip_rect.contains(pt)
                && match &cs.shape {
                    egui::Shape::Rect(r) => r.fill == target && r.rect.contains(pt),
                    _ => false,
                }
        })
    }

    fn settle(ctx: &egui::Context, time: &mut f64, size: egui::Vec2, song: &Song, view: &TrackListView) {
        for _ in 0..8 {
            *time += 0.016;
            run_frame(ctx, *time, size, Vec::new(), song, view);
        }
    }

    #[test]
    fn horizontal_scroll_only_moves_measures() {
        let ctx = egui::Context::default();
        let song = make_song(3, 200);
        let view = default_view();
        let size = vec2(900.0, 180.0);
        let mut time = 0.0;
        let measure_probe = pos2(row_x(col::MEASURES + 25.0), row_center_y(0));

        // Initial frame + hover over measure 2.
        run_frame(&ctx, time, size, vec![Event::PointerMoved(measure_probe)], &song, &view);
        time += 0.016;
        let hovered_before = run_frame(&ctx, time, size, vec![Event::PointerMoved(measure_probe)], &song, &view).hovered;
        assert_eq!(hovered_before.map(|h| h.1), Some(2));

        // Scroll horizontally over MEASURES.
        time += 0.016;
        run_frame(&ctx, time, size, vec![Event::PointerMoved(measure_probe), wheel(vec2(-200.0, 0.0))], &song, &view);
        settle(&ctx, &mut time, size, &song, &view);

        // Hovered measure advances and its rect stays inside the right pane.
        time += 0.016;
        let hovered_after = run_frame(&ctx, time, size, vec![Event::PointerMoved(measure_probe)], &song, &view).hovered;
        let (ti, mi, rect) = hovered_after.expect("measure should be hovered after horizontal scroll");
        assert_eq!(ti, 0);
        assert!(mi > 2, "expected measure index > 2 after horizontal scroll, got {mi}");
        assert!(
            rect.min.x >= row_x(col::MEASURES) - 1.0 && rect.max.x <= size.x - MARGIN_X as f32 + 1.0,
            "unexpected hovered rect: {rect:?}"
        );

        // Left pane stays fixed: clicking the narrow M pill at col::MUTE + 8.0 still toggles track 0 mute.
        time += 0.016;
        let actions = run_frame(&ctx, time, size, click(pos2(row_x(col::MUTE + 8.0), row_center_y(0))), &song, &view).actions;
        assert!(actions.iter().any(|a| matches!(a, PanelAction::TrackMute(0, true))), "expected TrackMute(0, true) on unshifted M pill");
    }

    #[test]
    fn scroll_over_left_pane_does_not_scroll_horizontally() {
        let ctx = egui::Context::default();
        let song = make_song(2, 200);
        let view = default_view();
        let size = vec2(900.0, 200.0);
        let mut time = 0.0;
        let left_probe = pos2(row_x(col::NAME + 20.0), row_center_y(0));
        let pan_edge_probe = pos2(row_x(col::MEASURES - 6.0), row_center_y(0));
        let measure_probe = pos2(row_x(col::MEASURES + 25.0), row_center_y(0));

        run_frame(&ctx, time, size, Vec::new(), &song, &view);
        // Send both horizontal and vertical wheel events over the left pane.
        time += 0.016;
        run_frame(&ctx, time, size, vec![Event::PointerMoved(left_probe), wheel(vec2(-200.0, -200.0))], &song, &view);
        settle(&ctx, &mut time, size, &song, &view);

        // Fresh context: send vertical wheel over the rightmost 12px of PAN (inside the panel margin width)
        // and verify smooth_scroll_delta.y was NOT rewritten into horizontal scroll.
        let pan_ctx = egui::Context::default();
        let mut pan_time = 0.0;
        run_frame(&pan_ctx, pan_time, size, Vec::new(), &song, &view);
        pan_time += 0.016;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
            time: Some(pan_time),
            events: vec![Event::PointerMoved(pan_edge_probe), wheel(vec2(0.0, -200.0))],
            ..Default::default()
        };
        let mut actions = Vec::new();
        let mut delta_after = egui::Vec2::ZERO;
        let mut output = pan_ctx.run_ui(input, |ui| {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(MARGIN_X, MARGIN_Y)).show(ui, |ui| {
                tracks(ui, &song, &view, &mut actions);
            });
            delta_after = ui.input(|i| i.smooth_scroll_delta);
        });
        output.textures_delta.clear();
        assert_eq!(delta_after.x, 0.0, "vertical wheel over PAN edge must not be rewritten to horizontal scroll");
        assert!(delta_after.y < 0.0, "expected vertical scroll delta to remain untouched on PAN edge, got {delta_after:?}");

        // MEASURES horizontal scroll stays at 0 (probe still hits measure 2).
        time += 0.016;
        let hovered = run_frame(&ctx, time, size, vec![Event::PointerMoved(measure_probe)], &song, &view).hovered;
        assert_eq!(hovered.map(|h| (h.0, h.1)), Some((0, 2)));
    }

    #[test]
    fn vertical_wheel_over_measures_scrolls_horizontally_when_tracks_fit() {
        let ctx = egui::Context::default();
        let song = make_song(2, 200);
        let view = default_view();
        let size = vec2(900.0, 200.0);
        let mut time = 0.0;
        let measure_probe = pos2(row_x(col::MEASURES + 25.0), row_center_y(0));

        run_frame(&ctx, time, size, vec![Event::PointerMoved(measure_probe)], &song, &view);
        time += 0.016;
        run_frame(&ctx, time, size, vec![Event::PointerMoved(measure_probe), wheel(vec2(0.0, -200.0))], &song, &view);
        settle(&ctx, &mut time, size, &song, &view);

        time += 0.016;
        let hovered = run_frame(&ctx, time, size, vec![Event::PointerMoved(measure_probe)], &song, &view).hovered;
        let (ti, mi, _) = hovered.expect("expected hovered measure");
        assert_eq!(ti, 0, "vertical scroll should not have scrolled tracks when they fit");
        assert!(mi > 2, "expected vertical wheel over MEASURES to scroll horizontally, got measure {mi}");
    }

    #[test]
    fn vertical_scroll_keeps_left_and_measures_aligned() {
        let ctx = egui::Context::default();
        let song = make_song(15, 200);
        let view = default_view();
        let size = vec2(900.0, 140.0);
        let mut time = 0.0;
        let measure_probe = pos2(row_x(col::MEASURES + 25.0), row_center_y(1));
        let left_probe = pos2(row_x(col::NAME + 10.0), row_center_y(1));

        run_frame(&ctx, time, size, vec![Event::PointerMoved(measure_probe)], &song, &view);
        // Scroll until a lower track's measure overview strip is under a probe Y.
        time += 0.016;
        run_frame(&ctx, time, size, vec![Event::PointerMoved(measure_probe), wheel(vec2(0.0, -160.0))], &song, &view);
        settle(&ctx, &mut time, size, &song, &view);

        // Probe across the second row's height in case smooth scroll stopped between 14px overview strips.
        let mut hit = None;
        for dy in -8..=8 {
            let y = row_center_y(1) + dy as f32;
            time += 0.016;
            let hovered = run_frame(&ctx, time, size, vec![Event::PointerMoved(pos2(measure_probe.x, y))], &song, &view).hovered;
            if let Some(h) = hovered {
                hit = Some((y, h));
                break;
            }
        }
        let (probe_y, (ti, mi, _)) = hit.expect("expected hovered measure after vertical scroll");
        assert!(ti > 0, "expected vertical scroll to advance to a lower track, got {ti}");
        assert_eq!(mi, 2, "expected vertical wheel not to scroll MEASURES horizontally when tracks overflow");

        // Clicking the left pane at the exact same Y selects the exact same track.
        time += 0.016;
        let actions = run_frame(&ctx, time, size, click(pos2(left_probe.x, probe_y)), &song, &view).actions;
        assert!(
            actions.iter().any(|a| matches!(a, PanelAction::SelectTrack(selected) if *selected == ti)),
            "expected left pane click to select track {ti}, got actions count {}",
            actions.len()
        );
    }

    #[test]
    fn row_hover_highlights_both_panes() {
        let ctx = egui::Context::default();
        let song = make_song(3, 50);
        let view = default_view();
        let size = vec2(900.0, 180.0);
        let mut time = 0.0;
        let y = row_center_y(1); // unselected row
        let left_x = row_x(col::NAME + 20.0);
        let right_x = row_x(col::MEASURES + 25.0);

        // Hover over the right pane and verify both halves paint the hover fill.
        run_frame(&ctx, time, size, vec![Event::PointerMoved(pos2(right_x, y))], &song, &view);
        time += 0.016;
        let shapes_r = run_frame(&ctx, time, size, vec![Event::PointerMoved(pos2(right_x, y))], &song, &view).shapes;
        assert!(has_hover_fill(&shapes_r, left_x, y), "hovering MEASURES should highlight left half");
        assert!(has_hover_fill(&shapes_r, right_x, y), "hovering MEASURES should highlight right half");

        // Hover over the left pane and verify both halves paint the hover fill.
        time += 0.016;
        let shapes_l = run_frame(&ctx, time, size, vec![Event::PointerMoved(pos2(left_x, y))], &song, &view).shapes;
        assert!(has_hover_fill(&shapes_l, left_x, y), "hovering left pane should highlight left half");
        assert!(has_hover_fill(&shapes_l, right_x, y), "hovering left pane should highlight right half");
    }

    #[test]
    fn narrow_right_pane_scrolls_to_last_measure() {
        let ctx = egui::Context::default();
        let n = 40;
        let song = make_song(2, n);
        let view = default_view();
        // right_w = 32.0 (< egui's default min_scrolled_width of 64.0).
        let size = vec2(col::MEASURES + 32.0 + (MARGIN_X as f32 * 2.0), 180.0);
        let mut time = 0.0;
        let probe = pos2(row_x(col::MEASURES + 16.0), row_center_y(0));

        run_frame(&ctx, time, size, vec![Event::PointerMoved(probe)], &song, &view);
        for _ in 0..5 {
            time += 0.016;
            run_frame(&ctx, time, size, vec![Event::PointerMoved(probe), wheel(vec2(-500.0, 0.0))], &song, &view);
            settle(&ctx, &mut time, size, &song, &view);
        }
        // With measures_w = 408 and right_w = 32, max offset is 376, placing the last measure (39) at [14, 24].
        let right_edge_probe = pos2(row_x(col::MEASURES + 19.0), row_center_y(0));
        time += 0.016;
        let hovered = run_frame(&ctx, time, size, vec![Event::PointerMoved(right_edge_probe)], &song, &view).hovered;
        let (_, mi, _) = hovered.expect("expected hovered measure at end of narrow MEASURES viewport");
        assert_eq!(mi, n - 1, "expected narrow MEASURES pane to reach last measure (n={n}), got {mi}");
    }

    #[test]
    fn narrow_viewport_and_zero_measures_with_audio_render_without_panic() {
        let ctx = egui::Context::default();
        let song = make_song(3, 50);
        let view = default_view();
        let hovered = run_frame(&ctx, 0.0, vec2(300.0, 160.0), Vec::new(), &song, &view).hovered;
        assert!(hovered.is_none());

        // Zero measures + audio track with reveal_last.
        let mut empty = Song::new_default();
        empty.headers.clear();
        for t in &mut empty.tracks {
            t.measures.clear();
        }
        let audio_view = TrackListView {
            selected: 0,
            caret_measure: 0,
            playing_measure: None,
            hidden: Vec::new(),
            audio: AudioRows {
                tracks: vec![AudioRow {
                    name: "Backing".into(),
                    volume: 1.0,
                    mute: false,
                    solo: false,
                    status: None,
                    peaks: None,
                    offset: 0.0,
                }],
                measure_times: Vec::new(),
                reveal_last: true,
            },
        };
        let hovered = run_frame(&ctx, 0.016, vec2(900.0, 160.0), Vec::new(), &empty, &audio_view).hovered;
        assert!(hovered.is_none());
    }
}
